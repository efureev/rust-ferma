//! Fonts and glyph rasterization with CoreText.
//!
//! Every glyph is drawn through a `CTLine`, so clusters (emoji with ZWJ, flags,
//! combining marks) are shaped and missing characters fall back to other fonts.

use std::ptr::{self, NonNull};

use objc2_core_foundation::{
    CFDictionary, CFRetained, CFString, CFType, CGFloat, CGPoint, CGRect, CGSize, kCFBooleanTrue,
};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo};
use objc2_core_text::{CTFont, CTFontOrientation, CTFontSymbolicTraits, CTLine, CTLineBoundsOptions};

/// Regular, bold, italic, bold italic.
pub const VARIANTS: usize = 4;
pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;

pub struct Fonts {
    variants: Vec<CFRetained<CTFont>>,
    pub cell_w: f32,
    pub cell_h: f32,
    /// Distance from the top of a cell to the baseline.
    pub baseline: f32,
    pub underline_pos: f32,
    pub underline_thickness: f32,
}

/// A rasterized glyph: premultiplied BGRA rows, top row first.
pub struct Raster {
    pub width: usize,
    pub height: usize,
    /// Offset of the bitmap's left edge from the cell's left edge.
    pub left: i32,
    /// Height of the bitmap's top edge above the baseline.
    pub top: i32,
    pub bgra: Vec<u8>,
    /// Has colour of its own (emoji); otherwise only coverage matters.
    pub colored: bool,
}

impl Fonts {
    /// `size` in points; `scale` is the backing scale factor of the screen.
    pub fn load(name: &str, size: f32, scale: f32) -> Fonts {
        let px = (size * scale) as CGFloat;
        let cf_name = CFString::from_str(name);
        // SAFETY: a null matrix means identity; the name is a valid CFString.
        let regular = unsafe { CTFont::with_name(&cf_name, px, ptr::null()) };
        let with = |traits: CTFontSymbolicTraits| -> CFRetained<CTFont> {
            // SAFETY: as above; returns None when the family lacks the style.
            unsafe { regular.copy_with_symbolic_traits(px, ptr::null(), traits, traits) }
                .unwrap_or_else(|| regular.clone())
        };
        let bold = with(CTFontSymbolicTraits::TraitBold);
        let italic = with(CTFontSymbolicTraits::TraitItalic);
        let bold_italic = with(CTFontSymbolicTraits::TraitBold | CTFontSymbolicTraits::TraitItalic);
        // SAFETY: metric getters on a valid font.
        let (ascent, descent, leading) = unsafe { (regular.ascent(), regular.descent(), regular.leading()) };
        let advance = advance_of(&regular, 'M');
        let cell_w = advance.round().max(1.0) as f32;
        let cell_h = (ascent + descent + leading.max(0.0)).ceil().max(1.0) as f32;
        let baseline = (ascent + leading.max(0.0) / 2.0).round() as f32;
        // SAFETY: as above.
        let (ul_pos, ul_th) = unsafe { (regular.underline_position(), regular.underline_thickness()) };
        Fonts {
            variants: vec![regular.clone(), bold, italic, bold_italic],
            cell_w,
            cell_h,
            baseline,
            underline_pos: (baseline - ul_pos as f32).round(),
            underline_thickness: (ul_th as f32).round().max(1.0),
        }
    }

    /// Draws `text` in a font variant (BOLD | ITALIC). None for blank text.
    pub fn rasterize(&self, text: &str, variant: u8) -> Option<Raster> {
        let font = &self.variants[(variant as usize) % VARIANTS];
        let string = CFString::from_str(text);
        // SAFETY: the attribute keys are static CoreText constants; values are CF objects.
        let line = unsafe {
            let keys: [&CFString; 2] =
                [objc2_core_text::kCTFontAttributeName, objc2_core_text::kCTForegroundColorFromContextAttributeName];
            let font_obj: &CFType = font.as_ref();
            let yes: &CFType = kCFBooleanTrue?.as_ref();
            let attrs = CFDictionary::<CFString, CFType>::from_slices(&keys, &[font_obj, yes]);
            let attributed =
                objc2_core_foundation::CFAttributedString::new(None, Some(&string), Some(attrs.as_opaque()))?;
            CTLine::with_attributed_string(&attributed)
        };
        // SAFETY: bounds of a valid line.
        let b: CGRect = unsafe { line.bounds_with_options(CTLineBoundsOptions::UseGlyphPathBounds) };
        if b.size.width <= 0.0 || b.size.height <= 0.0 {
            return None;
        }
        let pad = 1.0;
        let width = (b.size.width + 2.0 * pad).ceil() as usize + 1;
        let height = (b.size.height + 2.0 * pad).ceil() as usize + 1;
        if width > 1024 || height > 1024 {
            return None;
        }
        let mut bgra = vec![0u8; width * height * 4];
        let space = CGColorSpace::new_device_rgb()?;
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | objc2_core_graphics::CGImageByteOrderInfo::Order32Little.0;
        // SAFETY: the buffer outlives the context and has width * 4 bytes per row.
        let ctx = unsafe {
            CGBitmapContextCreate(bgra.as_mut_ptr().cast(), width, height, 8, width * 4, Some(&space), info)
        }?;
        CGContext::set_should_antialias(Some(&ctx), true);
        CGContext::set_rgb_fill_color(Some(&ctx), 1.0, 1.0, 1.0, 1.0);
        // Baseline at (pad - b.x, pad - b.y) in the bottom-up bitmap space.
        let (ox, oy) = (pad - b.origin.x, pad - b.origin.y);
        CGContext::set_text_position(Some(&ctx), ox, oy);
        // SAFETY: drawing a valid line into a valid context.
        unsafe { line.draw(&ctx) };
        drop(ctx);
        let colored = bgra.as_chunks::<4>().0.iter().any(|p| p[0] != p[1] || p[1] != p[2]);
        Some(Raster {
            width,
            height,
            left: (-ox).floor() as i32,
            top: (height as f64 - oy).round() as i32,
            bgra,
            colored,
        })
    }
}

fn advance_of(font: &CTFont, c: char) -> CGFloat {
    let mut units = [0u16; 2];
    let n = c.encode_utf16(&mut units).len();
    let mut glyphs = [0u16; 2];
    // SAFETY: both arrays hold `n` elements.
    unsafe {
        if !font.glyphs_for_characters(
            NonNull::new_unchecked(units.as_mut_ptr()),
            NonNull::new_unchecked(glyphs.as_mut_ptr()),
            n as isize,
        ) {
            return font.ascent() * 0.6;
        }
        let mut adv = CGSize { width: 0.0, height: 0.0 };
        font.advances_for_glyphs(
            CTFontOrientation::Horizontal,
            NonNull::new_unchecked(glyphs.as_mut_ptr()),
            &mut adv,
            1,
        );
        adv.width
    }
}

#[allow(dead_code)]
fn origin() -> CGPoint {
    CGPoint { x: 0.0, y: 0.0 }
}
