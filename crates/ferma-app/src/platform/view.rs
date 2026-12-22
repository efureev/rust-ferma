//! Objective-C classes (method names follow Objective-C selectors): the terminal view, the window delegate and the
//! application delegate. They only forward to [`super::app`].
#![allow(non_snake_case)]

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSApplicationDelegate, NSApplicationTerminateReply, NSDragOperation, NSDraggingDestination,
    NSDraggingInfo, NSEvent, NSMenu, NSResponder, NSTextInputClient, NSView, NSWindowDelegate,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRange,
    NSRect, NSString, NSUInteger, NSURL,
};

use super::app::{self, KeyOutcome};

fn text_of(obj: &AnyObject) -> String {
    if let Some(s) = obj.downcast_ref::<NSString>() {
        return s.to_string();
    }
    if let Some(a) = obj.downcast_ref::<NSAttributedString>() {
        return a.string().to_string();
    }
    String::new()
}

define_class!(
    // SAFETY: NSView has no subclassing requirements; FermaView does not implement Drop.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaView"]
    #[ivars = usize]
    pub struct FermaView;

    impl FermaView {
        /// ADR-0020: a click on the tab bar of a window in the back acts at once (and a drag of
        /// its empty part moves it), as on a title bar; elsewhere the first click only brings
        /// the window forward.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, event: Option<&NSEvent>) -> bool {
            // AppKit asks this as a window that was not key is clicked, after making it key:
            // the press that follows is told so (no close button was seen on a tab in the back).
            event.is_some_and(|e| {
                app::with_window(*self.ivars(), |a| {
                    let on = a.in_bar(e);
                    a.first_click = on;
                    on
                })
                .unwrap_or(false)
            })
        }

        /// ADR-0020: the content is under the title bar's place: a drag on the view never moves
        /// the window by itself (a tab is dragged to reorder); the empty bar moves it on purpose
        /// (`performWindowDragWithEvent`).
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        /// The pointer left the view: the bar's hover goes.
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.mouse_left());
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// [keys] shortcuts come before the menu (FR-CFG-5); otherwise the menu gets the key.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            let key_window = self.window().is_some_and(|w| w.isKeyWindow());
            key_window && app::with_window(*self.ivars(), |a| a.key_binding(event)).unwrap_or(false)
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if app::with_window(*self.ivars(), |a| a.key_down(event)) == Some(KeyOutcome::Interpret) {
                let events = NSArray::from_retained_slice(&[event.retain()]);
                self.interpretKeyEvents(&events);
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.mouse(event, app::MouseKind::Down));
            // ADR-0020: a press on the empty tab bar drags the window, as a title bar does; the
            // drag tracks the mouse, so it runs here, outside the app's borrow.
            if app::with_window(*self.ivars(), |a| std::mem::take(&mut a.drag_window)).unwrap_or(false)
                && let Some(w) = self.window()
            {
                w.performWindowDragWithEvent(event);
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.mouse(event, app::MouseKind::Drag));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.mouse(event, app::MouseKind::Up));
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.mouse(event, app::MouseKind::RightDown));
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.mouse(event, app::MouseKind::RightUp));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.mouse(event, app::MouseKind::Move));
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.modifiers_changed(event));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            app::with_window(*self.ivars(), |a| a.scroll(event));
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn viewDidChangeEffectiveAppearance(&self) {
            // FR-CFG-4: light and dark follow the system when theme = "system".
            app::later_window(*self.ivars(), |a| a.appearance_changed());
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            app::later_window(*self.ivars(), |a| a.backing_changed());
        }

        // ---- menu actions (first responder) ----

        #[unsafe(method(copy:))]
        fn copy(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.copy());
        }

        #[unsafe(method(paste:))]
        fn paste(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.paste());
        }

        #[unsafe(method(selectAll:))]
        fn select_all(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.select_all());
        }

        #[unsafe(method(newTab:))]
        fn new_tab(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.new_tab());
        }

        /// FR-HIS-8: Edit → Copy Last Command Output.
        #[unsafe(method(copyLastOutput:))]
        fn copy_last_output(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.perform(ferma_config::KeyAction::CopyLastOutput));
        }

        /// FR-TAB-3: Shell → Reopen Closed Tab.
        #[unsafe(method(reopenClosedTab:))]
        fn reopen_closed_tab(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.perform(ferma_config::KeyAction::ReopenClosedTab));
        }

        /// FR-TAB-15: Shell → Pin Tab (Unpin Tab).
        #[unsafe(method(pinTab:))]
        fn pin_tab(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.perform(ferma_config::KeyAction::PinTab));
        }

        /// The menu bar asks before it opens: the item says what it would do to the tab in front.
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &objc2_app_kit::NSMenuItem) -> bool {
            // FR-WIN-11: a question on the quick terminal has the keyboard, and AppKit goes on to the
            // main window for the item's target: Cmd+W would close a tab there.
            let elsewhere = !self.window().is_some_and(|w| w.isKeyWindow()) && app::quick::has_keys(self.mtm());
            if item.action() == Some(objc2::sel!(pinTab:)) {
                let pinned = app::with_window(*self.ivars(), |a| a.front_is_pinned()).unwrap_or(false);
                item.setTitle(&NSString::from_str(if pinned { "Unpin Tab" } else { "Pin Tab" }));
            }
            !elsewhere
        }

        #[unsafe(method(closeTab:))]
        fn close_tab(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.close_tab(false));
        }

        #[unsafe(method(clearScrollback:))]
        fn clear_scrollback(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.clear_history());
        }

        #[unsafe(method(biggerFont:))]
        fn bigger_font(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.font_step(1.0));
        }

        #[unsafe(method(smallerFont:))]
        fn smaller_font(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.font_step(-1.0));
        }

        #[unsafe(method(resetFont:))]
        fn reset_font(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.font_step(0.0));
        }

        #[unsafe(method(nextTab:))]
        fn next_tab(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.cycle_tab(1));
        }

        #[unsafe(method(previousTab:))]
        fn previous_tab(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.cycle_tab(-1));
        }

        #[unsafe(method(moveTabToNewWindow:))]
        fn move_tab_to_new_window(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.move_tab_to_new_window());
        }

        #[unsafe(method(findInHistory:))]
        fn find_in_history(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.find_open());
        }

        #[unsafe(method(findNext:))]
        fn find_next(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.find_step(true));
        }

        #[unsafe(method(findPrevious:))]
        fn find_previous(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.find_step(false));
        }

        /// FR-WIN-6: the session line's menu.
        #[unsafe(method(copySessionPath:))]
        fn copy_session_path(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.copy_line_folder());
        }

        #[unsafe(method(showSessionFolder:))]
        fn show_session_folder(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.show_line_folder());
        }

        /// FR-WIN-7: Window → Commands… (Cmd+/) and Go to Tab… (Cmd+P).
        #[unsafe(method(commandPalette:))]
        fn command_palette(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.palette_toggle(crate::palette::Mode::Commands));
        }

        #[unsafe(method(quickOpen:))]
        fn quick_open(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.palette_toggle(crate::palette::Mode::Tabs));
        }

        #[unsafe(method(nextWaiting:))]
        fn next_waiting(&self, _sender: Option<&AnyObject>) {
            app::with_window(*self.ivars(), |a| a.next_waiting());
        }

        #[unsafe(method(selectTabByTag:))]
        fn select_tab_by_tag(&self, sender: Option<&AnyObject>) {
            let tag: isize = match sender {
                // SAFETY: menu items respond to -tag.
                Some(s) => unsafe { msg_send![s, tag] },
                None => 0,
            };
            app::with_window(*self.ivars(), |a| a.select_tab_number(tag as usize));
        }
    }

    // SAFETY: NSObject already conforms to NSObjectProtocol; nothing is overridden.
    unsafe impl NSObjectProtocol for FermaView {}

    // IME and dead keys (FR-IN-3).
    // SAFETY: every method below has the selector and argument types of the
    // NSTextInputClient protocol; they run on the main thread only.
    unsafe impl NSTextInputClient for FermaView {
        #[unsafe(method(insertText:replacementRange:))]
        unsafe fn insertText_replacementRange(&self, string: &AnyObject, _range: NSRange) {
            let text = text_of(string);
            app::with_window(*self.ivars(), |a| a.insert_text(&text));
        }

        #[unsafe(method(doCommandBySelector:))]
        unsafe fn doCommandBySelector(&self, selector: Sel) {
            let name = selector.name().to_string_lossy().into_owned();
            app::with_window(*self.ivars(), |a| a.command(&name));
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        unsafe fn setMarkedText_selectedRange_replacementRange(&self, string: &AnyObject, _sel: NSRange, _rep: NSRange) {
            let text = text_of(string);
            app::with_window(*self.ivars(), |a| a.set_marked(text));
        }

        #[unsafe(method(unmarkText))]
        fn unmarkText(&self) {
            app::with_window(*self.ivars(), |a| a.commit_marked());
        }

        #[unsafe(method(selectedRange))]
        fn selectedRange(&self) -> NSRange {
            NSRange::new(objc2_foundation::NSNotFound as usize, 0)
        }

        #[unsafe(method(markedRange))]
        fn markedRange(&self) -> NSRange {
            let n = app::with_window(*self.ivars(), |a| a.marked_len()).unwrap_or(0);
            if n == 0 { NSRange::new(objc2_foundation::NSNotFound as usize, 0) } else { NSRange::new(0, n) }
        }

        #[unsafe(method(hasMarkedText))]
        fn hasMarkedText(&self) -> bool {
            app::with_window(*self.ivars(), |a| a.marked_len() > 0).unwrap_or(false)
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        unsafe fn attributedSubstringForProposedRange_actualRange(
            &self,
            _range: NSRange,
            _actual: *mut NSRange,
        ) -> Option<Retained<NSAttributedString>> {
            None
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn validAttributesForMarkedText(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        unsafe fn firstRectForCharacterRange_actualRange(&self, _range: NSRange, _actual: *mut NSRange) -> NSRect {
            let local = app::with_window(*self.ivars(), |a| a.cursor_rect_points()).unwrap_or_default();
            let in_window = self.convertRect_toView(local, None);
            match self.window() {
                Some(w) => w.convertRectToScreen(in_window),
                None => in_window,
            }
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn characterIndexForPoint(&self, _point: NSPoint) -> NSUInteger {
            objc2_foundation::NSNotFound as usize
        }
    }

    // Dropped files paste their paths (FR-IN-7).
    // SAFETY: the methods below have the selectors and argument types of the
    // protocol; they run on the main thread only.
    unsafe impl NSDraggingDestination for FermaView {
        #[unsafe(method(draggingEntered:))]
        fn draggingEntered(&self, _sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(performDragOperation:))]
        fn performDragOperation(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            drop_files(*self.ivars(), sender)
        }
    }
);

fn drop_files(wid: usize, sender: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
    let pb = sender.draggingPasteboard();
    let classes = NSArray::from_slice(&[NSURL::class()]);
    // SAFETY: NSURL is a class the pasteboard can read; no options.
    let Some(items) = (unsafe { pb.readObjectsForClasses_options(&classes, None) }) else { return false };
    let paths: Vec<String> = items
        .iter()
        .filter_map(|o| o.downcast::<NSURL>().ok())
        .filter_map(|u| u.path().map(|p| p.to_string()))
        .collect();
    app::with_window(wid, |a| a.drop_paths(&paths));
    true
}

impl FermaView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, wid: usize) -> Retained<FermaView> {
        let this = Self::alloc(mtm).set_ivars(wid);
        // SAFETY: NSView's designated initializer.
        let view: Retained<FermaView> = unsafe { msg_send![super(this), initWithFrame: frame] };
        // ADR-0020: the view hears the pointer leave it (the bar is the window's top edge now).
        let options = objc2_app_kit::NSTrackingAreaOptions::MouseEnteredAndExited
            | objc2_app_kit::NSTrackingAreaOptions::ActiveAlways
            | objc2_app_kit::NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the view owns the area and outlives it; InVisibleRect keeps it the view's size.
        let area = unsafe {
            objc2_app_kit::NSTrackingArea::initWithRect_options_owner_userInfo(
                <objc2_app_kit::NSTrackingArea as objc2::AllocAnyThread>::alloc(),
                NSRect::ZERO,
                options,
                Some(&view),
                None,
            )
        };
        view.addTrackingArea(&area);
        view
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaWindowDelegate"]
    #[ivars = usize]
    pub struct WindowDelegate;

    // SAFETY: NSObject already conforms to NSObjectProtocol; nothing is overridden.
    unsafe impl NSObjectProtocol for WindowDelegate {}

    // SAFETY: the methods below have the selectors and argument types of the
    // protocol; they run on the main thread only.
    unsafe impl NSWindowDelegate for WindowDelegate {
        #[unsafe(method(windowDidResize:))]
        fn windowDidResize(&self, _n: &NSNotification) {
            // AppKit tells of a resize only, also when the window's corner moved with it.
            app::later_window(*self.ivars(), |a| {
                a.resized();
                a.frame_changed();
            });
        }

        /// ADR-0020: in full screen the tab bar starts at the edge (AppKit keeps the window
        /// buttons in a bar of its own there); out of it, they are put back in the tab bar.
        #[unsafe(method(windowDidMove:))]
        fn windowDidMove(&self, _n: &NSNotification) {
            app::with_window(*self.ivars(), |a| a.frame_changed());
        }

        #[unsafe(method(windowDidEnterFullScreen:))]
        fn windowDidEnterFullScreen(&self, _n: &NSNotification) {
            app::later_window(*self.ivars(), |a| a.resized());
        }

        #[unsafe(method(windowDidExitFullScreen:))]
        fn windowDidExitFullScreen(&self, _n: &NSNotification) {
            app::later_window(*self.ivars(), |a| a.resized());
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn windowDidBecomeKey(&self, _n: &NSNotification) {
            app::later_window(*self.ivars(), |a| a.focus_changed(true));
        }

        #[unsafe(method(windowDidResignKey:))]
        fn windowDidResignKey(&self, _n: &NSNotification) {
            app::later_window(*self.ivars(), |a| a.focus_changed(false));
        }

        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn windowDidChangeOcclusionState(&self, _n: &NSNotification) {
            app::later_window(*self.ivars(), |a| a.occlusion_changed());
        }

        #[unsafe(method(windowDidChangeBackingProperties:))]
        fn windowDidChangeBackingProperties(&self, _n: &NSNotification) {
            app::later_window(*self.ivars(), |a| a.backing_changed());
        }

        #[unsafe(method(windowShouldClose:))]
        fn windowShouldClose(&self, _sender: &objc2_app_kit::NSWindow) -> bool {
            // FR-WIN-3: fermad ends the window's tabs, or the window asks first when one has work.
            app::request_close(*self.ivars());
            false
        }
    }
);

impl WindowDelegate {
    pub fn new(mtm: MainThreadMarker, wid: usize) -> Retained<WindowDelegate> {
        let this = Self::alloc(mtm).set_ivars(wid);
        // SAFETY: NSObject's initializer.
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaAppDelegate"]
    pub struct AppDelegate;

    // SAFETY: NSObject already conforms to NSObjectProtocol; nothing is overridden.
    unsafe impl NSObjectProtocol for AppDelegate {}

    // SAFETY: the methods below have the selectors and argument types of the
    // protocol; they run on the main thread only.
    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn applicationShouldTerminateAfterLastWindowClosed(&self, _app: &NSApplication) -> bool {
            false
        }

        /// Cmd+Q and the Dock's Quit ask fermad first (FR-WIN-3): with nothing running every
        /// session ends and the app quits; with work the window asks. A logout, restart or
        /// shut down is never held up.
        #[unsafe(method(applicationShouldTerminate:))]
        fn applicationShouldTerminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            if (app::quitting() || system_quit() || !app::ask_quit()) && app::may_terminate() {
                NSApplicationTerminateReply::TerminateNow
            } else {
                NSApplicationTerminateReply::TerminateCancel
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn applicationShouldHandleReopen_hasVisibleWindows(&self, _app: &NSApplication, visible: bool) -> bool {
            app::reopen(visible);
            true
        }

        /// FR-WIN-8: a folder dropped on the Dock icon, or opened with Open With → Ferma.
        #[unsafe(method(application:openURLs:))]
        fn application_openURLs(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            if let Some((path, folder)) = urls.iter().find_map(|u| file_of(&u)) {
                app::from_finder(path, folder, false);
            }
        }

        /// FR-AG-9: the Dock menu lists what works or waits, in every window.
        #[unsafe(method_id(applicationDockMenu:))]
        fn applicationDockMenu(&self, _app: &NSApplication) -> Option<Retained<NSMenu>> {
            super::overview::dock_menu()
        }

        /// FR-WIN-11: a screen came, went or changed its size.
        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn applicationDidChangeScreenParameters(&self, _n: &NSNotification) {
            app::quick::moved(true);
        }

        #[unsafe(method(applicationDidBecomeActive:))]
        fn applicationDidBecomeActive(&self, _n: &NSNotification) {
            // FR-CFG-3: the settings file may have been edited while Ferma was in the background.
            app::later_all(|a| a.check_settings_file());
            // FR-UPD-1: a check when the last one is a day old; no timer while idle. On the next
            // turn of the loop, after the file is read again: when the app was busy as Ferma came
            // to the front, both wait for it and the check is not lost (it asked the busy app
            // whether updates are on, heard no, and gave up).
            dispatch2::DispatchQueue::main().exec_async(super::update::check_if_due);
        }
    }

    impl AppDelegate {
        /// Shell → New Window (Cmd+N, FR-WIN-4).
        #[unsafe(method(newWindow:))]
        fn newWindow(&self, _sender: Option<&AnyObject>) {
            app::open_new_window(0);
        }

        /// Window → Quick Terminal (FR-WIN-11).
        #[unsafe(method(quickTerminal:))]
        fn quickTerminal(&self, _sender: Option<&AnyObject>) {
            app::quick::toggle();
        }

        /// Ferma → Hide Ferma (Cmd+H): in the quick terminal it hides that alone, for Ferma is not
        /// the app in front there (FR-WIN-11).
        #[unsafe(method(hideFerma:))]
        fn hideFerma(&self, sender: Option<&AnyObject>) {
            let mtm = self.mtm();
            if app::quick::has_keys(mtm) {
                app::quick::toggle();
            } else {
                NSApplication::sharedApplication(mtm).hide(sender);
            }
        }

        /// Window → Merge All Windows (FR-WIN-4).
        #[unsafe(method(mergeAllWindows:))]
        fn mergeAllWindows(&self, _sender: Option<&AnyObject>) {
            app::merge_all();
        }

        /// Ferma → About Ferma (FR-WIN-5).
        #[unsafe(method(showAbout:))]
        fn showAbout(&self, _sender: Option<&AnyObject>) {
            super::about::show(self.mtm());
        }

        /// Ferma → Check for Updates… (FR-UPD-2).
        #[unsafe(method(checkForUpdates:))]
        fn checkForUpdates(&self, _sender: Option<&AnyObject>) {
            super::update::check_now();
        }

        /// Ferma → Settings… (Cmd+,) from any window.
        #[unsafe(method(showSettings:))]
        fn showSettings(&self, _sender: Option<&AnyObject>) {
            // One settings window: Cmd+, in any window shows the one that is open.
            app::later_settings(|a| a.show_settings(None));
        }
    }
);

impl AppDelegate {
    pub fn new(mtm: MainThreadMarker) -> Retained<AppDelegate> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// The quit comes from a logout, restart or shut down: its Apple event names a reason
/// (`kAEQuitReason`), which Cmd+Q and the Dock's Quit do not.
fn system_quit() -> bool {
    const QUIT_REASON: u32 = u32::from_be_bytes(*b"why?");
    let Some(event) = objc2_foundation::NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
        return false;
    };
    // SAFETY: both selectors take a FourCharCode (AEKeyword, u32) and return a descriptor
    // or nil; the binding for them needs a framework crate this app does not use otherwise.
    let (attribute, param): (Option<Retained<NSObject>>, Option<Retained<NSObject>>) = unsafe {
        (
            msg_send![&*event, attributeDescriptorForKeyword: QUIT_REASON],
            msg_send![&*event, paramDescriptorForKeyword: QUIT_REASON],
        )
    };
    attribute.is_some() || param.is_some()
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaServices"]
    pub struct Services;

    // SAFETY: NSObject already conforms to NSObjectProtocol; nothing is overridden.
    unsafe impl NSObjectProtocol for Services {}

    // SAFETY: the selectors and argument types are those of a services provider
    // (`message:userData:error:`, Info.plist NSServices); they run on the main thread.
    impl Services {
        /// FR-WIN-8: Finder → New Ferma Tab Here.
        #[unsafe(method(newTabHere:userData:error:))]
        fn newTabHere(&self, pboard: &objc2_app_kit::NSPasteboard, _data: Option<&NSString>, _error: *mut *mut NSString) {
            if let Some((path, folder)) = first_file(pboard) {
                app::from_finder(path, folder, false);
            }
        }

        /// FR-WIN-8: Finder → New Ferma Window Here.
        #[unsafe(method(newWindowHere:userData:error:))]
        fn newWindowHere(&self, pboard: &objc2_app_kit::NSPasteboard, _data: Option<&NSString>, _error: *mut *mut NSString) {
            if let Some((path, folder)) = first_file(pboard) {
                app::from_finder(path, folder, true);
            }
        }
    }
);

impl Services {
    pub fn new(mtm: MainThreadMarker) -> Retained<Services> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// The first file of a services pasteboard (Finder sends file URLs), with whether its URL
/// names a folder.
fn first_file(pboard: &objc2_app_kit::NSPasteboard) -> Option<(std::path::PathBuf, bool)> {
    let items = pboard.pasteboardItems()?;
    // SAFETY: a standard pasteboard type constant.
    let kind = unsafe { objc2_app_kit::NSPasteboardTypeFileURL };
    let url = items.iter().find_map(|i| i.stringForType(kind))?;
    let url = NSURL::URLWithString(&url)?;
    file_of(&url)
}

/// A file URL's path and whether it names a folder (ends in "/"); None for any other URL.
fn file_of(url: &NSURL) -> Option<(std::path::PathBuf, bool)> {
    if !url.isFileURL() {
        return None;
    }
    let path = url.path()?;
    Some((std::path::PathBuf::from(path.to_string()), url.hasDirectoryPath()))
}
