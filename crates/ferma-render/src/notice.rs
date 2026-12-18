//! In-window notices (ADR-0019): a card drawn whole on the CPU with Core Graphics and Core
//! Text in the system font, off the main thread, for a Core Animation layer of its own. The
//! frames of the terminal never draw it; its motion is Core Animation's.

use objc2_core_foundation::{
    CFAttributedString, CFDictionary, CFRange, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGLineCap, CGLineJoin, CGPath,
};
use objc2_core_text::{CTFont, CTFontUIFontType, CTLine, CTTypesetter};

use crate::Rgba;

/// The mark in the round icon of a notice: what kind of news it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeIcon {
    /// Something goes on (a spinner turns over this ring: a layer of its own).
    Progress,
    Done,
    Info,
    Warning,
    Error,
    Offer,
    Shield,
}

/// What a card shows. Owned: it goes to the thread that draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct NoticeSpec {
    pub title: String,
    pub body: String,
    pub icon: NoticeIcon,
    /// The colour of the status: the icon, the main button.
    pub status: Rgba,
    pub dark: bool,
    /// The theme's colours of a card, its title and its text (ADR-0019).
    pub card: Rgba,
    pub title_color: Rgba,
    pub text_color: Rgba,
    /// Labels; the first one is the main button when `primary`.
    pub buttons: Vec<String>,
    pub primary: bool,
    /// The button that goes first when they do not all fit; otherwise the last ones go.
    pub spare: Option<usize>,
    pub close: bool,
    /// Width in points, and pixels a point.
    pub width: f64,
    pub scale: f64,
}

/// A card's picture and where its parts are, in points from its top left.
pub struct NoticePicture {
    pub image: CFRetained<CGImage>,
    pub width: f64,
    pub height: f64,
    pub buttons: Vec<CGRect>,
    pub close: Option<CGRect>,
    pub icon: CGRect,
}

const PAD: f64 = 12.0;
const ICON: f64 = 28.0;
const GAP: f64 = 11.0;
const RADIUS: f64 = 14.0;
const TITLE_SIZE: f64 = 13.0;
const BODY_SIZE: f64 = 12.0;
const TITLE_LINE: f64 = 17.0;
const BODY_LINE: f64 = 16.0;
const BUTTON_H: f64 = 24.0;
const BUTTON_PAD: f64 = 11.0;
const BUTTON_GAP: f64 = 8.0;
const CLOSE: f64 = 18.0;

struct Fonts {
    title: CFRetained<CTFont>,
    body: CFRetained<CTFont>,
}

fn fonts() -> Option<Fonts> {
    // SAFETY: CoreText makes the system UI font; no language is given.
    unsafe {
        let title = CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, TITLE_SIZE, None)?;
        let body = CTFont::new_ui_font_for_language(CTFontUIFontType::System, BODY_SIZE, None)?;
        Some(Fonts { title, body })
    }
}

/// `text` in `font`, its colour taken from the context (set before drawing).
pub(crate) fn attributed(text: &str, font: &CTFont) -> Option<CFRetained<CFAttributedString>> {
    let string = CFString::from_str(text);
    // SAFETY: static CoreText keys; the values are the CF objects the keys document.
    unsafe {
        let keys: [&CFString; 2] =
            [objc2_core_text::kCTFontAttributeName, objc2_core_text::kCTForegroundColorFromContextAttributeName];
        let font_obj: &CFType = font.as_ref();
        let yes: &CFType = objc2_core_foundation::kCFBooleanTrue?.as_ref();
        let attrs = CFDictionary::<CFString, CFType>::from_slices(&keys, &[font_obj, yes]);
        CFAttributedString::new(None, Some(&string), Some(attrs.as_opaque()))
    }
}

/// `text` broken into lines of at most `width` points, at most `max` of them; the last one
/// ends in "…" when text is left over.
pub(crate) fn lines(text: &str, font: &CTFont, width: f64, max: usize) -> Vec<CFRetained<CTLine>> {
    let mut out = Vec::new();
    let Some(attr) = attributed(text, font) else { return out };
    let total = text.encode_utf16().count() as isize;
    // SAFETY: a valid attributed string; ranges stay within its length.
    unsafe {
        let ts = CTTypesetter::with_attributed_string(&attr);
        let mut start = 0isize;
        while start < total && out.len() < max {
            let mut n = ts.suggest_line_break(start, width).max(1);
            let last = out.len() + 1 == max && start + n < total;
            if last {
                // The rest does not fit: this line ends in an ellipsis.
                // By characters, not UTF-16 units: an emoji is never cut in half.
                let units: Vec<u16> = text.encode_utf16().skip(start as usize).take(n as usize).collect();
                let mut shown: Vec<char> =
                    String::from_utf16_lossy(&units).chars().filter(|&c| c != '\u{fffd}').collect();
                loop {
                    let s: String = shown.iter().collect();
                    let s = format!("{}…", s.trim_end());
                    if let Some(a) = attributed(&s, font) {
                        let line = CTLine::with_attributed_string(&a);
                        if line.typographic_bounds(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
                            <= width
                            || shown.len() <= 1
                        {
                            out.push(line);
                            break;
                        }
                    }
                    shown.pop();
                }
                n = total - start;
            } else {
                out.push(ts.line(CFRange { location: start, length: n }));
            }
            start += n;
        }
    }
    out
}

pub(crate) fn width_of(line: &CTLine) -> f64 {
    // SAFETY: a valid line; null pointers ask for no metrics.
    unsafe { line.typographic_bounds(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) }
}

pub(crate) fn rounded(rect: CGRect, r: f64) -> CFRetained<CGPath> {
    // SAFETY: no transform; the radius is under half of either side.
    unsafe {
        CGPath::with_rounded_rect(rect, r.min(rect.size.width / 2.0), r.min(rect.size.height / 2.0), std::ptr::null())
    }
}

pub(crate) fn fill(ctx: &CGContext, path: &CGPath, c: [f64; 4]) {
    CGContext::add_path(Some(ctx), Some(path));
    CGContext::set_rgb_fill_color(Some(ctx), c[0], c[1], c[2], c[3]);
    CGContext::fill_path(Some(ctx));
}

pub(crate) fn rgb(c: Rgba, alpha: f64) -> [f64; 4] {
    [f64::from(c.0[0]) / 255.0, f64::from(c.0[1]) / 255.0, f64::from(c.0[2]) / 255.0, alpha]
}

pub(crate) fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

/// Draws the card of `spec`. Thread-safe: Core Graphics and Core Text only.
pub fn notice_picture(spec: &NoticeSpec) -> Option<NoticePicture> {
    let f = fonts()?;
    let w = spec.width;
    let text_x = PAD + ICON + GAP;
    let text_w = (w - text_x - PAD - if spec.close { CLOSE + 4.0 } else { 0.0 }).max(40.0);
    let title = lines(&spec.title, &f.title, text_w, 2);
    let body = if spec.body.is_empty() { Vec::new() } else { lines(&spec.body, &f.body, text_w, 4) };
    let labels: Vec<CFRetained<CTLine>> = spec
        .buttons
        .iter()
        // SAFETY: a valid attributed string.
        .filter_map(|l| attributed(l, &f.body).map(|a| unsafe { CTLine::with_attributed_string(&a) }))
        .collect();
    let text_h =
        title.len() as f64 * TITLE_LINE + if body.is_empty() { 0.0 } else { 2.0 + body.len() as f64 * BODY_LINE };
    let buttons_h = if labels.is_empty() { 0.0 } else { 10.0 + BUTTON_H };
    let h = (PAD + (text_h + buttons_h).max(ICON) + PAD).ceil();
    let s = spec.scale;
    let (pw, ph) = ((w * s).round() as usize, (h * s).round() as usize);
    if pw == 0 || ph == 0 || pw > 4096 || ph > 2048 {
        return None;
    }
    let space = CGColorSpace::new_device_rgb()?;
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    // SAFETY: a null buffer makes the context own its memory; sizes are bounded above.
    let ctx = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), pw, ph, 8, 0, Some(&space), info) }?;
    let c = &*ctx;
    CGContext::scale_ctm(Some(c), s, s);
    // Drawing goes from the bottom (Core Graphics); `top` turns a y from the top into it.
    let top = |y: f64, hh: f64| h - y - hh;
    let (surface, title_c, body_c) = (rgb(spec.card, 0.98), rgb(spec.title_color, 1.0), rgb(spec.text_color, 1.0));
    let (border, second) = if spec.dark {
        ([1.0, 1.0, 1.0, 0.14], [1.0, 1.0, 1.0, 0.12])
    } else {
        ([0.0, 0.0, 0.0, 0.10], [0.0, 0.0, 0.0, 0.07])
    };
    // The card: a hairline border (the outer rounded rect) under the surface (inset by it).
    let hair = 1.0 / s.max(1.0);
    fill(c, &rounded(rect(0.0, 0.0, w, h), RADIUS), border);
    fill(c, &rounded(rect(hair, hair, w - 2.0 * hair, h - 2.0 * hair), RADIUS - hair), surface);
    // The icon: a round of the status colour, its mark in it.
    let icon = rect(PAD, PAD, ICON, ICON);
    let ic = rect(icon.origin.x, top(icon.origin.y, ICON), ICON, ICON);
    CGContext::add_ellipse_in_rect(Some(c), ic);
    CGContext::set_rgb_fill_color(
        Some(c),
        rgb(spec.status, 0.18)[0],
        rgb(spec.status, 0.18)[1],
        rgb(spec.status, 0.18)[2],
        0.18,
    );
    CGContext::fill_path(Some(c));
    draw_mark(c, spec.icon, spec.status, ic);
    // The text.
    let mut y = PAD;
    let ink = |cc: [f64; 4]| CGContext::set_rgb_fill_color(Some(c), cc[0], cc[1], cc[2], cc[3]);
    ink(title_c);
    for line in &title {
        CGContext::set_text_position(Some(c), text_x, top(y, TITLE_LINE) + 4.0);
        // SAFETY: drawing a valid line into a valid context.
        unsafe { line.draw(c) };
        y += TITLE_LINE;
    }
    if !body.is_empty() {
        y += 2.0;
        ink(body_c);
        for line in &body {
            CGContext::set_text_position(Some(c), text_x, top(y, BODY_LINE) + 4.0);
            // SAFETY: as above.
            unsafe { line.draw(c) };
            y += BODY_LINE;
        }
    }
    // The buttons, left to right.
    let mut buttons = Vec::new();
    if !labels.is_empty() {
        y += 10.0;
        let mut x = text_x;
        let wide = |l: &CFRetained<CTLine>| (width_of(l) + 2.0 * BUTTON_PAD).ceil();
        let all = labels.iter().map(wide).sum::<f64>() + BUTTON_GAP * (labels.len() - 1) as f64;
        let spare = spec.spare.filter(|_| x + all > w - PAD);
        for (i, label) in labels.iter().enumerate() {
            let bw = wide(label);
            if spare == Some(i) {
                // Nowhere, so that the others keep their numbers.
                buttons.push(rect(0.0, 0.0, 0.0, 0.0));
                continue;
            }
            // A button that would go past the card is left out (the first one always shows).
            if i > 0 && x + bw > w - PAD {
                break;
            }
            let r = rect(x, y, bw, BUTTON_H);
            let main = i == 0 && spec.primary;
            let ground = if main { rgb(spec.status, 1.0) } else { second };
            fill(c, &rounded(rect(x, top(y, BUTTON_H), bw, BUTTON_H), 7.0), ground);
            // Text on the status colour: dark on a light one (yellow), else white.
            // White or near black on the status colour, whichever reads better.
            let light =
                main && contrast(spec.status, Rgba::rgb(28, 28, 30)) > contrast(spec.status, Rgba::rgb(255, 255, 255));
            ink(if main { if light { [0.11, 0.11, 0.118, 1.0] } else { [1.0, 1.0, 1.0, 1.0] } } else { title_c });
            CGContext::set_text_position(Some(c), x + BUTTON_PAD, top(y, BUTTON_H) + 8.0);
            // SAFETY: as above.
            unsafe { label.draw(c) };
            buttons.push(r);
            x += bw + BUTTON_GAP;
        }
    }
    // The close button.
    let close = spec.close.then(|| {
        let r = rect(w - 9.0 - CLOSE, 9.0, CLOSE, CLOSE);
        let cr = rect(r.origin.x, top(r.origin.y, CLOSE), CLOSE, CLOSE);
        CGContext::add_ellipse_in_rect(Some(c), cr);
        CGContext::set_rgb_fill_color(Some(c), second[0], second[1], second[2], second[3] * 0.7);
        CGContext::fill_path(Some(c));
        let (cx, cy, d) = (cr.origin.x + CLOSE / 2.0, cr.origin.y + CLOSE / 2.0, 3.2);
        stroke(c, &[(cx - d, cy - d), (cx + d, cy + d)], body_c, 1.4);
        stroke(c, &[(cx + d, cy - d), (cx - d, cy + d)], body_c, 1.4);
        r
    });
    drop(f);
    let image = CGBitmapContextCreateImage(Some(c))?;
    Some(NoticePicture { image, width: w, height: h, buttons, close, icon })
}

/// WCAG contrast of two colours.
fn contrast(a: Rgba, b: Rgba) -> f64 {
    let lum = |c: Rgba| {
        let ch = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.0[0]) + 0.7152 * ch(c.0[1]) + 0.0722 * ch(c.0[2])
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

pub(crate) fn stroke(c: &CGContext, points: &[(f64, f64)], color: [f64; 4], width: f64) {
    CGContext::begin_path(Some(c));
    for (i, &(x, y)) in points.iter().enumerate() {
        if i == 0 {
            CGContext::move_to_point(Some(c), x, y);
        } else {
            CGContext::add_line_to_point(Some(c), x, y);
        }
    }
    CGContext::set_rgb_stroke_color(Some(c), color[0], color[1], color[2], color[3]);
    CGContext::set_line_width(Some(c), width);
    CGContext::set_line_cap(Some(c), CGLineCap::Round);
    CGContext::set_line_join(Some(c), CGLineJoin::Round);
    CGContext::stroke_path(Some(c));
}

/// The mark of `icon` in the round `r` (Core Graphics space: y up), 16 points across.
fn draw_mark(c: &CGContext, icon: NoticeIcon, status: Rgba, r: CGRect) {
    let col = rgb(status, 1.0);
    let (ox, oy) = (r.origin.x + (r.size.width - 16.0) / 2.0, r.origin.y + (r.size.height - 16.0) / 2.0);
    // Points of a 16×16 mark given from its top left, as the design draws them.
    let p = |x: f64, y: f64| (ox + x, oy + 16.0 - y);
    let dot = |x: f64, y: f64, rad: f64| {
        let (cx, cy) = p(x, y);
        CGContext::add_ellipse_in_rect(Some(c), rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad));
        CGContext::set_rgb_fill_color(Some(c), col[0], col[1], col[2], 1.0);
        CGContext::fill_path(Some(c));
    };
    match icon {
        NoticeIcon::Progress => {
            let (cx, cy) = p(8.0, 8.0);
            CGContext::add_ellipse_in_rect(Some(c), rect(cx - 6.0, cy - 6.0, 12.0, 12.0));
            CGContext::set_rgb_stroke_color(Some(c), col[0], col[1], col[2], 0.25);
            CGContext::set_line_width(Some(c), 2.0);
            CGContext::stroke_path(Some(c));
        }
        NoticeIcon::Done => stroke(c, &[p(3.5, 8.5), p(6.5, 11.5), p(12.5, 4.5)], col, 2.0),
        NoticeIcon::Info => {
            dot(8.0, 4.5, 1.2);
            stroke(c, &[p(8.0, 7.5), p(8.0, 12.5)], col, 2.0);
        }
        NoticeIcon::Warning => {
            stroke(c, &[p(8.0, 3.5), p(8.0, 9.0)], col, 2.0);
            dot(8.0, 12.0, 1.2);
        }
        NoticeIcon::Error => {
            stroke(c, &[p(4.5, 4.5), p(11.5, 11.5)], col, 2.0);
            stroke(c, &[p(11.5, 4.5), p(4.5, 11.5)], col, 2.0);
        }
        NoticeIcon::Offer => {
            stroke(c, &[p(8.0, 12.5), p(8.0, 3.5)], col, 2.0);
            stroke(c, &[p(4.0, 7.5), p(8.0, 3.5), p(12.0, 7.5)], col, 2.0);
        }
        NoticeIcon::Shield => stroke(
            c,
            &[
                p(8.0, 2.0),
                p(13.0, 4.0),
                p(13.0, 8.0),
                p(11.5, 11.5),
                p(8.0, 14.0),
                p(4.5, 11.5),
                p(3.0, 8.0),
                p(3.0, 4.0),
                p(8.0, 2.0),
            ],
            col,
            1.8,
        ),
    }
}

/// A spinner's arc, `size` points across at `scale`: the layer that turns over the ring of a
/// Progress icon (Core Animation turns it; nothing is drawn again).
pub fn spinner_picture(status: Rgba, size: f64, scale: f64) -> Option<CFRetained<CGImage>> {
    let px = (size * scale).round() as usize;
    let space = CGColorSpace::new_device_rgb()?;
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    // SAFETY: as in notice_picture.
    let ctx = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), px, px, 8, 0, Some(&space), info) }?;
    let c = &*ctx;
    CGContext::scale_ctm(Some(c), scale, scale);
    let col = rgb(status, 1.0);
    let m = size / 2.0;
    CGContext::begin_path(Some(c));
    // The ring of the Progress icon: radius 6 and a line of 2 points, around the middle of the
    // icon's round (`draw_mark`), whatever the round's size.
    CGContext::add_arc(Some(c), m, m, 6.0, std::f64::consts::FRAC_PI_2, 0.0, 1);
    CGContext::set_rgb_stroke_color(Some(c), col[0], col[1], col[2], 1.0);
    CGContext::set_line_width(Some(c), 2.0);
    CGContext::set_line_cap(Some(c), CGLineCap::Round);
    CGContext::stroke_path(Some(c));
    CGBitmapContextCreateImage(Some(c))
}

/// `image` over an opaque `ground`, as RGBA rows (top first): for snapshots and examples.
pub fn rgba_over(image: &CGImage, ground: [u8; 3]) -> Option<(usize, usize, Vec<u8>)> {
    let (w, h) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    let mut rgba = vec![0u8; w * h * 4];
    let space = CGColorSpace::new_device_rgb()?;
    // SAFETY: the buffer outlives the context and has w * 4 bytes per row.
    let ctx = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            w,
            h,
            8,
            w * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    let all = rect(0.0, 0.0, w as f64, h as f64);
    CGContext::set_rgb_fill_color(
        Some(&ctx),
        f64::from(ground[0]) / 255.0,
        f64::from(ground[1]) / 255.0,
        f64::from(ground[2]) / 255.0,
        1.0,
    );
    CGContext::fill_rect(Some(&ctx), all);
    CGContext::draw_image(Some(&ctx), all, Some(image));
    drop(ctx);
    Some((w, h, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spare_button_gives_its_room_first() {
        // FR-UPD-3, review: in a narrow window What's New took the place of Skip This Version.
        let offer = |width: f64, spare: Option<usize>| {
            let mut s = spec("Ferma 0.1.25 is out", "This is 0.1.24.", &["Update", "What's New", "Skip This Version"]);
            (s.width, s.spare) = (width, spare);
            let p = notice_picture(&s).unwrap();
            p.buttons.iter().map(|b| b.size.width > 0.0).collect::<Vec<_>>()
        };
        assert_eq!(offer(380.0, Some(1)), [true, true, true]);
        assert_eq!(offer(300.0, Some(1)), [true, false, true]);
        assert_eq!(offer(300.0, None), [true, true], "without it the last one goes");
        let mut s = spec("t", "", &["Update", "What's New", "Skip This Version"]);
        (s.width, s.spare) = (300.0, Some(1));
        let b = notice_picture(&s).unwrap().buttons;
        assert!((b[2].origin.x - (b[0].origin.x + b[0].size.width + BUTTON_GAP)).abs() < 0.01, "no hole in the row");
    }

    fn spec(title: &str, body: &str, buttons: &[&str]) -> NoticeSpec {
        NoticeSpec {
            title: title.into(),
            body: body.into(),
            icon: NoticeIcon::Warning,
            status: Rgba::rgb(0xff, 0x9f, 0x0a),
            dark: true,
            card: Rgba::rgb(0x31, 0x31, 0x31),
            title_color: Rgba::rgb(0xd8, 0xd8, 0xd8),
            text_color: Rgba::rgb(0xa6, 0xa6, 0xa6),
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            primary: true,
            spare: None,
            close: true,
            width: 380.0,
            scale: 2.0,
        }
    }

    #[test]
    fn a_card_grows_with_its_text_and_lays_its_buttons_out_in_a_row() {
        let short = notice_picture(&spec("Disk full", "", &[])).unwrap();
        let long = notice_picture(&spec(
            "Disk full",
            "Tab 2 (cargo test): the disk is full; history stays in memory (up to 8 MB, oldest rows dropped). Free some space, then try again.",
            &["Try the disk again", "Storage…"],
        ))
        .unwrap();
        assert!(short.height >= 2.0 * PAD + ICON);
        assert!(long.height > short.height + BUTTON_H);
        assert_eq!(long.buttons.len(), 2);
        let (a, b) = (long.buttons[0], long.buttons[1]);
        assert_eq!(a.origin.y, b.origin.y, "one row");
        assert!(b.origin.x >= a.origin.x + a.size.width, "side by side");
        assert!(b.origin.x + b.size.width <= long.width, "inside the card");
        assert!(long.close.is_some());
        assert_eq!(CGImage::width(Some(&long.image)), 760, "points × scale");
    }

    #[test]
    fn text_that_does_not_fit_ends_in_an_ellipsis_within_four_lines() {
        let words = "word ".repeat(200);
        let p = notice_picture(&spec("t", &words, &[])).unwrap();
        assert!(p.height <= 2.0 * PAD + TITLE_LINE + 2.0 + 4.0 * BODY_LINE + 1.0, "{}", p.height);
    }
}
