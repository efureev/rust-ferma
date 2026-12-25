//! FR-WIN-11, FR-TAB-19: the quick terminal, one window that a shortcut brings over any app and
//! hides again (ADR-0023, docs/design/quick-terminal.md). It is a window of Ferma like the others,
//! with tabs of its own in fermad; here is what it does differently. Its geometry and the rules of
//! the shortcut need no AppKit: `crate::quick`.
#![allow(non_snake_case)]

use objc2::{DefinedClass, Message, define_class, msg_send};
use objc2_app_kit::{
    NSColor, NSFloatingWindowLevel, NSModalResponseCancel, NSPanel, NSResponder, NSSavePanel, NSScreen,
    NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_foundation::NSObject;
use objc2_quartz_core::{CABasicAnimation, CACornerMask, CAMediaTiming, CAMediaTimingFunction};

use ferma_config::{Edge, OnScreen, QuickTerminal, Shortcut};

use super::super::hotkey;
use super::*;
use crate::quick::{self as rules, Grip, Rect};

define_class!(
    // SAFETY: NSPanel has no subclassing requirements; Panel does not implement Drop.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaQuickPanel"]
    pub struct Panel;

    impl Panel {
        /// Without a title bar AppKit would give it no keys.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        /// It stands where `quick_place` put it: over a full-screen app AppKit would move it below the
        /// menu bar, which is not there.
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain(&self, frame: NSRect, _screen: Option<&NSScreen>) -> NSRect {
            frame
        }

        /// The ordinary window used last stays the main one.
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

define_class!(
    // SAFETY: NSView has no subclassing requirements; Body does not implement Drop.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaQuickBody"]
    #[ivars = usize]
    /// What the panel holds: it cuts the round corners and what slides out of the window, and its
    /// free edges change the size.
    pub struct Body;

    impl Body {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, at: NSPoint) -> Option<Retained<NSView>> {
            // The panel's content: its parent's coordinates are its own.
            let grip = with_window(*self.ivars(), |a| a.quick_grip(at).is_some()).unwrap_or(false);
            if grip {
                Some(Retained::into_super(self.retain()))
            } else {
                // SAFETY: NSView's own search, with the point it was asked about.
                unsafe { msg_send![super(self), hitTest: at] }
            }
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            // The pointer on the screen: the window changes under it, and its own points with it.
            let (at, mouse) = (event.locationInWindow(), NSEvent::mouseLocation());
            later_window(*self.ivars(), move |a| a.quick_size_from(at, mouse));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, _event: &NSEvent) {
            let mouse = NSEvent::mouseLocation();
            later_window(*self.ivars(), move |a| a.quick_size_to(mouse));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            later_window(*self.ivars(), |a| a.quick_size_done());
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            let b = self.bounds();
            let (w, h, g) = (b.size.width, b.size.height, rules::GRIP);
            let Some(edge) = with_window(*self.ivars(), |a| a.config.quick.edge) else { return };
            let strips = [
                (Edge::Left, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(g, h))),
                (Edge::Right, NSRect::new(NSPoint::new(w - g, 0.0), NSSize::new(g, h))),
                (Edge::Bottom, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, g))),
                (Edge::Top, NSRect::new(NSPoint::new(0.0, h - g), NSSize::new(w, g))),
            ];
            for (side, strip) in strips.into_iter().filter(|s| s.0 != edge) {
                #[allow(deprecated)]
                let cursor = match side {
                    Edge::Left | Edge::Right => NSCursor::resizeLeftRightCursor(),
                    Edge::Top | Edge::Bottom => NSCursor::resizeUpDownCursor(),
                };
                self.addCursorRect_cursor(strip, &cursor);
            }
        }
    }
);

impl Body {
    fn new(mtm: MainThreadMarker, frame: NSRect, wid: usize) -> Retained<Body> {
        let this = Self::alloc(mtm).set_ivars(wid);
        // SAFETY: NSView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

/// Where the window is between two presses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Hidden,
    /// It has the keyboard and shows nothing yet: the screen of its tab is on the way.
    Waiting,
    Shown,
}

enum Typed {
    Keys(Vec<u8>),
    Paste(String),
}

impl Typed {
    fn len(&self) -> usize {
        match self {
            Typed::Keys(b) => b.len(),
            Typed::Paste(t) => t.len(),
        }
    }
}

/// What the window of the quick terminal has besides an ordinary one's.
pub struct Quick {
    pub phase: Phase,
    /// Counts the times it was shown and hidden: a timer of an earlier time does nothing.
    turn: u64,
    /// Typed before the tab's screen came, for that tab; pasted text apart, for only the screen
    /// says how its program takes one.
    typed: Vec<Typed>,
    /// The screen of the tab has not come since the window was called.
    blind: bool,
    /// It had tabs since it was called: an empty list now means the last one closed.
    had_tabs: bool,
    /// The window of Ferma that had the keyboard: it gets it back.
    before: Option<Retained<NSWindow>>,
    /// Called by a click on a notification, for which macOS brought Ferma forward.
    clicked: bool,
    /// What its place was worked out from.
    placed: Option<(Edge, u8, u8, OnScreen)>,
    /// The screen it is on, and the part of it that was free then.
    screen: isize,
    free: Rect,
    /// Too much was typed before the screen came: the rest of it goes nowhere.
    full: bool,
    /// The mouse changes its size: the room, the frame and the pointer at the start.
    sizing: Option<(Rect, Rect, Grip, NSPoint)>,
    body: Option<Retained<Body>>,
}

impl Quick {
    fn new() -> Quick {
        Quick {
            phase: Phase::Hidden,
            turn: 0,
            typed: Vec::new(),
            blind: false,
            had_tabs: false,
            before: None,
            clicked: false,
            placed: None,
            screen: 0,
            free: Rect::new(0.0, 0.0, 0.0, 0.0),
            full: false,
            sizing: None,
            body: None,
        }
    }
}

/// What is in force in this Ferma, whichever window read the settings.
#[derive(Default)]
struct Force {
    /// The first frame of Ferma is on the screen: the shortcut may be asked for.
    started: bool,
    /// fermad had tabs of the quick terminal when Ferma started.
    tabs: bool,
    on: bool,
    /// The field of the settings waits for a new shortcut: the old one must not act meanwhile.
    field: bool,
    shortcut: Option<Shortcut>,
    keys: Option<hotkey::Keys>,
    /// Why the shortcut does not work.
    refused: Option<String>,
}

thread_local! {
    static FORCE: RefCell<Force> = RefCell::new(Force::default());
    /// Goes up as an ordinary window gets the keyboard: which was used last.
    static USED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Since when (the clock of events) and until when the keyboard may leave the quick terminal
    /// without the user (`quick_settles`).
    static SETTLES: std::cell::Cell<Option<(f64, Instant)>> = const { std::cell::Cell::new(None) };
}

pub fn next_use() -> u64 {
    USED.set(USED.get() + 1);
    USED.get()
}

pub fn is_on() -> bool {
    FORCE.with(|f| f.borrow().on)
}

/// Why the shortcut does not work, for the settings window.
pub fn refused() -> Option<String> {
    FORCE.with(|f| f.borrow().refused.clone())
}

/// The keyboard is at the quick terminal or at a sheet on it. Not `NSApp.isActive`: it has the
/// keyboard while another app is in front.
pub fn has_keys(mtm: MainThreadMarker) -> bool {
    let Some(w) = NSApplication::sharedApplication(mtm).keyWindow() else { return false };
    let quick = |w: &NSWindow| w.downcast_ref::<Panel>().is_some();
    quick(&w) || w.sheetParent().is_some_and(|p| quick(&p))
}

/// Ferma comes to the front with `w`. From the quick terminal another app is in front, and it
/// would not give way to a mere `activate()` (macOS 14 and later).
pub fn come_forward(mtm: MainThreadMarker, w: Option<&NSWindow>) {
    chosen();
    let ns = NSApplication::sharedApplication(mtm);
    let quick = has_keys(mtm);
    if let Some(w) = w {
        w.makeKeyAndOrderFront(None);
    }
    if quick { bring_forward(&ns) } else { ns.activate() }
}

/// The shortcut, in any app.
pub fn pressed() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let ns = NSApplication::sharedApplication(mtm);
    // A question of Ferma stops all its windows: the user is shown what it waits for.
    if let Some(w) = ns.modalWindow() {
        bring_forward(&ns);
        w.makeKeyAndOrderFront(None);
        return;
    }
    toggle();
}

/// Window → Quick Terminal, the palette and the shortcut.
pub fn toggle() {
    timing::mark("quick_request");
    later_global(|apps| {
        read_settings(apps);
        if !is_on() {
            return;
        }
        match apps.iter_mut().flatten().find(|a| a.quick.is_some()) {
            Some(a) => a.quick_press(),
            None => {
                if let Some(a) = make(apps, 0) {
                    a.quick_show();
                }
            }
        }
    });
}

/// FR-TAB-19: Move Tab to Quick Terminal: it takes the tab and shows it.
pub fn take_tab(session: u32) {
    later_global(move |apps| {
        if !is_on() || !apps.iter().flatten().any(|a| a.quick.is_none() && a.has_tab(session)) {
            return;
        }
        let known = apps.iter().flatten().position(|a| a.quick.is_some());
        let quick = match known {
            Some(i) => apps.iter_mut().flatten().nth(i),
            None => make(apps, session),
        };
        let Some(a) = quick else { return };
        a.adopt = session;
        if a.window_shown {
            a.quick_attach();
            a.quick_take_keys();
        } else {
            a.quick_show();
        }
    });
}

/// The window of the quick terminal, hidden: at the first call, or as Ferma starts with tabs in it.
fn make(apps: &mut Apps, adopt: u32) -> Option<&mut App> {
    let mtm = MainThreadMarker::new()?;
    let from = pick(apps, To::Ordinary)?;
    let (config, dark) = (from.config.clone(), from.system_dark);
    let writer = ferma_client::Writer::to_nobody().ok()?;
    let wid = apps.len();
    let mut a = App::new(mtm, config, Vec::new(), Default::default(), writer, wid);
    a.quick = Some(Box::new(Quick::new()));
    a.connected = false;
    a.adopt = adopt;
    a.system_dark = dark;
    a.focused = false;
    a.visible = false;
    a.quick_open();
    a.connect_anew();
    apps.push(Some(a));
    apps.last_mut()?.as_mut()
}

/// Once, after the first frame of Ferma: the start waits for none of it.
pub fn start() {
    let first = FORCE.with(|f| !std::mem::replace(&mut f.borrow_mut().started, true));
    if first {
        later_global(applied);
    }
}

/// fermad has tabs of the quick terminal from before: their window is made, hidden, or nobody
/// would tell of them.
pub fn has_tabs() {
    FORCE.with(|f| f.borrow_mut().tabs = true);
    if FORCE.with(|f| f.borrow().started) {
        later_global(applied);
    }
}

/// The settings are read (again): the quick terminal is as they say. Every window that reads them
/// calls this; what is in force already is left alone.
pub fn applied(apps: &mut Apps) {
    if !FORCE.with(|f| f.borrow().started) {
        return;
    }
    let Some(q) = pick(apps, To::Ordinary).map(|a| a.config.quick.clone()) else { return };
    let was = FORCE.with(|f| std::mem::replace(&mut f.borrow_mut().on, q.enabled));
    if was != q.enabled {
        super::super::start::show_quick_item(q.enabled);
        tell(apps);
        if !q.enabled {
            let tabs = apps.iter().flatten().any(|a| a.quick.is_some() && a.tab_count() > 0);
            close(apps, true);
            if tabs {
                hand_over(apps);
            }
        }
    }
    register(apps, &q);
    if q.enabled
        && FORCE.with(|f| std::mem::take(&mut f.borrow_mut().tabs))
        && !apps.iter().flatten().any(|a| a.quick.is_some())
    {
        make(apps, 0);
    }
    if let Some(a) = apps.iter_mut().flatten().find(|a| a.quick.is_some()) {
        a.quick_settings();
    }
}

/// The window used last has got the tabs of the quick terminal: with no window on the screen it
/// shows itself. A hidden one is asked to by fermad, which has the tab to show.
fn hand_over(apps: &mut Apps) {
    if apps.iter().flatten().any(|a| a.ordinary() && a.on_screen()) {
        return;
    }
    let settings = apps.iter().flatten().find_map(|a| a.settings_in_use());
    let Some(a) = pick(apps, To::Ordinary) else { return };
    a.takes_quick = !a.window_shown;
    if let Some(w) = a.window.as_ref().filter(|_| a.window_shown) {
        w.deminiaturize(None);
        if let Some(s) = settings {
            s.makeKeyAndOrderFront(None);
        }
    }
}

/// Before it shows, as when Ferma comes to the front: an edit of the settings made in an editor.
pub fn read_settings(apps: &mut Apps) {
    apps.iter_mut().flatten().for_each(|a| a.check_settings_file());
    applied(apps);
}

/// An ordinary window tells fermad whether the quick terminal is on: the one used last, whose
/// group gets the tabs when it is off. While that one has no connection nobody does: it tells as
/// it connects again.
pub fn tell(apps: &mut Apps) {
    let known = FORCE.with(|f| f.borrow().started).then(is_on);
    let Some(a) = pick(apps, To::Ordinary).filter(|a| a.connected) else { return };
    // Before the first frame of Ferma nothing is in force yet: what the settings say.
    let on = known.unwrap_or(a.config.quick.enabled);
    a.send(&Msg::Quick { on });
    // It gave up waiting for fermad, hidden, where nobody sees its Start fermad.
    if let Some(q) = apps.iter_mut().flatten().find(|a| a.quick.is_some()) {
        q.connect_anew();
    }
}

/// The shortcut of the settings is asked of macOS, or given back.
fn register(apps: &mut Apps, q: &QuickTerminal) {
    let same = FORCE.with(|f| {
        let mut f = f.borrow_mut();
        let want = (q.enabled && !f.field).then(|| q.shortcut.clone());
        let same = f.shortcut == want;
        if !same {
            f.keys = None;
            f.refused = None;
            f.shortcut = want;
        }
        same || f.shortcut.is_none()
    });
    if same {
        return;
    }
    let refused = refusal(&q.shortcut, &q_keys(apps)).or_else(|| match hotkey::register(&q.shortcut) {
        Ok(keys) => {
            FORCE.with(|f| f.borrow_mut().keys = Some(keys));
            None
        }
        Err(e) => {
            let sign = rules::sign(&q.shortcut, hotkey::keyboard());
            Some(format!("macOS did not give {sign} to Ferma (error {e})."))
        }
    });
    FORCE.with(|f| f.borrow_mut().refused = refused.clone());
    let card = |a: &mut App| match &refused {
        Some(why) => a.banners.say(Banner::with(
            draw::Topic::Shortcut,
            format!("The shortcut of the quick terminal does not work: {why} Window → Quick Terminal does."),
            &[BannerAction::KeyboardSettings],
        )),
        None => a.banners.clear(draw::Topic::Shortcut),
    };
    if let Some(a) = pick(apps, To::Ordinary) {
        card(a);
        a.notices_sync();
        if let Some(w) = &mut a.settings {
            w.show_values(&a.config);
        }
    }
}

fn q_keys(apps: &mut Apps) -> Vec<(Shortcut, ferma_config::KeyAction)> {
    pick(apps, To::Ordinary).map(|a| a.config.keys.clone()).unwrap_or_default()
}

/// Why `s` cannot be the shortcut: a menu of Ferma, `[keys]` or macOS has it.
pub fn refusal(s: &Shortcut, keys: &[(Shortcut, ferma_config::KeyAction)]) -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    let menu = super::super::start::menu_shortcuts(mtm);
    rules::taken(s, hotkey::keyboard(), keys, &menu, &hotkey::system())
}

/// The field of the settings waits for a shortcut (or no more): the one in force must reach it.
pub fn field_waits(waits: bool) {
    let was = FORCE.with(|f| std::mem::replace(&mut f.borrow_mut().field, waits));
    if was != waits {
        later_global(applied);
    }
}

/// The window goes for good: the quick terminal is off, or its group is another Ferma's now. Its
/// tabs go on in fermad. `back`: the keyboard goes where it was.
pub fn close(apps: &mut Apps, back: bool) {
    for slot in apps.iter_mut() {
        let Some(a) = slot.as_mut().filter(|a| a.quick.is_some()) else { continue };
        a.quick_hide(back);
        a.ghost_hide();
        a.closing = true;
        a.connected = false;
        a.writer.shutdown();
        if let Some(w) = a.window.take() {
            w.setDelegate(None);
            w.close();
        }
        *slot = None;
    }
    set_badge(apps);
}

/// A sheet on the quick terminal goes as with its Cancel: another question comes, or the window
/// hides, and a question nobody sees must not hold up the others.
pub fn cancel_sheet() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    for w in NSApplication::sharedApplication(mtm).windows() {
        if w.downcast_ref::<Panel>().is_some() {
            drop_sheet(&w);
        }
    }
}

fn drop_sheet(w: &NSWindow) {
    let Some(sheet) = w.attachedSheet() else { return };
    match sheet.downcast_ref::<NSSavePanel>() {
        // SAFETY: the action of its Cancel button, sent as the button would.
        Some(files) => unsafe { files.cancel(None) },
        None => w.endSheet_returnCode(&sheet, NSModalResponseCancel),
    }
}

/// Another Space, or a screen that came or went.
pub fn moved(screens: bool) {
    later_global(move |apps| {
        let Some(a) = apps.iter_mut().flatten().find(|a| a.quick.is_some()) else { return };
        // Once more in a moment, for one called meanwhile too: the last app may be on the list still.
        if !screens && let Ok(t) = dispatch2::DispatchTime::try_from(rules::LEAVES) {
            let wid = a.wid;
            let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, App::quick_room));
        }
        if !a.window_shown {
            return;
        }
        if screens {
            a.quick_screens();
        } else if !a.config.quick.keep_open && !a.quick_brought() {
            a.quick_hide(false);
        } else {
            a.quick_room();
        }
    });
}

fn rect(r: NSRect) -> Rect {
    Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
}

fn ns_rect(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.w, r.h))
}

/// The screen the window comes on.
fn screen(mtm: MainThreadMarker, on: OnScreen) -> Option<Retained<NSScreen>> {
    let screens = NSScreen::screens(mtm);
    let there = match on {
        OnScreen::Pointer => {
            let p = NSEvent::mouseLocation();
            screens.iter().find(|s| rect(s.frame()).has(p.x, p.y))
        }
        OnScreen::Keyboard => NSScreen::mainScreen(mtm),
    };
    there.or_else(|| screens.iter().next())
}

/// The part of `screen` the window may take.
fn room(mtm: MainThreadMarker, screen: &NSScreen) -> Rect {
    let all = rect(screen.frame());
    let notch = screen.safeAreaInsets().top;
    // The first screen has the menu bar; its corner is the zero of all of them.
    let top = NSScreen::screens(mtm).iter().next().map_or(0.0, |s| s.frame().size.height);
    let covered = other_windows(top).into_iter().any(|w| rules::covers(all, notch, w));
    rules::free_part(all, rect(screen.visibleFrame()), notch, covered)
}

/// The number macOS gives a screen while it is there.
fn number(screen: &NSScreen) -> isize {
    let d = screen.deviceDescription();
    let n = d.objectForKey(&NSString::from_str("NSScreenNumber"));
    n.and_then(|n| n.downcast::<objc2_foundation::NSNumber>().ok()).map_or(0, |n| n.as_isize())
}

/// The ordinary windows of all apps on the screens, in AppKit's coordinates (`top`: the height of
/// the first screen). Their places need no permission; their titles would.
fn other_windows(top: f64) -> Vec<Rect> {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CGRect};
    use objc2_core_graphics as cg;
    let options = cg::CGWindowListOption::OptionOnScreenOnly | cg::CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = cg::CGWindowListCopyWindowInfo(options, cg::kCGNullWindowID) else { return Vec::new() };
    // SAFETY: Core Graphics documents an array of dictionaries with string keys.
    let list = unsafe { list.cast_unchecked::<CFDictionary<CFString, objc2_core_foundation::CFType>>() };
    let number = |d: &CFDictionary<CFString, objc2_core_foundation::CFType>, key: &CFString| {
        d.get(key).and_then(|v| v.downcast::<CFNumber>().ok()).and_then(|n| n.as_f64())
    };
    // SAFETY: the key constants of Core Graphics.
    let (layer, alpha, bounds) = unsafe { (cg::kCGWindowLayer, cg::kCGWindowAlpha, cg::kCGWindowBounds) };
    list.iter()
        .filter(|d| number(d, layer) == Some(0.0) && number(d, alpha).is_none_or(|a| a > 0.0))
        .filter_map(|d| {
            let b = d.get(bounds)?.downcast::<CFDictionary>().ok()?;
            let mut r = CGRect::default();
            // SAFETY: the dictionary Core Graphics made for a window's bounds and a place for them.
            unsafe { cg::CGRectMakeWithDictionaryRepresentation(Some(&b), &mut r) }.then_some(r)
        })
        .map(|r| Rect::new(r.origin.x, top - r.origin.y - r.size.height, r.size.width, r.size.height))
        .collect()
}

/// What of the settings its place comes from.
fn placing(q: &QuickTerminal) -> (Edge, u8, u8, OnScreen) {
    (q.edge, q.length, q.depth, q.screen)
}

/// For `long` the keyboard may leave the quick terminal without the user.
fn settle(long: std::time::Duration) {
    let now = objc2_foundation::NSProcessInfo::processInfo().systemUptime();
    SETTLES.set(Some((now, Instant::now() + long)));
}

fn settling() -> bool {
    SETTLES.get().is_some_and(|(_, until)| Instant::now() < until)
}

/// The user goes to another window of Ferma: the keyboard leaves the quick terminal on their word.
pub fn chosen() {
    SETTLES.set(None);
}

/// The Spaces and the keyboard are watched from the first window on: a quick terminal nobody calls
/// costs nothing.
fn watch() {
    thread_local!(static WATCHES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if WATCHES.replace(true) {
        return;
    }
    let told = block2::RcBlock::new(|_: std::ptr::NonNull<objc2_foundation::NSNotification>| moved(false));
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: a notification of AppKit without an object; the block takes nothing with it, the
    // center copies it, and with no queue it runs where the notification is posted: the main thread.
    let watch = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(objc2_app_kit::NSWorkspaceActiveSpaceDidChangeNotification),
            None,
            None,
            &told,
        )
    };
    // For as long as Ferma runs.
    std::mem::forget(watch);
    // Any window of Ferma, a sheet and the settings too: Cmd+H is about the one with the keyboard.
    let told = block2::RcBlock::new(|_: std::ptr::NonNull<objc2_foundation::NSNotification>| {
        if let Some(mtm) = MainThreadMarker::new() {
            super::super::start::hide_item(has_keys(mtm));
        }
    });
    let center = objc2_foundation::NSNotificationCenter::defaultCenter();
    // SAFETY: the names of notifications of AppKit, posted on the main thread; the rest as above.
    let (became, resigned) =
        unsafe { (objc2_app_kit::NSWindowDidBecomeKeyNotification, objc2_app_kit::NSWindowDidResignKeyNotification) };
    for name in [became, resigned] {
        // SAFETY: as above.
        let watch = unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &told) };
        std::mem::forget(watch);
    }
}

impl App {
    /// At the start: what the settings say.
    pub fn tell_quick(&mut self) {
        let on = self.config.quick.enabled;
        self.send(&Msg::Quick { on });
    }

    /// Which items about the quick terminal the menus of this window have.
    pub(super) fn home(&self) -> state::Home {
        match (self.ordinary(), is_on()) {
            (false, _) => state::Home::Quick,
            (true, true) => state::Home::BesideQuick,
            (true, false) => state::Home::Ordinary,
        }
    }

    /// The panel, not on the screen yet.
    fn quick_open(&mut self) {
        let mtm = self.mtm;
        watch();
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(960.0, 400.0));
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        // SAFETY: NSPanel's designated initializer; the window is kept alive by `self` (not
        // released on close).
        let panel: Retained<Panel> = unsafe {
            let p: Retained<Panel> = msg_send![
                super(Panel::alloc(mtm).set_ivars(())),
                initWithContentRect: frame,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ];
            p.setReleasedWhenClosed(false);
            p
        };
        panel.setTitle(&NSString::from_str("Ferma"));
        // Above the windows of other apps, below the menu bar and what an input method shows.
        panel.setFloatingPanel(true);
        panel.setLevel(NSFloatingWindowLevel);
        // Ferma is mostly not in front when it is called, or hidden: neither hides it.
        panel.setHidesOnDeactivate(false);
        panel.setCanHide(false);
        panel.setBecomesKeyOnlyIfNeeded(false);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        panel.setExcludedFromWindowsMenu(true);
        panel.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::None);
        panel.setTabbingMode(NSWindowTabbingMode::Disallowed);
        panel.setMovable(false);
        // The corners are cut by the content: the window itself has no ground.
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        // A question on it never holds up a quit.
        panel.setPreventsApplicationTerminationWhenModal(false);
        panel.setAcceptsMouseMovedEvents(true);
        let body = Body::new(mtm, frame, self.wid);
        body.setWantsLayer(true);
        if let Some(l) = body.layer() {
            l.setMasksToBounds(true);
            l.setCornerRadius(rules::CORNER);
        }
        let view = self.make_view(frame);
        view.setAutoresizingMask(
            objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
                | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        view.setAlphaValue(0.0);
        body.addSubview(&view);
        let delegate = WindowDelegate::new(mtm, self.wid);
        panel.setContentView(Some(&body));
        panel.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        panel.makeFirstResponder(Some(&view));
        if std::env::var_os("FERMA_DEBUG").is_some() {
            eprintln!("ferma: quick terminal, window number {}", panel.windowNumber());
        }
        if let Some(q) = self.quick.as_mut() {
            q.body = Some(body);
        }
        self.window = Some(Retained::into_super(Retained::into_super(panel)));
        self.view = Some(view);
        self.delegate = Some(delegate);
    }

    /// The window takes the group of the quick terminal: with its screen while it is shown,
    /// otherwise only to hear of its tabs.
    pub(super) fn quick_attach(&mut self) {
        let adopt = std::mem::take(&mut self.adopt);
        let (cols, rows) = (self.layout.cols as u16, self.layout.rows as u16);
        self.sent_size = None;
        self.answered_size = None;
        let hidden = !self.window_shown;
        self.send(&Msg::QuickAttach { adopt, cols, rows, hidden });
    }

    /// The shortcut, by where the window is now.
    fn quick_press(&mut self) {
        if !self.window_shown {
            self.quick_show();
        } else if self.quick_has_keys() {
            self.quick_hide(true);
        } else {
            self.quick_take_keys();
        }
    }

    /// The keyboard is at the window or at the sheet on it.
    pub(super) fn quick_has_keys(&self) -> bool {
        self.quick.is_some()
            && self
                .window
                .as_ref()
                .is_some_and(|w| w.isKeyWindow() || w.attachedSheet().is_some_and(|s| s.isKeyWindow()))
    }

    /// It has the keyboard at once, and shows itself with the screen of its tab as it is now: that
    /// is on its way from fermad (`quick_fresh`), or is not waited for any longer (`quick_late`).
    pub(super) fn quick_show(&mut self) {
        let (Some(w), Some(view)) = (self.window.clone(), self.view.clone()) else { return };
        if self.window_shown {
            return;
        }
        let Some(screen) = screen(self.mtm, self.config.quick.screen) else { return };
        let before = NSApplication::sharedApplication(self.mtm).keyWindow();
        view.setAlphaValue(0.0);
        self.quick_place(&screen);
        let adopts = self.adopt != 0;
        let Some(q) = self.quick.as_mut() else { return };
        q.turn += 1;
        q.phase = Phase::Waiting;
        q.blind = true;
        q.full = false;
        q.typed.clear();
        q.had_tabs = adopts;
        q.clicked = false;
        settle(rules::SETTLES);
        q.before = before;
        let turn = q.turn;
        self.quick_forget_screen();
        // FR-VT-4: its program is told of the keyboard when the screen says that it asked.
        self.focus_first = true;
        self.window_shown = true;
        self.visible = true;
        w.makeKeyAndOrderFront(None);
        timing::mark("quick_keys");
        // The screen may have other pixels than the one it was on: AppKit tells of it later.
        let scale = self.scale();
        self.renderer.set_font(&self.config.font, self.font_size, scale);
        self.update_layout();
        if self.palette.is_some() {
            self.palette_draw();
        }
        self.seen_again();
        if self.connected {
            self.quick_attach();
        } else {
            self.connect_anew();
        }
        let wid = self.wid;
        if let Ok(t) = dispatch2::DispatchTime::try_from(rules::FRESH) {
            let _ = dispatch2::DispatchQueue::main().after(t, move || later_window(wid, move |a| a.quick_late(turn)));
        }
        self.quick_welcome();
        later_global(set_badge);
        dispatch2::DispatchQueue::main().exec_async(super::super::update::check_if_due);
    }

    /// What was on it before is not shown again, and takes no memory while it is hidden.
    fn quick_forget_screen(&mut self) {
        let mut s = self.shared.lock().unwrap();
        s.mirror = Default::default();
        (s.screen_pending, s.screen_news) = (false, false);
    }

    /// Once for this user: how it goes away again.
    fn quick_welcome(&mut self) {
        let works = FORCE.with(|f| f.borrow().keys.is_some());
        if works && first_time("FermaQuickShown", "FERMA_TEST_QUICK_CARD") {
            let sign = rules::sign(&self.config.quick.shortcut, hotkey::keyboard());
            self.banners.say(Banner::text(format!("Press {sign} again to hide this window. Programs in it go on.")));
            self.notices_sync();
        }
    }

    /// The window at its edge of `screen`.
    fn quick_place(&mut self, screen: &NSScreen) {
        let Some(w) = self.window.clone() else { return };
        let free = room(self.mtm, screen);
        let r = rules::place(free, &self.config.quick);
        self.quick_corners(free, r);
        if let Some(q) = self.quick.as_mut() {
            q.placed = Some(placing(&self.config.quick));
            (q.screen, q.free) = (number(screen), free);
            q.sizing = None;
        }
        if rect(w.frame()) != r {
            w.setFrame_display(ns_rect(r), false);
        }
    }

    /// Round corners away from the edge; none when it goes from wall to wall.
    fn quick_corners(&self, free: Rect, r: Rect) {
        let edge = self.config.quick.edge;
        let whole = match edge {
            Edge::Top | Edge::Bottom => r.w >= free.w - 1.0,
            Edge::Left | Edge::Right => r.h >= free.h - 1.0,
        };
        let names = [
            CACornerMask::LayerMinXMinYCorner,
            CACornerMask::LayerMaxXMinYCorner,
            CACornerMask::LayerMinXMaxYCorner,
            CACornerMask::LayerMaxXMaxYCorner,
        ];
        let on = names.into_iter().zip(rules::corners(edge, whole)).filter(|c| c.1);
        let mask = on.fold(CACornerMask::empty(), |a, c| a | c.0);
        if let Some(l) = self.quick.as_ref().and_then(|q| q.body.as_ref()).and_then(|b| b.layer()) {
            with_no_animation(|| l.setMaskedCorners(mask));
        }
    }

    /// Nothing of its own is on the screen yet: a frame is drawn all the same.
    pub(super) fn quick_waiting(&self) -> bool {
        self.quick.as_ref().is_some_and(|q| q.phase == Phase::Waiting)
    }

    pub(super) fn quick_blind(&self) -> bool {
        self.window_shown && self.quick.as_ref().is_some_and(|q| q.blind)
    }

    /// Typed before the screen came: kept for the tab, in order.
    pub(super) fn quick_type(&mut self, bytes: &[u8]) {
        self.quick_hold(Typed::Keys(bytes.to_vec()));
    }

    pub(super) fn quick_paste(&mut self, text: &str) {
        self.quick_hold(Typed::Paste(text.to_string()));
    }

    fn quick_hold(&mut self, what: Typed) {
        let Some(q) = self.quick.as_mut() else { return };
        q.full |= q.typed.iter().map(Typed::len).sum::<usize>() + what.len() > rules::TYPED;
        if !q.full {
            q.typed.push(what);
        }
    }

    /// No tab will take what was typed: its shell did not start, or fermad has gone. Nor will the
    /// next one take what is typed with the card about it on the window.
    pub(super) fn quick_untype(&mut self) {
        if let Some(q) = self.quick.as_mut().filter(|q| q.blind) {
            q.typed.clear();
            q.full = true;
        }
    }

    /// The screen of the tab in front has come: it gets what was typed meanwhile, unless it waits
    /// for an Enter to start its command (FR-SES-12), which must not be one typed blindly.
    pub(super) fn quick_fresh(&mut self) {
        let (active, rests, bracketed) = {
            let s = self.shared.lock().unwrap();
            if s.active == 0 || s.mirror.session != s.active {
                return;
            }
            let tab = s.tabs.iter().find(|t| t.id == s.active);
            let bracketed = s.mirror.modes.contains(Modes::BRACKETED_PASTE);
            (s.active, tab.is_none_or(|t| t.asleep || t.status == Status::Exited), bracketed)
        };
        let Some(q) = self.quick.as_mut() else { return };
        q.blind = false;
        for t in std::mem::take(&mut q.typed).into_iter().filter(|_| !rests) {
            let bytes = match t {
                Typed::Keys(b) => b,
                Typed::Paste(t) => keys::paste_bytes(&t, bracketed),
            };
            self.send(&Msg::Input { session: active, bytes: &bytes });
        }
    }

    /// fermad has sent no screen in time: the window comes with the colours of the theme and its
    /// bar, for silence would be taken for a shortcut that does not work.
    fn quick_late(&mut self, turn: u64) {
        if self.quick.as_ref().is_none_or(|q| q.turn != turn || q.phase != Phase::Waiting) {
            return;
        }
        if !self.connected && !self.banners.has(draw::Topic::Connection) {
            self.banners.say(Banner::with(draw::Topic::Connection, "Connecting to fermad…", &[]));
        }
        self.redraw(false);
        self.quick_ready();
    }

    /// The frame is drawn: the window slides in from its edge. The window itself stands, for it
    /// would show on a screen beyond the edge; what is in it moves.
    pub(super) fn quick_ready(&mut self) {
        let (Some(w), Some(view)) = (self.window.clone(), self.view.clone()) else { return };
        let Some(q) = self.quick.as_mut().filter(|q| q.phase == Phase::Waiting) else { return };
        q.phase = Phase::Shown;
        let turn = q.turn;
        self.renderer.wait_scheduled();
        let still = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        with_no_animation(|| {
            view.setAlphaValue(1.0);
            let Some(layer) = view.layer().filter(|_| !still) else { return };
            let size = view.bounds().size;
            let (dx, dy) = rules::slide_from(self.config.quick.edge, (size.width, size.height));
            let (path, from) =
                if dx != 0.0 { ("transform.translation.x", dx) } else { ("transform.translation.y", dy) };
            let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(path)));
            // SAFETY: numbers, as a translation takes them.
            unsafe {
                a.setFromValue(Some(&objc2_foundation::NSNumber::new_f64(from)));
                a.setToValue(Some(&objc2_foundation::NSNumber::new_f64(0.0)));
            }
            a.setDuration(rules::SLIDE);
            // SAFETY: a name constant of Core Animation.
            let ease = unsafe { objc2_quartz_core::kCAMediaTimingFunctionEaseOut };
            a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(ease)));
            layer.addAnimation_forKey(&a, Some(&NSString::from_str("slide")));
        });
        timing::mark("quick_shown");
        // The shadow follows what the window shows, and AppKit does not look again by itself.
        w.invalidateShadow();
        let wid = self.wid;
        if let Ok(t) = dispatch2::DispatchTime::try_from(Duration::from_secs_f64(rules::SLIDE + 0.02)) {
            let _ = dispatch2::DispatchQueue::main().after(t, move || {
                later_window(wid, move |a| {
                    let same = a.quick.as_ref().is_some_and(|q| q.turn == turn);
                    if let Some(w) = a.window.as_ref().filter(|_| same) {
                        w.invalidateShadow();
                    }
                });
            });
        }
    }

    /// It is on the screen, the keyboard elsewhere (Keep Open, or a sheet on it): it takes the
    /// keyboard, on the screen the settings name.
    pub(super) fn quick_take_keys(&mut self) {
        let Some(w) = self.window.clone() else { return };
        if self.quick_has_keys() {
            return;
        }
        if let Some(s) = screen(self.mtm, self.config.quick.screen)
            && self.quick.as_ref().is_some_and(|q| q.screen != number(&s))
        {
            self.quick_place(&s);
        }
        let before = NSApplication::sharedApplication(self.mtm).keyWindow();
        if let Some(q) = self.quick.as_mut() {
            q.before = before;
        }
        w.makeKeyAndOrderFront(None);
        if let Some(sheet) = w.attachedSheet() {
            sheet.makeKeyWindow();
        }
    }

    /// Shows its tab `id`: chosen in a list, named by `fermactl focus`, or its notification was
    /// `clicked`.
    pub(super) fn quick_focus(&mut self, id: u32, clicked: bool) {
        self.activate(id);
        if self.window_shown {
            self.quick_take_keys();
        } else {
            self.quick_show();
        }
        if let Some(q) = self.quick.as_mut().filter(|_| clicked) {
            q.clicked = true;
            settle(rules::CLICKED);
        }
    }

    /// It goes at once; its programs go on. `back`: the keyboard goes where it was, if the window
    /// has it. To another app it goes by itself.
    pub(super) fn quick_hide(&mut self, back: bool) {
        let Some(w) = self.window.clone().filter(|_| self.window_shown) else { return };
        let keys = self.quick_has_keys();
        drop_sheet(&w);
        self.palette_close();
        self.ghost_hide();
        self.mouse_left();
        w.orderOut(None);
        if let Some(view) = &self.view {
            view.setAlphaValue(0.0);
        }
        self.window_shown = false;
        self.visible = false;
        self.focused = false;
        // FR-VT-4: while the modes of its program are known.
        if self.focus_told.is_some() {
            self.focus_tell(false);
        }
        self.send(&Msg::Detach);
        self.quick_forget_screen();
        let Some(q) = self.quick.as_mut() else { return };
        q.turn += 1;
        q.phase = Phase::Hidden;
        q.blind = false;
        q.typed = Vec::new();
        q.sizing = None;
        let (before, clicked) = (q.before.take(), std::mem::take(&mut q.clicked));
        timing::mark("quick_hidden");
        later_global(set_badge);
        if !keys || !back {
            return;
        }
        if clicked {
            // macOS brought Ferma forward for the click: with no window of it on the screen the
            // app that was in front comes back.
            let mtm = self.mtm;
            later_global(move |apps| {
                if !apps.iter().flatten().any(|a| a.quick.is_none() && a.on_screen()) {
                    NSApplication::sharedApplication(mtm).hide(None);
                }
            });
        }
        // One in another Space would take the user there.
        if let Some(b) = before.filter(|b| b.isVisible() && b.isOnActiveSpace()) {
            b.makeKeyWindow();
        }
    }

    /// With a second screen macOS says late that another one became the active one, and AppKit then
    /// gives the keyboard to the window of Ferma there: the one that had it before the shortcut.
    /// While the quick terminal comes it takes the keyboard back, once. Any other window has it by
    /// the user's word: Cmd+N and Cmd+, may come right after the shortcut.
    /// So does a click on a notification of its tab: macOS brings Ferma forward for it, with one of
    /// its windows, in its own time.
    fn quick_settles(&mut self) -> bool {
        let ns = NSApplication::sharedApplication(self.mtm);
        let now = ns.keyWindow();
        let late = |q: &Quick| now.is_some() && q.before == now || q.clicked && ns.isActive();
        let Some(q) = self.quick.as_deref().filter(|q| late(q) && settling()) else { return false };
        // For a click macOS may do it more than once, and change the Space after that.
        if !q.clicked {
            SETTLES.set(None);
        }
        let Some(w) = self.window.as_ref() else { return false };
        w.makeKeyAndOrderFront(None);
        true
    }

    /// Another Space came with the window: macOS went to that of an ordinary window for the click on
    /// a notification of this one.
    fn quick_brought(&self) -> bool {
        self.quick.as_ref().is_some_and(|q| q.clicked) && settling()
    }

    /// The keyboard left the window: it hides, unless it is kept open or its own sheet has it.
    /// On the next turn of the loop, when AppKit has said who has the keyboard now.
    pub(super) fn quick_lost_keys(&mut self) {
        let Some(turn) = self.quick.as_ref().map(|q| q.turn) else { return };
        let wid = self.wid;
        // A press of the mouse on another window, and not one from before the call.
        let own = self.window.as_ref().map_or(0, |w| w.windowNumber());
        let press = |e: &NSEvent| {
            use objc2_app_kit::NSEventType as T;
            matches!(e.r#type(), T::LeftMouseDown | T::RightMouseDown | T::OtherMouseDown)
                && e.windowNumber() != own
                && SETTLES.get().is_some_and(|(since, _)| e.timestamp() >= since)
        };
        if NSApplication::sharedApplication(self.mtm).currentEvent().as_deref().is_some_and(press) {
            chosen();
        }
        dispatch2::DispatchQueue::main().exec_async(move || {
            later_window(wid, move |a| {
                let same = a.quick.as_ref().is_some_and(|q| q.turn == turn);
                let sheet = a.window.as_ref().is_some_and(|w| w.attachedSheet().is_some());
                if !same || !a.window_shown || sheet || a.quick_has_keys() || a.quick_settles() {
                    return;
                }
                if !a.config.quick.keep_open {
                    a.quick_hide(false);
                }
            });
        });
    }

    /// A new list of its tabs. The last one closed: it hides, and the next call opens a shell. An
    /// empty list before that (a shell that did not start) leaves it on the screen with its card.
    pub(super) fn quick_tabs(&mut self, empty: bool) {
        let Some(q) = self.quick.as_mut() else { return };
        if !empty {
            q.had_tabs = true;
        } else if std::mem::take(&mut q.had_tabs) {
            self.quick_hide(true);
        }
    }

    /// The settings are read again: what is on the screen follows them.
    fn quick_settings(&mut self) {
        self.check_settings_file();
        self.bar_sync();
        let want = placing(&self.config.quick);
        let Some(was) = self.quick.as_ref().and_then(|q| q.placed).filter(|_| self.window_shown) else { return };
        if was != want {
            let stays = was.3 == want.3;
            let now = self.window.as_ref().and_then(|w| w.screen()).filter(|_| stays);
            if let Some(s) = now.or_else(|| screen(self.mtm, want.3)) {
                self.quick_place(&s);
            }
        }
        if !self.config.quick.keep_open {
            self.quick_lost_keys();
        }
    }

    /// The pin of the bar.
    pub(super) fn quick_keep_open(&mut self) {
        let mut c = self.config.clone();
        c.quick.keep_open = !c.quick.keep_open;
        self.save_settings(c);
    }

    /// A screen came, went or changed. The window hides with its own.
    fn quick_screens(&mut self) {
        let Some(own) = self.quick.as_ref().map(|q| q.screen) else { return };
        match NSScreen::screens(self.mtm).iter().find(|s| number(s) == own) {
            Some(s) => self.quick_place(&s),
            None => self.quick_hide(true),
        }
    }

    /// Another Space: it may have a menu bar and a Dock where the last one had none. With the same
    /// room the window stays as the mouse left it.
    fn quick_room(&mut self) {
        let shown = self.quick.as_ref().filter(|_| self.window_shown);
        let Some((own, was)) = shown.map(|q| (q.screen, q.free)) else { return };
        let own = NSScreen::screens(self.mtm).iter().find(|s| number(s) == own);
        if let Some(s) = own.filter(|s| room(self.mtm, s) != was) {
            self.quick_place(&s);
        }
    }

    // ---- its size, by the mouse ----

    /// What of the size a press at `at` (points of the window) would change.
    fn quick_grip(&self, at: NSPoint) -> Option<Grip> {
        self.quick.as_ref()?;
        let size = self.window.as_ref()?.frame().size;
        rules::grip(self.config.quick.edge, (size.width, size.height), at.x, at.y)
    }

    fn quick_size_from(&mut self, at: NSPoint, mouse: NSPoint) {
        let (Some(grip), Some(w)) = (self.quick_grip(at), self.window.clone()) else { return };
        let Some(s) = w.screen() else { return };
        let free = room(self.mtm, &s);
        if let Some(q) = self.quick.as_mut() {
            q.sizing = Some((free, rect(w.frame()), grip, mouse));
        }
    }

    fn quick_size_to(&mut self, p: NSPoint) {
        let Some((free, from, grip, at)) = self.quick.as_ref().and_then(|q| q.sizing) else { return };
        let Some(w) = self.window.clone() else { return };
        let r = rules::dragged(free, self.config.quick.edge, from, grip, p.x - at.x, p.y - at.y);
        if rect(w.frame()) != r {
            self.quick_corners(free, r);
            w.setFrame_display(ns_rect(r), true);
        }
    }

    /// Let go: the size goes to the settings, and the window stays as the mouse left it (a percent
    /// is up to 30 points).
    fn quick_size_done(&mut self) {
        let Some((free, from, ..)) = self.quick.as_mut().and_then(|q| q.sizing.take()) else { return };
        let Some(r) = self.window.as_ref().map(|w| rect(w.frame())).filter(|r| *r != from) else { return };
        let mut c = self.config.clone();
        (c.quick.length, c.quick.depth) = rules::percent(free, c.quick.edge, r);
        if let Some(q) = self.quick.as_mut() {
            q.placed = Some(placing(&c.quick));
        }
        self.save_settings(c);
    }
}

/// For the tests: the edge at `at` (points of the window) dragged by `by` and let go. A made-up
/// event does not move the pointer.
#[cfg(feature = "appkit-tests")]
pub fn drag_edge(wid: usize, at: (f64, f64), by: (f64, f64)) {
    with_window(wid, |a| {
        a.quick_size_from(NSPoint::new(at.0, at.1), NSPoint::new(0.0, 0.0));
        a.quick_size_to(NSPoint::new(by.0 / 2.0, by.1 / 2.0));
        a.quick_size_to(NSPoint::new(by.0, by.1));
        a.quick_size_done();
    });
}
