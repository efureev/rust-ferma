//! Start of the window app: menus, the first window, debug hooks (docs/architecture.md,
//! section 6). `main` is what the `ferma` binary runs; tests use `launch` and `press`.

use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAlert, NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags, NSMenu, NSMenuItem,
    NSResponder, NSWindow,
};
use objc2_foundation::NSString;

use ferma_client::Conn;
use ferma_proto::ClientKind;
use ferma_render::Renderer;

use super::{about, app, net, notify, settings, view};

/// How long the start waits for fermad to say hello after a hand-over: then it says why it ends
/// instead of a window that never comes.
const HELLO: std::time::Duration = std::time::Duration::from_secs(10);

fn item(
    mtm: MainThreadMarker,
    title: &str,
    action: Option<Sel>,
    key: &str,
    mods: NSEventModifierFlags,
) -> objc2::rc::Retained<NSMenuItem> {
    // SAFETY: a plain menu item; the action goes to the first responder.
    let i = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action,
            &NSString::from_str(key),
        )
    };
    i.setKeyEquivalentModifierMask(mods);
    i
}

/// An item that is only one more shortcut of another one: not shown, its key works.
fn second_key(i: Retained<NSMenuItem>) -> Retained<NSMenuItem> {
    i.setHidden(true);
    i.setAllowsKeyEquivalentWhenHidden(true);
    i
}

fn submenu(
    mtm: MainThreadMarker,
    bar: &NSMenu,
    title: &str,
    items: Vec<objc2::rc::Retained<NSMenuItem>>,
) -> objc2::rc::Retained<NSMenu> {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
    for i in items {
        menu.addItem(&i);
    }
    let holder = item(mtm, title, None, "", NSEventModifierFlags::empty());
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    menu
}

fn build_menu(mtm: MainThreadMarker, app: &NSApplication) {
    let cmd = NSEventModifierFlags::Command;
    let bar = NSMenu::new(mtm);
    let sep = || NSMenuItem::separatorItem(mtm);
    submenu(
        mtm,
        &bar,
        "Ferma",
        vec![
            item(mtm, "About Ferma", Some(sel!(showAbout:)), "", NSEventModifierFlags::empty()),
            item(mtm, "Check for Updates…", Some(sel!(checkForUpdates:)), "", NSEventModifierFlags::empty()),
            sep(),
            item(mtm, "Settings…", Some(sel!(showSettings:)), ",", cmd),
            sep(),
            item(mtm, HIDE, Some(sel!(hide:)), "h", cmd),
            sep(),
            item(mtm, "Quit Ferma", Some(sel!(terminate:)), "q", cmd),
        ],
    );
    submenu(
        mtm,
        &bar,
        "Shell",
        vec![
            item(mtm, "New Window", Some(sel!(newWindow:)), "n", cmd),
            item(mtm, "New Tab", Some(sel!(newTab:)), "t", cmd),
            item(mtm, "Close Tab", Some(sel!(closeTab:)), "w", cmd),
            item(mtm, "Reopen Closed Tab", Some(sel!(reopenClosedTab:)), "t", cmd | NSEventModifierFlags::Shift),
            sep(),
            // FR-TAB-15: "Unpin Tab" when the tab in front is pinned (the view's validateMenuItem:).
            item(mtm, "Pin Tab", Some(sel!(pinTab:)), "p", cmd | NSEventModifierFlags::Control),
            sep(),
            item(mtm, "Clear Screen and History", Some(sel!(clearScrollback:)), "k", cmd),
        ],
    );
    submenu(
        mtm,
        &bar,
        "Edit",
        vec![
            item(mtm, "Undo", Some(sel!(undo:)), "z", cmd),
            item(mtm, "Redo", Some(sel!(redo:)), "z", cmd | NSEventModifierFlags::Shift),
            sep(),
            item(mtm, "Cut", Some(sel!(cut:)), "x", cmd),
            item(mtm, "Copy", Some(sel!(copy:)), "c", cmd),
            item(mtm, "Copy Last Command Output", Some(sel!(copyLastOutput:)), "c", cmd | NSEventModifierFlags::Shift),
            item(mtm, "Paste", Some(sel!(paste:)), "v", cmd),
            item(mtm, "Select All", Some(sel!(selectAll:)), "a", cmd),
            sep(),
            // FR-HIS-6: search the whole history of the tab.
            item(mtm, "Find…", Some(sel!(findInHistory:)), "f", cmd),
            item(mtm, "Find Next", Some(sel!(findNext:)), "g", cmd),
            item(mtm, "Find Previous", Some(sel!(findPrevious:)), "g", cmd | NSEventModifierFlags::Shift),
        ],
    );
    submenu(
        mtm,
        &bar,
        "View",
        vec![
            item(mtm, "Bigger", Some(sel!(biggerFont:)), "=", cmd),
            item(mtm, "Smaller", Some(sel!(smallerFont:)), "-", cmd),
            item(mtm, "Actual Size", Some(sel!(resetFont:)), "0", cmd),
            sep(),
            item(
                mtm,
                "Enter Full Screen",
                Some(sel!(toggleFullScreen:)),
                "f",
                NSEventModifierFlags::Command | NSEventModifierFlags::Control,
            ),
        ],
    );
    let mut tabs = vec![
        // FR-WIN-7: the command palette, and the same panel at the search of tabs.
        item(mtm, "Commands…", Some(sel!(commandPalette:)), "/", cmd),
        item(mtm, "Go to Tab…", Some(sel!(quickOpen:)), "p", cmd),
        sep(),
        item(mtm, "Next Tab", Some(sel!(nextTab:)), "}", cmd),
        item(mtm, "Previous Tab", Some(sel!(previousTab:)), "{", cmd),
        // FR-TAB-4: the arrows of Chrome and Firefox. An item has one shortcut: these two are hidden.
        second_key(item(mtm, "Next Tab", Some(sel!(nextTab:)), "\u{F703}", cmd | NSEventModifierFlags::Option)),
        second_key(item(mtm, "Previous Tab", Some(sel!(previousTab:)), "\u{F702}", cmd | NSEventModifierFlags::Option)),
        item(mtm, "Next Session Waiting for Input", Some(sel!(nextWaiting:)), "j", cmd),
        sep(),
        item(mtm, "Move Tab to New Window", Some(sel!(moveTabToNewWindow:)), "", NSEventModifierFlags::empty()),
        item(mtm, "Merge All Windows", Some(sel!(mergeAllWindows:)), "", NSEventModifierFlags::empty()),
        sep(),
        // FR-WIN-11: there while it is on (`show_quick_item`).
        item(mtm, QUICK, Some(sel!(quickTerminal:)), "", NSEventModifierFlags::empty()),
        sep(),
    ];
    for i in tabs.iter().rev().take(2) {
        i.setHidden(true);
    }
    for n in 1..=9 {
        let title = if n == 9 { "Last Tab".to_string() } else { format!("Tab {n}") };
        let i = item(mtm, &title, Some(sel!(selectTabByTag:)), &n.to_string(), cmd);
        i.setTag(n);
        tabs.push(i);
    }
    let window = submenu(mtm, &bar, "Window", tabs);
    app.setWindowsMenu(Some(&window));
    app.setMainMenu(Some(&bar));
}

const QUICK: &str = "Quick Terminal";
const HIDE: &str = "Hide Ferma";

/// FR-WIN-11: Window → Quick Terminal and the line under it are there while it is on.
pub fn show_quick_item(on: bool) {
    let menu = MainThreadMarker::new().and_then(|mtm| NSApplication::sharedApplication(mtm).windowsMenu());
    let Some(menu) = menu else { return };
    let at = menu.indexOfItemWithTitle(&NSString::from_str(QUICK));
    for i in [at, at + 1] {
        if let Some(item) = (at >= 0).then(|| menu.itemAtIndex(i)).flatten() {
            item.setHidden(!on);
        }
    }
}

/// FR-WIN-11: Cmd+H hides the quick terminal alone while it has the keyboard. At all other times
/// the item is AppKit's own `hide:`: while a question of Ferma is open nothing else is enabled.
pub fn hide_item(quick: bool) {
    let app = MainThreadMarker::new().map(NSApplication::sharedApplication);
    let ferma = app.and_then(|a| a.mainMenu()).and_then(|m| m.itemAtIndex(0)).and_then(|i| i.submenu());
    if let Some(hide) = ferma.and_then(|m| m.itemWithTitle(&NSString::from_str(HIDE))) {
        // SAFETY: the application has the first, its delegate the second, both with this signature.
        unsafe { hide.setAction(Some(if quick { sel!(hideFerma:) } else { sel!(hide:) })) };
    }
}

/// Keys that type no character of their own: the code and what AppKit reports.
const NAMED: [(&str, u16, &str); 9] = [
    ("enter", 36, "\r"),
    ("tab", 48, "\t"),
    ("space", 49, " "),
    ("backspace", 51, "\u{7f}"),
    ("escape", 53, "\u{1b}"),
    ("left", 123, "\u{F702}"),
    ("right", 124, "\u{F703}"),
    ("down", 125, "\u{F701}"),
    ("up", 126, "\u{F700}"),
];

/// The shortcuts of the menus with the names of their items, for one that must not take them from
/// all of Ferma (FR-WIN-11). An item that does nothing now counts too.
pub fn menu_shortcuts(mtm: MainThreadMarker) -> Vec<(ferma_config::Shortcut, String)> {
    fn add(menu: &NSMenu, out: &mut Vec<(ferma_config::Shortcut, String)>) {
        for item in menu.itemArray().iter() {
            if let Some(sub) = item.submenu() {
                add(&sub, out);
                continue;
            }
            let key = item.keyEquivalent().to_string();
            if key.is_empty() {
                continue;
            }
            let has = |f| item.keyEquivalentModifierMask().contains(f);
            let mut name = String::new();
            for (on, m) in [
                (has(NSEventModifierFlags::Command), "cmd+"),
                (has(NSEventModifierFlags::Control), "ctrl+"),
                (has(NSEventModifierFlags::Option), "alt+"),
                (has(NSEventModifierFlags::Shift), "shift+"),
            ] {
                if on {
                    name.push_str(m);
                }
            }
            // An arrow is a character of AppKit's own there, a name in a shortcut.
            let key = NAMED.iter().find(|n| n.2 == key).map_or(key.as_str(), |n| n.0);
            if let Some(s) = ferma_config::Shortcut::parse(&(name + key)) {
                out.push((s, item.title().to_string()));
            }
        }
    }
    let mut out = Vec::new();
    if let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() {
        add(&menu, &mut out);
    }
    out
}

/// One key press made inside the app, as FERMA_DEBUG_KEYS and tests do: "cmd+shift+d" →
/// a key down to the first window, through the path AppKit takes.
pub fn press(press: &str) {
    key(press, false);
}

/// The same in the queue of AppKit, after what waits there: a press made while the app was busy.
pub fn press_later(press: &str) {
    key(press, true);
}

fn key(press: &str, later: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(s) = ferma_config::Shortcut::parse(press) else {
        eprintln!("ferma: FERMA_DEBUG_KEYS: cannot read {press}");
        return;
    };
    let named = NAMED.iter().find(|n| n.0 == s.key);
    let code = named
        .map(|n| n.1)
        .or_else(|| (0u16..128).find(|&c| crate::keys::qwerty(c).is_some_and(|k| k.to_string() == s.key)));
    let Some(code) = code else {
        eprintln!("ferma: FERMA_DEBUG_KEYS: no key code for {}", s.key);
        return;
    };
    let mut flags = NSEventModifierFlags::empty();
    for (on, f) in [
        (s.cmd, NSEventModifierFlags::Command),
        (s.ctrl, NSEventModifierFlags::Control),
        (s.alt, NSEventModifierFlags::Option),
        (s.shift, NSEventModifierFlags::Shift),
    ] {
        if on {
            flags |= f;
        }
    }
    // As on a real press of an arrow: the menu must know its shortcut with them.
    if named.is_some_and(|n| ("\u{F700}"..="\u{F703}").contains(&n.2)) {
        flags |= NSEventModifierFlags::NumericPad | NSEventModifierFlags::Function;
    }
    let app = NSApplication::sharedApplication(mtm);
    // The first window, key or not: AppKit drops key events while another app has the focus.
    let first = || app.windows().iter().find(|w| w.isVisible() && w.title().to_string() != "Settings");
    // The quick terminal has the keyboard also then (FR-WIN-11), or the sheet on it.
    let Some(target) = app.keyWindow().filter(|_| app::quick::has_keys(mtm)).or_else(first) else { return };
    let window = target.windowNumber();
    // A real key down carries what the key types with Shift ("}" for Shift+]); menus match on it.
    let typed = match named {
        Some(n) => n.2.to_string(),
        None if s.shift => ferma_config::with_shift(&s.key),
        None => s.key.clone(),
    };
    let chars = NSString::from_str(&typed);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        objc2_app_kit::NSEventType::KeyDown,
        objc2_foundation::NSPoint::new(0.0, 0.0),
        flags,
        0.0,
        window,
        None,
        &chars,
        &chars,
        false,
        code,
    );
    let Some(e) = event else { return };
    if later {
        return app.postEvent_atStart(&e, false);
    }
    // Key as if the user had clicked it, so a binding sees a key window as with a real press.
    target.makeKeyWindow();
    if target.isKeyWindow() {
        // The order NSApplication uses: the window's key equivalents, the menu, then keyDown.
        if target.performKeyEquivalent(&e) || app.mainMenu().is_some_and(|m| m.performKeyEquivalent(&e)) {
            return;
        }
        // NSMenu matches a made-up event by the current keyboard layout: in a Russian one it
        // takes Cmd+G but not Shift+Cmd+G, which a real press of the same key does reach. The
        // item with this shortcut gets its action as the menu would send it.
        if let (Some(menu), Some(responder)) = (app.mainMenu(), target.firstResponder())
            && let Some(item) = menu_item_for(&menu, &typed, flags)
            && let Some(action) = item.action()
        {
            return act(&app, &responder, action, &item);
        }
        target.sendEvent(&e);
        return;
    }
    press_behind(mtm, &target, &e);
}

/// A key for a window that does not have the keyboard: another one has it, or another app is in front
/// (since macOS 14 an app does not take the focus on its own), and the menu finds no target for its
/// actions. The press goes as AppKit takes it to a key window: the views' key equivalents, the
/// action of the menu item with this shortcut to the window's first responder, keyDown.
/// The view takes [keys] shortcuts only in the key window (every window is asked); here it is the
/// window the user would have clicked.
pub fn press_behind(mtm: MainThreadMarker, target: &NSWindow, e: &NSEvent) {
    let app = NSApplication::sharedApplication(mtm);
    let wid = target
        .contentView()
        .and_then(|v| v.downcast::<view::FermaView>().ok())
        .map(|v| *objc2::DefinedClass::ivars(&*v));
    app::before_a_key();
    if wid.and_then(|w| app::with_window(w, |a| a.key_binding(e))).unwrap_or(false) {
        return;
    }
    let typed = e.charactersIgnoringModifiers().map(|c| c.to_string()).unwrap_or_default();
    let typed = crate::keys::menu_text(e.keyCode(), &typed, e.modifierFlags().contains(NSEventModifierFlags::Shift));
    if let (Some(menu), Some(responder)) = (app.mainMenu(), target.firstResponder())
        && let Some(item) = menu_item_for(&menu, &typed, e.modifierFlags())
        && let Some(action) = item.action()
    {
        return act(&app, &responder, action, &item);
    }
    target.sendEvent(e);
}

/// The action of a menu item goes the way the menu sends it for the window of `responder`: to it,
/// its views, the window, and then to the app and its delegate, whose New Window, Settings… and
/// Quit are.
fn act(app: &NSApplication, responder: &NSResponder, action: Sel, item: &NSMenuItem) {
    // SAFETY: the action of one of our menu items, which takes its sender; the sender is that item.
    let _done = unsafe { responder.tryToPerform_with(action, Some(item)) || app.tryToPerform_with(action, Some(item)) };
}

/// The menu item whose shortcut is `typed` with `flags`, as NSMenu matches it: a letter
/// counts Shift, a symbol typed with Shift ("}") carries Shift in itself.
fn menu_item_for(menu: &NSMenu, typed: &str, flags: NSEventModifierFlags) -> Option<Retained<NSMenuItem>> {
    let mods = |f: NSEventModifierFlags| {
        f & (NSEventModifierFlags::Command
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Shift)
    };
    for item in menu.itemArray().iter() {
        if let Some(sub) = item.submenu()
            && let Some(found) = menu_item_for(&sub, typed, flags)
        {
            return Some(found);
        }
        let key = item.keyEquivalent().to_string();
        if key.is_empty() || !key.eq_ignore_ascii_case(typed) {
            continue;
        }
        let letter = key.chars().all(|c| c.is_ascii_alphabetic());
        let (want, mut have) = (mods(item.keyEquivalentModifierMask()), mods(flags));
        if !letter {
            have.remove(NSEventModifierFlags::Shift);
        }
        if want == have && item.isEnabled() {
            return Some(item.clone());
        }
    }
    None
}

fn fatal(mtm: MainThreadMarker, text: &str) -> ! {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str("Ferma cannot start"));
    alert.setInformativeText(&NSString::from_str(text));
    alert.runModal();
    std::process::exit(1)
}

/// The `ferma` binary: the app, its debug hooks, the run loop.
pub fn main() {
    super::timing::mark("main");
    let (mtm, app) = launch();
    debug_hooks(mtm);
    app.run();
}

/// A letter held down repeats, as in every terminal (`j` in vim), where macOS would show its
/// accents or do nothing. A default of the app only: what the user set for all apps or for Ferma
/// (`defaults write … ApplePressAndHoldEnabled`) wins.
fn keys_repeat() {
    let off: Retained<objc2_foundation::NSNumber> = objc2_foundation::NSNumber::new_bool(false);
    let key = objc2_foundation::NSString::from_str("ApplePressAndHoldEnabled");
    let defaults = objc2_foundation::NSDictionary::<objc2_foundation::NSString, objc2::runtime::AnyObject>::from_slices(
        &[&*key],
        &[off.as_ref()],
    );
    // SAFETY: a dictionary of property list values.
    unsafe { objc2_foundation::NSUserDefaults::standardUserDefaults().registerDefaults(&defaults) };
}

/// Connects to fermad (started when needed), builds the menu and opens the first window;
/// the caller runs the app.
pub fn launch() -> (MainThreadMarker, Retained<NSApplication>) {
    let mtm = MainThreadMarker::new().expect("ferma runs on the main thread");
    let socket = ferma_client::socket_path();
    let daemon = ferma_client::daemon_path();
    // NFR-PERF-8: AppKit's own start (`sharedApplication`, about 60 ms) holds the main
    // thread; meanwhile one thread reads the settings and reaches fermad (starting it when
    // needed), another makes a renderer and drops it: Metal and Core Text load their
    // drivers and font tables once per process, so the window's own renderer finds them ready.
    let early = {
        let (socket, daemon) = (socket.clone(), daemon.clone());
        std::thread::spawn(move || {
            let (config, warnings) = ferma_config::load();
            let conn = Conn::open(&socket, &daemon, ClientKind::Window);
            (config, warnings, conn)
        })
    };
    let warm = std::thread::spawn(|| {
        let (config, _) = ferma_config::load();
        // The screen's scale is AppKit's to tell; 2.0 is a Retina screen, and on another
        // the font tables are warm all the same.
        let _ = Renderer::new(&config.font, config.font_size, 2.0);
    });
    keys_repeat();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    super::timing::mark("appkit");
    let Ok((config, warnings, conn)) = early.join() else { fatal(mtm, "fermad does not answer: the start failed") };
    let (mut conn, hello) = match conn {
        Ok(c) => c,
        Err(e) => fatal(mtm, &format!("fermad does not answer: {e}")),
    };
    // FR-SES-10: an older fermad than the one in this app (an update) hands its
    // sessions to ours; the sessions go on. Never the other way: an older Ferma opened
    // next to a newer fermad uses it as it is.
    let ours = daemon.canonicalize().map(|p| ferma_client::build_of(&p)).unwrap_or_default();
    let stale = ferma_client::should_hand_over(
        &hello.as_ref().map(Clone::clone).map_err(ToString::to_string),
        &ours,
        &ferma_client::release(),
    );
    if hello.is_err() && !stale {
        fatal(mtm, &hello.err().map_or_else(String::new, |e| e.to_string()));
    }
    if stale {
        drop(conn);
        conn = match ferma_client::upgrade(&socket, &daemon).and_then(|()| Conn::connect(&socket)) {
            Ok(mut c) => match c.hello_within(ClientKind::Window, HELLO) {
                Ok(_) => c,
                Err(e) => fatal(mtm, &e.to_string()),
            },
            // NFR-REL-7: an old fermad that cannot hand over keeps the sessions; the
            // window says what happened. With the same protocol it goes on with that fermad.
            Err(e) => {
                let same_protocol = hello.is_ok();
                let again = Conn::connect(&socket).ok().filter(|_| same_protocol).and_then(|mut c| {
                    c.hello_within(ClientKind::Window, HELLO).ok()?;
                    Some(c)
                });
                match again {
                    Some(c) => c,
                    None => {
                        let why = hello.err().map_or_else(String::new, |h| h.to_string());
                        fatal(mtm, &format!("{why} ({e})"))
                    }
                }
            }
        };
    }
    super::timing::mark("connected");
    let writer = conn.writer().unwrap_or_else(|e| fatal(mtm, &e.to_string()));
    let shared = Arc::new(Mutex::new(net::Shared::default()));
    let run = conn.run().to_string();
    net::spawn(conn, Arc::clone(&shared), 0);
    let _ = warm.join();
    let mut first = app::App::new(mtm, config, warnings, shared, writer, 0);
    first.run = run;
    app::install(first);
    super::timing::mark("renderer");
    // fermad may have outlived an edit of the settings file made while Ferma was closed.
    app::with(|a| {
        a.send(&ferma_proto::Msg::ReloadSettings);
        let dark = a.system_dark();
        a.send(&ferma_proto::Msg::Appearance { dark });
        // FR-WIN-11: before this window takes its group: with the quick terminal off its tabs of
        // the last run open as an ordinary window.
        a.tell_quick();
    });
    build_menu(mtm, &app);
    let delegate = view::AppDelegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // FR-WIN-8: the services of Finder's context menu (Info.plist NSServices). The provider
    // lives as long as the app.
    let services = view::Services::new(mtm);
    // SAFETY: the provider is an NSObject with the selectors Info.plist names; it is kept
    // for the life of the process below.
    unsafe { app.setServicesProvider(Some(&services)) };
    std::mem::forget(services);
    notify::setup();
    super::timing::mark("menu");
    app::with(|a| a.open_window());
    // FR-WIN-11: the shortcut is asked for after the first frame, or when none is drawn (the
    // screen is locked, another window covers this one).
    if let Ok(t) = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(1)) {
        let _ = dispatch2::DispatchQueue::main().after(t, app::quick::start);
    }
    // FR-UPD-1: well after the window is up, off the main thread and at a low priority.
    super::update::start();
    (mtm, app)
}

/// The app takes the dark or the light appearance, as when the system switches (FR-CFG-4).
pub fn set_appearance(dark: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: AppKit's appearance name constants.
    let name =
        unsafe { if dark { objc2_app_kit::NSAppearanceNameDarkAqua } else { objc2_app_kit::NSAppearanceNameAqua } };
    let appearance = objc2_app_kit::NSAppearance::appearanceNamed(name);
    NSApplication::sharedApplication(mtm).setAppearance(appearance.as_deref());
}

/// The FERMA_DEBUG_* variables of docs/testing.md and the verify skill.
fn debug_hooks(mtm: MainThreadMarker) {
    // FERMA_DEBUG_ABOUT=1: the About panel at start; with FERMA_DEBUG_SNAPSHOT=x.png also x-about.png.
    if std::env::var_os("FERMA_DEBUG_ABOUT").is_some() {
        about::show(mtm);
        if let (Some(p), Ok(t)) = (
            std::env::var_os("FERMA_DEBUG_SNAPSHOT"),
            dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(800)),
        ) {
            let p = std::path::PathBuf::from(p);
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let out = p.with_file_name(format!("{stem}-about.png"));
            let _ = dispatch2::DispatchQueue::main().after(t, move || {
                let Some(mtm) = MainThreadMarker::new() else { return };
                // The panel is the visible window that is neither the terminal nor the settings.
                for w in NSApplication::sharedApplication(mtm).windows().iter() {
                    let title = w.title().to_string();
                    if w.isVisible() && title != "Ferma" && title != "Settings" {
                        settings::snapshot_window(&w, &out);
                    }
                }
            });
        }
    }
    // FERMA_DEBUG_APPEARANCE=dark|light: a second after start the app takes that appearance,
    // as when the system switches (FR-CFG-4 checks without touching system settings).
    if let (Ok(look), Ok(t)) =
        (std::env::var("FERMA_DEBUG_APPEARANCE"), dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(1)))
    {
        let _ = dispatch2::DispatchQueue::main().after(t, move || set_appearance(look == "dark"));
    }
    // FERMA_DEBUG_ACTIONS="new_window\nmove_tab\nmerge\nclose 1\nnew_tab": menu actions one a
    // second, through the same calls as the menu (FR-WIN-4 checks without clicks).
    if let Ok(actions) = std::env::var("FERMA_DEBUG_ACTIONS") {
        for (i, action) in actions.lines().map(str::to_string).enumerate() {
            let Ok(t) = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(1 + i as u64)) else {
                continue;
            };
            let _ = dispatch2::DispatchQueue::main().after(t, move || match action.split_once(' ') {
                Some(("close", w)) => app::request_close(w.parse().unwrap_or(0)),
                // FR-WIN-7: text typed into the palette's field, as an input method gives it.
                Some(("palette_type", text)) => {
                    let text = text.to_string();
                    app::later(move |a| a.insert_text(&text));
                }
                // FR-WIN-7: a key in the palette: enter, escape, up, down, tab, backspace.
                Some(("palette_key", key)) => {
                    let key = key.to_string();
                    app::later(move |a| {
                        a.command(match key.as_str() {
                            "enter" => "insertNewline:",
                            "escape" => "cancelOperation:",
                            "up" => "moveUp:",
                            "down" => "moveDown:",
                            "tab" => "insertTab:",
                            _ => "deleteBackward:",
                        })
                    });
                }
                // Settings → Import Theme… with this file picked (FR-CFG-2).
                Some(("import_theme", path)) => {
                    let path = path.to_string();
                    app::later(|a| a.show_settings(None));
                    app::later_settings(move |a| a.settings_theme_imported(&path));
                }
                _ => match action.as_str() {
                    "new_window" => app::open_new_window(0),
                    "merge" => app::merge_all(),
                    // FR-WIN-11: as its shortcut.
                    "quick" => app::quick::pressed(),
                    "pin" => app::later(|a| a.perform(ferma_config::KeyAction::PinTab)),
                    "move_tab" => app::later(|a| a.move_tab_to_new_window()),
                    "new_tab" => app::later(|a| a.new_tab()),
                    "settings" => app::later(|a| a.show_settings(None)),
                    // FR-WIN-7: Cmd+/ and Cmd+P.
                    "palette" => app::later(|a| a.palette_toggle(crate::palette::Mode::Commands)),
                    "quick_open" => app::later(|a| a.palette_toggle(crate::palette::Mode::Tabs)),
                    // FR-UPD-1 checks: a check now, What's New, Update, Skip This Version.
                    "whats_new" => super::update::whats_new(),
                    "update_check" => super::update::check(),
                    "check_for_updates" => super::update::check_now(),
                    "update_install" => super::update::install(),
                    "update_skip" => super::update::skip(),
                    // FR-TAB-13: the window in front keeps its work in the background.
                    "hide" => app::later(|a| a.hide_window()),
                    // FR-HIS-8: Cmd+↑ and Cmd+↓.
                    "prompt_up" => app::later(|a| a.prompt_jump(true)),
                    "prompt_down" => app::later(|a| a.prompt_jump(false)),
                    // FR-HIS-6: Cmd+F, Cmd+G, Shift+Cmd+G.
                    "find" => app::later(|a| a.find_open()),
                    "find_next" => app::later(|a| a.find_step(true)),
                    "find_previous" => app::later(|a| a.find_step(false)),
                    // Ferma → Quit Ferma, as Cmd+Q (FR-WIN-3).
                    "quit" => {
                        if let Some(mtm) = MainThreadMarker::new() {
                            NSApplication::sharedApplication(mtm).terminate(None);
                        }
                    }
                    // The window as if clicked: focused, so the cursor blinks (measurements).
                    "key" => app::later(|a| a.make_key()),
                    other => eprintln!("ferma: FERMA_DEBUG_ACTIONS: no action {other}"),
                },
            });
        }
    }
    // FERMA_DEBUG_KEYS="cmd+d\nctrl+shift+e": key presses made inside the app, one a second,
    // through the path AppKit takes (the window's key equivalents, the menu, keyDown);
    // FR-CFG-5 checks without a keyboard and without the focus.
    if let Ok(presses) = std::env::var("FERMA_DEBUG_KEYS") {
        for (i, keys) in presses.lines().map(str::to_string).enumerate() {
            let Ok(t) = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(3000 + 1000 * i as u64))
            else {
                continue;
            };
            let _ = dispatch2::DispatchQueue::main().after(t, move || press(&keys));
        }
    }
    // FERMA_DEBUG_SETTINGS=<pane name or number>: open the settings window at start, for checks.
    if let Some(p) = std::env::var_os("FERMA_DEBUG_SETTINGS") {
        let p = p.to_string_lossy().to_lowercase();
        let pane = settings::PANES.iter().position(|n| n.to_lowercase() == p).or_else(|| p.parse().ok());
        app::with(|a| a.show_settings(pane));
        // FERMA_DEBUG_SETTINGS_SET="theme=Ferma Light\nfont_size=15": controls set as by a click, one per line.
        for pair in std::env::var("FERMA_DEBUG_SETTINGS_SET").unwrap_or_default().lines() {
            if let Some((name, value)) = pair.split_once('=') {
                let (name, value) = (name.trim().to_string(), value.to_string());
                app::later_settings(move |a| a.settings_debug_set(&name, &value));
            }
        }
    }
}
