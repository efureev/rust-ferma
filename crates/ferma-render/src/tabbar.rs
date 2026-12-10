//! The tab bar in the title bar (ADR-0020): its parts drawn on the CPU with Core Graphics and
//! Core Text in the system font, off the main thread, each for a Core Animation layer of its
//! own. The frames of the terminal never draw them; their grounds are the layers' colours.

use objc2_core_foundation::{CFRetained, CGFloat};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo,
};
use objc2_core_text::{CTFont, CTFontUIFontType, CTLine, CTLineTruncationType};

use crate::Rgba;
use crate::notice::{attributed, fill, rect, rgb, rounded, stroke, width_of};

/// The height of the bar in points: the title bar's place, the window buttons centred in it.
pub const BAR: f64 = 38.0;
/// Inside a tab: room on the left, on the right, for its close button, between parts.
pub const TAB_PAD_LEFT: f64 = 12.0;
pub const TAB_PAD_RIGHT: f64 = 8.0;
pub const TAB_CLOSE: f64 = 16.0;
/// The part of a tab a click closes it in: its close button and a little round it.
pub const TAB_CLOSE_ROOM: f64 = TAB_PAD_RIGHT + TAB_CLOSE + 2.0;
/// A tab narrower than this shows no ⌘ number: its title needs the room.
pub const NUMBER_MIN_WIDTH: f64 = 150.0;
const TAB_GAP: f64 = 7.0;
const TITLE_SIZE: f64 = 12.5;
const SMALL_SIZE: f64 = 11.0;

/// A tab's name being typed (FR-TAB-6): a field in the tab.
#[derive(Clone, Debug, PartialEq)]
pub struct EditSpec {
    pub text: String,
    /// The whole name is selected: typing replaces it.
    pub selected: bool,
    pub ground: Rgba,
    pub border: Rgba,
    pub selection: Rgba,
}

/// What a tab shows; its ground and close button are layers of their own. Owned: it goes to
/// the thread that draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct TabSpec {
    /// The status mark (○ ● ◆ ▲ ✓) and its colour.
    pub mark: &'static str,
    pub mark_color: Rgba,
    pub title: String,
    pub title_color: Rgba,
    /// The number of Cmd+1…9, when it has one.
    pub number: Option<usize>,
    pub number_color: Rgba,
    /// The tab in front: its title in the emphasized system font.
    pub strong: bool,
    /// Room is kept for the close button (the tab in front, where it always shows); on
    /// another tab it shows over the number under the pointer.
    pub close_room: bool,
    pub edit: Option<EditSpec>,
    /// Size in points, and pixels a point.
    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

/// An icon of the bar's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarIcon {
    /// All the sessions, of every window.
    Sessions,
    Plus,
    Chevron,
    Close,
}

fn font(size: f64, strong: bool) -> Option<CFRetained<CTFont>> {
    let kind = if strong { CTFontUIFontType::EmphasizedSystem } else { CTFontUIFontType::System };
    // SAFETY: CoreText makes the system UI font; no language is given.
    unsafe { CTFont::new_ui_font_for_language(kind, size, None) }
}

fn line(text: &str, f: &CTFont) -> Option<CFRetained<CTLine>> {
    let a = attributed(text, f)?;
    // SAFETY: a valid attributed string.
    Some(unsafe { CTLine::with_attributed_string(&a) })
}

/// `l` cut to `width` points with "…" (at its end, or its start for a name being typed).
fn fit(l: CFRetained<CTLine>, width: f64, f: &CTFont, from_start: bool) -> CFRetained<CTLine> {
    if width_of(&l) <= width {
        return l;
    }
    let Some(token) = line("…", f) else { return l };
    let kind = if from_start { CTLineTruncationType::Start } else { CTLineTruncationType::End };
    // SAFETY: valid lines; a token wider than `width` gives None.
    unsafe { l.truncated_line(width.max(0.0), kind, Some(&token)) }.unwrap_or(l)
}

/// Ascent and descent of a line.
fn metrics(l: &CTLine) -> (f64, f64) {
    let (mut a, mut d): (CGFloat, CGFloat) = (0.0, 0.0);
    // SAFETY: a valid line; the out pointers are to live locals.
    unsafe { l.typographic_bounds(&mut a, &mut d, std::ptr::null_mut()) };
    (a, d)
}

/// A bitmap context of `w` × `h` points at `scale`, drawing in points from the bottom.
fn context(w: f64, h: f64, scale: f64) -> Option<CFRetained<CGContext>> {
    let (pw, ph) = ((w * scale).round() as usize, (h * scale).round() as usize);
    if pw == 0 || ph == 0 || pw > 4096 || ph > 1024 {
        return None;
    }
    let space = CGColorSpace::new_device_rgb()?;
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    // SAFETY: a null buffer makes the context own its memory; sizes are bounded above.
    let ctx = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), pw, ph, 8, 0, Some(&space), info) }?;
    CGContext::scale_ctm(Some(&ctx), scale, scale);
    Some(ctx)
}

fn draw_at(c: &CGContext, l: &CTLine, x: f64, baseline: f64, color: Rgba) {
    let k = rgb(color, 1.0);
    CGContext::set_rgb_fill_color(Some(c), k[0], k[1], k[2], k[3]);
    CGContext::set_text_position(Some(c), x, baseline);
    // SAFETY: drawing a valid line into a valid context.
    unsafe { l.draw(c) };
}

/// The baseline that centres a line of these metrics in `h`.
fn centred(h: f64, (a, d): (f64, f64)) -> f64 {
    ((h - (a + d)) / 2.0 + d).round()
}

/// Draws a tab's mark, title and number (or its name being typed) on a clear ground, leaving
/// room for the close button on the right. Thread-safe: Core Graphics and Core Text only.
pub fn tab_picture(s: &TabSpec) -> Option<CFRetained<CGImage>> {
    let (w, h) = (s.width, s.height);
    let ctx = context(w, h, s.scale)?;
    let c = &*ctx;
    let small = font(SMALL_SIZE, false)?;
    let mark = line(s.mark, &small)?;
    let mark_w = width_of(&mark).ceil();
    let mut x = TAB_PAD_LEFT;
    if !s.mark.trim().is_empty() {
        draw_at(c, &mark, x, centred(h, metrics(&mark)), s.mark_color);
    }
    x += mark_w + TAB_GAP;
    let right = if s.close_room { w - TAB_PAD_RIGHT - TAB_CLOSE - TAB_GAP } else { w - TAB_PAD_RIGHT - 2.0 };
    let title_font = font(TITLE_SIZE, s.strong)?;
    if let Some(e) = &s.edit {
        // A field from after the mark to the close button's place.
        let (fx, fh) = (x - 5.0, 22.0);
        let fw = (w - TAB_PAD_RIGHT - fx).max(20.0);
        let fy = ((h - fh) / 2.0).round();
        fill(c, &rounded(rect(fx - 2.0, fy - 2.0, fw + 4.0, fh + 4.0), 7.0), rgb(e.border, 0.28));
        fill(c, &rounded(rect(fx, fy, fw, fh), 5.0), rgb(e.border, 1.0));
        let hair = 1.0;
        fill(c, &rounded(rect(fx + hair, fy + hair, fw - 2.0 * hair, fh - 2.0 * hair), 4.0), rgb(e.ground, 1.0));
        let room = fw - 12.0 - 2.0;
        let text = fit(line(&e.text, &title_font)?, room, &title_font, true);
        let tw = width_of(&text).min(room);
        let base = centred(h, metrics(&text));
        if e.selected && !e.text.is_empty() {
            fill(c, &rounded(rect(fx + 5.0, fy + 3.0, tw + 2.0, fh - 6.0), 2.0), rgb(e.selection, 1.0));
        }
        draw_at(c, &text, fx + 6.0, base, s.title_color);
        if !e.selected {
            let k = rgb(s.title_color, 1.0);
            let cx = (fx + 6.0 + tw + 1.0).round() + 0.5;
            stroke(c, &[(cx, fy + 4.0), (cx, fy + fh - 4.0)], k, 1.0);
        }
    } else {
        let mut end = right;
        if let Some(n) = s.number.filter(|_| w >= NUMBER_MIN_WIDTH) {
            let num = line(&format!("⌘{n}"), &small)?;
            let nw = width_of(&num).ceil();
            draw_at(c, &num, right - nw, centred(h, metrics(&num)), s.number_color);
            end = right - nw - TAB_GAP;
        }
        let room = (end - x).max(0.0);
        let title = fit(line(&s.title, &title_font)?, room, &title_font, false);
        let tw = width_of(&title).min(room);
        draw_at(c, &title, (x + (room - tw) / 2.0).round(), centred(h, metrics(&title)), s.title_color);
    }
    CGBitmapContextCreateImage(Some(c))
}

/// An icon of the bar, `size` points square, on a clear ground.
pub fn icon_picture(icon: BarIcon, color: Rgba, size: f64, scale: f64) -> Option<CFRetained<CGImage>> {
    let ctx = context(size, size, scale)?;
    let c = &*ctx;
    let k = rgb(color, 1.0);
    let m = size / 2.0;
    match icon {
        BarIcon::Sessions => {
            // Four rounded squares.
            let (s, g) = (5.0, 2.0);
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let x = m + if dx < 0.0 { -g / 2.0 - s } else { g / 2.0 };
                let y = m + if dy < 0.0 { -g / 2.0 - s } else { g / 2.0 };
                CGContext::add_path(Some(c), Some(&rounded(rect(x + 0.5, y + 0.5, s - 1.0, s - 1.0), 1.3)));
            }
            CGContext::set_rgb_stroke_color(Some(c), k[0], k[1], k[2], k[3]);
            CGContext::set_line_width(Some(c), 1.3);
            CGContext::stroke_path(Some(c));
        }
        BarIcon::Plus => {
            stroke(c, &[(m, m - 5.0), (m, m + 5.0)], k, 1.6);
            stroke(c, &[(m - 5.0, m), (m + 5.0, m)], k, 1.6);
        }
        BarIcon::Chevron => stroke(c, &[(m - 2.5, m + 1.2), (m, m - 1.3), (m + 2.5, m + 1.2)], k, 1.4),
        BarIcon::Close => {
            let d = 3.0;
            stroke(c, &[(m - d, m - d), (m + d, m + d)], k, 1.3);
            stroke(c, &[(m + d, m - d), (m - d, m + d)], k, 1.3);
        }
    }
    CGBitmapContextCreateImage(Some(c))
}

/// A pill of runs of text in their colours on `ground` (its ends round), `height` points
/// high; with its width in points. A clear ground draws no pill, only the text.
pub fn pill_picture(
    runs: &[(String, Rgba)],
    ground: Rgba,
    height: f64,
    scale: f64,
) -> Option<(CFRetained<CGImage>, f64)> {
    let f = font(12.0, false)?;
    let lines: Vec<CFRetained<CTLine>> = runs.iter().filter_map(|(t, _)| line(t, &f)).collect();
    let gap = 5.0;
    let text_w: f64 =
        lines.iter().map(|l| width_of(l).ceil()).sum::<f64>() + gap * (lines.len().saturating_sub(1)) as f64;
    let w = (text_w + 18.0).ceil();
    let ctx = context(w, height, scale)?;
    let c = &*ctx;
    if ground.0[3] > 0 {
        fill(c, &rounded(rect(0.0, 0.0, w, height), height / 2.0), rgb(ground, f64::from(ground.0[3]) / 255.0));
    }
    let mut x = 9.0;
    for (l, (_, color)) in lines.iter().zip(runs) {
        draw_at(c, l, x, centred(height, metrics(l)), *color);
        x += width_of(l).ceil() + gap;
    }
    Some((CGBitmapContextCreateImage(Some(c))?, w))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(title: &str, width: f64) -> TabSpec {
        TabSpec {
            mark: "●",
            mark_color: Rgba::rgb(0x61, 0xaf, 0xef),
            title: title.into(),
            title_color: Rgba::rgb(0xd8, 0xd8, 0xd8),
            number: Some(1),
            number_color: Rgba::rgb(0x5c, 0x63, 0x70),
            strong: true,
            close_room: true,
            edit: None,
            width,
            height: BAR,
            scale: 2.0,
        }
    }

    #[test]
    fn a_tab_is_drawn_at_its_size_whatever_its_title() {
        for title in ["ferma", "", &"a very long title of a tab ".repeat(20), "🇷🇺 папка — zsh"] {
            let p = tab_picture(&spec(title, 120.0)).expect("a picture");
            assert_eq!((CGImage::width(Some(&p)), CGImage::height(Some(&p))), (240, 76), "{title}");
        }
        let edit = TabSpec {
            edit: Some(EditSpec {
                text: "build".into(),
                selected: true,
                ground: Rgba::rgb(0x1e, 0x1e, 0x1e),
                border: Rgba::rgb(0x61, 0xaf, 0xef),
                selection: Rgba::rgb(0x3e, 0x51, 0x6e),
            }),
            ..spec("x", 176.0)
        };
        assert!(tab_picture(&edit).is_some());
    }

    #[test]
    fn a_pill_is_as_wide_as_its_text() {
        let short = pill_picture(
            &[("●".into(), Rgba::rgb(1, 2, 3)), ("1".into(), Rgba::rgb(1, 2, 3))],
            Rgba([9, 9, 9, 255]),
            24.0,
            2.0,
        )
        .unwrap();
        let long = pill_picture(
            &[("●".into(), Rgba::rgb(1, 2, 3)), ("12 in background".into(), Rgba::rgb(1, 2, 3))],
            Rgba([9, 9, 9, 255]),
            24.0,
            2.0,
        )
        .unwrap();
        assert!(long.1 > short.1 + 40.0, "{} {}", long.1, short.1);
        assert_eq!(CGImage::height(Some(&short.0)), 48);
    }
}
