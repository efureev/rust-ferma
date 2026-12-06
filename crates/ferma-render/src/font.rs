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
    /// The family has no bold for this variant (Monaco): its glyphs are drawn with a
    /// stroke around them, as other terminals do, so bold text still stands out.
    fake_bold: [bool; VARIANTS],
    /// Width of that stroke, in pixels.
    bold_stroke: CGFloat,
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
        // The style, or the regular face and false when the family lacks it.
        let with = |traits: CTFontSymbolicTraits| -> (CFRetained<CTFont>, bool) {
            // SAFETY: as above; returns None when the family lacks the style.
            match unsafe { regular.copy_with_symbolic_traits(px, ptr::null(), traits, traits) } {
                Some(f) => (f, true),
                None => (regular.clone(), false),
            }
        };
        let (bold, has_bold) = with(CTFontSymbolicTraits::TraitBold);
        let (italic, _) = with(CTFontSymbolicTraits::TraitItalic);
        let (bold_italic, has_bold_italic) = with(CTFontSymbolicTraits::TraitBold | CTFontSymbolicTraits::TraitItalic);
        // SAFETY: metric getters on a valid font.
        let (ascent, descent, leading) = unsafe { (regular.ascent(), regular.descent(), regular.leading()) };
        let advance = advance_of(&regular, 'M');
        // Rounded up, as Terminal and iTerm2 do: a cell narrower than the advance (Monaco 12
        // on Retina: 14.4 px into 14) makes wide letters such as m run into each other. A
        // hair over a whole pixel (font units rounding) still counts as that pixel.
        let cell_w = (advance - 0.05).ceil().max(1.0) as f32;
        let cell_h = (ascent + descent + leading.max(0.0)).ceil().max(1.0) as f32;
        let baseline = (ascent + leading.max(0.0) / 2.0).round() as f32;
        // SAFETY: as above.
        let (ul_pos, ul_th) = unsafe { (regular.underline_position(), regular.underline_thickness()) };
        Fonts {
            variants: vec![regular.clone(), bold, italic, bold_italic],
            fake_bold: [false, !has_bold, false, !has_bold_italic],
            // A sixteenth of the size: as much heavier as a real bold of Menlo or SF Mono (about 1.3).
            bold_stroke: (px / 16.0).max(0.75),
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
        let fake_bold = self.fake_bold[(variant as usize) % VARIANTS];
        let pad = if fake_bold { 1.0 + self.bold_stroke } else { 1.0 };
        let width = (b.size.width + 2.0 * pad).ceil() as usize + 2;
        let height = (b.size.height + 2.0 * pad).ceil() as usize + 2;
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
        if fake_bold {
            CGContext::set_text_drawing_mode(Some(&ctx), objc2_core_graphics::CGTextDrawingMode::FillStroke);
            CGContext::set_rgb_stroke_color(Some(&ctx), 1.0, 1.0, 1.0, 1.0);
            CGContext::set_line_width(Some(&ctx), self.bold_stroke);
        }
        // Baseline at (pad - b.x, pad - b.y) in the bottom-up bitmap space, rounded up to a
        // whole pixel: the pen starts on the pixel grid, as macOS draws text, so stems land on
        // pixels instead of spreading over two.
        let (ox, oy) = ((pad - b.origin.x).ceil(), (pad - b.origin.y).ceil());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(r: &Raster) -> u64 {
        r.bgra.as_chunks::<4>().0.iter().map(|p| u64::from(p[3])).sum()
    }

    #[test]
    fn a_cell_is_as_wide_as_a_letter() {
        // Monaco 12 on Retina advances 14.4 px; a cell of 14 made m run into m.
        for (name, size) in [("Monaco", 12.0), ("Menlo", 13.0), ("Menlo", 12.0)] {
            let f = Fonts::load(name, size, 2.0);
            let advance = advance_of(&f.variants[0], 'm');
            assert!(f.cell_w as CGFloat >= advance - 0.05, "{name} {size}: cell {} for advance {advance}", f.cell_w);
        }
        assert_eq!(Fonts::load("Monaco", 12.0, 2.0).cell_w, 15.0);
    }

    #[test]
    fn a_family_without_bold_still_draws_bold_heavier() {
        // Monaco has no bold face: bold text drew exactly as regular.
        let monaco = Fonts::load("Monaco", 12.0, 2.0);
        assert_eq!(monaco.fake_bold, [false, true, false, true]);
        let sum = |variant| -> u64 {
            "MWiea0".chars().map(|c| ink(&monaco.rasterize(&c.to_string(), variant).unwrap())).sum()
        };
        let (regular, bold) = (sum(0), sum(BOLD));
        // A real bold of Menlo is 1.27 times as heavy.
        assert!(bold * 100 > regular * 120, "bold {bold} against regular {regular}");
        // A family with a bold face uses it as it is.
        assert_eq!(Fonts::load("Menlo", 12.0, 2.0).fake_bold, [false; VARIANTS]);
    }
}
