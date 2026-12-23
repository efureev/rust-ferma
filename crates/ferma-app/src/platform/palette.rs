//! FR-WIN-7: the command palette of a window on a Core Animation layer of its own over the
//! terminal. The main thread only takes keys and puts a finished picture on the layer: the
//! picture is drawn on a queue of its own (`ferma_render::palette`), and a picture asked for
//! before the last one is dropped unseen. The terminal draws no frame for the palette; the
//! layer is made when the palette opens and goes when it closes.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CALayer, CATransaction};

use crate::palette::{Act, Mode, Palette};
use ferma_render::palette::{PalettePicture, PaletteSpec, palette_picture};

/// Points between the tab bar and the card's top.
pub const GAP: f64 = 12.0;
/// The card's width at most, that of the list of tabs with its columns (FR-TAB-12), and the room
/// from the window's sides.
const WIDTH: f64 = 640.0;
const TABS_WIDTH: f64 = 704.0;
const SIDES: f64 = 24.0;

/// The card's width in a window `window` points wide.
pub fn width(mode: Mode, window: f64) -> f64 {
    let most = if mode == Mode::Tabs { TABS_WIDTH } else { WIDTH };
    (window - 2.0 * SIDES).clamp(320.0, most)
}

static JOBS: AtomicU64 = AtomicU64::new(0);

/// Commands run last, newest first, shared by the windows (not kept across starts).
const RECENT: usize = 5;

thread_local! {
    static RECENT_ACTS: RefCell<Vec<Act>> = const { RefCell::new(Vec::new()) };
    /// New Tab in Folder…: folders the tabs have been in and those chosen, newest first.
    static RECENT_FOLDERS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static QUEUE: dispatch2::DispatchRetained<dispatch2::DispatchQueue> =
        dispatch2::DispatchQueue::new("ferma.palette", None);
}

/// A tab's folder (`chosen` false) or one chosen in New Tab in Folder…, for its recent ones.
pub fn folder_seen(path: &str, chosen: bool) {
    RECENT_FOLDERS.with(|r| crate::palette::remember_folder(&mut r.borrow_mut(), path, chosen));
}

pub fn recent_folders() -> Vec<String> {
    RECENT_FOLDERS.with(|r| r.borrow().clone())
}

pub fn recent() -> Vec<Act> {
    RECENT_ACTS.with(|r| r.borrow().clone())
}

/// `act` was run: it goes first among the recent ones (a tab is not a command).
pub fn ran(act: &Act) {
    if matches!(act, Act::Tab(_) | Act::SettingsPanes | Act::Folder(_) | Act::ChooseFolder) {
        return;
    }
    RECENT_ACTS.with(|r| {
        let mut r = r.borrow_mut();
        r.retain(|a| a != act);
        r.insert(0, act.clone());
        r.truncate(RECENT);
    });
}

/// Where a picture goes: its top left in points from the parent's top left, the parent's
/// height and whether its y goes down, and pixels a point.
pub struct At {
    pub left: f64,
    pub top: f64,
    pub height: f64,
    pub flipped: bool,
    pub scale: f64,
    /// The theme is dark: a deeper shadow.
    pub dark: bool,
}

/// The palette of a window while it is open.
pub struct Shown {
    pub model: Palette,
    /// What an input method is composing in the field.
    pub marked: String,
    layer: Retained<CALayer>,
    /// The newest picture asked for; the queue skips older ones not yet drawn.
    latest: Arc<AtomicU64>,
    job: u64,
    /// The picture's top left in points from the parent's top left, and its rows there.
    origin: (f64, f64),
    card: CGRect,
    /// The caret's top left in the picture.
    caret: (f64, f64),
    rows: Vec<CGRect>,
    /// The row shown first when the picture was asked for: rows of the picture are the
    /// model's rows from it.
    first: usize,
}

fn still(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}

impl Shown {
    pub fn new(model: Palette, parent: &CALayer) -> Shown {
        let layer = CALayer::new();
        still(|| {
            // Over the terminal and the cards (ADR-0019).
            layer.setZPosition(10.0);
            parent.addSublayer(&layer);
        });
        Shown {
            model,
            marked: String::new(),
            layer,
            latest: Arc::new(AtomicU64::new(0)),
            job: 0,
            origin: (0.0, 0.0),
            card: CGRect::default(),
            caret: (0.0, 0.0),
            rows: Vec::new(),
            first: 0,
        }
    }

    /// Asks for a new picture of `spec`; `done` gets it on the main thread, unless a newer
    /// one was asked for meanwhile.
    pub fn draw(&mut self, spec: PaletteSpec, done: impl FnOnce(u64, PalettePicture) + Send + 'static) -> u64 {
        // From one counter for every palette: a picture of a palette closed meanwhile never
        // passes for one of the next.
        self.job = JOBS.fetch_add(1, Ordering::Relaxed) + 1;
        self.first = self.model.shown().start;
        let (job, latest) = (self.job, Arc::clone(&self.latest));
        latest.store(job, Ordering::Release);
        QUEUE.with(|q| {
            q.exec_async(move || {
                // Keys came faster than pictures: only the newest is drawn.
                if latest.load(Ordering::Acquire) != job {
                    return;
                }
                if let Some(p) = palette_picture(&spec) {
                    dispatch2::DispatchQueue::main().exec_async(move || done(job, p));
                }
            });
        });
        job
    }

    /// A picture came: it goes on the layer when it is the newest, at `at`. True for the first
    /// picture of this palette (FERMA_DEBUG_TIMING).
    pub fn drawn(&mut self, job: u64, p: &PalettePicture, at: &At) -> bool {
        if job != self.job {
            return false;
        }
        let first = self.rows.is_empty() && self.card.size.width == 0.0;
        let (left, top) = (at.left, at.top);
        let y = if at.flipped { top } else { at.height - top - p.height };
        still(|| {
            // SAFETY: an IOSurfaceRef is toll-free an IOSurface, which CALayer.contents takes and
            // shows without a copy.
            let contents: &AnyObject = unsafe { &*std::ptr::from_ref(&*p.surface.0).cast::<AnyObject>() };
            // SAFETY: the layer keeps its own reference to the surface.
            unsafe { self.layer.setContents(Some(contents)) };
            self.layer.setContentsScale(at.scale);
            self.layer.setFrame(CGRect::new(CGPoint::new(left, y), CGSize::new(p.width, p.height)));
            // A shadow from its path: the render server draws it without looking at pixels, and
            // the picture needs no room for it.
            let card = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(p.width, p.height));
            let r = ferma_render::palette::RADIUS;
            // SAFETY: no transform; the radius is under half of either side.
            let path = unsafe { objc2_core_graphics::CGPath::with_rounded_rect(card, r, r, std::ptr::null()) };
            self.layer.setShadowPath(Some(&path));
            self.layer.setShadowColor(Some(&objc2_core_graphics::CGColor::new_srgb(0.0, 0.0, 0.0, 1.0)));
            self.layer.setShadowOpacity(if at.dark { 0.5 } else { 0.2 });
            self.layer.setShadowRadius(18.0);
            self.layer.setShadowOffset(CGSize::new(0.0, if at.flipped { 8.0 } else { -8.0 }));
        });
        self.origin = (left, top);
        self.card = p.card;
        self.caret = p.caret;
        self.rows = p.rows.clone();
        first
    }

    /// The caret of the field in points from the parent's top left (x, y, width, height): where
    /// an input method shows its candidates. None before the first picture.
    pub fn field(&self) -> Option<(f64, f64, f64, f64)> {
        (self.card.size.width > 0.0).then(|| {
            let (x, y) = (self.origin.0 + self.caret.0, self.origin.1 + self.caret.1);
            (x, y, 2.0, 22.0)
        })
    }

    /// What a point (points from the parent's top left) is on: Some(None) the card, Some(row)
    /// a row of the model, None outside the card.
    pub fn hit(&self, x: f64, y: f64) -> Option<Option<usize>> {
        let (px, py) = (x - self.origin.0, y - self.origin.1);
        let inside = |r: &CGRect| {
            px >= r.origin.x && px < r.origin.x + r.size.width && py >= r.origin.y && py < r.origin.y + r.size.height
        };
        if !inside(&self.card) {
            return None;
        }
        Some(self.rows.iter().position(inside).map(|i| self.first + i))
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        // No picture still on the queue goes on a layer that is gone.
        self.latest.store(u64::MAX, Ordering::Release);
        let layer = self.layer.clone();
        // The surface goes with its contents first: the render server lets go of it then.
        still(move || {
            // SAFETY: no contents is a valid value.
            unsafe { layer.setContents(None) };
            layer.removeFromSuperlayer();
        });
    }
}

/// VoiceOver says `text` (the row chosen, FR-WIN-7).
pub fn announce(text: &str) {
    use objc2_app_kit::{
        NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
        NSAccessibilityPostNotificationWithUserInfo, NSAccessibilityPriorityKey, NSApplication,
    };
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let text = objc2_foundation::NSString::from_str(text);
    let high = objc2_foundation::NSNumber::new_isize(90);
    // SAFETY: the documented keys of an announcement, with a string and a number; the element
    // is the application, as AppKit's own announcements use.
    unsafe {
        let info = objc2_foundation::NSDictionary::<objc2_foundation::NSString, AnyObject>::from_slices(
            &[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey],
            &[&*text as &AnyObject, &*high as &AnyObject],
        );
        NSAccessibilityPostNotificationWithUserInfo(
            &app,
            NSAccessibilityAnnouncementRequestedNotification,
            Some(&info),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FR-TAB-12, the owner: the list of tabs is a tenth wider than the commands; both keep to the window.
    #[test]
    fn the_list_of_tabs_is_wider_where_there_is_room() {
        let both = |window| (width(Mode::Tabs, window), width(Mode::Commands, window));
        assert_eq!(both(1000.0), (704.0, 640.0));
        assert_eq!(both(720.0), (672.0, 640.0));
        assert_eq!(both(500.0), (452.0, 452.0));
        assert_eq!(both(300.0), (320.0, 320.0));
    }
}
