//! Steps of the AppKit tests (`tests/appkit.rs`), run one after another by a timer on
//! the main thread. The timer runs in the common run loop modes, so the steps go on while
//! a modal dialog is open and a step can answer it (`confirm_close` runs one).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSApplication, NSEvent, NSEventModifierFlags, NSEventType,
    NSMenu, NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting, NSWindow,
};
use objc2_core_graphics::{CGEvent, CGScrollEventUnit};
use objc2_foundation::{NSArray, NSData, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer};

use super::app;

pub enum Step {
    Do(String, Box<dyn FnOnce()>),
    Until(String, Box<dyn Fn() -> bool>, Duration),
    Pause(Duration),
}

/// Runs `f` once.
pub fn act(what: &str, f: impl FnOnce() + 'static) -> Step {
    Step::Do(what.into(), Box::new(f))
}

/// Waits up to 10 seconds for `ok`; the test fails if it does not come.
pub fn until(what: &str, ok: impl Fn() -> bool + 'static) -> Step {
    Step::Until(what.into(), Box::new(ok), Duration::from_secs(10))
}

/// Fails at once unless `ok` holds now.
pub fn check(what: &str, ok: impl Fn() -> bool + 'static) -> Step {
    Step::Until(what.into(), Box::new(ok), Duration::ZERO)
}

/// Gives the app time to do what it should not do (a shortcut set to "none").
pub fn pause(ms: u64) -> Step {
    Step::Pause(Duration::from_millis(ms))
}

struct Driver {
    steps: VecDeque<Step>,
    since: Instant,
}

thread_local! {
    static DRIVER: RefCell<Option<Driver>> = const { RefCell::new(None) };
}

fn finish(code: i32) -> ! {
    std::process::exit(code);
}

/// The app in front of the others, as when the user starts it. `activate()` alone is
/// cooperative on macOS 14 and later: the terminal the tests run in does not yield, the window
/// opens behind it (with Stage Manager, in the strip), and a window no one sees draws nothing
/// (NFR-IDLE-3): no chip, no flash.
pub fn come_forward() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
}

fn in_front() -> bool {
    MainThreadMarker::new().is_some_and(|m| NSApplication::sharedApplication(m).isActive())
        && app::seen().first().is_some_and(|w| w.on_screen)
}

/// A window of the app has the keyboard. Without it a menu finds no window to ask: the items of
/// the window in front do not say what they would do now, and choosing one does nothing.
pub fn has_keyboard() -> bool {
    MainThreadMarker::new().is_some_and(|m| NSApplication::sharedApplication(m).keyWindow().is_some())
}

/// Runs the steps after the app starts its run loop and its window is on the screen; the
/// process exits with 0 when all of them pass and with 1 at the first that does not.
pub fn drive(steps: Vec<Step>) {
    // A quit is what some scenarios wait for; it must not end the test process.
    app::hold_quit();
    // A menu that opens tracks the mouse until it closes: the scenarios look at it instead.
    super::overview::hold_menus();
    super::update::at_once();
    let mut all = VecDeque::from([
        act("the app in front", come_forward),
        until("the app in front, its window on the screen (no other window over it)", in_front),
    ]);
    all.extend(steps);
    DRIVER.with(|d| *d.borrow_mut() = Some(Driver { steps: all, since: Instant::now() }));
    // The run that started this scenario went (cut short, killed): this window goes too,
    // rather than staying on screen with its fermad stopped.
    let parent = std::os::unix::process::parent_id();
    let block = block2::RcBlock::new(move |_| {
        if std::os::unix::process::parent_id() != parent {
            eprintln!("FAILED: the run that started this scenario is gone");
            std::process::exit(3);
        }
        tick()
    });
    // SAFETY: the block captures only a number, and the timer is added to the main run loop
    // only, so it is called on the main thread.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.02, true, &block) };
    // SAFETY: a timer and a mode constant of Foundation.
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn tick() {
    // The step leaves the queue before it runs: a step may open a modal dialog, and the
    // ticks inside it go on with the next steps.
    let step = DRIVER.with(|d| {
        let mut d = d.try_borrow_mut().ok()?;
        let d = d.as_mut()?;
        match d.steps.front()? {
            Step::Until(what, ok, limit) => {
                if ok() {
                    d.since = Instant::now();
                    d.steps.pop_front();
                } else if d.since.elapsed() > *limit {
                    fail(&format!("waited {limit:?} for: {what}"));
                }
                None
            }
            Step::Pause(p) => {
                if d.since.elapsed() >= *p {
                    d.since = Instant::now();
                    d.steps.pop_front();
                }
                None
            }
            Step::Do(..) => {
                d.since = Instant::now();
                d.steps.pop_front()
            }
        }
    });
    if let Some(Step::Do(what, f)) = step {
        eprintln!("  step: {what}");
        f();
        d_since_now();
    }
    let done = DRIVER.with(|d| d.try_borrow().is_ok_and(|d| d.as_ref().is_some_and(|d| d.steps.is_empty())));
    if done {
        finish(0);
    }
}

fn d_since_now() {
    DRIVER.with(|d| {
        if let Ok(mut d) = d.try_borrow_mut()
            && let Some(d) = d.as_mut()
        {
            d.since = Instant::now();
        }
    });
}

fn fail(why: &str) -> ! {
    eprintln!("FAILED: {why}");
    for w in app::seen() {
        eprintln!("  {w:?}");
    }
    finish(1);
}

/// A modal dialog is open (NSAlert of a confirmation).
pub fn modal_open() -> bool {
    MainThreadMarker::new().is_some_and(|mtm| NSApplication::sharedApplication(mtm).modalWindow().is_some())
}

/// Answers the sheet on window `wid` (an alert begun as a sheet) with its first button
/// (`true`) or its second; false when there is none.
pub fn answer_sheet(wid: usize, first: bool) -> bool {
    let Some((window, _)) = app::window_point(wid, 0.0, 0.0) else { return false };
    let Some(sheet) = window.attachedSheet() else { return false };
    let code = if first { NSAlertFirstButtonReturn } else { NSAlertSecondButtonReturn };
    window.endSheet_returnCode(&sheet, code);
    true
}

/// FR-WIN-8: a Finder service of the app (`newTabHere` or `newWindowHere`) with `path` on its
/// pasteboard, as macOS calls it; false when the app has no services provider.
pub fn finder_service(message: &str, path: &std::path::Path) -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let app = NSApplication::sharedApplication(mtm);
    let Some(provider) = app.servicesProvider() else { return false };
    let pb = objc2_app_kit::NSPasteboard::pasteboardWithUniqueName();
    pb.clearContents();
    let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: a standard pasteboard type constant.
    let kind = unsafe { objc2_app_kit::NSPasteboardTypeFileURL };
    let Some(text) = url.absoluteString() else { return false };
    pb.setString_forType(&text, kind);
    let none: *mut *mut NSString = std::ptr::null_mut();
    let data: Option<&NSString> = None;
    // SAFETY: the provider's methods take a pasteboard, the user data and an error slot.
    unsafe {
        match message {
            "newWindowHere" => {
                let _: () = objc2::msg_send![&*provider, newWindowHere: &*pb, userData: data, error: none];
            }
            _ => {
                let _: () = objc2::msg_send![&*provider, newTabHere: &*pb, userData: data, error: none];
            }
        }
    }
    // SAFETY: the pasteboard made above is let go: macOS drops its server copy.
    let _: () = unsafe { objc2::msg_send![&*pb, releaseGlobally] };
    true
}

/// Window `wid` in front of the app's other windows.
pub fn order_front(wid: usize) {
    if let Some((window, _)) = app::window_point(wid, 0.0, 0.0) {
        window.orderFront(None);
    }
}

/// FR-WIN-8: a folder dropped on the Dock icon, as macOS tells the app's delegate.
pub fn open_with_ferma(path: &std::path::Path) -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else { return false };
    let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let urls = NSArray::from_retained_slice(&[url]);
    // SAFETY: application:openURLs: of NSApplicationDelegate.
    unsafe {
        let _: () = objc2::msg_send![&*delegate, application: &*app, openURLs: &*urls];
    }
    true
}

/// The file is in the scenario's folder (FERMA_TEST_SAVE_DIR). The save sheet is drawn by another
/// process of the system, and once in a full run it gave the user's Documents instead.
pub fn in_save_dir(file: &str) -> bool {
    let real = |p: &std::path::Path| std::fs::canonicalize(p).ok();
    let folder = std::env::var_os("FERMA_TEST_SAVE_DIR").and_then(|d| real(d.as_ref()));
    folder.is_some() && std::path::Path::new(file).parent().and_then(real) == folder
}

/// Save on the save sheet of window `wid`, with the name it shows; false when there is no save
/// sheet or it does not show the scenario's folder (yet).
pub fn save_sheet(wid: usize) -> bool {
    let Some((window, _)) = app::window_point(wid, 0.0, 0.0) else { return false };
    let Some(sheet) = window.attachedSheet() else { return false };
    let Ok(panel) = sheet.clone().downcast::<objc2_app_kit::NSSavePanel>() else { return false };
    if !panel.URL().and_then(|u| u.path()).is_some_and(|p| in_save_dir(&p.to_string())) {
        return false;
    }
    window.endSheet_returnCode(&sheet, objc2_app_kit::NSModalResponseOK);
    true
}

/// Answers the open modal dialog with its button number `n`, from 0 (a three-button question).
pub fn answer_modal_button(n: isize) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    NSApplication::sharedApplication(mtm).stopModalWithCode(NSAlertFirstButtonReturn + n);
}

/// Answers the open modal dialog with its first button (`true`) or its second.
pub fn answer_modal(first: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let code = if first { NSAlertFirstButtonReturn } else { NSAlertSecondButtonReturn };
    NSApplication::sharedApplication(mtm).stopModalWithCode(code);
}

/// Types `text`: characters reach the window as the input system hands them over
/// (`insertText`), a line break is the Enter key. Made-up presses of letter keys are no
/// good here: AppKit's input system reads the key code by the keyboard layout chosen on
/// this Mac, so with a Russian layout the key of "d" is not "d".
pub fn type_text(text: &str) {
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            super::start::press("enter");
        }
        if !line.is_empty() {
            app::with(|a| a.insert_text(line));
        }
    }
}

/// Turns the run loop where it is called, until `done` or for 5 seconds: from inside the app's
/// borrow, what comes meanwhile finds the windows busy, as under a call of AppKit that does this.
pub fn turn_the_loop(done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() && Instant::now() < end {
        NSRunLoop::currentRunLoop().runUntilDate(&objc2_foundation::NSDate::dateWithTimeIntervalSinceNow(0.02));
    }
}

/// The title of the app's window in front of its others (not whether the app itself is).
pub fn front_title() -> Option<String> {
    let ns = NSApplication::sharedApplication(MainThreadMarker::new()?);
    // The list of AutoFill that macOS keeps for the field with the keyboard, in any program, and
    // now and then shows for a moment: not a window of Ferma.
    let own = |w: &NSWindow| !w.class().name().to_string_lossy().contains("SPRoundedWindow");
    ns.orderedWindows().iter().find(|w| w.isVisible() && own(w)).map(|w| w.title().to_string())
}

/// The items of the menu `title` of the menu bar, separators as "-".
pub fn menu_items(title: &str) -> Vec<String> {
    let Some(menu) = menu(title) else { return Vec::new() };
    menu.itemArray().iter().map(|i| if i.isSeparatorItem() { "-".into() } else { i.title().to_string() }).collect()
}

/// Chooses `item` in the menu `title` of the menu bar: its action goes the way of a click.
pub fn choose_menu(title: &str, item: &str) {
    let menu = menu(title).expect("the menu");
    menu.performActionForItemAtIndex(menu.indexOfItemWithTitle(&NSString::from_str(item)));
}

fn menu(title: &str) -> Option<Retained<NSMenu>> {
    let bar = NSApplication::sharedApplication(MainThreadMarker::new()?).mainMenu()?;
    let menu = bar.itemWithTitle(&NSString::from_str(title))?.submenu()?;
    // As AppKit does before a menu opens: its items are asked what they say now.
    menu.update();
    Some(menu)
}

/// A mouse event at a point of the view of window `wid` in pixels, through the window as
/// AppKit delivers it: the view under the point gets it.
pub fn mouse(wid: usize, x: f32, y: f32, kind: NSEventType, clicks: isize, flags: NSEventModifierFlags) {
    let Some((window, p)) = app::window_point(wid, x, y) else { return };
    let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        p,
        flags,
        0.0,
        window.windowNumber(),
        None,
        0,
        clicks,
        1.0,
    );
    let Some(e) = e else { return };
    if window.isKeyWindow() {
        window.sendEvent(&e);
        return;
    }
    // Another app is in front (see `start::press`): the window is not key, and AppKit takes
    // a click on it as the one that brings the app forward. The event goes to the view as
    // AppKit gives it in the key window.
    let Some(view) = window.contentView() else { return };
    match kind {
        NSEventType::LeftMouseDown => view.mouseDown(&e),
        NSEventType::LeftMouseDragged => view.mouseDragged(&e),
        NSEventType::LeftMouseUp => view.mouseUp(&e),
        NSEventType::MouseMoved => view.mouseMoved(&e),
        _ => window.sendEvent(&e),
    }
}

/// The mouse moves to a point in pixels without a button (hover).
pub fn hover(wid: usize, x: f32, y: f32) {
    mouse(wid, x, y, NSEventType::MouseMoved, 0, NSEventModifierFlags::empty());
}

/// The mouse moves to a point in pixels with Cmd held (FR-IN-11).
pub fn cmd_hover(wid: usize, x: f32, y: f32) {
    mouse(wid, x, y, NSEventType::MouseMoved, 0, NSEventModifierFlags::Command);
}

/// A click with Cmd held at a point in pixels.
pub fn cmd_click(wid: usize, x: f32, y: f32) {
    let cmd = NSEventModifierFlags::Command;
    mouse(wid, x, y, NSEventType::LeftMouseDown, 1, cmd);
    mouse(wid, x, y, NSEventType::LeftMouseUp, 1, cmd);
}

/// Modifier keys pressed or let go over window `wid`: the flagsChanged event AppKit sends.
pub fn modifiers(wid: usize, flags: NSEventModifierFlags) {
    let Some((window, p)) = app::window_point(wid, 0.0, 0.0) else { return };
    let none = NSString::new();
    let e = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::FlagsChanged,
        p,
        flags,
        0.0,
        window.windowNumber(),
        None,
        &none,
        &none,
        false,
        55,
    );
    if let (Some(e), Some(view)) = (e, window.contentView()) {
        view.flagsChanged(&e);
    }
}

/// A click (`clicks` = 2: a double click) at a point in pixels.
pub fn click(wid: usize, x: f32, y: f32, clicks: isize) {
    let none = NSEventModifierFlags::empty();
    mouse(wid, x, y, NSEventType::LeftMouseDown, clicks, none);
    mouse(wid, x, y, NSEventType::LeftMouseUp, clicks, none);
}

/// A press at `from`, a drag to `to` and the release there, in pixels.
pub fn drag(wid: usize, from: (f32, f32), to: (f32, f32)) {
    let none = NSEventModifierFlags::empty();
    mouse(wid, from.0, from.1, NSEventType::LeftMouseDown, 1, none);
    mouse(wid, to.0, to.1, NSEventType::LeftMouseDragged, 1, none);
    mouse(wid, to.0, to.1, NSEventType::LeftMouseUp, 1, none);
}

/// The mouse wheel turned by `lines` (positive: up, to older rows) over window `wid`.
pub fn scroll(wid: usize, lines: i32) {
    let Some(cg) = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, lines, 0, 0) else { return };
    if let Some(e) = NSEvent::eventWithCGEvent(&cg) {
        app::with_window(wid, |a| a.scroll(&e));
    }
}

/// Everything on the general pasteboard: every item with every type, as data.
pub struct SavedPasteboard {
    change: isize,
    items: Vec<Vec<(Retained<NSString>, Retained<NSData>)>>,
}

impl SavedPasteboard {
    pub fn save() -> SavedPasteboard {
        let pb = NSPasteboard::generalPasteboard();
        let items = pb
            .pasteboardItems()
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        item.types()
                            .iter()
                            .filter_map(|t| {
                                let d = item.dataForType(&t)?;
                                Some((t, d))
                            })
                            .collect()
                    })
                    .collect()
            })
            .unwrap_or_default();
        SavedPasteboard { change: pb.changeCount(), items }
    }

    /// Puts the saved items back if anything wrote to the pasteboard since.
    pub fn restore(&self) {
        let pb = NSPasteboard::generalPasteboard();
        if pb.changeCount() == self.change {
            return;
        }
        pb.clearContents();
        let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = self
            .items
            .iter()
            .map(|types| {
                let item = NSPasteboardItem::new();
                for (t, d) in types {
                    item.setData_forType(d, t);
                }
                ProtocolObject::from_retained(item)
            })
            .collect();
        if !items.is_empty() {
            pb.writeObjects(&NSArray::from_retained_slice(&items));
        }
    }
}

/// Text on the general pasteboard.
pub fn clipboard() -> Option<String> {
    // SAFETY: a standard pasteboard type constant.
    NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string())
}

pub fn set_clipboard(text: &str) {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    // SAFETY: a standard pasteboard type constant.
    pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

thread_local! {
    static OTHER: std::cell::RefCell<Option<objc2::rc::Retained<objc2_app_kit::NSWindow>>> =
        const { std::cell::RefCell::new(None) };
}

/// Another window of the app takes the keyboard (a window of Ferma is then in the back), as
/// a click on it would; `close_other_window` takes it away.
pub fn other_window_key() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // The app in front first: with another app in front no window of this one is key, and a
    // click on it only brings the app forward (what the step is about needs the app active).
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    let rect = objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(50.0, 50.0),
        objc2_foundation::NSSize::new(200.0, 100.0),
    );
    // SAFETY: the standard initializer; the window is kept in OTHER, not released on close.
    let w = unsafe {
        let w = objc2_app_kit::NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc::<objc2_app_kit::NSWindow>(),
            rect,
            objc2_app_kit::NSWindowStyleMask::Titled,
            objc2_app_kit::NSBackingStoreType::Buffered,
            false,
        );
        w.setReleasedWhenClosed(false);
        w
    };
    w.makeKeyAndOrderFront(None);
    OTHER.with(|o| *o.borrow_mut() = Some(w));
}

/// A window over all of window `wid`: macOS says it is not seen any more, while it keeps the
/// keyboard (a borderless window never takes it); `close_other_window` takes it away.
pub fn cover(wid: usize) {
    let Some((window, _)) = app::window_point(wid, 0.0, 0.0) else { return };
    let mut rect = window.frame();
    rect.origin.x -= 20.0;
    rect.origin.y -= 20.0;
    rect.size.width += 40.0;
    rect.size.height += 40.0;
    cover_rect(rect);
}

/// A window over the whole screen of window `wid`, as a full-screen app has.
pub fn cover_screen(wid: usize) {
    if let Some(screen) = app::window_point(wid, 0.0, 0.0).and_then(|(w, _)| w.screen()) {
        cover_rect(screen.frame());
    }
}

/// The other window is on the screen, and over the whole of it.
pub fn screen_covered() -> bool {
    OTHER.with_borrow(|w| {
        w.as_ref().is_some_and(|w| {
            w.occlusionState().contains(objc2_app_kit::NSWindowOcclusionState::Visible)
                && w.screen().is_some_and(|s| s.frame() == w.frame())
        })
    })
}

fn cover_rect(rect: objc2_foundation::NSRect) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: the standard initializer; the window is kept in OTHER, not released on close.
    let w = unsafe {
        let w = objc2_app_kit::NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc::<objc2_app_kit::NSWindow>(),
            rect,
            objc2_app_kit::NSWindowStyleMask::Borderless,
            objc2_app_kit::NSBackingStoreType::Buffered,
            false,
        );
        w.setReleasedWhenClosed(false);
        w
    };
    // At its full size at once: macOS grows a new window for a moment.
    w.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::None);
    w.orderFront(None);
    OTHER.with(|o| *o.borrow_mut() = Some(w));
}

pub fn close_other_window() {
    if let Some(w) = OTHER.with(|o| o.borrow_mut().take()) {
        w.close();
    }
}

/// A click at a point in pixels of window `wid` delivered as AppKit delivers a real one, by
/// the application (`NSApp.sendEvent`): a window that is not key becomes key first and asks
/// `acceptsFirstMouse`.
pub fn app_click(wid: usize, x: f32, y: f32) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some((window, p)) = app::window_point(wid, x, y) else { return };
    for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
        let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            p,
            NSEventModifierFlags::empty(),
            0.0,
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        );
        if let Some(e) = e {
            NSApplication::sharedApplication(mtm).sendEvent(&e);
        }
    }
}

/// The bundle id of the app in front (FR-WIN-11: the quick terminal leaves it there).
pub fn front_app() -> String {
    let app = objc2_app_kit::NSWorkspace::sharedWorkspace().frontmostApplication();
    app.and_then(|a| a.bundleIdentifier()).map(|b| b.to_string()).unwrap_or_default()
}

/// The Finder comes to the front, as a click on its Dock icon would have it; this app gives way.
pub fn finder_front() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let id = NSString::from_str("com.apple.finder");
    let running = objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    let Some(finder) = running.iter().next() else { return };
    NSApplication::sharedApplication(mtm).yieldActivationToApplication(&finder);
    let me = objc2_app_kit::NSRunningApplication::currentApplication();
    finder.activateFromApplication_options(&me, objc2_app_kit::NSApplicationActivationOptions::empty());
}

/// The code and the modifiers of a key pressed in the settings window, where its field waits for a
/// shortcut (FR-WIN-11): through the window, as AppKit gives it.
pub fn press_in_settings(code: u16, chars: &str, flags: NSEventModifierFlags) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let Some(window) = app.windows().iter().find(|w| w.isVisible() && w.title().to_string() == "Settings") else {
        return;
    };
    let chars = NSString::from_str(chars);
    let e = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        objc2_foundation::NSPoint::new(0.0, 0.0),
        flags,
        0.0,
        window.windowNumber(),
        None,
        &chars,
        &chars,
        false,
        code,
    );
    if let Some(e) = e
        && !window.performKeyEquivalent(&e)
        && let Some(r) = window.firstResponder()
    {
        r.keyDown(&e);
    }
}

/// Ferma comes to the front as macOS tells it: the notification its app delegate hears
/// (the settings file read again, the hourly check of updates).
pub fn become_active() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: AppKit's notification name constant, posted on the main thread with the app.
    unsafe {
        objc2_foundation::NSNotificationCenter::defaultCenter()
            .postNotificationName_object(objc2_app_kit::NSApplicationDidBecomeActiveNotification, Some(&app));
    }
}
