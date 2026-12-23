//! The tab bar in the title bar (ADR-0020): its parts drawn on the CPU with Core Graphics and
//! Core Text in the system font, off the main thread, each for a Core Animation layer of its
//! own. The frames of the terminal never draw them; their grounds are the layers' colours.

use objc2_core_foundation::{CFRetained, CGFloat};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBlendMode, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo,
};
use objc2_core_text::{CTFont, CTFontUIFontType, CTLine, CTLineTruncationType};

use crate::Rgba;
use crate::notice::{attributed, fill, rect, rgb, rounded, stroke, width_of};
use crate::signs;
pub use crate::signs::AgentSign;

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
/// Of a pinned tab (FR-TAB-15), everything but its title: the pads, the mark, the pin.
pub const PIN_PARTS: f64 = TAB_PAD_LEFT + MARK + TAB_GAP + TAB_GAP + TAB_CLOSE + TAB_PAD_RIGHT;
/// The room of a mark in a pinned tab: all of them are at most this wide.
pub(crate) const MARK: f64 = 11.0;
/// The mark of a tab without a program (FR-SES-12): a circle of dashes, drawn as a path.
pub const ASLEEP: &str = "◌";

/// The mark of a tab whose agent asks (FR-AG-1): a full disc with the question cut out of it,
/// heavier than any other mark.
pub const ASKS: &str = "?";

/// The sign of an agent before the title (FR-TAB-18) and the gap after it.
const AGENT: f64 = signs::SIZE;
pub const AGENT_ROOM: f64 = AGENT + 5.0;
/// Where less than this would be left of a title that needs more, there is no sign: the name says
/// more.
const AGENT_TITLE_MIN: f64 = 24.0;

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
    /// The status mark (○ ● ◆ ▲ ✓ ◌) and its colour.
    pub mark: &'static str,
    pub mark_color: Rgba,
    /// FR-TAB-18: the sign of the agent in the foreground and its inks (`signs::inks`).
    pub agent: Option<(AgentSign, Vec<Rgba>)>,
    pub title: String,
    pub title_color: Rgba,
    /// FR-AG-12: a line under the title, smaller (what the agent is doing); empty for none. The
    /// title goes up for it.
    pub doing: String,
    pub doing_color: Rgba,
    /// The number of Cmd+1…9, when it has one.
    pub number: Option<usize>,
    pub number_color: Rgba,
    /// FR-AG-13: a share on a ground of its colour in place of the number (how full the context
    /// of its agent is): the text, its ink and its ground (with its alpha).
    pub meter: Option<(String, Rgba, Rgba)>,
    /// The tab in front: its title in the emphasized system font.
    pub strong: bool,
    /// Room is kept for the close button (the tab in front, where it always shows); on another
    /// tab, under the pointer, it takes the place of the number or the share ([`end_room`]).
    pub close_room: bool,
    /// FR-TAB-15: a pinned tab: its title starts right after the mark, not in the middle.
    pub pinned: bool,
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
    /// The pin of a pinned tab, where others have the close button.
    Pin,
}

/// The width of a title in points, in the font of the tab in front (the wider one).
pub fn title_width(title: &str) -> f64 {
    font(TITLE_SIZE, true).and_then(|f| line(title, &f)).map_or(0.0, |l| width_of(&l))
}

pub(crate) fn font(size: f64, strong: bool) -> Option<CFRetained<CTFont>> {
    let kind = if strong { CTFontUIFontType::EmphasizedSystem } else { CTFontUIFontType::System };
    // SAFETY: CoreText makes the system UI font; no language is given.
    unsafe { CTFont::new_ui_font_for_language(kind, size, None) }
}

pub(crate) fn line(text: &str, f: &CTFont) -> Option<CFRetained<CTLine>> {
    let a = attributed(text, f)?;
    // SAFETY: a valid attributed string.
    Some(unsafe { CTLine::with_attributed_string(&a) })
}

/// `l` cut to `width` points with "…" (at its end, or its start for a name being typed).
pub(crate) fn fit(l: CFRetained<CTLine>, width: f64, f: &CTFont, from_start: bool) -> CFRetained<CTLine> {
    if width_of(&l) <= width {
        return l;
    }
    let Some(token) = line("…", f) else { return l };
    let kind = if from_start { CTLineTruncationType::Start } else { CTLineTruncationType::End };
    // SAFETY: valid lines; a token wider than `width` gives None.
    unsafe { l.truncated_line(width.max(0.0), kind, Some(&token)) }.unwrap_or(l)
}

/// Ascent and descent of a line.
pub(crate) fn metrics(l: &CTLine) -> (f64, f64) {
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

pub(crate) fn draw_at(c: &CGContext, l: &CTLine, x: f64, baseline: f64, color: Rgba) {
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

/// The baseline that puts the middle of a line of these metrics at `mid` (from the bottom).
pub(crate) fn around(mid: f64, (a, d): (f64, f64)) -> f64 {
    (mid - (a + d) / 2.0 + d).round()
}

/// FR-AG-12: the size of the line under the title, and where the middles of the two lines are
/// from the middle of the tab.
const DOING_SIZE: f64 = 10.5;
const TITLE_UP: f64 = 6.5;
const DOING_DOWN: f64 = 7.5;

/// Around a share, on each side of its text.
const METER_PAD: f64 = 5.0;

/// How far from the right edge of a tab in the back its number or share begins, and at least the
/// room of the close button, which takes their place under the pointer.
pub fn end_room(s: &TabSpec) -> f64 {
    let wide = |text: &str, strong, pad: f64| {
        let l = font(SMALL_SIZE, strong).and_then(|f| line(text, &f));
        l.map_or(0.0, |l| width_of(&l).ceil() + 2.0 * pad)
    };
    let shown = match (&s.meter, s.number) {
        _ if s.width < NUMBER_MIN_WIDTH => 0.0,
        (Some((text, ..)), _) => wide(text, true, METER_PAD),
        (None, Some(n)) => wide(&format!("⌘{n}"), false, 0.0),
        (None, None) => 0.0,
    };
    (TAB_PAD_RIGHT + 2.0 + shown).max(TAB_CLOSE_ROOM)
}

/// Draws a tab's mark, title and number (or its name being typed) on a clear ground, leaving
/// room for the close button on the right. Thread-safe: Core Graphics and Core Text only.
pub fn tab_picture(s: &TabSpec) -> Option<CFRetained<CGImage>> {
    let (w, h) = (s.width, s.height);
    let ctx = context(w, h, s.scale)?;
    let c = &*ctx;
    let small = font(SMALL_SIZE, false)?;
    // FR-AG-12: with a line under it, the title goes up, and what stands beside it with it.
    let doing = !s.doing.is_empty() && !s.pinned && s.edit.is_none();
    let mid = if doing { (h / 2.0 + TITLE_UP).round() } else { (h / 2.0).round() };
    let mark = line(if s.mark == ASLEEP { "○" } else { s.mark }, &small)?;
    let mark_w = if s.pinned || s.mark == ASKS { MARK } else { width_of(&mark).ceil() };
    let mut x = TAB_PAD_LEFT;
    if s.mark == ASLEEP {
        // A font's ◌ is a letter's base: too large and too faint here.
        asleep(c, x + width_of(&mark) / 2.0, mid, s.mark_color);
    } else if s.mark == ASKS {
        asks(c, x + MARK / 2.0, mid, s.mark_color, None)?;
    } else if !s.mark.trim().is_empty() {
        draw_at(c, &mark, x, around(mid, metrics(&mark)), s.mark_color);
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
        if let Some((text, ink, ground)) = s.meter.as_ref().filter(|_| w >= NUMBER_MIN_WIDTH) {
            let f = font(SMALL_SIZE, true)?;
            let t = line(text, &f)?;
            let tw = width_of(&t).ceil();
            let (pw, ph) = (tw + 2.0 * METER_PAD, 16.0);
            let px = right - pw;
            fill(
                c,
                &rounded(rect(px, (mid - ph / 2.0).round(), pw, ph), 5.0),
                rgb(*ground, f64::from(ground.0[3]) / 255.0),
            );
            draw_at(c, &t, px + METER_PAD, around(mid, metrics(&t)), *ink);
            end = px - TAB_GAP;
        } else if let Some(n) = s.number.filter(|_| w >= NUMBER_MIN_WIDTH) {
            let num = line(&format!("⌘{n}"), &small)?;
            let nw = width_of(&num).ceil();
            draw_at(c, &num, right - nw, around(mid, metrics(&num)), s.number_color);
            end = right - nw - TAB_GAP;
        }
        let title = line(&s.title, &title_font)?;
        let agent = s.agent.as_ref().filter(|_| end - x - AGENT_ROOM >= width_of(&title).min(AGENT_TITLE_MIN));
        let sign_w = if agent.is_some() { AGENT_ROOM } else { 0.0 };
        let room = (end - x - sign_w).max(0.0);
        let title = fit(title, room, &title_font, false);
        let tw = width_of(&title).min(room);
        // The sign and the title are one: in the middle together.
        let left = sign_w + if s.pinned { x.round() } else { (x + (room - tw) / 2.0).round() };
        if let Some((sign, inks)) = agent {
            signs::draw(c, *sign, left - sign_w, mid, inks);
        }
        draw_at(c, &title, left, around(mid, metrics(&title)), s.title_color);
        if doing {
            let f = font(DOING_SIZE, false)?;
            let room = (end - x).max(0.0);
            let l = fit(line(&s.doing, &f)?, room, &f, false);
            let lw = width_of(&l).min(room);
            let lx = (x + (room - lw) / 2.0).round();
            draw_at(c, &l, lx, around((h / 2.0 - DOING_DOWN).round(), metrics(&l)), s.doing_color);
        }
    }
    CGBitmapContextCreateImage(Some(c))
}

/// The disc of a tab whose agent asks, its middle at (`x`, `y`): what is cut out of it shows the
/// tab's ground, so it reads in every theme. On a picture with a ground of its own the question
/// is drawn in that colour (`ground`).
pub(crate) fn asks(c: &CGContext, x: f64, y: f64, color: Rgba, ground: Option<Rgba>) -> Option<()> {
    const R: f64 = 6.0;
    let q = line("?", &*font(9.5, true)?)?;
    fill(c, &rounded(rect(x - R, y - R, 2.0 * R, 2.0 * R), R), rgb(color, 1.0));
    CGContext::save_g_state(Some(c));
    if ground.is_none() {
        CGContext::set_blend_mode(Some(c), CGBlendMode::Clear);
    }
    let (a, d) = metrics(&q);
    // By the height of its capitals, not of the line: its middle is the disc's.
    draw_at(c, &q, x - width_of(&q) / 2.0, y - (a - d) / 2.0 + 0.6, ground.unwrap_or(color));
    CGContext::restore_g_state(Some(c));
    Some(())
}

/// The circle of dashes of a tab asleep, its middle at (`x`, `y`).
pub(crate) fn asleep(c: &CGContext, x: f64, y: f64, color: Rgba) {
    const DASHES: usize = 8;
    let k = rgb(color, 1.0);
    CGContext::set_rgb_stroke_color(Some(c), k[0], k[1], k[2], k[3]);
    CGContext::set_line_width(Some(c), 1.2);
    let step = std::f64::consts::TAU / DASHES as f64;
    for i in 0..DASHES {
        let a = i as f64 * step;
        CGContext::begin_path(Some(c));
        CGContext::add_arc(Some(c), x, y, 3.9, a, a + step * 0.52, 0);
        CGContext::stroke_path(Some(c));
    }
}

/// The pin, leaning to the right: its head, its body and its needle, in a square of 24 units
/// around (0, 0), scaled to `size` points.
pub(crate) fn pin(c: &CGContext, size: f64, color: Rgba) {
    let k = rgb(color, 1.0);
    CGContext::save_g_state(Some(c));
    CGContext::set_rgb_fill_color(Some(c), k[0], k[1], k[2], k[3]);
    CGContext::scale_ctm(Some(c), size / 24.0, size / 24.0);
    // A lean to the right, the needle down to the left.
    CGContext::rotate_ctm(Some(c), -std::f64::consts::FRAC_PI_4);
    fill(c, &rounded(rect(-5.05, 7.3, 10.1, 2.1), 1.05), k);
    CGContext::begin_path(Some(c));
    CGContext::move_to_point(Some(c), -3.3, 7.4);
    CGContext::add_line_to_point(Some(c), -3.85, 1.4);
    CGContext::add_curve_to_point(Some(c), -5.75, 0.55, -6.85, -0.9, -7.1, -2.8);
    CGContext::add_line_to_point(Some(c), 7.1, -2.8);
    CGContext::add_curve_to_point(Some(c), 6.85, -0.9, 5.75, 0.55, 3.85, 1.4);
    CGContext::add_line_to_point(Some(c), 3.3, 7.4);
    CGContext::close_path(Some(c));
    CGContext::fill_path(Some(c));
    CGContext::begin_path(Some(c));
    CGContext::move_to_point(Some(c), -0.85, -2.7);
    CGContext::add_line_to_point(Some(c), 0.85, -2.7);
    CGContext::add_line_to_point(Some(c), 0.85, -8.2);
    CGContext::add_line_to_point(Some(c), 0.0, -10.1);
    CGContext::add_line_to_point(Some(c), -0.85, -8.2);
    CGContext::close_path(Some(c));
    CGContext::fill_path(Some(c));
    CGContext::restore_g_state(Some(c));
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
        BarIcon::Pin => {
            CGContext::translate_ctm(Some(c), m, m);
            pin(c, size * 0.75, color);
        }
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
            agent: None,
            title: title.into(),
            title_color: Rgba::rgb(0xd8, 0xd8, 0xd8),
            doing: String::new(),
            doing_color: Rgba::rgb(0x8c, 0x93, 0x9e),
            number: Some(1),
            number_color: Rgba::rgb(0x5c, 0x63, 0x70),
            meter: None,
            strong: true,
            close_room: true,
            pinned: false,
            edit: None,
            width,
            height: BAR,
            scale: 2.0,
        }
    }

    #[test]
    fn a_share_shows_in_place_of_the_number() {
        // FR-AG-13: how full the context of the tab's agent is, from 70% on, in its colour.
        let amber = Rgba([0xff, 0xb3, 0x40, 0xff]);
        let meter = Some(("81%".into(), amber, Rgba([0xff, 0x9f, 0x0a, 0x2a])));
        // Amber pixels, and the leftmost of them.
        let amber_at = |s: &TabSpec| {
            let p = tab_picture(s).unwrap();
            let (w, _, px) = crate::notice::rgba_over(&p, [0, 0, 0]).unwrap();
            let lit = |i: &usize| px[i * 4] > 180 && px[i * 4 + 1] > 120 && px[i * 4 + 2] < 110;
            let at: Vec<usize> = (0..px.len() / 4).filter(lit).map(|i| i % w).collect();
            (at.len(), at.iter().copied().min().unwrap_or(usize::MAX), w)
        };
        let plain = spec("ferma", 200.0);
        assert_eq!(amber_at(&plain).0, 0);
        let (n, left, w) = amber_at(&TabSpec { meter: meter.clone(), ..plain.clone() });
        assert!(n > 20 && left > w / 2, "on the right, where the number was: {n} from {left} of {w}");
        // A tab too narrow for a number has no room for the share either.
        assert_eq!(amber_at(&TabSpec { meter, width: 60.0, ..plain }).0, 0);
    }

    /// The owner: the close button came over a half of the share. It takes the place of all that stands
    /// at the end of the tab: nothing of it is left of that room, and the title ends before it.
    #[test]
    fn the_close_button_takes_the_place_of_the_whole_end_of_a_tab() {
        let red = Rgba::rgb(255, 0, 0);
        let meter = |text: &str| Some((text.to_string(), red, red));
        for (number, meter, title) in [
            (Some(3), None, "ferma"),
            (Some(8), meter("70%"), "ferma"),
            (None, meter("100%"), "a long title that is cut before the share"),
        ] {
            let back = TabSpec { number, meter, number_color: red, close_room: false, ..spec(title, 240.0) };
            let (from, to) = signs(&back).expect("the end of the tab in red");
            let room = 240.0 - end_room(&back);
            assert!(from >= room - 0.5 && from < room + 2.0, "{title}: from {from}, the room from {room}");
            assert!(to <= 240.0 - TAB_PAD_RIGHT, "{title}: to {to}");
            let (_, _, title_end) =
                ink(&tab_picture(&TabSpec { number_color: Rgba([0; 4]), meter: None, ..back.clone() }).unwrap());
            assert!(back.meter.is_some() || (title_end as f64) / back.scale <= room, "{title}: the title before it");
        }
        // Nothing stands there: the room of the button itself.
        let narrow = TabSpec { close_room: false, meter: meter("80%"), ..spec("ferma", 120.0) };
        assert_eq!(end_room(&narrow), TAB_CLOSE_ROOM);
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

    /// The pixels of a picture with any ink: how many, and their left and right edge.
    fn ink(p: &CGImage) -> (usize, usize, usize) {
        let (w, _, px) = crate::notice::rgba_over(p, [0, 0, 0]).unwrap();
        let lit = |i: &usize| px[i * 4..i * 4 + 3].iter().any(|&v| v > 40);
        let at: Vec<usize> = (0..px.len() / 4).filter(lit).map(|i| i % w).collect();
        (at.len(), at.iter().copied().min().unwrap_or(0), at.iter().copied().max().unwrap_or(0))
    }

    /// The rows of a picture with any ink, from the top: the first and the last.
    fn rows(p: &CGImage) -> (usize, usize) {
        let (w, _, px) = crate::notice::rgba_over(p, [0, 0, 0]).unwrap();
        let lit = |i: &usize| px[i * 4..i * 4 + 3].iter().any(|&v| v > 40);
        let at: Vec<usize> = (0..px.len() / 4).filter(lit).map(|i| i / w).collect();
        (at.iter().copied().min().unwrap_or(0), at.iter().copied().max().unwrap_or(0))
    }

    #[test]
    fn what_the_agent_does_is_a_line_under_the_title() {
        // FR-AG-12: the title goes up for the line; a pinned tab has none.
        let h = (BAR * 2.0) as usize;
        let plain = rows(&tab_picture(&spec("ferma", 200.0)).unwrap());
        let doing = TabSpec { doing: "cargo test -p ferma-core".into(), ..spec("ferma", 200.0) };
        let two = rows(&tab_picture(&doing).unwrap());
        assert!(plain.0 > h / 4 && plain.1 < h * 3 / 4, "one line in the middle: {plain:?}");
        assert!(two.0 < plain.0, "the title goes up: {two:?} {plain:?}");
        assert!(two.1 > h * 3 / 4 - 4, "the line under it: {two:?}");
        let pinned = TabSpec { pinned: true, number: None, ..doing.clone() };
        let one = rows(&tab_picture(&pinned).unwrap());
        assert!(one.1 < h * 3 / 4, "a pinned tab has no line: {one:?}");
        // A long line is cut, not wider than the tab.
        let long = TabSpec { doing: "x".repeat(300), ..spec("ferma", 200.0) };
        assert!(tab_picture(&long).is_some());
    }

    #[test]
    fn a_pinned_tab_starts_with_its_name_and_holds_all_of_it() {
        // FR-TAB-15: at the width of its name nothing is cut; the mark of sleep is drawn.
        for title in ["api", "server logs", "агент"] {
            let width = (title_width(title) + PIN_PARTS).ceil();
            let s = TabSpec { pinned: true, number: None, mark: ASLEEP, ..spec(title, width) };
            let (_, left, right) = ink(&tab_picture(&s).unwrap());
            let scale = 2.0;
            assert!((left as f64 / scale - TAB_PAD_LEFT).abs() < 2.5, "{title}: the mark at the left, {left}");
            let room = width - TAB_PAD_RIGHT - TAB_CLOSE;
            assert!(right as f64 / scale <= room, "{title}: the title ends before the pin");
            assert!(right as f64 / scale > room - TAB_GAP - 3.0, "{title}: and is not cut");
        }
    }

    /// The columns, in points, with the colour of the sign: red and nothing else.
    fn signs(s: &TabSpec) -> Option<(f64, f64)> {
        let p = tab_picture(s).unwrap();
        let (w, _, px) = crate::notice::rgba_over(&p, [0, 0, 0]).unwrap();
        let red = |i: &usize| px[i * 4] > 120 && px[i * 4 + 1] < 30 && px[i * 4 + 2] < 30;
        let at: Vec<usize> = (0..px.len() / 4).filter(red).map(|i| i % w).collect();
        Some((*at.iter().min()? as f64 / s.scale, (*at.iter().max()? + 1) as f64 / s.scale))
    }

    #[test]
    fn the_sign_of_an_agent_stands_right_before_the_title() {
        // FR-TAB-18: together in the middle; in a pinned tab right after the mark.
        let agent = Some((AgentSign::Claude, vec![Rgba::rgb(255, 0, 0)]));
        let tw = title_width("ferma");
        for scale in [1.0, 2.0] {
            let wide = TabSpec { agent: agent.clone(), number: None, close_room: false, scale, ..spec("ferma", 240.0) };
            let (x0, x1) = signs(&wide).expect("a sign");
            assert!(x1 - x0 > 9.0 && x1 - x0 <= AGENT + 1.0, "{x0}..{x1}");
            let end = x1 + (AGENT_ROOM - AGENT) + tw;
            let room = (TAB_PAD_LEFT + MARK, 240.0 - TAB_PAD_RIGHT);
            assert!(((x0 - room.0) - (room.1 - end)).abs() < 8.0, "{x0}..{end} in {room:?}");
        }
        let width = (tw + AGENT_ROOM + PIN_PARTS).ceil();
        let pin = TabSpec { agent: agent.clone(), pinned: true, number: None, ..spec("ferma", width) };
        let (x0, _) = signs(&pin).expect("a sign in a pinned tab");
        assert!((x0 - (TAB_PAD_LEFT + MARK + TAB_GAP)).abs() < 2.0, "{x0}");
    }

    #[test]
    fn every_agent_has_a_sign_of_its_own() {
        // FR-TAB-18: drawn whole, in its place, and no two the same.
        let mut seen: Vec<Vec<u8>> = Vec::new();
        for sign in crate::signs::ALL {
            let agent = Some((sign, vec![Rgba::rgb(255, 0, 0); crate::signs::inks(sign)]));
            let s = TabSpec { agent, pinned: true, number: None, title_color: Rgba::rgb(0, 0, 0), ..spec("x", 150.0) };
            let (x0, x1) = signs(&s).unwrap_or_else(|| panic!("{sign:?}: no sign"));
            let from = TAB_PAD_LEFT + MARK + TAB_GAP;
            assert!(x0 >= from - 1.0 && x1 <= from + AGENT + 1.0, "{sign:?}: {x0}..{x1}");
            assert!(x1 - x0 > 8.5, "{sign:?}: {x0}..{x1}");
            let (_, _, px) = crate::notice::rgba_over(&tab_picture(&s).unwrap(), [0, 0, 0]).unwrap();
            assert!(!seen.contains(&px), "{sign:?} looks like another");
            seen.push(px);
        }
    }

    #[test]
    fn the_sign_of_an_agent_gives_way_to_the_title_and_its_field() {
        // FR-TAB-18: a narrow tab shows its name; so does one being renamed (FR-TAB-6).
        let agent = Some((AgentSign::Claude, vec![Rgba::rgb(255, 0, 0)]));
        let narrow = TabSpec { agent: agent.clone(), pinned: true, number: None, ..spec("server logs", 88.0) };
        assert_eq!(signs(&narrow), None);
        // A short name is whole at the width of its pinned tab: both fit.
        let width = (title_width("api") + AGENT_ROOM + PIN_PARTS).ceil();
        assert!(signs(&TabSpec { agent: agent.clone(), pinned: true, number: None, ..spec("api", width) }).is_some());
        // The narrowest of the others, in front, has both.
        assert!(signs(&TabSpec { agent: agent.clone(), ..spec("server logs", 104.0) }).is_some());
        let field = EditSpec {
            text: "x".into(),
            selected: false,
            ground: Rgba::rgb(0, 0, 0),
            border: Rgba::rgb(0, 0, 255),
            selection: Rgba::rgb(0, 0, 255),
        };
        assert_eq!(signs(&TabSpec { agent: agent.clone(), edit: Some(field), ..spec("x", 240.0) }), None);
    }

    #[test]
    fn the_pin_stands_in_the_middle_of_its_place() {
        for scale in [1.0, 2.0] {
            let p = icon_picture(BarIcon::Pin, Rgba::rgb(255, 255, 255), TAB_CLOSE, scale).unwrap();
            let (n, left, right) = ink(&p);
            let w = TAB_CLOSE * scale;
            assert!(n as f64 > w * w * 0.1 && (n as f64) < w * w * 0.5, "{n} pixels of {w}x{w}");
            let middle = (left + right + 1) as f64 / 2.0;
            assert!((middle - w / 2.0).abs() <= 1.5 * scale, "{left}..{right} of {w}");
        }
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
