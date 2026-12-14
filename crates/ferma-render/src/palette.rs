//! FR-WIN-7: the command palette's picture, drawn whole on the CPU with Core Graphics and Core
//! Text off the main thread, for a Core Animation layer of its own (as the notices,
//! ADR-0019). The terminal's frames never draw it; typing makes a new picture, not a frame.

use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo};
use objc2_core_text::{CTFont, CTFontUIFontType, CTLine};
use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef};

use crate::Rgba;
use crate::notice::{attributed, fill, lines, rect, rgb, rounded, width_of};

/// A row of the list as the picture shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteRow {
    /// A group's title (only `name` is drawn), else a command.
    pub header: bool,
    pub name: String,
    /// The characters of `name` the query matched, drawn in the accent.
    pub lit: Option<(usize, usize)>,
    pub detail: String,
    pub shortcut: String,
    pub selected: bool,
}

/// What the picture shows. Owned: it goes to the thread that draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteSpec {
    pub query: String,
    /// What an input method is composing, after the query, underlined.
    pub marked: String,
    pub placeholder: String,
    pub rows: Vec<PaletteRow>,
    /// Said in place of the rows when there are none.
    pub nothing: String,
    pub footer_left: String,
    pub footer_right: String,
    pub dark: bool,
    pub card: Rgba,
    pub text: Rgba,
    pub dim: Rgba,
    pub accent: Rgba,
    pub selection: Rgba,
    /// Width of the card in points, and pixels a point.
    pub width: f64,
    pub scale: f64,
}

/// The picture and where its parts are, in points from its top left. The card sits inside
/// the picture at `card` (its shadow is around it).
pub struct PalettePicture {
    pub surface: Surface,
    pub width: f64,
    pub height: f64,
    pub card: objc2_core_foundation::CGRect,
    /// The caret's top left (an input method shows its candidates there).
    pub caret: (f64, f64),
    /// One per row of the spec, in its order.
    pub rows: Vec<objc2_core_foundation::CGRect>,
}

/// The picture's pixels in a surface the render server shows as they are: a CGImage on a
/// layer is copied by Core Animation into memory of its own, which malloc then keeps after the
/// palette closes (measured: 11.7 MB, "Malloc Large (empty)"). A surface goes, with its memory,
/// when the layer and this hold it no more.
pub struct Surface(pub CFRetained<IOSurfaceRef>);

// SAFETY: IOSurface is thread-safe (IOSurface.h); the picture is drawn on one thread, locked,
// then only read by the render server after it is handed to the main thread.
unsafe impl Send for Surface {}

/// A surface of `w`×`h` pixels, 32-bit BGRA with alpha first, premultiplied.
fn surface(w: usize, h: usize) -> Option<CFRetained<IOSurfaceRef>> {
    let num = |v: i64| CFNumber::new_i64(v);
    let (wn, hn, bn, fmt) = (num(w as i64), num(h as i64), num(4), num(0x4247_5241)); // 'BGRA'
    // SAFETY: static IOSurface keys; CFNumber values as the keys document.
    unsafe {
        let keys: [&CFString; 4] = [
            objc2_io_surface::kIOSurfaceWidth,
            objc2_io_surface::kIOSurfaceHeight,
            objc2_io_surface::kIOSurfaceBytesPerElement,
            objc2_io_surface::kIOSurfacePixelFormat,
        ];
        let values: [&CFType; 4] = [wn.as_ref(), hn.as_ref(), bn.as_ref(), fmt.as_ref()];
        let props = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        IOSurfaceRef::new(props.as_opaque())
    }
}

/// Room around the card in the picture (none: the layer casts the shadow, from its path).
pub const SHADOW: f64 = 0.0;
pub const RADIUS: f64 = 12.0;
const FIELD_H: f64 = 50.0;
const ROW_H: f64 = 34.0;
const HEADER_H: f64 = 26.0;
const FOOTER_H: f64 = 30.0;
const LIST_PAD: f64 = 6.0;
const INSET: f64 = 18.0;

struct Fonts {
    field: CFRetained<CTFont>,
    name: CFRetained<CTFont>,
    lit: CFRetained<CTFont>,
    small: CFRetained<CTFont>,
    header: CFRetained<CTFont>,
}

fn fonts() -> Option<Fonts> {
    // SAFETY: CoreText makes the system UI fonts; no language is given.
    unsafe {
        Some(Fonts {
            field: CTFont::new_ui_font_for_language(CTFontUIFontType::System, 16.0, None)?,
            // The sizes of the notices' fonts (13 and 12): Core Text's caches serve both.
            name: CTFont::new_ui_font_for_language(CTFontUIFontType::System, 13.0, None)?,
            lit: CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, 13.0, None)?,
            small: CTFont::new_ui_font_for_language(CTFontUIFontType::System, 12.0, None)?,
            header: CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, 11.0, None)?,
        })
    }
}

/// One line of `text`, cut with "…" to `width` points.
fn line(text: &str, font: &CTFont, width: f64) -> Option<CFRetained<CTLine>> {
    if text.is_empty() || width <= 0.0 {
        return None;
    }
    lines(text, font, width, 1).into_iter().next()
}

fn plain(text: &str, font: &CTFont) -> Option<CFRetained<CTLine>> {
    if text.is_empty() {
        return None;
    }
    // SAFETY: a valid attributed string.
    attributed(text, font).map(|a| unsafe { CTLine::with_attributed_string(&a) })
}

/// The height of the card for `rows` (titles and commands).
pub fn card_height(rows: &[PaletteRow]) -> f64 {
    let list: f64 =
        if rows.is_empty() { ROW_H * 1.5 } else { rows.iter().map(|r| if r.header { HEADER_H } else { ROW_H }).sum() };
    FIELD_H + LIST_PAD * 2.0 + list + FOOTER_H
}

/// Draws the palette of `spec`. Thread-safe: Core Graphics and Core Text only.
pub fn palette_picture(spec: &PaletteSpec) -> Option<PalettePicture> {
    let f = fonts()?;
    let (cw, ch) = (spec.width, card_height(&spec.rows));
    let (w, h) = (cw + 2.0 * SHADOW, ch + 2.0 * SHADOW);
    let s = spec.scale;
    let (pw, ph) = ((w * s).round() as usize, (h * s).round() as usize);
    if pw == 0 || ph == 0 || pw > 4096 || ph > 4096 {
        return None;
    }
    let space = CGColorSpace::new_device_rgb()?;
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    let pixels = surface(pw, ph)?;
    // SAFETY: a new surface, not yet shown anywhere; no seed is asked for.
    if unsafe { pixels.lock(IOSurfaceLockOptions::empty(), std::ptr::null_mut()) } != 0 {
        return None;
    }
    let (base, row) = (pixels.base_address(), pixels.bytes_per_row());
    // SAFETY: the context draws into the locked surface, which outlives it (it is dropped
    // before the unlock); sizes are bounded above.
    let ctx = unsafe { CGBitmapContextCreate(base.as_ptr(), pw, ph, 8, row, Some(&space), info) };
    let Some(ctx) = ctx else {
        // SAFETY: locked above.
        unsafe { pixels.unlock(IOSurfaceLockOptions::empty(), std::ptr::null_mut()) };
        return None;
    };
    let c = &*ctx;
    CGContext::scale_ctm(Some(c), s, s);
    // Drawing goes from the bottom (Core Graphics); `top` turns a y from the top into it.
    let top = |y: f64, hh: f64| h - y - hh;
    let (x0, y0) = (SHADOW, SHADOW);
    let ink = |cc: [f64; 4]| CGContext::set_rgb_fill_color(Some(c), cc[0], cc[1], cc[2], cc[3]);
    let (text_c, dim_c, accent_c) = (rgb(spec.text, 1.0), rgb(spec.dim, 1.0), rgb(spec.accent, 1.0));
    let (border, rule) = if spec.dark {
        ([1.0, 1.0, 1.0, 0.16], [1.0, 1.0, 1.0, 0.10])
    } else {
        ([0.0, 0.0, 0.0, 0.14], [0.0, 0.0, 0.0, 0.08])
    };
    // The card: a hairline border under its surface (the layer casts the shadow).
    fill(c, &rounded(rect(x0, top(y0, ch), cw, ch), RADIUS), border);
    let hair = 1.0 / s.max(1.0);
    let surface = rgb(spec.card, 1.0);
    fill(c, &rounded(rect(x0 + hair, top(y0, ch) + hair, cw - 2.0 * hair, ch - 2.0 * hair), RADIUS - hair), surface);
    // The field: the query (or what it is for), what is being composed, the caret.
    let fx = x0 + INSET;
    let field_w = cw - 2.0 * INSET;
    let base = |y: f64, hh: f64, font_h: f64| top(y, hh) + (hh - font_h) / 2.0 + 3.0;
    let mut x = fx;
    if spec.query.is_empty() && spec.marked.is_empty() {
        if let Some(l) = line(&spec.placeholder, &f.field, field_w - 6.0) {
            ink(dim_c);
            // Past the caret, which stands at the start of an empty field.
            CGContext::set_text_position(Some(c), fx + 6.0, base(y0, FIELD_H, 16.0));
            // SAFETY: drawing a valid line into a valid context.
            unsafe { l.draw(c) };
        }
    } else {
        if let Some(l) = plain(&spec.query, &f.field) {
            ink(text_c);
            CGContext::set_text_position(Some(c), x, base(y0, FIELD_H, 16.0));
            // SAFETY: as above.
            unsafe { l.draw(c) };
            x += width_of(&l);
        }
        if let Some(l) = plain(&spec.marked, &f.field) {
            ink(text_c);
            CGContext::set_text_position(Some(c), x, base(y0, FIELD_H, 16.0));
            // SAFETY: as above.
            unsafe { l.draw(c) };
            let mw = width_of(&l);
            ink(dim_c);
            CGContext::fill_rect(Some(c), rect(x, base(y0, FIELD_H, 16.0) - 3.0, mw, 1.0));
            x += mw;
        }
    }
    // The caret stays still: a blinking one would wake the window (NFR-IDLE-2).
    ink(accent_c);
    CGContext::fill_rect(Some(c), rect(x + 1.0, top(y0 + 15.0, 20.0), 1.5, 20.0));
    let caret = (x + 1.0, y0 + 15.0);
    ink(rule);
    CGContext::fill_rect(Some(c), rect(x0, top(y0 + FIELD_H, hair), cw, hair));
    // The rows.
    let mut y = y0 + FIELD_H + LIST_PAD;
    let mut out = Vec::with_capacity(spec.rows.len());
    let name_w = (cw * 0.42).round();
    if spec.rows.is_empty()
        && let Some(l) = line(&spec.nothing, &f.name, cw - 2.0 * INSET)
    {
        ink(dim_c);
        CGContext::set_text_position(Some(c), x0 + (cw - width_of(&l)) / 2.0, base(y, ROW_H * 1.5, 13.0));
        // SAFETY: as above.
        unsafe { l.draw(c) };
    }
    for r in &spec.rows {
        let rh = if r.header { HEADER_H } else { ROW_H };
        out.push(rect(x0, y, cw, rh));
        if r.header {
            if let Some(l) = line(&r.name, &f.header, cw - 2.0 * INSET) {
                ink(dim_c);
                CGContext::set_text_position(Some(c), x0 + INSET, top(y, rh) + 7.0);
                // SAFETY: as above.
                unsafe { l.draw(c) };
            }
            y += rh;
            continue;
        }
        if r.selected {
            fill(c, &rounded(rect(x0 + 6.0, top(y, rh), cw - 12.0, rh), 7.0), rgb(spec.selection, 1.0));
        }
        let by = base(y, rh, 13.0);
        // The shortcut at the right end, then the name and the detail in what is left.
        let mut right = x0 + cw - INSET;
        if let Some(l) = plain(&r.shortcut, &f.small) {
            let sw = width_of(&l);
            right -= sw;
            ink(dim_c);
            CGContext::set_text_position(Some(c), right, by);
            // SAFETY: as above.
            unsafe { l.draw(c) };
            right -= 14.0;
        }
        let nx = x0 + INSET;
        let name_room = (right - nx).min(name_w);
        let chars: Vec<char> = r.name.chars().collect();
        let (a, b) = r.lit.map_or((chars.len(), chars.len()), |(a, b)| (a.min(chars.len()), b.min(chars.len())));
        let parts: [(String, &CTFont, [f64; 4]); 3] = [
            (chars[..a].iter().collect(), &f.name, text_c),
            (chars[a..b].iter().collect(), &f.lit, accent_c),
            (chars[b..].iter().collect(), &f.name, text_c),
        ];
        let mut px = nx;
        for (i, (part, font, color)) in parts.iter().enumerate() {
            let room = nx + name_room - px;
            // Only the last piece that shows is cut with "…".
            let l = if i == 2 || px + plain(part, font).map_or(0.0, |l| width_of(&l)) > nx + name_room {
                line(part, font, room)
            } else {
                plain(part, font)
            };
            let Some(l) = l else { continue };
            ink(*color);
            CGContext::set_text_position(Some(c), px, by);
            // SAFETY: as above.
            unsafe { l.draw(c) };
            px += width_of(&l);
            if px >= nx + name_room {
                break;
            }
        }
        let dx = nx + name_w + 14.0;
        if let Some(l) = line(&r.detail, &f.small, right - dx) {
            ink(dim_c);
            CGContext::set_text_position(Some(c), dx, by);
            // SAFETY: as above.
            unsafe { l.draw(c) };
        }
        y += rh;
    }
    // The footer.
    let fy = y0 + ch - FOOTER_H;
    ink(rule);
    CGContext::fill_rect(Some(c), rect(x0, top(fy, hair), cw, hair));
    let mut right = x0 + cw - INSET;
    if let Some(l) = plain(&spec.footer_right, &f.small) {
        right -= width_of(&l);
        ink(dim_c);
        CGContext::set_text_position(Some(c), right, base(fy, FOOTER_H, 12.0));
        // SAFETY: as above.
        unsafe { l.draw(c) };
        right -= 14.0;
    }
    if let Some(l) = line(&spec.footer_left, &f.small, right - (x0 + INSET)) {
        ink(dim_c);
        CGContext::set_text_position(Some(c), x0 + INSET, base(fy, FOOTER_H, 12.0));
        // SAFETY: as above.
        unsafe { l.draw(c) };
    }
    drop(f);
    CGContext::flush(Some(c));
    drop(ctx);
    // SAFETY: locked above; the drawing is done.
    unsafe { pixels.unlock(IOSurfaceLockOptions::empty(), std::ptr::null_mut()) };
    Some(PalettePicture { surface: Surface(pixels), width: w, height: h, card: rect(x0, y0, cw, ch), caret, rows: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(rows: Vec<PaletteRow>) -> PaletteSpec {
        PaletteSpec {
            query: "set".into(),
            marked: String::new(),
            placeholder: "Type a command or a tab…".into(),
            rows,
            nothing: "No command matches".into(),
            footer_left: "↑↓ select".into(),
            footer_right: "8 results".into(),
            dark: true,
            card: Rgba::rgb(42, 42, 42),
            text: Rgba::rgb(236, 236, 236),
            dim: Rgba::rgb(154, 154, 154),
            accent: Rgba::rgb(134, 196, 247),
            selection: Rgba::rgb(62, 81, 110),
            width: 640.0,
            scale: 2.0,
        }
    }

    #[test]
    fn rows_are_where_the_picture_says() {
        let row = |name: &str, header: bool, selected: bool| PaletteRow {
            header,
            name: name.into(),
            lit: (!header).then_some((0, 3)),
            detail: "a detail long enough to be cut somewhere along the way of the row".into(),
            shortcut: if header { String::new() } else { "⌘,".into() },
            selected,
        };
        let s =
            spec(vec![row("Ferma", true, false), row("Settings…", false, true), row("Settings: Shell", false, false)]);
        let p = palette_picture(&s).expect("a picture");
        assert_eq!(p.rows.len(), 3);
        assert_eq!(p.card.size.width, 640.0);
        assert_eq!(p.card.size.height, card_height(&s.rows));
        assert_eq!(p.width, 640.0 + 2.0 * SHADOW);
        // Rows follow each other down the card, a title lower than a command.
        assert_eq!(p.rows[1].origin.y, p.rows[0].origin.y + HEADER_H);
        assert_eq!(p.rows[2].origin.y, p.rows[1].origin.y + ROW_H);
        assert!(p.rows[2].origin.y + ROW_H <= p.card.origin.y + p.card.size.height - FOOTER_H);
        // No rows: one line saying so; a name with letters out of any range is drawn whole.
        assert!(palette_picture(&spec(Vec::new())).is_some());
        let mut odd = row("Ёлка 🎄 tab", false, false);
        odd.lit = Some((5, 99));
        assert!(palette_picture(&spec(vec![odd])).is_some());
    }
}
