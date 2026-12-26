//! Main-thread state of the window and everything the user does with it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSBackingStoreType, NSBeep, NSCursor, NSEvent, NSEventModifierFlags, NSPasteboard, NSPasteboardTypeFileURL,
    NSPasteboardTypeString, NSView, NSWindow, NSWindowButton, NSWindowOcclusionState, NSWindowStyleMask,
    NSWindowTabbingMode, NSWindowTitleVisibility,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::CAMetalLayer;

use crate::draw::{
    self, Banner, BannerAction, Banners, CellSpan, CursorKey, CursorSpot, Frame, Kind, Layout, SelectMode, Selection,
    TabHit, cursor_spot,
};
use crate::keys::{self, Key, Mods};
use crate::links;
use crate::state::{self, WindowInfo};
use crate::theme::Theme;
use ferma_client::Writer;
use ferma_config::{Config, OptionAsMeta};
use ferma_core::Modes;
use ferma_proto::{EndHow, Frame as Place, Msg, Refused, Span, Status};
use ferma_render::Renderer;

use super::net::{Note, SharedRef};
use super::notify;
use super::settings::SettingsWindow;
use super::timing::{self, Timing};
use super::view::{FermaView, WindowDelegate};

mod later;
pub mod quick;

use later::{Go, Later};

/// The windows of the app (FR-WIN-4), by window number; a closed window leaves None
/// so that a late call for it finds nothing instead of another window.
type Apps = Vec<Option<App>>;
type Deferred = Box<dyn FnOnce(&mut Apps)>;

thread_local! {
    static APPS: RefCell<Apps> = const { RefCell::new(Vec::new()) };
    static DEFERRED: RefCell<Vec<Deferred>> = const { RefCell::new(Vec::new()) };
}

/// Which window a call is for.
#[derive(Clone, Copy)]
enum To {
    Window(usize),
    /// The key window, else the main one, else an ordinary one.
    Front,
    /// The ordinary window used last, of those on the screen when there are any: never the quick
    /// terminal (FR-TAB-19), which owns nothing the app needs. There is always one.
    Ordinary,
    /// The window that holds the settings window, else an ordinary one.
    Settings,
}

fn pick(apps: &mut Apps, to: To) -> Option<&mut App> {
    let index = match to {
        To::Window(w) => Some(w),
        To::Settings => apps.iter().position(|a| a.as_ref().is_some_and(|a| a.settings.is_some())),
        To::Front => {
            let by = |p: &dyn Fn(&App) -> bool| apps.iter().position(|a| a.as_ref().is_some_and(p));
            by(&|a| a.window.as_ref().is_some_and(|w| w.isKeyWindow()) || a.quick_has_keys())
                .or_else(|| by(&|a| a.window.as_ref().is_some_and(|w| w.isMainWindow())))
        }
        To::Ordinary => None,
    };
    let index = index.or_else(|| {
        // Of two alike the first: `max_by_key` takes the last it meets.
        let all = apps.iter().enumerate().rev().filter_map(|(i, a)| a.as_ref().map(|a| (i, a)));
        all.filter(|(_, a)| a.ordinary()).max_by_key(|(_, a)| (a.window_shown, a.used)).map(|(i, _)| i)
    })?;
    apps.get_mut(index)?.as_mut()
}

/// What a window shows, for the AppKit tests (`tests/appkit.rs`).
#[derive(Clone, Debug)]
pub struct Seen {
    pub wid: usize,
    /// The tab group of the window in fermad (FR-WIN-4).
    pub window_id: u32,
    pub shown: bool,
    /// FR-WIN-11: this is the quick terminal, and how far it is; it or a sheet on it has the
    /// keyboard (for any window); the pin of its bar, and whether it and its words are drawn.
    pub quick: Option<quick::Phase>,
    pub keys: bool,
    pub keep: Option<bool>,
    pub keep_drawn: [bool; 2],
    pub tabs: Vec<u32>,
    /// macOS shows some of the window: not hidden, not all covered (it draws only then).
    pub on_screen: bool,
    pub titles: Vec<String>,
    pub active: u32,
    /// Something pressed waits for its tab (FR-TAB-4).
    pub waits: bool,
    pub font_size: f32,
    pub background: [u8; 4],
    /// The cursor layer is hidden (the off phase of blinking); None without the layer.
    pub cursor_hidden: Option<bool>,
    pub settings_open: bool,
    pub banner: Option<String>,
    /// The buttons of the message: label and centre in pixels.
    pub banner_buttons: Vec<(String, f32, f32)>,
    /// Text of the screen rows of the active tab.
    pub screen: Vec<String>,
    /// Geometry in pixels: the grid origin, the cell, the tab bar height.
    pub grid: (f32, f32),
    pub cell: (f32, f32),
    pub bar_h: f32,
    /// ADR-0020: the bar's layer (pixels from the view's top left) and how many tabs have
    /// their picture; the centres of its buttons by name; each shown tab's ground colour and
    /// whether its close button shows; the window's close button, as AppKit places it.
    pub bar_layer: Option<(f32, f32, f32, f32)>,
    pub bar_drawn: usize,
    pub bar_buttons: Vec<(&'static str, f32, f32)>,
    pub tab_grounds: Vec<([u8; 4], bool, f64)>,
    /// The end of each tab given over to its close button (`Bar::tab_covers`).
    pub tab_covers: Vec<Option<(f64, f64)>>,
    pub tab_marks: Vec<&'static str>,
    /// FR-TAB-17: the strips shown, as Core Animation places them.
    pub strips: Vec<SeenStrip>,
    /// FR-TAB-15: the place of the window, and the one fermad was told (whole screen points).
    pub place: Option<(i32, i32, i32, i32)>,
    pub place_told: Option<(i32, i32, i32, i32)>,
    /// The titles as the bar draws them (FR-AG-10: with 🔕).
    pub bar_titles: Vec<String>,
    /// FR-TAB-18: the signs of agents before them.
    pub bar_agents: Vec<Option<ferma_render::tabbar::AgentSign>>,
    /// FR-AG-12: the lines under them, "" for none.
    pub bar_doing: Vec<String>,
    /// FR-AG-13: the shares in place of their numbers, "" for none; the mark of the account's
    /// limit at the end of the bar.
    pub bar_meters: Vec<String>,
    pub bar_limit: Option<String>,
    /// The text of the last Install Agent Hooks… sheet (FR-AG-3, FR-AG-13).
    pub hooks_sheet: String,
    pub lights: Option<(f32, f32, f32, f32)>,
    /// How many pictures the bar has asked for so far.
    pub bar_jobs: u64,
    /// How many times the bar set layers of a tab, a button or its own (FR-AG-12: a new line
    /// under a title sets none).
    pub bar_layer_sets: u64,
    /// A drag on the view may move the window (AppKit asks the view).
    pub view_moves_window: bool,
    /// The tab being dragged: its frame (pixels) and whether it is lifted; the copy that
    /// follows the pointer out of the window, when shown (its frame in screen points).
    pub dragged: Option<((f32, f32, f32, f32), bool)>,
    pub ghost: Option<(f64, f64, f64, f64)>,
    /// Tabs in the bar: id, left and right edge, left edge of the close button (pixels).
    pub bar: Vec<(u32, f32, f32, f32)>,
    /// FR-TAB-15: the pinned tabs and those asleep; for each tab in the bar whether its button
    /// is a pin (Some(true)), a close button (Some(false)) or not shown.
    pub pinned: Vec<u32>,
    pub asleep: Vec<u32>,
    pub pins: Vec<(u32, Option<bool>)>,
    /// A tab is being renamed (FR-TAB-6).
    pub renaming: Option<u32>,
    /// The drawable size of the Metal layer in pixels: one pixel while the window
    /// rests (NFR-MEM-5).
    pub drawable: (f64, f64),
    /// The size frames are drawn at, in pixels.
    pub frame: (f32, f32),
    /// Grid columns of the window, and whether text is selected.
    pub cols: usize,
    pub selected: bool,
    /// A mouse selection is under way (the button is down).
    pub selecting: bool,
    /// Tabs whose mark flashes after a BEL (FR-VT-12), and the frames drawn so far.
    pub flashing: Vec<u32>,
    pub frames: u64,
    /// The link underlined under the pointer (FR-IN-11): what it opens, its first and last cell.
    pub link: Option<(String, CellSpan)>,
    /// FR-TAB-13: the chip's mark and text, and its left and right edge in pixels.
    pub chip: Option<(String, f32, f32)>,
    /// The ground colour of the chip's picture.
    pub chip_ground: Option<[u8; 4]>,
    /// The chip's layer as Core Animation has it: its frame in pixels (x, y, width,
    /// height) when shown, and which picture it holds (to tell a new one).
    pub chip_layer: Option<(f32, f32, f32, f32)>,
    pub chip_picture: usize,
    /// FR-WIN-6: the session line's two sides as their pictures show them, and where they
    /// are (x, y, width, height in pixels); the folder's span on it.
    pub line: Option<(String, String)>,
    pub line_frames: [Option<(f32, f32, f32, f32)>; 2],
    pub line_path: Option<(f32, f32)>,
    /// ADR-0019: the front card, the light of the button under the pointer and the spinner,
    /// as Core Animation places them (pixels, x and y from the top left of the view's layer).
    pub notice_rects: [Option<(f32, f32, f32, f32)>; 3],
    /// FR-HIS-8: how far the view is scrolled back, the marks of commands on each row
    /// (RowFlags::MARKS bits) and the tooltip of the view.
    pub offset: usize,
    pub marks: Vec<u8>,
    pub tip: Option<String>,
    /// FR-HIS-6: the find bar (its text, what it says, whether typing goes into it) and the
    /// matches marked on the screen (view row, first cell, one past the last, current).
    pub find: Option<(String, String, bool)>,
    /// FR-WIN-7: the palette's query, chosen row and rows, while it is open.
    pub palette: Option<(String, Option<String>, Vec<String>)>,
    /// A sheet (an alert) is on the window.
    pub sheet: bool,
    /// FR-TAB-12: the rows of the list of tabs (`TabItem::told`), while it is open, and how many
    /// samples of processes it has taken in this window.
    pub overview: Option<Vec<String>>,
    pub overview_samples: u64,
    /// The open palette's rows, in any list.
    pub palette_lines: Option<Vec<String>>,
    pub found: Vec<(usize, usize, usize, bool)>,
}

/// A strip of progress, for the tests.
#[derive(Clone, Debug, PartialEq)]
pub struct SeenStrip {
    pub tab: u32,
    /// All of it, and the width of the part that is done.
    pub frame: (f32, f32, f32, f32),
    pub done: f32,
    pub color: [u8; 4],
}

/// For the tests: the next frame of any window records where it came from (only that one: a
/// stack read on every frame would hold the window up).
#[cfg(feature = "appkit-tests")]
pub static WHY_FRAME_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "appkit-tests")]
pub static WHY_FRAME: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Sets the size of the content of window `wid` in points, as dragging its edge does (tests).
pub fn set_content_size(wid: usize, width: f64, height: f64) {
    with_window(wid, |a| {
        if let Some(w) = &a.window {
            w.setContentSize(NSSize::new(width, height));
        }
    });
}

/// A point of the view of window `wid`, in pixels, as a point of its window (tests).
pub fn window_point(wid: usize, x: f32, y: f32) -> Option<(Retained<NSWindow>, NSPoint)> {
    with_window(wid, |a| {
        let s = f64::from(a.scale());
        let p = a.view.as_ref()?.convertPoint_toView(NSPoint::new(f64::from(x) / s, f64::from(y) / s), None);
        Some((a.window.clone()?, p))
    })
    .flatten()
}

/// Every window of the app, in the order they were opened.
pub fn seen() -> Vec<Seen> {
    APPS.with(|cell| {
        let Ok(apps) = cell.try_borrow() else { return Vec::new() };
        apps.iter()
            .flatten()
            .map(|a| {
                let s = a.shared.lock().unwrap();
                Seen {
                    wid: a.wid,
                    window_id: a.window_id,
                    shown: a.window_shown,
                    quick: a.quick.as_ref().map(|q| q.phase),
                    keys: a
                        .window
                        .as_ref()
                        .is_some_and(|w| w.isKeyWindow() || w.attachedSheet().is_some_and(|s| s.isKeyWindow())),
                    keep: a.bar_geo.keep.map(|_| a.config.quick.keep_open),
                    keep_drawn: [super::tabbar::Which::Keep, super::tabbar::Which::KeepWords]
                        .map(|w| a.bar.as_ref().is_some_and(|b| b.shows(w))),
                    on_screen: a
                        .window
                        .as_ref()
                        .is_some_and(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible)),
                    tabs: s.tabs.iter().map(|t| t.id).collect(),
                    titles: s.tabs.iter().map(|t| t.title.clone()).collect(),
                    active: s.active,
                    waits: a.later.waits(),
                    font_size: a.font_size,
                    background: a.theme.background.0,
                    cursor_hidden: a.cursor_layer.as_ref().map(|l| l.isHidden()),
                    settings_open: a.settings.is_some(),
                    banner: a.banners.shown().map(Banner::whole),
                    banner_buttons: {
                        let s = f64::from(a.scale());
                        a.notices.buttons().into_iter().map(|(l, x, y)| (l, (x * s) as f32, (y * s) as f32)).collect()
                    },
                    screen: (0..s.mirror.rows).map(|y| s.mirror.row_text(y)).collect(),
                    grid: a.layout.grid_origin(),
                    cell: (a.layout.cell_w, a.layout.cell_h),
                    bar_h: a.layout.bar_h,
                    bar: a.hits.iter().map(|h| (h.id, h.x0, h.x1, h.close_x0)).collect(),
                    bar_layer: a.bar.as_ref().and_then(|b| b.frame(f64::from(a.scale())).0),
                    bar_drawn: a.bar.as_ref().map_or(0, |b| b.frame(f64::from(a.scale())).1),
                    bar_buttons: a.bar_buttons(),
                    tab_grounds: a.bar.as_ref().map_or_else(Vec::new, |b| b.tab_grounds()),
                    tab_covers: a.bar.as_ref().map_or_else(Vec::new, |b| b.tab_covers()),
                    tab_marks: a.tab_marks.clone(),
                    strips: a.bar.as_ref().map_or_else(Vec::new, |b| b.strips(f64::from(a.scale()))),
                    place: a.window_frame().map(|f| (f.x, f.y, f.w, f.h)),
                    place_told: a.frame_told.map(|f| (f.x, f.y, f.w, f.h)),
                    bar_titles: a.bar_titles.clone(),
                    bar_agents: a.bar_agents.clone(),
                    bar_doing: a.bar_doing.clone(),
                    bar_meters: a.bar_meters.clone(),
                    bar_limit: a.bar_limit.clone(),
                    hooks_sheet: a.hooks_sheet.clone(),
                    lights: a.lights_frame(),
                    bar_jobs: a.bar.as_ref().map_or(0, |b| b.jobs()),
                    bar_layer_sets: a.bar.as_ref().map_or(0, |b| b.layer_sets()),
                    view_moves_window: a.view.as_ref().is_some_and(|v| v.mouseDownCanMoveWindow()),
                    dragged: a.drag_tab.and_then(|id| a.bar.as_ref()?.tab_frame(id, f64::from(a.scale()))),
                    ghost: a.ghost.as_ref().filter(|g| g.0.isVisible()).map(|g| {
                        let f = g.0.frame();
                        (f.origin.x, f.origin.y, f.size.width, f.size.height)
                    }),
                    pinned: s.tabs.iter().filter(|t| t.pinned).map(|t| t.id).collect(),
                    asleep: s.tabs.iter().filter(|t| t.asleep).map(|t| t.id).collect(),
                    pins: a.hits.iter().map(|h| (h.id, a.bar.as_ref().and_then(|b| b.tab_pin(h.id)))).collect(),
                    renaming: a.renaming.as_ref().map(|r| r.id),
                    drawable: a.layer.as_ref().map_or((0.0, 0.0), |l| {
                        let s = l.drawableSize();
                        (s.width, s.height)
                    }),
                    frame: (a.layout.width, a.layout.height),
                    cols: a.layout.cols,
                    selected: a.selection.is_some(),
                    selecting: a.selecting,
                    flashing: a.bell_flash.clone(),
                    frames: a.frames,
                    link: a.hover_link.as_ref().map(|h| (h.target.to_string(), (h.from, h.to))),
                    chip_ground: a.chip.as_ref().map(|_| bar_colors(&a.theme).pill.0),
                    chip_layer: a.bar.as_ref().and_then(|b| b.chip_frame(f64::from(a.scale())).0),
                    chip_picture: a.bar.as_ref().map_or(0, |b| b.chip_frame(f64::from(a.scale())).1),
                    line: (a.line_keys.iter().any(Option::is_some)).then(|| {
                        let text = |k: &Option<LineKey>| {
                            k.as_ref()
                                .map_or(String::new(), |k| k.cells.iter().map(|c| c.0).filter(|&c| c != '\0').collect())
                        };
                        (text(&a.line_keys[0]), text(&a.line_keys[1]))
                    }),
                    line_frames: [&a.line_left, &a.line_right].map(|l| {
                        l.as_ref().filter(|l| !l.isHidden()).map(|l| {
                            let f = l.frame();
                            let s = f64::from(a.scale());
                            let (x, y, w, h) = (f.origin.x * s, f.origin.y * s, f.size.width * s, f.size.height * s);
                            (x as f32, y as f32, w as f32, h as f32)
                        })
                    }),
                    line_path: a.line_path,
                    notice_rects: a.layer.as_ref().map_or([None; 3], |l| {
                        let s = f64::from(a.scale());
                        let h = l.bounds().size.height;
                        let flipped = l.isGeometryFlipped();
                        a.notices.rects(l).map(|r| {
                            r.map(|r| {
                                let y = if flipped { r.origin.y } else { h - r.origin.y - r.size.height };
                                (
                                    (r.origin.x * s) as f32,
                                    (y * s) as f32,
                                    (r.size.width * s) as f32,
                                    (r.size.height * s) as f32,
                                )
                            })
                        })
                    }),
                    chip: a.chip.as_ref().zip(a.bar_geo.chip).map(|(c, (x0, x1))| {
                        let s = a.scale();
                        (format!("{} {}", c.mark, c.text), x0 as f32 * s, x1 as f32 * s)
                    }),
                    offset: s.mirror.offset,
                    marks: (0..s.mirror.rows)
                        .map(|y| s.mirror.row_flags(y).intersection(ferma_core::RowFlags::MARKS).raw())
                        .collect(),
                    tip: a.view.as_ref().and_then(|v| v.toolTip()).map(|t| t.to_string()),
                    find: a.find.as_ref().map(|f| (f.text.clone(), f.label.clone(), f.focused)),
                    palette: a.palette_seen(),
                    sheet: a.window.as_ref().is_some_and(|w| w.attachedSheet().is_some()),
                    overview: a.overview_seen(),
                    overview_samples: a.overview_samples,
                    palette_lines: a.palette_lines(),
                    found: a.find_spans.iter().map(|s| (s.y, s.from, s.to, s.current)).collect(),
                }
            })
            .collect()
    })
}

/// For the tests: what Settings → History says of the pinned tabs, while it is open.
pub fn pinned_room() -> Option<String> {
    with_to(To::Settings, |a| a.settings.as_ref().map(|s| s.pinned_room())).flatten()
}

/// For the tests: the shortcut field of the settings, the line beside it and the one under it.
pub fn quick_settings_told() -> Option<[String; 3]> {
    with_to(To::Settings, |a| a.settings.as_ref().map(|s| s.quick_told())).flatten()
}

/// The number the next installed window gets.
pub fn next_window_number() -> usize {
    APPS.with(|a| a.borrow().len())
}

pub fn install(app: App) {
    APPS.with(|a| a.borrow_mut().push(Some(app)));
}

fn with_to<R>(to: To, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APPS.with(|cell| {
        let mut b = cell.try_borrow_mut().ok()?;
        pick(&mut b, to).map(f)
    })
}

/// Runs `f` with the front window unless the windows are already borrowed further up
/// the stack (AppKit calls back into the view from inside our own calls).
pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    with_to(To::Front, f)
}

pub fn with_window<R>(wid: usize, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    with_to(To::Window(wid), f)
}

/// Runs `f` with all windows now, or a moment later when they are busy.
pub fn later_global(f: impl FnOnce(&mut Apps) + 'static) {
    let mut f = Some(f);
    let done = APPS.with(|cell| match cell.try_borrow_mut() {
        Ok(mut b) => {
            (f.take().unwrap())(&mut b);
            true
        }
        Err(_) => false,
    });
    if let Some(f) = f.filter(|_| !done) {
        DEFERRED.with(|d| d.borrow_mut().push(Box::new(f)));
        dispatch2::DispatchQueue::main().exec_async(run_deferred);
    }
}

fn later_to(to: To, f: impl FnOnce(&mut App) + 'static) {
    later_global(move |apps| {
        if let Some(a) = pick(apps, to) {
            f(a);
        }
    });
}

/// Like [`with`], but when the windows are busy the call runs a moment later.
pub fn later(f: impl FnOnce(&mut App) + 'static) {
    later_to(To::Front, f);
}

pub fn later_window(wid: usize, f: impl FnOnce(&mut App) + 'static) {
    later_to(To::Window(wid), f);
}

/// For the settings window: its controls belong to whichever window holds it.
pub fn later_settings(f: impl FnOnce(&mut App) + 'static) {
    later_to(To::Settings, f);
}

pub fn later_all(f: impl Fn(&mut App) + 'static) {
    later_global(move |apps| apps.iter_mut().flatten().for_each(&f));
}

/// What was put off, in its order. The windows still busy (a call of AppKit that turns the run
/// loop): the same calls wait on, with a pause. Each try once wrapped them anew, with no pause:
/// after a second of that the call went thousands of wrappers deep, and the stack ran out.
fn run_deferred() {
    thread_local! {
        static AGAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    let mut pending: Vec<Deferred> = DEFERRED.with(|d| std::mem::take(&mut *d.borrow_mut()));
    let busy = APPS.with(|cell| match cell.try_borrow_mut() {
        Ok(mut apps) => {
            pending.drain(..).for_each(|f| f(&mut apps));
            false
        }
        Err(_) => true,
    });
    if !busy || pending.is_empty() {
        return;
    }
    DEFERRED.with(|d| d.borrow_mut().splice(0..0, pending).for_each(drop));
    if !AGAIN.replace(true) {
        let again = || {
            AGAIN.set(false);
            run_deferred();
        };
        match dispatch2::DispatchTime::try_from(Duration::from_millis(10)) {
            Ok(t) => drop(dispatch2::DispatchQueue::main().after(t, again)),
            Err(_) => dispatch2::DispatchQueue::main().exec_async(again),
        }
    }
}

/// Before a key: what was put off by the one before it (FR-TAB-4). AppKit hands on the presses that
/// wait before it runs the main queue, and Cmd+W right after Enter in the palette closed the tab in
/// front, not the one chosen there. What is put off may put off more, a time or two.
pub fn before_a_key() {
    for _ in 0..8 {
        let idle = APPS.with(|c| c.try_borrow_mut().is_ok());
        if !idle || DEFERRED.with(|d| d.borrow().is_empty()) {
            return;
        }
        run_deferred();
    }
}

/// Runs `f` on the main thread from the run loop, not from a block of the main queue. A question
/// (`runModal`) and a menu turn a run loop of their own until the user answers; inside a block of
/// the main queue that loop runs no other block of it (review): no window drew, no news of fermad
/// came, no notification went out while "Quit Ferma?" or a tab's menu was open.
pub fn from_run_loop(f: impl FnOnce() + 'static) {
    use objc2_core_foundation::{CFRunLoop, kCFRunLoopCommonModes};
    let Some(main) = CFRunLoop::main() else { return };
    let f = std::cell::Cell::new(Some(f));
    let block = block2::RcBlock::new(move || {
        if let Some(f) = f.take() {
            f();
        }
    });
    // SAFETY: the mode is a constant of Core Foundation; the run loop copies the block and runs it
    // on this, the main, thread, where it was made.
    unsafe { main.perform_block(kCFRunLoopCommonModes.map(|m| m.as_ref()), Some(&block)) };
    main.wake_up();
}

thread_local! {
    /// Questions not asked yet, with their windows, and whether one is open: news of fermad come
    /// while it is, and the next question waits for its answer.
    static ASKS: RefCell<std::collections::VecDeque<(usize, Ask)>> = const { RefCell::new(std::collections::VecDeque::new()) };
    static ASKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Called on the main thread when the network thread of window `wid` has news. When the windows are
/// busy, a moment later: what is typed may wait for the news (FR-TAB-4), and fermad has told them.
pub fn wake(wid: usize) {
    thread_local! {
        /// The windows that will look a moment later anyway.
        static WILL: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    }
    let busy = APPS.with(|c| c.try_borrow_mut().is_err());
    if busy && WILL.with(|w| w.borrow().contains(&wid)) {
        return;
    }
    if busy {
        WILL.with(|w| w.borrow_mut().push(wid));
    }
    later_global(move |apps| {
        WILL.with(|w| w.borrow_mut().retain(|&w| w != wid));
        let asks = pick(apps, To::Window(wid)).map(App::on_network).unwrap_or_default();
        if asks.is_empty() {
            return;
        }
        ASKS.with(|q| q.borrow_mut().extend(asks.into_iter().map(|a| (wid, a))));
        if !ASKING.replace(true) {
            from_run_loop(|| {
                while let Some((wid, ask)) = ASKS.with(|q| q.borrow_mut().pop_front()) {
                    put(wid, ask);
                }
                ASKING.set(false);
            });
        }
    });
}

/// Asks the user and tells fermad: with a dialog that stops every window of Ferma, or on the quick
/// terminal with a sheet, for a dialog could open in another Space than the one it was called in.
fn put(wid: usize, ask: Ask) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // It waited for the answer to another one: its tab may have gone meanwhile.
    if let Ask::Tab { session, .. } | Ask::Pinned { session, .. } = &ask
        && !with_window(wid, |a| a.has_tab(*session)).unwrap_or(false)
    {
        return;
    }
    // One question at a time: the one on the quick terminal gives way, as with its Cancel.
    let sheet = with_window(wid, |a| a.window.clone().filter(|_| a.quick_has_keys())).flatten();
    quick::cancel_sheet();
    let alert = question(mtm, &ask);
    let Some(window) = sheet else {
        if matches!(ask, Ask::End { .. } | Ask::Unsaved { .. }) {
            // Asked from the Dock's Quit, Ferma may be behind other apps.
            NSApplication::sharedApplication(mtm).activate();
        }
        let choice = ask.choice(alert.runModal());
        return answer(wid, ask, choice);
    };
    let ask = std::cell::Cell::new(Some(ask));
    let done = block2::RcBlock::new(move |response: isize| {
        let Some(ask) = ask.take() else { return };
        let choice = ask.choice(response);
        // It may be cancelled from inside the app's borrow, and the window hides after an answer
        // when the keyboard is elsewhere by then.
        from_run_loop(move || {
            answer(wid, ask, choice);
            later_window(wid, |a| a.quick_lost_keys());
        });
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&done));
    if let Some(s) = window.attachedSheet() {
        // Cmd+Q asks its own question, and an update quits.
        s.setPreventsApplicationTerminationWhenModal(false);
    }
}

/// Tells fermad what the user chose.
fn answer(wid: usize, ask: Ask, choice: EndChoice) {
    // The end of all, or of the window's tabs: fermad may have gone while the question was open;
    // then there is nobody to ask, and Ferma quits or the window closes at once.
    let end = |all: bool, how: EndHow| {
        let sent = with_window(wid, |a| {
            a.end_pending = a.connected;
            if a.connected {
                a.send(&Msg::End { all, how });
            }
            a.connected
        });
        if sent == Some(false) {
            if all { quit_app() } else { later_global(move |apps| close_now(apps, wid)) }
        }
    };
    match (ask, choice) {
        (Ask::Pinned { session, .. } | Ask::Tab { session, .. }, EndChoice::End) => {
            with_window(wid, |a| a.send(&Msg::TabClose { session, force: true }));
        }
        (Ask::Pinned { session, .. } | Ask::Tab { session, .. }, EndChoice::Keep) => keep_in_background(wid, session),
        (Ask::Others { session, asked, .. }, EndChoice::End) => {
            let mut ids = ferma_proto::ListBuf::default();
            for id in &asked {
                ids.push_str(id);
            }
            with_window(wid, |a| a.send(&Msg::CloseOthers { session, force: true, asked: ids.as_list() }));
        }
        (Ask::Unsaved { all, .. }, EndChoice::End) => end(all, EndHow::Unsaved),
        (Ask::End { all, .. }, EndChoice::End) => end(all, EndHow::Force),
        (Ask::End { all, .. }, EndChoice::Keep) => end(all, EndHow::KeepBusy),
        (Ask::End { .. } | Ask::Unsaved { .. }, _) => {
            with_window(wid, |a| a.end_pending = false);
        }
        (Ask::Pinned { .. } | Ask::Tab { .. } | Ask::Others { .. }, _) => {}
    }
}

/// A question the window asks once the borrow of the window list is over: the modal
/// dialog runs the run loop, and other windows may need the list meanwhile.
pub enum Ask {
    Tab {
        session: u32,
        what: String,
    },
    /// FR-TAB-15: a pinned tab closes, and its history goes with it.
    Pinned {
        session: u32,
        title: String,
        what: String,
        lines: u64,
    },
    End {
        all: bool,
        what: Vec<String>,
        pinned: u32,
    },
    /// FR-HIS-9: the pinned tabs could not be saved.
    Unsaved {
        all: bool,
        tabs: u32,
        error: String,
    },
    Others {
        session: u32,
        what: Vec<String>,
        asked: Vec<String>,
    },
}

/// The user asked to quit, or fermad has no session left: the next `terminate:` goes through.
static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The AppKit tests watch a quit instead of having it end their process.
static HOLD_QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ASKED_TO_END: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn quitting() -> bool {
    QUITTING.load(std::sync::atomic::Ordering::Relaxed)
}

/// For the AppKit tests: a quit is recorded (`quitting`) and the process goes on.
pub fn hold_quit() {
    HOLD_QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The app would terminate now: true when it may. In the AppKit tests the quit is only
/// recorded, so a scenario never passes by the process ending with 0.
pub fn may_terminate() -> bool {
    QUITTING.store(true, std::sync::atomic::Ordering::Relaxed);
    ASKED_TO_END.store(true, std::sync::atomic::Ordering::Relaxed);
    !HOLD_QUIT.load(std::sync::atomic::Ordering::Relaxed)
}

/// For the AppKit tests: AppKit let the quit through to the app's delegate.
pub fn asked_to_end() -> bool {
    ASKED_TO_END.load(std::sync::atomic::Ordering::Relaxed)
}

/// Quits for an update (FR-UPD-1): no question and no session ends, as after a crash; the
/// new Ferma takes the sessions over from fermad (FR-SES-10).
pub fn quit_for_update() {
    quit_app();
}

/// Quits the app; fermad follows on its own when no session and no client are left
/// (FR-WIN-3, FR-SES-7).
pub fn quit_app() {
    if QUITTING.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        // A sheet or a question that is open would have `terminate:` do nothing, without a word:
        // an update waited for a quit that never came. Nothing is left to ask about now.
        for w in app.windows() {
            w.setPreventsApplicationTerminationWhenModal(false);
            if let Some(sheet) = w.attachedSheet() {
                sheet.setPreventsApplicationTerminationWhenModal(false);
            }
        }
        app.terminate(None);
    }
}

/// The quit for an update did not come about: this Ferma goes on, and the next Cmd+Q asks again.
pub fn quit_called_off() {
    QUITTING.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// Cmd+Q, the Dock's Quit (FR-WIN-3): fermad is asked to end every session and says
/// whether one has work. False when no window reaches fermad: then the app just quits.
pub fn ask_quit() -> bool {
    APPS.with(|c| {
        let Ok(mut apps) = c.try_borrow_mut() else { return false };
        // Cmd+Q again while the first is asked or answered: one question at a time.
        if apps.iter().flatten().any(|a| a.end_pending) {
            return true;
        }
        // The window with the keyboard asks: the question comes where the user is.
        let front = pick(&mut apps, To::Front).filter(|a| a.connected).map(|a| a.wid);
        let front = front.or_else(|| apps.iter().flatten().find(|a| a.connected).map(|a| a.wid));
        let Some(a) = front.and_then(|w| apps[w].as_mut()) else { return false };
        a.send(&Msg::End { all: true, how: EndHow::Ask });
        a.end_pending = true;
        true
    })
}

/// Opens another window with its own connection to fermad (FR-WIN-4); `adopt`
/// non-zero takes that tab into it, otherwise it shows a window no one shows yet
/// or a new one with a shell.
pub fn open_new_window(adopt: u32) {
    open_window_with(adopt, false, String::new(), None);
}

/// FR-TAB-15: a window of the last run opens again with its tabs (`window`, its number in
/// fermad) where it was.
fn open_window_at(window: u32, frame: Place) {
    open_window_with(0, false, String::new(), Some((window, frame)));
}

/// The agent of New Claude Code Tab Here and Cmd+Enter in New Tab in Folder…. The window's
/// scenarios give their own (a script), so that no real agent starts from a test.
fn agent_program() -> String {
    #[cfg(feature = "appkit-tests")]
    if let Ok(p) = std::env::var("FERMA_TEST_AGENT") {
        return p;
    }
    "claude".into()
}

/// FR-WIN-8: Ferma from Finder (a service, the Dock icon): a tab in `path` in the window in
/// front, brought forward, or a new window when none is shown or `window` asks for one.
/// `folder`: the URL names a folder (Finder's end in "/"); one without the "/" is looked at.
/// A file's folder counts, and a package's (an app, a project: what Finder shows as one item,
/// `NSURLIsPackageKey`). The looks run off the main thread: Finder may name a network disk.
pub fn from_finder(path: PathBuf, folder: bool, window: bool) {
    let _ = std::thread::Builder::new().name("ferma-finder".into()).spawn(move || {
        let parent = |p: PathBuf| p.parent().map(Path::to_path_buf).unwrap_or(p);
        let folder = folder || path.is_dir();
        // Packages have an extension (.app, .xcodeproj, .rtfd); a plain folder is not looked at.
        let package = |p: &Path| {
            p.extension().is_some() && {
                let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
                // SAFETY: a key constant of Foundation.
                let key = unsafe { objc2_foundation::NSURLIsPackageKey };
                let keys = objc2_foundation::NSArray::from_slice(&[key]);
                url.resourceValuesForKeys_error(&keys)
                    .ok()
                    .and_then(|v| v.objectForKey(key))
                    .and_then(|v| v.downcast::<objc2_foundation::NSNumber>().ok())
                    .is_some_and(|n| n.boolValue())
            }
        };
        let dir = if folder && !package(&path) { path } else { parent(path) };
        let dir = dir.to_string_lossy().into_owned();
        dispatch2::DispatchQueue::main().exec_async(move || {
            later_global(move |apps| {
                let Some(mtm) = MainThreadMarker::new() else { return };
                let ns = NSApplication::sharedApplication(mtm);
                // The window in front as the screen has them (Ferma is not active when a
                // service asks: none is key).
                let order = ns.orderedWindows();
                let front = order.iter().find_map(|w| {
                    apps.iter()
                        .flatten()
                        .position(|a| a.ordinary() && a.window_shown && a.window.as_deref().is_some_and(|x| x == &*w))
                });
                let front = front.and_then(|i| apps.iter_mut().flatten().nth(i));
                match front {
                    Some(a) if !window => {
                        if let Some(w) = &a.window {
                            if w.isMiniaturized() {
                                w.deminiaturize(None);
                            }
                            w.makeKeyAndOrderFront(None);
                        }
                        bring_forward(&ns);
                        a.open_in_folder(dir, crate::palette::Open::Tab);
                    }
                    _ => {
                        bring_forward(&ns);
                        open_window_in(dir);
                    }
                }
            });
        });
    });
}

/// FR-WIN-8: Ferma in front when Finder asked for it. `activate()` alone is cooperative on
/// macOS 14 and later (the app in front must yield, and Finder does not when it calls a
/// service); the user asked for Ferma, so it comes forward as Terminal does.
fn bring_forward(ns: &NSApplication) {
    #[allow(deprecated)]
    ns.activateIgnoringOtherApps(true);
}

/// FR-WIN-7: a new window whose first tab starts in `cwd` (New Tab in Folder… with Option).
pub fn open_window_in(cwd: String) {
    open_window_with(0, false, cwd, None);
}

/// `hidden`: the window takes the tab `adopt` and stays in the background, never shown
/// until asked (Keep in Background of a tab).
fn open_window_with(adopt: u32, hidden: bool, cwd: String, at: Option<(u32, Place)>) {
    timing::mark("window_request");
    if !hidden {
        quick::chosen();
    }
    dispatch2::DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else { return };
        // A window kept in the background hides with its tabs: Cmd+N brings it back
        // instead of starting another shell next to tabs nobody sees.
        if adopt == 0 && !hidden && cwd.is_empty() && at.is_none() {
            let shown = APPS.with(|c| {
                let Ok(mut b) = c.try_borrow_mut() else { return false };
                hidden_window(&mut b).map(App::show_window).is_some()
            });
            if shown {
                return;
            }
        }
        let (config, dark) =
            with(|a| (a.config.clone(), a.system_dark)).unwrap_or_else(|| (ferma_config::load().0, false));
        let opened = ferma_client::Conn::connect(&ferma_client::socket_path()).and_then(|mut conn| {
            // On the main thread: every window waits with it.
            conn.hello_within(ferma_proto::ClientKind::Window, Duration::from_secs(3))?;
            let writer = conn.writer()?;
            Ok((conn, writer))
        });
        let (conn, writer) = match opened {
            Ok(c) => c,
            Err(e) => {
                with(|a| {
                    a.banners.say(Banner::text(format!("A new window could not reach fermad: {e}.")).kind(Kind::Error));
                    a.redraw(false);
                });
                return;
            }
        };
        let shared = std::sync::Arc::new(std::sync::Mutex::new(super::net::Shared::default()));
        let wid = next_window_number();
        let run = conn.run().to_string();
        super::net::spawn(conn, std::sync::Arc::clone(&shared), wid);
        // NSZeroPoint leaves the front window where it is and gives the next place.
        let cascade =
            with_to(To::Ordinary, |a| a.window.as_ref().map(|w| w.cascadeTopLeftFromPoint(NSPoint::new(0.0, 0.0))))
                .flatten();
        let mut app = App::new(mtm, config, Vec::new(), shared, writer, wid);
        app.run = run;
        app.adopt = adopt;
        app.start_hidden = hidden;
        app.start_cwd = cwd;
        if let Some((window, frame)) = at {
            app.window_id = window;
            app.start_frame = Some(frame).filter(Place::is_known);
        }
        app.cascade_from = cascade;
        app.system_dark = dark;
        install(app);
        with_window(wid, |a| {
            a.send(&Msg::Appearance { dark });
            a.open_window();
        });
    });
}

/// The red button (FR-WIN-3): fermad ends the window's tabs, or says which have work and
/// the window asks; once its tabs are gone the window closes (`close_now`). A window that
/// lost fermad closes at once.
pub fn request_close(wid: usize) {
    // Out of windowShouldClose: the window is closed and released after AppKit is done with it.
    dispatch2::DispatchQueue::main().exec_async(move || {
        let asked = with_window(wid, |a| {
            // A second click while the first is asked or answered: one question at a time.
            a.end_pending
                || a.connected && {
                    a.send(&Msg::End { all: false, how: EndHow::Ask });
                    a.end_pending = true;
                    true
                }
        });
        if asked != Some(true) {
            later_global(move |apps| close_now(apps, wid));
        }
    });
}

/// The Dock icon was clicked; `visible`: AppKit sees a window of Ferma on the screen. With no
/// ordinary one there a hidden window with tabs comes back first. The quick terminal is no answer
/// to a click on the Dock (FR-WIN-11), and one AppKit sees keeps it from bringing back a window
/// from the Dock itself.
pub fn reopen(visible: bool) {
    later_global(move |apps| {
        if apps.iter().flatten().any(|a| a.ordinary() && a.on_screen()) {
            return;
        }
        let docked = apps.iter().flatten().filter(|a| a.ordinary() && a.window_shown).find_map(|a| a.window.clone());
        match docked {
            Some(w) if visible => w.deminiaturize(None),
            Some(_) => {}
            None => show_hidden(apps),
        }
    });
}

fn show_hidden(apps: &mut Apps) {
    if let Some(a) = hidden_window(apps) {
        a.show_window();
    }
}

/// The hidden window that comes back: one with tabs, when there is one.
fn hidden_window(apps: &mut Apps) -> Option<&mut App> {
    let hidden = |a: &&mut App| a.ordinary() && a.window.is_some() && !a.window_shown;
    let i = apps.iter_mut().flatten().filter(hidden).position(|a| a.tab_count() > 0).unwrap_or(0);
    apps.iter_mut().flatten().filter(hidden).nth(i)
}

/// A command of the menu bar answers in a window (FR-UPD-2): with all of them in the Dock or
/// hidden one comes back, and one behind another window of Ferma (Settings) comes in front.
pub fn show_some_window() {
    later_global(|apps| {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let ordinary = || apps.iter().flatten().filter(|a| a.ordinary());
        let shown = || ordinary().filter(|a| a.window_shown).filter_map(|a| a.window.as_ref());
        let order = NSApplication::sharedApplication(mtm).orderedWindows();
        let on_screen = order.iter().filter(|w| w.isVisible());
        let front = on_screen.enumerate().find(|(_, w)| shown().any(|x| **x == **w));
        if let Some((i, w)) = front {
            // The quick terminal is a panel, and `orderedWindows` has none.
            if i > 0 || quick::has_keys(mtm) {
                quick::come_forward(mtm, Some(&w));
            }
            return;
        }
        if shown().any(|w| !w.isMiniaturized()) {
            return;
        }
        if let Some(w) = shown().next() {
            if quick::has_keys(mtm) {
                quick::come_forward(mtm, None);
            }
            w.deminiaturize(None);
            return;
        }
        show_hidden(apps);
    });
}

/// A window without tabs: with another window shown it goes for good; the last one hides
/// and the app stays for the sessions left in the background (FR-WIN-3).
fn close_now(apps: &mut Apps, wid: usize) {
    if let Some(a) = apps.get_mut(wid).and_then(Option::as_mut).filter(|a| !a.ordinary()) {
        return a.quick_hide(true);
    }
    // Only a window fermad has named can take the tabs. A window without tabs gives nothing
    // away: it goes for good next to any other window, also a hidden one (ADR-0014), so the
    // Dock icon never brings back an empty window instead of the one with the work.
    let empty = apps.get(wid).and_then(Option::as_ref).is_some_and(|a| a.tab_count() == 0);
    let windows: Vec<WindowInfo> = apps
        .iter()
        .flatten()
        // FR-TAB-19: no other window takes its place for the quick terminal's sake.
        .filter(|a| a.ordinary())
        .map(|a| WindowInfo { wid: a.wid, shown: a.window_shown || empty, window_id: a.window_id })
        .collect();
    let into = state::close_target(&windows, wid);
    let Some(me) = apps.get_mut(wid).and_then(Option::as_mut) else { return };
    let Some((other, into)) = into else {
        me.hide_window();
        return;
    };
    let settings = me.settings.take();
    me.close_for_good(into);
    apps[wid] = None;
    // The settings window stays open; another window holds it now.
    if let Some(o) = apps.get_mut(other).and_then(Option::as_mut) {
        o.settings = o.settings.take().or(settings);
    }
    set_badge(apps);
}

/// Window → Merge All Windows: every tab into the front window. The quick terminal keeps its own
/// and takes none (FR-TAB-19); chosen in it, the ordinary window used last gets them, on the
/// screen for the user to see.
pub fn merge_all() {
    later_global(|apps| {
        let Some(front) = pick(apps, To::Ordinary).map(|a| (a.wid, a.window_id)).filter(|f| f.1 != 0) else { return };
        for i in 0..apps.len() {
            if i == front.0 || apps[i].as_ref().is_some_and(|a| !a.ordinary()) {
                continue;
            }
            if let Some(a) = apps[i].as_mut() {
                let settings = a.settings.take();
                let from = a.window_id;
                a.close_for_good(front.1);
                apps[i] = None;
                if let Some(f) = apps[front.0].as_mut() {
                    // FR-TAB-4: this window asks for them too: what is pressed next is about all.
                    f.send(&Msg::TabsFrom { window: from });
                    f.settings = f.settings.take().or(settings);
                }
            }
        }
        if let Some(f) = apps[front.0].as_mut().filter(|f| !f.window_shown) {
            f.show_window();
        }
        set_badge(apps);
    });
}

/// A tab dragged out of window `wid` and let go at `at` (screen points) over window
/// number `top` (the topmost there): into that window's tab bar, else into a new
/// window (FR-WIN-4).
pub fn drop_tab(wid: usize, session: u32, at: NSPoint, top: isize) {
    later_global(move |apps| {
        let target = apps
            .iter()
            .flatten()
            .filter(|a| a.wid != wid && a.window_id != 0)
            .filter(|a| a.window.as_ref().is_some_and(|w| w.windowNumber() == top))
            .find_map(|a| a.drop_index(at).map(|i| (a.window_id, i)));
        let Some(me) = apps.get_mut(wid).and_then(Option::as_mut) else { return };
        match target {
            Some((window, index)) => me.send(&Msg::TabToWindow { session, window, index }),
            // Its only tab: a new window would leave this one empty for nothing (not the quick
            // terminal, which hides then); a tab that ended during the drag goes nowhere (a new
            // window would start a new shell).
            None if (me.tab_count() > 1 || !me.ordinary()) && me.has_tab(session) => open_new_window(session),
            None => {}
        }
    });
}

/// The window that has the tab shows it.
pub fn focus_anywhere(session: u32) {
    focus_in_window(session, false);
}

/// `clicked`: a click on its notification, for which macOS brought Ferma forward.
fn focus_in_window(session: u32, clicked: bool) {
    later_global(move |apps| {
        if apps.iter().flatten().any(|a| !a.ordinary() && a.has_tab(session)) {
            quick::read_settings(apps);
        }
        let owner = apps.iter().position(|a| a.as_ref().is_some_and(|a| a.has_tab(session)));
        match owner.and_then(|w| apps.get_mut(w)).and_then(Option::as_mut) {
            Some(a) if !a.ordinary() => a.quick_focus(session, clicked),
            Some(a) => a.focus_session(session),
            // Gone meanwhile (a menu built before it closed): Ferma comes forward, no
            // window's tab or selection is touched.
            None => {
                if let Some(mtm) = MainThreadMarker::new() {
                    NSApplication::sharedApplication(mtm).activate();
                }
            }
        }
    });
}

/// FR-AG-5: a click on a notification of `session` of `run`: its tab, or only Ferma when it is of
/// a fermad that has gone.
pub fn focus_told(session: u32, run: &str) {
    let same = APPS.with(|c| c.try_borrow().is_ok_and(|apps| apps.iter().flatten().any(|a| a.run == run)));
    // 0: no session has this number.
    focus_in_window(if same { session } else { 0 }, true);
}

/// FR-AG-14: an answer from a notification of `session` of `run`, about `wait`: a text for the
/// agent, or None to decline its request. No window comes forward unless it cannot go.
pub fn answer_told(session: u32, run: String, wait: u64, reply: Option<String>) {
    later_global(move |apps| {
        let owner = apps.iter_mut().flatten().find(|a| a.connected && a.run == run && a.has_tab(session));
        if let Some(a) = owner {
            return a.answer_agent(session, wait, reply);
        }
        if let Some(text) = reply
            && let Some(a) = pick(apps, To::Front)
        {
            a.reply_unsent(text, "Your reply was not sent: its tab is not open any more.");
        }
        dispatch2::DispatchQueue::main().exec_async(move || focus_told(session, &run));
    });
}

/// FR-TAB-10: a session chosen in window `wid`'s palette: one of a hidden window comes into
/// `wid` (as Open Here), any other is shown where it is.
/// When it cannot move now (this window not yet named by fermad, its owner reconnecting) it
/// is shown where it is, as before.
pub fn bring_or_focus(wid: usize, session: u32) {
    later_global(move |apps| {
        let here = apps.get(wid).and_then(Option::as_ref).is_some_and(|a| a.window_id != 0 && a.connected);
        // One of the quick terminal is shown in it (FR-TAB-19).
        let hidden = apps
            .iter()
            .flatten()
            .any(|a| a.wid != wid && a.ordinary() && !a.window_shown && a.connected && a.has_tab(session));
        if here && hidden { open_here(wid, session) } else { focus_anywhere(session) }
    });
}

/// From the menu bar: Ferma in front: a shown window (brought back if minimized), else a
/// hidden one with tabs.
pub fn show_ferma() {
    quick::chosen();
    later_global(|apps| {
        let shown = apps.iter_mut().flatten().find(|a| a.ordinary() && a.window_shown && a.window.is_some());
        match shown {
            Some(a) => {
                if let Some(w) = &a.window {
                    if w.isMiniaturized() {
                        w.deminiaturize(None);
                    }
                    w.makeKeyAndOrderFront(None);
                }
            }
            None => {
                let tabs = |a: &&mut App| a.ordinary() && a.window.is_some() && a.tab_count() > 0;
                if let Some(a) = apps.iter_mut().flatten().find(tabs) {
                    a.show_window();
                } else if quick::is_on() {
                    // No session is left, and Ferma runs on for the quick terminal.
                    show_hidden(apps);
                }
            }
        }
        if let Some(mtm) = MainThreadMarker::new() {
            NSApplication::sharedApplication(mtm).activate();
        }
    });
}

/// What the chip's picture shows: its characters and colours, its size, its ground.
/// What the chip's picture was made of: the chip, its size in pixels, the bar's ground and
/// text colours, the font and its size.
/// FR-WIN-6: what a side of the session line's picture shows.
#[derive(PartialEq)]
struct LineKey {
    cells: crate::status::Cells,
    size: (usize, usize),
    ground: ferma_render::Rgba,
    font: String,
    font_size: u32,
}

/// After a change of tabs, statuses or windows: the Dock badge counts waiting tabs of every
/// window (FR-AG-6); shown windows tell in their chip what goes on in hidden ones
/// (FR-TAB-13); the menu bar item counts what works or waits (FR-AG-9).
fn set_badge(apps: &mut Apps) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let (mut working, mut waiting) = (0, 0);
    // In hidden windows: sessions, of them waiting, working, done with a turn.
    let mut bg = (0, 0, 0, 0);
    // A window that gave up on fermad knows nothing true of its tabs: it is not counted. One
    // still connecting (a hand-over takes a moment) is, so nothing blinks meanwhile.
    for a in apps.iter().flatten().filter(|a| a.connected || a.reconnecting) {
        // The quick terminal is hidden most of the time: that is no news.
        let hidden = a.ordinary() && a.window.is_some() && !a.window_shown;
        for t in &a.shared.lock().unwrap().tabs {
            let (w, k) = (t.status.waits(), t.status == Status::Working);
            // FR-AG-10: a muted tab is not counted on the Dock or in the menu bar.
            waiting += usize::from(w && !t.muted);
            working += usize::from(k && !t.muted);
            if hidden {
                let d = usize::from(t.status == Status::TurnDone);
                bg = (bg.0 + 1, bg.1 + usize::from(w), bg.2 + usize::from(k), bg.3 + d);
            }
        }
    }
    notify::set_badge(mtm, waiting);
    for a in apps.iter_mut().flatten() {
        let counts = if a.window_shown && a.ordinary() { bg } else { (0, 0, 0, 0) };
        a.set_background(counts);
    }
    let on = apps.iter().flatten().any(|a| a.config.menu_bar_icon);
    super::overview::status_item(on, working, waiting);
}

/// FR-TAB-13: sessions of hidden windows, for the chip of window `wid`.
pub fn background_tabs(wid: usize) -> Vec<super::overview::Item> {
    APPS.with(|c| {
        let Ok(apps) = c.try_borrow() else { return Vec::new() };
        apps.iter()
            .flatten()
            .filter(|a| a.wid != wid && a.ordinary() && (a.connected || a.reconnecting))
            .filter(|a| a.window.is_some() && !a.window_shown)
            .flat_map(|a| a.items())
            .collect()
    })
}

/// FR-AG-9: sessions working or waiting for input, in every window.
pub fn live_tabs() -> Vec<super::overview::Item> {
    APPS.with(|c| {
        let Ok(apps) = c.try_borrow() else { return Vec::new() };
        apps.iter()
            .flatten()
            .filter(|a| a.connected || a.reconnecting)
            .flat_map(|a| a.items())
            .filter(|i| i.status == Status::Working || i.status.waits())
            .collect()
    })
}

/// FR-TAB-13: Open Here: a session of a hidden window moves into window `wid` and is
/// shown there (fermad activates it).
pub fn open_here(wid: usize, session: u32) {
    later_global(move |apps| {
        let elsewhere = apps.iter().flatten().any(|a| a.wid != wid && a.has_tab(session));
        if let Some(a) = apps.get_mut(wid).and_then(Option::as_mut).filter(|a| a.window_id != 0) {
            if elsewhere {
                a.tab_comes(session);
            }
            a.make_key();
        }
    });
}

/// FR-TAB-13: Show Background Windows: every hidden window with tabs comes back.
pub fn show_background() {
    later_global(|apps| {
        for a in apps.iter_mut().flatten() {
            if a.ordinary() && a.window.is_some() && !a.window_shown && a.tab_count() > 0 {
                a.show_window();
            }
        }
    });
}

/// Where the chip's menu opens: under the chip, in the window's view.
pub fn chip_anchor(wid: usize) -> Option<(Retained<NSView>, NSPoint)> {
    with_window(wid, |a| {
        a.chip.as_ref()?;
        let (x0, _) = a.bar_geo.chip?;
        let view: Retained<NSView> = Retained::into_super(a.view.clone()?);
        Some((view, NSPoint::new(x0, crate::tabbar::BAR)))
    })
    .flatten()
}

/// ADR-0020: where a menu of the bar opens: under its button (`sessions`, `menu` — beside
/// "+" — or `overflow`).
pub fn bar_anchor(wid: usize, part: &str) -> Option<(Retained<NSView>, NSPoint)> {
    with_window(wid, |a| {
        let g = &a.bar_geo;
        let x0 = match part {
            "sessions" => g.sessions?.0,
            "menu" => g.plus.0,
            _ => g.overflow?.0.0,
        };
        let view: Retained<NSView> = Retained::into_super(a.view.clone()?);
        Some((view, NSPoint::new(x0, crate::tabbar::BAR)))
    })
    .flatten()
}

/// ADR-0020: every session of every window, for the bar's button of all sessions; each with
/// the number of its window (1 for this one).
pub fn all_tabs(wid: usize) -> Vec<(bool, super::overview::Item)> {
    APPS.with(|c| {
        let Ok(apps) = c.try_borrow() else { return Vec::new() };
        let mut out: Vec<(bool, super::overview::Item)> = Vec::new();
        for a in apps.iter().flatten().filter(|a| a.connected || a.reconnecting) {
            out.extend(a.items().into_iter().map(|i| (a.wid == wid, i)));
        }
        // This window's first.
        out.sort_by_key(|(here, _)| !*here);
        out
    })
}

/// ADR-0020: the tabs of window `wid`, for the button of those that do not fit.
pub fn window_tabs(wid: usize) -> Vec<super::overview::Item> {
    with_window(wid, |a| a.items()).unwrap_or_default()
}

/// FR-TAB-16: the items of the menu of tab `session` and the view it opens in; None when the
/// tab is gone.
pub fn tab_menu(wid: usize, session: u32) -> Option<(Vec<state::TabItem>, Retained<NSView>)> {
    with_window(wid, |a| {
        let items = state::tab_menu(&a.shared.lock().unwrap().tabs, session, a.home());
        let view: Retained<NSView> = Retained::into_super(a.view.clone()?);
        (!items.is_empty()).then_some((items, view))
    })
    .flatten()
}

/// FR-IN-13: the items of the menu of the text and the view it opens in.
pub fn text_menu(wid: usize) -> Option<(Vec<state::TextItem>, Retained<NSView>)> {
    with_window(wid, |a| {
        let (link, find) = a.text_menu.as_ref()?;
        let kind = link.as_ref().map(|l| match l {
            Opened::Url(_) => state::LinkKind::Url,
            Opened::File { .. } => state::LinkKind::File,
            Opened::Folder(_) => state::LinkKind::Folder,
        });
        let view: Retained<NSView> = Retained::into_super(a.view.clone()?);
        Some((state::text_menu(a.selection.is_some(), kind, find), view))
    })
    .flatten()
}

/// FR-TAB-16: an item of the menu of tab `session` was chosen.
pub fn tab_act(wid: usize, session: u32, act: state::TabAct) {
    use state::TabAct as T;
    match act {
        // They open a window or move the tab into one: outside this window's borrow.
        T::MoveToNewWindow => open_new_window(session),
        T::KeepInBackground => keep_in_background(wid, session),
        T::MoveToQuick => quick::take_tab(session),
        _ => later_window(wid, move |a| a.tab_act(session, act)),
    }
}

/// A new tab in window `wid` (the menu beside "+").
pub fn new_tab_in(wid: usize) {
    later_window(wid, |a| a.new_tab());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EndChoice {
    End,
    Keep,
    Cancel,
}

impl Ask {
    /// What the button that answered means; anything else (Esc, a sheet taken back) is Cancel.
    fn choice(&self, response: isize) -> EndChoice {
        let choices: &[EndChoice] = match self {
            Ask::End { .. } | Ask::Tab { .. } => &[EndChoice::End, EndChoice::Keep],
            // Without a program there is nothing to keep, and no such button.
            Ask::Pinned { what, .. } if !what.is_empty() => &[EndChoice::End, EndChoice::Keep],
            Ask::Pinned { .. } | Ask::Others { .. } => &[EndChoice::End],
            // Cancel is the first, for Enter.
            Ask::Unsaved { .. } => &[EndChoice::Cancel, EndChoice::End],
        };
        let at = usize::try_from(response - NSAlertFirstButtonReturn).ok();
        at.and_then(|i| choices.get(i)).copied().unwrap_or(EndChoice::Cancel)
    }
}

/// The question as a dialog; its buttons in the order of [`Ask::choice`], Cancel after them.
fn question(mtm: MainThreadMarker, ask: &Ask) -> Retained<NSAlert> {
    let alert = NSAlert::new(mtm);
    let button = |title: &str| alert.addButtonWithTitle(&NSString::from_str(title));
    let (title, text) = match ask {
        // The window's close button or Cmd+Q found work: end it, leave it running in the
        // background, or do nothing (FR-WIN-3).
        Ask::End { all, what, pinned } => {
            let (title, end, whose) = if *all {
                ("Quit Ferma?", "End and Quit", "the windows hide")
            } else {
                ("Close this window?", "End and Close", "the window hides")
            };
            button(end);
            button("Keep in Background");
            // FR-TAB-15: the tab stays, its program does not.
            let stays = if *pinned > 0 { " Pinned tabs stay, with their history." } else { "" };
            let text = format!(
                "Still running: {}.\n\n“{end}” stops them. “Keep in Background”: {whose}, they go on, and Ferma \
                 stays in the Dock. Both close the tabs with nothing running.{stays}",
                what.join(", ")
            );
            (title.to_string(), text)
        }
        // FR-TAB-3, Close Other Tabs: work runs in them.
        Ask::Others { what, .. } => {
            button("Close Tabs");
            let list: Vec<String> = what.iter().take(12).map(|w| format!("• {w}")).collect();
            let more = if what.len() > 12 { format!("\n… and {} more", what.len() - 12) } else { String::new() };
            let text = format!(
                "Still running in them:\n{}{more}\n\n“Close Tabs” stops it. To keep one, Cancel and use Keep Tab in \
                 Background.",
                list.join("\n")
            );
            ("Close the other tabs?".to_string(), text)
        }
        // FR-TAB-15: Close Tab on a pinned tab: its saved history goes for good, so the button that
        // deletes is never the one Enter presses.
        Ask::Pinned { title, what, lines, .. } => {
            let delete = button("Close and Delete History");
            delete.setHasDestructiveAction(true);
            delete.setKeyEquivalent(&NSString::from_str(""));
            if !what.is_empty() {
                button("Keep in Background");
            }
            state::close_pinned_text(title, what, *lines)
        }
        // FR-HIS-9: the disk did not take the pinned tabs: end all the same and lose their newest
        // output, or stay. Enter and Esc stay.
        Ask::Unsaved { all, tabs, error } => {
            let n = if *tabs == 1 { "a pinned tab".to_string() } else { format!("{tabs} pinned tabs") };
            let (now, anyway) = if *all { ("quit", "Quit Anyway") } else { ("close the window", "Close Anyway") };
            button("Cancel");
            button(anyway);
            let text = format!("{error}.\n\nIf you {now} now, the newest output is lost; what was saved before stays.");
            (format!("Ferma can’t save {n}"), text)
        }
        // A tab with work is closed (Cmd+W, its ×): stop it, keep it going in the background (as
        // the window's Keep in Background), or nothing.
        Ask::Tab { what, .. } => {
            button("Close");
            button("Keep in Background");
            let text = format!(
                "“{what}” is still running in it.\n\n“Close” stops it. “Keep in Background”: the tab leaves the \
                 window and goes on; the “in background” chip at the right of a tab bar, or the Dock icon when no \
                 window is left, brings it back."
            );
            ("Close this tab?".to_string(), text)
        }
    };
    if !matches!(ask, Ask::Unsaved { .. }) {
        button("Cancel");
    }
    alert.setMessageText(&NSString::from_str(&title));
    alert.setInformativeText(&NSString::from_str(&text));
    alert
}

/// A tab of window `wid` goes on in the background: into a hidden window (one kept in the
/// background, else a new one that never shows), told in the chip of the shown windows
/// (FR-TAB-13).
pub fn keep_in_background(wid: usize, session: u32) {
    later_global(move |apps| {
        let hidden = apps
            .iter()
            .flatten()
            .filter(|a| a.wid != wid && a.ordinary() && a.window.is_some() && !a.window_shown)
            .filter(|a| a.connected && a.window_id != 0)
            .map(|a| (a.window_id, a.tab_count() as u32))
            .next();
        let Some(me) = apps.get_mut(wid).and_then(Option::as_mut) else { return };
        // Ended while asked: nothing to keep (a window made for it would start a shell).
        if !me.has_tab(session) {
            return;
        }
        match hidden {
            Some((window, index)) => me.send(&Msg::TabToWindow { session, window, index }),
            None => {
                me.tab_leaves(session);
                open_window_with(session, true, String::new(), None);
            }
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    Handled,
    Interpret,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Down,
    Drag,
    Up,
    RightDown,
    RightUp,
    Move,
}

/// What Cmd+click on a link opens (FR-IN-10, FR-IN-11).
#[derive(Clone, Debug, PartialEq)]
enum Opened {
    Url(String),
    File { path: PathBuf, line: Option<u32>, column: Option<u32> },
    Folder(PathBuf),
}

impl std::fmt::Display for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Opened::Url(u) => f.write_str(u),
            Opened::Folder(p) => write!(f, "{}", p.display()),
            Opened::File { path, line, column } => {
                write!(f, "{}", path.display())?;
                if let Some(l) = line {
                    write!(f, ":{l}")?;
                }
                if let Some(c) = column {
                    write!(f, ":{c}")?;
                }
                Ok(())
            }
        }
    }
}

/// A link under the pointer: its first and last cell (absolute row, column) and what it opens.
#[derive(Clone, Debug, PartialEq)]
struct Hover {
    from: (u64, usize),
    to: (u64, usize),
    target: Opened,
}

pub struct App {
    mtm: MainThreadMarker,
    config: Config,
    /// FR-VT-11: the cursor is in its off phase of blinking.
    blink_off: bool,
    /// Ticks of an older blink run end on their own.
    blink_gen: u64,
    /// A blink run is scheduled; a program switching blinking on or off starts or stops it.
    blink_running: bool,
    /// NFR-MEM-5: when the last frame was drawn, and whether a rest check is due.
    last_frame: Instant,
    rest_scheduled: bool,
    /// FR-VT-11, NFR-IDLE-2: while the cursor blinks it is this layer over the Metal frame,
    /// and a blink only hides or shows it: no frame is drawn.
    cursor_layer: Option<Retained<objc2_quartz_core::CALayer>>,
    /// ADR-0020: the tab bar in the title bar, layers of their own; where its parts are, what
    /// the pointer is over, what was shown last (nothing is done when nothing changed), the
    /// news of tabs in the back, and a press that drags the window (done by the view, outside
    /// the app's borrow).
    bar: Option<super::tabbar::Bar>,
    bar_geo: crate::tabbar::Geometry,
    bar_hover: Option<super::tabbar::Part>,
    bar_seen: Option<u64>,
    tab_watch: crate::tabbar::Watch,
    tab_marks: Vec<&'static str>,
    /// The titles the bar drew last (the tests: FR-AG-10).
    bar_titles: Vec<String>,
    /// The signs before them (the tests: FR-TAB-18).
    bar_agents: Vec<Option<ferma_render::tabbar::AgentSign>>,
    /// The lines under them (the tests: FR-AG-12).
    bar_doing: Vec<String>,
    /// The shares in place of numbers and the limit's mark (the tests: FR-AG-13).
    bar_meters: Vec<String>,
    bar_limit: Option<String>,
    /// The text of the last Install Agent Hooks… sheet (the tests).
    hooks_sheet: String,
    /// FR-AG-12: the one timer of the lines' time, its generation and when it is due.
    bar_gen: u64,
    bar_due: Option<Instant>,
    pub drag_window: bool,
    /// The press now coming was the first click of a window that was not key (AppKit asked
    /// `acceptsFirstMouse`): the user saw no close button on a tab in the back.
    pub first_click: bool,
    /// What the news of tabs was last worked out from, while the window is not seen.
    watch_seen: Option<u64>,
    /// FR-WIN-6: the session line's two sides, layers of their own over its ground in the
    /// frame; a picture is made again only when its text changes (ADR-0018).
    line_left: Option<Retained<objc2_quartz_core::CALayer>>,
    line_right: Option<Retained<objc2_quartz_core::CALayer>>,
    line_keys: [Option<LineKey>; 2],
    /// FR-AG-13: how many of the account's limits the session line shows; one that resets goes.
    line_limits: usize,
    /// The folder's span on the line in pixels: a click there shows it in Finder.
    line_path: Option<(f32, f32)>,
    line_hover: bool,
    /// A press on the line: its drag and release are the line's too.
    line_press: bool,
    /// NFR-SEC-3: the tab of the user's last key, click or paste and when: a program's copy
    /// soon after it is the user's own.
    user_at: Option<(u32, Instant)>,
    /// The tab whose clipboard card is in front and how many copies it tells.
    clip_card: Option<(u32, u32)>,
    /// The quiet word of a copy in the session line: its tab, the word, until when.
    copied: Option<(u32, String, Instant)>,
    /// That press was on the folder: its release there opens it.
    line_press_path: bool,
    /// Ticks of an older running time end on their own; when the one timer is due.
    line_gen: u64,
    /// ADR-0019: the messages of the window as cards on layers of their own.
    notices: super::notices::Notices,
    line_due: Option<Instant>,
    /// What the cursor picture shows; it is made again only when this changes.
    cursor_key: Option<CursorKey>,
    theme: Theme,
    renderer: Renderer,
    window: Option<Retained<NSWindow>>,
    view: Option<Retained<FermaView>>,
    layer: Option<Retained<CAMetalLayer>>,
    delegate: Option<Retained<WindowDelegate>>,
    shared: SharedRef,
    writer: Writer,
    layout: Layout,
    font_size: f32,
    focused: bool,
    visible: bool,
    window_shown: bool,
    selection: Option<Selection>,
    selecting: bool,
    marked: String,
    hits: Vec<TabHit>,
    hover_tab: Option<u32>,
    /// FR-TAB-16: the tab whose menu is open.
    menu_tab: Option<u32>,
    /// FR-TAB-15: where this window opens (one of the last run), what fermad was told last, and
    /// a count of changes since, so that only the last one is told.
    start_frame: Option<Place>,
    frame_told: Option<Place>,
    /// fermad was to be told of it once this window had its number.
    frame_asked: bool,
    /// FR-TAB-15: the tab the user pinned or unpinned, until fermad says it is so.
    pin_asked: Option<(u32, bool)>,
    /// The button pressed last was a pin: the next clicks of the same series press nothing.
    pin_pressed: bool,
    frame_tick: u64,
    /// FR-TAB-13: what goes on in hidden windows, and its chip in the bar.
    bg_counts: (usize, usize, usize, usize),
    /// A connection to fermad is being sought (`reconnect`).
    reconnecting: bool,
    chip: Option<draw::Chip>,
    /// FR-VT-12: tabs whose mark flashes after a BEL.
    bell_flash: Vec<u32>,
    /// FR-HIS-6: a press on the find bar: its drag and release are the bar's too.
    find_press: bool,
    /// When the bell sound last played: a flood of BEL plays it at most once a second.
    last_beep: Option<Instant>,
    /// Frames drawn, for the AppKit tests.
    frames: u64,
    /// FR-IN-10, FR-IN-11: the link under the pointer while Cmd is held, underlined.
    /// FR-IN-13: what was under the pointer when the menu of the text opened: a link, and the
    /// selected text when it is within a line.
    text_menu: Option<(Option<Opened>, String)>,
    hover_link: Option<Hover>,
    /// The cell last looked at for a link (absolute row, column); new output forgets it.
    link_probe: Option<(u64, usize)>,
    /// A press with Cmd on a link: neither it nor its release goes to the program.
    link_press: bool,
    drag_tab: Option<u32>,
    /// Made to keep a tab in the background: it takes the tab and never shows on its own.
    start_hidden: bool,
    /// Where the last event of the mouse in this window was (pixels of the view).
    pointer: Option<(f32, f32)>,
    /// ADR-0020: a tab dragged: where the press was (pixels), where in the tab it was taken
    /// (points from its left edge), whether it moved past the slop, where its left edge is now
    /// and whether the pointer is out of the window, the place last asked of fermad, and the
    /// window of the copy that follows the pointer out of the window.
    drag_press: (f32, f32),
    drag_grab: f64,
    dragging: bool,
    drag_at: Option<(f64, bool)>,
    drag_sent: Option<u32>,
    ghost: Option<(Retained<NSWindow>, Retained<objc2_quartz_core::CALayer>)>,
    scroll_accum: f64,
    next_request: u32,
    /// FR-TAB-4: how many times this window asked for a change of its tabs, on this connection
    /// (`TabsAsked`), the last time for other ones or another order, and the tab in front after the
    /// last; None: one only fermad knows (a new one, or the one after a tab that closes).
    asks: u32,
    listed: u32,
    going: Option<u32>,
    /// The answer this window has acted on: the last request fermad had done, and the tab in front.
    heard: (u32, u32),
    /// Pressed while the tabs or the one in front are not known, done when they are.
    later: later::Queue,
    /// A tab that a window not yet there takes, by its own request: no command here is about it,
    /// until it has gone, or this time is over and it stayed.
    leaving: Option<(u32, Instant)>,
    copy_request: Option<u32>,
    /// FR-HIS-8: the request of Copy Last Command Output under way.
    output_request: Option<u32>,
    /// FR-HIS-8: the prompt row under the pointer in the left padding, and the question
    /// about its command still unanswered.
    /// FR-HIS-8: the mark under the pointer: its tab and absolute row, and where the
    /// pointer was (output and scrolling move other rows under it).
    tip_row: Option<u64>,
    tip_tab: u32,
    tip_at: (f32, f32),
    tip_request: Option<u32>,
    requests: u32,
    sent_size: Option<(u32, u16, u16)>,
    banners: Banners,
    last_notified: HashMap<u32, Instant>,
    /// FR-AG-14: the answers given to fermad for an agent, till it says whether they went: the
    /// session, what for, the text of a reply.
    answers: Vec<(u32, u64, Option<String>)>,
    /// The replies that did not go, for Copy Reply, while the message of them is there.
    unsent: Vec<String>,
    mouse_button: Option<u8>,
    connected: bool,
    /// Tab being renamed (FR-TAB-6) and the name typed so far.
    renaming: Option<state::NameEdit>,
    /// FR-WIN-7: the command palette while it is open.
    palette: Option<super::palette::Shown>,
    /// The wheel over the palette, gathered into steps of a row.
    palette_wheel: f64,
    /// FR-WIN-7: New Tab in Folder…'s look at the folders: a newer one leaves the older unused.
    folders_gen: u64,
    /// FR-TAB-12: the overview's sampling: its generation (a new one ends the old chain), the
    /// last CPU time of each session's tree and when, and the samples taken (for the tests).
    overview_gen: u64,
    overview_prev: HashMap<u32, (u64, Instant)>,
    overview_samples: u64,
    /// A press the palette took (on it, or outside to close it): its drag and release are
    /// its too, not the terminal's (a selection, a program reading the mouse).
    palette_press: bool,
    /// FR-HIS-6: the find bar, the matches it marks on the screen, what it says, and the
    /// query it had when closed (Cmd+F opens it with that).
    find: Option<crate::find::Find>,
    find_spans: Vec<crate::find::Span>,
    find_scratch: crate::find::Scratch,
    find_last: String,
    /// The number of the last query sent (Search carries it, answers too).
    find_seq: u32,
    /// Paste bytes not sent yet (FR-IN-6).
    paste: keys::PasteQueue,
    /// Size of the mirror we last answered with a Resize (no storms).
    answered_size: Option<(u32, usize, usize)>,
    /// FR-CFG-6: built when opened, dropped when closed.
    settings: Option<SettingsWindow>,
    /// FR-HIS-9: pinned tabs of all windows, as fermad counted when the settings opened.
    pinned_tabs: u64,
    /// Modification time and length of the settings file we last read (FR-CFG-3).
    config_stamp: Option<(SystemTime, u64)>,
    /// The `themes` folder as last read: a theme file added, edited or removed applies too.
    themes_stamp: Vec<(PathBuf, SystemTime, u64)>,
    /// The system appearance is dark, for theme = "system" (FR-CFG-4).
    system_dark: bool,
    /// Number of this window in the app (FR-WIN-4) and its tab group in fermad.
    wid: usize,
    window_id: u32,
    /// The window is closing for good: a lost connection is expected, not a restart.
    closing: bool,
    /// A tab to take into this window when it first shows (FR-WIN-4).
    adopt: u32,
    /// FR-WIN-7, New Tab in Folder… with Option: the folder of this new window's first tab.
    start_cwd: String,
    /// The first window opens the windows fermad still keeps from the last run.
    restore: bool,
    /// Where another window puts its top left corner: next to the one in front.
    cascade_from: Option<NSPoint>,
    /// FERMA_DEBUG_TIMING: the marks still owed by the next frames (NFR-PERF-8).
    timing: Timing,
    /// An `End` of this window or of all is asked or answered (FR-WIN-3).
    end_pending: bool,
    /// The run of fermad this window talks to (`Conn::run`).
    pub(super) run: String,
    /// FR-WIN-11: hidden, it gets the tabs of the quick terminal, and fermad asks it to show one.
    takes_quick: bool,
    /// FR-VT-4, mode 1004: the tab in front as this window last saw it, whether its program was
    /// asked for the focus and its first screen is still to come, and the tab told that it has it.
    focus_front: u32,
    focus_first: bool,
    focus_told: Option<u32>,
    /// FR-VT-14: the cell the pointer was in at the last report of the mouse: a drag and a move
    /// are told of when it changes.
    mouse_cell: Option<(usize, usize)>,
    /// When it last had the keyboard, against the other ordinary windows (`To::Ordinary`).
    used: u64,
    /// FR-WIN-11: this is the window of the quick terminal; what it has besides the others'.
    quick: Option<Box<quick::Quick>>,
}

fn modifier_flags(e: &NSEvent) -> NSEventModifierFlags {
    e.modifierFlags()
}

/// FR-TAB-4: a request after which the window may have other tabs, another order of them or another
/// one in front.
fn changes_tabs(m: &Msg<'_>) -> bool {
    match m {
        Msg::QuickAttach { adopt, .. } => *adopt != 0,
        Msg::TabActivate { .. }
        | Msg::TabNew { .. }
        | Msg::TabNewWith { .. }
        | Msg::TabReopen { .. }
        | Msg::TabClose { .. }
        | Msg::CloseOthers { .. }
        | Msg::TabRestart { .. }
        | Msg::TabContinue { .. }
        | Msg::TabToWindow { .. }
        | Msg::TabMove { .. }
        | Msg::SetPinned { .. }
        | Msg::TabsFrom { .. } => true,
        _ => false,
    }
}

/// A connection to the fermad at `socket`, tried for `limit`; each try waits for an answer for `least`
/// at least, the last one too. Err: what fermad says when it answers and refuses this window (another
/// version), else None: nobody runs there, or it is silent.
fn reach(socket: &Path, limit: Duration, least: Duration) -> Result<ferma_client::Conn, Option<String>> {
    let end = Instant::now() + limit;
    loop {
        let mut refused = None;
        if let Ok(mut c) = ferma_client::Conn::connect(socket) {
            let left = end.saturating_duration_since(Instant::now()).max(least);
            match c.hello_within(ferma_proto::ClientKind::Window, left) {
                Ok(_) => return Ok(c),
                // A refusal is fermad's own answer (Error); a closed connection is not.
                Err(e) if e.kind() == std::io::ErrorKind::Other => refused = Some(e.to_string()),
                Err(_) => {}
            }
        }
        if Instant::now() >= end {
            return Err(refused);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Lines of a turn of a wheel with notches. macOS makes a slow turn smaller than a line (0.1):
/// still a notch, so at least one.
fn wheel_lines(dy: f64) -> i64 {
    if dy != 0.0 && dy.abs() < 1.0 { dy.signum() as i64 } else { dy.round() as i64 }
}

/// The "button" of a report that the pointer moved with none held.
const MOVED: u8 = 3;

/// Device-dependent bits of NSEvent modifier flags (left and right Option).
const LEFT_OPTION: usize = 0x20;
const RIGHT_OPTION: usize = 0x40;

impl App {
    pub fn new(
        mtm: MainThreadMarker,
        config: Config,
        warnings: Vec<String>,
        shared: SharedRef,
        writer: Writer,
        wid: usize,
    ) -> App {
        let scale = objc2_app_kit::NSScreen::mainScreen(mtm).map_or(2.0, |s| s.backingScaleFactor()) as f32;
        let renderer = Renderer::new(&config.font, config.font_size, scale).unwrap_or_else(|e| {
            eprintln!("ferma: {e}");
            std::process::exit(1)
        });
        let layout = Layout::new(800.0, 600.0, renderer.cell_size(), scale);
        let theme = Theme::from_config(&config.resolved(system_is_dark(mtm)));
        super::text_window::theme(crate::theme::text_window(&theme));
        super::update::settings_read(config.update_check);
        App {
            mtm,
            theme,
            font_size: config.font_size,
            config,
            blink_off: false,
            blink_gen: 0,
            blink_running: false,
            last_frame: Instant::now(),
            rest_scheduled: false,
            cursor_layer: None,
            bar: None,
            bar_geo: crate::tabbar::Geometry::default(),
            bar_hover: None,
            bar_seen: None,
            tab_watch: crate::tabbar::Watch::default(),
            tab_marks: Vec::new(),
            bar_titles: Vec::new(),
            bar_agents: Vec::new(),
            bar_doing: Vec::new(),
            bar_meters: Vec::new(),
            bar_limit: None,
            hooks_sheet: String::new(),
            bar_gen: 0,
            bar_due: None,
            drag_window: false,
            first_click: false,
            watch_seen: None,
            line_left: None,
            line_right: None,
            line_keys: [None, None],
            line_limits: 0,
            line_path: None,
            line_hover: false,
            line_press: false,
            user_at: None,
            clip_card: None,
            copied: None,
            line_press_path: false,
            line_gen: 0,
            notices: Default::default(),
            line_due: None,
            cursor_key: None,
            renderer,
            window: None,
            view: None,
            layer: None,
            delegate: None,
            shared,
            writer,
            layout,
            focused: true,
            visible: true,
            window_shown: false,
            selection: None,
            selecting: false,
            marked: String::new(),
            hits: Vec::new(),
            hover_tab: None,
            menu_tab: None,
            start_frame: None,
            frame_told: None,
            frame_asked: false,
            pin_asked: None,
            pin_pressed: false,
            frame_tick: 0,
            bg_counts: (0, 0, 0, 0),
            reconnecting: false,
            chip: None,
            bell_flash: Vec::new(),
            find_press: false,
            last_beep: None,
            frames: 0,
            text_menu: None,
            hover_link: None,
            link_probe: None,
            link_press: false,
            drag_tab: None,
            start_hidden: false,
            pointer: None,
            drag_press: (0.0, 0.0),
            drag_grab: 0.0,
            dragging: false,
            drag_at: None,
            drag_sent: None,
            ghost: None,
            scroll_accum: 0.0,
            next_request: 1,
            asks: 0,
            listed: 0,
            going: None,
            heard: (0, 0),
            later: later::Queue::default(),
            leaving: None,
            copy_request: None,
            output_request: None,
            tip_row: None,
            tip_tab: 0,
            tip_at: (0.0, 0.0),
            tip_request: None,
            requests: 0,
            sent_size: None,
            banners: {
                let mut b = Banners::default();
                if !warnings.is_empty() {
                    b.say(settings_banner(&warnings));
                }
                b
            },
            last_notified: HashMap::new(),
            answers: Vec::new(),
            unsent: Vec::new(),
            mouse_button: None,
            connected: true,
            renaming: None,
            palette: None,
            palette_wheel: 0.0,
            folders_gen: 0,
            overview_gen: 0,
            overview_prev: HashMap::new(),
            overview_samples: 0,
            palette_press: false,
            find: None,
            find_spans: Vec::new(),
            find_scratch: crate::find::Scratch::default(),
            find_last: String::new(),
            find_seq: 0,
            paste: keys::PasteQueue::default(),
            answered_size: None,
            settings: None,
            pinned_tabs: 0,
            config_stamp: settings_stamp(),
            themes_stamp: ferma_config::themes::folder_stamp(),
            system_dark: system_is_dark(mtm),
            wid,
            window_id: 0,
            closing: false,
            adopt: 0,
            start_cwd: String::new(),
            restore: wid == 0,
            cascade_from: None,
            timing: Timing::default(),
            end_pending: false,
            run: String::new(),
            takes_quick: false,
            focus_front: 0,
            focus_first: false,
            focus_told: None,
            mouse_cell: None,
            used: 0,
            quick: None,
        }
    }

    /// Not the quick terminal: a window that others are counted, chosen and closed by.
    fn ordinary(&self) -> bool {
        self.quick.is_none()
    }

    /// For the AppKit tests: the run of fermad its notifications name.
    #[cfg(feature = "appkit-tests")]
    pub fn run(&self) -> &str {
        &self.run
    }

    /// The settings window, while it has the keyboard.
    fn settings_in_use(&self) -> Option<Retained<NSWindow>> {
        self.settings.as_ref().map(|s| s.window().retain()).filter(|w| w.isKeyWindow())
    }

    /// The user can see it, but for other windows over it.
    fn on_screen(&self) -> bool {
        self.window_shown && self.window.as_ref().is_some_and(|w| w.isVisible() && !w.isMiniaturized())
    }

    /// fermad went away, most likely handing its sessions to a new fermad (FR-SES-10):
    /// connect again from a background thread and show the same tab group.
    fn reconnect(&mut self) {
        if self.closing || self.window_id == 0 && self.ordinary() {
            return;
        }
        // What the old fermad said about histories no longer holds: its sessions went with it,
        // or a new fermad took them over and will tell again what still fails.
        self.banners.clear(draw::Topic::History);
        self.banners.say(Banner::with(draw::Topic::Connection, "fermad restarted; connecting to it again…", &[]));
        self.reconnecting = true;
        let wid = self.wid;
        let _ = std::thread::Builder::new().name("ferma-reconnect".into()).spawn(move || {
            let conn = reach(&ferma_client::socket_path(), Duration::from_secs(10), Duration::from_secs(1));
            dispatch2::DispatchQueue::main().exec_async(move || {
                with_window(wid, |a| a.reconnected(conn));
            });
        });
    }

    /// A connection to fermad, which is started when nobody answers; off the main thread.
    fn connect_anew(&mut self) {
        if self.connected || self.reconnecting {
            return;
        }
        self.reconnecting = true;
        let wid = self.wid;
        let _ = std::thread::Builder::new().name("ferma-start".into()).spawn(move || {
            let (socket, daemon) = (ferma_client::socket_path(), ferma_client::daemon_path());
            let conn = match ferma_client::Conn::open(&socket, &daemon, ferma_proto::ClientKind::Window) {
                Ok((c, Ok(_))) => Ok(c),
                Ok((_, Err(e))) if e.kind() == std::io::ErrorKind::Other => Err(Some(e.to_string())),
                _ => Err(None),
            };
            dispatch2::DispatchQueue::main().exec_async(move || later_window(wid, move |a| a.reconnected(conn)));
        });
    }

    /// The end of waiting for fermad: connected, or not (with what fermad said if it answered
    /// and refused this window).
    fn reconnected(&mut self, conn: Result<ferma_client::Conn, Option<String>>) {
        self.reconnecting = false;
        let (conn, refused) = match conn {
            Ok(c) => (Some(c), None),
            Err(r) => (None, r),
        };
        let writer = conn.as_ref().and_then(|c| c.writer().ok());
        let (Some(conn), Some(writer)) = (conn, writer) else {
            // Given up: its tabs are no longer told of (FR-TAB-13).
            later_global(set_badge);
            self.banners.say(match refused {
                // fermad answers but refuses this window: another protocol version (NFR-REL-7).
                Some(why) => Banner::with(
                    draw::Topic::Connection,
                    format!("fermad answers with another version: {why}; its sessions keep running. Quit Ferma and open it again to reach them."),
                    &[],
                )
                .kind(Kind::Error),
                // The quick terminal had no tabs yet that could have ended.
                None if self.window_id == 0 => Banner::with(
                    draw::Topic::Connection,
                    "fermad does not answer: no tab can open here until it does.",
                    &[BannerAction::StartFermad],
                ),
                None => fermad_gone(),
            });
            self.quick_untype();
            self.redraw(false);
            return;
        };
        self.writer = writer;
        let same_run = conn.run() == self.run;
        self.run = conn.run().to_string();
        // What was asked of the last one is not asked of this one.
        (self.asks, self.listed) = (0, 0);
        self.later.clear();
        self.leaving = None;
        self.shared.lock().unwrap().asked = 0;
        super::net::spawn(conn, std::sync::Arc::clone(&self.shared), self.wid);
        self.connected = true;
        // fermad answers for a piece of a paste on the connection it came by: nobody will for the
        // one under way, and it held back every later paste into its tab. The program that has its
        // beginning (the sessions of the same run went on) hears that it ended.
        if let Some((session, end)) = self.paste.cancel()
            && same_run
        {
            self.send(&Msg::Input { session, bytes: end });
        }
        // fermad is back (started from this window, say): the windows that gave up on it
        // connect too; a hidden one then hears whether its tabs are still there.
        later_global(|apps| {
            for a in apps.iter_mut().flatten() {
                if !a.connected && !a.reconnecting {
                    a.reconnect();
                }
            }
            set_badge(apps);
        });
        // ADR-0019: what was said about the connection turns to "connected again", which goes
        // by itself; a window that said nothing says nothing.
        if self.window_id != 0 && self.banners.visible().iter().any(|b| b.topic == draw::Topic::Connection) {
            self.banners.say(
                Banner::with(
                    draw::Topic::Connection,
                    "Connected to fermad again: the tabs and their programs went on.",
                    &[],
                )
                .kind(Kind::Done),
            );
        } else {
            self.banners.clear(draw::Topic::Connection);
        }
        self.send(&Msg::Appearance { dark: self.system_dark });
        if !self.ordinary() {
            // By its mark, not by its number: a new fermad may have given it another.
            self.update_layout();
            self.quick_attach();
            self.find_again();
            return;
        }
        if self.window_shown {
            self.update_layout();
            let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
            self.sent_size = None;
            self.answered_size = None;
            self.send(&Msg::WindowAttach { window: self.window_id, adopt: 0, cols, rows });
            // FR-HIS-6: a new fermad knows no search of this window: the query again.
            self.find_again();
        } else if self.window.is_some() && self.window_id != 0 {
            // A hidden window binds its tab group again, without its screen: fermad tells it
            // the states of its tabs (FR-TAB-13, FR-AG-9), as before the connection broke. One
            // without tabs too: a session made meanwhile has a window to tell of it (FR-TAB-19).
            self.send(&Msg::WindowBind { window: self.window_id });
        }
        // FR-WIN-11: a new fermad does not know whether the quick terminal is on. After the group,
        // for the tabs of one turned off meanwhile go into it.
        later_global(quick::tell);
    }

    /// FR-TAB-4: a message that may change the tabs or the one in front is numbered here, whoever
    /// sends it: fermad says which of them it has done (`WindowState::asked`).
    pub fn send(&mut self, m: &Msg<'_>) {
        if !self.connected {
            return;
        }
        let (going, listed) = match *m {
            _ if !changes_tabs(m) => return self.put(m),
            _ if self.ask_waits(m) => return,
            Msg::TabActivate { session } => (Some(session), false),
            Msg::QuickAttach { adopt, .. } => (Some(adopt), true),
            Msg::TabToWindow { session, window, .. } if window == self.window_id => (Some(session), true),
            Msg::TabNew { .. } | Msg::TabNewWith { .. } | Msg::TabReopen { .. } => (None, true),
            // It goes, or another takes its place: one in front stays there when it is not that one.
            Msg::TabClose { session, .. }
            | Msg::TabToWindow { session, .. }
            | Msg::TabRestart { session, .. }
            | Msg::TabContinue { session, .. } => (self.front().filter(|&f| f != session), true),
            Msg::CloseOthers { session, .. } => (self.front().filter(|&f| f == session), true),
            // The order changes, or tabs of another window come behind these.
            _ => (self.front().filter(|&f| f != 0), true),
        };
        let before = self.front();
        self.put(m);
        (self.asks, self.going) = (self.asks + 1, going);
        self.awaits(m, before);
        if listed {
            self.listed = self.asks;
        }
        self.put(&Msg::TabsAsked { n: self.asks });
    }

    fn put(&mut self, m: &Msg<'_>) {
        if self.connected && self.writer.send(m).is_err() {
            self.connected = false;
            self.end_pending = false;
            self.banners.say(fermad_gone());
        }
    }

    fn active(&self) -> u32 {
        self.shared.lock().unwrap().active
    }

    /// The tab that commands are about, 0: the window has none. While fermad has not answered, for
    /// presses come faster, it is the one asked for. None: not known yet (a new one, the one after a
    /// tab that closes, or where the moves that wait lead).
    fn front(&self) -> Option<u32> {
        if self.later.waits() {
            return None;
        }
        let s = self.shared.lock().unwrap();
        if s.asked == self.asks { Some(s.active) } else { self.going }
    }

    /// The same, when there is such a tab and it stays here.
    fn front_tab(&self) -> Option<u32> {
        self.front().filter(|&id| id != 0 && !self.leaves(id))
    }

    fn leaves(&self, session: u32) -> bool {
        self.leaving.is_some_and(|(id, until)| id == session && Instant::now() < until)
    }

    /// A tab of another window comes into this one, in front. The window it comes to asks for it:
    /// the user goes on here, and what is pressed next is about this tab.
    fn tab_comes(&mut self, session: u32) {
        let (window, index) = (self.window_id, self.tab_count() as u32);
        self.send(&Msg::TabToWindow { session, window, index });
    }

    /// A window that opens now will take `session`: it has 3 s to reach fermad.
    fn tab_leaves(&mut self, session: u32) {
        self.leaving = Some((session, Instant::now() + Duration::from_secs(5)));
    }

    /// FR-TAB-4, FR-AG-7: to another tab from the one in front, once that and the tabs are known.
    fn go(&mut self, to: Go) {
        let id = {
            let front = self.front();
            let s = self.shared.lock().unwrap();
            let Some(front) = front.filter(|_| s.asked >= self.listed) else {
                drop(s);
                return self.hold(Later::Go(to));
            };
            let ids: Vec<u32> = s.tabs.iter().map(|t| t.id).collect();
            // The one asked for may have ended on the way there: fermad stays where it was.
            let from = if ids.contains(&front) { front } else { s.active };
            match to {
                Go::Step(by) => state::cycle(&ids, from, by),
                Go::Number(n) => state::by_number(&ids, n),
                Go::Waiting => state::next_waiting(&s.tabs, from),
            }
        };
        if let Some(id) = id {
            self.activate(id);
        }
    }

    // ---- window ----

    pub fn open_window(&mut self) {
        let mtm = self.mtm;
        // ADR-0020: the content goes under the title bar; the tab bar takes its place.
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        // The first window starts where it was left (NFR-PERF-8): made at another size,
        // it is laid out twice, once more when the autosaved frame is applied below.
        let saved = if self.cascade_from.is_none() { saved_frame(MAIN_FRAME) } else { None };
        // FR-TAB-15: a window of the last run, where it was, when that is still on a screen.
        let place = self.start_frame.take().map(frame_rect).filter(|r| on_screen(*r, mtm));
        let rect = place.or(saved).map_or(NSRect::new(NSPoint::new(200.0, 200.0), NSSize::new(960.0, 620.0)), |f| {
            NSWindow::contentRectForFrameRect_styleMask(f, style, mtm)
        });
        // SAFETY: standard initializer; the window is kept alive by `self` (not released on close).
        let window = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                style,
                NSBackingStoreType::Buffered,
                false,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        window.setTitle(&NSString::from_str("Ferma"));
        // The title is not shown but kept: Mission Control, the Window menu and the Dock use it.
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTabbingMode(NSWindowTabbingMode::Disallowed);
        window.setContentMinSize(NSSize::new(320.0, 160.0));
        let view = self.make_view(rect);
        let delegate = WindowDelegate::new(mtm, self.wid);
        window.setContentView(Some(&view));
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        window.setAcceptsMouseMovedEvents(true);
        window.center();
        match self.cascade_from {
            _ if place.is_some() => {
                if let Some(r) = place {
                    window.setFrame_display(r, false);
                }
            }
            // Another window steps down from the one in front instead of covering it.
            Some(p) => {
                window.cascadeTopLeftFromPoint(p);
            }
            // The first window keeps its place across starts.
            None => {
                window.setFrameAutosaveName(&NSString::from_str(MAIN_FRAME));
            }
        }
        window.makeFirstResponder(Some(&view));
        if std::env::var_os("FERMA_DEBUG").is_some() {
            eprintln!("ferma: window number {}", window.windowNumber());
        }
        self.window = Some(window);
        self.view = Some(view);
        self.delegate = Some(delegate);
        if timing::on() {
            let first = self.wid == 0;
            self.timing.frame = Some(if first { "first_frame" } else { "window_frame" });
            self.timing.screen = Some(if first { "first_screen" } else { "window_screen" });
        }
        self.show_window();
        self.place_window_buttons();
        timing::mark(if self.wid == 0 { "window_shown" } else { "new_window_shown" });
        // FR-UPD-1: an offer or an install made before this window opened shows here too.
        super::update::greet(self);
    }

    /// The view of the terminal with its layers: the frame, the cursor, the tab bar, the session
    /// line.
    fn make_view(&mut self, frame: NSRect) -> Retained<FermaView> {
        let view = FermaView::new(self.mtm, frame, self.wid);
        let layer = CAMetalLayer::new();
        self.renderer.configure_layer(&layer);
        view.setLayer(Some(&layer));
        view.setWantsLayer(true);
        let cursor = objc2_quartz_core::CALayer::new();
        cursor.setHidden(true);
        cursor.setZPosition(1.0);
        layer.addSublayer(&cursor);
        self.cursor_layer = Some(cursor);
        // ADR-0020: the tab bar (and the chip of FR-TAB-13 in it): layers of their own, a change
        // of them draws no frame.
        self.bar = Some(super::tabbar::Bar::new(&layer));
        // FR-WIN-6: the session line's sides.
        let sides = [objc2_quartz_core::CALayer::new(), objc2_quartz_core::CALayer::new()];
        for s in &sides {
            s.setHidden(true);
            s.setZPosition(1.0);
            layer.addSublayer(s);
        }
        let [left, right] = sides;
        self.line_left = Some(left);
        self.line_right = Some(right);
        // SAFETY: a standard pasteboard type constant.
        view.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
        self.layer = Some(layer);
        view
    }

    pub fn show_window(&mut self) {
        if !self.ordinary() {
            return self.quick_show();
        }
        self.takes_quick = false;
        // FR-WIN-9: the first window shown, once for this user; looked at once a run.
        static LOOKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if self.wid == 0 && !self.start_hidden && !LOOKED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let wid = self.wid;
            dispatch2::DispatchQueue::main().exec_async(move || later_window(wid, |a| a.welcome_once()));
        }
        let Some(w) = self.window.clone() else { return };
        // A window made to keep a tab in the background takes it and stays hidden.
        let hidden = std::mem::take(&mut self.start_hidden);
        if !hidden {
            quick::come_forward(self.mtm, Some(&w));
        }
        self.window_shown = !hidden;
        self.visible = !hidden;
        if !hidden {
            self.seen_again();
        }
        self.update_layout();
        let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
        self.sent_size = None;
        let adopt = std::mem::take(&mut self.adopt);
        let cwd = std::mem::take(&mut self.start_cwd);
        if cwd.is_empty() {
            self.send(&Msg::WindowAttach { window: self.window_id, adopt, cols, rows });
        } else {
            self.send(&Msg::WindowAttachIn { window: self.window_id, adopt, cols, rows, cwd: &cwd });
        }
        if hidden {
            // Its tabs go on with no frames (NFR-IDLE-3), as a window kept in the background.
            self.send(&Msg::Detach);
        }
        // FR-TAB-13: this window's tabs are no longer in the background.
        later_global(set_badge);
    }

    pub fn hide_window(&mut self) {
        if !self.ordinary() {
            return self.quick_hide(true);
        }
        self.later.clear();
        self.ghost_hide();
        if let Some(w) = &self.window {
            w.orderOut(None);
        }
        self.window_shown = false;
        // Background tabs and a hidden window get no frames (NFR-IDLE-3).
        self.send(&Msg::Detach);
        // FR-TAB-13: its tabs go on in the background; the other windows say so.
        later_global(set_badge);
    }

    fn scale(&self) -> f32 {
        self.window.as_ref().map_or(2.0, |w| w.backingScaleFactor() as f32)
    }

    fn update_layout(&mut self) {
        let Some(view) = &self.view else { return };
        let b = view.bounds();
        let scale = self.scale();
        let (w, h) = ((b.size.width as f32 * scale).round(), (b.size.height as f32 * scale).round());
        let cols = self.layout.cols;
        self.layout =
            Layout::with_line(w.max(1.0), h.max(1.0), self.renderer.cell_size(), scale, self.config.status_line);
        if self.layout.cols != cols {
            // A new width lays the lines out again (FR-VT-13): the selected rows and
            // columns hold other text now.
            self.selection = None;
            self.selecting = false;
        }
        if let Some(layer) = &self.layer {
            layer.setContentsScale(scale as f64);
            layer.setDrawableSize(CGSize { width: w as f64, height: h as f64 });
        }
        self.place_line();
        // ADR-0019: the cards follow the edge of the window and the session line, drawn again
        // when the window gets narrower than a card.
        if self.notices.any() {
            self.notices_sync();
        }
        self.bar_sync();
    }

    /// Tells fermad the grid size of the active session: when the window size
    /// changed, or once when a full screen of another size arrives (another client
    /// resized the session). Never twice for the same mirror size.
    fn sync_size(&mut self) {
        let active = self.active();
        if active == 0 {
            return;
        }
        let want = (active, self.layout.cols as u16, self.layout.rows as u16);
        let mirror = {
            let s = self.shared.lock().unwrap();
            (s.mirror.session, s.mirror.cols, s.mirror.rows)
        };
        let window_changed = self.sent_size != Some(want);
        let mirror_differs = mirror.0 == active && (mirror.1, mirror.2) != (want.1 as usize, want.2 as usize);
        if window_changed || (mirror_differs && self.answered_size != Some(mirror)) {
            self.sent_size = Some(want);
            self.answered_size = Some(mirror);
            self.send(&Msg::Resize { session: active, cols: want.1, rows: want.2 });
        }
    }

    // ---- the place of the window (FR-TAB-15) ----

    /// The window goes where it was in the last run, when that is still on a screen.
    fn place_at(&mut self, f: Place) {
        let Some(w) = self.window.clone().filter(|_| f.is_known()) else { return };
        let r = frame_rect(f);
        if self.window_frame() != Some(f) && on_screen(r, self.mtm) {
            w.setFrame_display(r, true);
        }
    }

    /// Where the window is, in whole points; None in full screen, where it has no place of its
    /// own, and in the Dock.
    fn window_frame(&self) -> Option<Place> {
        let w = self.window.as_ref().filter(|w| !w.isMiniaturized())?;
        if w.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return None;
        }
        let f = w.frame();
        let i = |v: f64| v.round() as i32;
        Some(Place { x: i(f.origin.x), y: i(f.origin.y), w: i(f.size.width), h: i(f.size.height) })
    }

    /// The window moved or changed its size: fermad is told once it has come to rest, not for
    /// every step of a drag.
    pub fn frame_changed(&mut self) {
        self.frame_tick += 1;
        let (wid, tick) = (self.wid, self.frame_tick);
        if let Ok(t) = dispatch2::DispatchTime::try_from(Duration::from_millis(400)) {
            let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, move |a| a.tell_frame(tick)));
        }
    }

    fn tell_frame(&mut self, tick: u64) {
        // Before fermad said which window this is, the place is not that of the last run yet.
        // The quick terminal's comes from the settings.
        if tick != self.frame_tick || self.window_id == 0 || !self.ordinary() {
            return;
        }
        if let Some(frame) = self.window_frame().filter(|f| self.frame_told != Some(*f)) {
            self.frame_told = Some(frame);
            self.send(&Msg::WindowFrame { frame });
        }
    }

    pub fn resized(&mut self) {
        self.update_layout();
        // FR-WIN-7: the palette keeps to the middle of the new width.
        if self.palette.is_some() {
            self.palette_draw();
        }
        self.sync_size();
        // The chip's long text needs room: a narrow bar gets the number alone.
        self.update_chip();
        self.place_window_buttons();
        self.redraw(false);
    }

    pub fn backing_changed(&mut self) {
        let scale = self.scale();
        self.renderer.set_font(&self.config.font, self.font_size, scale);
        self.resized();
        // ADR-0019: the cards' pictures at the new pixels of a point.
        self.notices_sync();
    }

    pub fn focus_changed(&mut self, focused: bool) {
        self.focused = focused;
        // FR-WIN-7: the palette is for the window in front; another app or window closes it.
        if !focused {
            self.palette_close();
        }
        // ADR-0020: a drag cut short by another app or window settles.
        if !focused && (self.dragging || self.drag_at.is_some()) {
            self.drag_tab = None;
            self.drag_end();
        }
        // Cmd+Tab away: the release of Cmd goes to the other app.
        if !focused {
            self.clear_link();
        }
        if focused {
            let active = self.active();
            self.last_notified.remove(&active);
            // FR-TAB-14: a new window opens by the tab in front in this one.
            self.send(&Msg::WindowFront);
            if self.ordinary() {
                self.used = quick::next_use();
            }
        } else {
            // FR-WIN-11: the quick terminal hides, unless it is kept open.
            self.quick_lost_keys();
        }
        self.focus_tell(focused);
        self.blink_restart();
        self.redraw(false);
    }

    /// The tab in front, and whether its program asked for the focus (mode 1004); None while its
    /// screen has not come yet.
    fn wants_focus(&self) -> (u32, Option<bool>) {
        let s = self.shared.lock().unwrap();
        let known = s.active != 0 && s.mirror.session == s.active;
        (s.active, known.then(|| s.mirror.modes.contains(Modes::FOCUS_EVENTS)))
    }

    /// FR-VT-4, mode 1004: the window got the focus (`ESC[I`) or lost it (`ESC[O`).
    fn focus_tell(&mut self, focused: bool) {
        let (active, wants) = self.wants_focus();
        // The quick terminal has told of it as it hid, while it had the modes of the program.
        let news = focused || self.focus_told.take().is_some() || self.ordinary();
        self.focus_told = None;
        if wants == Some(true) && news {
            self.focus_told = focused.then_some(active);
            self.send(&Msg::Input { session: active, bytes: if focused { b"\x1b[I" } else { b"\x1b[O" } });
        }
    }

    /// The same for a tab that comes in front or leaves it in the window with the focus. A
    /// program that turns the mode on there is not told what it takes for granted, as in xterm.
    fn focus_follow(&mut self) {
        let (active, wants) = self.wants_focus();
        if active != self.focus_front {
            if let Some(old) = self.focus_told.take().filter(|&t| self.has_tab(t)) {
                self.send(&Msg::Input { session: old, bytes: b"\x1b[O" });
            }
            (self.focus_front, self.focus_first) = (active, true);
        }
        let Some(wants) = wants else { return };
        let first = std::mem::take(&mut self.focus_first);
        if !wants || !self.focused {
            self.focus_told = None;
        } else if self.focus_told.replace(active) != Some(active) && first {
            self.send(&Msg::Input { session: active, bytes: b"\x1b[I" });
        }
    }

    /// FR-VT-11: with `cursor_blink` on, the cursor blinks while the window has
    /// focus and can be seen. Otherwise no timer runs at all (NFR-IDLE-2: at most
    /// two wakeups a second while blinking).
    fn blinking(&self) -> bool {
        // A program that asked for a steady cursor gets one (DECSCUSR 2/4/6, ESC[?12l).
        let steady = self.shared.lock().unwrap().mirror.modes.contains(Modes::CURSOR_STEADY);
        // While typing goes into the find bar the terminal's cursor stands still: no blink frames.
        let in_bar = self.find.as_ref().is_some_and(|f| f.focused);
        self.config.cursor_blink && !steady && self.focused && self.visible && self.window_shown && !in_bar
    }

    /// For the AppKit tests: a message, as the window would say it.
    #[cfg(feature = "appkit-tests")]
    pub fn say(&mut self, b: Banner) {
        self.banners.say(b);
        self.notices_sync();
    }

    /// For the AppKit tests: the whole window as AppKit draws it (its title bar's buttons
    /// too; the Metal frame and its layers are not in it), as a PNG at `path`.
    #[cfg(feature = "appkit-tests")]
    pub fn window_png(&self, path: &str) {
        let Some(w) = &self.window else { return };
        // SAFETY: the window's frame view, read on the main thread while the window lives.
        let Some(frame_view) = (unsafe { w.contentView().and_then(|v| v.superview()) }) else { return };
        let bounds = frame_view.bounds();
        let Some(rep) = frame_view.bitmapImageRepForCachingDisplayInRect(bounds) else { return };
        frame_view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
        // SAFETY: an empty dictionary of properties is allowed.
        let data = unsafe {
            rep.representationUsingType_properties(
                objc2_app_kit::NSBitmapImageFileType::PNG,
                &objc2_foundation::NSDictionary::new(),
            )
        };
        if let Some(d) = data {
            let _ = std::fs::write(path, d.to_vec());
        }
    }

    /// For the AppKit tests: a message taken back, as the window would.
    #[cfg(feature = "appkit-tests")]
    pub fn unsay(&mut self, topic: draw::Topic) {
        self.banners.clear(topic);
        self.redraw(false);
    }

    /// Shows the cursor and starts blinking over (after a key, a focus change).
    fn blink_restart(&mut self) {
        self.blink_off = false;
        self.cursor_phase();
        self.blink_gen = self.blink_gen.wrapping_add(1);
        self.blink_running = self.blinking();
        if self.blink_running {
            schedule_blink(self.wid, self.blink_gen);
        }
    }

    pub fn blink_tick(&mut self, generation: u64) {
        if generation != self.blink_gen || !self.blinking() {
            if generation == self.blink_gen {
                self.blink_running = false;
            }
            return;
        }
        self.blink_off = !self.blink_off;
        if self.cursor_key.is_some() {
            // The cursor is a layer: the blink is Core Animation's, no Metal frame.
            self.cursor_phase();
            self.write_snapshot();
        } else {
            self.redraw(false);
        }
        schedule_blink(self.wid, generation);
    }

    /// NFR-MEM-5: a while after the last frame the window rests (`Renderer::rest`).
    /// One check per `REST_AFTER` at most while frames go on; none in idle (NFR-IDLE-1).
    pub fn rest_tick(&mut self) {
        let since = self.last_frame.elapsed();
        if since < REST_AFTER {
            schedule_rest(self.wid, REST_AFTER - since);
            return;
        }
        self.rest_scheduled = false;
        if std::env::var_os("FERMA_DEBUG").is_some() {
            eprintln!("ferma: rest");
        }
        self.renderer.rest(self.layer.as_deref());
    }

    pub fn occlusion_changed(&mut self) {
        let visible =
            self.window.as_ref().is_some_and(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible));
        self.visible = visible;
        self.blink_restart();
        // FR-WIN-6: a hidden window's running time stops; seen again, it is told afresh.
        self.place_line();
        if visible && self.window_shown {
            self.seen_again();
        }
        if visible {
            // Draw what accumulated and give the credit back.
            self.redraw(false);
        }
    }

    // ---- drawing ----

    /// Draws the frame when the window can be seen; returns a frame credit owed to fermad.
    fn redraw(&mut self, network: bool) {
        // ADR-0019: the cards follow the messages; no frame is needed for them.
        if self.notices.seen() != Some(self.banners.version()) {
            self.notices_sync();
        }
        // ADR-0020: the tab bar follows the tabs; nothing is done when they are as before.
        self.bar_sync();
        // A covered window draws nothing (NFR-IDLE-3); a debug snapshot draws anyway.
        let debug = std::env::var_os("FERMA_DEBUG_SNAPSHOT").is_some();
        if !self.window_shown || (!self.visible && !debug && !self.quick_waiting()) {
            return;
        }
        let Some(layer) = self.layer.clone() else { return };
        // While blinking the cursor lives in its own layer (NFR-IDLE-2); IME text drawn
        // at the cursor keeps it in the frame.
        // While typing goes into the find bar the terminal's cursor stands still in the frame.
        let composing = !self.marked.is_empty() && self.renaming.is_none();
        let layered = self.blinking() && !composing && !self.find.as_ref().is_some_and(|f| f.focused);
        let shared = std::sync::Arc::clone(&self.shared);
        let mut guard = shared.lock().unwrap();
        let owed = std::mem::take(&mut guard.screen_pending);
        let s = &*guard;
        // FR-HIS-6: the marks of the bar are worked out here, only while it is open.
        self.find_left(s.active);
        self.find_spans.clear();
        if let Some(f) = &self.find
            && let Some(n) = &f.needle
            && s.mirror.session == f.session
        {
            crate::find::visible(&s.mirror, n, f.current, &mut self.find_scratch, &mut self.find_spans);
        }
        // While typing goes into the bar, IME text shows there, and the terminal's cursor is
        // drawn as in a window without focus.
        let in_bar = self.find.as_ref().is_some_and(|f| f.focused);
        let find_marked = if in_bar { self.marked.as_str() } else { "" };
        let frame = Frame {
            mirror: &s.mirror,
            theme: &self.theme,
            layout: self.layout,
            selection: self.selection,
            focused: self.focused && !in_bar,
            cursor_on: !layered && !self.blink_off,
            marked: if in_bar || !composing { "" } else { &self.marked },
            link: self.hover_link.as_ref().map(|h| (h.from, h.to)),
            find: self.find.as_ref().map(|f| draw::FindBar {
                text: &f.text,
                marked: find_marked,
                focused: f.focused,
                label: &f.label,
                spans: &self.find_spans,
            }),
        };
        draw::paint(&mut self.renderer, &frame);
        let cursor = if layered { cursor_spot(&s.mirror, &self.layout, &self.theme) } else { None };
        let active = s.active;
        drop(guard);
        self.renderer.present(&layer);
        self.timing.presented(network, active);
        self.frames += 1;
        if self.frames == 1 && self.wid == 0 {
            dispatch2::DispatchQueue::main().exec_async(quick::start);
        }
        #[cfg(feature = "appkit-tests")]
        if WHY_FRAME_ARMED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            *WHY_FRAME.lock().unwrap() = Some(std::backtrace::Backtrace::force_capture().to_string());
        }
        self.last_frame = Instant::now();
        if !self.rest_scheduled {
            self.rest_scheduled = true;
            schedule_rest(self.wid, REST_AFTER);
        }
        self.place_cursor_layer(cursor);
        self.write_snapshot();
        if owed || network {
            self.send(&Msg::FrameReady);
        }
    }

    /// News from the network thread. Returns tab close confirmations to ask about.
    pub fn on_network(&mut self) -> Vec<Ask> {
        let (notes, tabs_changed, progress, doing, agent, news, screen) = {
            let mut s = self.shared.lock().unwrap();
            let notes = std::mem::take(&mut s.notes);
            let tabs = std::mem::take(&mut s.tabs_changed);
            let progress = std::mem::take(&mut s.progress_changed);
            let doing = std::mem::take(&mut s.doing_changed);
            let agent = std::mem::take(&mut s.agent_changed);
            let news = std::mem::take(&mut s.screen_news);
            self.heard = (s.asked, s.active);
            (notes, tabs, progress, doing, agent, news, s.screen_pending)
        };
        // Output, scrolling or another tab may have put another row under the pointer.
        if self.tip_row.is_some() {
            let (x, y) = self.tip_at;
            self.hover_mark(x, y);
        }
        // Notes that change nothing on this window's screen: a status or a notification of
        // a session (another window's too), a paste taken, a text not asked for here; a BEL
        // (`bell` draws its own flash, and another window's BEL changes nothing here); a
        // closed tab (the tab list that follows tells the bar); a history notice of another
        // window's tab.
        let quiet = |n: &Note| match n {
            Note::StatusChanged { .. }
            | Note::Exited { .. }
            | Note::Notification { .. }
            | Note::PasteTaken(_)
            | Note::AgentAnswered { .. }
            | Note::Text { .. }
            | Note::CommandIs { .. }
            | Note::SearchFound { .. }
            | Note::SearchHit { .. }
            | Note::Bell(_)
            | Note::TabsRefused(_)
            | Note::Closed(_) => true,
            Note::Notice { session, kind, .. } => {
                *kind != ferma_proto::Notice::HistoryDiskRetried && !self.has_tab(*session)
            }
            // A question is a sheet of its own; a clipboard write tells only from the tab in front.
            Note::Confirm { .. }
            | Note::ConfirmEnd { .. }
            | Note::ConfirmOthers { .. }
            | Note::ConfirmUnsaved { .. }
            | Note::PinnedRoom { .. } => true,
            Note::Clipboard { session, .. } => !(*session == self.active() && self.window_shown),
            _ => false,
        };
        let mut visual = notes.iter().any(|n| !quiet(n));
        let mut confirms = Vec::new();
        for n in notes {
            match n {
                Note::Text { request, text } if Some(request) == self.output_request => {
                    self.output_request = None;
                    set_clipboard(&text);
                    let n = text.lines().count();
                    let lines = if n == 1 { "1 line".to_string() } else { format!("{n} lines") };
                    // The last command's output, or the agent's last answer (FR-HIS-8).
                    self.banners.say(Banner::text(format!("Copied the last output: {lines}")).kind(Kind::Done));
                }
                Note::Text { request, text } if Some(request) == self.copy_request => {
                    self.copy_request = None;
                    set_clipboard(&text);
                }
                Note::Text { .. } => {}
                Note::CommandIs { request, exit, millis } if Some(request) == self.tip_request => {
                    self.tip_request = None;
                    self.show_command_tip(exit, millis);
                }
                Note::CommandIs { .. } => {}
                Note::SearchFound { session, id, total, done } => {
                    if let Some(f) =
                        self.find.as_mut().filter(|f| f.session == session && f.id == id && f.needle.is_some())
                    {
                        f.total = total;
                        f.done = done;
                        f.relabel();
                        // As you type: the view goes to the nearest match once.
                        let first = total > 0 && !f.stepped && f.current.is_none();
                        if first {
                            f.stepped = true;
                            self.send(&Msg::SearchStep { session, id, up: true });
                        }
                        visual = true;
                    }
                }
                Note::SearchHit { session, id, row, col, len, index, total } => {
                    if let Some(f) =
                        self.find.as_mut().filter(|f| f.session == session && f.id == id && f.needle.is_some())
                    {
                        f.total = f.total.max(total);
                        if index > 0 {
                            f.current = Some(crate::find::Current { row, col, len, index });
                        }
                        f.relabel();
                        visual = true;
                    }
                }
                Note::Clipboard { session, data } => {
                    // OSC 52 write (FR-VT-7): allowed, and only from the tab in front of the
                    // user; background tabs cannot replace it. How it is told: NFR-SEC-3.
                    if session == self.active() && self.window_shown {
                        let text = String::from_utf8_lossy(&data);
                        set_clipboard(&text);
                        self.tell_copy(session, &text);
                        visual = true;
                    }
                }
                Note::Confirm { session, what, pinned: true, lines } => {
                    let title = self.tab(session).map(|t| t.title).unwrap_or_default();
                    confirms.push(Ask::Pinned { session, title, what, lines });
                }
                Note::Confirm { session, what, .. } => confirms.push(Ask::Tab { session, what }),
                Note::ConfirmEnd { all, what, pinned } => confirms.push(Ask::End { all, what, pinned }),
                Note::ConfirmUnsaved { all, tabs, error } => confirms.push(Ask::Unsaved { all, tabs, error }),
                Note::PinnedRoom { tabs, bytes } => {
                    self.pinned_tabs = tabs;
                    if let Some(w) = &self.settings {
                        w.show_pinned_room(tabs, bytes);
                    }
                }
                Note::ConfirmOthers { session, what, asked } => confirms.push(Ask::Others { session, what, asked }),
                Note::NoSessions => quit_app(),
                Note::TabsRefused(n) => self.refused(n),
                Note::Ended { all, kept } => {
                    self.end_pending = false;
                    match (all, kept) {
                        (true, false) => quit_app(),
                        // Cmd+Q, Keep in Background: every window hides, the app stays in the Dock;
                        // windows left without tabs close (`tabs_changed`).
                        (true, true) => later_all(|a| {
                            if a.window_shown {
                                a.hide_window();
                            }
                        }),
                        (false, true) => self.hide_window(),
                        // The tabs are gone: the next tab list closes the window (`tabs_changed`);
                        // a window that had none closes now.
                        // So does one whose pinned tabs stay, asleep (FR-TAB-15).
                        (false, false) => {
                            let pinned = self.shared.lock().unwrap().tabs.iter().any(|t| t.pinned);
                            if self.tab_count() == 0 || pinned {
                                let wid = self.wid;
                                later_global(move |apps| close_now(apps, wid));
                            }
                        }
                    }
                }
                Note::Error(e) => {
                    self.quick_untype();
                    self.banners.say(Banner::text(e).kind(Kind::Error));
                }
                Note::QuickGone => later_global(|apps| quick::close(apps, true)),
                Note::HistorySaved { lines, lost, path, error } => self.history_saved(lines, lost, &path, &error),
                Note::Notice { session, kind, detail } => self.history_notice(session, kind, &detail),
                Note::Disconnected => {
                    self.connected = false;
                    self.later.clear();
                    // It will not answer for an end asked of it: Cmd+Q and the red button ask again.
                    self.end_pending = false;
                    // Nor whether a reply went to its agent.
                    for (_, _, reply) in std::mem::take(&mut self.answers) {
                        if let Some(text) = reply {
                            self.reply_unsent(
                                text,
                                "Your reply may not have been sent: the connection to fermad was lost.",
                            );
                        }
                    }
                    self.quick_untype();
                    self.reconnect();
                    // FR-TAB-13: its tabs are not told of while it has no fermad.
                    later_global(set_badge);
                }
                // The settings are read first, for all windows.
                Note::Focus(session) if !self.ordinary() => focus_anywhere(session),
                Note::Focus(session) => self.focus_session(session),
                Note::PasteTaken(session) => {
                    self.paste.taken(session);
                    self.pump_paste();
                }
                Note::AgentAnswered { session, wait, refused } => self.agent_answered(session, wait, refused),
                Note::Closed(session) => {
                    // The rest of a paste into a closed tab has nowhere to go.
                    if self.paste.session() == Some(session) {
                        let _ = self.paste.cancel();
                    }
                }
                Note::Bell(session) => self.bell(session),
                Note::Exited { session, code } => {
                    self.maybe_notify(session, Some(format!("exited with code {code}")), None, None)
                }
                Note::StatusChanged { session, status, message, wait, agents } => {
                    if status.waits() || status == Status::TurnDone || agents.is_some() {
                        let said = (!message.is_empty()).then_some(message);
                        self.maybe_notify(session, said, Some((status, wait)), agents);
                    }
                }
                Note::Notification { session, title, body } => {
                    let text = if title.is_empty() { body } else { format!("{title}: {body}") };
                    self.maybe_notify(session, Some(text), None, None);
                }
            }
        }
        if tabs_changed {
            self.tabs_changed();
            // ADR-0020: the bar is layers of its own: a change of tabs (a status, a title, in
            // another window too) puts them right with no frame; nothing when it shows the same.
            self.bar_sync();
        } else {
            if progress {
                self.bar_progress();
            }
            // FR-AG-12: the picture of a tab, nothing else.
            if doing || agent {
                self.bar_tabs();
            }
            // FR-AG-13: the session line tells it of the tab in front.
            if agent {
                self.place_line();
            }
        }
        // `news`, not `screen`: what follows from a new screen does so when a frame for another
        // reason has drawn it already.
        if news || tabs_changed {
            self.sync_size();
        }
        // New output under an underlined link: look again (FR-IN-11).
        if news {
            self.link_probe = None;
            if self.hover_link.is_some() {
                if NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command) {
                    let cell = self.pointer_cell();
                    visual |= self.probe_link(cell);
                } else {
                    visual |= self.clear_link();
                }
            }
        }
        if news || tabs_changed {
            self.focus_follow();
        }
        if self.leaving.is_some_and(|(id, _)| !self.has_tab(id)) {
            self.leaving = None;
        }
        // FR-TAB-4: pressed meanwhile, in their order; those too early still wait on. Not what was
        // typed after a tab that asks before it closes, or that did not open; nor is it for the find
        // bar over the tab before.
        self.answered();
        self.find_left(self.heard.1);
        self.go_on();
        // FR-WIN-11: before the frame, for the program may answer what was typed with the next.
        // Whether or not the screen is pending still: another reason for a frame may have drawn it.
        if self.quick_blind() {
            self.quick_fresh();
        }
        // The program may have asked for a steady or a blinking cursor (FR-VT-11).
        if self.blinking() != self.blink_running {
            self.blink_restart();
            visual = true;
        }
        // Nothing this window shows changed: no frame (NFR-IDLE-3).
        if screen || visual {
            self.redraw(screen);
        }
        if self.quick_waiting() && !self.quick_blind() {
            self.quick_ready();
        }
        self.want_screen();
        confirms
    }

    fn tabs_changed(&mut self) {
        let (title, waiting, empty) = {
            let s = self.shared.lock().unwrap();
            // FR-WIN-7: the folders the tabs have been in, for New Tab in Folder…'s recent ones
            // (one already known moves nothing).
            for t in &s.tabs {
                super::palette::folder_seen(&t.cwd, false);
            }
            let title = s.tabs.iter().find(|t| t.id == s.active).map(|t| t.title.clone()).unwrap_or_default();
            let waiting = s.tabs.iter().filter(|t| t.status.waits()).count();
            (title, waiting, s.tabs.is_empty())
        };
        // ADR-0020: the tab being dragged ended: the drag is over, its copy goes.
        if let Some(id) = self.drag_tab
            && !self.has_tab(id)
        {
            self.drag_tab = None;
            self.drag_end();
        }
        // FR-TAB-6: so did the one being renamed: the keys go to the program again.
        if self.renaming.as_ref().is_some_and(|r| !self.has_tab(r.id)) {
            self.renaming = None;
            self.marked.clear();
        }
        // Only a new title lays the title bar out again: the window buttons go back to its centre.
        if let Some(w) = &self.window {
            let title = if title.is_empty() { "Ferma" } else { &title };
            if w.title().to_string() != title {
                w.setTitle(&NSString::from_str(title));
                self.place_window_buttons();
            }
        }
        let _ = waiting;
        later_global(set_badge);
        self.window_id = self.shared.lock().unwrap().window;
        if !self.ordinary() {
            self.quick_tabs(empty);
        } else if empty && self.window.is_some() {
            // The last tab closed: the window goes; the last window hides, and the app
            // quits when fermad says no session is left (FR-WIN-3). Also a hidden window:
            // Keep in Background hides it before its tabs end (ADR-0014).
            let wid = self.wid;
            later_global(move |apps| close_now(apps, wid));
        }
        // FR-WIN-6: the line of the tab in front, with what fermad now says of it.
        self.place_line();
        // The windows fermad keeps from the last run open again (FR-WIN-4, FR-TAB-9).
        let (places, quick_tabs) = {
            let mut s = self.shared.lock().unwrap();
            (s.places.take(), s.quick_tabs)
        };
        if std::mem::take(&mut self.restore) {
            let (own, others) = places.unwrap_or_default();
            self.place_at(own);
            for (window, frame) in others {
                open_window_at(window, frame);
            }
            if quick_tabs {
                quick::has_tabs();
            }
        }
        // fermad learns where the window is once it knows the window. Asked for once: lists that
        // keep coming (a spinner in a title) would put it off again and again.
        if self.window_id != 0 && !std::mem::replace(&mut self.frame_asked, true) {
            self.frame_changed();
        }
        self.pin_told();
    }

    /// NFR-REL-5: what fermad tells about the history of a tab of this window, as a message
    /// that says what happened and what to do.
    fn history_notice(&mut self, session: u32, kind: ferma_proto::Notice, detail: &str) {
        // fermad answers every failure at once: the message goes in every window, also in one
        // that has given its tab away since it showed it.
        if kind == ferma_proto::Notice::HistoryDiskRetried {
            self.banners.clear(draw::Topic::History);
            return;
        }
        // FR-HIS-9: of all pinned tabs together, so of no tab of this window.
        if kind == ferma_proto::Notice::PinnedNearLimit {
            let mut n = detail.split(' ').filter_map(|s| s.parse::<u64>().ok());
            let (used, limit) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
            self.banners.say(Banner::titled(
                draw::Topic::Limit,
                format!("Pinned tabs use {} of {}", state::room_text(used), state::room_text(limit)),
                "When the limit is reached, the tab with the longest history starts to lose its oldest lines.".into(),
                &[BannerAction::HistorySettings],
            ));
            return;
        }
        // FR-TAB-14: told to the window of the new tab, maybe before its tab list has it.
        if kind == ferma_proto::Notice::FolderGone {
            // The path is in the text, not in the title: a long one, or one with ": ", keeps the
            // title whole.
            self.banners.say(Banner::with(
                draw::Topic::Folder,
                format!(
                    "Can't open the folder from Settings: {detail} — this tab opened in your home folder, and so will the next ones until the folder opens."
                ),
                &[BannerAction::ShellSettings],
            ));
            return;
        }
        let tab = {
            let s = self.shared.lock().unwrap();
            s.tabs.iter().position(|t| t.id == session).map(|i| (i + 1, s.tabs[i].title.clone()))
        };
        // A tab of another window: that window tells it.
        let Some((n, title)) = tab else { return };
        let short: String = title.chars().take(30).collect();
        let who =
            if short.len() < title.len() { format!("Tab {n} ({short}…)") } else { format!("Tab {n} ({title})") };
        let mb = (self.config.warm_bytes >> 20).max(1);
        use ferma_proto::Notice;
        // FR-HIS-9: what a pinned tab loses by it is another thing.
        let pinned = self.tab(session).filter(|t| t.pinned);
        self.banners.say(match kind {
            Notice::HistoryDiskFull if pinned.is_some() => Banner::titled(
                draw::Topic::History,
                "The disk is full".into(),
                format!("New output of “{short}” can't be saved and won't come back after you quit. Free some space, then try again."),
                &[BannerAction::RetryDisk, BannerAction::StorageSettings],
            ),
            Notice::HistoryDiskFailed if pinned.is_some() => Banner::titled(
                draw::Topic::History,
                format!("“{short}” can't be saved"),
                format!("{detail}. Its new output won't come back after you quit."),
                &[BannerAction::RetryDisk],
            ),
            Notice::HistoryNearLimit => {
                let (state, text) = if detail == "full" {
                    ("full", "Its oldest lines go to make room for new ones. The tab stays pinned.")
                } else {
                    ("90% full", "When it is full, the oldest lines go to make room for new ones. The tab stays pinned.")
                };
                Banner::titled(
                    draw::Topic::Limit,
                    format!("History of “{short}” is {state}"),
                    text.into(),
                    &[BannerAction::HistorySettings, BannerAction::SaveHistory(session)],
                )
            }
            Notice::HistoryDiskFull => Banner::with(
                draw::Topic::History,
                format!(
                    "The disk is full: {who} keeps its history in memory (up to {mb} MB, oldest rows dropped). Free some space, then try again."
                ),
                &[BannerAction::RetryDisk, BannerAction::StorageSettings],
            ),
            Notice::HistoryDiskFailed => Banner::with(
                draw::Topic::History,
                format!(
                    "History can't be written to disk: {who}, {detail}. It stays in memory (up to {mb} MB, oldest rows dropped)."
                ),
                &[BannerAction::RetryDisk],
            ),
            Notice::HistoryDropped => {
                Banner::text(format!("The disk is too slow for this output: {who} lost a part of its history."))
            }
            // Answered above.
            Notice::HistoryDiskRetried | Notice::FolderGone | Notice::PinnedNearLimit => return,
        });
    }

    /// A button of the message at the bottom was clicked.
    /// A button of the message at the bottom (public for the AppKit tests).
    pub fn banner_action(&mut self, a: BannerAction) {
        match a {
            BannerAction::StartFermad => {
                // One connection at a time: a second click, or another window's start, is
                // already on its way.
                if self.connected || self.reconnecting {
                    return;
                }
                self.banners.say(Banner::with(draw::Topic::Connection, "Starting fermad…", &[]));
                self.connect_anew();
            }
            BannerAction::RetryDisk => {
                self.send(&Msg::RetryDisk);
                self.banners.close();
            }
            BannerAction::StorageSettings => {
                run(vec!["/usr/bin/open".into(), "x-apple.systempreferences:com.apple.settings.Storage".into()]);
            }
            BannerAction::OpenSettingsFile => self.settings_open_file(),
            BannerAction::ShellSettings => {
                self.banners.close();
                let shell = super::settings::PANES.iter().position(|p| *p == "Shell");
                self.show_settings(shell);
            }
            BannerAction::KeyboardSettings => {
                self.banners.close();
                let pane = super::settings::PANES.iter().position(|p| *p == "Keyboard");
                self.show_settings(pane);
            }
            BannerAction::HistorySettings => {
                self.banners.close();
                let pane = super::settings::PANES.iter().position(|p| *p == "History");
                self.show_settings(pane);
            }
            BannerAction::SaveHistory(session) => {
                self.banners.close();
                self.notices_sync();
                self.save_history(session);
            }
            BannerAction::PinAgain(session) => {
                self.banners.close();
                self.notices_sync();
                self.send(&Msg::SetPinned { session, pinned: true });
            }
            BannerAction::Update => super::update::install(),
            BannerAction::WhatsNew => super::update::whats_new(),
            BannerAction::SkipUpdate => super::update::skip(),
            BannerAction::ReleasePage => super::update::open_page(),
            BannerAction::Commands => {
                self.banners.close();
                self.notices_sync();
                // Opens the commands; never closes them when they are open already.
                if self.palette.as_ref().is_none_or(|p| p.model.mode != crate::palette::Mode::Commands) {
                    self.palette_toggle(crate::palette::Mode::Commands);
                }
            }
            BannerAction::CopyReply => {
                set_clipboard(&std::mem::take(&mut self.unsent).join("\n"));
                self.banners.clear(draw::Topic::Reply);
                self.notices_sync();
            }
            BannerAction::AgentHooks => {
                self.banners.close();
                self.notices_sync();
                self.hooks_install(false);
            }
        }
    }

    /// FR-WIN-9: the card of the first start, once on this Mac: the shortcuts worth knowing
    /// first (as [keys] has them now), Commands… and Install Agent Hooks….
    fn welcome_once(&mut self) {
        if !first_start() {
            return;
        }
        let text = crate::palette::welcome(&self.config.keys);
        self.banners.say(Banner::with(draw::Topic::Welcome, text, &[BannerAction::Commands, BannerAction::AgentHooks]));
        self.notices_sync();
    }

    /// FR-UPD-1: a message of the updates; `asked`: the answer to Check for Updates…
    /// (FR-UPD-2), in front of what is shown.
    pub fn say_update(&mut self, b: Banner, asked: bool) {
        if asked {
            self.banners.answer(b);
        } else {
            self.banners.say(b);
        }
        // A card of its own: no frame of the terminal (ADR-0019).
        self.notices_sync();
    }

    pub fn take_update_down(&mut self) {
        self.banners.clear(draw::Topic::Update);
        self.redraw(false);
    }

    /// FR-VT-12: a BEL. The tab's place in the bar flashes once when it can be seen (no frame
    /// for a window nobody sees, or a tab scrolled out of the bar), the sound plays when the
    /// settings ask for it, and the notification goes out as for any wait (FR-AG-5).
    fn bell(&mut self, session: u32) {
        self.maybe_notify(session, None, None, None);
        // Every window hears every BEL: the one with the tab answers it.
        if !self.has_tab(session) {
            return;
        }
        let now = Instant::now();
        // FR-AG-10: a muted tab makes no sound; it still flashes.
        let muted = self.shared.lock().unwrap().tabs.iter().any(|t| t.id == session && t.muted);
        if self.config.bell_sound
            && !muted
            && self.last_beep.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1))
        {
            self.last_beep = Some(now);
            #[cfg(feature = "appkit-tests")]
            BEEPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            #[cfg(not(feature = "appkit-tests"))]
            NSBeep();
        }
        let seen = self.window_shown && self.visible && self.hits.iter().any(|h| h.id == session);
        // A flood of BEL flashes once per flash: the next BEL after it ends flashes again.
        if !seen || self.bell_flash.contains(&session) {
            return;
        }
        self.bell_flash.push(session);
        let (wid, id) = (self.wid, session);
        if let Ok(t) = dispatch2::DispatchTime::try_from(BELL_FLASH) {
            let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, move |a| a.bell_off(id)));
        }
        // ADR-0020: the flash is a colour of the tab's layer: no frame.
        self.bar_sync();
    }

    /// The end of a flash: the tab is drawn as before, if anyone can see it.
    pub fn bell_off(&mut self, session: u32) {
        let Some(i) = self.bell_flash.iter().position(|&id| id == session) else { return };
        self.bell_flash.remove(i);
        self.bar_sync();
    }

    /// FR-AG-5: notify when the session is not in front of the user, at most every N seconds.
    /// `status`: what the agent's status became, and the number of what it waits for (FR-AG-14); a
    /// question (FR-AG-1) is told whenever it comes. `agents`: as `Event::Status` has it (FR-AG-15).
    fn maybe_notify(
        &mut self,
        session: u32,
        detail: Option<String>,
        status: Option<(Status, u64)>,
        agents: Option<u16>,
    ) {
        let (tab, active) = {
            let s = self.shared.lock().unwrap();
            (s.tabs.iter().find(|t| t.id == session).cloned(), s.active)
        };
        let Some(tab) = tab else { return };
        let seen = self.window_shown && self.focused && self.visible && active == session;
        let now = Instant::now();
        let since_last = self.last_notified.get(&session).map(|t| now.duration_since(*t));
        let Some(body) = state::notification(&self.config, &tab, seen, since_last, detail, status.map(|s| s.0), agents)
        else {
            return;
        };
        self.last_notified.insert(session, now);
        let (offer, wait) = status.map_or((state::Offer::Open, 0), |(s, wait)| (state::offer(s, wait, &body), wait));
        notify::post(&notify::About { session, wait, run: &self.run }, offer, &tab.title, &body);
    }

    /// FR-AG-14: an answer from a notification goes to fermad, which knows whether the agent still
    /// waits for it (`agent_answered`).
    fn answer_agent(&mut self, session: u32, wait: u64, reply: Option<String>) {
        self.send(&Msg::AnswerAgent { session, wait, reply: reply.as_deref() });
        self.answers.push((session, wait, reply));
    }

    /// An answer that did not go opens its tab, and the text of a reply is given back.
    fn agent_answered(&mut self, session: u32, wait: u64, refused: Option<Refused>) {
        let Some(i) = self.answers.iter().position(|a| (a.0, a.1) == (session, wait)) else { return };
        let (_, _, reply) = self.answers.remove(i);
        let Some(refused) = refused else {
            // As good as a look at the tab: what comes of it is told at once.
            self.last_notified.remove(&session);
            return;
        };
        if let Some(text) = reply {
            self.reply_unsent(
                text,
                match refused {
                    Refused::Old => "Your reply was not sent: the agent went on, or was answered already.",
                    Refused::Draft => "Your reply was not sent: the agent's prompt may have a text you have not sent.",
                    Refused::Gone => "Your reply was not sent: the agent is no longer in front in this tab.",
                    Refused::Busy => "Your reply was not sent: the agent takes no text now.",
                },
            );
        }
        focus_anywhere(session);
    }

    /// FR-AG-14: a reply that did not go is not lost: the window says why and has the text.
    fn reply_unsent(&mut self, text: String, message: &str) {
        if !self.banners.has(draw::Topic::Reply) {
            self.unsent.clear();
        }
        self.unsent.push(text);
        self.banners.answer(Banner::with(draw::Topic::Reply, message, &[BannerAction::CopyReply]));
        self.notices_sync();
        // macOS may keep Ferma behind: whoever replied takes the text for sent. Nothing when it is
        // in front, and over once it comes there.
        NSApplication::sharedApplication(self.mtm)
            .requestUserAttention(objc2_app_kit::NSRequestUserAttentionType::CriticalRequest);
    }

    // ---- keyboard ----

    fn mods(&self, flags: NSEventModifierFlags) -> (Mods, bool) {
        let raw = flags.0;
        let option = flags.contains(NSEventModifierFlags::Option);
        let meta = option
            && match self.config.option_as_meta {
                OptionAsMeta::Left => raw & LEFT_OPTION != 0,
                OptionAsMeta::Right => raw & RIGHT_OPTION != 0,
                OptionAsMeta::Both => true,
                OptionAsMeta::None => false,
            };
        let mods = Mods {
            shift: flags.contains(NSEventModifierFlags::Shift),
            alt: meta,
            ctrl: flags.contains(NSEventModifierFlags::Control),
        };
        (mods, option && !meta)
    }

    fn key_modes(&self) -> keys::Modes {
        let s = self.shared.lock().unwrap();
        keys::Modes { app_cursor: s.mirror.modes.contains(Modes::APP_CURSOR), kitty: s.mirror.kitty_flags }
    }

    /// The shortcut of a key event as [keys] writes it (FR-CFG-5), see [`keys::shortcut`].
    fn shortcut_of(e: &NSEvent) -> Option<ferma_config::Shortcut> {
        let flags = modifier_flags(e);
        let typed = e.charactersIgnoringModifiers().and_then(|s| s.to_string().chars().next());
        keys::shortcut(
            e.keyCode(),
            typed,
            flags.contains(NSEventModifierFlags::Command),
            flags.contains(NSEventModifierFlags::Control),
            flags.contains(NSEventModifierFlags::Option),
            flags.contains(NSEventModifierFlags::Shift),
        )
    }

    /// A shortcut of [keys] runs its action; true when the key is taken (FR-CFG-5).
    /// Called before the menu sees the key, so a binding can replace a menu shortcut.
    pub fn key_binding(&mut self, e: &NSEvent) -> bool {
        if self.press_waits(e) {
            return true;
        }
        // ADR-0019: Cmd+. closes the message in front, before AppKit makes it Cancel.
        let mods = modifier_flags(e);
        let only_cmd = mods.contains(NSEventModifierFlags::Command)
            && !mods
                .intersects(NSEventModifierFlags::Shift | NSEventModifierFlags::Control | NSEventModifierFlags::Option);
        if only_cmd
            && crate::keys::is_period(
                e.keyCode(),
                &e.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default(),
            )
            && self.notice_cancel()
        {
            return true;
        }
        // FR-WIN-7: with the palette open its own shortcuts work, Cmd+V pastes into its field (the
        // menu's Paste), Cmd+Backspace clears it; any other shortcut closes it and goes on as usual.
        if self.palette.is_some() && mods.contains(NSEventModifierFlags::Command) {
            let shortcut = Self::shortcut_of(e);
            let ours = |a: ferma_config::KeyAction| {
                shortcut.is_some() && crate::palette::shortcut_for(&a, &self.config.keys) == shortcut
            };
            // The menu matches its "/" and "p" by the character the layout types (⇧⌘7 on a German
            // keyboard), [keys] by the key: either is the palette's own.
            let typed = e.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default();
            // Only Command (Shift types "/" on some layouts), and only when [keys] gives neither
            // the action nor this key anything.
            let plain = !mods.intersects(NSEventModifierFlags::Control | NSEventModifierFlags::Option)
                && shortcut.as_ref().is_none_or(|s| self.config.key_action(s).is_none());
            let unbound = |a: ferma_config::KeyAction| plain && !self.config.keys.iter().any(|(_, b)| *b == a);
            if ours(ferma_config::KeyAction::CommandPalette)
                || (typed == "/" && unbound(ferma_config::KeyAction::CommandPalette))
            {
                self.palette_toggle(crate::palette::Mode::Commands);
                return true;
            }
            if ours(ferma_config::KeyAction::QuickOpen) || (typed == "p" && unbound(ferma_config::KeyAction::QuickOpen))
            {
                self.palette_toggle(crate::palette::Mode::Tabs);
                return true;
            }
            if e.keyCode() == 51 {
                self.palette_set_query(String::new());
                return true;
            }
            // New Tab in Folder…: Cmd+Enter is Claude Code in the folder chosen (elsewhere it is a
            // shortcut as any other).
            if only_cmd
                && matches!(e.keyCode(), 36 | 76)
                && self.marked.is_empty()
                && self.palette.as_ref().is_some_and(|p| p.model.mode == crate::palette::Mode::Folders)
            {
                self.palette_run_as(crate::palette::Open::Agent);
                return true;
            }
            if !(only_cmd && e.keyCode() == 9) {
                self.palette_close();
            }
        }
        // Typing into a field (a tab's name, the find bar) is the field's: Shift+Enter steps,
        // Option+Backspace erases a word there, whatever [keys] gives the program.
        let in_bar = self.find.as_ref().is_some_and(|f| f.focused);
        if self.config.keys.is_empty() || !self.marked.is_empty() || self.renaming.is_some() || in_bar {
            return false;
        }
        let Some(action) = Self::shortcut_of(e).and_then(|s| self.config.key_action(&s).cloned()) else { return false };
        self.perform(action);
        true
    }

    /// Runs an action of [keys], as its shortcut or the palette does (FR-CFG-5, FR-WIN-7).
    pub fn perform(&mut self, action: ferma_config::KeyAction) {
        use ferma_config::KeyAction as A;
        match action {
            A::NewWindow => open_new_window(0),
            A::NewTab => self.new_tab(),
            A::CloseTab => self.close_tab(false),
            A::NextTab => self.cycle_tab(1),
            A::PreviousTab => self.cycle_tab(-1),
            A::NextWaiting => self.next_waiting(),
            A::Tab(n) => self.select_tab_number(n as usize),
            A::ClearHistory => self.clear_history(),
            A::Copy => self.copy(),
            A::Paste => self.paste(),
            A::SelectAll => self.select_all(),
            A::Bigger => self.font_step(1.0),
            A::Smaller => self.font_step(-1.0),
            A::ResetFont => self.font_step(0.0),
            // One settings window, whichever window asks.
            A::Settings => later_settings(|a| a.show_settings(None)),
            A::MoveTabToNewWindow => self.move_tab_to_new_window(),
            A::MergeWindows => merge_all(),
            A::CopyLastOutput => {
                let Some(session) = self.front_tab() else { return };
                let request = self.next_request;
                self.next_request += 1;
                self.output_request = Some(request);
                self.send(&Msg::CopyLastOutput { request, session });
            }
            A::ReopenClosedTab => {
                let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
                self.send(&Msg::TabReopen { cols, rows });
            }
            A::PinTab => {
                if let Some(t) = self.front_tab().and_then(|id| self.tab(id)) {
                    self.set_pinned(t.id, !t.pinned);
                }
            }
            A::Find => self.find_open(),
            A::FindNext => self.find_step(true),
            A::FindPrevious => self.find_step(false),
            A::CommandPalette => self.palette_toggle(crate::palette::Mode::Commands),
            A::QuickOpen => self.palette_toggle(crate::palette::Mode::Tabs),
            A::Nothing => {}
            A::Text(t) if self.must_wait() => self.hold(Later::Do(Box::new(move |a| a.input(t.as_bytes())))),
            A::Text(t) => self.input(t.as_bytes()),
        }
    }

    pub fn key_down(&mut self, e: &NSEvent) -> KeyOutcome {
        if self.press_waits(e) {
            return KeyOutcome::Handled;
        }
        let early = self.early();
        if !early {
            self.user_acted();
        }
        // FR-WIN-7: the palette's field has the keys while it is open.
        if self.palette.is_some() {
            return self.palette_key(e);
        }
        // Shortcuts without Cmd come here rather than to performKeyEquivalent.
        if self.key_binding(e) {
            return KeyOutcome::Handled;
        }
        // FR-TAB-4: for a tab that is not here yet, whose screen says how its program takes a key.
        if early {
            self.hold(Later::Press(e.retain()));
            return KeyOutcome::Handled;
        }
        let flags = modifier_flags(e);
        // FR-HIS-6: Cmd+Backspace clears the find bar's query, as in a text field.
        if flags.contains(NSEventModifierFlags::Command)
            && e.keyCode() == 51
            && self.find.as_ref().is_some_and(|f| f.focused)
        {
            self.find_set(String::new());
            return KeyOutcome::Handled;
        }
        if flags.contains(NSEventModifierFlags::Command) {
            // Cmd+Home/End and Cmd+PgUp/PgDn move through the history (FR-HIS-1).
            let page = self.layout.rows.saturating_sub(1).max(1) as i64;
            match e.keyCode() {
                115 => self.scroll_by(i64::MAX / 2),
                119 => self.scroll_by(i64::MIN / 2),
                116 => self.scroll_by(page),
                121 => self.scroll_by(-page),
                // FR-HIS-8: to the prompt above or below (fermad knows where they are).
                126 => self.prompt_jump(true),
                125 => self.prompt_jump(false),
                // FR-IN-12: to the start and the end of the line typed.
                123 | 124
                    if !flags.intersects(
                        NSEventModifierFlags::Shift | NSEventModifierFlags::Option | NSEventModifierFlags::Control,
                    ) =>
                {
                    self.line_edge(e.keyCode() == 124)
                }
                _ => {}
            }
            return KeyOutcome::Handled;
        }
        // While the input method composes, the keys are its (Enter takes the word, Esc drops it).
        if let Some(edit) = self.renaming.as_mut().filter(|_| self.marked.is_empty()) {
            match e.keyCode() {
                36 | 76 => self.rename_done(),
                53 => self.renaming = None,
                51 => edit.backspace(),
                123 | 124 => edit.deselect(),
                _ => return KeyOutcome::Interpret,
            }
            self.bar_sync();
            return KeyOutcome::Handled;
        }
        // FR-HIS-6: typing goes into the find bar while it has the focus.
        if self.find.as_ref().is_some_and(|f| f.focused) && self.marked.is_empty() {
            match e.keyCode() {
                36 | 76 => self.find_step(!flags.contains(NSEventModifierFlags::Shift)),
                53 => self.find_close(),
                51 => {
                    let mut text = self.find.as_ref().map(|f| f.text.clone()).unwrap_or_default();
                    // Option+Backspace takes the last word, as in a text field.
                    if flags.contains(NSEventModifierFlags::Option) {
                        let t = text.trim_end_matches(' ').len();
                        let cut = text[..t].rfind(' ').map_or(0, |i| i + 1);
                        text.truncate(cut);
                    } else {
                        text.pop();
                    }
                    self.find_set(text);
                }
                // Keys of the program (arrows, Tab) do nothing here.
                48 | 115..=126 => {}
                _ => return KeyOutcome::Interpret,
            }
            return KeyOutcome::Handled;
        }
        if !self.marked.is_empty() {
            return KeyOutcome::Interpret;
        }
        let (mods, plain_option) = self.mods(flags);
        let key = match e.keyCode() {
            36 | 76 => Some(Key::Enter),
            48 => Some(Key::Tab),
            51 => Some(Key::Backspace),
            53 => Some(Key::Escape),
            117 => Some(Key::Delete),
            114 => Some(Key::Insert),
            115 => Some(Key::Home),
            119 => Some(Key::End),
            116 => Some(Key::PageUp),
            121 => Some(Key::PageDown),
            123 => Some(Key::Left),
            124 => Some(Key::Right),
            125 => Some(Key::Down),
            126 => Some(Key::Up),
            122 => Some(Key::F(1)),
            120 => Some(Key::F(2)),
            99 => Some(Key::F(3)),
            118 => Some(Key::F(4)),
            96 => Some(Key::F(5)),
            97 => Some(Key::F(6)),
            98 => Some(Key::F(7)),
            100 => Some(Key::F(8)),
            101 => Some(Key::F(9)),
            109 => Some(Key::F(10)),
            103 => Some(Key::F(11)),
            111 => Some(Key::F(12)),
            _ => None,
        };
        // Shift+PageUp/PageDown and Shift+Home/End scroll the history (FR-HIS-1).
        if mods.shift && !mods.ctrl && !mods.alt {
            let page = self.layout.rows.saturating_sub(1).max(1) as i64;
            let delta = match key {
                Some(Key::PageUp) => Some(page),
                Some(Key::PageDown) => Some(-page),
                Some(Key::Home) => Some(i64::MAX / 2),
                Some(Key::End) => Some(i64::MIN / 2),
                _ => None,
            };
            let alt_screen = self.shared.lock().unwrap().mirror.modes.contains(Modes::ALT_SCREEN);
            if let Some(d) = delta
                && !alt_screen
            {
                self.scroll_by(d);
                return KeyOutcome::Handled;
            }
        }
        // FR-IN-12: Option+← and Option+→ move by words whichever Option is Meta. On the main
        // screen they are Meta+B and Meta+F, the word motions every line editor knows (readline,
        // libedit, zsh, fish; the shell integration makes them words parted by spaces); Alt+arrows
        // would type ";3D" where nothing is bound to them. Programs on the alternate screen get
        // Alt+arrows. With Shift: as before.
        let word = matches!(key, Some(Key::Left | Key::Right))
            && flags.contains(NSEventModifierFlags::Option)
            && !mods.shift
            && !mods.ctrl;
        if word && !self.shared.lock().unwrap().mirror.modes.contains(Modes::ALT_SCREEN) {
            let c = if key == Some(Key::Right) { 'f' } else { 'b' };
            let mut out = Vec::new();
            keys::encode(Key::Char(c), Mods { alt: true, ..Mods::default() }, self.key_modes(), &mut out);
            self.input(&out);
            return KeyOutcome::Handled;
        }
        let mods = if word { Mods { alt: true, ..mods } } else { mods };
        let key = match key {
            Some(k) => k,
            None if mods.ctrl || mods.alt => {
                let kitty = self.key_modes().kitty & 1 != 0;
                // With Ctrl, AppKit already gives the control byte for the current
                // layout (Ctrl+С on the Russian layout is 0x03): send it as is.
                if mods.ctrl && !mods.alt && !kitty {
                    let c = e.characters().and_then(|s| s.to_string().chars().next());
                    if let Some(c) = c.filter(|c| (*c as u32) < 0x20 || *c == '\x7f') {
                        if c == '\x03' {
                            // Ctrl+C also stops a paste in progress (FR-IN-6).
                            self.cancel_paste();
                        }
                        let mut b = [0u8; 4];
                        self.input(c.encode_utf8(&mut b).as_bytes());
                        return KeyOutcome::Handled;
                    }
                }
                // Otherwise the key as on a Latin layout, so that Meta and the kitty
                // protocol get the same letters whatever layout is on.
                // It names the key without Shift (Ctrl+Shift+/ is 47;6, not 63;6); for Meta the
                // character is what the key types with it.
                let c = if kitty {
                    e.charactersByApplyingModifiers(NSEventModifierFlags::empty())
                } else {
                    e.charactersIgnoringModifiers()
                };
                let c = c.and_then(|s| s.to_string().chars().next());
                match c.filter(char::is_ascii).or_else(|| keys::qwerty(e.keyCode())) {
                    Some(c) => {
                        if mods.ctrl && c == 'c' {
                            self.cancel_paste();
                        }
                        Key::Char(c)
                    }
                    None => return KeyOutcome::Interpret,
                }
            }
            None => {
                let _ = plain_option;
                return KeyOutcome::Interpret;
            }
        };
        let mut out = Vec::new();
        if keys::encode(key, mods, self.key_modes(), &mut out) {
            self.input(&out);
        }
        KeyOutcome::Handled
    }

    /// FR-TAB-6: Enter in the name of a tab.
    fn rename_done(&mut self) {
        let Some(edit) = self.renaming.take() else { return };
        self.send(&Msg::Rename { session: edit.id, name: edit.text.trim() });
    }

    pub fn insert_text(&mut self, text: &str) {
        if self.must_wait() {
            let text = text.to_string();
            return self.hold(Later::Do(Box::new(move |a| a.insert_text(&text))));
        }
        self.user_acted();
        if self.palette.is_some() {
            self.palette_type(text);
            return;
        }
        if let Some(edit) = &mut self.renaming {
            self.marked.clear();
            edit.insert(text);
            self.bar_sync();
            return;
        }
        if let Some(f) = self.find.as_ref().filter(|f| f.focused) {
            self.marked.clear();
            // One line: a newline in typed or pasted text ends it; a tab or another control
            // character is not shown, as the query has none (Needle drops them).
            let line = text.split(['\n', '\r']).next().unwrap_or("");
            let mut t = f.text.clone();
            t.extend(line.chars().filter(|c| !c.is_control()));
            self.find_set(t);
            return;
        }
        let had_marked = !self.marked.is_empty();
        self.marked.clear();
        if !text.is_empty() {
            self.input(text.as_bytes());
        }
        if had_marked {
            self.redraw(false);
        }
    }

    /// AppKit commands from interpretKeyEvents for keys an input method passes on
    /// (Korean IME: Enter after a syllable).
    pub fn command(&mut self, selector: &str) {
        // FR-WIN-7: editing commands an input method passes on stay in the palette.
        if self.palette.is_some() {
            match selector {
                "insertNewline:" | "insertLineBreak:" => self.palette_run(),
                "cancelOperation:" => self.palette_close(),
                "deleteBackward:" => self.palette_backspace(false),
                "moveUp:" => self.palette_step(-1),
                "moveDown:" => self.palette_step(1),
                "insertTab:" => self.palette_complete(),
                _ => {}
            }
            return;
        }
        // FR-TAB-6: while a tab is renamed, editing commands stay in the name field; an
        // arrow ends the selection, nothing reaches the program.
        if let Some(edit) = &mut self.renaming {
            match selector {
                "insertNewline:" | "insertLineBreak:" => self.rename_done(),
                "cancelOperation:" => self.renaming = None,
                "deleteBackward:" => edit.backspace(),
                s if s.starts_with("move") => edit.deselect(),
                _ => return,
            }
            self.bar_sync();
            return;
        }
        // FR-HIS-6: the find bar keeps editing commands an input method passes on.
        if self.find.as_ref().is_some_and(|f| f.focused) {
            match selector {
                "insertNewline:" | "insertLineBreak:" => self.find_step(true),
                "cancelOperation:" => self.find_close(),
                "deleteBackward:" => {
                    let mut t = self.find.as_ref().map(|f| f.text.clone()).unwrap_or_default();
                    t.pop();
                    self.find_set(t);
                }
                _ => {}
            }
            return;
        }
        let key = match selector {
            "insertNewline:" | "insertLineBreak:" => Key::Enter,
            "insertTab:" => Key::Tab,
            "insertBacktab:" => {
                self.input(b"\x1b[Z");
                return;
            }
            "deleteBackward:" => Key::Backspace,
            "deleteForward:" => Key::Delete,
            "cancelOperation:" => Key::Escape,
            "moveUp:" => Key::Up,
            "moveDown:" => Key::Down,
            "moveLeft:" => Key::Left,
            "moveRight:" => Key::Right,
            _ => return,
        };
        let mut out = Vec::new();
        if keys::encode(key, Mods::default(), self.key_modes(), &mut out) {
            self.input(&out);
        }
    }

    /// A field of the window has the keys, not the program: the find bar, the palette, the name
    /// of a tab.
    fn takes_text(&self) -> bool {
        self.renaming.is_some() || self.palette.is_some() || self.find.as_ref().is_some_and(|f| f.focused)
    }

    /// The input method gives up composing: what was composed is kept (AppKit contract).
    pub fn commit_marked(&mut self) {
        let text = std::mem::take(&mut self.marked);
        if text.is_empty() {
            return;
        }
        // FR-HIS-6: what an input method was composing in the find bar ends there.
        // So it is in the name of a tab (FR-TAB-6).
        if self.takes_text() {
            self.insert_text(&text);
            return;
        }
        self.input(text.as_bytes());
        self.redraw(false);
    }

    pub fn set_marked(&mut self, text: String) {
        // FR-WIN-7: composing in the palette's field draws its picture, not a frame.
        if let Some(p) = self.palette.as_mut() {
            p.marked = text.clone();
            self.marked = text;
            self.palette_draw();
            return;
        }
        self.marked = text;
        // FR-TAB-6: composing in the name of a tab shows there.
        if self.renaming.is_some() {
            self.bar_sync();
            return;
        }
        self.redraw(false);
    }

    pub fn marked_len(&self) -> usize {
        self.marked.encode_utf16().count()
    }

    /// Cursor cell in view points, for the IME candidate window.
    pub fn cursor_rect_points(&self) -> NSRect {
        // FR-WIN-7: an input method composing in the palette shows its candidates at its field.
        if let Some((x, y, w, h)) = self.palette.as_ref().and_then(|p| p.field()) {
            return NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        }
        let s = self.shared.lock().unwrap();
        let c = s.mirror.cursor;
        let scale = self.scale() as f64;
        let (ox, oy) = self.layout.grid_origin();
        let x = (ox + c.x as f32 * self.layout.cell_w) as f64 / scale;
        let y = (oy + c.y as f32 * self.layout.cell_h) as f64 / scale;
        NSRect::new(
            NSPoint::new(x, y),
            NSSize::new(self.layout.cell_w as f64 / scale, self.layout.cell_h as f64 / scale),
        )
    }

    fn input(&mut self, bytes: &[u8]) {
        if self.quick_blind() {
            return self.quick_type(bytes);
        }
        let active = self.active();
        if active == 0 || self.typed_for_a_sleeper() {
            return;
        }
        if self.blink_off || self.blinking() {
            // Typing shows the cursor at once.
            self.blink_restart();
        }
        if self.selection.is_some() && !self.selecting {
            self.selection = None;
        }
        self.send(&Msg::Input { session: active, bytes });
    }

    /// NFR-SEC-3: a program in tab `session` (in front) copied `text`. Right after the user's
    /// own action there it is a word in the session line (a card that goes by itself without the
    /// line); otherwise a card that names the program and the tab, one for copies in a row.
    fn tell_copy(&mut self, session: u32, text: &str) {
        let since = self.user_at.filter(|(s, _)| *s == session).map(|(_, at)| at.elapsed());
        let amount = crate::clipboard::amount(text);
        match crate::clipboard::tell(self.config.clipboard_notice, since) {
            crate::clipboard::Tell::Nothing => {}
            crate::clipboard::Tell::Quiet if self.layout.line_h > 0.0 => {
                self.copied =
                    Some((session, crate::clipboard::quiet(&amount), Instant::now() + crate::clipboard::QUIET));
                self.place_line();
            }
            crate::clipboard::Tell::Quiet => {
                self.banners.say(Banner::text(crate::clipboard::quiet(&amount)).kind(draw::Kind::Done));
            }
            crate::clipboard::Tell::Card => {
                let (number, program, name) = {
                    let s = self.shared.lock().unwrap();
                    let i = s.tabs.iter().position(|t| t.id == session);
                    let tab = i.map(|i| &s.tabs[i]);
                    let program = tab.and_then(|t| t.running.as_ref()).map(|r| r.0.clone()).unwrap_or_default();
                    (i.map_or(0, |i| i + 1), program, tab.map(|t| t.title.clone()).unwrap_or_default())
                };
                // Its card still there, in front or waiting behind another: one card for both.
                let there = self.banners.has(draw::Topic::Clipboard);
                let times = match self.clip_card {
                    Some((s, n)) if s == session && there => n + 1,
                    _ => 1,
                };
                self.clip_card = Some((session, times));
                let who = crate::clipboard::who(&program, &name, number);
                let (title, text) = crate::clipboard::card(&who, &amount, times);
                let mut card = Banner::with(draw::Topic::Clipboard, "", &[]);
                (card.title, card.text, card.sep) = (title, text, ": ");
                self.banners.say(card);
            }
        }
    }

    /// NFR-SEC-3: the user did something in the tab in front: a key, typed text, a press or a
    /// release of the mouse, a paste, Cmd+C. Not the wheel (arrows for a full-screen program).
    fn user_acted(&mut self) {
        let active = self.active();
        if active != 0 {
            self.user_at = Some((active, Instant::now()));
        }
    }

    /// Cmd+← and Cmd+→ (FR-IN-12): Ctrl+A and Ctrl+E, the start and the end of the line in
    /// the shell and the line editors (readline, Claude Code); Home and End for a program on
    /// the alternate screen (vim: Ctrl+A adds one to a number there). Not while the tab's name,
    /// the find bar or a composition of the input method takes the keys.
    fn line_edge(&mut self, end: bool) {
        if self.renaming.is_some() || self.find.as_ref().is_some_and(|f| f.focused) || !self.marked.is_empty() {
            return;
        }
        let alt_screen = self.shared.lock().unwrap().mirror.modes.contains(Modes::ALT_SCREEN);
        let (key, mods) = match (alt_screen, end) {
            (true, false) => (Key::Home, Mods::default()),
            (true, true) => (Key::End, Mods::default()),
            (false, false) => (Key::Char('a'), Mods { ctrl: true, ..Mods::default() }),
            (false, true) => (Key::Char('e'), Mods { ctrl: true, ..Mods::default() }),
        };
        let mut out = Vec::new();
        if keys::encode(key, mods, self.key_modes(), &mut out) {
            self.input(&out);
        }
    }

    // ---- commands ----

    pub fn copy(&mut self) {
        // Cmd+C over a program's own selection (Claude Code): the program copies.
        self.user_acted();
        let Some(sel) = self.selection else { return };
        let (a, b) = sel.ordered();
        let request = self.next_request;
        self.next_request += 1;
        self.copy_request = Some(request);
        let span = Span {
            from_row: a.0,
            from_col: if sel.rect { sel.anchor.1.min(sel.head.1) } else { a.1 } as u16,
            to_row: b.0,
            to_col: if sel.rect { sel.anchor.1.max(sel.head.1) } else { b.1 } as u16,
            rect: sel.rect,
        };
        let active = self.active();
        self.send(&Msg::Copy { request, session: active, span });
    }

    pub fn paste(&mut self) {
        if self.put_off(App::paste) {
            return;
        }
        let pb = NSPasteboard::generalPasteboard();
        // SAFETY: a standard pasteboard type constant.
        let Some(text) = pb.stringForType(unsafe { NSPasteboardTypeString }) else { return };
        self.paste_text(&text.to_string());
    }

    fn paste_text(&mut self, text: &str) {
        // FR-HIS-6, FR-WIN-7, FR-TAB-6: into the find bar, the palette's field or the name of a
        // tab (the first line), never past it into the program.
        if self.takes_text() {
            self.insert_text(text);
            return;
        }
        if self.quick_blind() {
            return self.quick_paste(text);
        }
        let bracketed = self.shared.lock().unwrap().mirror.modes.contains(Modes::BRACKETED_PASTE);
        let bytes = keys::paste_bytes(text, bracketed);
        self.start_paste(&bytes);
    }

    fn start_paste(&mut self, bytes: &[u8]) {
        if self.quick_blind() {
            return self.quick_type(bytes);
        }
        let active = self.active();
        if active == 0 || self.typed_for_a_sleeper() {
            return;
        }
        self.user_acted();
        if let Some((session, end)) = self.paste.push(active, bytes) {
            self.send(&Msg::Input { session, bytes: end });
        }
        self.pump_paste();
    }

    /// FR-IN-6: a large paste goes in pieces, the next one when fermad has passed
    /// the previous one to the program, so Ctrl+C can drop the rest.
    pub fn pump_paste(&mut self) {
        if let Some((session, piece)) = self.paste.next_piece() {
            self.send(&Msg::Paste { session, bytes: &piece });
        }
    }

    fn cancel_paste(&mut self) {
        if let Some((session, end)) = self.paste.cancel() {
            self.send(&Msg::Input { session, bytes: end });
        }
    }

    pub fn select_all(&mut self) {
        if self.put_off(App::select_all) {
            return;
        }
        let s = self.shared.lock().unwrap();
        let m = &s.mirror;
        if m.rows == 0 {
            return;
        }
        let first = m.first_abs;
        let last = m.abs_row(m.rows - 1);
        let cols = m.cols;
        drop(s);
        self.selection = Some(Selection::new((first, 0), (last, cols - 1), SelectMode::Line));
        self.redraw(false);
    }

    pub fn drop_paths(&mut self, paths: &[String]) {
        if self.must_wait() {
            let paths = paths.to_vec();
            return self.hold(Later::Do(Box::new(move |a| a.drop_paths(&paths))));
        }
        let text: Vec<String> = paths.iter().map(|p| keys::shell_quote(p)).collect();
        if !text.is_empty() {
            let joined = text.join(" ") + " ";
            // Same path as a paste: wrapped when the program asked for bracketed paste.
            let bracketed = self.shared.lock().unwrap().mirror.modes.contains(Modes::BRACKETED_PASTE);
            let bytes = keys::paste_bytes(&joined, bracketed);
            self.start_paste(&bytes);
        }
    }

    pub fn new_tab(&mut self) {
        if timing::on() {
            timing::mark("tab_request");
            self.timing.tab_from = Some(self.active());
        }
        let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
        self.selection = None;
        self.send(&Msg::TabNew { cols, rows });
    }

    pub fn close_tab(&mut self, force: bool) {
        if let Some(session) = self.front_tab() {
            self.send(&Msg::TabClose { session, force });
        }
    }

    pub fn clear_history(&mut self) {
        self.selection = None;
        if let Some(session) = self.front_tab() {
            self.send(&Msg::ClearHistory { session });
        }
    }

    // ---- settings (FR-CFG-3, FR-CFG-6) ----

    pub fn show_settings(&mut self, pane: Option<usize>) {
        if !self.ordinary() {
            // The quick terminal goes any minute; the settings stay with an ordinary window.
            return later_settings(move |a| a.show_settings(pane));
        }
        let from_quick = quick::has_keys(self.mtm);
        quick::chosen();
        timing::mark("settings_request");
        // The window shows the file as it is now, also after an edit made while Ferma was in front.
        self.check_settings_file();
        let (mtm, dark) = (self.mtm, self.system_dark);
        let w = self.settings.get_or_insert_with(|| SettingsWindow::new(mtm, &self.config, dark));
        w.show(pane);
        // FR-HIS-9: the room pinned tabs take, shown when the answer comes.
        self.send(&Msg::Stats);
        let ns = NSApplication::sharedApplication(self.mtm);
        if from_quick {
            bring_forward(&ns)
        } else {
            ns.activate()
        }
        if timing::on() {
            timing::mark("settings_built");
            // Marked when the window's first drawing has gone to the screen with this
            // transaction, not when it is built.
            let shown = block2::RcBlock::new(|| timing::mark("settings_shown"));
            // SAFETY: the block takes nothing and Core Animation copies it; it runs on the main thread.
            unsafe { objc2_quartz_core::CATransaction::setCompletionBlock(Some(&shown)) };
        }
        self.settings_snapshot();
    }

    pub fn settings_debug_set(&mut self, name: &str, value: &str) {
        if let Some(w) = &self.settings {
            w.debug_set(name, value);
        }
        self.settings_edited();
    }

    pub fn settings_pane(&mut self) {
        if let Some(w) = &self.settings {
            w.switch_pane();
        }
        self.settings_snapshot();
    }

    /// The system switched between light and dark (FR-CFG-4).
    pub fn appearance_changed(&mut self) {
        let dark = system_is_dark(self.mtm);
        if dark == self.system_dark {
            return;
        }
        self.system_dark = dark;
        self.theme = Theme::from_config(&self.config.resolved(dark));
        super::text_window::theme(crate::theme::text_window(&self.theme));
        // fermad answers programs asking for colours (OSC 10/11/12) with the same theme.
        self.send(&Msg::Appearance { dark });
        // ADR-0019: the cards in the colours of the new appearance.
        self.notices_sync();
        if let Some(w) = &mut self.settings {
            w.system_dark = dark;
            w.show_values(&self.config);
        }
        // ADR-0020: the bar takes the colours of the new appearance; so does the line. AppKit lays
        // the title bar out again for it, now and once more after this: the window buttons go
        // back to the middle of the bar both times.
        self.bar_sync();
        self.place_line();
        self.place_window_buttons();
        let wid = self.wid;
        dispatch2::DispatchQueue::main().exec_async(move || later_window(wid, |a| a.place_window_buttons()));
        self.redraw(false);
    }

    pub fn system_dark(&self) -> bool {
        self.system_dark
    }

    pub fn settings_closed(&mut self) {
        self.settings_keys_stop();
        self.settings = None;
    }

    /// FR-WIN-11: the shortcut field began to wait, or ended.
    pub fn settings_keys_wait(&mut self) {
        if let Some(w) = &self.settings {
            w.keys_wait();
        }
    }

    pub fn settings_keys_stop(&mut self) {
        if let Some(w) = &mut self.settings
            && w.stop_keys()
        {
            // Without the reason for the keys it did not take.
            w.show_values(&self.config);
        }
    }

    /// The keys pressed in the shortcut field.
    pub fn settings_shortcut(&mut self, s: ferma_config::Shortcut) {
        let Some(w) = &self.settings else { return };
        if let Some(why) = quick::refusal(&s, &self.config.keys) {
            NSBeep();
            w.keys_refused(why);
            return;
        }
        self.settings_keys_stop();
        let mut c = self.config.clone();
        c.quick.shortcut = s;
        self.save_settings(c);
    }

    pub fn settings_close(&mut self) {
        if let Some(w) = &self.settings {
            w.close();
        }
    }

    /// A control of the settings window changed.
    pub fn settings_edited(&mut self) {
        let Some(w) = &self.settings else { return };
        match w.read(&self.config) {
            Ok(c) if state::smaller_history(&self.config, &c, self.pinned_tabs > 0) => self.ask_smaller_history(c),
            Ok(c) => {
                let on = c.quick.enabled && !self.config.quick.enabled;
                self.save_settings(c);
                // The default shortcut has no key on a Japanese keyboard.
                if on
                    && self.config.quick.shortcut.key == ferma_config::BELOW_ESC
                    && super::hotkey::keyboard() == crate::quick::Keyboard::Jis
                    && let Some(w) = &self.settings
                {
                    w.wait_for_keys();
                }
            }
            Err(_) => {
                // The text the file would not take goes back to the value in force.
                NSBeep();
                if let Some(w) = &mut self.settings {
                    w.show_values(&self.config);
                }
            }
        }
    }

    /// A sheet on the settings window, not a modal loop: this runs inside the app
    /// borrow, and a nested event loop would leave deferred work spinning until it closes.
    fn ask_smaller_history(&self, c: Config) {
        let Some(w) = &self.settings else { return };
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str("Make the history limit smaller?"));
        alert.setInformativeText(&NSString::from_str(
            "History of open tabs beyond the new limit is moved to disk or deleted right away.",
        ));
        alert.addButtonWithTitle(&NSString::from_str("Make Smaller"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let pending = std::cell::Cell::new(Some(c));
        let done = block2::RcBlock::new(move |response: isize| {
            let Some(c) = pending.take() else { return };
            let yes = response == NSAlertFirstButtonReturn;
            later_settings(move |a| if yes { a.save_settings(c) } else { a.settings_revert() });
        });
        alert.beginSheetModalForWindow_completionHandler(w.window(), Some(&done));
    }

    fn settings_revert(&mut self) {
        if let Some(w) = &mut self.settings {
            w.show_values(&self.config);
        }
    }

    pub fn settings_stepped(&mut self) {
        if let Some(w) = &self.settings {
            w.step_font();
        }
        self.settings_edited();
    }

    pub fn settings_theme_colors(&mut self) {
        let mut c = self.config.clone();
        c.colors = ferma_config::Colors::default();
        self.save_settings(c);
    }

    /// New Tabs Open In or New Windows Open In changed (FR-TAB-14): Choose Folder… asks for
    /// the folder in a sheet; anything else is saved as any other control.
    pub fn settings_new_dir(&mut self, for_window: bool) {
        let Some(w) = &self.settings else { return };
        if w.new_dir(for_window).is_some() {
            self.settings_edited();
            return;
        }
        let panel = objc2_app_kit::NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseFiles(false);
        panel.setCanChooseDirectories(true);
        panel.setCanCreateDirectories(true);
        panel.setAllowsMultipleSelection(false);
        panel.setPrompt(Some(&NSString::from_str("Choose")));
        let what = if for_window { "new windows" } else { "new tabs" };
        panel.setMessage(Some(&NSString::from_str(&format!("Choose the folder {what} open in."))));
        let chosen = panel.clone();
        let done = block2::RcBlock::new(move |answer: objc2_app_kit::NSModalResponse| {
            let path = (answer == objc2_app_kit::NSModalResponseOK)
                .then(|| chosen.URL().and_then(|u| u.path()).map(|p| p.to_string()))
                .flatten();
            later_settings(move |a| a.settings_new_dir_chosen(for_window, path.as_deref()));
        });
        panel.beginSheetModalForWindow_completionHandler(w.window(), &done);
    }

    /// The folder picked for new tabs or windows, written with `~` under the home folder;
    /// None (Cancel) puts the list back as it was.
    pub fn settings_new_dir_chosen(&mut self, for_window: bool, path: Option<&str>) {
        let Some(path) = path else {
            self.settings_revert();
            return;
        };
        self.check_settings_file();
        let home = ferma_pty::home_dir();
        let d = ferma_config::NewDir::Path(ferma_config::tilde_path(Path::new(path), &home));
        let mut c = self.config.clone();
        if for_window {
            c.new_window_dir = d;
        } else {
            c.new_tab_dir = d;
        }
        if c == self.config {
            // The folder in force picked again: nothing to save, the list shows it again.
            self.settings_revert();
            return;
        }
        self.save_settings(c);
    }

    /// Settings → Import Theme… (FR-CFG-2): a sheet to pick an .itermcolors or Alacritty
    /// .toml file; it goes into the `themes` folder and becomes the theme in force.
    pub fn settings_import_theme(&mut self) {
        let Some(w) = &self.settings else { return };
        let panel = objc2_app_kit::NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(false);
        panel.setMessage(Some(&NSString::from_str(
            "Choose an iTerm2 colour preset (.itermcolors) or an Alacritty theme (.toml).",
        )));
        let chosen = panel.clone();
        let done = block2::RcBlock::new(move |answer: objc2_app_kit::NSModalResponse| {
            if answer != objc2_app_kit::NSModalResponseOK {
                return;
            }
            let Some(path) = chosen.URL().and_then(|u| u.path()).map(|p| p.to_string()) else { return };
            later_settings(move |a| a.settings_theme_imported(&path));
        });
        panel.beginSheetModalForWindow_completionHandler(w.window(), &done);
    }

    /// A theme file picked in the sheet (or given by FERMA_DEBUG_ACTIONS `import_theme <path>`).
    pub fn settings_theme_imported(&mut self, path: &str) {
        // An edit of the settings file made meanwhile comes first: the import then writes theme
        // over it, unless the file already names this theme.
        self.check_settings_file();
        match ferma_config::themes::import(Path::new(path)) {
            Ok(id) => {
                let mut c = self.config.clone();
                // A theme named in another letter case was replaced by this file: the
                // appearance pair keeps pointing at it.
                for name in [&mut c.dark_theme, &mut c.light_theme] {
                    if name.to_lowercase() == id.to_lowercase() || ferma_config::themes::same_file_name(name, &id) {
                        *name = id.clone();
                    }
                }
                c.theme = ferma_config::ThemeName::Named(id);
                let same = c == self.config;
                self.save_settings(c);
                if same {
                    // The theme in force imported again (an updated file, or one that was gone):
                    // the settings did not change, the colours and the warnings did. Every window
                    // reads them again, and fermad (OSC 10/11/12).
                    self.send(&Msg::ReloadSettings);
                    later_all(|a| a.reload_settings());
                }
            }
            Err(e) => {
                let Some(w) = &self.settings else { return };
                let alert = NSAlert::new(self.mtm);
                alert.setMessageText(&NSString::from_str("This file is not a theme Ferma can read"));
                alert.setInformativeText(&NSString::from_str(&format!(
                    "{e}\n\nFerma reads iTerm2 colour presets (.itermcolors) and Alacritty themes (.toml)."
                )));
                alert.beginSheetModalForWindow_completionHandler(w.window(), None);
            }
        }
    }

    pub fn settings_open_file(&mut self) {
        let path = ferma_config::path();
        if !path.exists() {
            let _ = path.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(
                &path,
                "# Ferma settings: https://github.com/efureev/rust-ferma/blob/main/docs/settings.md
",
            );
        }
        if let Ok(child) = std::process::Command::new("/usr/bin/open").arg("-t").arg(&path).spawn() {
            reap(child);
        }
    }

    fn save_settings(&mut self, c: Config) {
        if c == self.config {
            return;
        }
        // Only what the window changed: an edit made meanwhile in an editor stays.
        if let Err(e) = ferma_config::save(&self.config, &c) {
            self.banners.say(
                Banner::with(
                    draw::Topic::Settings,
                    format!("The settings could not be saved: {}, {e}.", ferma_config::path().display()),
                    &[BannerAction::OpenSettingsFile],
                )
                .kind(Kind::Error),
            );
            self.redraw(false);
            return;
        }
        self.reload_settings();
        // Other windows see the file changed and read it too.
        later_all(|a| a.check_settings_file());
    }

    /// Ferma came to the front: an edit of the file made in an editor applies now.
    pub fn check_settings_file(&mut self) {
        let themes = ferma_config::themes::folder_stamp() != self.themes_stamp;
        if settings_stamp() != self.config_stamp || themes {
            self.reload_settings();
        }
        if themes {
            // The same settings may name a theme whose file came, went or changed: fermad
            // answers programs with its colours (OSC 10/11/12).
            self.send(&Msg::ReloadSettings);
        }
    }

    pub fn reload_settings(&mut self) {
        let (c, warnings) = ferma_config::load_over(&self.config);
        self.config_stamp = settings_stamp();
        self.themes_stamp = ferma_config::themes::folder_stamp();
        self.apply_settings(c, warnings);
    }

    fn apply_settings(&mut self, c: Config, warnings: Vec<String>) {
        let font = c.font != self.config.font || c.font_size != self.config.font_size;
        if c != self.config {
            // fermad reads the same file: colours for programs, timeouts, budgets, the command.
            self.send(&Msg::ReloadSettings);
        }
        self.theme = Theme::from_config(&c.resolved(self.system_dark));
        super::text_window::theme(crate::theme::text_window(&self.theme));
        let line = c.status_line != self.config.status_line;
        self.config = c;
        // FR-WIN-6: the line on or off takes rows from the grid or gives them back.
        if line && !font {
            self.resized();
        }
        // FR-UPD-1: updates.check turned off in the file takes the offer down.
        super::update::settings_applied(self.config.update_check);
        // FR-TAB-13: the chip takes the colours of the new theme (with a new font, `font_step`
        // below makes it once at the new size).
        if !font {
            self.bar_sync();
            self.place_line();
        }
        // FR-AG-9: the menu bar item follows its setting.
        later_global(set_badge);
        // FR-WIN-11: the quick terminal and its shortcut follow theirs.
        later_global(quick::applied);
        if warnings.is_empty() {
            self.banners.clear(draw::Topic::Settings);
        } else {
            self.banners.say(settings_banner(&warnings));
        }
        if let Some(w) = &mut self.settings {
            w.show_values(&self.config);
        }
        self.blink_restart();
        if font {
            // A new font or size replaces a size set with Cmd+= and Cmd+-.
            self.font_step(0.0);
        } else {
            self.redraw(false);
        }
        self.settings_snapshot();
    }

    /// FERMA_DEBUG_SNAPSHOT=x.png also writes x-settings.png while the settings window is open.
    fn settings_snapshot(&self) {
        let (Some(w), Some(p)) = (&self.settings, std::env::var_os("FERMA_DEBUG_SNAPSHOT")) else { return };
        let p = std::path::PathBuf::from(p);
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        w.snapshot(&p.with_file_name(format!("{stem}-settings.png")));
    }

    // ---- cursor layer (FR-VT-11, NFR-IDLE-2) ----

    /// Puts the cursor layer where the cursor is with its picture, or hides it when
    /// the frame draws the cursor itself (`None`).
    fn place_cursor_layer(&mut self, spot: Option<CursorSpot>) {
        let Some(cl) = self.cursor_layer.clone() else { return };
        let Some(spot) = spot else {
            self.cursor_key = None;
            with_no_animation(|| cl.setHidden(true));
            return;
        };
        let scale = self.scale() as f64;
        if self.cursor_key.as_ref() != Some(&spot.key) {
            let k = &spot.key;
            let glyph = (!k.text.is_empty()).then_some((k.text.as_str(), k.variant, ferma_render::Rgba(k.fg)));
            let Some(image) = self.renderer.cursor_picture(k.w, k.h, ferma_render::Rgba(k.bg), glyph) else {
                self.cursor_key = None;
                with_no_animation(|| cl.setHidden(true));
                return;
            };
            // SAFETY: a CGImage is a Core Foundation object, toll-free an Objective-C object,
            // which is what CALayer.contents takes.
            let contents: &objc2::runtime::AnyObject =
                unsafe { &*(&*image as *const objc2_core_graphics::CGImage).cast::<objc2::runtime::AnyObject>() };
            with_no_animation(|| {
                // SAFETY: contents accepts a CGImage.
                unsafe { cl.setContents(Some(contents)) };
                cl.setContentsScale(scale);
            });
            self.cursor_key = Some(spot.key.clone());
        }
        let (x, y, w, h) =
            (spot.x as f64 / scale, spot.y as f64 / scale, spot.key.w as f64 / scale, spot.key.h as f64 / scale);
        let parent_h = self.layer.as_ref().map_or(0.0, |l| l.bounds().size.height);
        let flipped = self.layer.as_ref().is_some_and(|l| l.isGeometryFlipped());
        // Layout pixels count from the top; an unflipped layer counts from the bottom.
        let y = if flipped { y } else { parent_h - y - h };
        let frame = objc2_core_foundation::CGRect::new(
            objc2_core_foundation::CGPoint::new(x, y),
            objc2_core_foundation::CGSize::new(w, h),
        );
        with_no_animation(|| {
            cl.setFrame(frame);
            cl.setHidden(self.blink_off);
        });
    }

    /// The blink phase on the layer: hidden while the cursor is off.
    fn cursor_phase(&self) {
        if let (Some(cl), Some(_)) = (&self.cursor_layer, &self.cursor_key) {
            let off = self.blink_off;
            with_no_animation(|| cl.setHidden(off));
        }
    }

    /// FERMA_DEBUG_SNAPSHOT=<file.png>: the last frame as an image with the cursor layer
    /// drawn over it by Core Animation, for checks where the screen cannot be recorded.
    fn write_snapshot(&mut self) {
        let Some(path) = std::env::var_os("FERMA_DEBUG_SNAPSHOT") else { return };
        let Some(mut rgba) = self.renderer.render_to_rgba() else { return };
        let (w, h) = (self.layout.width as usize, self.layout.height as usize);
        // No frame of this size yet (a card came before the first frame, or the window rests).
        if rgba.len() < w * h * 4 {
            return;
        }
        // The layers over the frame: the blinking cursor, the chip (FR-TAB-13).
        if (self.cursor_key.is_some() && !self.blink_off)
            || self.bar.is_some()
            || self.line_keys.iter().any(Option::is_some)
            || self.notices.any()
        {
            self.layers_over(&mut rgba, w, h);
        }
        let png = ferma_render::png::encode_rgba(w, h, &rgba);
        // Windows after the first write x-1.png, x-2.png, …
        let mut path = std::path::PathBuf::from(path);
        if self.wid > 0 {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            path = path.with_file_name(format!("{stem}-{}.png", self.wid));
        }
        let _ = std::fs::write(path, png);
    }

    /// Draws the sublayers of the Metal layer (the cursor) over `rgba` the way Core
    /// Animation places them: renderInContext of the real layer tree.
    fn layers_over(&self, rgba: &mut [u8], w: usize, h: usize) {
        use objc2_core_graphics::{
            CGBitmapContextCreate, CGBitmapContextGetBytesPerRow, CGBitmapContextGetData, CGColorSpace, CGContext,
            CGImageAlphaInfo,
        };
        let Some(layer) = &self.layer else { return };
        let Some(space) = CGColorSpace::new_device_rgb() else { return };
        // SAFETY: a context owning its memory; premultiplied RGBA bytes.
        let Some(ctx) = (unsafe {
            CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, 0, Some(&space), CGImageAlphaInfo::PremultipliedLast.0)
        }) else {
            return;
        };
        let scale = self.scale() as f64;
        // A flipped layer (y down, as the view) drawn into a CoreGraphics context (y up)
        // comes out upside down; the screen shows it the right way up.
        if layer.isGeometryFlipped() {
            CGContext::translate_ctm(Some(&ctx), 0.0, h as f64);
            CGContext::scale_ctm(Some(&ctx), 1.0, -1.0);
        }
        CGContext::scale_ctm(Some(&ctx), scale, scale);
        // The Metal content itself is not drawn by renderInContext; its sublayers are.
        layer.renderInContext(&ctx);
        let stride = CGBitmapContextGetBytesPerRow(Some(&ctx));
        let data = CGBitmapContextGetData(Some(&ctx)).cast::<u8>();
        if data.is_null() {
            return;
        }
        // SAFETY: the context owns stride * h bytes while `ctx` lives.
        let px = unsafe { std::slice::from_raw_parts(data, stride * h) };
        for y in 0..h {
            for x in 0..w {
                let s = &px[y * stride + x * 4..][..4];
                let a = s[3] as u32;
                if a > 0 {
                    let d = &mut rgba[(y * w + x) * 4..][..4];
                    for i in 0..3 {
                        d[i] = (s[i] as u32 + d[i] as u32 * (255 - a) / 255).min(255) as u8;
                    }
                }
            }
        }
    }

    // ---- windows (FR-WIN-4) ----

    pub fn tab_count(&self) -> usize {
        self.shared.lock().unwrap().tabs.len()
    }

    /// The tabs of this window in their order.
    pub fn tab_ids(&self) -> Vec<u32> {
        self.shared.lock().unwrap().tabs.iter().map(|t| t.id).collect()
    }

    /// The tab `session` of this window as fermad last told it.
    pub fn tab(&self, session: u32) -> Option<draw::Tab> {
        self.shared.lock().unwrap().tabs.iter().find(|t| t.id == session).cloned()
    }

    pub fn front_is_pinned(&self) -> bool {
        self.front_tab().and_then(|id| self.tab(id)).is_some_and(|t| t.pinned)
    }

    /// FR-TAB-15: pins a tab, or makes it an ordinary one again. What that means is said once
    /// fermad did it (`pin_told`): it may refuse.
    pub fn set_pinned(&mut self, session: u32, pinned: bool) {
        if self.tab(session).is_some_and(|t| t.pinned != pinned) {
            self.send(&Msg::SetPinned { session, pinned });
            self.pin_asked = Some((session, pinned));
        }
    }

    /// The tab is pinned or unpinned as asked: the first pin of this user and every unpin (with
    /// a way back) say what it means.
    fn pin_told(&mut self) {
        let Some((session, pinned)) = self.pin_asked else { return };
        let Some(tab) = self.tab(session) else {
            self.pin_asked = None;
            return;
        };
        if tab.pinned != pinned {
            return;
        }
        self.pin_asked = None;
        let name: String = tab.title.chars().take(30).collect();
        let name = if name.len() < tab.title.len() { format!("{name}…") } else { name };
        let card = if !pinned {
            Some(Banner::titled(
                draw::Topic::Info,
                format!("“{name}” is unpinned"),
                "Its history goes when the tab closes.".into(),
                &[BannerAction::PinAgain(session)],
            ))
        } else if !self.config.history_disk {
            Some(Banner::titled(
                draw::Topic::Info,
                format!("“{name}” is pinned without its history"),
                "Keeping history on disk is turned off: the tab comes back empty.".into(),
                &[BannerAction::HistorySettings],
            ))
        } else if first_time("FermaPinned", "FERMA_TEST_FIRST_PIN") {
            Some(Banner::titled(
                draw::Topic::Info,
                format!("“{name}” is pinned"),
                "It comes back with its history when you open Ferma again; the history stays on this Mac.".into(),
                &[],
            ))
        } else {
            None
        };
        if let Some(b) = card {
            self.banners.say(b.kind(Kind::Info));
            self.notices_sync();
        }
    }

    pub fn has_tab(&self, session: u32) -> bool {
        self.shared.lock().unwrap().tabs.iter().any(|t| t.id == session)
    }

    /// The tabs of this window as the menus show them.
    fn items(&self) -> Vec<super::overview::Item> {
        let s = self.shared.lock().unwrap();
        let now = Instant::now();
        s.tabs
            .iter()
            .map(|t| super::overview::Item {
                session: t.id,
                title: t.title.clone(),
                cwd: t.cwd.clone(),
                status: t.status,
                pid: t.pid,
                hidden: self.ordinary() && !self.window_shown,
                quick: !self.ordinary(),
                pinned: t.pinned,
                asleep: t.asleep,
                // FR-AG-12: what its agent asks or does, before the folder.
                line: crate::tabbar::agent_line(t, now),
                mark: crate::tabbar::tab_mark(
                    t,
                    self.tab_watch.news(t.id),
                    t.attention && t.id != s.active,
                    &self.theme.notice_kinds,
                ),
                // One asleep has only what it was.
                agent: t.agent.filter(|_| !t.asleep),
                model: if t.agent.is_some() && !t.asleep { model_told(t) } else { String::new() },
                context: t.context.filter(|_| t.agent.is_some() && !t.asleep),
                now: crate::tabbar::going_on(t, now),
                branch: t.branch.clone(),
                front: t.id == s.active,
            })
            .collect()
    }

    /// FR-TAB-13: what goes on in hidden windows; the chip changes only with it or the width.
    /// Nothing is done when they are as before: a tab list comes after every title change.
    fn set_background(&mut self, counts: (usize, usize, usize, usize)) {
        // Before fermad has named this window, Open Here would have nowhere to go.
        let counts = if self.window_id == 0 { (0, 0, 0, 0) } else { counts };
        if counts == self.bg_counts {
            return;
        }
        self.bg_counts = counts;
        self.update_chip();
    }

    /// Makes the chip for the counts and the width (ADR-0020: a layer in the bar; no frame).
    fn update_chip(&mut self) {
        // About a character of the bar's font in 7 points: the long text when it takes at most a
        // third of the bar.
        let avail = (f64::from(self.layout.width) / f64::from(self.scale()) / 7.0) as usize;
        let (n, waiting, working, done) = self.bg_counts;
        let chip = draw::Chip::new(n, waiting, working, done, avail);
        if chip != self.chip {
            self.chip = chip;
            self.bar_sync();
        }
    }

    // ---- the tab bar (ADR-0020) ----

    /// The bar as the tabs, the pointer and the window are now: its layers are put in place and
    /// its pictures asked for off the main thread. A hash of what it shows comes first: a frame
    /// of output (most calls) finds it as before and does nothing more, nothing allocated.
    fn bar_sync(&mut self) {
        self.bar_tabs();
        self.bar_progress();
    }

    /// FR-TAB-17: the strips of the tabs whose programs tell how far they are. Apart from the
    /// rest of the bar: a step changes the two layers of one strip and nothing else, and with no
    /// progress anywhere this is a look at the tabs.
    fn bar_progress(&mut self) {
        use super::tabbar::Strip;
        use ferma_proto::Progress;
        if !self.window_shown || !self.visible {
            return;
        }
        let Some(bar) = self.bar.as_mut() else { return };
        let s = self.shared.lock().unwrap();
        if !bar.has_strips() && s.tabs.iter().all(|t| t.progress == Progress::None) {
            return;
        }
        let kinds = &self.theme.notice_kinds;
        let still = objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        bar.set_strips(still, |id| {
            let (share, kind) = match s.tabs.iter().find(|t| t.id == id)?.progress {
                Progress::None => return None,
                Progress::Share(p) => (Some(p), Kind::Progress),
                Progress::Error(p) => (Some(p), Kind::Error),
                Progress::Busy => (None, Kind::Progress),
                Progress::Paused(p) => (Some(p), Kind::Warning),
            };
            Some(Strip { share, color: kinds[kind as usize] })
        });
    }

    fn bar_tabs(&mut self) {
        use std::hash::{Hash, Hasher};
        // A window no one sees asks for no pictures; it catches up when shown (a redraw). The
        // news of its tabs is kept meanwhile: a command that fails then is told when it shows.
        if self.bar.is_none() {
            return;
        }
        if !self.window_shown || !self.visible {
            // Only when the tabs' commands or the active one changed (hashed in place).
            use std::hash::{Hash, Hasher};
            let s = self.shared.lock().unwrap();
            let mut h = std::collections::hash_map::DefaultHasher::new();
            s.active.hash(&mut h);
            for t in &s.tabs {
                (t.id, &t.last).hash(&mut h);
            }
            let key = h.finish();
            if self.watch_seen != Some(key) {
                self.watch_seen = Some(key);
                self.tab_watch.update(&s.tabs, s.active);
            }
            return;
        }
        let scale = f64::from(self.scale());
        let width = f64::from(self.layout.width) / scale;
        let lights = self.ordinary()
            && !self.window.as_ref().is_some_and(|w| w.styleMask().contains(NSWindowStyleMask::FullScreen));
        let shared = std::sync::Arc::clone(&self.shared);
        let s = shared.lock().unwrap();
        // FR-AG-12, FR-TAB-5: the lines under the titles, with their time; a pinned tab has none.
        let now = Instant::now();
        let doing: Vec<String> = s.tabs.iter().map(|t| crate::tabbar::second_line(t, now)).collect();
        // FR-AG-13: the account's limit at the end of the bar.
        let now_unix = unix_now();
        let limit =
            crate::tabbar::limit_mark(&s.limits, s.limits_as_of, now_unix, |t| ferma_pty::when_short(t, now_unix));
        // Its next change by itself, while the window can be seen (a time, a limit that resets); one
        // timer for all tabs.
        let ticks = s.tabs.iter().filter(|t| !t.pinned).filter_map(|t| crate::tabbar::agent_tick(t, now));
        if let Some(after) = ticks.chain(crate::tabbar::limit_tick(&s.limits, now_unix)).min() {
            let due = now + after;
            if self.bar_due.is_none_or(|d| d > due + Duration::from_millis(20)) {
                self.bar_gen = self.bar_gen.wrapping_add(1);
                self.bar_due = Some(due);
                schedule_bar(self.wid, self.bar_gen, after);
            }
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (width.to_bits(), scale.to_bits(), lights, s.active, self.hover_tab, self.bar_hover).hash(&mut h);
        doing.hash(&mut h);
        limit.hash(&mut h);
        // FR-WIN-11: its pin, pressed or not.
        let keep = (!self.ordinary()).then_some(self.config.quick.keep_open);
        keep.hash(&mut h);
        (self.drag_tab, self.drag_at.map(|(x, out)| (x.to_bits(), out)), self.menu_tab).hash(&mut h);
        for t in &s.tabs {
            (t.id, &t.title, t.status as u8, t.exit_code, t.activity, t.attention, t.muted, &t.last).hash(&mut h);
            (t.pinned, t.asleep, t.agent, t.context).hash(&mut h);
            t.running.as_ref().map(|r| &r.0).hash(&mut h);
        }
        self.renaming.as_ref().map(|r| (r.id, &r.text, r.selected, &self.marked)).hash(&mut h);
        self.bell_flash.hash(&mut h);
        self.chip.as_ref().map(|c| (&c.text, c.mark, c.waiting_from)).hash(&mut h);
        let colors = bar_colors(&self.theme);
        for c in [
            colors.bar,
            colors.active,
            colors.hover,
            colors.separator,
            colors.rule,
            colors.accent,
            colors.flash,
            colors.icon,
            colors.pin,
            colors.pin_front,
            colors.pill,
            colors.lift,
        ] {
            c.0.hash(&mut h);
        }
        // The colours of the marks, the name field and the titles too.
        let th = &self.theme;
        for c in th.notice_kinds.iter().chain([&th.selection, &th.bar_text, &th.bar_dim, &th.background]) {
            c.0.hash(&mut h);
        }
        let key = h.finish();
        if self.bar_seen == Some(key) {
            return;
        }
        self.bar_seen = Some(key);
        self.tab_watch.update(&s.tabs, s.active);
        let t = &self.theme;
        let kinds = t.notice_kinds;
        let chip = self.chip.as_ref().map(|c| chip_runs(c, t));
        let chip_w = chip.as_ref().zip(self.bar.as_ref()).map(|(r, b)| b.chip_width(r));
        let level_ink = |lv: crate::tabbar::Level| match lv {
            crate::tabbar::Level::Calm => t.bar_text,
            crate::tabbar::Level::Warn => kinds[Kind::Warning as usize],
            crate::tabbar::Level::Bad => kinds[Kind::Error as usize],
        };
        // A ground of the ink's own colour, faint.
        let tint = |ink: ferma_render::Rgba| ferma_render::Rgba([ink.0[0], ink.0[1], ink.0[2], 0x2c]);
        let limit = limit.map(|(text, lv)| {
            let ink = level_ink(lv);
            (vec![(text, ink)], if lv == crate::tabbar::Level::Calm { colors.pill } else { tint(ink) })
        });
        let limit_w =
            limit.as_ref().zip(self.bar.as_ref()).map(|((r, _), b)| b.pill_width(super::tabbar::Which::Limit, r));
        let active = s.tabs.iter().position(|x| x.id == s.active).unwrap_or(0);
        // FR-TAB-15: pinned tabs by their names; one being renamed has room to type in.
        let pinned: Vec<f64> = s
            .tabs
            .iter()
            .take_while(|t| t.pinned)
            .map(|t| match &self.renaming {
                Some(r) if r.id == t.id => crate::tabbar::PIN_MAX,
                _ => crate::tabbar::pin_width(ferma_render::tabbar::title_width(&bar_title(t)), t.agent.is_some()),
            })
            .collect();
        let pin_count = pinned.len();
        let geo = crate::tabbar::layout(crate::tabbar::Input {
            width,
            lights,
            tabs: s.tabs.len(),
            pinned,
            active,
            chip: chip_w,
            limit: limit_w,
            keep: keep.zip(self.bar.as_ref()).map(|(on, b)| b.keep_width(&colors, on)),
        });
        let px = |v: f64| (v * scale) as f32;
        let close_w = ferma_render::tabbar::TAB_CLOSE_ROOM;
        self.hits = geo
            .tabs
            .iter()
            .filter_map(|&(i, (x0, x1))| {
                let tab = s.tabs.get(i)?;
                Some(TabHit { id: tab.id, index: i, x0: px(x0), x1: px(x1), close_x0: px(x1 - close_w) })
            })
            .collect();
        let dim_number = crate::theme::mix(t.bar_dim, t.bar, 0.6);
        let tab_count = s.tabs.len();
        let mut marks = Vec::with_capacity(geo.tabs.len());
        let views: Vec<super::tabbar::TabView> = geo
            .tabs
            .iter()
            .filter_map(|&(i, _)| {
                let tab = s.tabs.get(i)?;
                let is_active = tab.id == s.active;
                let (mark, mark_color) =
                    crate::tabbar::tab_mark(tab, self.tab_watch.news(tab.id), tab.attention && !is_active, &kinds);
                marks.push(mark);
                let edit = self.renaming.as_ref().filter(|r| r.id == tab.id).map(|r| ferma_render::tabbar::EditSpec {
                    text: r.shown(&self.marked),
                    selected: r.selected && self.marked.is_empty(),
                    ground: t.background,
                    border: kinds[Kind::Progress as usize],
                    selection: t.selection,
                });
                Some(super::tabbar::TabView {
                    id: tab.id,
                    index: i,
                    active: is_active,
                    flash: self.bell_flash.contains(&tab.id),
                    hover: self.hover_tab == Some(tab.id) || self.menu_tab == Some(tab.id),
                    pinned: i < pin_count,
                    spec: ferma_render::tabbar::TabSpec {
                        mark,
                        mark_color,
                        agent: tab.agent.map(|a| crate::tabbar::agent_sign(a, t)),
                        title: bar_title(tab),
                        title_color: if is_active || tab.activity { t.bar_text } else { t.bar_dim },
                        doing: doing.get(i).cloned().unwrap_or_default(),
                        doing_color: t.bar_dim,
                        // Cmd+1…8 go to those tabs, Cmd+9 to the last one.
                        number: if i < pin_count {
                            None
                        } else if i < 8 {
                            Some(i + 1)
                        } else {
                            (i + 1 == tab_count).then_some(9)
                        },
                        number_color: dim_number,
                        // FR-AG-13: how full its agent's context is, from 70% on, in place of the number.
                        meter: crate::tabbar::context_meter(tab).map(|(text, lv)| {
                            let ink = level_ink(lv);
                            (text, ink, tint(ink))
                        }),
                        strong: is_active,
                        close_room: is_active || i < pin_count,
                        pinned: i < pin_count,
                        edit,
                        width: 0.0,
                        height: crate::tabbar::BAR,
                        scale,
                    },
                })
            })
            .collect();
        drop(s);
        self.tab_marks = marks;
        // Only the tests look at it: no copy of the titles in a real build.
        #[cfg(feature = "appkit-tests")]
        {
            self.bar_titles = views.iter().map(|v| v.spec.title.clone()).collect();
            self.bar_agents = views.iter().map(|v| v.spec.agent.as_ref().map(|a| a.0)).collect();
            self.bar_doing = views.iter().map(|v| v.spec.doing.clone()).collect();
            self.bar_meters =
                views.iter().map(|v| v.spec.meter.as_ref().map_or_else(String::new, |m| m.0.clone())).collect();
            self.bar_limit = limit.as_ref().map(|(runs, _)| runs.iter().map(|r| r.0.as_str()).collect());
        }
        let drag = self.drag_tab.zip(self.drag_at).map(|(id, (x, out))| (id, x, out));
        let reduce_motion = objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        let state = super::tabbar::State {
            geo: &geo,
            tabs: views,
            colors,
            scale,
            width,
            chip,
            limit,
            keep,
            hover: self.bar_hover,
            drag,
            reduce_motion,
        };
        let wid = self.wid;
        if let Some(bar) = self.bar.as_mut() {
            bar.sync(&state, &mut |jobs| super::tabbar::submit(wid, jobs));
        }
        self.bar_geo = geo;
        // The tabs moved under a pointer that stands still (a tab closed, another slid in): what
        // is under it now is lit, its close button shown, as a move of the mouse would.
        if self.focused && self.drag_tab.is_none() {
            let under = self.pointer_px().filter(|&(_, y)| y >= 0.0 && y < self.layout.bar_h).map(|(x, _)| {
                let part = self.bar_part(x);
                let id = match part {
                    super::tabbar::Part::Tab(i) | super::tabbar::Part::Close(i) => {
                        self.hits.iter().find(|h| h.index == i).map(|h| h.id)
                    }
                    _ => None,
                };
                (id, part)
            });
            let (id, part) = under.map_or((None, None), |(id, p)| (id, Some(p)));
            if (id, part) != (self.hover_tab, self.bar_hover) {
                self.hover_tab = id;
                self.bar_hover = part;
                self.bar_sync();
            }
        }
    }

    /// Pictures of the bar came back from their thread.
    pub(crate) fn bar_drawn(&mut self, done: Vec<super::tabbar::Drawn>) {
        let relayout = self.bar.as_mut().is_some_and(|b| b.drawn(done));
        if relayout {
            // The chip's real width: the tabs make room for it.
            self.bar_seen = None;
            self.bar_sync();
        }
        self.write_snapshot();
    }

    /// ADR-0020: a pressed tab dragged to `x` (pixels): past a slop of 4 points it is lifted
    /// and follows the pointer, the others making room (FR-TAB-7: fermad moves it in the
    /// list); out of the window a copy of it follows the pointer and the tab pales in the bar.
    fn tab_drag(&mut self, e: &NSEvent, x: f32) {
        let Some(id) = self.drag_tab else { return };
        // The window's only tab has nowhere to go: it stays where it is (the owner); one lifted
        // when the other tab went settles. The quick terminal hides without its last tab.
        if self.tab_count() <= 1 && self.ordinary() {
            if self.dragging {
                self.drag_end();
            }
            return;
        }
        let s = self.scale();
        let y = self.pointer.map_or(0.0, |p| p.1);
        if !self.dragging {
            if (x - self.drag_press.0).abs() < 4.0 * s && (y - self.drag_press.1).abs() < 4.0 * s {
                return;
            }
            self.dragging = true;
        }
        let Some(w) = self.window.clone() else { return };
        let at = w.convertPointToScreen(e.locationInWindow());
        let outside = !objc2_foundation::NSPointInRect(at, w.frame());
        let width = self
            .bar_geo
            .tabs
            .iter()
            .find(|t| self.hits.iter().any(|h| h.id == id && h.index == t.0))
            .map_or(crate::tabbar::TAB_MIN, |t| t.1.1 - t.1.0);
        // FR-TAB-15: a pinned tab moves among the pinned ones, another among the others.
        let pins = self.shared.lock().unwrap().tabs.iter().take_while(|t| t.pinned).count();
        let mine = self.tab(id).is_some_and(|t| t.pinned);
        let part: Vec<(usize, crate::tabbar::Span)> =
            self.bar_geo.tabs.iter().copied().filter(|t| (t.0 < pins) == mine).collect();
        let (lo, hi) = match (part.first(), part.last()) {
            (Some(a), Some(b)) => (a.1.0, (b.1.1 - width).max(a.1.0)),
            _ => (0.0, 0.0),
        };
        let left = (f64::from(x) / f64::from(s) - self.drag_grab).clamp(lo, hi);
        self.drag_at = Some((left, outside));
        if outside {
            self.ghost_show(id, at, width);
        } else {
            self.ghost_hide();
            // Its place: as many shown tabs before it as have their middle left of its middle. Held
            // at an end its middle meets that of the tab there: it goes past it (first or last).
            let mid = left + width / 2.0;
            let first = part.first().map_or(0, |t| t.0);
            let now = self.shared.lock().unwrap().tabs.iter().position(|t| t.id == id).map(|i| i as u32);
            let here = now.unwrap_or(0) as usize;
            let before = part
                .iter()
                .filter(|t| self.hits.iter().any(|h| h.index == t.0 && h.id != id))
                .filter(|t| {
                    let m = (t.1.0 + t.1.1) / 2.0;
                    if t.0 < here { m < mid } else { m <= mid }
                })
                .count();
            let target = (first + before) as u32;
            if now.is_some_and(|n| n != target) && self.drag_sent != Some(target) {
                self.drag_sent = Some(target);
                self.send(&Msg::TabMove { session: id, index: target });
            }
        }
        self.bar_sync();
    }

    /// The drag is over (the release, in the window or out of it): the tab settles in its place,
    /// the copy goes.
    fn drag_end(&mut self) {
        self.dragging = false;
        self.drag_at = None;
        self.drag_sent = None;
        self.ghost_hide();
        self.bar_sync();
    }

    /// The copy of tab `id` that follows the pointer out of the window (`at`: screen points),
    /// in a window of its own: no frame, no shadow of AppKit's taken from the terminal.
    fn ghost_show(&mut self, id: u32, at: NSPoint, width: f64) {
        // The tab ended meanwhile: nothing to carry.
        let Some((picture, _)) = self.bar.as_ref().and_then(|b| b.drag_picture(id)) else {
            self.ghost_hide();
            return;
        };
        let bar = crate::tabbar::BAR;
        let ground = self.theme.background;
        let scale = f64::from(self.scale());
        if self.ghost.is_none() {
            let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, bar));
            // SAFETY: the standard initializer; the window is kept in `self.ghost`.
            let w = unsafe {
                let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                    self.mtm.alloc::<NSWindow>(),
                    rect,
                    NSWindowStyleMask::Borderless,
                    NSBackingStoreType::Buffered,
                    false,
                );
                w.setReleasedWhenClosed(false);
                w
            };
            w.setOpaque(false);
            w.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
            w.setHasShadow(true);
            w.setIgnoresMouseEvents(true);
            w.setLevel(objc2_app_kit::NSFloatingWindowLevel);
            let view = NSView::initWithFrame(self.mtm.alloc::<NSView>(), rect);
            let layer = objc2_quartz_core::CALayer::new();
            layer.setCornerRadius(7.0);
            layer.setMasksToBounds(true);
            view.setLayer(Some(&layer));
            view.setWantsLayer(true);
            w.setContentView(Some(&view));
            self.ghost = Some((w, layer));
        }
        let Some((w, layer)) = &self.ghost else { return };
        let f = |v: u8| f64::from(v) / 255.0;
        let c = objc2_core_graphics::CGColor::new_srgb(f(ground.0[0]), f(ground.0[1]), f(ground.0[2]), 0.96);
        with_no_animation(|| {
            layer.setBackgroundColor(Some(&c));
            // SAFETY: the contents object of the tab's own layer (a CGImage).
            unsafe { layer.setContents(Some(&picture)) };
            layer.setContentsScale(scale);
            // SAFETY: a constant of Core Animation.
            layer.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityCenter });
        });
        let origin = NSPoint::new(at.x - self.drag_grab, at.y - bar / 2.0);
        w.setFrame_display(NSRect::new(origin, NSSize::new(width, bar)), true);
        if !w.isVisible() {
            w.orderFront(None);
        }
    }

    fn ghost_hide(&self) {
        if let Some((w, layer)) = &self.ghost
            && w.isVisible()
        {
            w.orderOut(None);
            // Its picture let go until the next drag.
            // SAFETY: no contents is allowed.
            with_no_animation(|| unsafe { layer.setContents(None) });
        }
    }

    /// Where the pointer is now, in pixels of the view: where the last event of the mouse in
    /// this window was (a key window hears every move; None once it left the view).
    fn pointer_px(&self) -> Option<(f32, f32)> {
        self.pointer
    }

    /// ADR-0020: a press of `e` is on the tab bar (the view takes the first click there, as a
    /// title bar does: a window in the back is clicked and dragged at once).
    pub fn in_bar(&self, e: &NSEvent) -> bool {
        self.point_px(e).1 < self.layout.bar_h
    }

    /// The pointer left the window: nothing of the bar stays lit under it.
    pub fn mouse_left(&mut self) {
        self.pointer = None;
        if self.hover_tab.take().is_some() | self.bar_hover.take().is_some() {
            self.bar_sync();
        }
    }

    /// For the tests: the centres of the bar's buttons, in pixels.
    fn bar_buttons(&self) -> Vec<(&'static str, f32, f32)> {
        let s = self.scale();
        let g = &self.bar_geo;
        let y = self.layout.bar_h / 2.0;
        let mid = |sp: crate::tabbar::Span| ((sp.0 + sp.1) / 2.0) as f32 * s;
        let mut out = vec![("plus", mid(g.plus), y), ("menu", mid(g.menu), y)];
        if let Some(sp) = g.sessions {
            out.push(("sessions", mid(sp), y));
        }
        if let Some((sp, _)) = g.overflow {
            out.push(("overflow", mid(sp), y));
        }
        if let Some(sp) = g.chip {
            out.push(("chip", mid(sp), y));
        }
        if let Some((sp, _)) = g.keep {
            out.push(("keep", mid(sp), y));
        }
        if let Some(sp) = g.limit.filter(|_| self.bar_limit.is_some()) {
            out.push(("limit", mid(sp), y));
        }
        let empty = (g.menu.1 + crate::tabbar::DRAG_MIN / 2.0) as f32 * s;
        if g.is_empty_at(f64::from(empty / s)) {
            out.push(("empty", empty, y));
        }
        out
    }

    /// For the tests: the window's close button as AppKit has it, in pixels from the view's
    /// top left.
    fn lights_frame(&self) -> Option<(f32, f32, f32, f32)> {
        let w = self.window.as_ref()?;
        let b = w.standardWindowButton(NSWindowButton::CloseButton)?;
        if b.isHidden() {
            return None;
        }
        let view = self.view.as_ref()?;
        let r = view.convertRect_fromView(b.bounds(), Some(&b));
        let s = self.scale();
        let y = if view.isFlipped() { r.origin.y } else { view.bounds().size.height - r.origin.y - r.size.height };
        Some((r.origin.x as f32 * s, y as f32 * s, r.size.width as f32 * s, r.size.height as f32 * s))
    }

    /// ADR-0020: the window buttons in the middle of the bar's height, from its left edge (not
    /// in full screen, where AppKit keeps them in a bar of its own). AppKit lays the title
    /// bar out again on a resize or a new title: this follows each.
    fn place_window_buttons(&self) {
        let Some(w) = &self.window else { return };
        if w.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return;
        }
        let buttons = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton];
        let Some(close) = w.standardWindowButton(buttons[0]) else { return };
        // SAFETY: the views AppKit holds the buttons in, read on the main thread while the
        // window lives.
        let (title_bar, container) = unsafe { (close.superview(), close.superview().and_then(|v| v.superview())) };
        let Some(container) = container else { return };
        let bar = crate::tabbar::BAR;
        let mut r = container.frame();
        r.size.height = bar;
        r.origin.y = w.frame().size.height - bar;
        container.setFrame(r);
        if let Some(title_bar) = title_bar {
            let mut t = title_bar.frame();
            t.size.height = bar;
            t.origin.y = 0.0;
            title_bar.setFrame(t);
        }
        for (i, kind) in buttons.into_iter().enumerate() {
            if let Some(b) = w.standardWindowButton(kind) {
                let f = b.frame();
                b.setFrameOrigin(NSPoint::new(13.0 + 20.0 * i as f64, ((bar - f.size.height) / 2.0).round()));
            }
        }
    }

    // ---- the command palette (FR-WIN-7) ----

    /// Cmd+/ (commands) and Cmd+P (tabs): opens the palette, switches it to the other list,
    /// or closes it. The tabs of every window are gathered outside this window's borrow.
    pub fn palette_toggle(&mut self, mode: crate::palette::Mode) {
        if let Some(p) = self.palette.as_mut() {
            if p.model.mode == mode {
                self.palette_close();
            } else {
                // The commands back from the folders' step (review: they were lost).
                if p.model.mode == crate::palette::Mode::Folders {
                    p.model.go_back();
                }
                // The tab rows again, the way this list shows them.
                let tabs = p.model.tabs().to_vec();
                p.model = crate::palette::Palette::new(mode, p.model.commands.clone(), super::palette::recent());
                p.model.set_tabs(&tabs);
                self.overview_restart();
                self.palette_draw();
                self.palette_say(true);
            }
            return;
        }
        timing::mark("palette_request");
        // Open now, with this window's tabs: keys typed right after Cmd+/ go into the field,
        // never to the program. The other windows' tabs come a moment later (they are not
        // to be borrowed from inside this window's call).
        let own = self.items();
        self.palette_open(mode, own);
        let wid = self.wid;
        later_global(move |apps| {
            let tabs = Self::items_of_all(apps, wid);
            if let Some(a) = apps.get_mut(wid).and_then(Option::as_mut) {
                a.palette_tabs(tabs);
                // FR-TAB-12: the list is there first, what the tabs use comes into it.
                a.overview_restart();
            }
        });
    }

    /// The tabs of every window, for a list in window `wid`: only its own tab is the one in front.
    fn items_of_all(apps: &[Option<App>], wid: usize) -> Vec<super::overview::Item> {
        apps.iter()
            .flatten()
            .filter(|a| a.connected || a.reconnecting)
            .flat_map(|a| {
                a.items().into_iter().map(move |i| super::overview::Item { front: i.front && a.wid == wid, ..i })
            })
            .collect()
    }

    fn palette_items(mut tabs: Vec<super::overview::Item>) -> Vec<crate::palette::TabItem> {
        // The palette puts those that wait first and keeps their order: agents that ask lead.
        tabs.sort_by_key(|t| t.status != Status::Asking);
        tabs.into_iter()
            .map(|t| crate::palette::TabItem {
                session: t.session,
                status: t.word().to_string(),
                asks: if t.asleep { String::new() } else { t.line.clone() },
                title: t.title,
                folder: super::overview::folder(&t.cwd),
                waiting: t.status.waits(),
                pinned: t.pinned,
                usage: None,
                background: t.hidden,
                quick: t.quick,
                cwd: t.cwd,
                mark: t.mark,
                agent: t.agent,
                model: t.model,
                context: t.context,
                now: t.now,
                branch: t.branch,
                here: t.front,
            })
            .collect()
    }

    /// FR-WIN-7: New Tab in Folder…: the folders of the open tabs (every window's, as the
    /// palette has them), the recent ones, home and Choose in Finder….
    fn folders_open(&mut self) {
        let home = std::env::var("HOME").unwrap_or_default();
        let Some(p) = self.palette.as_mut() else { return };
        // At once: home and Choose in Finder…. The folders of the tabs (every window's) and the
        // recent ones come from a thread: one named by a program (OSC 7) may be on a disk that
        // does not answer, and only a look tells (FR-TAB-14).
        p.model.open_folders(crate::palette::folder_commands(&[], &[], &[&home]));
        self.folders_gen += 1;
        let generation = self.folders_gen;
        self.palette_draw();
        self.palette_say(true);
        let wid = self.wid;
        later_global(move |apps| {
            let items: Vec<super::overview::Item> =
                apps.iter().flatten().filter(|a| a.connected || a.reconnecting).flat_map(|a| a.items()).collect();
            let tabs = Self::palette_items(items);
            let recent = super::palette::recent_folders();
            let _ = std::thread::Builder::new().name("ferma-folders".into()).spawn(move || {
                // Only folders on this Mac's disks; each folder looked at once.
                let stop = ferma_pty::not_local();
                // A folder a process reports has its links resolved (/var → /private/var); a home
                // on a network disk is not looked at.
                let real = ferma_pty::resolve(std::path::Path::new(&home), &stop)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let mut seen: Vec<(String, bool)> = Vec::new();
                let mut local = |p: &str| match seen.iter().find(|(s, _)| s == p) {
                    Some(&(_, ok)) => ok,
                    None => {
                        let ok = ferma_pty::resolve(std::path::Path::new(p), &stop).is_some();
                        seen.push((p.to_string(), ok));
                        ok
                    }
                };
                let tabs: Vec<crate::palette::TabItem> = tabs.into_iter().filter(|t| local(&t.cwd)).collect();
                let recent: Vec<String> = recent.into_iter().filter(|r| local(r)).collect();
                let list = crate::palette::folder_commands(&tabs, &recent, &[&home, &real]);
                dispatch2::DispatchQueue::main()
                    .exec_async(move || later_window(wid, move |a| a.folders_found(generation, list)));
            });
        });
    }

    fn folders_found(&mut self, generation: u64, list: Vec<crate::palette::Command>) {
        if self.folders_gen != generation {
            return;
        }
        let Some(p) = self.palette.as_mut() else { return };
        if p.model.mode != crate::palette::Mode::Folders {
            return;
        }
        let was = p.model.selected().map(|c| c.act.clone());
        p.model.set_folders(list);
        let now = p.model.selected().map(|c| c.act.clone());
        self.palette_draw();
        // VoiceOver heard home chosen; a folder of a tab is chosen now.
        if now != was {
            self.palette_say(false);
        }
    }

    /// A tab, a window or Claude Code in `path`; fermad looks at the folder (FR-TAB-14) and
    /// says when it is gone.
    pub(crate) fn open_in_folder(&mut self, path: String, how: crate::palette::Open) {
        // First among the recent ones when it is there already; a new one waits for its tab.
        super::palette::folder_seen(&path, true);
        let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
        let mut argv = ferma_proto::ListBuf::default();
        match how {
            crate::palette::Open::Window => return open_window_in(path),
            crate::palette::Open::Agent => argv.push_str(&agent_program()),
            crate::palette::Open::Tab => {}
        }
        self.send(&Msg::TabNewWith { cols, rows, cwd: &path, argv: argv.as_list() });
    }

    /// FR-HIS-7: Save History to File…: a file picked on a save sheet of the window; fermad
    /// writes the history of the tab then (the one in front as the sheet opened, or the one
    /// whose menu asked, FR-TAB-16).
    fn save_history(&mut self, session: u32) {
        let Some(window) = self.window.clone() else { return };
        let Some(title) = self.tab(session).map(|t| t.title) else { return };
        // A name a file can have: no "/" or ":", not too long.
        let name: String =
            title.chars().map(|c| if matches!(c, '/' | ':') || c.is_control() { '-' } else { c }).take(80).collect();
        let name = format!("{} history.txt", if name.trim().is_empty() { "Ferma" } else { name.trim() });
        let panel = objc2_app_kit::NSSavePanel::savePanel(self.mtm);
        panel.setNameFieldStringValue(&NSString::from_str(&name));
        panel.setCanCreateDirectories(true);
        panel.setPrompt(Some(&NSString::from_str("Save")));
        // The window's scenarios save into their own folder, never into the user's.
        #[cfg(feature = "appkit-tests")]
        if let Ok(dir) = std::env::var("FERMA_TEST_SAVE_DIR") {
            panel.setDirectoryURL(Some(&objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&dir))));
        }
        let wid = self.wid;
        let picked = panel.clone();
        let done = block2::RcBlock::new(move |response: isize| {
            if response != objc2_app_kit::NSModalResponseOK {
                return;
            }
            let path = picked.URL().and_then(|u| u.path()).map(|p| p.to_string());
            #[cfg(feature = "appkit-tests")]
            let path = path.filter(|p| super::testing::in_save_dir(p));
            if let Some(path) = path {
                later_window(wid, move |a| a.send(&Msg::SaveHistory { session, path: &path }));
            }
        });
        // A sheet, not a modal loop: this runs inside the app's borrow.
        panel.beginSheetModalForWindow_completionHandler(&window, &done);
    }

    /// FR-HIS-7: what fermad says of a save.
    fn history_saved(&mut self, lines: u64, lost: u32, path: &str, error: &str) {
        let home = std::env::var("HOME").unwrap_or_default();
        let shown = crate::palette::tilde(path, &[&home]);
        if !error.is_empty() {
            // The reason in the title's room, the path after it (a long one would fill the title).
            self.banners.say(Banner::text(format!("History not saved: {error} — {shown}")).kind(Kind::Error));
        } else {
            let lines = if lines == 1 { "1 line".to_string() } else { format!("{lines} lines") };
            let lost = match lost {
                0 => String::new(),
                1 => "; 1 block could not be read".into(),
                n => format!("; {n} blocks could not be read"),
            };
            self.banners.say(Banner::text(format!("History saved: {lines} to {shown}{lost}")).kind(Kind::Done));
        }
        self.notices_sync();
    }

    /// Choose in Finder…: a folder picked on a sheet of the window, then as Enter said.
    fn choose_folder(&mut self, how: crate::palette::Open) {
        let Some(window) = self.window.clone() else { return };
        let panel = objc2_app_kit::NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseFiles(false);
        panel.setCanChooseDirectories(true);
        panel.setAllowsMultipleSelection(false);
        panel.setPrompt(Some(&NSString::from_str(match how {
            crate::palette::Open::Tab => "Open Tab",
            crate::palette::Open::Window => "Open Window",
            crate::palette::Open::Agent => "Open Claude Code",
        })));
        let wid = self.wid;
        let picked = panel.clone();
        let done = block2::RcBlock::new(move |response: isize| {
            if response != objc2_app_kit::NSModalResponseOK {
                return;
            }
            let path = picked.URL().and_then(|u| u.path()).map(|p| p.to_string());
            if let Some(path) = path {
                later_window(wid, move |a| a.open_in_folder(path, how));
            }
        });
        // A sheet, not a modal loop: this runs inside the app's borrow.
        panel.beginSheetModalForWindow_completionHandler(&window, &done);
    }

    /// FR-TAB-12: Go to Tab… chosen among the commands: the list of tabs in their place.
    fn palette_to_tabs(&mut self) {
        let Some(p) = self.palette.as_mut() else { return };
        p.model.open_tabs();
        self.overview_restart();
        self.palette_draw();
        self.palette_say(true);
    }

    /// The list of tabs is open in this window, and sampling `generation` is its chain.
    fn overview_live(&self, generation: u64) -> bool {
        self.overview_gen == generation
            && self.palette.as_ref().is_some_and(|p| p.model.mode == crate::palette::Mode::Tabs)
    }

    /// A new chain of samples of what the tabs' processes use, the one before ends: now, soon after
    /// (CPU is told by two) and every 2 s, while the list of tabs is open and the window seen.
    fn overview_restart(&mut self) {
        self.overview_gen += 1;
        // CPU over the last interval, not over the time the window was not seen.
        self.overview_prev.clear();
        if self.palette.as_ref().is_some_and(|p| p.model.mode == crate::palette::Mode::Tabs)
            && self.visible
            && self.window_shown
        {
            self.overview_tick(self.overview_gen);
        }
    }

    /// The sessions of every window (gathered outside this window's borrow), sampled on a
    /// thread of their own; the answer comes to `overview_sampled`.
    fn overview_tick(&mut self, generation: u64) {
        let wid = self.wid;
        later_global(move |apps| {
            let items = Self::items_of_all(apps, wid);
            let Some(a) = apps.get_mut(wid).and_then(Option::as_mut) else { return };
            if !a.overview_live(generation) {
                return;
            }
            // An ended session's pid may be another process's by now.
            let pids: Vec<i32> = items.iter().map(|i| if i.status == Status::Exited { 0 } else { i.pid }).collect();
            let spawned = std::thread::Builder::new().name("ferma-overview".into()).spawn(move || {
                let usage = ferma_pty::tree_usage(&pids);
                let at = Instant::now();
                dispatch2::DispatchQueue::main()
                    .exec_async(move || later_window(wid, move |a| a.overview_sampled(generation, items, usage, at)));
            });
            if spawned.is_err() {
                a.overview_gen += 1;
            }
        });
    }

    /// The rows of the list with what each tab's processes use: `usage` in the order of
    /// `items`; `prev`, the time they had used at the last sample, by session.
    fn with_usage(
        items: Vec<super::overview::Item>,
        usage: &[ferma_pty::TreeUsage],
        prev: &HashMap<u32, (u64, Instant)>,
        at: Instant,
    ) -> (Vec<crate::palette::TabItem>, HashMap<u32, (u64, Instant)>) {
        let mut next = HashMap::with_capacity(items.len());
        // By session: the rows are sorted (tabs that ask first), the numbers are not.
        let of: HashMap<u32, &ferma_pty::TreeUsage> = items.iter().map(|i| i.session).zip(usage).collect();
        let mut list = Self::palette_items(items);
        // A process read between its parent and its reaping can make one interval look larger
        // than the machine; no tree uses more than every core.
        let cores = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
        for t in &mut list {
            let id = &t.session;
            let Some(u) = of.get(id).filter(|u| u.procs > 0) else { continue };
            let cpu = prev.get(id).and_then(|&(ns, when)| {
                let wall = at.checked_duration_since(when)?.as_nanos() as f64;
                (wall > 0.0).then(|| (u.cpu_ns.saturating_sub(ns) as f64 / wall).min(cores))
            });
            next.insert(*id, (u.cpu_ns, at));
            t.usage = Some(crate::palette::Usage { cpu, bytes: u.footprint });
        }
        (list, next)
    }

    fn overview_sampled(
        &mut self,
        generation: u64,
        items: Vec<super::overview::Item>,
        usage: Vec<ferma_pty::TreeUsage>,
        at: Instant,
    ) {
        if !self.overview_live(generation) {
            return;
        }
        self.overview_samples += 1;
        let (list, prev) = Self::with_usage(items, &usage, &self.overview_prev, at);
        // Only tabs asleep have nothing to tell twice.
        let first = self.overview_prev.is_empty() && !prev.is_empty();
        let next = if first { OVERVIEW_SECOND } else { OVERVIEW_EVERY };
        self.overview_prev = prev;
        let Some(p) = self.palette.as_mut() else { return };
        let was = p.model.selected().map(|c| c.act.clone());
        p.model.renew_tabs(&list);
        let now = p.model.selected().map(|c| c.act.clone());
        self.palette_draw();
        // The chosen session ended: VoiceOver says which is chosen now.
        if now != was {
            self.palette_say(false);
        }
        let wid = self.wid;
        if let Ok(t) = dispatch2::DispatchTime::try_from(next) {
            let _ = dispatch2::DispatchQueue::main().after(t, move || {
                later_window(wid, move |a| {
                    // A window covered or hidden stops; seen again, it starts a new chain.
                    if a.overview_live(generation) && a.visible && a.window_shown {
                        a.overview_tick(generation);
                    }
                })
            });
        }
    }

    /// FR-AG-13: the account's limits in a line, for the list of tabs; empty when none is told.
    fn limits_told(&self) -> String {
        let (limits, as_of) = {
            let s = self.shared.lock().unwrap();
            (s.limits, s.limits_as_of)
        };
        limit_texts(&limits, as_of).into_iter().map(|(t, _)| t).collect::<Vec<_>>().join(" · ")
    }

    /// FERMA_DEBUG and the tests: the rows of the list of tabs, while it is open.
    pub fn overview_seen(&self) -> Option<Vec<String>> {
        self.palette.as_ref().filter(|p| p.model.mode == crate::palette::Mode::Tabs)?;
        self.palette_lines()
    }

    /// The open palette's rows as "name | detail | right", those of the list of tabs as
    /// `TabItem::told`.
    pub fn palette_lines(&self) -> Option<Vec<String>> {
        let p = self.palette.as_ref()?;
        Some(
            p.model
                .rows
                .iter()
                .filter_map(|r| match r {
                    crate::palette::Row::Item { index, .. } => {
                        let c = &p.model.commands[*index];
                        Some(match &c.tab {
                            Some(t) => t.told(),
                            None => format!("{} | {} | {}", c.name, c.detail, c.shortcut),
                        })
                    }
                    crate::palette::Row::Header(_) => None,
                })
                .collect(),
        )
    }

    /// The tabs of every window, into the open palette.
    fn palette_tabs(&mut self, tabs: Vec<super::overview::Item>) {
        let Some(p) = self.palette.as_mut() else { return };
        let was = p.model.selected().map(|c| c.act.clone());
        p.model.set_tabs(&Self::palette_items(tabs));
        let now = p.model.selected().map(|c| c.act.clone());
        self.palette_draw();
        // A tab of another window chosen now: VoiceOver says which, before Enter runs it.
        if now != was {
            self.palette_say(false);
        }
    }

    fn palette_open(&mut self, mode: crate::palette::Mode, tabs: Vec<super::overview::Item>) {
        if self.palette.is_some() || !self.window_shown {
            return;
        }
        let Some(layer) = self.layer.clone() else { return };
        let others = self.tab_count().saturating_sub(1);
        let (folder, title, muted, ended, pinned, resumable) = {
            let s = self.shared.lock().unwrap();
            let t = s.tabs.iter().find(|t| t.id == s.active);
            (
                t.map(|t| t.cwd.clone()).unwrap_or_default(),
                t.map(|t| t.title.clone()).unwrap_or_default(),
                t.is_some_and(|t| t.muted),
                t.is_some_and(|t| t.status == Status::Exited || t.asleep),
                t.is_some_and(|t| t.pinned),
                t.is_some_and(|t| t.resumable),
            )
        };
        let editor = crate::links::editor_name(&self.config.editor);
        let ctx = crate::palette::Context {
            keys: &self.config.keys,
            folder: if folder.is_empty() { String::new() } else { super::overview::folder(&folder) },
            title,
            muted,
            pinned,
            ended,
            resumable,
            others,
            editor,
            home: self.home(),
            tabs: Self::palette_items(tabs),
        };
        let mut model = crate::palette::Palette::new(mode, crate::palette::commands(&ctx), super::palette::recent());
        model.set_tabs(&ctx.tabs);
        let parent: Retained<objc2_quartz_core::CALayer> = Retained::into_super(layer);
        self.marked.clear();
        self.palette = Some(super::palette::Shown::new(model, &parent));
        self.palette_draw();
        self.palette_say(true);
    }

    /// VoiceOver: the chosen row (and, on opening, what the palette is).
    fn palette_say(&self, opened: bool) {
        let Some(p) = self.palette.as_ref() else { return };
        let row = p
            .model
            .selected()
            .map(|c| {
                if let Some(t) = &c.tab {
                    let here = if t.here { ", this tab" } else { "" };
                    let context = t.context.map(|c| format!(", context {c}%")).unwrap_or_default();
                    format!("{}{here}, {}{context}", c.name, c.detail)
                } else if c.detail.ends_with("in background") {
                    // FR-TAB-10: Enter moves it here rather than switching to it.
                    format!("{}, in background {}", c.name, c.shortcut)
                } else {
                    format!("{} {}", c.name, c.shortcut)
                }
            })
            .unwrap_or_default();
        let hint = crate::palette::commands_hint(&self.config.keys);
        let tabs = if hint.is_empty() { "Go to tab".to_string() } else { format!("Go to tab, {hint} for commands") };
        let what = match p.model.mode {
            crate::palette::Mode::Tabs => tabs.as_str(),
            crate::palette::Mode::Folders => {
                "New tab in folder, Option Return for a window, Command Return for Claude Code"
            }
            crate::palette::Mode::Commands => "Commands",
        };
        let said = if opened { format!("{what}, {row}") } else { row };
        super::palette::announce(said.trim());
    }

    pub fn palette_close(&mut self) {
        if self.palette.take().is_some() {
            // What an input method was composing goes with the field, not into the terminal.
            if !self.marked.is_empty()
                && let Some(ctx) = self.view.as_ref().and_then(|v| v.inputContext())
            {
                ctx.discardMarkedText();
            }
            self.marked.clear();
            self.palette_wheel = 0.0;
            self.write_snapshot();
        }
    }

    /// A new picture of the palette, drawn off the main thread; the terminal draws nothing.
    fn palette_draw(&mut self) {
        let Some(place) = self.notice_place() else { return };
        let bar = f64::from(self.layout.bar_h) / place.scale;
        let t = &self.theme;
        let (card, text, dim, accent, selection, dark) = (
            t.notice_card,
            t.notice_title,
            t.notice_text,
            t.notice_kinds[draw::Kind::Progress as usize],
            t.selection,
            t.dark,
        );
        // FR-AG-13: before the palette is borrowed.
        let limits_told = self.limits_told();
        let Some(p) = self.palette.as_mut() else { return };
        // As many rows as fit between the bar and the window's bottom, under the field and the
        // footer (and the names of the columns).
        use ferma_render::palette::{COLUMNS_H, ROW_H, TAB_H};
        let (row_h, names_h) = match p.model.mode {
            crate::palette::Mode::Tabs => (TAB_H, COLUMNS_H),
            _ => (ROW_H, 0.0),
        };
        let room = place.height - bar - 2.0 * super::palette::GAP - 80.0 - 40.0 - names_h;
        p.model.set_visible((room / row_h).max(0.0) as usize);
        let m = &p.model;
        let width = super::palette::width(m.mode, place.width);
        let rows: Vec<ferma_render::palette::PaletteRow> = m
            .shown()
            .map(|i| match &m.rows[i] {
                crate::palette::Row::Header(g) => ferma_render::palette::PaletteRow {
                    header: true,
                    name: g.title().to_string(),
                    lit: None,
                    detail: String::new(),
                    shortcut: String::new(),
                    selected: false,
                    tab: None,
                },
                crate::palette::Row::Item { index, matched } => {
                    let c = &m.commands[*index];
                    ferma_render::palette::PaletteRow {
                        header: false,
                        name: c.name.clone(),
                        lit: *matched,
                        detail: c.detail.clone(),
                        shortcut: c.shortcut.clone(),
                        selected: i == m.sel,
                        tab: c.tab.as_deref().map(|item| Box::new(tab_row(item, i == m.sel, t))),
                    }
                }
            })
            .collect();
        let found = m.rows.iter().filter(|r| matches!(r, crate::palette::Row::Item { .. })).count();
        use crate::palette::Mode;
        // FR-WIN-7: Cmd+P's footer names the way to the commands as [keys] has it now.
        let commands_key = crate::palette::commands_hint(&self.config.keys);
        let spec = ferma_render::palette::PaletteSpec {
            query: m.query.clone(),
            marked: p.marked.clone(),
            placeholder: match m.mode {
                Mode::Tabs => "Go to tab…",
                Mode::Folders => "Find a folder…",
                Mode::Commands => "Type a command or a tab…",
            }
            .into(),
            rows,
            nothing: format!("Nothing matches “{}”", m.query.trim()),
            footer_left: m.footer(&commands_key),
            footer_right: match (m.mode, found) {
                (Mode::Tabs, n) => {
                    let s = if n == 1 { "1 tab".to_string() } else { format!("{n} tabs") };
                    // FR-AG-13: the account's limits, as its agents told them, where there is room.
                    match limits_told.as_str() {
                        l if !l.is_empty() && width >= LIMITS_MIN_WIDTH => format!("{l}   ·   {s}"),
                        _ => s,
                    }
                }
                (Mode::Folders, 1) => "1 folder".into(),
                (Mode::Folders, n) => format!("{n} folders"),
                (Mode::Commands, 1) => "1 result".into(),
                (Mode::Commands, n) => format!("{n} results"),
            },
            columns: m.mode == Mode::Tabs && found > 0,
            dark,
            card,
            text,
            dim,
            quiet: crate::theme::card_color(t, selection, dim, 4.5),
            accent,
            selection,
            width,
            scale: place.scale,
        };
        let shadow = ferma_render::palette::SHADOW;
        let left = ((place.width - width) / 2.0 - shadow).round();
        let top = bar + super::palette::GAP - shadow;
        let wid = self.wid;
        p.draw(spec, move |job, pic| later_window(wid, move |a| a.palette_drawn(job, &pic, left, top)));
    }

    fn palette_drawn(&mut self, job: u64, pic: &ferma_render::palette::PalettePicture, left: f64, top: f64) {
        let Some(place) = self.notice_place() else { return };
        let Some(p) = self.palette.as_mut() else { return };
        let at = super::palette::At {
            left,
            top,
            height: place.height,
            flipped: place.flipped,
            scale: place.scale,
            dark: place.dark,
        };
        if p.drawn(job, pic, &at) {
            timing::mark("palette_shown");
        }
        self.write_snapshot();
    }

    /// A key in the palette's field. Letters go through the input method (insert_text).
    fn palette_key(&mut self, e: &NSEvent) -> KeyOutcome {
        // An input method composing has the keys until it is done.
        if !self.marked.is_empty() {
            return KeyOutcome::Interpret;
        }
        let flags = modifier_flags(e);
        let ctrl = flags.contains(NSEventModifierFlags::Control);
        match e.keyCode() {
            53 => self.palette_close(),
            36 | 76 => self.palette_run_as(if flags.contains(NSEventModifierFlags::Option) {
                crate::palette::Open::Window
            } else if flags.contains(NSEventModifierFlags::Command) {
                crate::palette::Open::Agent
            } else {
                crate::palette::Open::Tab
            }),
            126 => self.palette_step(-1),
            125 => self.palette_step(1),
            48 => self.palette_complete(),
            51 if flags.contains(NSEventModifierFlags::Command) => self.palette_set_query(String::new()),
            51 => self.palette_backspace(flags.contains(NSEventModifierFlags::Option)),
            // The caret stays at the end of the field.
            123 | 124 | 115 | 119 | 116 | 121 => {}
            // Ctrl+P and Ctrl+N, as in Claude Code's lists and Emacs.
            35 if ctrl => self.palette_step(-1),
            45 if ctrl => self.palette_step(1),
            _ if flags.contains(NSEventModifierFlags::Command) || ctrl => {}
            _ => return KeyOutcome::Interpret,
        }
        KeyOutcome::Handled
    }

    /// Text typed or pasted into the field: its first line, no control characters.
    fn palette_type(&mut self, text: &str) {
        self.marked.clear();
        let Some(p) = self.palette.as_mut() else { return };
        p.marked.clear();
        let line = text.split(['\n', '\r']).next().unwrap_or("");
        let mut q = p.model.query.clone();
        q.extend(line.chars().filter(|c| !c.is_control()));
        // A query longer than any name finds nothing more.
        let q: String = q.chars().take(200).collect();
        self.palette_set_query(q);
    }

    fn palette_set_query(&mut self, q: String) {
        let Some(p) = self.palette.as_mut() else { return };
        p.marked.clear();
        let was = p.model.selected().map(|c| c.act.clone());
        p.model.set_query(q);
        let now = p.model.selected().map(|c| c.act.clone());
        self.palette_draw();
        if now != was {
            self.palette_say(false);
        }
    }

    /// Backspace takes a character; with Option, the last word.
    fn palette_backspace(&mut self, word: bool) {
        let Some(p) = self.palette.as_mut() else { return };
        // ⌫ in an empty field goes back to the commands, where the list came from them.
        if p.model.query.is_empty() {
            if p.model.go_back() {
                self.overview_restart();
                self.palette_draw();
                self.palette_say(true);
            }
            return;
        }
        let mut q = p.model.query.clone();
        if word {
            let t = q.trim_end_matches(' ').len();
            q.truncate(q[..t].rfind(' ').map_or(0, |i| i + 1));
        } else {
            q.pop();
        }
        self.palette_set_query(q);
    }

    fn palette_step(&mut self, by: i32) {
        let Some(p) = self.palette.as_mut() else { return };
        let was = p.model.sel;
        p.model.step(by);
        if p.model.sel != was {
            self.palette_draw();
            self.palette_say(false);
        }
    }

    fn palette_complete(&mut self) {
        let Some(p) = self.palette.as_mut() else { return };
        let was = p.model.query.clone();
        p.model.complete();
        // Nothing to complete: no picture, nothing said.
        if p.model.query == was {
            return;
        }
        self.palette_draw();
        self.palette_say(false);
    }

    /// Enter or a click: the chosen row runs and the palette closes (Settings: … opens into
    /// its panes instead).
    fn palette_run(&mut self) {
        self.palette_run_as(crate::palette::Open::Tab);
    }

    /// Enter with Option (a window) or Cmd (Claude Code) on a folder of New Tab in Folder….
    fn palette_run_as(&mut self, how: crate::palette::Open) {
        use crate::palette::Act;
        let Some((act, keyed)) =
            self.palette.as_ref().and_then(|p| p.model.selected()).map(|c| (c.act.clone(), !c.shortcut.is_empty()))
        else {
            return;
        };
        if act == Act::SettingsPanes {
            self.palette_set_query("settings ".into());
            return;
        }
        // Recent ones show in an empty field, which leaves out what has a shortcut.
        if !keyed {
            super::palette::ran(&act);
        }
        if act == Act::Key(ferma_config::KeyAction::QuickOpen) {
            self.palette_to_tabs();
            return;
        }
        if act == Act::NewTabInFolder {
            self.folders_open();
            return;
        }
        self.palette_close();
        self.palette_act(act, how);
    }

    fn palette_act(&mut self, act: crate::palette::Act, how: crate::palette::Open) {
        use crate::palette::Act;
        match act {
            Act::Key(a) => self.perform(a),
            Act::QuickTerminal => quick::toggle(),
            Act::MoveToQuick => {
                if let Some(session) = self.front_tab() {
                    quick::take_tab(session);
                }
            }
            Act::FullScreen => {
                if let Some(w) = self.window.as_ref().filter(|_| self.ordinary()) {
                    w.toggleFullScreen(None);
                }
            }
            Act::NewClaudeTab => {
                let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
                let mut argv = ferma_proto::ListBuf::default();
                argv.push_str(&agent_program());
                self.send(&Msg::TabNewWith { cols, rows, cwd: "", argv: argv.as_list() });
            }
            Act::RenameTab => {
                if let Some(session) = self.front_tab() {
                    self.rename_tab(session);
                }
            }
            Act::InstallHooks => self.hooks_install(false),
            Act::CheckUpdates => super::update::check_now(),
            Act::MuteTab => {
                if let Some(t) = self.front_tab().and_then(|id| self.tab(id)) {
                    self.send(&Msg::SetMuted { session: t.id, muted: !t.muted });
                }
            }
            Act::ShowFolder => self.show_line_folder(),
            Act::CopyFolder => self.copy_line_folder(),
            Act::OpenFolderInEditor => self.open_line_folder_in_editor(),
            Act::SettingsPane(i) => later_settings(move |a| a.show_settings(Some(i))),
            // FR-TAB-10: a session of a hidden window comes into this one; another is shown
            // where it is.
            Act::Tab(id) => bring_or_focus(self.wid, id),
            Act::KeepInBackground => {
                if let Some(session) = self.front_tab() {
                    keep_in_background(self.wid, session);
                }
            }
            Act::Folder(path) => self.open_in_folder(path, how),
            Act::ChooseFolder => self.choose_folder(how),
            Act::SaveHistory => {
                if let Some(session) = self.front_tab() {
                    self.save_history(session);
                }
            }
            Act::CloseOthers => {
                if let Some(session) = self.front_tab() {
                    let none = ferma_proto::ListBuf::default();
                    self.send(&Msg::CloseOthers { session, force: false, asked: none.as_list() });
                }
            }
            Act::RestartTab => {
                let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
                if let Some(session) = self.front_tab() {
                    self.send(&Msg::TabRestart { session, cols, rows });
                }
            }
            Act::ContinueTab => {
                let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
                if let Some(session) = self.front_tab() {
                    self.send(&Msg::TabContinue { session, cols, rows });
                }
            }
            Act::SettingsPanes | Act::NewTabInFolder => {}
        }
    }

    /// The pointer over the palette (pixels from the top left): true when it is the
    /// palette's. A press on a row runs it; a press outside closes the palette.
    fn palette_mouse(&mut self, x: f32, y: f32, kind: MouseKind) -> bool {
        let s = f64::from(self.scale());
        let Some(hit) = self.palette.as_ref().map(|p| p.hit(f64::from(x) / s, f64::from(y) / s)) else { return false };
        match kind {
            MouseKind::Move => {
                if let Some(Some(row)) = hit
                    && let Some(p) = self.palette.as_mut()
                    && p.model.sel != row
                    && p.model.choose(row)
                {
                    self.palette_draw();
                }
                hit.is_some()
            }
            MouseKind::Down => {
                match hit {
                    None => self.palette_close(),
                    Some(Some(row)) => {
                        if self.palette.as_mut().is_some_and(|p| p.model.choose(row)) {
                            self.palette_run();
                        }
                    }
                    Some(None) => {}
                }
                true
            }
            MouseKind::RightDown => {
                if hit.is_none() {
                    self.palette_close();
                }
                true
            }
            // A press the palette took keeps these by `palette_press`; one begun in the terminal
            // before the palette opened ends there, wherever the pointer is.
            MouseKind::Drag | MouseKind::Up | MouseKind::RightUp => false,
        }
    }

    /// FR-AG-3: Install Agent Hooks…. `fermactl` says what it would add (`yes` false: a dry
    /// run) or adds it (`yes` true), off the main thread; the window shows the answer.
    pub fn hooks_install(&mut self, yes: bool) {
        let wid = self.wid;
        let _ = std::thread::Builder::new().name("ferma-hooks".into()).spawn(move || {
            let fermactl = std::env::var_os("FERMA_FERMACTL")
                .map(PathBuf::from)
                .or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("fermactl"))));
            let answer = fermactl
                .ok_or_else(|| "no fermactl beside Ferma".to_string())
                .and_then(|f| {
                    std::process::Command::new(f)
                        .args(["hooks", "install", if yes { "--yes" } else { "--dry-run" }])
                        .stdin(std::process::Stdio::null())
                        .output()
                        .map_err(|e| e.to_string())
                })
                .and_then(|o| {
                    let out = String::from_utf8_lossy(&o.stdout).into_owned();
                    if o.status.success() {
                        Ok(out)
                    } else {
                        let err = String::from_utf8_lossy(&o.stderr);
                        Err(err.trim().trim_start_matches("fermactl: ").to_string())
                    }
                });
            dispatch2::DispatchQueue::main().exec_async(move || later_window(wid, move |a| a.hooks_told(yes, answer)));
        });
    }

    fn hooks_told(&mut self, wrote: bool, answer: Result<String, String>) {
        let home = std::env::var("HOME").unwrap_or_default();
        let short = |t: &str| if home.is_empty() { t.to_string() } else { t.replace(&home, "~") };
        let out = match answer {
            Ok(out) => short(&out),
            Err(e) => {
                self.banners.say(Banner::text(format!("Agent hooks not installed: {}", short(&e))).kind(Kind::Error));
                self.notices_sync();
                return;
            }
        };
        // FR-AG-12: fermactl adds the hooks of what the agent is doing only for a Claude Code that
        // knows their events, and says so.
        let older = out.lines().map(str::trim).find(|l| l.starts_with("what the agent is doing needs"));
        // FR-AG-13: the user's own status line stays, and these data need it gone (review: the
        // window said nothing of it).
        let theirs = out.lines().map(str::trim).find(|l| l.starts_with("your own status line stays"));
        let theirs_said = theirs.map_or_else(String::new, |t| format!("\n\nY{}.", t.strip_prefix('y').unwrap_or(t)));
        if wrote {
            let mut text = match older {
                Some(why) => format!("Agent hooks installed: tabs of Claude Code now show working, waiting and done; {why}"),
                None => "Agent hooks installed: tabs of Claude Code now show working, waiting and done, and what it is doing"
                    .to_string(),
            };
            if let Some(t) = theirs {
                text.push_str("; ");
                text.push_str(t);
            }
            self.banners.say(Banner::text(text).kind(Kind::Done));
            self.notices_sync();
            return;
        }
        // What goes in, and (FR-AG-12: for a Claude Code found to be older) what goes out, with its "-".
        let adds: Vec<&str> = out
            .lines()
            .map(str::trim)
            .filter_map(|l| l.strip_prefix("+ ").or_else(|| l.starts_with("- ").then_some(l)))
            .collect();
        if adds.is_empty() {
            let said = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("; ");
            self.banners.say(Banner::text(said.replace("Ferma's hooks", "Agent hooks")).kind(Kind::Done));
            self.notices_sync();
            return;
        }
        let Some(window) = self.window.clone() else { return };
        let (verb, file) = out
            .lines()
            .find_map(|l| {
                l.strip_prefix("to add to ")
                    .map(|f| ("Add Ferma's hooks to", f))
                    .or_else(|| l.strip_prefix("to take out of ").map(|f| ("Take Ferma's hooks out of", f)))
            })
            .map_or(("Add Ferma's hooks to", "~/.claude/settings.json"), |(v, f)| (v, f.trim_end_matches(':')));
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str(&format!("{verb} {file}?")));
        let (doing, why) = match older {
            // "what the agent is doing needs Claude Code …": a sentence of its own.
            Some(w) => (String::new(), format!("\n\nW{}.", w.strip_prefix('w').unwrap_or(w))),
            None => (", and what it is doing".to_string(), String::new()),
        };
        let text = format!(
            "{}\n\nThe agent then tells Ferma when it works, waits for you and is done{doing}. The hooks run fermactl, which Ferma's tabs have; in other terminals they do nothing.{line} Your own hooks and settings stay as they are.{why}{theirs_said}",
            adds.join("\n"),
            // FR-AG-13: the status line is no hook and runs no program.
            line = if adds.iter().any(|a| a.contains("statusLine:")) {
                " The status line starts no program: the shell writes what the agent tells of itself (model, context, limits) to a small file Ferma reads."
            } else {
                ""
            }
        );
        alert.setInformativeText(&NSString::from_str(&text));
        self.hooks_sheet = text;
        // Hooks only taken out (Ferma installs them no more): the button says so (review).
        let only_out = !adds.iter().any(|a| !a.starts_with("- "));
        alert.addButtonWithTitle(&NSString::from_str(if only_out { "Take Out" } else { "Install" }));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let wid = self.wid;
        let done = block2::RcBlock::new(move |response: isize| {
            if response == NSAlertFirstButtonReturn {
                later_window(wid, |a| a.hooks_install(true));
            }
        });
        // A sheet, not a modal loop: this runs inside the app's borrow.
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&done));
    }

    /// FERMA_DEBUG and the tests: the palette's query, chosen row and card, when it is open.
    pub fn palette_seen(&self) -> Option<(String, Option<String>, Vec<String>)> {
        let p = self.palette.as_ref()?;
        let names = p
            .model
            .rows
            .iter()
            .map(|r| match r {
                crate::palette::Row::Header(g) => format!("# {}", g.title()),
                crate::palette::Row::Item { index, .. } => p.model.commands[*index].name.clone(),
            })
            .collect();
        Some((p.model.query.clone(), p.model.selected().map(|c| c.name.clone()), names))
    }

    // ---- notices (ADR-0019) ----

    /// Where the cards go and how they look, as the window is now.
    fn notice_place(&self) -> Option<super::notices::Place> {
        let layer = self.layer.clone()?;
        let s = f64::from(self.scale());
        let l = self.layout;
        let bottom_px = if l.line_h > 0.0 { l.line_top() } else { l.height - l.pad };
        let t = &self.theme;
        Some(super::notices::Place {
            height: layer.bounds().size.height,
            flipped: layer.isGeometryFlipped(),
            parent: Retained::into_super(layer),
            scale: s,
            width: f64::from(l.width) / s,
            bottom: f64::from(bottom_px) / s - 16.0,
            grid: objc2_core_foundation::CGRect::new(
                objc2_core_foundation::CGPoint::new(0.0, f64::from(l.bar_h) / s),
                CGSize::new(f64::from(l.width) / s, f64::from(bottom_px - l.bar_h) / s),
            ),
            dark: t.dark,
            reduce_motion: objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion(),
            colors: t.notice_kinds,
            card: t.notice_card,
            title: t.notice_title,
            text: t.notice_text,
        })
    }

    /// The cards follow the messages: new ones are drawn off the main thread.
    fn notices_sync(&mut self) {
        let Some(place) = self.notice_place() else { return };
        let visible: Vec<Banner> = self.banners.visible().into_iter().cloned().collect();
        let refs: Vec<&Banner> = visible.iter().collect();
        let wid = self.wid;
        let lasts = self.notices.sync(&refs, self.banners.version(), &place, &mut |job, spec| {
            super::notices::draw_off_main(spec, move |drawn| {
                dispatch2::DispatchQueue::main()
                    .exec_async(move || later_window(wid, move |a| a.notice_drawn(job, drawn)));
            });
        });
        // Cards that left go once their animation has run.
        if let Ok(t) = dispatch2::DispatchTime::try_from(Duration::from_millis(260)) {
            let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, |a| a.notices.reap()));
        }
        // A card come to the front that goes by itself: its time starts now.
        if let Some(l) = lasts {
            self.notice_time(l);
        }
        self.write_snapshot();
    }

    /// The one timer: the card in front that goes by itself goes after its time.
    fn notice_time(&mut self, l: super::notices::Lasts) {
        self.notices.timer = self.notices.timer.wrapping_add(1);
        let (tick, wid, banner) = (self.notices.timer, self.wid, l.banner);
        if let Ok(t) = dispatch2::DispatchTime::try_from(l.after) {
            let _ = dispatch2::DispatchQueue::main()
                .after(t, move || later_window(wid, move |a| a.notice_timeout(tick, &banner)));
        }
    }

    pub fn notice_drawn(
        &mut self,
        job: u64,
        drawn: Option<(
            ferma_render::notice::NoticePicture,
            Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>>,
        )>,
    ) {
        let (Some((pic, spinner)), Some(place)) = (drawn, self.notice_place()) else { return };
        if let Some(l) = self.notices.drawn(job, pic, spinner, &place) {
            self.notice_time(l);
        }
        self.write_snapshot();
    }

    fn notice_timeout(&mut self, tick: u64, banner: &Banner) {
        // Only the card in front goes by its time: one that another took the place of waits,
        // and gets a time of its own when it is in front again (review: a copy's card behind a
        // warning was dropped unseen).
        if tick != self.notices.timer || self.banners.shown() != Some(banner) {
            return;
        }
        // NFR-SEC-3: a program's copy is not told to nobody: while the window cannot be seen
        // its card stays, with no timer, until it can (`seen_again`).
        if banner.kind == draw::Kind::Security && !(self.window_shown && self.visible) {
            self.notices.unseen = Some(banner.clone());
            return;
        }
        self.banners.close_this(banner);
        self.notices_sync();
    }

    /// The window can be seen again: a copy's card that waited for it gets its whole time now.
    fn seen_again(&mut self) {
        // FR-TAB-12: an open list of tabs samples again, a new chain (the old one stopped).
        self.overview_restart();
        if let Some(b) = self.notices.unseen.take()
            && self.banners.shown() == Some(&b)
            && let Some(after) = b.kind.lasts()
        {
            self.notice_time(super::notices::Lasts { banner: b, after });
        }
    }

    /// Cmd+.: the message in front goes, when there is one; true when one went.
    pub fn notice_cancel(&mut self) -> bool {
        // The card that stops all (fermad gone) has no close button: Cmd+. leaves it too.
        let any = self.banners.shown().is_some() && !self.notices.front_stops_all();
        if any {
            self.notice_close_front();
        }
        any
    }

    /// The message in front goes (its ×, Cmd+.); an update offer goes in every window.
    fn notice_close_front(&mut self) {
        if self.banners.shown().is_some_and(|b| b.topic == draw::Topic::Update) {
            super::update::dismissed();
        } else {
            self.banners.close();
        }
        self.notices_sync();
    }

    /// The mouse on the cards (pixels from the top left); true when it was theirs.
    fn notice_mouse(&mut self, x: f32, y: f32, kind: MouseKind) -> bool {
        let s = f64::from(self.scale());
        let (px, py) = (f64::from(x) / s, f64::from(y) / s);
        if self.notices.press && matches!(kind, MouseKind::Drag | MouseKind::Up | MouseKind::RightUp) {
            self.notices.press = kind == MouseKind::Drag;
            return true;
        }
        match kind {
            MouseKind::Move => {
                let on = self.notices.hit(px, py).is_some();
                let button = self.notices.hover(Some((px, py)));
                // FERMA_DEBUG_SNAPSHOT: the light of a button changes no frame.
                self.write_snapshot();
                if on {
                    if button { NSCursor::pointingHandCursor() } else { NSCursor::arrowCursor() }.set();
                }
                on
            }
            MouseKind::Down | MouseKind::RightDown => {
                let Some((i, hit)) = self.notices.hit(px, py) else { return false };
                self.notices.press = true;
                if kind == MouseKind::Down && i == 0 {
                    match hit {
                        super::notices::Hit::Button(b) => {
                            if let Some(a) = self.notices.banner(0).and_then(|n| n.actions.get(b).copied()) {
                                self.banner_action(a);
                            }
                            self.notices_sync();
                        }
                        super::notices::Hit::Close => self.notice_close_front(),
                        super::notices::Hit::Card => {}
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// FR-WIN-6: the session line of the tab in front on its two layers. A side's picture is
    /// made again only when its text, colours, font or height change; otherwise it is only
    /// moved (a resize). A running time sets the one timer, for its next change.
    fn place_line(&mut self) {
        let (Some(ll), Some(rl)) = (self.line_left.clone(), self.line_right.clone()) else { return };
        let l = self.layout;
        let (tab, limits, as_of) = if l.line_h > 0.0 && self.window_shown {
            let s = self.shared.lock().unwrap();
            (s.tabs.iter().find(|t| t.id == s.active).cloned(), s.limits, s.limits_as_of)
        } else {
            (None, ferma_proto::Limits::default(), 0)
        };
        // Names as the window shows them in the grid: Finder makes folders in decomposed form
        // (й as и and a breve), which the line would draw without its marks.
        let tab = tab.map(|mut t| {
            for s in [&mut t.cwd, &mut t.branch] {
                if !s.is_ascii() {
                    *s = NSString::from_str(s).precomposedStringWithCanonicalMapping().to_string();
                }
            }
            t
        });
        let Some(tab) = tab else {
            if self.line_keys.iter().any(Option::is_some) {
                with_no_animation(|| {
                    ll.setHidden(true);
                    rl.setHidden(true);
                });
            }
            self.line_keys = [None, None];
            self.line_path = None;
            return;
        };
        let t = &self.theme;
        let colors = crate::status::Colors {
            text: t.bar_text,
            dim: t.bar_dim,
            // The theme's bright blue, as a link: the folder can be clicked.
            hover: t.palette[12],
            run: t.palette[4],
            ok: t.palette[2],
            bad: t.palette[1],
            warn: t.palette[3],
        };
        let ground = t.bar;
        let cols = ((l.width - 2.0 * l.pad) / l.cell_w).floor().max(0.0) as usize;
        let home = ferma_pty_home(&tab.cwd);
        let now = Instant::now();
        let mut line = crate::status::line(&tab, &home, cols, now, &colors, self.line_hover);
        // FR-AG-13: what its agent tells of itself, and the account's limits.
        crate::status::agent(&mut line, &tab, &limit_texts(&limits, as_of), cols, &colors);
        self.line_limits = limits_shown(&limits);
        // NFR-SEC-3: a copy of the user's own, told for a moment in place of the right side.
        if let Some((session, word, until)) = self.copied.clone() {
            if session != tab.id {
                // Another tab in front: its line shows no copy of this one.
            } else if until > now {
                crate::status::note(&mut line, &word, cols, &colors);
                let left = until - now;
                line.tick = Some(line.tick.map_or(left, |t| t.min(left)));
            } else {
                self.copied = None;
            }
        }
        // Under the hairline the frame draws over the line's top (draw::draw).
        let rule = (l.pad / 6.0).round().max(1.0);
        let h = (l.line_h - rule).round().max(0.0) as usize;
        let scale = f64::from(self.scale());
        let mut changed = false;
        for (i, cells) in [&line.left, &line.right].into_iter().enumerate() {
            let layer = if i == 0 { &ll } else { &rl };
            let w = (cells.len() as f32 * l.cell_w).ceil() as usize;
            if cells.is_empty() || w == 0 || h == 0 {
                if self.line_keys[i].take().is_some() {
                    with_no_animation(|| layer.setHidden(true));
                }
                continue;
            }
            let same = self.line_keys[i].as_ref().is_some_and(|k| {
                k.cells == *cells
                    && k.size == (w, h)
                    && k.ground == ground
                    && k.font == self.config.font
                    && k.font_size == self.font_size.to_bits()
            });
            if !same {
                changed = true;
                let Some(image) = self.renderer.strip_picture(w, h, ground, 0, cells) else {
                    self.line_keys[i] = None;
                    with_no_animation(|| layer.setHidden(true));
                    continue;
                };
                // SAFETY: a CGImage is a Core Foundation object, toll-free an Objective-C object,
                // which is what CALayer.contents takes.
                let contents: &objc2::runtime::AnyObject =
                    unsafe { &*(&*image as *const objc2_core_graphics::CGImage).cast::<objc2::runtime::AnyObject>() };
                with_no_animation(|| {
                    // SAFETY: contents accepts a CGImage.
                    unsafe { layer.setContents(Some(contents)) };
                    layer.setContentsScale(scale);
                });
                self.line_keys[i] = Some(LineKey {
                    cells: cells.clone(),
                    size: (w, h),
                    ground,
                    font: self.config.font.clone(),
                    font_size: self.font_size.to_bits(),
                });
            }
            let x = if i == 0 { l.pad } else { l.width - l.pad - w as f32 };
            let frame = self.layer_rect(x, l.line_top() + rule, w as f32, h as f32);
            with_no_animation(|| {
                layer.setFrame(frame);
                layer.setHidden(false);
            });
        }
        self.line_path = line.path.map(|(a, b)| (l.pad + a as f32 * l.cell_w, l.pad + b as f32 * l.cell_w));
        // The running time's next change, while the window can be seen; none in idle. One
        // timer: a call before it fires (a tab list, the pointer) sets none of its own.
        if let Some(after) = line.tick.filter(|_| self.visible) {
            let due = Instant::now() + after;
            if self.line_due.is_none_or(|d| d > due + Duration::from_millis(20)) {
                self.line_gen = self.line_gen.wrapping_add(1);
                self.line_due = Some(due);
                schedule_line(self.wid, self.line_gen, after);
            }
        }
        if changed {
            // FERMA_DEBUG_SNAPSHOT: the line changes without a frame.
            self.write_snapshot();
        }
    }

    /// FR-AG-12: the time of a line under a title is due.
    pub fn bar_tick(&mut self, generation: u64) {
        if generation == self.bar_gen {
            self.bar_due = None;
            self.bar_tabs();
            // FR-AG-13: a limit that reset goes from the session line too (review); the bar ticks
            // every second of an agent's call, the line is placed again only for that.
            let limits = self.shared.lock().unwrap().limits;
            if limits_shown(&limits) != self.line_limits {
                self.place_line();
            }
        }
    }

    pub fn line_tick(&mut self, generation: u64) {
        if generation == self.line_gen {
            self.line_due = None;
            self.place_line();
        }
    }

    /// A rectangle in layout pixels (from the top) as the frame of a sublayer of the Metal
    /// layer: points, and from the bottom unless that layer is flipped.
    fn layer_rect(&self, x: f32, y: f32, w: f32, h: f32) -> objc2_core_foundation::CGRect {
        let scale = f64::from(self.scale());
        let (x, y, w, h) = (f64::from(x) / scale, f64::from(y) / scale, f64::from(w) / scale, f64::from(h) / scale);
        let parent_h = self.layer.as_ref().map_or(0.0, |l| l.bounds().size.height);
        let flipped = self.layer.as_ref().is_some_and(|l| l.isGeometryFlipped());
        let y = if flipped { y } else { parent_h - y - h };
        objc2_core_foundation::CGRect::new(
            objc2_core_foundation::CGPoint::new(x, y),
            objc2_core_foundation::CGSize::new(w, h),
        )
    }

    /// FR-WIN-6: the mouse on the session line. The folder shows in Finder on a click; a right
    /// click offers to copy it. Nothing of it reaches the program.
    fn line_mouse(&mut self, x: f32, kind: MouseKind) {
        let on_path = self.line_path.is_some_and(|(a, b)| x >= a && x < b);
        match kind {
            MouseKind::Move => {
                if on_path != self.line_hover {
                    self.line_hover = on_path;
                    self.place_line();
                }
                if on_path { NSCursor::pointingHandCursor() } else { NSCursor::arrowCursor() }.set();
            }
            MouseKind::Down => self.line_press_path = on_path,
            MouseKind::RightDown => {
                let wid = self.wid;
                let s = self.scale();
                let at = NSPoint::new(f64::from(x / s), f64::from(self.layout.line_top() / s));
                // Tracks the mouse until the menu closes: never inside the app's borrow.
                from_run_loop(move || pop_line_menu(wid, at));
            }
            _ => {}
        }
    }

    fn line_folder(&self) -> Option<String> {
        let s = self.shared.lock().unwrap();
        s.tabs.iter().find(|t| t.id == s.active).map(|t| t.cwd.clone()).filter(|c| !c.is_empty())
    }

    /// The folder of the tab in front in Finder. The folder may come from a program's output
    /// (OSC 7): only a real folder is opened, in Finder; anything else that exists (a file, an
    /// app or another package) is only shown in its folder (`open -R`), never opened.
    ///
    /// The look at the path is off the main thread: a folder on a network disk that stopped
    /// answering would otherwise stop the window.
    pub fn show_line_folder(&mut self) {
        if let Some(dir) = self.line_folder() {
            self.show_folder(dir);
        }
    }

    fn show_folder(&mut self, dir: String) {
        let wid = self.wid;
        let _ = std::thread::Builder::new().name("ferma-folder".into()).spawn(move || {
            // A program may name the folder (OSC 7), /net/<host> too, or a path that leads
            // there (.., a symlink): a look there mounts that host's shares. It is resolved a
            // step at a time, each checked before it is looked at; one that is not local all the
            // way (a network disk, an automount, a file in the cloud) is not opened.
            let Some(real) = ferma_pty::local_path(Path::new(&dir)) else {
                dispatch2::DispatchQueue::main().exec_async(move || later_window(wid, |_| NSBeep()));
                return;
            };
            let path = real.to_string_lossy().into_owned();
            if real.is_dir() && !is_package(&real) {
                run(vec!["/usr/bin/open".into(), "-a".into(), "Finder".into(), path]);
            } else {
                run(vec!["/usr/bin/open".into(), "-R".into(), path]);
            }
        });
    }

    /// FR-WIN-7: the folder of the tab in front in the program of the `editor` setting. The
    /// folder may come from a program's output (OSC 7): it is checked as Show in Finder checks
    /// it, off the main thread — local all the way, a real folder, not a package — and only its
    /// resolved absolute path goes to the editor, as an argument, never through a shell.
    pub fn open_line_folder_in_editor(&mut self) {
        let (editor, Some(dir)) = (self.config.editor.clone(), self.line_folder()) else { return };
        let wid = self.wid;
        let _ = std::thread::Builder::new().name("ferma-folder".into()).spawn(move || {
            match ferma_pty::local_path(Path::new(&dir)) {
                Some(real) if real.is_dir() && !is_package(&real) => {
                    if let Some(argv) = crate::links::editor_folder_command(&editor, &real) {
                        run(argv);
                    }
                }
                _ => dispatch2::DispatchQueue::main().exec_async(move || later_window(wid, |_| NSBeep())),
            }
        });
    }

    pub fn copy_line_folder(&mut self) {
        if let Some(dir) = self.line_folder() {
            copy_path(&dir);
        }
    }

    /// Where a tab let go at `at` (screen points) lands in this window: a place in the
    /// tab bar, or the end when it falls elsewhere on the window.
    fn drop_index(&self, at: NSPoint) -> Option<u32> {
        let w = self.window.as_ref().filter(|_| self.window_shown)?;
        if !objc2_foundation::NSPointInRect(at, w.frame()) {
            return None;
        }
        let view = self.view.as_ref()?;
        let p = view.convertPoint_fromView(w.convertPointFromScreen(at), None);
        let (x, y) = (p.x as f32 * self.scale(), p.y as f32 * self.scale());
        let hit = (y < self.layout.bar_h).then(|| self.hits.iter().find(|h| x >= h.x0 && x < h.x1)).flatten();
        Some(hit.map_or(self.tab_count() as u32, |h| h.index as u32))
    }

    /// FERMA_DEBUG_ACTIONS "key": the window takes the keyboard focus as after a click.
    pub fn make_key(&mut self) {
        if let Some(w) = &self.window {
            w.makeKeyWindow();
        }
    }

    /// Window → Move Tab to New Window.
    pub fn move_tab_to_new_window(&mut self) {
        match self.tab_to_move() {
            Some(session) => open_new_window(session),
            None => NSBeep(),
        }
    }

    fn tab_to_move(&self) -> Option<u32> {
        self.front_tab().filter(|_| self.tab_count() > 1 || !self.ordinary())
    }

    /// This window goes for good: its tabs move to window `into` in fermad, the
    /// connection closes and the network thread ends with it.
    fn close_for_good(&mut self, into: u32) {
        self.ghost_hide();
        self.send(&Msg::WindowClose { into });
        self.closing = true;
        self.writer.shutdown();
        self.connected = false;
        if let Some(w) = self.window.take() {
            w.orderOut(None);
            w.close();
        }
        self.window_shown = false;
    }

    pub fn font_step(&mut self, step: f32) {
        self.font_size = if step == 0.0 { self.config.font_size } else { (self.font_size + step).clamp(6.0, 72.0) };
        let scale = self.scale();
        self.renderer.set_font(&self.config.font, self.font_size, scale);
        self.resized();
    }

    fn activate(&mut self, id: u32) {
        self.selection = None;
        // FR-HIS-6: a search goes with its tab (fermad ends it when the view changes).
        if self.find.as_ref().is_some_and(|f| f.session != id) {
            self.find_close();
        }
        self.marked.clear();
        self.mouse_cell = None;
        self.sent_size = None;
        self.send(&Msg::TabActivate { session: id });
    }

    /// Shows a session: from a notification click or `fermactl focus`.
    pub fn focus_session(&mut self, id: u32) {
        if !self.ordinary() {
            return self.quick_focus(id, false);
        }
        self.activate(id);
        // FR-WIN-11: the quick terminal was turned off in Settings, and its tabs show themselves
        // here: the user goes on there.
        let settings = std::mem::take(&mut self.takes_quick).then(|| self.settings_in_use()).flatten();
        if !self.window_shown {
            self.show_window();
        } else {
            quick::come_forward(self.mtm, self.window.as_deref());
        }
        if let Some(w) = settings {
            w.makeKeyAndOrderFront(None);
        }
    }

    /// The tab `dir` steps away, in a circle (FR-TAB-4).
    pub fn cycle_tab(&mut self, dir: i64) {
        self.go(Go::Step(dir));
    }

    /// Cmd+1..8 by number, Cmd+9 the last one (FR-TAB-4).
    pub fn select_tab_number(&mut self, n: usize) {
        self.go(Go::Number(n));
    }

    /// Cmd+J: the next session waiting for input, in a circle (FR-AG-7).
    pub fn next_waiting(&mut self) {
        self.go(Go::Waiting);
    }

    // ---- the menu of a tab (FR-TAB-16) ----

    /// The tab whose menu is open is lit.
    pub fn menu_open(&mut self, session: Option<u32>) {
        self.menu_tab = session;
        self.bar_sync();
    }

    fn tab_act(&mut self, session: u32, act: state::TabAct) {
        use state::TabAct as T;
        let Some(tab) = self.tab(session) else { return };
        let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
        match act {
            T::Pin => self.set_pinned(session, !tab.pinned),
            T::Rename => self.rename_tab(session),
            T::Mute => self.send(&Msg::SetMuted { session, muted: !tab.muted }),
            T::Restart => self.send(&Msg::TabRestart { session, cols, rows }),
            T::Continue => self.send(&Msg::TabContinue { session, cols, rows }),
            T::SaveHistory => self.save_history(session),
            T::ShowFolder => self.show_folder(tab.cwd),
            T::CopyFolder => copy_path(&tab.cwd),
            T::CloseOthers => {
                let none = ferma_proto::ListBuf::default();
                self.send(&Msg::CloseOthers { session, force: false, asked: none.as_list() });
            }
            T::Close => self.send(&Msg::TabClose { session, force: false }),
            T::MoveToNewWindow | T::KeepInBackground | T::MoveToQuick => {}
        }
    }

    /// FR-TAB-6: the name of a tab typed in its place in the bar.
    fn rename_tab(&mut self, id: u32) {
        if let Some(title) = self.tab(id).map(|t| t.title) {
            self.renaming = Some(state::NameEdit::new(id, title));
            self.bar_sync();
        }
    }

    // ---- mouse ----

    fn point_px(&self, e: &NSEvent) -> (f32, f32) {
        let Some(view) = &self.view else { return (0.0, 0.0) };
        let p = view.convertPoint_fromView(e.locationInWindow(), None);
        let scale = self.scale();
        (p.x as f32 * scale, p.y as f32 * scale)
    }

    /// The program asked for the mouse: its presses, or (`motion`) its drags.
    fn mouse_wanted(&self, motion: bool, flags: NSEventModifierFlags) -> bool {
        let modes = self.shared.lock().unwrap().mirror.modes;
        // Shift keeps the mouse for selection (as in xterm).
        !flags.contains(NSEventModifierFlags::Shift)
            && (modes.contains(Modes::MOUSE_DRAG)
                || modes.contains(Modes::MOUSE_MOTION)
                || !motion && modes.contains(Modes::MOUSE_CLICK))
    }

    fn mouse_report(
        &mut self,
        button: u8,
        col: usize,
        row: usize,
        press: bool,
        motion: bool,
        flags: NSEventModifierFlags,
    ) -> bool {
        if !self.mouse_wanted(motion, flags) {
            return false;
        }
        let modes = self.shared.lock().unwrap().mirror.modes;
        let mut b = button as u32 + if motion { 32 } else { 0 };
        if flags.contains(NSEventModifierFlags::Option) {
            b += 8;
        }
        if flags.contains(NSEventModifierFlags::Control) {
            b += 16;
        }
        let (x, y) = (col + 1, row + 1);
        let bytes = if modes.contains(Modes::MOUSE_SGR) {
            format!("\x1b[<{b};{x};{y}{}", if press { 'M' } else { 'm' }).into_bytes()
        } else {
            let b = if press { b } else { 3 };
            if x > 223 || y > 223 {
                return true;
            }
            vec![0x1b, b'[', b'M', (32 + b) as u8, (32 + x) as u8, (32 + y) as u8]
        };
        if button == MOVED {
            // Nobody typed: the selection, the blinking cursor and the view stay as they are.
            let session = self.active();
            self.send(&Msg::Input { session, bytes: &bytes });
        } else {
            self.input(&bytes);
        }
        true
    }

    /// FR-VT-14, mode 1003: the pointer moves with no button held. Told of when it comes to
    /// another cell; not over the history, whose rows are not the program's, nor with Cmd, which
    /// looks for links.
    fn mouse_moved(&mut self, col: usize, row: usize, flags: NSEventModifierFlags) {
        let tell = {
            let s = self.shared.lock().unwrap();
            s.mirror.modes.contains(Modes::MOUSE_MOTION) && s.mirror.offset == 0
        };
        if tell
            && !flags.contains(NSEventModifierFlags::Command)
            && self.mouse_cell.replace((col, row)) != Some((col, row))
        {
            self.mouse_report(MOVED, col, row, true, true, flags);
        }
    }

    pub fn mouse(&mut self, e: &NSEvent, kind: MouseKind) {
        let (x, y) = self.point_px(e);
        self.pointer = Some((x, y));
        // A press or a release in the terminal; not a drag, a move or the wheel.
        if matches!(kind, MouseKind::Down | MouseKind::Up) && y >= self.layout.bar_h {
            self.user_acted();
        }
        // ADR-0020: a tab pressed is dragged wherever the pointer goes, in the bar or out of it.
        // A move with no button or a new press means its release never came here (a question
        // took it): the drag is over, the tab settles.
        if matches!(kind, MouseKind::Move | MouseKind::Down | MouseKind::RightDown)
            && (self.drag_tab.is_some() || self.dragging)
        {
            self.drag_tab = None;
            if self.dragging || self.drag_at.is_some() {
                self.drag_end();
            }
        }
        if kind == MouseKind::Drag && self.drag_tab.is_some() {
            self.tab_drag(e, x);
            return;
        }
        // Only a tab that was dragged (lifted, past the slop) goes anywhere on its release: not
        // the window's only tab, nor a press that hardly moved.
        let dragged = self.dragging;
        if kind == MouseKind::Up && (self.dragging || self.drag_at.is_some()) {
            self.drag_end();
        }
        let flags = modifier_flags(e);
        // A dragged tab ends with any button release, wherever it happens; let go outside
        // its window it goes to the window there or a new one (FR-WIN-4).
        if kind == MouseKind::Up
            && let Some(id) = self.drag_tab.take()
            && dragged
            && !self.selecting
            && let Some(w) = &self.window
        {
            let at = w.convertPointToScreen(e.locationInWindow());
            if !objc2_foundation::NSPointInRect(at, w.frame()) {
                // The topmost window under the pointer, as the user sees them.
                let top = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(at, 0, self.mtm);
                drop_tab(self.wid, id, at, top);
                return;
            }
        }
        // FR-WIN-7: the palette over everything has the pointer; a press outside closes it.
        // A press it took keeps its drag and release, also once it has closed; a new press or a
        // move with no button starts afresh (a question may have taken the release).
        if matches!(kind, MouseKind::Down | MouseKind::RightDown | MouseKind::Move) {
            self.palette_press = false;
        }
        if self.palette_press && matches!(kind, MouseKind::Drag | MouseKind::Up | MouseKind::RightUp) {
            self.palette_press = kind == MouseKind::Drag;
            return;
        }
        if self.palette.is_some() && self.palette_mouse(x, y, kind) {
            if matches!(kind, MouseKind::Down | MouseKind::RightDown) {
                self.palette_press = true;
            }
            return;
        }
        // ADR-0019: a press on a card is the card's, with its drag and release.
        if self.notice_mouse(x, y, kind) {
            return;
        }
        // A new press starts afresh, whatever became of the last one's release.
        if matches!(kind, MouseKind::Down | MouseKind::RightDown) {
            // A right press on the line opens a menu that keeps its release (FR-WIN-6).
            self.line_press = false;
            self.line_press_path = false;
        }
        if kind == MouseKind::Down {
            self.selecting = false;
            self.mouse_button = None;
        }
        // A button pressed in the terminal is the terminal's until it is let go, over the tab bar
        // and above the window too: the selection ends, and the program hears the release.
        let held = (self.selecting || self.mouse_button.is_some())
            && matches!(kind, MouseKind::Drag | MouseKind::Up | MouseKind::RightUp);
        if y < self.layout.bar_h && !held {
            if self.clear_link() {
                self.redraw(false);
            }
            // Control+click is a right click, as everywhere in macOS (FR-TAB-16).
            let control = kind == MouseKind::Down && flags.contains(NSEventModifierFlags::Control);
            self.tab_bar_mouse(x, if control { MouseKind::RightDown } else { kind }, e.clickCount());
            if kind == MouseKind::Down {
                self.first_click = false;
            }
            return;
        }
        // FR-WIN-6: the session line takes its own presses and moves, and the drag and release
        // of a press on it; a drag begun in the terminal ends there as usual.
        if self.line_press && matches!(kind, MouseKind::Drag | MouseKind::Up | MouseKind::RightUp) {
            self.line_press = kind == MouseKind::Drag;
            // The folder opens on the release over it, as a button does.
            let over = y >= self.layout.line_top() && self.line_path.is_some_and(|(a, b)| x >= a && x < b);
            if kind == MouseKind::Up && std::mem::take(&mut self.line_press_path) && over {
                self.show_line_folder();
            }
            return;
        }
        if self.layout.line_h > 0.0
            && y >= self.layout.line_top()
            && y < self.layout.height
            && matches!(kind, MouseKind::Down | MouseKind::RightDown | MouseKind::Move)
        {
            self.line_press = kind != MouseKind::Move;
            // Control+click is a right click, as everywhere in macOS.
            let kind = if kind == MouseKind::Down && flags.contains(NSEventModifierFlags::Control) {
                MouseKind::RightDown
            } else {
                kind
            };
            self.line_mouse(x, kind);
            return;
        }
        if self.line_hover && kind == MouseKind::Move {
            self.line_hover = false;
            self.place_line();
            NSCursor::arrowCursor().set();
        }
        // Selecting past the grid scrolls the history and keeps the selection at
        // the edge row (FR-IN-8).
        let (_, top) = self.layout.grid_origin();
        let bottom = top + self.layout.rows as f32 * self.layout.cell_h;
        let inside = y >= top && y < bottom;
        let y = if held {
            if self.selecting && kind == MouseKind::Drag && !inside {
                self.scroll_by(if y < top { 1 } else { -1 });
            }
            y.clamp(top, bottom - 1.0)
        } else {
            y
        };
        if kind == MouseKind::Move {
            self.hover_mark(x, y);
            // ADR-0020: off the bar, its hover goes (a colour of its layers, no frame).
            if self.hover_tab.take().is_some() | self.bar_hover.take().is_some() {
                self.bar_sync();
            }
            let mut changed = false;
            // FR-IN-11: with Cmd held the link under the pointer is underlined; without Cmd
            // nothing is looked for.
            changed |= if flags.contains(NSEventModifierFlags::Command) {
                self.probe_link(self.layout.cell_at(x, y))
            } else {
                self.clear_link()
            };
            if changed {
                self.redraw(false);
            }
            if let Some((col, row)) = self.layout.cell_at(x, y) {
                self.mouse_moved(col, row, flags);
            }
            return;
        }
        let Some((col, row)) = self.layout.cell_at(x, y) else { return };
        // FR-HIS-6: the find bar in the top right: its buttons, or the focus for typing; a press
        // elsewhere leaves typing to the program and the marks on.
        // Its press's drag and release are the bar's; a drag or release coming from the terminal
        // goes on to it (a selection, a program's mouse report), as over the message below.
        if self.find_press && matches!(kind, MouseKind::Drag | MouseKind::Up) {
            self.find_press = kind == MouseKind::Drag;
            return;
        }
        if let Some(f) = self.find.as_mut() {
            let at = draw::find_layout(self.layout.cols);
            if let Some(at) = at.filter(|at| row == 0 && col >= at.x0)
                && matches!(kind, MouseKind::Down | MouseKind::RightDown)
            {
                self.find_press = kind == MouseKind::Down;
                if kind == MouseKind::Down {
                    match col {
                        c if c == at.up => self.find_step(true),
                        c if c == at.down => self.find_step(false),
                        c if c == at.close => self.find_close(),
                        _ => {
                            f.focused = true;
                            self.blink_restart();
                            self.redraw(false);
                        }
                    }
                }
                return;
            }
            if kind == MouseKind::Down && f.focused {
                f.focused = false;
                self.blink_restart();
                self.redraw(false);
            }
        }
        // A Cmd+click on a link is the terminal's, even when the program reads the mouse.
        if kind == MouseKind::Down {
            self.link_press = flags.contains(NSEventModifierFlags::Command) && self.link_at(col, row).is_some();
        }
        let same_cell = self.mouse_cell.replace((col, row)) == Some((col, row));
        let report = match kind {
            MouseKind::Down | MouseKind::Drag | MouseKind::Up if self.link_press => false,
            MouseKind::Down => {
                self.mouse_button = Some(0);
                self.mouse_report(0, col, row, true, false, flags)
            }
            MouseKind::RightDown => {
                self.mouse_button = Some(2);
                self.mouse_report(2, col, row, true, false, flags)
            }
            // Within a cell nothing is new to the program; the drag is still its.
            MouseKind::Drag if same_cell && self.mouse_wanted(true, flags) => true,
            MouseKind::Drag => self.mouse_report(self.mouse_button.unwrap_or(0), col, row, true, true, flags),
            MouseKind::Up | MouseKind::RightUp => {
                let b = self.mouse_button.take().unwrap_or(0);
                self.mouse_report(b, col, row, false, false, flags)
            }
            MouseKind::Move => false,
        };
        // FR-IN-13: Control+click is a right click, as everywhere in macOS, unless the program
        // reads the mouse.
        let control = kind == MouseKind::Down && flags.contains(NSEventModifierFlags::Control);
        if !report && !self.link_press && (control || kind == MouseKind::RightDown) {
            self.mouse_button = None;
            self.text_pressed(col, row, x, y);
            return;
        }
        if report || matches!(kind, MouseKind::RightDown | MouseKind::RightUp) {
            return;
        }
        let (abs, m_cols) = {
            let s = self.shared.lock().unwrap();
            (s.mirror.abs_row(row.min(s.mirror.rows.saturating_sub(1))), s.mirror.cols)
        };
        match kind {
            MouseKind::Down => {
                let clicks = e.clickCount();
                let rect = flags.contains(NSEventModifierFlags::Option);
                self.selecting = true;
                self.selection = match clicks {
                    1 => {
                        let s = self.shared.lock().unwrap();
                        let (a, b) = draw::char_at(&s.mirror, row.min(s.mirror.rows.saturating_sub(1)), col);
                        Some(Selection { rect, ..Selection::new((abs, a), (abs, b), SelectMode::Char) })
                    }
                    2 => {
                        let s = self.shared.lock().unwrap();
                        let (a, b) = draw::word_at(&s.mirror, row.min(s.mirror.rows.saturating_sub(1)), col);
                        Some(Selection::new((abs, a), (abs, b), SelectMode::Word))
                    }
                    _ => Some(Selection::new((abs, 0), (abs, m_cols.saturating_sub(1)), SelectMode::Line)),
                };
            }
            MouseKind::Drag => {
                if let Some(sel) = &mut self.selection {
                    let s = self.shared.lock().unwrap();
                    let y = row.min(s.mirror.rows.saturating_sub(1));
                    let (a, b) = match sel.mode {
                        SelectMode::Char => draw::char_at(&s.mirror, y, col),
                        SelectMode::Word => draw::word_at(&s.mirror, y, col),
                        SelectMode::Line => (0, m_cols.saturating_sub(1)),
                    };
                    sel.drag(((abs, a), (abs, b)));
                }
            }
            MouseKind::Up => {
                self.selecting = false;
                if self.selection.is_some_and(|s| s.mode == SelectMode::Char && (s.anchor, s.head) == s.from) {
                    self.selection = None;
                }
                // Cmd+click opens a link (FR-IN-10, FR-IN-11); a drag selects instead.
                self.link_press = false;
                if flags.contains(NSEventModifierFlags::Command)
                    && inside
                    && self.selection.is_none()
                    && let Some(h) = self.link_at(col, row)
                {
                    open_link(&h.target, &self.config.editor);
                }
            }
            _ => {}
        }
        self.redraw(false);
    }

    // ---- the menu of the text (FR-IN-13) ----

    /// A right click in the terminal. On the selection, it is what the menu acts on; elsewhere
    /// the link there, else the word there, selected as a text field of macOS does.
    fn text_pressed(&mut self, col: usize, row: usize, x: f32, y: f32) {
        let link = self.link_at(col, row).map(|h| h.target);
        let find = {
            let s = self.shared.lock().unwrap();
            let m = &s.mirror;
            if row >= m.rows {
                return;
            }
            let abs = m.abs_row(row);
            if !self.selection.is_some_and(|s| s.contains(abs, col)) {
                self.selection = None;
                let (a, b) = draw::word_at(m, row, col);
                let blank = m.row(row).get(col).is_none_or(|c| c.is_empty() || c.char() == Some(' '));
                if link.is_none() && !blank {
                    self.selection = Some(Selection::new((abs, a), (abs, b), SelectMode::Word));
                }
            }
            // Find looks within a line; only one on the screen is at hand.
            self.selection.filter(|s| s.anchor.0 == s.head.0).map_or(String::new(), |sel| {
                let y = (0..m.rows).find(|&y| m.abs_row(y) == sel.anchor.0);
                let (a, b) = (sel.anchor.1.min(sel.head.1), sel.anchor.1.max(sel.head.1));
                let mut text = String::new();
                for &c in y.map_or(&[][..], |y| m.row(y)).iter().take(b + 1).skip(a) {
                    match c.kind() {
                        ferma_core::CellKind::WideTail => {}
                        _ if c.is_empty() => text.push(' '),
                        _ => m.text(c, &mut text),
                    }
                }
                text.trim().to_string()
            })
        };
        self.text_menu = Some((link, find));
        self.redraw(false);
        let (wid, s) = (self.wid, f64::from(self.scale()));
        let at = (f64::from(x) / s, f64::from(y) / s);
        // After this event: the menu keeps the mouse until it closes.
        from_run_loop(move || super::overview::pop_text_menu(wid, NSPoint::new(at.0, at.1)));
    }

    /// An item of that menu was chosen: it acts on what was there when the menu opened.
    pub fn text_act(&mut self, act: state::TextAct) {
        use ferma_config::KeyAction as K;
        use state::TextAct as T;
        let Some((link, find)) = self.text_menu.take() else { return };
        match act {
            T::Copy => self.perform(K::Copy),
            T::Paste => self.perform(K::Paste),
            T::SelectAll => self.perform(K::SelectAll),
            T::CopyLastOutput => self.perform(K::CopyLastOutput),
            T::Commands => self.perform(K::CommandPalette),
            T::OpenLink => {
                if let Some(l) = link {
                    open_link(&l, &self.config.editor);
                }
            }
            T::CopyLink => {
                // A path without its line: it goes into a command or a dialog of files.
                match link {
                    Some(Opened::Url(u)) => set_clipboard(&u),
                    Some(Opened::File { path, .. } | Opened::Folder(path)) => copy_path(&path.to_string_lossy()),
                    None => {}
                }
            }
            T::Find => {
                self.find_last.clone_from(&find);
                self.find_open();
                self.find_set(find);
            }
        }
    }

    // ---- links (FR-IN-10, FR-IN-11) ----

    /// The link at a cell of the screen: an OSC 8 hyperlink, a URL in the text, or a path
    /// that exists in the folders of the session.
    fn link_at(&self, col: usize, row: usize) -> Option<Hover> {
        let (from, to, target, pid, cwd) = {
            let s = self.shared.lock().unwrap();
            let m = &s.mirror;
            if row >= m.rows || col >= m.cols {
                return None;
            }
            let (abs, cells) = (m.abs_row(row), m.row(row));
            if let Some(l) = m.link(cells[col]) {
                let same = |x: usize| m.link(cells[x]).is_some_and(|o| o.uri == l.uri);
                let a = (0..col).rev().take_while(|&x| same(x)).last().unwrap_or(col);
                let b = (col + 1..m.cols).take_while(|&x| same(x)).last().unwrap_or(col);
                return Some(Hover { from: (abs, a), to: (abs, b), target: Opened::Url(l.uri.to_string()) });
            }
            let line = links::Line::at(m, row);
            let (range, target) = links::find(&line.text, line.offset(row, col)?)?;
            let ((r0, c0), (r1, c1)) = line.cells_of(range)?;
            let tab = s.tabs.iter().find(|t| t.id == s.active);
            let (pid, cwd) = tab.map_or((0, String::new()), |t| (t.pid, t.cwd.clone()));
            ((m.abs_row(r0), c0), (m.abs_row(r1), c1), target, pid, cwd)
        };
        let target = match target {
            links::Target::Url(u) => Opened::Url(u),
            links::Target::Path { path, line, column } => {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                let network = ferma_pty::network_mounts();
                let p = links::resolve(&path, &session_folders(pid, &cwd), home.as_deref(), &network)?;
                if p.is_dir() { Opened::Folder(p) } else { Opened::File { path: p, line, column } }
            }
        };
        Some(Hover { from, to, target })
    }

    /// Looks for a link at the cell under the pointer while Cmd is held; true when what is
    /// underlined changed. A cell looked at already, or inside the link, is not looked at again.
    fn probe_link(&mut self, cell: Option<(usize, usize)>) -> bool {
        let probe = cell.map(|(col, row)| (self.shared.lock().unwrap().mirror.abs_row(row), col));
        let inside = |h: &Hover| probe.is_some_and(|p| p >= h.from && p <= h.to);
        // New output forgets the probe and the link with it: the same rows may hold other text.
        let known =
            self.link_probe.is_some() && (probe == self.link_probe || self.hover_link.as_ref().is_some_and(inside));
        if probe.is_some() && known {
            return false;
        }
        self.link_probe = probe;
        let next = cell.and_then(|(col, row)| self.link_at(col, row));
        self.set_link(next)
    }

    /// Underlines nothing and forgets the cell looked at; true when that changed something drawn.
    fn clear_link(&mut self) -> bool {
        self.link_probe = None;
        self.set_link(None)
    }

    /// Underlines `next` instead of what was; true when that changed (the caller redraws).
    fn set_link(&mut self, next: Option<Hover>) -> bool {
        if next == self.hover_link {
            return false;
        }
        if next.is_some() { NSCursor::pointingHandCursor() } else { NSCursor::arrowCursor() }.set();
        self.hover_link = next;
        true
    }

    /// The cell under the pointer now, when the pointer is over the grid of this window.
    fn pointer_cell(&self) -> Option<(usize, usize)> {
        let (w, view) = (self.window.as_ref()?, self.view.as_ref()?);
        let p = view.convertPoint_fromView(w.mouseLocationOutsideOfEventStream(), None);
        let size = view.bounds().size;
        if p.x < 0.0 || p.y < 0.0 || p.x >= size.width || p.y >= size.height {
            return None;
        }
        let scale = self.scale();
        self.layout.cell_at(p.x as f32 * scale, p.y as f32 * scale)
    }

    /// Cmd pressed or let go (flagsChanged): the link under a pointer that stays still.
    pub fn modifiers_changed(&mut self, e: &NSEvent) {
        let changed = if e.modifierFlags().contains(NSEventModifierFlags::Command) {
            self.link_probe = None;
            let cell = self.pointer_cell();
            self.probe_link(cell)
        } else {
            self.clear_link()
        };
        if changed {
            self.redraw(false);
        }
    }

    /// ADR-0020: what the bar has at `x` (pixels).
    fn bar_part(&self, x: f32) -> super::tabbar::Part {
        use super::tabbar::Part;
        let g = &self.bar_geo;
        let x = f64::from(x) / f64::from(self.scale());
        let inside = |s: crate::tabbar::Span| x >= s.0 && x < s.1;
        if g.sessions.is_some_and(inside) {
            return Part::Sessions;
        }
        if inside(g.plus) {
            return Part::Plus;
        }
        if inside(g.menu) {
            return Part::Menu;
        }
        if g.overflow.is_some_and(|o| inside(o.0)) {
            return Part::Overflow;
        }
        if g.chip.is_some_and(inside) {
            return Part::Chip;
        }
        if g.limit.is_some_and(inside) {
            return Part::Limit;
        }
        if g.keep.is_some_and(|k| inside(k.0)) {
            return Part::Keep;
        }
        let Some(&(index, (_, x1))) = g.tabs.iter().find(|t| inside(t.1)) else { return Part::Empty };
        // The tab as the bar shows it (its last layout), not as the list may be by now.
        let id = self.hits.iter().find(|h| h.index == index).map(|h| h.id);
        let close = x >= x1 - ferma_render::tabbar::TAB_CLOSE_ROOM;
        // The close button shows on the tab in front and on the one under the pointer, not on
        // one being renamed. In the key window a click is under the pointer: after a tab closes,
        // the next one slid under it closes with the next click, as in Safari. A window in the
        // back hears no moves: there a tab in the back shows no close button, and a click on its
        // number opens it.
        // A pin shows always, and obeys the same: the first click into a window in the back never
        // unpins.
        let shown = id.is_some_and(|id| {
            (id == self.active() || self.hover_tab == Some(id) || (self.focused && !self.first_click))
                && self.renaming.as_ref().is_none_or(|r| r.id != id)
        });
        if close && shown { Part::Close(index) } else { Part::Tab(index) }
    }

    fn tab_bar_mouse(&mut self, x: f32, kind: MouseKind, clicks: isize) {
        use super::tabbar::Part;
        let part = self.bar_part(x);
        let tab_id = |a: &Self, i: usize| a.hits.iter().find(|h| h.index == i).map(|h| h.id);
        let wid = self.wid;
        match kind {
            MouseKind::Move => {
                let id = match part {
                    Part::Tab(i) | Part::Close(i) => tab_id(self, i),
                    _ => None,
                };
                if id != self.hover_tab || Some(part) != self.bar_hover {
                    self.hover_tab = id;
                    self.bar_hover = Some(part);
                    self.bar_sync();
                }
            }
            MouseKind::Down => match part {
                // FR-TAB-13: the chip lists the sessions of hidden windows. Menus track the mouse:
                // they open after this event, outside the app's borrow.
                Part::Chip => {
                    from_run_loop(move || super::overview::pop_background_menu(wid));
                }
                Part::Sessions => {
                    from_run_loop(move || super::overview::pop_sessions_menu(wid));
                }
                // FR-AG-13: the list of tabs tells the limits and the agents' contexts.
                Part::Limit => self.palette_toggle(crate::palette::Mode::Tabs),
                Part::Keep => self.quick_keep_open(),
                Part::Menu => {
                    from_run_loop(move || super::overview::pop_new_menu(wid));
                }
                Part::Overflow => {
                    from_run_loop(move || super::overview::pop_tabs_menu(wid));
                }
                Part::Plus => self.new_tab(),
                // A double click on a pin: the first click made the tab an ordinary one, and its
                // close button, or the pin of the next tab, may be under the pointer now.
                Part::Close(_) | Part::Tab(_) if clicks > 1 && self.pin_pressed => {}
                Part::Close(i) => {
                    self.pin_pressed = false;
                    if let Some(id) = tab_id(self, i) {
                        // FR-TAB-15: where others have the close button a pinned tab has its pin.
                        if self.tab(id).is_some_and(|t| t.pinned) {
                            self.pin_pressed = true;
                            self.set_pinned(id, false);
                        } else {
                            self.send(&Msg::TabClose { session: id, force: false });
                        }
                    }
                }
                Part::Tab(i) => {
                    self.pin_pressed = false;
                    let Some(id) = tab_id(self, i) else { return };
                    if clicks == 2 {
                        // FR-TAB-6: rename in place; Enter keeps, Esc cancels, empty resets.
                        self.rename_tab(id);
                        return;
                    }
                    self.drag_tab = Some(id);
                    self.drag_press = (x, self.pointer.map_or(0.0, |p| p.1));
                    self.drag_grab = f64::from(x) / f64::from(self.scale())
                        - self.bar_geo.tabs.iter().find(|t| t.0 == i).map_or(0.0, |t| t.1.0);
                    self.dragging = false;
                    self.drag_at = None;
                    self.drag_sent = None;
                    self.activate(id);
                }
                // The empty bar is the title bar: a press drags the window (the view does it,
                // outside the app's borrow), a double click does what the system says.
                Part::Empty if clicks == 2 => {
                    dispatch2::DispatchQueue::main().exec_async(move || title_bar_double_click(wid));
                }
                // The quick terminal stands at its edge.
                Part::Empty => self.drag_window = self.ordinary(),
            },
            // FR-TAB-16: after this event, as the other menus of the bar.
            MouseKind::RightDown => {
                if let Part::Tab(i) | Part::Close(i) = part
                    && let Some(id) = tab_id(self, i)
                {
                    let s = f64::from(self.scale());
                    let at = self.pointer.map_or((0.0, 0.0), |p| (f64::from(p.0) / s, f64::from(p.1) / s));
                    from_run_loop(move || super::overview::pop_tab_menu(wid, id, NSPoint::new(at.0, at.1)));
                }
            }
            MouseKind::Up => self.drag_tab = None,
            _ => {}
        }
    }

    pub fn scroll(&mut self, e: &NSEvent) {
        let dy = e.scrollingDeltaY();
        // FR-WIN-7: the wheel over the palette moves its choice, a row a step.
        if self.palette.is_some() {
            let (x, y) = self.point_px(e);
            let s = f64::from(self.scale());
            if self.palette.as_ref().and_then(|p| p.hit(f64::from(x) / s, f64::from(y) / s)).is_some() {
                // A wheel's notch is a line; a trackpad gives points, six of them a row.
                self.palette_wheel += if e.hasPreciseScrollingDeltas() { dy } else { dy * 6.0 };
                let steps = (self.palette_wheel / 6.0).trunc();
                if steps != 0.0 {
                    self.palette_wheel -= steps * 6.0;
                    self.palette_step(-(steps as i32));
                }
                return;
            }
        }
        let lines = if e.hasPreciseScrollingDeltas() {
            self.scroll_accum += dy / (self.layout.cell_h as f64 / self.scale() as f64);
            let n = self.scroll_accum.trunc();
            self.scroll_accum -= n;
            n as i64
        } else {
            wheel_lines(dy)
        };
        if lines == 0 {
            return;
        }
        let modes = self.shared.lock().unwrap().mirror.modes;
        let (x, y) = self.point_px(e);
        if let Some((col, row)) = self.layout.cell_at(x, y)
            && (modes.contains(Modes::MOUSE_CLICK)
                || modes.contains(Modes::MOUSE_DRAG)
                || modes.contains(Modes::MOUSE_MOTION))
        {
            let button = if lines > 0 { 64 } else { 65 };
            for _ in 0..lines.unsigned_abs().min(10) {
                self.mouse_report(button, col, row, true, false, modifier_flags(e));
            }
            return;
        }
        if modes.contains(Modes::ALT_SCREEN) {
            // Full-screen programs without mouse support get arrow keys.
            let key = if lines > 0 { Key::Up } else { Key::Down };
            let mut out = Vec::new();
            for _ in 0..lines.unsigned_abs().min(10) {
                keys::encode(key, Mods::default(), self.key_modes(), &mut out);
            }
            self.input(&out);
            return;
        }
        self.scroll_by(lines);
    }

    /// FR-HIS-6: Cmd+F opens the find bar over the tab in front, with the last query, or
    /// gives it the focus again.
    pub fn find_open(&mut self) {
        if self.put_off(App::find_open) {
            return;
        }
        let session = self.active();
        if session == 0 {
            return;
        }
        match self.find.as_mut() {
            Some(f) if f.session == session => f.focused = true,
            _ => {
                self.find = Some(crate::find::Find::new(session, String::new()));
                let text = self.find_last.clone();
                self.find_send(text);
            }
        }
        // The terminal's cursor stops blinking while typing goes into the bar.
        self.blink_restart();
        self.redraw(false);
    }

    /// The query to fermad under a new number: what was found for the last one goes.
    fn find_send(&mut self, text: String) {
        self.find_seq = self.find_seq.wrapping_add(1);
        let id = self.find_seq;
        let Some(f) = self.find.as_mut() else { return };
        let had = f.needle.is_some();
        f.set_text(text);
        f.id = id;
        let (session, query) = (f.session, f.text.clone());
        // An empty query after an empty one has nothing to end in fermad.
        if had || !query.is_empty() {
            self.send(&Msg::Search { session, id, query: &query });
        }
    }

    /// After a reconnect: the open bar's query again (fermad may be a new one).
    fn find_again(&mut self) {
        if let Some(text) = self.find.as_ref().map(|f| f.text.clone()) {
            self.find_send(text);
        }
    }

    /// A new query: fermad searches the whole history again (the last search stops).
    fn find_set(&mut self, text: String) {
        if self.find.as_ref().is_none_or(|f| f.text == text) {
            return;
        }
        self.find_send(text);
        self.redraw(false);
    }

    /// Enter and Cmd+G go to the next match, older (`up`); Shift to the newer one.
    pub fn find_step(&mut self, up: bool) {
        if self.put_off(move |a| a.find_step(up)) {
            return;
        }
        match &self.find {
            None => self.find_open(),
            // Nothing found yet: the first matches step there by themselves (Enter typed at once
            // after the query is not lost to an answer of "none so far").
            Some(f) if f.needle.is_some() && f.total == 0 && !f.done => {}
            Some(f) if f.needle.is_some() => {
                let (session, id) = (f.session, f.id);
                if let Some(f) = self.find.as_mut() {
                    f.stepped = true;
                }
                self.send(&Msg::SearchStep { session, id, up });
            }
            Some(_) => {}
        }
    }

    /// Esc: the bar closes, its marks go, and fermad's search ends.
    pub fn find_close(&mut self) {
        let Some(f) = self.find.take() else { return };
        if !f.text.is_empty() {
            self.find_seq = self.find_seq.wrapping_add(1);
            self.send(&Msg::Search { session: f.session, id: self.find_seq, query: "" });
        }
        self.find_last = f.text;
        self.marked.clear();
        self.blink_restart();
        self.redraw(false);
    }

    /// FR-HIS-6: the bar goes with the tab it searched when fermad brings another (it closed, went to
    /// another window, a new one came): the query is kept for Cmd+F.
    fn find_left(&mut self, active: u32) {
        if self.find.as_ref().is_some_and(|f| f.session != active)
            && let Some(f) = self.find.take()
        {
            self.find_last = f.text;
            // After the frame: it draws the cursor.
            later_window(self.wid, |a| a.blink_restart());
        }
    }

    /// Cmd+↑ / Cmd+↓ (FR-HIS-8).
    pub fn prompt_jump(&mut self, up: bool) {
        if self.put_off(move |a| a.prompt_jump(up)) {
            return;
        }
        let session = self.active();
        self.send(&Msg::PromptJump { session, up });
    }

    /// The pointer over the left padding beside a command's mark (FR-HIS-8): fermad is asked
    /// once a row what it knows of the command; elsewhere the tooltip goes.
    fn hover_mark(&mut self, x: f32, y: f32) {
        let (ox, oy) = self.layout.grid_origin();
        let row = (y >= oy).then_some(((y - oy) / self.layout.cell_h) as usize);
        let (abs, tab) = {
            let s = self.shared.lock().unwrap();
            let abs = row
                .filter(|&r| x < ox && r < s.mirror.rows && draw::has_mark(s.mirror.row_flags(r)))
                .map(|r| s.mirror.abs_row(r));
            (abs, s.active)
        };
        self.tip_at = (x, y);
        if abs == self.tip_row && (abs.is_none() || tab == self.tip_tab) {
            return;
        }
        self.clear_tip();
        if let Some(row) = abs {
            self.tip_row = abs;
            self.tip_tab = tab;
            self.requests = self.requests.wrapping_add(1);
            self.tip_request = Some(self.requests);
            self.send(&Msg::CommandInfo { request: self.requests, session: tab, row });
        }
    }

    fn clear_tip(&mut self) {
        self.tip_row = None;
        self.tip_request = None;
        if let Some(v) = &self.view {
            v.setToolTip(None);
        }
    }

    fn show_command_tip(&mut self, exit: i32, millis: u32) {
        let Some(abs) = self.tip_row else { return };
        let flags = {
            let s = self.shared.lock().unwrap();
            // Asked in another tab (the answer crossed a switch): not this row's.
            if s.active != self.tip_tab { None } else { s.mirror.view_row(abs).map(|y| s.mirror.row_flags(y)) }
        };
        let Some(flags) = flags else { return };
        let done = flags.contains(ferma_core::RowFlags::DONE);
        let failed = flags.contains(ferma_core::RowFlags::FAILED);
        let text = state::command_tip(done, failed, exit, millis);
        if let Some(v) = &self.view {
            v.setToolTip(Some(&NSString::from_str(&text)));
        }
    }

    /// Moves the view into the history by `lines` (positive is back in time).
    fn scroll_by(&mut self, lines: i64) {
        let (offset, history, active) = {
            let s = self.shared.lock().unwrap();
            (s.mirror.offset as i64, s.mirror.history as i64, s.active)
        };
        let next = (offset + lines).clamp(0, history);
        if next != offset {
            self.send(&Msg::Viewport { session: active, offset: next as u64 });
        }
    }
}

/// A path to the clipboard as it goes into a shell, like a file dropped on the window (FR-IN-7):
/// a program or a file names it, and pasted it must stay a path. An ordinary one is as it is.
fn copy_path(path: &str) {
    set_clipboard(&keys::shell_quote(path));
}

fn set_clipboard(text: &str) {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    // SAFETY: a standard pasteboard type constant.
    pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

/// Cmd+click on a link (FR-IN-10, FR-IN-11): a URL in the browser, a file in the editor of
/// the settings at its line, a folder shown in Finder.
fn open_link(target: &Opened, editor: &str) {
    match target {
        Opened::Url(u) => open_url(u),
        // Opening a folder could start it: an .app is a folder.
        Opened::Folder(p) => run(vec!["/usr/bin/open".into(), "-R".into(), p.to_string_lossy().into_owned()]),
        // The default app of the file first; without one that shows files, the editor setting.
        // The app and its signature are checked off the main thread (up to a second).
        Opened::File { path, line, column } => {
            let (path, line, column, editor) = (path.clone(), *line, *column, editor.to_string());
            let _ = std::thread::Builder::new().name("ferma-open".into()).spawn(move || {
                run(default_app(&path, line, column)
                    .unwrap_or_else(|| links::editor_command(&editor, &path, line, column)))
            });
        }
    }
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecStaticCodeCreateWithPath(
        path: *const std::ffi::c_void,
        flags: u32,
        code: *mut *const std::ffi::c_void,
    ) -> i32;
    fn SecRequirementCreateWithString(
        text: *const std::ffi::c_void,
        flags: u32,
        requirement: *mut *const std::ffi::c_void,
    ) -> i32;
    fn SecStaticCodeCheckValidity(
        code: *const std::ffi::c_void,
        flags: u32,
        requirement: *const std::ffi::c_void,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const std::ffi::c_void);
}

/// The app is intact and signed for its bundle id by the developer `signature_requirement` names:
/// the whole bundle is checked — resources and nested bundles included — since the command run
/// may be a script inside it, or load a framework inside it. A bundle id in an Info.plist alone is anyone's to
/// write. Takes up to a second for a large IDE: called off the main thread.
fn signed_as(app: &Path, id: &str) -> bool {
    links::signature_requirement(id).is_some_and(|r| meets(app, &r))
}

const CHECK_NESTED: u32 = 1 << 3;
const STRICT: u32 = 1 << 4;

/// The whole app — resources and the bundles nested in it (frameworks, helper apps) included —
/// is intact and meets a code signing requirement.
fn meets(app: &Path, requirement: &str) -> bool {
    let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&app.to_string_lossy()));
    let text = NSString::from_str(requirement);
    // SAFETY: NSURL and NSString are toll-free bridged to CFURL and CFString and outlive the
    // calls; the code and requirement objects the calls create are released once each.
    unsafe {
        let (mut code, mut req) = (std::ptr::null(), std::ptr::null());
        let made = SecStaticCodeCreateWithPath(Retained::as_ptr(&url).cast(), 0, &mut code) == 0
            && SecRequirementCreateWithString(Retained::as_ptr(&text).cast(), 0, &mut req) == 0;
        // kSecCSCheckNestedCode | kSecCSStrictValidate: frameworks and helper apps inside count too.
        let valid = made && SecStaticCodeCheckValidity(code, CHECK_NESTED | STRICT, req) == 0;
        for p in [code, req] {
            if !p.is_null() {
                CFRelease(p);
            }
        }
        valid
    }
}

/// `xed` can open files: the developer folder (`developer_dir`, else the one xcode-select names)
/// has it. Off the main thread: xcrun takes a moment.
fn xed_works(developer_dir: Option<&Path>) -> bool {
    let mut c = std::process::Command::new("/usr/bin/xcrun");
    c.args(["--find", "xed"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Some(d) = developer_dir {
        c.env("DEVELOPER_DIR", d);
    }
    c.status().is_ok_and(|s| s.success())
}

/// FR-IN-11: the command that opens a file in its default app (LaunchServices), at its line in
/// a known editor; None when it has none, or one that would run the file rather than show it.
fn default_app(path: &Path, line: Option<u32>, column: Option<u32>) -> Option<Vec<String>> {
    use std::os::unix::fs::PermissionsExt;
    let runs = std::fs::metadata(path).map_or(true, |m| m.permissions().mode() & 0o111 != 0);
    let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let app = objc2_app_kit::NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&url)?;
    let app_path = PathBuf::from(app.path()?.to_string());
    let bundle = objc2_foundation::NSBundle::bundleWithURL(&app)?;
    let id = bundle.bundleIdentifier()?.to_string();
    let exe = bundle.executableURL().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())).unwrap_or_default();
    let commands = links::default_app_commands(path, runs, &app_path, &id, &exe, line, column);
    // Xcode opens through the system's own xed, which starts the Xcode of xcode-select, not
    // the app LaunchServices names: nothing of that app runs.
    let system_tool = commands.first().is_some_and(|a| a[0] == "/usr/bin/xed");
    // xed works only when xcode-select names an Xcode: the Command Line Tools have none, and
    // the file would silently not open. Then the editor setting opens it.
    if commands.is_empty() || (system_tool && !xed_works(None)) || (!system_tool && !signed_as(&app_path, &id)) {
        return None;
    }
    commands.into_iter().find(|argv| Path::new(&argv[0]).exists())
}

/// A URL. A file link is shown in Finder, never opened: the visible text of a link can say
/// anything, and opening could run the file.
fn open_url(uri: &str) {
    let open = |args: &[&str]| run(["/usr/bin/open"].iter().chain(args).map(|s| s.to_string()).collect());
    if uri.starts_with("file://") {
        open(&["-R", uri]);
    } else if uri.starts_with("http://") || uri.starts_with("https://") || uri.starts_with("mailto:") {
        open(&[uri]);
    }
}

/// The message when fermad is gone and did not come back.
fn fermad_gone() -> Banner {
    Banner::with(
        draw::Topic::Connection,
        "fermad has stopped: its sessions have ended. Start it again to go on.",
        &[BannerAction::StartFermad],
    )
}

/// The message about lines of the settings file that cannot be used.
fn settings_banner(warnings: &[String]) -> Banner {
    Banner::with(
        draw::Topic::Settings,
        format!("Some settings are not used: their defaults apply for {}.", warnings.join("; ")),
        &[BannerAction::OpenSettingsFile],
    )
}

/// How long the tab of a BEL stays lit (FR-VT-12).
const BELL_FLASH: Duration = Duration::from_millis(400);

/// Bell sounds asked for, for the AppKit tests; the sound itself is not played there.
#[cfg(feature = "appkit-tests")]
pub static BEEPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Commands that links started, for the AppKit tests; `open` itself is not run there.
#[cfg(feature = "appkit-tests")]
pub static OPENED: std::sync::Mutex<Vec<Vec<String>>> = std::sync::Mutex::new(Vec::new());

/// Starts the program of a link without waiting for it. `~/` at the start is the home
/// folder; a bare name is found as in a terminal, through the PATH of a login shell (an app
/// started from the Dock has only the system folders in its PATH).
fn run(mut argv: Vec<String>) {
    #[cfg(feature = "appkit-tests")]
    {
        OPENED.lock().unwrap().push(argv.clone());
        if argv.first().is_some_and(|a| a == "/usr/bin/open") {
            return;
        }
    }
    let Some(first) = argv.first_mut() else { return };
    if let Some(rest) = first.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        *first = Path::new(&home).join(rest).to_string_lossy().into_owned();
    }
    let mut cmd = if argv[0].contains('/') {
        let mut c = std::process::Command::new(&argv[0]);
        c.args(&argv[1..]);
        c
    } else {
        // The words go to the shell as arguments, never as text it would parse.
        let mut c = std::process::Command::new(login_shell());
        c.args(["-l", "-c", "exec \"$@\"", "ferma"]).args(&argv);
        c
    };
    let null = std::process::Stdio::null;
    if let Ok(child) = cmd.stdin(null()).stdout(null()).stderr(null()).spawn() {
        reap(child);
    }
}

/// The user's login shell when it reads `-c` as sh does, else zsh.
fn login_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.file_name().is_some_and(|n| ["zsh", "bash", "sh", "ksh", "dash"].iter().any(|s| n == *s)))
        .unwrap_or_else(|| PathBuf::from("/bin/zsh"))
}

/// Folders a relative path from the output of a session may start from: those of the
/// program in front and of the shell, and the one the session reported last.
fn session_folders(pid: i32, reported: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if pid > 0 {
        let front = ferma_pty::terminal_foreground(pid).and_then(ferma_pty::process_cwd);
        out.extend(front.into_iter().chain(ferma_pty::process_cwd(pid)));
    }
    if !reported.is_empty() {
        out.push(PathBuf::from(reported));
    }
    out.dedup();
    out
}

/// The appearance the app shows now is a dark one.
pub fn system_is_dark(mtm: MainThreadMarker) -> bool {
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: AppKit's appearance name constants.
    let names = unsafe { [NSAppearanceNameAqua, NSAppearanceNameDarkAqua] };
    app.effectiveAppearance()
        .bestMatchFromAppearancesWithNames(&NSArray::from_slice(&names))
        .is_some_and(|n| &*n == names[1])
}

/// What tells an edit of the settings file apart without reading it.
fn settings_stamp() -> Option<(SystemTime, u64)> {
    let link = ferma_config::path();
    let target = std::fs::canonicalize(&link).unwrap_or(link);
    let m = std::fs::metadata(target).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// FR-WIN-9: true the first time on this Mac (and marks it); a flag in the app's defaults.
/// The window's scenarios see it only when they ask (FERMA_TEST_WELCOME) and mark nothing.
fn first_start() -> bool {
    first_time("FermaWelcomed", "FERMA_TEST_WELCOME")
}

/// True the first time on this Mac for `key`, a flag in the app's defaults; the window's
/// scenarios see it once a run and only when they ask (the variable `test`).
fn first_time(key: &'static str, test: &str) -> bool {
    #[cfg(feature = "appkit-tests")]
    {
        thread_local! {
            static SHOWN: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        std::env::var_os(test).is_some()
            && SHOWN.with(|s| {
                let first = !s.borrow().contains(&key);
                s.borrow_mut().push(key);
                first
            })
    }
    #[cfg(not(feature = "appkit-tests"))]
    {
        let _ = test;
        let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(key);
        if defaults.boolForKey(&key) {
            return false;
        }
        defaults.setBool_forKey(true, &key);
        true
    }
}

fn frame_rect(f: Place) -> NSRect {
    let v = |x: i32| f64::from(x);
    NSRect::new(NSPoint::new(v(f.x), v(f.y)), NSSize::new(v(f.w), v(f.h)))
}

/// Enough of `r` is on a screen to see the window and take hold of its title bar: the screen it
/// was on may be gone.
fn on_screen(r: NSRect, mtm: MainThreadMarker) -> bool {
    let top = r.origin.y + r.size.height;
    objc2_app_kit::NSScreen::screens(mtm).iter().any(|s| {
        let v = s.visibleFrame();
        let width = (r.origin.x + r.size.width).min(v.origin.x + v.size.width) - r.origin.x.max(v.origin.x);
        width >= 120.0 && top <= v.origin.y + v.size.height + 1.0 && top - 40.0 >= v.origin.y
    })
}

/// The autosave name of the first window's frame.
const MAIN_FRAME: &str = "FermaMain";

/// The frame AppKit saved under `name`.
fn saved_frame(name: &str) -> Option<NSRect> {
    let key = NSString::from_str(&format!("NSWindow Frame {name}"));
    let text = objc2_foundation::NSUserDefaults::standardUserDefaults().stringForKey(&key)?.to_string();
    let (x, y, w, h) = parse_frame(&text)?;
    Some(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)))
}

/// "x y width height" and the screen after them, as AppKit writes a frame; None for
/// anything else (a hand-made value must not reach `initWithContentRect`).
fn parse_frame(text: &str) -> Option<(f64, f64, f64, f64)> {
    let v: Vec<f64> = text.split_whitespace().take(4).map_while(|n| n.parse().ok()).collect();
    match v[..] {
        [x, y, w, h] if v.iter().all(|n| n.is_finite()) && w > 0.0 && h > 0.0 => Some((x, y, w, h)),
        _ => None,
    }
}

impl Drop for App {
    /// ADR-0020: the copy of a dragged tab is a window of its own: it goes with its window,
    /// whatever ended the drag.
    fn drop(&mut self) {
        if let Some((w, _)) = self.ghost.take() {
            w.orderOut(None);
            w.close();
        }
    }
}

/// A tab's title in the bar. FR-AG-10: a muted tab says so before it (a long title is cut at
/// its end, the mark stays).
fn bar_title(t: &draw::Tab) -> String {
    if t.muted { format!("🔕 {}", t.title) } else { t.title.clone() }
}

/// ADR-0020: the bar's colours from the theme: its ground, the tab in front in the terminal's
/// ground, a hover a step toward the text, the accent the theme's colour of progress.
fn bar_colors(t: &Theme) -> super::tabbar::Colors {
    use crate::theme::mix;
    super::tabbar::Colors {
        bar: t.bar,
        active: t.background,
        hover: crate::theme::bar_hover(t),
        separator: mix(t.bar_text, t.bar, 0.10),
        rule: t.rule,
        accent: t.notice_kinds[Kind::Progress as usize],
        flash: mix(t.notice_kinds[Kind::Warning as usize], t.bar, 0.3),
        icon: t.bar_dim,
        pin: t.pin,
        pin_front: t.bar_text,
        pill: mix(t.bar_text, t.bar, 0.08),
        lift: t.tab_lift,
    }
}

/// Unix seconds.
fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// FR-AG-13: how many of the account's limits are still to show (not reset).
fn limits_shown(l: &ferma_proto::Limits) -> usize {
    crate::tabbar::limits_now(l, unix_now()).len()
}

/// `tabbar::limit_texts` by the clock on the wall here.
fn limit_texts(l: &ferma_proto::Limits, as_of: u64) -> Vec<(String, crate::tabbar::Level)> {
    let now = unix_now();
    crate::tabbar::limit_texts(l, as_of, now, |t| ferma_pty::when(t, now))
}

/// FR-AG-13: the model and the effort of the agent of `t`, as the list of tabs says them.
fn model_told(t: &draw::Tab) -> String {
    [t.model.as_str(), t.effort.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// The chip's text in runs of the theme's colours: its mark, the count, the part about waiting
/// sessions.
fn chip_runs(c: &draw::Chip, t: &Theme) -> Vec<(String, ferma_render::Rgba)> {
    let k = |kind: Kind| t.notice_kinds[kind as usize];
    let mark = match c.mark {
        "◆" => k(Kind::Warning),
        "●" => k(Kind::Progress),
        "✓" => k(Kind::Done),
        _ => k(Kind::Info),
    };
    let mut runs = vec![(c.mark.to_string(), mark)];
    match c.waiting_from {
        Some(at) => {
            let head: String = c.text.chars().take(at).collect();
            let tail: String = c.text.chars().skip(at).collect();
            runs.push((head.trim_end().to_string(), t.bar_text));
            runs.push((tail, k(Kind::Warning)));
        }
        None => runs.push((c.text.clone(), t.bar_text)),
    }
    runs
}

/// ADR-0020: a double click on the empty bar does what System Settings says of a title bar's
/// (Desktop & Dock: zoom, or minimize, or nothing).
fn title_bar_double_click(wid: usize) {
    let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
    // The setting of macOS 11 on; before it, a yes or no for minimizing.
    let action =
        defaults.stringForKey(&NSString::from_str("AppleActionOnDoubleClick")).map(|s| s.to_string()).or_else(|| {
            defaults.boolForKey(&NSString::from_str("AppleMiniaturizeOnDoubleClick")).then(|| "Minimize".to_string())
        });
    let Some(w) = with_window(wid, |a| a.window.clone()).flatten() else { return };
    match action.as_deref() {
        Some("Minimize") => w.performMiniaturize(None),
        Some("None") => {}
        _ => w.performZoom(None),
    }
}

/// Layer changes without Core Animation's implicit animations.
fn with_no_animation(f: impl FnOnce()) {
    objc2_quartz_core::CATransaction::begin();
    objc2_quartz_core::CATransaction::setDisableActions(true);
    f();
    objc2_quartz_core::CATransaction::commit();
}

/// How long after the last frame the window rests (NFR-MEM-5). The first frame after
/// a rest makes a drawable again (about 1 ms more); pauses in typing are mostly
/// shorter than this.
const REST_AFTER: Duration = Duration::from_secs(5);

/// FR-TAB-12: how often the open list of tabs samples the sessions' processes, and how soon after
/// the first time: CPU is what was used between two samples.
const OVERVIEW_EVERY: Duration = Duration::from_secs(2);
const OVERVIEW_SECOND: Duration = Duration::from_millis(500);

/// A list of tabs narrower than this (points) says no limits beside its keys.
const LIMITS_MIN_WIDTH: f64 = 560.0;

/// FR-TAB-12: a tab as its row is drawn, in the colours of the theme that read on its ground.
fn tab_row(item: &crate::palette::TabItem, selected: bool, t: &Theme) -> ferma_render::palette::TabRow {
    use crate::tabbar::{CONTEXT_SHOWN, Level, level};
    let ground = if selected { t.selection } else { t.notice_card };
    let card_color = |hue: ferma_render::Rgba, ratio: f32| crate::theme::card_color(t, ground, hue, ratio);
    let ink = |lv: Level| match lv {
        Level::Calm => None,
        Level::Warn => Some(card_color(t.notice_kinds[Kind::Warning as usize], 4.5)),
        Level::Bad => Some(card_color(t.notice_kinds[Kind::Error as usize], 4.5)),
    };
    ferma_render::palette::TabRow {
        mark: (item.mark.0, card_color(item.mark.1, 3.0)),
        sign: item.agent.map(|a| crate::tabbar::agent_sign_on_card(a, t, ground)),
        pinned: item.pinned,
        place: item.place(),
        here: item.here,
        now: item.now.parts().map(|(s, lv)| (s.to_string(), ink(lv))).collect(),
        folder: item.folder.clone(),
        branch: item.branch.clone(),
        model: item.model.clone(),
        context: item.context.map_or_else(Default::default, |c| (format!("{c}%"), ink(level(c, CONTEXT_SHOWN)))),
        cpu: item.usage.as_ref().map(crate::palette::cpu_text).unwrap_or_default(),
        memory: item.usage.as_ref().map(|u| crate::palette::bytes_text(u.bytes)).unwrap_or_default(),
    }
}

fn schedule_rest(wid: usize, after: Duration) {
    if let Ok(t) = dispatch2::DispatchTime::try_from(after) {
        let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, |a| a.rest_tick()));
    }
}

fn schedule_bar(wid: usize, generation: u64, after: Duration) {
    if let Ok(t) = dispatch2::DispatchTime::try_from(after) {
        let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, move |a| a.bar_tick(generation)));
    }
}

fn schedule_line(wid: usize, generation: u64, after: Duration) {
    if let Ok(t) = dispatch2::DispatchTime::try_from(after) {
        let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, move |a| a.line_tick(generation)));
    }
}

/// FR-WIN-6: the menu of the session line; its items go to the window's view.
fn pop_line_menu(wid: usize, at: NSPoint) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(view) = with_window(wid, |a| a.view.clone()).flatten() else { return };
    let menu = objc2_app_kit::NSMenu::new(mtm);
    for (title, sel) in
        [("Copy Path", objc2::sel!(copySessionPath:)), ("Show in Finder", objc2::sel!(showSessionFolder:))]
    {
        let item = objc2_app_kit::NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(title));
        // SAFETY: the view answers the selector and outlives the menu (the window holds it); the
        // item goes to this window's view, also when another window is key.
        unsafe {
            item.setAction(Some(sel));
            item.setTarget(Some(&view));
        }
        menu.addItem(&item);
    }
    if super::overview::holding() {
        super::overview::hold(&menu);
        return;
    }
    let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&view));
}

/// A folder Finder would open as a document rather than show: anything with an extension
/// (most packages have one; a plain folder rarely does), a folder with Contents (an app), or
/// what LaunchServices takes for a package (the bundle bit, a package type of some app). It
/// fails closed: such a path is only shown in its folder (`open -R`).
fn is_package(p: &Path) -> bool {
    if p.extension().is_some() || p.join("Contents").is_dir() {
        return true;
    }
    // NSWorkspace is thread-safe; this runs off the main thread.
    objc2_app_kit::NSWorkspace::sharedWorkspace().isFilePackageAtPath(&NSString::from_str(&p.to_string_lossy()))
}

/// For the tests: the pointer is the hand (over the session line's folder).
pub fn cursor_is_hand() -> bool {
    NSCursor::currentCursor() == NSCursor::pointingHandCursor()
}

/// The home folder as the session's folder spells it: a process reports its folder with
/// symlinks resolved (/private/var/… for /var/…), so the real path of HOME when they differ.
pub(super) fn ferma_pty_home(cwd: &str) -> String {
    static REAL: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    let (home, real) = REAL.get_or_init(|| {
        let home = std::env::var("HOME").unwrap_or_default();
        let real = std::fs::canonicalize(&home).map_or_else(|_| home.clone(), |p| p.to_string_lossy().into_owned());
        (home, real)
    });
    if cwd.starts_with(real.as_str()) && !cwd.starts_with(home.as_str()) { real.clone() } else { home.clone() }
}

fn schedule_blink(wid: usize, generation: u64) {
    if let Ok(t) = dispatch2::DispatchTime::try_from(Duration::from_millis(500)) {
        let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, move |a| a.blink_tick(generation)));
    }
}

/// Waits for a child on a small thread so that it does not stay a zombie.
fn reap(mut child: std::process::Child) {
    let _ = std::thread::Builder::new().stack_size(64 * 1024).spawn(move || child.wait());
}

#[cfg(test)]
mod windowless_tests {
    //! The window's own logic without a window on the screen: events go in as AppKit gives them,
    //! what the window tells fermad is read at the other end of its connection.
    use super::*;
    use objc2_app_kit::NSEventType;
    use std::os::unix::net::{UnixListener, UnixStream};

    /// fermad's end of the connection, read by a thread of its own: a socket holds little, and
    /// the window writes a large paste without a pause.
    struct Far {
        stream: UnixStream,
        came: std::sync::mpsc::Receiver<String>,
    }

    impl Far {
        fn new(stream: UnixStream) -> Far {
            let (tell, came) = std::sync::mpsc::channel();
            let mut from = stream.try_clone().unwrap();
            std::thread::spawn(move || {
                let mut reader = ferma_proto::FrameReader::default();
                loop {
                    while !reader.has_frame().unwrap() {
                        if !matches!(reader.read_from(&mut from), Ok(1..)) {
                            return;
                        }
                    }
                    let (kind, payload) = reader.next_frame().unwrap().unwrap();
                    let _ = tell.send(match Msg::decode(kind, payload).unwrap() {
                        Msg::Input { session, bytes } => format!("{session}<{}", bytes.escape_ascii()),
                        Msg::Paste { session, bytes } => format!("{session}<<{}", bytes.escape_ascii()),
                        m => format!("{m:?}"),
                    });
                }
            });
            Far { stream, came }
        }

        /// The messages that came since the last look: input as text, others as `Debug` has them.
        fn got(&mut self) -> Vec<String> {
            std::iter::from_fn(|| self.came.recv_timeout(Duration::from_millis(100)).ok()).collect()
        }
    }

    fn pair() -> (ferma_client::Conn, Far) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("ferma-app-{}-{n}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let conn = ferma_client::Conn::connect(&path).unwrap();
        let far = Far::new(listener.accept().unwrap().0);
        let _ = std::fs::remove_file(&path);
        (conn, far)
    }

    /// Tabs 1 (in front) and 2 with the focus. Its number in fermad stays unknown (0), so it does
    /// not look for fermad by itself: a test never reaches the one in use.
    fn app() -> (App, Far) {
        // SAFETY: nothing here touches the screen; each test has a window state of its own.
        let mtm = unsafe { MainThreadMarker::new_unchecked() };
        let (conn, far) = pair();
        let shared: SharedRef = Default::default();
        {
            let mut s = shared.lock().unwrap();
            s.tabs = [1, 2].map(|id| draw::Tab { id, title: format!("t{id}"), ..Default::default() }).into();
            (s.active, s.mirror.session) = (1, 1);
        }
        let mut a = App::new(mtm, Config::default(), Vec::new(), shared, conn.writer().unwrap(), 0);
        (a.restore, a.focused, a.heard) = (false, true, (0, 1));
        (a, far)
    }

    fn modes(a: &App, m: Modes) {
        a.shared.lock().unwrap().mirror.modes = m;
    }

    fn both(a: Modes, b: Modes) -> Modes {
        Modes::from_raw(a.raw() | b.raw())
    }

    /// Without a view every event is at (0, 0): over the tab bar, unless a test takes it away.
    fn mouse(a: &mut App, event: NSEventType, kind: MouseKind) {
        let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            event, NSPoint::new(0.0, 0.0), NSEventModifierFlags::empty(), 0.0, 0, None, 0, 1, 1.0);
        a.mouse(&e.unwrap(), kind);
    }

    #[test]
    fn a_button_let_go_over_the_tab_bar_ends_what_it_began() {
        // Review: a selection let go there never ended, and the bar took no click after it.
        let (mut a, mut far) = app();
        a.selecting = true;
        a.selection = Some(Selection::new((3, 4), (3, 4), SelectMode::Char));
        mouse(&mut a, NSEventType::LeftMouseUp, MouseKind::Up);
        assert!(!a.selecting);
        // The program that has the press hears the release (FR-VT-14).
        modes(&a, both(Modes::MOUSE_CLICK, Modes::MOUSE_SGR));
        a.mouse_button = Some(0);
        mouse(&mut a, NSEventType::LeftMouseUp, MouseKind::Up);
        assert_eq!((far.got(), a.mouse_button), (vec!["1<\\x1b[<0;1;1m".to_string()], None));
        // A press there is the bar's.
        mouse(&mut a, NSEventType::LeftMouseDown, MouseKind::Down);
        assert_eq!((far.got(), a.mouse_button, a.selecting), (Vec::new(), None, false));
    }

    #[test]
    fn the_pointer_is_told_of_when_it_comes_to_another_cell() {
        // FR-VT-14, mode 1003: a move with no button was never told, and a drag at every event.
        let (mut a, mut far) = app();
        (a.layout.bar_h, a.layout.line_h) = (0.0, 0.0);
        modes(&a, both(Modes::MOUSE_MOTION, Modes::MOUSE_SGR));
        a.selection = Some(Selection::new((3, 4), (3, 9), SelectMode::Char));
        let moved = |a: &mut App| mouse(a, NSEventType::MouseMoved, MouseKind::Move);
        moved(&mut a);
        moved(&mut a);
        assert_eq!(far.got(), ["1<\\x1b[<35;1;1M"]);
        assert!(a.selection.is_some(), "nobody typed");
        a.mouse_button = Some(0);
        for _ in 0..3 {
            mouse(&mut a, NSEventType::LeftMouseDragged, MouseKind::Drag);
        }
        assert_eq!(far.got(), Vec::<String>::new(), "still in that cell");
        a.mouse_cell = None;
        mouse(&mut a, NSEventType::LeftMouseDragged, MouseKind::Drag);
        assert_eq!(far.got(), ["1<\\x1b[<32;1;1M"]);
        // Not over the history, whose rows are not the program's; nor to one that asked for drags.
        a.mouse_button = None;
        (a.mouse_cell, a.shared.lock().unwrap().mirror.offset) = (None, 5);
        moved(&mut a);
        a.shared.lock().unwrap().mirror.offset = 0;
        modes(&a, both(Modes::MOUSE_DRAG, Modes::MOUSE_SGR));
        moved(&mut a);
        assert_eq!(far.got(), Vec::<String>::new());
    }

    #[test]
    fn a_program_hears_of_the_focus() {
        // FR-VT-4, mode 1004 (Claude Code asks for it): nobody told it.
        let (mut a, mut far) = app();
        let told = |far: &mut Far| far.got().into_iter().filter(|m| m.contains('<')).collect::<Vec<_>>();
        // Turned on in the window with the focus: that goes without saying, as in xterm.
        a.focus_follow();
        modes(&a, Modes::FOCUS_EVENTS);
        a.focus_follow();
        assert_eq!(told(&mut far), Vec::<String>::new());
        a.focus_changed(false);
        a.focus_changed(true);
        assert_eq!(told(&mut far), ["1<\\x1b[O", "1<\\x1b[I"]);
        // Another tab comes in front, its screen a moment later; its program has the mode on.
        a.shared.lock().unwrap().active = 2;
        a.focus_follow();
        assert_eq!(told(&mut far), ["1<\\x1b[O"]);
        a.shared.lock().unwrap().mirror.session = 2;
        a.focus_follow();
        a.focus_follow();
        assert_eq!(told(&mut far), ["2<\\x1b[I"]);
        // One that did not ask hears nothing.
        modes(&a, Modes::default());
        a.focus_changed(false);
        assert_eq!(told(&mut far), Vec::<String>::new());
    }

    /// Tabs 1–4, 1 in front.
    fn four() -> (App, Far) {
        let (a, far) = app();
        let tab = |id| draw::Tab { id, title: format!("t{id}"), ..Default::default() };
        a.shared.lock().unwrap().tabs = [1, 2, 3, 4].map(tab).into();
        (a, far)
    }

    /// fermad does not do request `n`: `why`, an error or a question, and then that.
    fn refuses(a: &App, why: Msg<'_>, n: u32) {
        let mut s = a.shared.lock().unwrap();
        crate::state::apply(&mut s, why);
        crate::state::apply(&mut s, Msg::TabsRefused { n });
    }

    /// The tabs as fermad tells them once it has done `asked` requests for another tab in front.
    fn told(a: &mut App, active: u32, ids: &[u32], asked: u32) {
        comes(a, active, ids, asked);
        a.on_network();
    }

    /// The same, but the window has not heard of it yet: only the network thread was here.
    fn comes(a: &App, active: u32, ids: &[u32], asked: u32) {
        let mut list = ferma_proto::ListBuf::default();
        for &id in ids {
            list.push_session(&ferma_proto::SessionInfo { id, ..Default::default() });
        }
        let m = Msg::WindowState { window: 0, active, unclaimed: 0, asked, tabs: list.as_list() };
        crate::state::apply(&mut a.shared.lock().unwrap(), m);
    }

    /// The screen of the tab in front comes, after the word of which it is.
    fn seen(a: &mut App) {
        {
            let mut s = a.shared.lock().unwrap();
            s.mirror.session = s.active;
        }
        a.on_network();
        keys_go(a);
    }

    /// The keys that waited and can go now, as the run loop hands them on.
    fn keys_go(a: &mut App) {
        while a.resume() {
            let e = a.take_key().unwrap();
            strike(a, &e);
            a.key_done();
        }
    }

    /// A key as AppKit gives it, to the shortcuts first when Cmd is held.
    fn strike(a: &mut App, e: &NSEvent) {
        let cmd = e.modifierFlags().contains(NSEventModifierFlags::Command);
        if (cmd && a.key_binding(e)) || a.key_down(e) != KeyOutcome::Interpret {
            return;
        }
        a.insert_text(&e.characters().unwrap().to_string());
    }

    fn event(code: u16, typed: &str, flags: NSEventModifierFlags) -> Retained<NSEvent> {
        event_at(objc2_foundation::NSProcessInfo::processInfo().systemUptime(), code, typed, flags)
    }

    /// The same, pressed at `t`: seconds since the Mac started.
    fn event_at(t: f64, code: u16, typed: &str, flags: NSEventModifierFlags) -> Retained<NSEvent> {
        let typed = NSString::from_str(typed);
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown, NSPoint::new(0.0, 0.0), flags, t, 0, None, &typed, &typed, false, code,
        )
        .unwrap()
    }

    fn types(a: &mut App, text: &str) {
        for c in text.chars() {
            strike(a, &event(if c == '\r' { 36 } else { 7 }, &c.to_string(), NSEventModifierFlags::empty()));
        }
    }

    fn up(a: &mut App) {
        strike(a, &event(126, "\u{F700}", NSEventModifierFlags::empty()));
    }

    /// What the programs of the tabs were sent since the last look.
    fn sent(far: &mut Far) -> Vec<String> {
        far.got().into_iter().filter(|m| m.contains('<')).collect()
    }

    /// What was asked about tabs since the last look: "2" activates it, "close 2" and so on.
    fn asked(far: &mut Far) -> Vec<String> {
        let id = |m: &str| m.split("session: ").nth(1).unwrap().split([' ', ',']).next().unwrap().to_string();
        let one = |m: String| match m.split(' ').next()? {
            "TabActivate" => Some(id(&m)),
            "TabClose" => Some(format!("close {}", id(&m))),
            "ClearHistory" => Some(format!("clear {}", id(&m))),
            "SetPinned" => Some(format!("pin {}", id(&m))),
            "CopyLastOutput" => Some(format!("copy {}", id(&m))),
            "TabNew" => Some("new".into()),
            _ => None,
        };
        far.got().into_iter().filter_map(one).collect()
    }

    /// FR-TAB-4: the arrows held down, or pressed while fermad or the window is busy: each press is a
    /// step, though the tab in front is known only from the answer.
    #[test]
    fn a_step_to_the_tab_beside_does_not_wait_for_the_one_before() {
        const ALL: [u32; 4] = [1, 2, 3, 4];
        let (mut a, mut far) = four();
        for d in [1, 1, -1] {
            a.cycle_tab(d);
        }
        assert_eq!(asked(&mut far), ["2", "3", "2"]);
        // Review: the answers to the first two; tab 2 in front is not yet the end of the way.
        told(&mut a, 2, &ALL, 1);
        told(&mut a, 3, &ALL, 2);
        a.cycle_tab(1);
        assert_eq!(asked(&mut far), ["3"], "from 2, asked for last");
        // All of them in one answer, and another tab brought in front later (`fermactl focus`).
        told(&mut a, 3, &ALL, 4);
        told(&mut a, 1, &ALL, 4);
        a.cycle_tab(1);
        assert_eq!(asked(&mut far), ["2"]);
    }

    #[test]
    fn tabs_that_come_and_go_do_not_mislead_a_step() {
        // FR-TAB-4, review: the number of tabs was taken for an answer.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        a.cycle_tab(1);
        told(&mut a, 1, &[1, 2, 3], 0);
        a.cycle_tab(1);
        assert_eq!(asked(&mut far), ["2", "3", "1"], "tab 4 ended: around from 3");
        // One closed and one opened in the same answer.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        told(&mut a, 5, &[1, 2, 3, 5], 1);
        a.cycle_tab(1);
        assert_eq!(asked(&mut far), ["2", "1"], "around from 5");
        // The tab on its way to the front ended: from the one that stays there; Cmd+W is about it alone.
        for close in [false, true] {
            let (mut a, mut far) = four();
            told(&mut a, 3, &[1, 2, 3, 4], 0);
            a.cycle_tab(1);
            told(&mut a, 3, &[1, 2, 3], 0);
            if close {
                a.close_tab(false);
            }
            a.cycle_tab(-1);
            assert_eq!(asked(&mut far), if close { ["4", "close 4"] } else { ["4", "2"] });
            if close {
                told(&mut a, 3, &[1, 2, 3], 2);
                assert_eq!(asked(&mut far), ["2"]);
            }
        }
    }

    #[test]
    fn a_step_while_fermad_is_away_leaves_nothing_behind() {
        // FR-TAB-4, FR-SES-10, review: the first step after a hand-over went from a tab that was
        // asked for when nobody listened.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        a.cycle_tab(1);
        a.connected = false;
        a.cycle_tab(1);
        a.new_tab();
        a.cycle_tab(1);
        assert_eq!(asked(&mut far), ["2", "3"]);
        let mut far = another_fermad(&mut a);
        told(&mut a, 1, &[1, 2, 3, 4], 0);
        a.cycle_tab(1);
        assert_eq!(asked(&mut far), ["2"]);
        // Nor does a step that waited for a new tab.
        a.new_tab();
        a.cycle_tab(1);
        assert_eq!(asked(&mut far), ["new"]);
        a.connected = false;
        let mut far = another_fermad(&mut a);
        told(&mut a, 1, &[1, 2, 3, 4], 0);
        assert_eq!(asked(&mut far), [] as [&str; 0]);
    }

    fn another_fermad(a: &mut App) -> Far {
        let (mut conn, mut far) = pair();
        let mut out = Vec::new();
        Msg::Welcome { version: ferma_proto::VERSION, daemon: "", build: "", run: "" }.encode(&mut out);
        std::io::Write::write_all(&mut far.stream, &out).unwrap();
        conn.hello(ferma_proto::ClientKind::Window).unwrap();
        a.reconnected(Ok(conn));
        far
    }

    #[test]
    fn each_message_that_changes_the_tabs_is_counted_by_send() {
        // FR-TAB-4, review: a close from the question or the menu of a tab was not, and the commands
        // after it went by the tabs of before.
        let none = ferma_proto::ListBuf::default();
        let (cols, rows) = (80, 24);
        let on = |session| {
            [
                Msg::TabClose { session, force: true },
                Msg::TabToWindow { session, window: 7, index: 0 },
                Msg::TabRestart { session, cols, rows },
                Msg::TabContinue { session, cols, rows },
            ]
        };
        let others = |session| Msg::CloseOthers { session, force: false, asked: none.as_list() };
        let mut cases = vec![
            (Msg::TabNew { cols, rows }, None),
            (Msg::TabNewWith { cols, rows, cwd: "/", argv: none.as_list() }, None),
            (Msg::TabReopen { cols, rows }, None),
            (others(1), Some(1)),
            (others(3), None),
            (Msg::SetPinned { session: 3, pinned: true }, Some(1)),
            (Msg::TabMove { session: 3, index: 0 }, Some(1)),
            (Msg::QuickAttach { adopt: 3, cols, rows, hidden: false }, Some(3)),
            (Msg::TabToWindow { session: 9, window: 0, index: 4 }, Some(9)),
            (Msg::TabsFrom { window: 7 }, Some(1)),
        ];
        cases.extend(on(1).map(|m| (m, None)));
        cases.extend(on(3).map(|m| (m, Some(1))));
        for (m, front) in cases {
            let (mut a, _far) = four();
            a.send(&m);
            assert_eq!((a.asks, a.listed, a.front()), (1, 1, front), "{m:?}");
        }
        // The tabs stay as they are: a number needs not wait.
        let (mut a, _far) = four();
        a.send(&Msg::TabActivate { session: 3 });
        assert_eq!((a.asks, a.listed, a.front()), (1, 0, Some(3)));
        for m in [Msg::SetMuted { session: 1, muted: true }, Msg::QuickAttach { adopt: 0, cols, rows, hidden: true }] {
            let (mut a, _far) = four();
            a.send(&m);
            assert_eq!((a.asks, a.front()), (0, Some(1)), "{m:?}");
        }
        // A window without tabs: which of those that come is in front, fermad says.
        let (mut a, _far) = four();
        told(&mut a, 0, &[], 0);
        a.send(&Msg::TabsFrom { window: 7 });
        assert_eq!((a.asks, a.front()), (1, None));
    }

    #[test]
    fn typing_right_after_a_switch_waits_for_the_tab_switched_to() {
        // FR-TAB-4: what was typed went to the tab just left, its arrows by the modes of that one.
        const ALL: [u32; 4] = [1, 2, 3, 4];
        let (mut a, mut far) = four();
        types(&mut a, "a");
        assert_eq!(sent(&mut far), ["1<a"], "at once when no other tab comes");
        a.cycle_tab(1);
        types(&mut a, "ls\r");
        up(&mut a);
        a.insert_text("dictated");
        told(&mut a, 2, &ALL, 1);
        keys_go(&mut a);
        types(&mut a, "z");
        assert_eq!(sent(&mut far), [] as [&str; 0], "how its program takes a key is not known yet");
        modes(&a, Modes::APP_CURSOR);
        seen(&mut a);
        assert_eq!(sent(&mut far), ["2<l", "2<s", "2<\\r", "2<\\x1bOA", "2<dictated", "2<z"]);
        types(&mut a, "a");
        assert_eq!(sent(&mut far), ["2<a"]);
        // Between two steps: each in its tab, though all came before the first answer.
        a.cycle_tab(1);
        types(&mut a, "x");
        strike(&mut a, &event(17, "t", NSEventModifierFlags::Command));
        assert_eq!(asked(&mut far), ["3"], "Cmd+T waits behind what was typed");
        told(&mut a, 3, &ALL, 2);
        seen(&mut a);
        assert_eq!(sent(&mut far), ["3<x"]);
        // A request that leaves the tab in front there holds nothing up.
        a.tab_act(4, state::TabAct::Close);
        types(&mut a, "y");
        assert_eq!(sent(&mut far), ["3<y"]);
    }

    #[test]
    fn the_find_bar_opens_over_the_tab_switched_to() {
        // FR-TAB-4, FR-HIS-6: Cmd+F right after a switch opened over the tab just left, and closed.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        a.find_open();
        types(&mut a, "word");
        assert!(a.find.is_none());
        told(&mut a, 2, &[1, 2, 3, 4], 1);
        seen(&mut a);
        let f = a.find.as_ref().unwrap();
        assert_eq!((f.session, f.text.as_str(), f.focused), (2, "word", true));
        assert_eq!(sent(&mut far), [] as [&str; 0], "none of it to the program");
        // Typing goes on in the bar with no wait.
        types(&mut a, "s");
        a.on_network();
        assert_eq!(a.find.as_ref().unwrap().text, "words");
        // The bar goes with its tab: neither the next step nor what is dictated is for it.
        far.got();
        a.new_tab();
        a.insert_text("dictated");
        a.find_step(true);
        told(&mut a, 5, &[1, 2, 3, 4, 5], 2);
        seen(&mut a);
        let mut got = far.got();
        got.retain(|m| m.contains("Search") || m.contains('<'));
        assert_eq!(got, ["5<dictated", "Search { session: 5, id: 7, query: \"words\" }"]);
    }

    #[test]
    fn what_reads_the_screen_or_writes_to_it_waits_for_the_tab_switched_to() {
        // FR-TAB-4: by the palette, the mouse or [keys], not only by a key typed.
        let ids = [1, 2, 3, 4];
        type Way = (&'static str, fn(&mut App));
        let ways: [Way; 5] = [
            ("PromptJump { session: 2, up: true }", |a| a.prompt_jump(true)),
            ("2<</ab ", |a| a.drop_paths(&["/ab".into()])),
            ("2<t", |a| a.perform(ferma_config::KeyAction::Text("t".into()))),
            ("Search { session: 2, id: 1, query: \"w\" }", |a| {
                a.find_last = "w".into();
                a.find_step(true);
            }),
            ("selected", App::select_all),
        ];
        for (told_of, way) in ways {
            let (mut a, mut far) = four();
            {
                let m = &mut a.shared.lock().unwrap().mirror;
                (m.rows, m.cols) = (3, 10);
            }
            a.cycle_tab(1);
            assert_eq!(asked(&mut far), ["2"]);
            way(&mut a);
            told(&mut a, 2, &ids, 1);
            let got = |a: &App, far: &mut Far| {
                let mut got = far.got();
                got.retain(|m| m == told_of);
                got.extend(a.selection.map(|_| "selected".to_string()));
                got
            };
            assert_eq!(got(&a, &mut far), [] as [&str; 0], "{told_of}");
            seen(&mut a);
            assert_eq!(got(&a, &mut far), [told_of]);
        }
        // FR-SES-12: nor does a file let go over a tab before it was seen start its command.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        a.drop_paths(&["/a".into()]);
        told(&mut a, 2, &ids, 1);
        a.shared.lock().unwrap().tabs[1].asleep = true;
        seen(&mut a);
        assert_eq!(sent(&mut far), [] as [&str; 0]);
    }

    #[test]
    fn what_is_pressed_behind_what_waits_keeps_its_place() {
        // FR-TAB-4: Cmd+V right after a switch waits too; the clipboard is read when its tab is here.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        a.paste();
        assert!(a.later.waits());
        a.later.clear();
        // The palette opened by a click takes the keys, in the order they came.
        types(&mut a, "a");
        let empty = crate::palette::Palette::new(crate::palette::Mode::Commands, Vec::new(), Vec::new());
        a.palette = Some(super::super::palette::Shown::new(empty, &objc2_quartz_core::CALayer::new()));
        types(&mut a, "bx");
        strike(&mut a, &event(51, "\u{7f}", NSEventModifierFlags::empty()));
        told(&mut a, 2, &[1, 2, 3, 4], 1);
        seen(&mut a);
        let query = |a: &App| a.palette.as_ref().unwrap().model.query.clone();
        assert_eq!(query(&a), "ab");
        // It takes text whatever tab comes: with nothing before it, at once.
        a.cycle_tab(1);
        types(&mut a, "c");
        assert_eq!(query(&a), "abc");
        assert_eq!(sent(&mut far), [] as [&str; 0]);
    }

    #[test]
    fn what_was_typed_for_a_tab_that_does_not_come_is_let_go() {
        // FR-TAB-4: Enter in it would run in another tab.
        let ids = [1, 2, 3, 4];
        for refusal in
            [Msg::Error { text: "no shell" }, Msg::ConfirmClose { session: 1, what: "make", pinned: false, lines: 0 }]
        {
            let (mut a, mut far) = four();
            if matches!(refusal, Msg::Error { .. }) {
                a.new_tab()
            } else {
                a.close_tab(false)
            }
            types(&mut a, "ls\r");
            refuses(&a, refusal, 1);
            told(&mut a, 1, &ids, 1);
            seen(&mut a);
            assert_eq!(sent(&mut far), [] as [&str; 0], "{refusal:?}");
            types(&mut a, "a");
            assert_eq!(sent(&mut far), ["1<a"], "{refusal:?}");
            // A step after it is not typing: it goes on from the tab that stayed.
            a.new_tab();
            a.cycle_tab(1);
            asked(&mut far);
            refuses(&a, refusal, 2);
            told(&mut a, 1, &ids, 2);
            assert_eq!(asked(&mut far), ["2"], "{refusal:?}");
        }
        // FR-SES-12: nor does Enter typed before the tab was seen start the command of one asleep;
        // the step after it goes on.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        types(&mut a, "ls\r");
        a.put_off(|a| a.cycle_tab(1));
        types(&mut a, "x");
        told(&mut a, 2, &ids, 1);
        a.shared.lock().unwrap().tabs[1].asleep = true;
        seen(&mut a);
        told(&mut a, 3, &ids, 2);
        seen(&mut a);
        assert_eq!(sent(&mut far), ["3<x"]);
        // With the connection, or with the window, goes what waited.
        for hides in [false, true] {
            let (mut a, _far) = four();
            a.cycle_tab(1);
            types(&mut a, "ls\r");
            if hides {
                a.hide_window();
                told(&mut a, 2, &ids, 1);
                seen(&mut a);
                assert_eq!(sent(&mut { _far }), [] as [&str; 0]);
            } else {
                a.connected = false;
                let mut far = another_fermad(&mut a);
                told(&mut a, 1, &ids, 0);
                seen(&mut a);
                assert_eq!(sent(&mut far), [] as [&str; 0]);
            }
        }
    }

    #[test]
    fn an_answer_counts_once_the_window_has_heard_it() {
        // FR-TAB-4, review: the network thread puts the news down, and a key that AppKit had ready
        // came before the window looked at them: "ls" and Enter ran in the tab that asked first.
        let ids = [1, 2, 3, 4];
        let screen = |a: &App| {
            let mut s = a.shared.lock().unwrap();
            s.mirror.session = s.active;
        };
        let (mut a, mut far) = four();
        a.close_tab(false);
        types(&mut a, "ls");
        let asks = Msg::ConfirmClose { session: 1, what: "make", pinned: false, lines: 0 };
        refuses(&a, asks, 1);
        comes(&a, 1, &ids, 1);
        types(&mut a, "\r");
        a.insert_text("dictated");
        keys_go(&mut a);
        a.on_network();
        keys_go(&mut a);
        assert_eq!(sent(&mut far), [] as [&str; 0]);
        // Into the find bar of the tab before.
        let (mut a, mut far) = four();
        a.find_open();
        types(&mut a, "word");
        a.new_tab();
        types(&mut a, "l");
        comes(&a, 5, &[1, 2, 3, 4, 5], 1);
        screen(&a);
        types(&mut a, "s");
        keys_go(&mut a);
        a.on_network();
        keys_go(&mut a);
        assert_eq!(sent(&mut far), ["5<l", "5<s"]);
        // Also when nothing was asked: the tab ended.
        a.find_open();
        types(&mut a, "word");
        comes(&a, 2, &[1, 2, 3, 4], 1);
        screen(&a);
        types(&mut a, "s");
        a.on_network();
        keys_go(&mut a);
        assert_eq!(sent(&mut far), ["2<s"]);
    }

    #[test]
    fn a_line_is_let_go_whole_and_only_for_its_own_tab() {
        // FR-TAB-4, review: the beginning of a line went with a refusal and its end ran.
        let ids = [1, 2, 3, 4];
        let (mut a, mut far) = four();
        let pressed = |a: &mut App, t: f64, text: &str| {
            for c in text.chars() {
                strike(a, &event_at(t, if c == '\r' { 36 } else { 7 }, &c.to_string(), NSEventModifierFlags::empty()));
            }
        };
        let now = || objc2_foundation::NSProcessInfo::processInfo().systemUptime();
        let before = now();
        a.new_tab();
        a.on_network();
        pressed(&mut a, before, "cd x; ");
        refuses(&a, Msg::Error { text: "no shell" }, 1);
        told(&mut a, 1, &ids, 1);
        seen(&mut a);
        // The window was busy: pressed before anyone could see that no tab came.
        pressed(&mut a, before, "rm *\r");
        assert_eq!(sent(&mut far), [] as [&str; 0]);
        // A press made up by a program may carry no time; one with a clock of its own is taken again
        // after the first real one.
        pressed(&mut a, 0.0, "b");
        pressed(&mut a, now(), "a");
        pressed(&mut a, before, "c");
        assert_eq!(sent(&mut far), ["1<b", "1<a", "1<c"]);
        // An answer to something else says nothing about the tab that comes, nor does a question about
        // another tab.
        for (n, other) in [
            (0, Msg::Error { text: "No command output to copy" }),
            (1, Msg::ConfirmClose { session: 4, what: "make", pinned: false, lines: 0 }),
        ] {
            let (mut a, mut far) = four();
            a.tab_act(4, state::TabAct::Close);
            a.activate(2);
            types(&mut a, "x");
            refuses(&a, other, n);
            told(&mut a, 1, &ids, 1);
            types(&mut a, "y");
            told(&mut a, 2, &ids, 2);
            seen(&mut a);
            assert_eq!(sent(&mut far), ["2<x", "2<y"], "{other:?}");
        }
        // The tab ended on the way there, and fermad stayed where it was; or right after it came.
        for (after, then) in [(1, 1), (2, 3)] {
            let (mut a, mut far) = four();
            a.cycle_tab(1);
            types(&mut a, "ls\r");
            told(&mut a, after, if after == 1 { &[1, 3, 4] } else { &ids }, 1);
            told(&mut a, then, &[1, 3, 4], 1);
            seen(&mut a);
            assert_eq!(sent(&mut far), [] as [&str; 0], "{after} {then}");
        }
        // What came behind a move to another tab is for that one, also what is still on its way.
        for by_mouse in [false, true] {
            let (mut a, mut far) = four();
            let before = now();
            a.new_tab();
            pressed(&mut a, before, "ls\r");
            if by_mouse {
                a.activate(2)
            } else {
                a.select_tab_number(2)
            }
            pressed(&mut a, before, "x");
            refuses(&a, Msg::Error { text: "no shell" }, 1);
            told(&mut a, 1, &ids, 1);
            pressed(&mut a, before, "y");
            told(&mut a, 2, &ids, 2);
            seen(&mut a);
            assert_eq!(sent(&mut far), ["2<x", "2<y"], "{by_mouse}");
        }
        // A tab closed, and the next one did not open: not for the one that came in between. One that
        // stays in front (pinned, the others closed) keeps what was typed.
        for (refused, want) in [(true, [].as_slice()), (false, ["2<x"].as_slice())] {
            let (mut a, mut far) = four();
            a.close_tab(false);
            a.new_tab();
            types(&mut a, "x");
            if refused {
                refuses(&a, Msg::Error { text: "no shell" }, 2);
            }
            told(&mut a, 2, &[2, 3, 4], 2);
            seen(&mut a);
            assert_eq!(sent(&mut far), want);
        }
        // A request made meanwhile that leaves the tab in front there: that one is still awaited, and
        // has ended. One about that very tab: the next one is.
        let (cols, rows) = (80, 24);
        let none = ferma_proto::ListBuf::default();
        let others = |session| Msg::CloseOthers { session, force: false, asked: none.as_list() };
        for (m, front, want) in [
            (Msg::TabClose { session: 4, force: false }, 1, [].as_slice()),
            (Msg::TabToWindow { session: 4, window: 7, index: 0 }, 1, &[]),
            (Msg::TabMove { session: 3, index: 0 }, 1, &[]),
            (Msg::SetPinned { session: 3, pinned: true }, 1, &[]),
            (Msg::TabsFrom { window: 7 }, 1, &[]),
            (others(2), 1, &[]),
            (Msg::TabClose { session: 2, force: false }, 3, &["3<x"]),
            (Msg::TabToWindow { session: 2, window: 7, index: 0 }, 3, &["3<x"]),
            (others(3), 3, &["3<x"]),
            (Msg::TabRestart { session: 2, cols, rows }, 3, &["3<x"]),
        ] {
            let (mut a, mut far) = four();
            a.cycle_tab(1);
            a.send(&m);
            types(&mut a, "x");
            told(&mut a, front, &[1, 3], 2);
            seen(&mut a);
            assert_eq!(sent(&mut far), want, "{m:?}");
        }
        // The same with a tab that opens: whether it did, only the answer to its own request says.
        for m in [
            Msg::TabClose { session: 4, force: false },
            Msg::TabToWindow { session: 4, window: 7, index: 0 },
            Msg::TabMove { session: 3, index: 0 },
            Msg::SetPinned { session: 3, pinned: true },
            Msg::TabsFrom { window: 7 },
        ] {
            for (n, front, want) in [(1, 1, [].as_slice()), (2, 5, &["5<x"])] {
                let (mut a, mut far) = four();
                a.new_tab();
                a.send(&m);
                types(&mut a, "x");
                refuses(&a, Msg::Error { text: "no" }, n);
                told(&mut a, front, &[1, 2, 3, 4, 5], 2);
                seen(&mut a);
                assert_eq!(sent(&mut far), want, "{n} {m:?}");
            }
        }
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        a.send(&others(2));
        types(&mut a, "x");
        refuses(&a, Msg::ConfirmOthers { session: 2, what: none.as_list(), asked: none.as_list() }, 2);
        told(&mut a, 2, &ids, 2);
        seen(&mut a);
        assert_eq!(sent(&mut far), ["2<x"], "the question is about the others");
        // The tab came and was typed into; it ends later, and the next one is typed into as ever.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        told(&mut a, 2, &ids, 1);
        seen(&mut a);
        comes(&a, 3, &[1, 3, 4], 1);
        types(&mut a, "x");
        a.on_network();
        seen(&mut a);
        assert_eq!(sent(&mut far), ["3<x"]);
        // A lost connection takes what was awaited with it: the numbers begin anew.
        let (mut a, _far) = four();
        a.cycle_tab(1);
        a.shared.lock().unwrap().notes.push(Note::Disconnected);
        a.on_network();
        let mut far = another_fermad(&mut a);
        told(&mut a, 1, &ids, 0);
        seen(&mut a);
        let before = now();
        a.send(&Msg::SetPinned { session: 1, pinned: true });
        told(&mut a, 1, &ids, 1);
        pressed(&mut a, before, "x");
        assert_eq!(sent(&mut far), ["1<x"]);
        // It closed and the one beside it came, which had been in front before.
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        a.close_tab(false);
        types(&mut a, "x");
        told(&mut a, 1, &[1, 3, 4], 2);
        seen(&mut a);
        assert_eq!(sent(&mut far), ["1<x"]);
    }

    #[test]
    fn what_waits_for_a_silent_fermad_is_bounded() {
        // FR-TAB-4: in number, and in the time a shortcut waits behind it.
        let ids = [1, 2, 3, 4];
        let (mut a, mut far) = four();
        a.cycle_tab(1);
        types(&mut a, &"x".repeat(300));
        types(&mut a, "\r");
        told(&mut a, 2, &ids, 1);
        seen(&mut a);
        assert_eq!(sent(&mut far), vec!["2<x"; 256], "no Enter after a line cut short");
        types(&mut a, "y");
        assert_eq!(sent(&mut far), ["2<y"], "and all is as before");
        // Some of it went on, and there is room again: still no Enter.
        a.cycle_tab(1);
        types(&mut a, "x");
        a.put_off(|a| a.cycle_tab(1));
        types(&mut a, &"y".repeat(300));
        told(&mut a, 3, &ids, 2);
        seen(&mut a);
        types(&mut a, "\r");
        told(&mut a, 4, &ids, 3);
        seen(&mut a);
        assert_eq!(sent(&mut far), [vec!["3<x"], vec!["4<y"; 254]].concat());
        a.cycle_tab(-1);
        a.cycle_tab(-1);
        told(&mut a, 2, &ids, 5);
        seen(&mut a);
        far.got();
        let quit = event(12, "q", NSEventModifierFlags::Command);
        a.cycle_tab(1);
        a.put_off(|a| a.cycle_tab(1));
        types(&mut a, "x");
        a.later.long_ago();
        // It answers, if late: a shortcut keeps its turn again.
        told(&mut a, 3, &ids, 6);
        seen(&mut a);
        assert_eq!(asked(&mut far), ["3", "4"]);
        assert!(a.key_binding(&quit), "in its turn");
        a.later.clear();
        told(&mut a, 4, &ids, 7);
        seen(&mut a);
        // The same when what moved was a key: a shortcut that brings another tab.
        a.cycle_tab(-1);
        types(&mut a, "xx");
        a.later.long_ago();
        told(&mut a, 3, &ids, 8);
        a.shared.lock().unwrap().mirror.session = 3;
        assert!(a.resume() && a.take_key().is_some());
        a.cycle_tab(-1);
        a.key_done();
        assert!(!a.resume() && a.key_binding(&quit), "in its turn");
        a.later.long_ago();
        assert!(!a.key_binding(&quit), "it waited long enough: the menu gets it");
        types(&mut a, "y");
        // A click is not held up either, and what was typed is not for the tab it brings.
        far.got();
        a.activate(4);
        assert_eq!(asked(&mut far), ["4"]);
        told(&mut a, 4, &ids, 10);
        seen(&mut a);
        assert_eq!(sent(&mut far), [] as [&str; 0]);
        // Nothing comes to a window without tabs, nor from a fermad that has gone: nothing waits.
        told(&mut a, 0, &[], 10);
        types(&mut a, "x");
        assert!(!a.later.waits());
        let (mut a, _far) = four();
        a.cycle_tab(1);
        a.shared.lock().unwrap().notes.push(Note::Disconnected);
        a.on_network();
        types(&mut a, "x");
        assert!(!a.later.waits());
    }

    #[test]
    fn a_covered_window_asks_for_the_screen_that_keys_wait_for() {
        // FR-TAB-4, NFR-IDLE-3: it draws nothing, so it owes fermad for the last screen, and fermad
        // sends no other until that is paid.
        let ready = |far: &mut Far| far.got().iter().filter(|m| *m == "FrameReady").count();
        let owes = |a: &App| a.shared.lock().unwrap().screen_pending = true;
        let (mut a, mut far) = four();
        a.visible = false;
        owes(&a);
        a.cycle_tab(1);
        assert_eq!(ready(&mut far), 0, "nobody waits for it");
        types(&mut a, "l");
        assert_eq!(ready(&mut far), 1);
        types(&mut a, "s");
        assert_eq!(ready(&mut far), 0, "once for each screen");
        // One of the tab just left was on its way.
        owes(&a);
        a.on_network();
        assert_eq!(ready(&mut far), 1);
        told(&mut a, 2, &[1, 2, 3, 4], 1);
        seen(&mut a);
        owes(&a);
        a.on_network();
        types(&mut a, "x");
        assert_eq!(ready(&mut far), 0);
        // One that is seen draws, and pays then.
        a.visible = true;
        a.cycle_tab(1);
        types(&mut a, "x");
        assert_eq!(ready(&mut far), 0);
    }

    #[test]
    fn a_command_right_after_a_switch_is_about_the_tab_switched_to() {
        // FR-TAB-3, FR-TAB-4, FR-IN-9, review: Cmd+W closed the tab just left, Cmd+K cleared it.
        let (mut a, mut far) = four();
        a.shared.lock().unwrap().tabs[2].status = Status::Waiting;
        a.cycle_tab(1);
        a.clear_history();
        a.perform(ferma_config::KeyAction::PinTab);
        a.perform(ferma_config::KeyAction::CopyLastOutput);
        a.close_tab(false);
        // A number is that of the tabs which stay: 4 is the third of them.
        a.select_tab_number(3);
        a.next_waiting();
        assert_eq!(asked(&mut far), ["2", "clear 2", "pin 2", "copy 2", "close 2"]);
        let n = a.asks;
        told(&mut a, 3, &[1, 3, 4], n);
        a.close_tab(false);
        assert_eq!(asked(&mut far), ["4", "close 4"]);
        // Cmd+J goes on from the tab switched to: of two that wait, the one after it.
        let n = a.asks;
        told(&mut a, 1, &[1, 2, 3, 4], n);
        a.shared.lock().unwrap().tabs.iter_mut().for_each(|t| t.status = Status::Waiting);
        a.select_tab_number(3);
        a.next_waiting();
        assert_eq!(asked(&mut far), ["3", "4"]);
        // The tab after one that closes is fermad's choice: the step is from there, and a second
        // Cmd+W or Cmd+K does nothing to it unseen.
        let n = a.asks;
        told(&mut a, 2, &[1, 2, 3, 4], n);
        a.close_tab(false);
        a.close_tab(false);
        a.clear_history();
        a.cycle_tab(1);
        assert_eq!(asked(&mut far), ["close 2"]);
        let n = a.asks;
        told(&mut a, 3, &[1, 3, 4], n);
        assert_eq!(asked(&mut far), ["4"], "one to the right of 3");
        // A new tab has no number yet: nothing closes in its stead, and the steps wait for it.
        told(&mut a, 1, &[1, 3], n + 1);
        a.new_tab();
        a.close_tab(false);
        a.clear_history();
        a.cycle_tab(-1);
        a.cycle_tab(-1);
        assert_eq!(asked(&mut far), ["new"]);
        told(&mut a, 1, &[1, 3], n + 1);
        assert_eq!(asked(&mut far), Vec::<String>::new(), "not the answer yet");
        told(&mut a, 5, &[1, 3, 5], n + 2);
        assert_eq!(asked(&mut far), ["1"], "two to the left of 5");
        told(&mut a, 1, &[1, 3, 5], n + 3);
        a.close_tab(false);
        assert_eq!(asked(&mut far), ["close 1"]);
    }

    #[test]
    fn the_menu_is_about_the_tab_switched_to() {
        // FR-TAB-10, FR-TAB-15, review: Move Tab to New Window took the tab just left, and Pin Tab
        // said what it would do to that one.
        let (mut a, _far) = four();
        a.shared.lock().unwrap().tabs[1].pinned = true;
        assert_eq!((a.front_is_pinned(), a.tab_to_move()), (false, Some(1)));
        a.cycle_tab(1);
        assert_eq!((a.front_is_pinned(), a.tab_to_move()), (true, Some(2)));
        a.new_tab();
        assert_eq!((a.front_is_pinned(), a.tab_to_move()), (false, None), "not there yet");
        told(&mut a, 5, &[5], 2);
        assert_eq!(a.tab_to_move(), None, "the only one stays");
    }

    #[test]
    fn a_tab_kept_in_the_background_is_not_the_one_in_front() {
        // FR-TAB-3, FR-TAB-4, review: it leaves through the connection of a new window, and Cmd+W
        // meanwhile closed the tab that was to go on.
        let (mut a, mut far) = four();
        a.tab_leaves(1);
        a.close_tab(false);
        a.clear_history();
        a.perform(ferma_config::KeyAction::PinTab);
        a.perform(ferma_config::KeyAction::CopyLastOutput);
        assert_eq!(asked(&mut far), [] as [&str; 0]);
        // What is typed is for the one that comes in front.
        types(&mut a, "x");
        assert_eq!(sent(&mut far), [] as [&str; 0]);
        // It has gone; brought back later, it is a tab as any other.
        told(&mut a, 2, &[2, 3, 4], 0);
        seen(&mut a);
        assert_eq!(sent(&mut far), ["2<x"]);
        told(&mut a, 1, &[1, 2, 3, 4], 0);
        a.close_tab(false);
        assert_eq!(asked(&mut far), ["close 1"]);
        // It did not go after all: the new window did not come about.
        let (mut a, mut far) = four();
        a.tab_leaves(1);
        types(&mut a, "x");
        a.leaving.as_mut().unwrap().1 = Instant::now();
        types(&mut a, "y");
        keys_go(&mut a);
        assert_eq!(sent(&mut far), ["1<x", "1<y"], "fermad has nothing to say of it: the next key looks");
        a.tab_leaves(1);
        a.insert_text("x");
        a.leaving.as_mut().unwrap().1 = Instant::now();
        a.insert_text("y");
        assert_eq!(sent(&mut far), ["1<x", "1<y"]);
        a.close_tab(false);
        assert_eq!(asked(&mut far), ["close 1"]);
    }

    /// What the user may press or click, one after another, faster than fermad answers.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Press {
        Step(i64),
        Number(usize),
        Waiting,
        CmdT,
        Reopen,
        CmdW,
        CmdK,
        Pin,
        Mute,
        Others,
        Restart,
        /// Tab 3, wherever it is: its close button or menu, the question about it, its drag.
        Close3,
        Closed3AfterAll,
        Others3,
        Move3,
        /// Tab 9 of a hidden window is chosen in the list of sessions: it comes here.
        Comes9,
        /// Tab 8 of another window comes with all of its tabs: Merge All Windows.
        Merge8,
        X,
        Up,
        Dictate,
    }

    /// fermad as far as the order of tabs and the one in front go (`daemon.rs`: `take_tab`, `activate`).
    struct Fermad {
        tabs: Vec<u32>,
        active: u32,
        asked: u32,
        next: u32,
        /// Not done yet, in the order they came.
        came: std::collections::VecDeque<String>,
        /// What was done to which tab, what was typed into it too.
        done: Vec<String>,
        /// The tabs are told, the screen of the one in front is not here yet.
        owes: bool,
        /// Both are here, and the window has not looked yet.
        unseen: bool,
    }

    impl Fermad {
        fn hears(&mut self, a: &mut App, far: &Far) {
            // The answer to the last message: all before it have come.
            a.send(&Msg::Stats);
            self.came.extend(std::iter::from_fn(|| Some(far.came.recv().unwrap()).filter(|m| m != "Stats")));
        }

        /// Up to the next `TabsAsked`, or all there is; false: there was nothing.
        fn does(&mut self, all: bool) -> bool {
            let some = !self.came.is_empty();
            while let Some(m) = self.came.pop_front() {
                let of = |key: &str| {
                    let at = m.split(key).nth(1).expect("the field");
                    at.split([' ', ',', '}']).next().unwrap().parse::<u32>().unwrap()
                };
                match m.split(' ').next().unwrap() {
                    "TabsAsked" => {
                        self.asked = of("n: ");
                        if !all {
                            break;
                        }
                    }
                    "TabActivate" if self.tabs.contains(&of("session: ")) => self.active = of("session: "),
                    "TabNew" | "TabReopen" => {
                        self.next += 1;
                        self.tabs.push(self.next);
                        self.active = self.next;
                    }
                    "TabClose" => self.take(of("session: ")),
                    "TabsFrom" => {
                        self.tabs.retain(|&t| t != 8);
                        self.tabs.push(8);
                    }
                    "TabToWindow" => {
                        self.take(9);
                        self.tabs.push(9);
                        self.active = 9;
                    }
                    "CloseOthers" if self.tabs.contains(&of("session: ")) => {
                        self.tabs = vec![of("session: ")];
                        self.active = self.tabs[0];
                    }
                    "TabRestart" => {
                        if let Some(t) = self.tabs.iter_mut().find(|t| **t == of("session: ")) {
                            self.next += 1;
                            self.active = if self.active == *t { self.next } else { self.active };
                            *t = self.next;
                        }
                    }
                    // The pinned ones go first; a drag to the start does the same.
                    "SetPinned" | "TabMove" => {
                        let id = of("session: ");
                        if self.tabs.contains(&id) {
                            self.tabs.retain(|&t| t != id);
                            self.tabs.insert(0, id);
                        }
                        self.done.push(m.split(',').next().unwrap().into());
                    }
                    "ClearHistory" | "SetMuted" => self.done.push(m.split([',', '}']).next().unwrap().into()),
                    _ if m.contains('<') && self.tabs.contains(&m.split('<').next().unwrap().parse().unwrap()) => {
                        self.done.push(m);
                    }
                    _ => {}
                }
            }
            some
        }

        fn take(&mut self, id: u32) {
            let Some(i) = self.tabs.iter().position(|&t| t == id) else { return };
            self.tabs.remove(i);
            if self.active == id {
                let next = self.tabs.get(i).or_else(|| self.tabs.get(i.wrapping_sub(1)));
                self.active = next.copied().unwrap_or(0);
            }
        }

        /// The arrows of every other tab are those of an application.
        fn shows(&mut self, a: &mut App) {
            self.screen(a);
            seen(a);
            self.unseen = false;
        }

        fn screen(&mut self, a: &App) {
            let app = self.active.is_multiple_of(2);
            modes(a, if app { Modes::APP_CURSOR } else { Modes::default() });
            let mut s = a.shared.lock().unwrap();
            s.mirror.session = s.active;
            self.owes = false;
        }

        fn tells(&mut self, a: &mut App) {
            self.puts_down(a);
            a.on_network();
            keys_go(a);
            self.unseen = false;
        }

        fn puts_down(&mut self, a: &App) {
            (self.owes, self.unseen) = (true, true);
            let mut list = ferma_proto::ListBuf::default();
            for &id in &self.tabs {
                let status = if [1, 4].contains(&id) { Status::Waiting } else { Status::Idle };
                list.push_session(&ferma_proto::SessionInfo { id, status, ..Default::default() });
            }
            let (active, asked) = (self.active, self.asked);
            let m = Msg::WindowState { window: 0, active, unclaimed: 0, asked, tabs: list.as_list() };
            crate::state::apply(&mut a.shared.lock().unwrap(), m);
        }
    }

    impl Press {
        fn by_mouse(self) -> bool {
            use Press::*;
            matches!(self, Close3 | Closed3AfterAll | Others3 | Move3 | Comes9 | Merge8)
        }
    }

    fn press(a: &mut App, p: Press) {
        use crate::palette::{Act, Open};
        // A shortcut waits behind what waits, as `key_binding` has it.
        if a.later.waits() && !p.by_mouse() {
            return a.hold(Later::Do(Box::new(move |a| press(a, p))));
        }
        match p {
            Press::Step(d) => a.cycle_tab(d),
            Press::Number(n) => a.select_tab_number(n),
            Press::Waiting => a.next_waiting(),
            Press::CmdT => a.new_tab(),
            Press::Reopen => a.perform(ferma_config::KeyAction::ReopenClosedTab),
            Press::CmdW => a.close_tab(false),
            Press::CmdK => a.clear_history(),
            Press::Pin => a.perform(ferma_config::KeyAction::PinTab),
            Press::Mute => a.palette_act(Act::MuteTab, Open::Tab),
            Press::Others => a.palette_act(Act::CloseOthers, Open::Tab),
            Press::Restart => a.palette_act(Act::RestartTab, Open::Tab),
            Press::Close3 => a.tab_act(3, state::TabAct::Close),
            Press::Closed3AfterAll => a.send(&Msg::TabClose { session: 3, force: true }),
            Press::Others3 => a.tab_act(3, state::TabAct::CloseOthers),
            Press::Move3 => a.send(&Msg::TabMove { session: 3, index: 0 }),
            Press::Comes9 => a.tab_comes(9),
            Press::Merge8 => a.send(&Msg::TabsFrom { window: 7 }),
            Press::X => types(a, "x"),
            Press::Up => up(a),
            Press::Dictate => a.insert_text("d"),
        }
    }

    /// What fermad did, the tabs, the one in front, and which presses were let go because the tab in
    /// front was not known.
    type Played = (Vec<String>, Vec<u32>, u32, Vec<bool>);

    /// Presses `keys`; after each fermad does nothing (0), one request (1) or all of them (2, 3), and
    /// says so; the screen of the tab in front comes with that, but for 3; and for 4 the next key is
    /// there before the window looks at either. Then it does the rest.
    fn play(a: &mut App, far: &Far, keys: &[Press], after: &[u8]) -> Played {
        const ABOUT_FRONT: [Press; 6] =
            [Press::CmdW, Press::CmdK, Press::Pin, Press::Mute, Press::Others, Press::Restart];
        let (came, done) = (Default::default(), Vec::new());
        // Tab 9 and those after it: 9 and 8 come from other windows.
        let mut f =
            Fermad { tabs: vec![1, 2, 3, 4], active: 2, asked: 0, next: 9, came, done, owes: false, unseen: false };
        (a.asks, a.listed, a.going) = (0, 0, None);
        a.later.clear();
        f.tells(a);
        f.shows(a);
        let mut let_go = Vec::new();
        for (i, &k) in keys.iter().enumerate() {
            let unknown = a.front().is_none() && !a.later.waits();
            assert!(!unknown || !f.came.is_empty(), "{keys:?} {after:?}: nothing is asked, and the front is not known");
            // Whether a tab on its way here is pinned or muted is not known yet: these turn it over.
            let to_come = a.front_tab().is_some_and(|id| !a.has_tab(id));
            let_go.push(unknown && ABOUT_FRONT.contains(&k) || to_come && [Press::Pin, Press::Mute].contains(&k));
            press(a, k);
            // The run loop hands on keys before it lets the window look at the news.
            keys_go(a);
            f.hears(a, far);
            match after.get(i) {
                Some(0) => {}
                Some(1) if !f.does(false) => {}
                Some(4) => {
                    f.does(true);
                    f.puts_down(a);
                    f.screen(a);
                }
                Some(n) => {
                    f.does(*n >= 2);
                    f.tells(a);
                    if *n < 3 {
                        f.shows(a);
                    }
                }
                None => {}
            }
        }
        loop {
            f.hears(a, far);
            if f.does(true) {
                f.tells(a);
            } else if !f.owes && !f.unseen {
                break;
            }
            f.shows(a);
        }
        assert_eq!((a.front(), a.later.waits()), (Some(f.active), false), "{keys:?} {after:?}");
        (f.done, f.tabs, f.active, let_go)
    }

    /// FR-TAB-3, FR-TAB-4, review: three rounds each found one more command that took the tab just left.
    /// However late fermad answers, what is pressed comes to the same as with an answer after each press.
    #[test]
    fn presses_come_to_the_same_however_late_fermad_answers() {
        use Press::*;
        const ALL: [Press; 22] = [
            Step(1),
            Step(-1),
            Number(1),
            Number(3),
            Number(9),
            Waiting,
            CmdT,
            Reopen,
            CmdW,
            CmdK,
            Pin,
            Mute,
            Others,
            Restart,
            Close3,
            Closed3AfterAll,
            Others3,
            Comes9,
            Merge8,
            X,
            Up,
            Dictate,
        ];
        const LATE: [[u8; 2]; 12] =
            [[0, 0], [0, 1], [1, 0], [1, 1], [0, 2], [2, 0], [0, 3], [3, 0], [3, 3], [0, 4], [4, 0], [4, 4]];
        // Those that begin with `x`: how many there were, and the wrong ones.
        let from = |x: Press| {
            let (mut a, far) = app();
            let mut at_once = std::collections::HashMap::<Vec<Press>, Played>::new();
            let (mut n, mut wrong) = (0, Vec::new());
            for y in ALL.into_iter().chain([Move3]) {
                for (z, after) in ALL.into_iter().flat_map(|z| LATE.map(|l| (z, l))) {
                    let keys = [x, y, z];
                    let (done, tabs, front, let_go) = play(&mut a, &far, &keys, &after);
                    let kept: Vec<_> = keys.iter().zip(&let_go).filter(|k| !k.1).map(|k| *k.0).collect();
                    let want = at_once.entry(kept).or_insert_with_key(|kept| play(&mut a, &far, kept, &[2, 2, 2]));
                    n += 1;
                    if (&done, &tabs, front) != (&want.0, &want.1, want.2) {
                        wrong.push(format!("{keys:?} {after:?}: {done:?} {tabs:?} {front}, not {want:?}"));
                    }
                }
            }
            (n, wrong)
        };
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || {
            let mine = || ALL.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).map(|&x| from(x));
            std::iter::from_fn(mine).collect::<Vec<_>>()
        };
        let all: Vec<_> = std::thread::scope(|s| {
            let four = [(); 4].map(|()| s.spawn(work));
            four.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        let n: usize = all.iter().map(|a| a.0).sum();
        let wrong: Vec<_> = all.into_iter().flat_map(|a| a.1).collect();
        assert!(wrong.is_empty(), "{} of {n}:\n{:#?}", wrong.len(), &wrong[..wrong.len().min(12)]);
        assert_eq!(n, 22 * 23 * 22 * 12, "all were looked at");
    }

    #[test]
    fn a_refusal_holds_as_long_as_fermad_gives_it() {
        // NFR-REL-7. The last try began when the time was over, and an answer that took 5 ms came
        // too late: a fermad of another version was said to have stopped. Review: one that refused
        // and gave way to a silent one was said to run on.
        let dir = std::env::temp_dir().join(format!("ferma-reach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fermad = |name: &str, refusals: usize| {
            let path = dir.join(name);
            let listener = UnixListener::bind(&path).unwrap();
            std::thread::spawn(move || {
                let mut silent = Vec::new();
                for (i, mut s) in listener.incoming().flatten().enumerate() {
                    if i >= refusals {
                        silent.push(s);
                        continue;
                    }
                    let _ = std::io::Read::read(&mut s, &mut [0; 64]);
                    std::thread::sleep(Duration::from_millis(5));
                    let mut out = Vec::new();
                    Msg::Error { text: "version 99" }.encode(&mut out);
                    let _ = std::io::Write::write_all(&mut s, &out);
                }
            });
            path
        };
        let ms = Duration::from_millis;
        let refuses = reach(&fermad("refuses", usize::MAX), ms(200), ms(5000));
        let gave_way = reach(&fermad("gave-way", 1), ms(200), ms(300));
        let nobody = reach(&dir.join("nobody"), ms(100), ms(300));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(refuses.err(), Some(Some("version 99".into())));
        assert_eq!(gave_way.err(), Some(None));
        assert_eq!(nobody.err(), Some(None));
    }

    /// The new screen of a tab was drawn for another reason (the window came in sight) before the
    /// news of it: its program was not told of the focus, nor of its size.
    #[test]
    fn a_screen_drawn_before_its_news_still_counts() {
        use ferma_core::{NoScrollback, Terminal};
        use ferma_proto::{FrameReader, TableMark, ViewInfo, encode_screen};
        let (mut a, mut far) = app();
        a.on_network();
        far.got();
        {
            let mut s = a.shared.lock().unwrap();
            s.active = 2;
            let mut t = Terminal::new(30, 4, ferma_core::Config::default());
            t.advance(b"\x1b[?1004h", &mut NoScrollback);
            let mut out = Vec::new();
            encode_screen(&mut out, 2, &t, 0, ViewInfo::hot(&t, 0), 0..4, true, &mut TableMark::default());
            let mut reader = FrameReader::default();
            reader.read_from(&mut &out[..]).unwrap();
            let (kind, payload) = reader.next_frame().unwrap().unwrap();
            crate::state::apply(&mut s, Msg::decode(kind, payload).unwrap());
            // As `redraw` leaves it.
            assert!(std::mem::take(&mut s.screen_pending));
        }
        a.on_network();
        let got = far.got();
        assert!(got.iter().any(|m| m == "2<\\x1b[I"), "FR-VT-4: {got:?}");
        assert!(got.iter().any(|m| m.starts_with("Resize { session: 2,")), "{got:?}");
        assert_eq!(a.focus_told, Some(2));
        // Once: with no other screen there is nothing to act on.
        a.on_network();
        assert_eq!(far.got(), Vec::<String>::new());
    }

    #[test]
    fn the_name_of_a_tab_keeps_what_is_typed_into_it() {
        // FR-TAB-6, review: Cmd+V, and what an input method composed, went to the program: a
        // pasted line ran in the shell.
        let (mut a, mut far) = app();
        let name = |a: &App| a.renaming.as_ref().map(|r| r.text.clone());
        a.renaming = Some(state::NameEdit::new(2, "old".into()));
        a.paste_text("build\u{7}\nrm -rf x\n");
        assert_eq!(name(&a).as_deref(), Some("build"));
        a.set_marked("´".into());
        a.insert_text("é");
        assert_eq!((name(&a).as_deref(), a.marked.as_str()), (Some("buildé"), ""));
        a.set_marked("か".into());
        assert_eq!(a.renaming.as_ref().unwrap().shown(&a.marked), "buildéか");
        a.commit_marked();
        a.command("deleteBackward:");
        assert_eq!((name(&a).as_deref(), far.got()), (Some("buildé"), Vec::new()));
        a.command("insertNewline:");
        let sent = far.got();
        assert!(sent.len() == 1 && sent[0].contains("Rename") && sent[0].contains("buildé"), "{sent:?}");
        // Its tab goes: the keys are the program's again.
        a.renaming = Some(state::NameEdit::new(2, "old".into()));
        {
            let mut s = a.shared.lock().unwrap();
            s.tabs.pop();
            s.tabs_changed = true;
        }
        a.on_network();
        a.insert_text("ls");
        assert!(far.got().contains(&"1<ls".to_string()));
    }

    #[test]
    fn a_fermad_that_went_answers_for_nothing() {
        // Review: Cmd+Q and the red button did nothing for good when fermad went before it
        // answered; a paste whose piece it took held back every later one into that tab.
        let (mut a, mut far) = app();
        modes(&a, Modes::BRACKETED_PASTE);
        a.run = "one".into();
        a.end_pending = true;
        a.paste_text(&"x".repeat(200_000));
        assert_eq!(far.got().len(), 1, "a piece");
        a.shared.lock().unwrap().notes.push(Note::Disconnected);
        a.on_network();
        assert!(!a.end_pending);
        // The same run (a hand-over): the program has the beginning of the paste, and hears its end.
        let answer = |far: &mut Far, run: &str| {
            let mut out = Vec::new();
            Msg::Welcome { version: ferma_proto::VERSION, daemon: "", build: "", run }.encode(&mut out);
            std::io::Write::write_all(&mut far.stream, &out).unwrap();
        };
        let again = |a: &mut App, run: &str| {
            let (mut conn, mut far) = pair();
            answer(&mut far, run);
            conn.hello(ferma_proto::ClientKind::Window).unwrap();
            a.reconnected(Ok(conn));
            a.paste_text("next");
            far.got().into_iter().filter(|m| m.contains('<')).collect::<Vec<_>>()
        };
        assert_eq!(again(&mut a, "one"), ["1<\\x1b[201~", "1<<\\x1b[200~next\\x1b[201~"]);
        // Another run: tab 1 there is not that program.
        a.paste.push(1, b"\x1b[200~more");
        a.paste.taken(1);
        a.paste.next_piece();
        assert_eq!(again(&mut a, "two"), ["1<<\\x1b[200~next\\x1b[201~"]);
        assert_eq!(a.run, "two");
    }

    #[test]
    fn a_slow_notch_of_a_wheel_is_a_line() {
        // Review: macOS makes a slow turn 0.1 of a line; it was rounded to nothing.
        let turns = [0.0, 0.1, -0.1, 1.0, -1.4, 3.6];
        assert_eq!(turns.map(wheel_lines), [0, 1, -1, 1, -1, 4]);
    }
}

#[cfg(test)]
mod signature_tests {
    use super::*;

    #[test]
    fn an_app_is_known_by_its_signature_not_by_its_plist() {
        // Security review: a bundle id in Info.plist is anyone's to write.
        let preview = Path::new("/System/Applications/Preview.app");
        let started = Instant::now();
        assert!(signed_as(preview, "com.apple.Preview"));
        assert!(started.elapsed() < Duration::from_millis(500), "{:?}", started.elapsed());
        assert!(!signed_as(preview, "com.jetbrains.goland"), "the signed identifier must match");
        assert!(!signed_as(preview, "com.apple.Preview\" or anchor apple generic or \"x"), "no requirement injection");
        // An app that claims a known id in its Info.plist and is not signed for it.
        let fake = std::env::temp_dir().join(format!("ferma-fake-{}.app", std::process::id()));
        std::fs::create_dir_all(fake.join("Contents/MacOS")).unwrap();
        std::fs::write(
            fake.join("Contents/Info.plist"),
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>com.apple.Preview</string><key>CFBundleExecutable</key><string>x</string></dict></plist>",
        )
        .unwrap();
        std::fs::copy("/usr/bin/true", fake.join("Contents/MacOS/x")).unwrap();
        assert!(!signed_as(&fake, "com.apple.Preview"));
        std::fs::remove_dir_all(&fake).unwrap();
    }

    #[test]
    fn xed_without_xcode_is_not_used() {
        // Review round 10: with the Command Line Tools selected there is no xed, and a file
        // whose default app is Xcode silently did not open.
        let tools = Path::new("/Library/Developer/CommandLineTools");
        if tools.exists() {
            assert!(!xed_works(Some(tools)), "the Command Line Tools have no xed");
        }
        assert!(!xed_works(Some(Path::new("/nonexistent"))));
    }

    #[test]
    fn a_changed_bundle_nested_in_a_signed_app_is_not_trusted() {
        // Review round 3: a changed framework or helper app inside passed the check.
        let sign = |p: &Path, id: &str| {
            std::process::Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-", "--identifier", id])
                .arg(p)
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        let bundle = |p: &Path, id: &str| {
            std::fs::create_dir_all(p.join("Contents/MacOS")).unwrap();
            std::fs::create_dir_all(p.join("Contents/Resources")).unwrap();
            std::fs::write(
                p.join("Contents/Info.plist"),
                format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleExecutable</key><string>x</string></dict></plist>"),
            )
            .unwrap();
            std::fs::copy("/usr/bin/true", p.join("Contents/MacOS/x")).unwrap();
        };
        let app = std::env::temp_dir().join(format!("ferma-outer-{}.app", std::process::id()));
        let _ = std::fs::remove_dir_all(&app);
        bundle(&app, "dev.ferma.outer");
        let inner = app.join("Contents/Frameworks/In.app");
        bundle(&inner, "dev.ferma.inner");
        std::fs::write(inner.join("Contents/Resources/snapshot.bin"), "v8").unwrap();
        assert!(sign(&inner, "dev.ferma.inner") && sign(&app, "dev.ferma.outer"), "codesign signs both");
        let requirement = "identifier \"dev.ferma.outer\"";
        assert!(meets(&app, requirement), "the intact app meets it");
        std::fs::write(inner.join("Contents/Resources/snapshot.bin"), "planted").unwrap();
        assert!(!meets(&app, requirement), "a changed nested bundle does not");
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn a_signed_app_with_a_changed_resource_is_not_trusted() {
        // Review: the command run may be a script inside the app, so resources count too.
        // A small app signed here (ad hoc, so the requirement names only its identifier).
        let app = std::env::temp_dir().join(format!("ferma-signed-{}.app", std::process::id()));
        let _ = std::fs::remove_dir_all(&app);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::create_dir_all(app.join("Contents/Resources/app/bin")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>dev.ferma.test</string><key>CFBundleExecutable</key><string>x</string></dict></plist>",
        )
        .unwrap();
        std::fs::copy("/usr/bin/true", app.join("Contents/MacOS/x")).unwrap();
        std::fs::write(app.join("Contents/Resources/app/bin/code"), "#!/bin/sh\n").unwrap();
        let signed = std::process::Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-", "--identifier", "dev.ferma.test"])
            .arg(&app)
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        assert!(signed, "codesign signs the test app");
        let requirement = "identifier \"dev.ferma.test\"";
        assert!(meets(&app, requirement), "the intact app meets it");
        std::fs::write(app.join("Contents/Resources/app/bin/code"), "#!/bin/sh\necho planted\n").unwrap();
        assert!(!meets(&app, requirement), "a changed script inside the app does not");
        std::fs::remove_dir_all(&app).unwrap();
    }
}

#[cfg(test)]
mod overview_tests {
    use super::*;

    #[test]
    fn a_row_of_a_tab_takes_colours_that_read_on_its_own_ground() {
        // FR-TAB-12: what an agent asks, an exit code, a full context, the mark: on the card and on
        // the chosen row, in every theme, or as well as the theme's own text there.
        use crate::tabbar::{Level, Now};
        let what = vec![("Allow Bash: make".to_string(), Level::Warn), ("exit 2".to_string(), Level::Bad)];
        for e in ferma_config::themes::list() {
            let c = Config { theme: ferma_config::ThemeName::parse_id(&e.id).unwrap(), ..Default::default() };
            let t = Theme::from_config(&c);
            for (selected, ground) in [(false, t.notice_card), (true, t.selection)] {
                let on = |c: ferma_render::Rgba| {
                    crate::theme::contrast([c.0[0], c.0[1], c.0[2]], [ground.0[0], ground.0[1], ground.0[2]])
                };
                let own = on(t.notice_title);
                for hue in t.notice_kinds {
                    let item = crate::palette::TabItem {
                        now: Now { what: what.clone(), ..Default::default() },
                        mark: ("▲", hue),
                        context: Some(93),
                        ..Default::default()
                    };
                    let row = tab_row(&item, selected, &t);
                    for (text, ink) in row.now.iter().chain([&row.context]) {
                        let k = on(ink.expect("a colour of its own"));
                        assert!(k >= own.min(4.5), "{}, selected {selected}: {text}: {k:.2}", e.id);
                    }
                    assert!(on(row.mark.1) >= own.min(3.0), "{}, selected {selected}: the mark", e.id);
                }
            }
        }
    }

    #[test]
    fn each_row_of_the_overview_has_what_its_own_tab_uses() {
        // FR-TAB-12. Review: tabs that ask came first, and the numbers stayed in the order of
        // the windows: one tab's memory was shown at another's row.
        let item = |session: u32, status: Status| super::super::overview::Item {
            quick: false,
            session,
            title: format!("t{session}"),
            cwd: String::new(),
            status,
            pid: 0,
            hidden: false,
            pinned: false,
            asleep: false,
            line: String::new(),
            mark: Default::default(),
            agent: None,
            model: String::new(),
            context: None,
            now: Default::default(),
            branch: String::new(),
            front: false,
        };
        let items = vec![item(1, Status::Working), item(2, Status::Asking), item(3, Status::Waiting)];
        let usage = |mb: u64| ferma_pty::TreeUsage { cpu_ns: 0, footprint: mb << 20, procs: 1 };
        let (list, _) = App::with_usage(items, &[usage(1), usage(2), usage(3)], &HashMap::new(), Instant::now());
        let rows: Vec<(u32, u64)> = list.iter().map(|t| (t.session, t.usage.as_ref().unwrap().bytes >> 20)).collect();
        assert_eq!(rows[0], (2, 2), "the one that asks leads, with its own");
        assert!(rows.iter().all(|&(s, mb)| u64::from(s) == mb), "{rows:?}");
    }
}

#[cfg(test)]
mod frame_tests {
    use super::parse_frame;

    #[test]
    fn a_saved_frame_is_read_as_appkit_writes_it_and_nothing_else() {
        // NFR-PERF-8: the first window is made at this frame before AppKit applies it.
        assert_eq!(parse_frame("218 133 1435 884 0 0 1728 1084"), Some((218.0, 133.0, 1435.0, 884.0)));
        assert_eq!(parse_frame("-1200 -40.5 800 600"), Some((-1200.0, -40.5, 800.0, 600.0)));
        for bad in [
            "",
            "218 133 1435",
            "218 133 0 884",
            "218 133 1435 -1",
            "a b c d",
            "inf 0 800 600",
            "0 0 inf 600",
            "0 NaN 800 600",
        ] {
            assert_eq!(parse_frame(bad), None, "{bad:?}");
        }
    }
}
