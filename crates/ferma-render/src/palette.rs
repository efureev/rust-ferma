//! FR-WIN-7: the command palette's picture, drawn whole on the CPU with Core Graphics and Core
//! Text off the main thread, for a Core Animation layer of its own (as the notices,
//! ADR-0019). The terminal's frames never draw it; typing makes a new picture, not a frame.

use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo};
use objc2_core_text::{CTFont, CTFontUIFontType, CTLine};
use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef};

use crate::Rgba;
use crate::notice::{attributed, fill, lines, rect, rgb, rounded, width_of};
use crate::signs::{self, AgentSign};
use crate::tabbar;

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
    /// A tab in the list of tabs (FR-TAB-12): two lines in place of the detail and the shortcut.
    pub tab: Option<Box<TabRow>>,
}

/// What a row tells of a tab. A colour of None is that of the rest of the line.
#[derive(Clone, Debug, PartialEq)]
pub struct TabRow {
    /// Its mark, as in the bar, and the sign of its agent with its inks.
    pub mark: (&'static str, Rgba),
    pub sign: Option<(AgentSign, Vec<Rgba>)>,
    pub pinned: bool,
    /// Said after the name, smaller ("in background"); empty for none.
    pub place: &'static str,
    /// The tab in front of this window.
    pub here: bool,
    /// The second line: what goes on in it, its parts; at the right end its folder and branch.
    pub now: Vec<(String, Option<Rgba>)>,
    pub folder: String,
    pub branch: String,
    /// The columns of the first line; empty for none.
    pub model: String,
    pub context: (String, Option<Rgba>),
    pub cpu: String,
    pub memory: String,
}

/// What the picture shows. Owned: it goes to the thread that draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteSpec {
    pub query: String,
    /// What an input method is composing, after the query, underlined.
    pub marked: String,
    pub placeholder: String,
    pub rows: Vec<PaletteRow>,
    /// The names of the columns over the rows of tabs.
    pub columns: bool,
    /// Said in place of the rows when there are none.
    pub nothing: String,
    pub footer_left: String,
    pub footer_right: String,
    pub dark: bool,
    pub card: Rgba,
    pub text: Rgba,
    pub dim: Rgba,
    /// The dim text on a chosen row of a tab.
    pub quiet: Rgba,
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
pub const ROW_H: f64 = 34.0;
/// A row of a tab, and the names of the columns over them.
pub const TAB_H: f64 = 46.0;
pub const COLUMNS_H: f64 = 22.0;
/// The right ends of the columns, from the right end of the card, and where the name starts.
const MEMORY: f64 = INSET;
const CPU: f64 = 86.0;
const CONTEXT: f64 = 132.0;
const MODEL: f64 = 194.0;
const TAB_NAME: f64 = 60.0;
/// The least a name is cut to for the place of its tab, and what goes on for its time.
const NAME_MIN: f64 = 60.0;
const NOW_MIN: f64 = 40.0;
/// The same once the folder has gone.
const NOW_LEAST: f64 = 20.0;
/// With less room than this at the right of the second line the branch goes, then the folder too.
const BRANCH_MIN: f64 = 90.0;
const FOLDER_MIN: f64 = 24.0;
/// A card narrower than this has no room for the models.
const MODEL_MIN_WIDTH: f64 = 560.0;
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
    header_plain: CFRetained<CTFont>,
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
            header_plain: CTFont::new_ui_font_for_language(CTFontUIFontType::System, 11.0, None)?,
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

fn row_height(r: &PaletteRow) -> f64 {
    match r {
        PaletteRow { header: true, .. } => HEADER_H,
        PaletteRow { tab: Some(_), .. } => TAB_H,
        _ => ROW_H,
    }
}

/// The height of the card for `rows` (titles, commands and tabs), with the names of the columns or
/// without.
pub fn card_height(rows: &[PaletteRow], columns: bool) -> f64 {
    let list: f64 = if rows.is_empty() { ROW_H * 1.5 } else { rows.iter().map(row_height).sum() };
    FIELD_H + if columns { COLUMNS_H } else { 0.0 } + LIST_PAD * 2.0 + list + FOOTER_H
}

/// The baseline of a line of text in `f` with its middle at `mid` (from the bottom).
fn baseline(f: &CTFont, mid: f64) -> f64 {
    // SAFETY: plain readings of a live font.
    tabbar::around(mid, unsafe { (f.ascent(), f.descent()) })
}

/// `text` with its right end at `right` and its baseline at `base`, cut to `room`; where it starts.
fn right_text(c: &CGContext, text: &str, f: &CTFont, (right, base): (f64, f64), room: f64, color: Rgba) -> f64 {
    let Some(l) = tabbar::line(text, f).filter(|_| !text.is_empty() && room > 0.0) else { return right };
    let l = tabbar::fit(l, room, f, false);
    let x = right - width_of(&l);
    tabbar::draw_at(c, &l, x, base, color);
    x
}

/// The names of the columns, their middle at `mid`.
fn draw_columns(c: &CGContext, f: &Fonts, spec: &PaletteSpec, x0: f64, mid: f64) {
    let right = x0 + spec.width;
    let base = baseline(&f.header, mid);
    let at = |end: f64| (right - end, base);
    right_text(c, "Memory", &f.header, at(MEMORY), 60.0, spec.dim);
    right_text(c, "CPU", &f.header, at(CPU), 40.0, spec.dim);
    // Only over what is there: tabs with no agent have neither.
    let some = |has: fn(&TabRow) -> bool| spec.rows.iter().filter_map(|r| r.tab.as_deref()).any(has);
    if some(|t| !t.context.0.is_empty()) {
        right_text(c, "Context", &f.header, at(CONTEXT), 60.0, spec.dim);
    }
    if spec.width >= MODEL_MIN_WIDTH && some(|t| !t.model.is_empty()) {
        right_text(c, "Model", &f.header, at(MODEL), 60.0, spec.dim);
    }
    if let Some(l) = tabbar::line("Tab", &f.header) {
        tabbar::draw_at(c, &l, x0 + TAB_NAME, base, spec.dim);
    }
}

/// The row of a tab from `x0` on, its bottom at `bottom` (FR-TAB-12).
fn draw_tab(c: &CGContext, f: &Fonts, spec: &PaletteSpec, r: &PaletteRow, t: &TabRow, (x0, bottom): (f64, f64)) {
    let (first, second) = (bottom + TAB_H - 15.0, bottom + TAB_H - 32.0);
    let ground = if r.selected { spec.selection } else { spec.card };
    // The quiet text reads on the ground of the chosen row too.
    let quiet = if r.selected { spec.quiet } else { spec.dim };
    let right = x0 + spec.width;
    // All the text of a line stands on one baseline, whatever its size.
    let (first_base, second_base) = (baseline(&f.name, first), baseline(&f.small, second));
    if t.here {
        fill(c, &rounded(rect(x0 + 6.0, bottom + 8.0, 2.5, TAB_H - 16.0), 1.25), rgb(spec.accent, 1.0));
    }
    let (mark, color) = t.mark;
    let middle = x0 + INSET + tabbar::MARK / 2.0;
    if mark == tabbar::ASLEEP {
        tabbar::asleep(c, middle, first, color);
    } else if mark == tabbar::ASKS {
        tabbar::asks(c, middle, first, color, Some(ground));
    } else if let Some(l) = tabbar::line(mark, &f.header_plain).filter(|_| !mark.trim().is_empty()) {
        tabbar::draw_at(c, &l, middle - width_of(&l) / 2.0, tabbar::around(first, tabbar::metrics(&l)), color);
    }
    if let Some((sign, inks)) = &t.sign {
        signs::draw(c, *sign, x0 + 38.0, first, inks);
    }
    // The columns, then the name in what is left.
    right_text(c, &t.memory, &f.small, (right - MEMORY, first_base), 62.0, quiet);
    let mut end = right_text(c, &t.cpu, &f.small, (right - CPU, first_base), 44.0, quiet);
    let nx = x0 + TAB_NAME;
    if !t.context.0.is_empty() {
        end = right_text(c, &t.context.0, &f.small, (right - CONTEXT, first_base), 40.0, t.context.1.unwrap_or(quiet));
    }
    if spec.width >= MODEL_MIN_WIDTH && !t.model.is_empty() {
        end = right_text(c, &t.model, &f.small, (right - MODEL, first_base), spec.width * 0.34, quiet);
    }
    let pin = if t.pinned { 17.0 } else { 0.0 };
    let place = tabbar::line(t.place, &f.header_plain).filter(|_| !t.place.is_empty());
    let place_w = place.as_ref().map_or(0.0, |l| width_of(l) + 8.0);
    let room = end - 14.0 - nx;
    // Where the tab is gives way to its name, and leads the second line then.
    let fits = room - pin - place_w >= NAME_MIN;
    let below = (!fits && !t.place.is_empty()).then_some((t.place, None));
    let place = place.filter(|_| fits);
    let name_room = room - pin - if place.is_some() { place_w } else { 0.0 };
    let mut x = nx + draw_name(c, f, spec, r, t.here, (nx, first_base), name_room);
    if t.pinned {
        CGContext::save_g_state(Some(c));
        CGContext::translate_ctm(Some(c), x + 11.0, first);
        tabbar::pin(c, 11.0, quiet);
        CGContext::restore_g_state(Some(c));
        x += pin;
    }
    if let Some(l) = place {
        tabbar::draw_at(c, &l, x + 8.0, first_base, quiet);
    }
    let whole = right - INSET - nx;
    // Each part with the dot before it. The first is cut where there is no room for all: an exit
    // code and a time are short and say much.
    let dot = tabbar::line(" · ", &f.small);
    let dot_w = dot.as_ref().map_or(0.0, |l| width_of(l));
    let now = t.now.iter().map(|(s, color)| (s.as_str(), *color));
    let mut parts: Vec<_> = below
        .into_iter()
        .chain(now)
        .filter_map(|(s, color)| tabbar::line(s, &f.small).map(|l| (l, color.unwrap_or(quiet))))
        .collect();
    let width = |parts: &[(CFRetained<CTLine>, Rgba)]| -> f64 {
        parts.iter().map(|(l, _)| width_of(l)).sum::<f64>() + dot_w * parts.len().saturating_sub(1) as f64
    };
    // The place of the tab stays whole: what is cut comes after it.
    let mut cut = usize::from(below.is_some() && parts.len() > 1);
    let now_w = width(&parts);
    // What goes on has half of the line at least, all that the folder leaves, and what its code and
    // time need with a little of the command: the folder gives way to them.
    let least = now_w + 1.0 - parts.get(cut).map_or(0.0, |(l, _)| (width_of(l) - NOW_MIN).max(0.0));
    let gap = if now_w > 0.0 { 14.0 } else { 0.0 };
    let where_room = (whole / 2.0 - gap).min(whole - least - gap).max(whole - now_w - gap);
    let folder = if where_room < FOLDER_MIN { "" } else { &t.folder };
    let branch = if t.branch.is_empty() || where_room < if folder.is_empty() { FOLDER_MIN } else { BRANCH_MIN } {
        String::new()
    } else {
        format!("⎇ {}", t.branch)
    };
    let mut left = right - INSET;
    if !branch.is_empty() {
        // A long branch leaves the folder's name some room.
        let room = if folder.is_empty() { where_room } else { where_room * 0.6 };
        left = right_text(c, &branch, &f.small, (left, second_base), room, quiet);
        left -= if folder.is_empty() { 0.0 } else { 8.0 };
    }
    if let Some(l) = tabbar::line(folder, &f.small).filter(|_| !folder.is_empty()) {
        // Cut at its start: the end of a path tells it.
        let l = tabbar::fit(l, where_room - (right - INSET - left), &f.small, true);
        left -= width_of(&l);
        tabbar::draw_at(c, &l, left, second_base, quiet);
    }
    let room = if left < right - INSET { left - gap } else { left } - nx;
    let of_cut = |parts: &[(CFRetained<CTLine>, Rgba)], cut: usize| room - (width(parts) - width_of(&parts[cut].0));
    while parts.len() > cut + 1 && width(&parts) > room && of_cut(&parts, cut) < NOW_LEAST {
        // The code and the time say more than the place of the tab.
        if cut > 0 {
            parts.remove(0);
            cut = 0;
        } else {
            parts.pop();
        }
    }
    if parts.is_empty() {
        return;
    }
    let cut_to = of_cut(&parts, cut).max(0.0);
    let mut x = nx;
    for (i, (l, color)) in parts.into_iter().enumerate() {
        if let Some(dot) = dot.as_ref().filter(|_| i > 0) {
            tabbar::draw_at(c, dot, x, second_base, quiet);
            x += dot_w;
        }
        let l = if i == cut { tabbar::fit(l, cut_to, &f.small, false) } else { l };
        tabbar::draw_at(c, &l, x, second_base, color);
        x += width_of(&l);
    }
}

/// The name of a row from (`x`, `base`) on, the matched part in the accent, cut to `room`; how wide
/// it is. `strong`: in the emphasized font.
fn draw_name(
    c: &CGContext,
    f: &Fonts,
    spec: &PaletteSpec,
    r: &PaletteRow,
    strong: bool,
    (nx, base): (f64, f64),
    room: f64,
) -> f64 {
    let chars: Vec<char> = r.name.chars().collect();
    let (a, b) = r.lit.map_or((chars.len(), chars.len()), |(a, b)| (a.min(chars.len()), b.min(chars.len())));
    let font = if strong { &f.lit } else { &f.name };
    let parts: [(String, &CTFont, Rgba); 3] = [
        (chars[..a].iter().collect(), font, spec.text),
        (chars[a..b].iter().collect(), &f.lit, spec.accent),
        (chars[b..].iter().collect(), font, spec.text),
    ];
    let mut px = nx;
    for (i, (part, font, color)) in parts.iter().enumerate() {
        let left = nx + room - px;
        // Only the last piece that shows is cut with "…".
        let l = if i == 2 || px + plain(part, font).map_or(0.0, |l| width_of(&l)) > nx + room {
            line(part, font, left)
        } else {
            plain(part, font)
        };
        let Some(l) = l else { continue };
        tabbar::draw_at(c, &l, px, base, *color);
        px += width_of(&l);
        if px >= nx + room {
            break;
        }
    }
    px - nx
}

/// Draws the palette of `spec`. Thread-safe: Core Graphics and Core Text only.
pub fn palette_picture(spec: &PaletteSpec) -> Option<PalettePicture> {
    let f = fonts()?;
    let (cw, ch) = (spec.width, card_height(&spec.rows, spec.columns));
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
    if spec.columns {
        draw_columns(c, &f, spec, x0, top(y0 + FIELD_H + 4.0, COLUMNS_H) + COLUMNS_H / 2.0);
        y += COLUMNS_H;
    }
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
        let rh = row_height(r);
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
        if let Some(t) = r.tab.as_deref() {
            draw_tab(c, &f, spec, r, t, (x0, top(y, rh)));
            y += rh;
            continue;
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
        draw_name(c, &f, spec, r, false, (nx, by), name_room);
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
            columns: false,
            nothing: "No command matches".into(),
            footer_left: "↑↓ select".into(),
            footer_right: "8 results".into(),
            dark: true,
            card: Rgba::rgb(42, 42, 42),
            text: Rgba::rgb(236, 236, 236),
            dim: Rgba::rgb(154, 154, 154),
            quiet: Rgba::rgb(190, 190, 190),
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
            tab: None,
        };
        let s =
            spec(vec![row("Ferma", true, false), row("Settings…", false, true), row("Settings: Shell", false, false)]);
        let p = palette_picture(&s).expect("a picture");
        assert_eq!(p.rows.len(), 3);
        assert_eq!(p.card.size.width, 640.0);
        assert_eq!(p.card.size.height, card_height(&s.rows, false));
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

    const WARN: Rgba = Rgba::rgb(255, 0, 255);

    fn magenta(c: [u8; 3]) -> bool {
        c[0] > 180 && c[2] > 180 && c[1] < 90
    }

    fn tab(name: &str, now: &str, folder: &str) -> PaletteRow {
        PaletteRow {
            header: false,
            name: name.into(),
            lit: None,
            detail: "never drawn".into(),
            shortcut: "never drawn".into(),
            selected: false,
            tab: Some(Box::new(TabRow {
                mark: ("●", Rgba::rgb(100, 160, 255)),
                sign: Some((AgentSign::Claude, vec![Rgba::rgb(217, 119, 87)])),
                pinned: true,
                place: "in background",
                here: true,
                now: vec![(now.into(), None), ("exit 2".into(), Some(WARN))],
                folder: folder.into(),
                branch: "main".into(),
                model: "Opus 5.5 · xhigh".into(),
                context: ("93%".into(), Some(WARN)),
                cpu: "12%".into(),
                memory: "240 MB".into(),
            })),
        }
    }

    fn list(rows: Vec<PaletteRow>, width: f64) -> PaletteSpec {
        PaletteSpec { columns: true, width, ..spec(rows) }
    }

    /// Every pixel of the picture: its column and row from the top left, its red, green and blue.
    fn pixels(p: &PalettePicture, mut each: impl FnMut(usize, usize, [u8; 3])) {
        let s = &p.surface.0;
        // SAFETY: the surface is read between the lock and the unlock, inside its own size.
        unsafe {
            assert_eq!(s.lock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut()), 0);
            let base = s.base_address().as_ptr().cast::<u8>();
            for y in 0..s.height() {
                for x in 0..s.width() {
                    let at = base.add(y * s.bytes_per_row() + x * 4);
                    each(x, y, [*at.add(2), *at.add(1), *at]);
                }
            }
            s.unlock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut());
        }
    }

    /// The points from the left end of the card, in the row `row`, between the points `line` from its
    /// top, where the picture has ink `wanted`; the first and the last of them.
    fn inked(
        p: &PalettePicture,
        row: usize,
        line: std::ops::Range<u32>,
        wanted: impl Fn([u8; 3]) -> bool,
    ) -> Option<(f64, f64)> {
        let line = f64::from(line.start)..f64::from(line.end);
        let (r, scale) = (p.rows[row], 2.0);
        let mut seen: Option<(f64, f64)> = None;
        pixels(p, |x, y, c| {
            let (x, y) = (x as f64 / scale, y as f64 / scale);
            if line.contains(&(y - r.origin.y)) && wanted(c) {
                let x = x - p.card.origin.x;
                seen = Some(seen.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
            }
        });
        seen
    }

    #[test]
    fn a_row_of_a_tab_has_two_lines_under_the_names_of_the_columns() {
        // FR-TAB-12.
        let s = list(vec![tab("api", "make", "~/api"), tab("web", "npm", "~/web")], 640.0);
        let p = palette_picture(&s).expect("a picture");
        assert_eq!(p.card.size.height, card_height(&s.rows, true));
        assert_eq!(card_height(&s.rows, true), card_height(&s.rows, false) + COLUMNS_H);
        assert_eq!(p.rows[0].size.height, TAB_H);
        assert_eq!(p.rows[1].origin.y, p.rows[0].origin.y + TAB_H);
        // The columns end where their names do, whatever is in them.
        let (_, end) = inked(&p, 0, 0..23, magenta).expect("the share in its colour");
        assert!((640.0 - CONTEXT - end).abs() < 3.0, "the context ends at {end}");
    }

    /// Every pixel of the picture, to compare two.
    fn all(p: &PalettePicture) -> Vec<[u8; 3]> {
        let mut out = Vec::new();
        pixels(p, |_, _, c| out.push(c));
        out
    }

    const LONG: &str = "a very long name of a tab with everything that it does and then some more of it, and then \
                        some more of it, and more of it, and more of it";

    #[test]
    fn a_long_row_stays_in_its_columns_and_a_narrow_card_leaves_out_the_model() {
        // FR-TAB-12: a long name, command and folder are cut; nothing leaves the card.
        let folder = format!("~/{}", LONG.replace(' ', "/"));
        for (width, model) in [(640.0, true), (420.0, false), (320.0, false)] {
            let s = list(vec![tab(LONG, LONG, &folder), tab("b", "", "")], width);
            let p = palette_picture(&s).expect("a picture");
            let ink = |c: [u8; 3]| c.iter().any(|&v| v > 130);
            let (from, to) = inked(&p, 0, 0..46, ink).expect("ink");
            assert!(from >= 5.0 && to <= width - INSET + 1.0, "{width}: from {from} to {to}");
            // The columns stay where they are, the share of context is whole.
            assert!(inked(&p, 0, 0..23, magenta).is_some_and(|(_, e)| (width - CONTEXT - e).abs() < 3.0), "{width}");
            let mut without = s.clone();
            without.rows.iter_mut().filter_map(|r| r.tab.as_mut()).for_each(|t| t.model.clear());
            let same = all(&p) == all(&palette_picture(&without).expect("a picture"));
            assert_eq!(!same, model, "{width}: the model shows where there is room");
        }
    }

    /// The second line of a row `width` wide: `now` with its first part green, its last in WARN and
    /// a part between them red; the folder, the branch and the rest of the quiet text blue.
    fn second_line(now: &[&str], (folder, branch): (&str, &str), place: &'static str, width: f64) -> PalettePicture {
        let mut r = tab(LONG, "", folder);
        let t = r.tab.as_mut().unwrap();
        let inks = [Rgba::rgb(0, 255, 0), Rgba::rgb(255, 0, 0), WARN];
        let ink = |i: usize| inks[if i + 1 == now.len() && i > 0 { 2 } else { i }];
        t.now = now.iter().enumerate().map(|(i, s)| (s.to_string(), Some(ink(i)))).collect();
        (t.place, t.context, t.branch) = (place, ("7%".into(), None), branch.into());
        palette_picture(&PaletteSpec { dim: Rgba::rgb(0, 0, 255), ..list(vec![r], width) }).expect("a picture")
    }

    #[test]
    fn what_goes_on_is_cut_before_its_code_and_time_and_never_covers_the_folder() {
        // Review: a long command took the room of its time, and a time that had a few points left was
        // drawn whole, over the folder; in a narrow card the folder kept its half, and the code and
        // the time went.
        let green = |c: [u8; 3]| c[1] > 180 && c[0] < 90 && c[2] < 90;
        let red = |c: [u8; 3]| c[0] > 180 && c[1] < 90 && c[2] < 90;
        let blue = |c: [u8; 3]| c[2] > 180 && c[0] < 90 && c[1] < 90;
        let size = |(a, b): (f64, f64)| b - a;
        let wheres =
            [("~/api", "main"), ("~/projects/service/api/internal", "main"), (LONG, LONG), ("", LONG), (LONG, "")];
        for now in [
            &[&LONG[..9], "12 min"][..],
            &[LONG, "12 min"],
            &[&LONG[..24], "exit 101", "12 min"],
            &[LONG, "failed at 64%", "12 min"],
        ] {
            let wide = second_line(now, ("", ""), "", 640.0);
            let time_w = size(inked(&wide, 0, 23..46, magenta).expect("its time"));
            let code_w = inked(&wide, 0, 23..46, red).map(size);
            for width in [640.0, 480.0, 400.0, 360.0, 320.0] {
                for at in wheres {
                    for place in ["", "in background", "in quick terminal"] {
                        let p = second_line(now, at, place, width);
                        let why = format!("{now:?} at {at:?} {place} in {width}");
                        let command = inked(&p, 0, 23..46, green).unwrap_or_else(|| panic!("no command: {why}"));
                        let time = inked(&p, 0, 23..46, magenta).unwrap_or_else(|| panic!("no time: {why}"));
                        assert!((size(time) - time_w).abs() < 1.5, "the time is cut: {why}");
                        assert!(command.1 < time.0, "over its time: {why}");
                        if let Some(code_w) = code_w {
                            let code = inked(&p, 0, 23..46, red).unwrap_or_else(|| panic!("no code: {why}"));
                            assert!((size(code) - code_w).abs() < 1.5, "the code is cut: {why}");
                            assert!(command.1 < code.0 && code.1 < time.0, "over its code: {why}");
                        }
                        // The folder and the branch: the first quiet ink after the time.
                        let mut after = f64::MAX;
                        pixels(&p, |x, y, c| {
                            let (x, y) = (x as f64 / 2.0 - p.card.origin.x, y as f64 / 2.0 - p.rows[0].origin.y);
                            if (23.0..46.0).contains(&y) && x > time.0 && blue(c) {
                                after = after.min(x);
                            }
                        });
                        assert!(after > time.1 + 8.0, "{after} over the time {time:?}: {why}");
                    }
                }
            }
        }
    }

    #[test]
    fn where_the_tab_is_moves_to_the_second_line_of_a_narrow_card() {
        // FR-TAB-12: a name has room there, and the place of the tab is still told.
        let lines = |place, width| {
            let p = second_line(&["make", "exit 2", "48 s"], ("~/api", ""), place, width);
            let mut two = [Vec::new(), Vec::new()];
            pixels(&p, |_, y, c| {
                let y = y as f64 / 2.0 - p.rows[0].origin.y;
                if (0.0..46.0).contains(&y) {
                    two[usize::from(y >= 23.0)].push(c);
                }
            });
            two
        };
        for (width, at) in [(640.0, 0), (320.0, 1)] {
            let (quick, back) = (lines("in quick terminal", width), lines("in background", width));
            assert!(quick[at] != back[at], "{width}: told on line {at}");
            assert!(quick[1 - at] == back[1 - at] || at == 0, "{width}: and only there");
        }
        let [name, _] = lines("in quick terminal", 320.0);
        assert!(name == lines("", 320.0)[0], "the name has the room it has with no place to tell");
    }

    #[test]
    fn the_share_of_many_cores_is_whole() {
        // Review: over 2000% the sign of the percent was cut off.
        let end = |cpu: &str| {
            let mut r = tab("api", "", "");
            let t = r.tab.as_mut().unwrap();
            (t.cpu, t.context, t.model) = (cpu.into(), Default::default(), String::new());
            let p =
                palette_picture(&PaletteSpec { dim: Rgba::rgb(0, 0, 255), ..list(vec![r], 640.0) }).expect("a picture");
            let mut ink = Vec::new();
            pixels(&p, |x, y, c| {
                let (x, y) = (x as f64 / 2.0 - p.card.origin.x, y as f64 / 2.0 - p.rows[0].origin.y);
                // The sign of the percent alone, at the end of the column.
                if (0.0..23.0).contains(&y) && (640.0 - CPU - 9.0..640.0 - CPU + 1.0).contains(&x) {
                    ink.push(c);
                }
            });
            ink
        };
        assert!(end("8888%") == end("8%"), "the same sign at the end");
    }
}
