//! ferma: the window client (docs/architecture.md, section 6).
//!
//! This binary is the platform layer of the window (AppKit, Metal, notifications),
//! where `unsafe` is allowed with a `SAFETY:` comment (CLAUDE.md, invariant 7).
#![allow(unsafe_code)]

mod about;
mod app;
mod net;
mod notify;
mod settings;
mod view;

use std::sync::{Arc, Mutex};

use objc2::runtime::{ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSAlert, NSApplication, NSApplicationActivationPolicy, NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::NSString;

use ferma_client::Conn;
use ferma_proto::ClientKind;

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
            sep(),
            item(mtm, "Settings…", Some(sel!(showSettings:)), ",", cmd),
            sep(),
            item(mtm, "Hide Ferma", Some(sel!(hide:)), "h", cmd),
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
            item(mtm, "Paste", Some(sel!(paste:)), "v", cmd),
            item(mtm, "Select All", Some(sel!(selectAll:)), "a", cmd),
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
        item(mtm, "Next Tab", Some(sel!(nextTab:)), "}", cmd),
        item(mtm, "Previous Tab", Some(sel!(previousTab:)), "{", cmd),
        item(mtm, "Next Session Waiting for Input", Some(sel!(nextWaiting:)), "j", cmd),
        sep(),
        item(mtm, "Move Tab to New Window", Some(sel!(moveTabToNewWindow:)), "", NSEventModifierFlags::empty()),
        item(mtm, "Merge All Windows", Some(sel!(mergeAllWindows:)), "", NSEventModifierFlags::empty()),
        sep(),
    ];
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

fn fatal(mtm: MainThreadMarker, text: &str) -> ! {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str("Ferma cannot start"));
    alert.setInformativeText(&NSString::from_str(text));
    alert.runModal();
    std::process::exit(1)
}

fn main() {
    let mtm = MainThreadMarker::new().expect("ferma runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let (config, warnings) = ferma_config::load();
    let socket = ferma_client::socket_path();
    let mut conn = match Conn::connect_or_spawn(&socket, &ferma_client::daemon_path()) {
        Ok(c) => c,
        Err(e) => fatal(mtm, &format!("fermad does not answer: {e}")),
    };
    if let Err(e) = conn.hello(ClientKind::Window) {
        // NFR-REL-7: an old fermad keeps the sessions; the window says what to do.
        fatal(mtm, &e.to_string());
    }
    let writer = conn.writer().unwrap_or_else(|e| fatal(mtm, &e.to_string()));
    let shared = Arc::new(Mutex::new(net::Shared::default()));
    net::spawn(conn, Arc::clone(&shared), 0);
    app::install(app::App::new(mtm, config, warnings, shared, writer, 0));
    // fermad may have outlived an edit of the settings file made while Ferma was closed.
    app::with(|a| {
        a.send(&ferma_proto::Msg::ReloadSettings);
        let dark = a.system_dark();
        a.send(&ferma_proto::Msg::Appearance { dark });
    });
    build_menu(mtm, &app);
    let delegate = view::AppDelegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    notify::setup();
    app::with(|a| a.open_window());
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
        let _ = dispatch2::DispatchQueue::main().after(t, move || {
            let Some(mtm) = MainThreadMarker::new() else { return };
            // SAFETY: AppKit's appearance name constants.
            let name = unsafe {
                if look == "dark" {
                    objc2_app_kit::NSAppearanceNameDarkAqua
                } else {
                    objc2_app_kit::NSAppearanceNameAqua
                }
            };
            let appearance = objc2_app_kit::NSAppearance::appearanceNamed(name);
            NSApplication::sharedApplication(mtm).setAppearance(appearance.as_deref());
        });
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
                _ => match action.as_str() {
                    "new_window" => app::open_new_window(0),
                    "merge" => app::merge_all(),
                    "move_tab" => app::later(|a| a.move_tab_to_new_window()),
                    "new_tab" => app::later(|a| a.new_tab()),
                    other => eprintln!("ferma: FERMA_DEBUG_ACTIONS: no action {other}"),
                },
            });
        }
    }
    // FERMA_DEBUG_SETTINGS=<pane name or number>: open the settings window at start, for checks.
    if let Some(p) = std::env::var_os("FERMA_DEBUG_SETTINGS") {
        let p = p.to_string_lossy().to_lowercase();
        let pane = settings::PANES.iter().position(|n| n.to_lowercase() == p).or_else(|| p.parse().ok());
        app::with(|a| a.show_settings(pane));
        // FERMA_DEBUG_SETTINGS_SET="theme=Light\nfont_size=15": controls set as by a click, one per line.
        for pair in std::env::var("FERMA_DEBUG_SETTINGS_SET").unwrap_or_default().lines() {
            if let Some((name, value)) = pair.split_once('=') {
                let (name, value) = (name.trim().to_string(), value.to_string());
                app::with(|a| a.settings_debug_set(&name, &value));
            }
        }
    }
    app.run();
}
