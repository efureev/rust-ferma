//! What goes on beyond the window in front (FR-TAB-13, FR-AG-9): the menu of the chip at the
//! right end of the tab bar (sessions of hidden windows), the Dock menu and the menu bar
//! item (sessions working or waiting for input in any window). Menus are built when they
//! open; the menu bar item changes only with the counts. Method names follow Objective-C
//! selectors.
#![allow(non_snake_case)]

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use ferma_proto::Status;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSColor, NSForegroundColorAttributeName, NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::{NSAttributedString, NSMutableAttributedString, NSObject, NSObjectProtocol, NSRange, NSString};

use super::app;

/// A session as a menu shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub session: u32,
    pub title: String,
    pub cwd: String,
    pub status: Status,
    /// The session's shell: the list of tabs tells what its processes use (FR-TAB-12).
    pub pid: i32,
    /// Its window is hidden (kept in the background).
    pub hidden: bool,
    /// FR-TAB-19: it is in the quick terminal, on the screen or not.
    pub quick: bool,
    /// FR-TAB-15, FR-SES-12.
    pub pinned: bool,
    pub asleep: bool,
    /// FR-AG-1, FR-AG-12: what its agent asks, otherwise what it is doing: its line.
    pub line: String,
    /// The rest is for the list of tabs (`palette::TabItem` has the same).
    pub mark: (&'static str, ferma_render::Rgba),
    pub agent: Option<ferma_proto::Agent>,
    pub model: String,
    pub context: Option<u8>,
    pub now: crate::tabbar::Now,
    pub branch: String,
    /// The tab in front of its window.
    pub front: bool,
}

impl Item {
    /// Its status in a word, and that it is pinned.
    pub(crate) fn word(&self) -> &'static str {
        if self.asleep { "asleep" } else { status_word(self.status) }
    }

    /// The folder and the status, as the menus of tabs show them.
    fn detail(&self) -> String {
        let pinned = if self.pinned { " · pinned" } else { "" };
        if !self.line.is_empty() && !self.asleep {
            return format!("{} · {}{pinned}", self.line, folder(&self.cwd));
        }
        format!("{} · {}{pinned}", folder(&self.cwd), self.word())
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaOverviewTarget"]
    struct Target;

    // SAFETY: NSObject already conforms to NSObjectProtocol; nothing is overridden.
    unsafe impl NSObjectProtocol for Target {}

    // SAFETY: menuNeedsUpdate: has the selector and argument types of the protocol and
    // runs on the main thread.
    unsafe impl NSMenuDelegate for Target {
        /// The menu bar item's menu, built as it opens.
        #[unsafe(method(menuNeedsUpdate:))]
        fn menuNeedsUpdate(&self, menu: &NSMenu) {
            fill_live(menu, self.mtm(), true);
        }
    }

    impl Target {
        /// A background session goes into the window whose chip was clicked.
        #[unsafe(method(openHere:))]
        fn openHere(&self, sender: Option<&NSMenuItem>) {
            if let Some(s) = sender {
                app::open_here(MENU_WID.with(Cell::get), s.tag() as u32);
            }
        }

        /// FR-TAB-10: the sessions button: a session of a hidden window comes into the window
        /// of the button; another is shown where it is (as Go to Tab…).
        #[unsafe(method(bringSession:))]
        fn bringSession(&self, sender: Option<&NSMenuItem>) {
            if let Some(s) = sender {
                app::bring_or_focus(MENU_WID.with(Cell::get), s.tag() as u32);
            }
        }

        /// Shows the session wherever it is.
        #[unsafe(method(focusSession:))]
        fn focusSession(&self, sender: Option<&NSMenuItem>) {
            if let Some(s) = sender {
                app::focus_anywhere(s.tag() as u32);
            }
        }

        /// The hidden windows come back with their tabs.
        #[unsafe(method(showBackground:))]
        fn showBackground(&self, _sender: Option<&AnyObject>) {
            app::show_background();
        }

        /// FR-WIN-7: the first item of the menu beside "+".
        #[unsafe(method(commandsHere:))]
        fn commandsHere(&self, _sender: Option<&AnyObject>) {
            app::later_window(MENU_WID.with(Cell::get), |a| a.palette_toggle(crate::palette::Mode::Commands));
        }

        /// ADR-0020: the menu beside "+".
        #[unsafe(method(newTabHere:))]
        fn newTabHere(&self, _sender: Option<&AnyObject>) {
            app::new_tab_in(MENU_WID.with(Cell::get));
        }

        #[unsafe(method(newWindowHere:))]
        fn newWindowHere(&self, _sender: Option<&AnyObject>) {
            app::open_new_window(0);
        }

        /// FR-TAB-16: an item of a tab's own menu.
        #[unsafe(method(tabItem:))]
        fn tabItem(&self, sender: Option<&NSMenuItem>) {
            let act = sender.and_then(|s| crate::state::TabAct::ALL.get(s.tag() as usize).copied());
            if let Some(act) = act {
                app::tab_act(MENU_WID.with(Cell::get), MENU_TAB.with(Cell::get), act);
            }
        }

        /// FR-IN-13: an item of the menu of the terminal's text.
        #[unsafe(method(textItem:))]
        fn textItem(&self, sender: Option<&NSMenuItem>) {
            let act = sender.and_then(|s| crate::state::TextAct::ALL.get(s.tag() as usize).copied());
            if let Some(act) = act {
                app::with_window(MENU_WID.with(Cell::get), |a| a.text_act(act));
            }
        }

        /// From the menu bar: Ferma in front, with a window.
        #[unsafe(method(showFerma:))]
        fn showFerma(&self, _sender: Option<&AnyObject>) {
            app::show_ferma();
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker) -> Retained<Target> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's initializer.
        unsafe { msg_send![super(this), init] }
    }
}

thread_local! {
    static TARGET: RefCell<Option<Retained<Target>>> = const { RefCell::new(None) };
    /// The window whose chip opened the menu: where Open Here puts the session.
    static MENU_WID: Cell<usize> = const { Cell::new(0) };
    /// FR-TAB-16: the tab whose menu is open.
    static MENU_TAB: Cell<u32> = const { Cell::new(0) };
    static STATUS: RefCell<Option<Retained<NSStatusItem>>> = const { RefCell::new(None) };
    static STATUS_TITLE: RefCell<String> = const { RefCell::new(String::new()) };
    static LAST_MENU: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// For the tests: the menu itself, to choose an item as a click does, and whether the
    /// chip's menu had a place to open.
    static LAST_MENU_OBJ: RefCell<Option<Retained<NSMenu>>> = const { RefCell::new(None) };
    static LAST_ANCHOR: Cell<bool> = const { Cell::new(false) };
}

/// The AppKit tests look at a menu instead of having it track the mouse.
static HOLD_MENUS: AtomicBool = AtomicBool::new(false);

pub fn hold_menus() {
    HOLD_MENUS.store(true, Ordering::Relaxed);
}

/// For the tests: the titles of the last menu that would have opened.
pub fn last_menu() -> Vec<String> {
    LAST_MENU.with(|m| m.borrow().clone())
}

/// For the tests: no menu has opened yet (a check that the next one does).
pub fn forget_menu() {
    LAST_MENU.with(|m| m.borrow_mut().clear());
    LAST_MENU_OBJ.with(|m| *m.borrow_mut() = None);
}

/// For the tests: the item `index` of the last menu is chosen, as a click does.
pub fn choose(index: isize) {
    if let Some(m) = LAST_MENU_OBJ.with(|m| m.borrow().clone()) {
        m.performActionForItemAtIndex(index);
    }
}

/// For the tests: the session of each item of the last menu (0 for others).
pub fn last_sessions() -> Vec<u32> {
    LAST_MENU_OBJ
        .with(|m| m.borrow().as_ref().map_or_else(Vec::new, |m| m.itemArray().iter().map(|i| i.tag() as u32).collect()))
}

/// For the tests: the chip's last menu had a place to open under the chip.
pub fn last_anchor() -> bool {
    LAST_ANCHOR.with(Cell::get)
}

/// The tests look at menus instead of having them track the mouse (`hold_menus`).
pub(crate) fn holding() -> bool {
    HOLD_MENUS.load(Ordering::Relaxed)
}

pub(crate) fn hold(menu: &NSMenu) {
    LAST_MENU.with(|m| *m.borrow_mut() = titles(menu));
    LAST_MENU_OBJ.with(|m| *m.borrow_mut() = Some(menu.retain()));
}

/// For the tests: the title of the menu bar item, None when it is not there.
pub fn status_title() -> Option<String> {
    STATUS.with(|s| s.borrow().is_some()).then(|| STATUS_TITLE.with(|t| t.borrow().clone()))
}

fn target(mtm: MainThreadMarker) -> Retained<Target> {
    TARGET.with(|t| t.borrow_mut().get_or_insert_with(|| Target::new(mtm)).clone())
}

fn mark(status: Status) -> (&'static str, (f64, f64, f64)) {
    match status {
        Status::Asking => ("?", (1.0, 0.62, 0.24)),
        Status::Waiting => ("◆", (1.0, 0.62, 0.24)),
        Status::Working => ("●", (0.38, 0.69, 0.94)),
        Status::TurnDone => ("✓", (0.6, 0.76, 0.47)),
        _ => ("○", (0.5, 0.5, 0.5)),
    }
}

/// "◆ title   folder · status": the mark in its colour, the rest after the title quieter.
fn label(it: &Item, detail: &str) -> Retained<NSAttributedString> {
    let (m, (r, g, b)) = if it.asleep { (ferma_render::tabbar::ASLEEP, (0.5, 0.5, 0.5)) } else { mark(it.status) };
    let mut title: String = it.title.chars().take(60).collect();
    if it.title.chars().count() > 60 {
        title.push('…');
    }
    let text = format!("{m}  {title}    {detail}");
    let s = NSMutableAttributedString::from_nsstring(&NSString::from_str(&text));
    let len = |t: &str| t.encode_utf16().count();
    let mark_len = len(m);
    let detail_at = len(&text) - len(detail);
    let colour = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0);
    let quiet = NSColor::secondaryLabelColor();
    // SAFETY: the attribute name is AppKit's constant and the values are colours, as the
    // attribute expects; both ranges are inside the string, counted in UTF-16 units.
    unsafe {
        s.addAttribute_value_range(NSForegroundColorAttributeName, &colour, NSRange::new(0, mark_len));
        s.addAttribute_value_range(NSForegroundColorAttributeName, &quiet, NSRange::new(detail_at, len(detail)));
    }
    Retained::into_super(s)
}

fn header(mtm: MainThreadMarker, text: &str) -> Retained<NSMenuItem> {
    let i = NSMenuItem::new(mtm);
    i.setTitle(&NSString::from_str(text));
    i.setEnabled(false);
    i
}

fn action(mtm: MainThreadMarker, text: &str, sel: objc2::runtime::Sel) -> Retained<NSMenuItem> {
    let i = NSMenuItem::new(mtm);
    i.setTitle(&NSString::from_str(text));
    // SAFETY: the target lives as long as the app (TARGET) and answers the selector.
    unsafe {
        i.setAction(Some(sel));
        i.setTarget(Some(&target(mtm)));
    }
    i
}

fn session_item(mtm: MainThreadMarker, it: &Item, detail: &str, sel: objc2::runtime::Sel) -> Retained<NSMenuItem> {
    let i = action(mtm, &it.title, sel);
    i.setAttributedTitle(Some(&label(it, detail)));
    i.setTag(it.session as isize);
    i
}

pub(crate) fn status_word(s: Status) -> &'static str {
    match s {
        Status::Asking => "needs your answer",
        Status::Waiting => "waiting for input",
        Status::Working => "working",
        Status::TurnDone => "turn done",
        Status::Exited => "ended",
        _ => "idle",
    }
}

/// A session's folder as shown: the home folder as ~, as the session line has it.
pub(crate) fn folder(cwd: &str) -> String {
    crate::palette::tilde(cwd, &[&app::ferma_pty_home(cwd)])
}

/// FR-TAB-13: the chip of window `wid` was clicked: its sessions in hidden windows.
pub fn pop_background_menu(wid: usize) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let items = app::background_tabs(wid);
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    menu.addItem(&header(mtm, &format!("In Background — {}", items.len())));
    for it in &items {
        menu.addItem(&session_item(mtm, it, &it.detail(), sel!(openHere:)));
    }
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&action(mtm, "Show Background Windows", sel!(showBackground:)));
    MENU_WID.with(|w| w.set(wid));
    let anchor = app::chip_anchor(wid);
    if HOLD_MENUS.load(Ordering::Relaxed) {
        LAST_ANCHOR.with(|a| a.set(anchor.is_some()));
        hold(&menu);
        return;
    }
    let Some((view, at)) = anchor else { return };
    // Tracks the mouse until the menu closes: never called inside the app's borrow.
    let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&view));
}

/// A menu of the bar opens under its button (`part`: see `app::bar_anchor`); the tests
/// look at it instead.
fn pop_under(menu: &NSMenu, wid: usize, part: &str) {
    MENU_WID.with(|w| w.set(wid));
    if HOLD_MENUS.load(Ordering::Relaxed) {
        hold(menu);
        return;
    }
    let Some((view, at)) = app::bar_anchor(wid, part) else { return };
    // Tracks the mouse until the menu closes: never called inside the app's borrow.
    let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&view));
}

/// ADR-0020: the bar's button of all sessions: those of this window, then of the others (shown
/// or in the background); a choice shows the session wherever it is.
pub fn pop_sessions_menu(wid: usize) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let items = app::all_tabs(wid);
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let here = items.iter().filter(|(h, _)| *h).count();
    if here > 0 {
        menu.addItem(&header(mtm, "This Window"));
    }
    for (i, (h, it)) in items.iter().enumerate() {
        if !*h && (i == 0 || items[i - 1].0) {
            if i > 0 {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            menu.addItem(&header(mtm, "Other Windows"));
        }
        let mut detail = it.detail();
        if it.hidden {
            detail.push_str(" · in background");
        } else if it.quick && !*h {
            detail.push_str(" · in quick terminal");
        }
        menu.addItem(&session_item(mtm, it, &detail, sel!(bringSession:)));
    }
    pop_under(&menu, wid, "sessions");
}

/// ADR-0020: the tabs of this window, for the button of those that do not fit in the bar.
pub fn pop_tabs_menu(wid: usize) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for it in &app::window_tabs(wid) {
        menu.addItem(&session_item(mtm, it, &it.detail(), sel!(focusSession:)));
    }
    pop_under(&menu, wid, "overflow");
}

/// FR-TAB-16: the menu of tab `session` of window `wid`, under the pointer (`at`, in points of
/// the view). It acts on that tab, whichever is in front.
pub fn pop_tab_menu(wid: usize, session: u32, at: objc2_foundation::NSPoint) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some((items, view)) = app::tab_menu(wid, session) else { return };
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for it in items {
        match it {
            Some((act, title)) => {
                let i = action(mtm, title, sel!(tabItem:));
                i.setTag(crate::state::TabAct::ALL.iter().position(|a| *a == act).unwrap_or(0) as isize);
                menu.addItem(&i);
            }
            None => menu.addItem(&NSMenuItem::separatorItem(mtm)),
        }
    }
    MENU_WID.with(|w| w.set(wid));
    MENU_TAB.with(|t| t.set(session));
    if HOLD_MENUS.load(Ordering::Relaxed) {
        hold(&menu);
        return;
    }
    // The tab is lit while its menu is open. Tracks the mouse until it closes: never called
    // inside the app's borrow.
    app::with_window(wid, |a| a.menu_open(Some(session)));
    let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&view));
    app::with_window(wid, |a| a.menu_open(None));
}

/// FR-IN-13: the menu of the text of window `wid`, under the pointer (`at`, in points of the
/// view), for what `App::text_pressed` found there.
pub fn pop_text_menu(wid: usize, at: objc2_foundation::NSPoint) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some((items, view)) = app::text_menu(wid) else { return };
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for it in items {
        match it {
            Some((act, title)) => {
                let i = action(mtm, &title, sel!(textItem:));
                i.setTag(crate::state::TextAct::ALL.iter().position(|a| *a == act).unwrap_or(0) as isize);
                menu.addItem(&i);
            }
            None => menu.addItem(&NSMenuItem::separatorItem(mtm)),
        }
    }
    MENU_WID.with(|w| w.set(wid));
    if HOLD_MENUS.load(Ordering::Relaxed) {
        hold(&menu);
        return;
    }
    // Tracks the mouse until it closes: never called inside the app's borrow.
    let _ = menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&view));
}

/// ADR-0020: the menu beside "+": a new tab or a new window.
pub fn pop_new_menu(wid: usize) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let commands = action(mtm, "Commands…", sel!(commandsHere:));
    commands.setKeyEquivalent(&NSString::from_str("/"));
    commands.setKeyEquivalentModifierMask(objc2_app_kit::NSEventModifierFlags::Command);
    menu.addItem(&commands);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&action(mtm, "New Tab", sel!(newTabHere:)));
    menu.addItem(&action(mtm, "New Window", sel!(newWindowHere:)));
    pop_under(&menu, wid, "menu");
}

fn titles(menu: &NSMenu) -> Vec<String> {
    menu.itemArray()
        .iter()
        .map(|i| i.attributedTitle().map_or_else(|| i.title().to_string(), |a| a.string().to_string()))
        .collect()
}

/// Waiting sessions first, then working ones, of every window (FR-AG-9).
fn fill_live(menu: &NSMenu, mtm: MainThreadMarker, show_ferma: bool) -> usize {
    menu.removeAllItems();
    menu.setAutoenablesItems(false);
    let items = app::live_tabs();
    let parts =
        [(Status::Asking, "Needs Your Answer"), (Status::Waiting, "Waiting for Input"), (Status::Working, "Working")];
    for (status, head) in parts {
        let part: Vec<&Item> = items.iter().filter(|i| i.status == status).collect();
        if part.is_empty() {
            continue;
        }
        if menu.numberOfItems() > 0 {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        menu.addItem(&header(mtm, head));
        for it in part {
            let detail = if it.line.is_empty() { folder(&it.cwd) } else { it.detail() };
            menu.addItem(&session_item(mtm, it, &detail, sel!(focusSession:)));
        }
    }
    if show_ferma {
        if menu.numberOfItems() > 0 {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        menu.addItem(&action(mtm, "Show Ferma", sel!(showFerma:)));
    }
    if HOLD_MENUS.load(Ordering::Relaxed) {
        hold(menu);
    }
    items.len()
}

/// FR-AG-9: the Dock menu, built when it opens; None (the standard menu alone) when
/// nothing works or waits.
pub fn dock_menu() -> Option<Retained<NSMenu>> {
    let mtm = MainThreadMarker::new()?;
    let menu = NSMenu::new(mtm);
    (fill_live(&menu, mtm, false) > 0).then_some(menu)
}

/// FR-AG-9: the menu bar item, when the setting asks for it and something works or waits:
/// a terminal symbol, the number, and a dot in the colour of waiting.
pub fn status_item(on: bool, working: usize, waiting: usize) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let n = working + waiting;
    if !on || n == 0 {
        if let Some(item) = STATUS.with(|s| s.borrow_mut().take()) {
            NSStatusBar::systemStatusBar().removeStatusItem(&item);
        }
        return;
    }
    let title = if waiting > 0 { format!(" {n} ●") } else { format!(" {n}") };
    if STATUS.with(|s| s.borrow().is_some()) && STATUS_TITLE.with(|t| *t.borrow() == title) {
        return;
    }
    let item = STATUS.with(|s| {
        s.borrow_mut()
            .get_or_insert_with(|| {
                let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
                let menu = NSMenu::new(mtm);
                menu.setDelegate(Some(ProtocolObject::from_ref(&*target(mtm))));
                item.setMenu(Some(&menu));
                if let Some(b) = item.button(mtm) {
                    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                        &NSString::from_str("terminal"),
                        Some(&NSString::from_str("Ferma sessions")),
                    );
                    if let Some(i) = image {
                        i.setTemplate(true);
                        b.setImage(Some(&i));
                    }
                }
                item
            })
            .clone()
    });
    if let Some(b) = item.button(mtm) {
        let s = NSMutableAttributedString::from_nsstring(&NSString::from_str(&title));
        if waiting > 0 {
            let dot = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.62, 0.24, 1.0);
            let at = title.encode_utf16().count() - 1;
            // SAFETY: AppKit's colour attribute with a colour, over the last character.
            unsafe { s.addAttribute_value_range(NSForegroundColorAttributeName, &dot, NSRange::new(at, 1)) };
        }
        b.setAttributedTitle(&s);
    }
    STATUS_TITLE.with(|t| *t.borrow_mut() = title);
}
