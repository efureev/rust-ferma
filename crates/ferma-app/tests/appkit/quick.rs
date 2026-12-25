//! FR-WIN-11, FR-TAB-19, AT-13: the quick terminal, as a user meets it (docs/design/quick-terminal.md,
//! section 12; the numbers in the names' comments are of its table). The scenarios call what the
//! shortcut calls: a real one would take the keys from every app of this Mac.

use ferma_app::platform::app::quick::{self as qt, Phase};
use ferma_app::platform::overview;
use ferma_app::platform::testing::{
    answer_sheet, cover_screen, finder_front, front_app, press_in_settings, screen_covered,
};
use objc2_app_kit::{NSEventModifierFlags as Flags, NSScreen, NSWindow};

use super::*;

const ON: &str = "quick_terminal.enabled = true\n";
/// On the screen of Ferma's ordinary window: never one that a full-screen app has, where there is no
/// menu bar. With the pointer it would come on any, as the user of this Mac left them.
const HERE: &str = "quick_terminal.enabled = true\nquick_terminal.screen = \"keyboard\"\n";
const FINDER: &str = "com.apple.finder";

macro_rules! scenarios {
    ($($name:ident: $config:expr,)*) => {
        pub const SCENARIOS: &[Scenario] =
            &[$(Scenario { name: stringify!($name), config: $config, steps: $name },)*];
    };
}

scenarios! {
    the_quick_terminal_comes_goes_and_keeps_its_tab: ON,
    the_keyboard_goes_back_where_it_was: ON,
    what_is_typed_blindly_goes_where_it_should: ON,
    typed_blindly_starts_no_sleeping_command: ON,
    ten_presses_leave_it_hidden_with_one_tab: ON,
    it_hides_without_the_keyboard_unless_kept_open: ON,
    a_late_word_of_macos_does_not_hide_it: ON,
    it_stays_within_its_part_of_the_screen: ON,
    over_a_full_screen_app_it_begins_at_the_edge_of_the_screen: HERE,
    kept_open_it_gives_way_to_the_menu_bar_of_another_space: HERE,
    called_as_a_full_screen_app_leaves_it_finds_its_place: HERE,
    ferma_goes_on_without_ordinary_windows: ON,
    turned_off_ferma_quits_as_before: "",
    it_is_never_taken_for_an_ordinary_window: ON,
    new_tabs_of_others_go_where_they_went_before: ON,
    a_restarted_fermad_gives_it_its_tabs_again: ON,
    tabs_move_into_it_and_out_again: ON,
    a_tab_dropped_on_its_bar_goes_into_it: ON,
    turned_off_it_gives_its_tabs_to_an_ordinary_window: ON,
    turned_off_with_no_window_on_the_screen: ON,
    a_typo_in_the_file_turns_nothing_off: ON,
    a_question_on_it_is_a_sheet_that_holds_nothing_up: ON,
    a_question_elsewhere_is_shown_by_the_shortcut: ON,
    a_fermad_that_is_not_there_is_started: ON,
    a_shell_that_does_not_start_leaves_its_card: ON,
    a_new_shortcut_is_taken_as_it_is_pressed: ON,
    the_first_call_says_how_it_goes_away: ON,
    its_settings_apply_at_once: ON,
    a_tab_asked_for_comes_over_the_settings: "",
    turned_off_in_settings_leaves_the_keyboard_there: ON,
    cmd_h_hides_it_alone: ON,
    a_program_in_it_is_told_of_the_focus: ON,
    the_shortcut_reads_the_settings_first: ON,
    a_click_on_its_notification_shows_it_for_good: ON,
    a_command_of_ferma_in_it_brings_ferma_forward: ON,
    after_a_click_on_its_notification_the_user_chooses: ON,
    turned_off_with_no_window_settings_keep_the_keyboard: ON,
    cmd_h_after_a_sheet_got_the_keyboard_back: ON,
    a_tab_of_it_asked_for_reads_the_settings_first: ON,
}

// ---- what the scenarios look at ----

fn quick() -> Option<app::Seen> {
    app::seen().into_iter().find(|w| w.quick.is_some())
}

fn is(p: Phase) -> bool {
    quick().is_some_and(|w| w.quick == Some(p))
}

/// On the screen, with the keyboard and the prompt of its shell.
fn ready() -> bool {
    quick().is_some_and(|w| w.quick == Some(Phase::Shown) && w.keys && w.screen.iter().any(|l| l.ends_with('$')))
}

fn quick_tabs() -> Vec<u32> {
    quick().map(|w| w.tabs).unwrap_or_default()
}

fn says(w: Option<app::Seen>, text: &str) -> bool {
    w.is_some_and(|w| w.screen.iter().any(|l| l == text))
}

fn ordinary() -> Vec<app::Seen> {
    app::seen().into_iter().filter(|w| w.quick.is_none()).collect()
}

/// The menu of the button of all sessions in `w`.
fn sessions_of(w: &app::Seen) -> Vec<String> {
    let &(_, x, y) = w.bar_buttons.iter().find(|b| b.0 == "sessions").expect("the button");
    click(w.wid, x, y, 1);
    overview::last_menu()
}

fn call() {
    qt::pressed();
}

fn write(edit: impl Fn(String) -> String) {
    std::fs::write(config_file(), edit(config_text())).unwrap();
    // As when Ferma comes to the front.
    app::later_all(|a| a.check_settings_file());
}

fn window(wid: usize) -> objc2::rc::Retained<NSWindow> {
    app::window_point(wid, 0.0, 0.0).expect("a window").0
}

fn quick_window() -> objc2::rc::Retained<NSWindow> {
    window(quick().expect("the quick terminal").wid)
}

fn fermactl(args: &[&str]) -> String {
    let out = Command::new(std::env::var_os("FERMA_FERMACTL").unwrap()).args(args).output().unwrap();
    assert!(out.status.success(), "fermactl {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn click_quick(button: &str) {
    let w = quick().unwrap();
    let &(_, x, y) = w.bar_buttons.iter().find(|b| b.0 == button).expect("the button of its bar");
    click(w.wid, x, y, 1);
}

/// Ferma is up, its shell too, and the quick terminal is on.
fn started() -> Vec<Step> {
    vec![until("the ordinary window", prompt), until("the quick terminal is on", qt::is_on)]
}

fn called() -> Vec<Step> {
    let mut steps = started();
    steps.extend([act("the shortcut", call), until("the quick terminal with its shell", ready)]);
    steps
}

fn then(mut steps: Vec<Step>, more: impl IntoIterator<Item = Step>) -> Vec<Step> {
    steps.extend(more);
    steps
}

thread_local! {
    static KEPT: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn keep(v: impl IntoIterator<Item = u64>) {
    KEPT.with(|k| *k.borrow_mut() = v.into_iter().collect());
}

fn kept(i: usize) -> u64 {
    KEPT.with(|k| k.borrow()[i])
}

// ---- 1, 16 ----

fn the_quick_terminal_comes_goes_and_keeps_its_tab() -> Vec<Step> {
    then(
        started(),
        [
            check("nothing is made before it is called", || quick().is_none()),
            act("the shortcut", call),
            check("it has the keyboard at once", || quick().is_some_and(|w| w.keys)),
            until("a shell of its own", || ready() && quick_tabs().len() == 1),
            check("not the tab of the window", || !tabs().contains(&quick_tabs()[0])),
            check("no buttons of a window, no room for them", || {
                quick().unwrap().lights.is_none() && quick().unwrap().bar[0].1 < 100.0
            }),
            act("a command that ends later", || type_text("sleep 1; seq 1 9; echo made-$((40+2))\n")),
            until("typed", || quick().unwrap().screen.iter().any(|l| l.contains("sleep 1"))),
            act("the shortcut again", || {
                call();
                let w = quick().unwrap();
                keep([w.frames, w.tabs[0].into()]);
            }),
            check("hidden at once, the keyboard back at the window", || {
                is(Phase::Hidden) && !quick().unwrap().keys && ordinary()[0].keys
            }),
            pause(1800),
            check("no frame for what was printed, no screen kept", || {
                let w = quick().unwrap();
                w.frames == kept(0) && w.screen.iter().all(|l| l.is_empty())
            }),
            act("the shortcut a third time", call),
            until("the same tab with what it printed meanwhile", || {
                is(Phase::Shown) && says(quick(), "made-42") && u64::from(quick_tabs()[0]) == kept(1)
            }),
            check("one tab", || quick_tabs().len() == 1),
            act("the menu item", || choose_menu("Window", "Quick Terminal")),
            until("it hides too", || is(Phase::Hidden)),
        ],
    )
}

// ---- 2 ----

fn the_keyboard_goes_back_where_it_was() -> Vec<Step> {
    then(
        started(),
        [
            act("a second tab in the window", || press("cmd+t")),
            until("in front", || tabs().len() == 2 && active() == tabs()[1]),
            act("the shortcut over the window", call),
            until("shown", ready),
            act("the shortcut", call),
            check("the window has its keyboard, the same tab", || ordinary()[0].keys && active() == tabs()[1]),
            act("another app", finder_front),
            until("in front", || front_app() == FINDER),
            act("the shortcut over it", call),
            until("shown", ready),
            check("the other app is still in front", || front_app() == FINDER),
            act("typing goes to the quick terminal", || type_text("echo over-$((3+4))\n")),
            until("printed", || says(quick(), "over-7")),
            act("the shortcut", call),
            check("hidden", || is(Phase::Hidden)),
            pause(300),
            check("the other app in front, no window of Ferma took the keyboard", || {
                front_app() == FINDER && !ordinary()[0].keys && !has_keyboard()
            }),
        ],
    )
}

// ---- 3 ----

fn what_is_typed_blindly_goes_where_it_should() -> Vec<Step> {
    then(
        started(),
        [
            act("the shortcut, and typing at once", || {
                call();
                assert!(quick_tabs().is_empty(), "its tab is there already: nothing is blind here");
                type_text("echo first-$((1+1)); ");
                type_text("echo second-$((2+2))\n");
            }),
            until("all of it in the new tab", || says(quick(), "first-2") && says(quick(), "second-4")),
            act("the shortcut, and typing at once", || {
                call();
                type_text("echo back-$((3+3))\n");
            }),
            until("in the window that was there before", || row_of("back-6").is_some()),
            act("the shortcut", call),
            until("shown", ready),
            check("none of it in the quick terminal", || !says(quick(), "back-6")),
            act("hidden, called and typed into while its tab comes", || {
                call();
                call();
                type_text("echo again-$((4+4))\n");
            }),
            until("into its tab", || says(quick(), "again-8")),
            act("a paste is typed too", || {
                call();
                call();
                set_clipboard("echo pasted-$((5+5))");
                app::with(|a| a.paste());
                type_text("\n");
            }),
            until("in order", || says(quick(), "pasted-10")),
        ],
    )
}

fn typed_blindly_starts_no_sleeping_command() -> Vec<Step> {
    // FR-SES-12: a pinned tab of a command waits for Enter after a new start of fermad.
    fn runs() -> usize {
        std::fs::read_to_string(home_file("runs")).unwrap_or_default().lines().count()
    }
    then(
        called(),
        [
            act("a command of its own, pinned", || {
                fermactl(&["new", "--", "/bin/sh", "-c", "echo run >> \"$HOME/runs\"; exec sleep 100"]);
            }),
            until("in the quick terminal: it is where the user is", || quick_tabs().len() == 2 && runs() == 1),
            act("pinned, the shell closed", || {
                let w = quick().unwrap();
                app::with_window(w.wid, |a| a.set_pinned(w.tabs[1], true));
                send_to(w.tabs[0], b"exit\n");
            }),
            until("alone", || quick().is_some_and(|w| w.tabs.len() == 1 && w.pinned == w.tabs)),
            // What a pin keeps goes to the disk in time.
            pause(1500),
            act("hidden, fermad killed", || {
                call();
                let socket = ferma_client::socket_path();
                let _ = Command::new("/usr/bin/pkill").arg("-9").arg("-f").arg(socket.as_os_str()).status();
            }),
            Step::Until(
                "the window with its button".into(),
                Box::new(|| banner_button("Start fermad").is_some()),
                Duration::from_secs(20),
            ),
            act("Start fermad", || {
                let (x, y) = banner_button("Start fermad").unwrap();
                click(wid(), x, y, 1);
            }),
            until("the window has its tab again, asleep", || quick().is_some_and(|w| w.asleep.len() == 1)),
            act("called, and Enter at once", || {
                call();
                type_text("\n");
            }),
            until("shown, waiting", || {
                quick().is_some_and(|w| w.quick == Some(Phase::Shown) && !w.screen.is_empty() && w.asleep.len() == 1)
            }),
            pause(700),
            check("the command did not start", || runs() == 1),
            act("Enter, seeing it", || type_text("\n")),
            until("now it runs", || runs() == 2),
        ],
    )
}

// ---- 4 ----

fn ten_presses_leave_it_hidden_with_one_tab() -> Vec<Step> {
    then(
        started(),
        [
            act("ten presses", || (0..10).for_each(|_| call())),
            pause(1500),
            check("hidden", || is(Phase::Hidden)),
            act("one more", call),
            until("shown", ready),
            check("one tab", || quick_tabs().len() == 1),
            check("fermad has no more", || fermactl(&["list", "--json"]).matches("\"id\"").count() == 2),
        ],
    )
}

// ---- 5 ----

/// With a second screen AppKit gives the keyboard back to the window that had it, some
/// milliseconds after the shortcut (`activeDisplayNotificationHandler`).
fn a_late_word_of_macos_does_not_hide_it() -> Vec<Step> {
    let back = || window(ordinary()[0].wid).makeKeyAndOrderFront(None);
    then(
        started(),
        [
            act("the shortcut, and the keyboard back at once", move || {
                call();
                back();
            }),
            until("it comes, with the keyboard", || is(Phase::Shown) && quick().unwrap().keys),
            pause(400),
            check("it stays", || is(Phase::Shown) && quick().unwrap().keys),
            act("the user goes to the other window", back),
            until("hidden", || is(Phase::Hidden)),
            check("the keyboard is there", || ordinary()[0].keys),
        ],
    )
}

fn it_hides_without_the_keyboard_unless_kept_open() -> Vec<Step> {
    use ferma_app::platform::testing::{close_other_window, other_window_key};
    then(
        called(),
        [
            act("the palette on it", || press("cmd+/")),
            until("open, the window stays", || quick().is_some_and(|w| w.palette.is_some() && w.shown)),
            act("Esc", || press("escape")),
            until("the palette closed, the window stays", || {
                quick().is_some_and(|w| w.palette.is_none() && w.shown && w.keys)
            }),
            act("a program at work", || type_text("sleep 100\n")),
            pause(700),
            act("Cmd+W asks", || press("cmd+w")),
            until("a sheet, the window stays", || quick().is_some_and(|w| w.sheet && w.shown) && !modal_open()),
            act("Cancel", || {
                let w = quick_window();
                let sheet = w.attachedSheet().unwrap();
                w.endSheet_returnCode(&sheet, 0);
            }),
            until("the sheet is gone, the window stays", || quick().is_some_and(|w| !w.sheet && w.shown && w.keys)),
            act("the keyboard elsewhere", other_window_key),
            until("hidden", || is(Phase::Hidden)),
            act("closed", close_other_window),
            until("the window has the keyboard", || ordinary()[0].keys),
            act("called, kept open", call),
            until("shown", || is(Phase::Shown)),
            until("the pin of its bar with its words", || quick().unwrap().keep_drawn == [true, true]),
            act("a click on it", || click_quick("keep")),
            until("pressed, and in the file", || {
                quick().unwrap().keep == Some(true) && config_text().contains("keep_open = true")
            }),
            act("the keyboard elsewhere", other_window_key),
            pause(500),
            check("it stays", || is(Phase::Shown) && !quick().unwrap().keys),
            act("the shortcut", call),
            check("takes the keyboard back", || is(Phase::Shown) && quick().unwrap().keys),
            act("the shortcut again", call),
            check("hides", || is(Phase::Hidden)),
            act("closed", close_other_window),
        ],
    )
}

// ---- 6 ----

fn it_stays_within_its_part_of_the_screen() -> Vec<Step> {
    fn frame() -> (f64, f64, f64, f64) {
        let f = quick_window().frame();
        (f.origin.x, f.origin.y, f.size.width, f.size.height)
    }
    fn free() -> (f64, f64, f64, f64) {
        let s: objc2::rc::Retained<NSScreen> = quick_window().screen().expect("a screen");
        let f = s.visibleFrame();
        (f.origin.x, f.origin.y, f.size.width, f.size.height)
    }
    let mut steps = called();
    for edge in ["top", "bottom", "left", "right"] {
        for percent in [20, 45, 100] {
            steps.push(act(&format!("{edge}, {percent} %"), move || {
                write(|_| {
                    format!(
                        "quick_terminal.enabled = true\nquick_terminal.edge = \"{edge}\"\nquick_terminal.length = \
                         {percent}\nquick_terminal.depth = {percent}\n{BASE}"
                    )
                });
            }));
            steps.push(until("at its edge, within the free part", move || {
                let ((x, y, w, h), (fx, fy, fw, fh)) = (frame(), free());
                let part = f64::from(percent) / 100.0;
                let near = |a: f64, b: f64| (a - b).abs() <= 1.0;
                let (len, dep) = if matches!(edge, "top" | "bottom") { ((w, fw), (h, fh)) } else { ((h, fh), (w, fw)) };
                x >= fx
                    && y >= fy
                    && x + w <= fx + fw
                    && y + h <= fy + fh
                    && near(len.0, (len.1 * part).max(if len.1 == fw { 320.0 } else { 160.0 }))
                    && near(dep.0, (dep.1 * part).max(if dep.1 == fw { 320.0 } else { 160.0 }))
                    && match edge {
                        "top" => near(y + h, fy + fh),
                        "bottom" => near(y, fy),
                        "left" => near(x, fx),
                        _ => near(x + w, fx + fw),
                    }
            }));
        }
    }
    then(
        steps,
        [
            act("back to the top edge", || {
                write(|_| format!("# mine\nquick_terminal.enabled = true\n{BASE}"));
            }),
            until("80 % wide", || (frame().2 - free().2 * 0.8).abs() <= 1.0),
            check("its free edges take the mouse, the rest is the terminal's", || {
                let v = quick_window().contentView().unwrap();
                let hit = |x: f64, y: f64| {
                    let p = objc2_foundation::NSPoint::new(x, y);
                    v.hitTest(p).is_some_and(|h| std::ptr::eq(&*h, &*v))
                };
                let (.., w, h) = frame();
                hit(w / 2.0, 1.0)
                    && hit(1.0, h / 2.0)
                    && hit(w - 1.0, h / 2.0)
                    && !hit(w / 2.0, h / 2.0)
                    && !hit(w / 2.0, h - 1.0)
            }),
            act("the lower edge pulled down, then a side one in", || {
                let (w, (.., width, height)) = (quick().unwrap().wid, frame());
                keep([width as u64, height as u64]);
                qt::drag_edge(w, (width / 2.0, 1.0), (0.0, -100.0));
                qt::drag_edge(w, (1.0, height / 2.0), (60.0, 0.0));
            }),
            check("deeper by as much, narrower on both sides", || {
                let ((x, _, w, h), (fx, _, fw, _)) = (frame(), free());
                (h - kept(1) as f64 - 100.0).abs() <= 1.0
                    && (w - kept(0) as f64 + 120.0).abs() <= 1.0
                    && (x + w / 2.0 - fx - fw / 2.0).abs() <= 1.0
            }),
            until("in the file, with the rest of it as it was", || {
                let t = config_text();
                let of = |key: &str| {
                    t.lines()
                        .find_map(|l| l.trim().strip_prefix(key)?.trim().strip_prefix('=')?.trim().parse::<f64>().ok())
                };
                let ((.., w, h), (.., fw, fh)) = (frame(), free());
                let near = |v: Option<f64>, part: f64| v.is_some_and(|v| (v - part * 100.0).abs() <= 0.51);
                let length = of("quick_terminal.length").or_else(|| of("length"));
                let depth = of("quick_terminal.depth").or_else(|| of("depth"));
                t.starts_with("# mine\n") && t.contains(BASE) && near(length, w / fw) && near(depth, h / fh)
            }),
            pause(300),
            check("the window stays as the mouse left it", || (frame().3 - kept(1) as f64 - 100.0).abs() <= 1.0),
        ],
    )
}

fn over_a_full_screen_app_it_begins_at_the_edge_of_the_screen() -> Vec<Step> {
    // Design, 4.1: there is no menu bar and no Dock there. macOS moved the window below the menu bar
    // all the same: over a full-screen app of the other screen it hung 30 points under the edge.
    fn whole() -> objc2_foundation::NSRect {
        quick_window().screen().expect("a screen").frame()
    }
    let mut steps = called();
    steps.extend([
        act("a window over the whole screen, as a full-screen app has", || cover_screen(quick().unwrap().wid)),
        until("it is there", screen_covered),
    ]);
    for edge in ["bottom", "left", "right", "top"] {
        steps.push(act(edge, move || {
            write(|_| {
                format!(
                    "{HERE}quick_terminal.edge = \"{edge}\"\nquick_terminal.length = 100\n\
                     quick_terminal.depth = 45\n{BASE}"
                )
            });
        }));
        steps.push(until("from edge to edge of the screen", move || {
            let (w, all) = (quick_window(), whole());
            let (f, s) = (w.frame(), w.screen().unwrap());
            // Nothing stands beside a notch.
            let notch = if s.safeAreaInsets().top > 0.0 { s.visibleFrame() } else { all };
            let top = notch.origin.y + notch.size.height;
            let near = |a: f64, b: f64| (a - b).abs() <= 1.0;
            let ends = |low: bool, high: bool, left: bool, right: bool| {
                (!low || near(f.origin.y, all.origin.y))
                    && (!high || near(f.origin.y + f.size.height, top))
                    && (!left || near(f.origin.x, all.origin.x))
                    && (!right || near(f.origin.x + f.size.width, all.origin.x + all.size.width))
            };
            match edge {
                "bottom" => ends(true, false, true, true),
                "left" => ends(true, true, true, false),
                "right" => ends(true, true, false, true),
                _ => ends(false, true, true, true),
            }
        }));
    }
    // Beside a notch the edge is below the menu bar already: there too macOS must not move it.
    steps.extend([
        act("put under the menu bar and shown again", || {
            let (w, all) = (quick_window(), whole());
            let mut f = w.frame();
            f.origin.y = all.origin.y + all.size.height - f.size.height;
            w.setFrame_display(f, true);
            w.orderFrontRegardless();
        }),
        pause(300),
        check("it stays where Ferma put it", || {
            let (f, all) = (quick_window().frame(), whole());
            (f.origin.y + f.size.height - all.origin.y - all.size.height).abs() <= 1.0
        }),
    ]);
    steps
}

/// As high as the screen (`whole`), or between the menu bar and the Dock.
fn stands(whole: bool) -> impl Fn() -> bool {
    move || {
        let w = quick_window();
        let (f, s) = (w.frame(), w.screen().unwrap());
        let (all, free) = (s.frame(), s.visibleFrame());
        let top = |r: objc2_foundation::NSRect| r.origin.y + r.size.height;
        let (low, high) = match whole {
            true if s.safeAreaInsets().top > 0.0 => (all.origin.y, top(free)),
            true => (all.origin.y, top(all)),
            false => (free.origin.y, top(free)),
        };
        (f.origin.y - low).abs() <= 1.0 && (top(f) - high).abs() <= 1.0
    }
}

fn kept_open_it_gives_way_to_the_menu_bar_of_another_space() -> Vec<Step> {
    // Design, 4.1, review: called over a full-screen app and kept open, it went with the user to a
    // desktop as it was, its tabs under the menu bar.
    then(
        called(),
        [
            act("at the left, as high as the screen, kept open", || {
                write(|_| {
                    format!(
                        "{HERE}quick_terminal.keep_open = true\nquick_terminal.edge = \"left\"\n\
                         quick_terminal.length = 100\n{BASE}"
                    )
                });
            }),
            until("between the menu bar and the Dock", stands(false)),
            act("a full-screen app", || cover_screen(quick().unwrap().wid)),
            until("it is there", screen_covered),
            act("the word of macOS about its Space", || qt::moved(false)),
            until("from edge to edge of the screen", stands(true)),
            // One word, and it comes first: an app that leaves full screen was still on the list of
            // windows then, for up to 150 ms.
            act("the word about the desktop", || qt::moved(false)),
            pause(100),
            check("nothing to do yet", stands(true)),
            act("the app leaves the screen", ferma_app::platform::testing::close_other_window),
            until("between the menu bar and the Dock again", stands(false)),
            check("still there", || is(Phase::Shown)),
        ],
    )
}

fn called_as_a_full_screen_app_leaves_it_finds_its_place() -> Vec<Step> {
    // Design, 4.1, review: the word about the desktop comes while it is hidden, and the app is still
    // on the list of windows as it is called.
    then(
        called(),
        [
            act("at the left, as high as the screen", || {
                write(|_| format!("{HERE}quick_terminal.edge = \"left\"\nquick_terminal.length = 100\n{BASE}"));
            }),
            until("between the menu bar and the Dock", stands(false)),
            act("hidden, under a full-screen app", || {
                cover_screen(quick().unwrap().wid);
                call();
            }),
            until("so it is", || screen_covered() && is(Phase::Hidden)),
            act("the word about the desktop, and it is called", || {
                qt::moved(false);
                call();
                assert!(stands(true)(), "the app is there still");
            }),
            act("the app leaves the screen", ferma_app::platform::testing::close_other_window),
            until("between the menu bar and the Dock", stands(false)),
            check("shown", || is(Phase::Shown)),
        ],
    )
}

// ---- 7 ----

fn ferma_goes_on_without_ordinary_windows() -> Vec<Step> {
    then(
        started(),
        [
            act("the last tab of the last window closed", || press("cmd+w")),
            until("no window on the screen", || shown().is_empty()),
            pause(500),
            check("Ferma goes on", || !app::quitting()),
            act("the shortcut", call),
            until("the quick terminal alone", || ready() && ordinary().iter().all(|w| !w.shown)),
            act("its only tab closed", || press("cmd+w")),
            until("it hides", || is(Phase::Hidden) && quick_tabs().is_empty()),
            pause(500),
            check("Ferma goes on, no window came", || !app::quitting() && shown().is_empty()),
            act("the shortcut", call),
            until("a new shell", ready),
            act("a click on the Dock icon: macOS sees the quick terminal", || app::reopen(true)),
            until("an ordinary window with a shell", || ordinary().iter().any(|w| w.shown && w.tabs.len() == 1)),
            act("Cmd+Q", quit),
            until("quits", app::quitting),
            check("without a question", || !modal_open()),
        ],
    )
}

fn turned_off_ferma_quits_as_before() -> Vec<Step> {
    vec![
        until("the first tab", || tabs().len() == 1),
        pause(1200),
        check("no menu item", || {
            let mtm = objc2::MainThreadMarker::new().unwrap();
            let menu = objc2_app_kit::NSApplication::sharedApplication(mtm).windowsMenu().unwrap();
            menu.itemWithTitle(&objc2_foundation::NSString::from_str("Quick Terminal")).is_some_and(|i| i.isHidden())
        }),
        act("the call of a shortcut nobody registered", call),
        check("nothing comes", || quick().is_none()),
        act("Cmd+W", || press("cmd+w")),
        until("Ferma quits", app::quitting),
    ]
}

// ---- 8 ----

fn it_is_never_taken_for_an_ordinary_window() -> Vec<Step> {
    then(
        called(),
        [
            act("work in it, hidden", || {
                type_text("sleep 100\n");
                call();
            }),
            pause(700),
            check("no chip in the window: it is not the background", || ordinary()[0].chip.is_none()),
            until("in the list of all sessions, named by its place", || {
                let rows = sessions_of(&ordinary()[0]);
                rows.iter().any(|r| r.contains("in quick terminal"))
                    && !rows.iter().any(|r| r.contains("in background"))
            }),
            act("the search of tabs", || press("cmd+p")),
            until("there too", || {
                let rows = ordinary()[0].palette_lines.clone().unwrap_or_default();
                rows.iter().any(|r| r.contains("in quick terminal"))
            }),
            act("Esc", || press("escape")),
            act("the window hidden, Show Ferma", || {
                let w = ordinary()[0].wid;
                app::with_window(w, |a| a.hide_window());
                app::show_ferma();
            }),
            until("the ordinary window comes, not the quick terminal", || {
                ordinary()[0].shown && is(Phase::Hidden) && ordinary().len() == 1
            }),
            act("a second window, then Merge All in the quick terminal", || {
                app::open_new_window(0);
            }),
            until("two", || ordinary().iter().filter(|w| w.shown && w.tabs.len() == 1).count() == 2),
            act("called", call),
            until("shown", || is(Phase::Shown) && quick().unwrap().keys),
            act("Window → Merge All Windows", app::merge_all),
            until("one ordinary window with both tabs", || {
                ordinary().iter().filter(|w| w.shown).count() == 1
                    && ordinary().iter().any(|w| w.shown && w.tabs.len() == 2)
            }),
            check("the quick terminal has its own", || quick_tabs().len() == 1),
            act("Cmd+N in it", || {
                call();
                call();
                press("cmd+n");
            }),
            until("an ordinary window, the quick terminal hides", || {
                ordinary().iter().filter(|w| w.shown).count() == 2 && is(Phase::Hidden)
            }),
            act("its tab chosen in a list of another window", || {
                let s = quick_tabs()[0];
                let w = ordinary().iter().find(|w| w.shown).unwrap().wid;
                app::bring_or_focus(w, s);
            }),
            until("shown where it is", || is(Phase::Shown) && quick_tabs().len() == 1),
            check("not moved", || ordinary().iter().all(|w| !w.tabs.contains(&quick_tabs()[0]))),
            act("a second tab in it, at work, closed: Keep in Background", || press("cmd+t")),
            until("two tabs", || quick_tabs().len() == 2 && ready()),
            act("at work", || type_text("sleep 101\n")),
            pause(700),
            act("Keep Tab in Background", || {
                let w = quick().unwrap();
                app::keep_in_background(w.wid, w.active);
            }),
            until("in the background as any other", || {
                quick_tabs().len() == 1 && ordinary().iter().any(|w| w.shown && w.chip.is_some())
            }),
        ],
    )
}

fn new_tabs_of_others_go_where_they_went_before() -> Vec<Step> {
    // `fermactl new` puts a tab where the user is; the quick terminal, hidden, is not it.
    fn made() -> u32 {
        fermactl(&["new"]).trim().parse().unwrap_or_else(|_| fermactl(&["list"]).lines().count() as u32)
    }
    then(
        called(),
        [
            act("fermactl new while it is in front", || {
                made();
            }),
            until("in it", || quick_tabs().len() == 2 && tabs().len() == 1),
            act("hidden, fermactl new", || {
                call();
                made();
            }),
            until("in the ordinary window", || tabs().len() == 2 && quick_tabs().len() == 2),
            act("fermactl focus names its tab", || {
                let id = quick_tabs()[0].to_string();
                fermactl(&["focus", &id]);
            }),
            until("it shows that tab", || is(Phase::Shown) && quick().is_some_and(|w| w.active == w.tabs[0])),
        ],
    )
}

// ---- 10 ----

fn a_restarted_fermad_gives_it_its_tabs_again() -> Vec<Step> {
    then(
        called(),
        [
            act("a program that rings later, hidden", || {
                type_text("sleep 6; printf 'late\\a\\n'; sleep 100\n");
            }),
            pause(500),
            act("hidden", || {
                call();
                keep(quick_tabs().into_iter().map(u64::from));
            }),
            act("fermad hands over to itself", || {
                let path = std::env::var("FERMA_DAEMON").unwrap();
                let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
                c.send(&ferma_proto::Msg::Upgrade { path: &path }).unwrap();
            }),
            pause(3000),
            check("the same tab, hidden", || is(Phase::Hidden) && quick_tabs() == [kept(0) as u32]),
            until("its bell is heard though it is hidden", || {
                sessions_of(&ordinary()[0]).iter().any(|r| r.contains("waiting") && r.contains("in quick terminal"))
            }),
            act("called", call),
            until("the program went on", || quick().is_some_and(|w| w.screen.iter().any(|l| l.starts_with("late")))),
        ],
    )
}

// ---- 11 ----

fn tabs_move_into_it_and_out_again() -> Vec<Step> {
    then(
        started(),
        [
            act("a mark in the only tab of the window, pinned, at work", || {
                type_text("echo mark-$((6+6)); sleep 100\n");
                app::later(|a| a.set_pinned(a.tab_ids()[0], true));
            }),
            until("printed", || row_of("mark-12").is_some() && pinned().len() == 1),
            act("the menu of the tab", || {
                keep([tabs()[0].into()]);
                right_click_tab(0);
            }),
            until("it", || !overview::last_menu().is_empty()),
            act("Move Tab to Quick Terminal", || choose_item("Move Tab to Quick Terminal")),
            until("in the quick terminal with all it had", || {
                quick().is_some_and(|w| {
                    w.quick == Some(Phase::Shown)
                        && w.tabs == [kept(0) as u32]
                        && w.pinned == w.tabs
                        && w.keys
                        && w.screen.iter().any(|l| l == "mark-12")
                })
            }),
            until("the ordinary window closed with its last tab", || ordinary().iter().all(|w| !w.shown)),
            check("Ferma goes on", || !app::quitting()),
            act("the menu of the tab there", || {
                let w = quick().unwrap();
                let (_, x0, x1, _) = w.bar[0];
                let right = objc2_app_kit::NSEventType::RightMouseDown;
                overview::forget_menu();
                ferma_app::platform::testing::mouse(w.wid, (x0 + x1) / 2.0, w.bar_h / 2.0, right, 1, Flags::empty());
            }),
            until("out of it, not into it", || {
                let m = overview::last_menu();
                m.contains(&"Move Tab to New Window".to_string())
                    && !m.contains(&"Move Tab to Quick Terminal".to_string())
            }),
            act("Move Tab to New Window", || choose_item("Move Tab to New Window")),
            until("an ordinary window with it, the quick terminal hides", || {
                is(Phase::Hidden)
                    && ordinary().iter().any(|w| {
                        w.shown
                            && w.tabs == [kept(0) as u32]
                            && w.pinned == w.tabs
                            && w.screen.iter().any(|l| l == "mark-12")
                    })
            }),
        ],
    )
}

fn a_tab_dropped_on_its_bar_goes_into_it() -> Vec<Step> {
    then(
        then(vec![act("kept open", || write(|t| format!("quick_terminal.keep_open = true\n{t}")))], called()),
        [
            act("a second tab in the window", || {
                app::with_window(ordinary()[0].wid, |a| a.new_tab());
            }),
            until("two tabs", || ordinary()[0].tabs.len() == 2),
            act("dropped on the quick terminal's bar", || {
                let w = quick().unwrap();
                let (_, x0, _, _) = w.bar[0];
                let scale = quick_window().backingScaleFactor();
                let f = quick_window().frame();
                let at = objc2_foundation::NSPoint::new(
                    f.origin.x + f64::from(x0) / scale + 4.0,
                    f.origin.y + f.size.height - 10.0,
                );
                let from = ordinary()[0].clone();
                keep([from.tabs[1].into()]);
                app::drop_tab(from.wid, from.tabs[1], at, quick_window().windowNumber());
            }),
            until("there, first", || quick_tabs().first() == Some(&(kept(0) as u32)) && quick_tabs().len() == 2),
            check("no window more", || ordinary().iter().filter(|w| w.shown).count() == 1),
        ],
    )
}

// ---- 12 ----

fn turned_off_it_gives_its_tabs_to_an_ordinary_window() -> Vec<Step> {
    then(
        called(),
        [
            act("a program at work, another tab", || {
                type_text("echo here-$((7+7)); sleep 100\n");
            }),
            until("printed", || says(quick(), "here-14")),
            act("Settings, the box unticked", || {
                keep([quick_tabs()[0].into()]);
                app::later_settings(|a| a.show_settings(Some(2)));
            }),
            until("Settings open at an ordinary window, the quick terminal hides", || {
                ordinary()[0].settings_open && is(Phase::Hidden)
            }),
            act("the box unticked", || {
                app::later_settings(|a| {
                    a.settings_debug_set("quick", "off");
                });
            }),
            until("its tab is in the window, at work, and no shell more", || {
                quick().is_none()
                    && ordinary()[0].tabs.len() == 2
                    && ordinary()[0].tabs.contains(&(kept(0) as u32))
                    && fermactl(&["list", "--json"]).matches("\"id\"").count() == 2
            }),
            check("the file says so, Settings stay in front", || {
                config_text().contains("enabled = false") && front_title().as_deref() == Some("Settings")
            }),
            check("Hide Ferma is about all of it", || !hide_is_about_it()),
            act("the box ticked again", || {
                app::later_settings(|a| {
                    a.settings_debug_set("quick", "on");
                });
            }),
            until("on", qt::is_on),
            act("the shortcut", call),
            until("a new shell", || ready() && quick_tabs().len() == 1),
        ],
    )
}

fn turned_off_with_no_window_on_the_screen() -> Vec<Step> {
    then(
        called(),
        [
            act("a program at work; the ordinary window closed", || {
                type_text("echo here-$((7+7)); sleep 100\n");
            }),
            until("printed", || says(quick(), "here-14")),
            act("its last tab ends", || {
                keep([quick_tabs()[0].into()]);
                send_to(tabs()[0], b"exit\n");
            }),
            until("no ordinary window", || ordinary().iter().all(|w| !w.shown)),
            act("turned off in the file", || write(|t| t.replace("enabled = true", "enabled = false"))),
            until("its tab in an ordinary window on the screen", || {
                quick().is_none()
                    && ordinary()
                        .iter()
                        .any(|w| w.shown && w.tabs == [kept(0) as u32] && w.screen.iter().any(|l| l == "here-14"))
            }),
            check("no shell more", || fermactl(&["list", "--json"]).matches("\"id\"").count() == 1),
            check("Ferma goes on", || !app::quitting()),
        ],
    )
}

fn a_typo_in_the_file_turns_nothing_off() -> Vec<Step> {
    then(
        called(),
        [
            act("a typo in the name of the key", || {
                keep([quick_tabs()[0].into()]);
                write(|t| t.replace("enabled", "enabeld"));
            }),
            until("told", || ordinary()[0].banner.as_ref().is_some_and(|b| b.contains("enabeld"))),
            check("still on, with its tab", || qt::is_on() && quick_tabs() == [kept(0) as u32]),
            act("right again, an unknown key beside it", || {
                write(|t| format!("no_such_key = 1\n{}", t.replace("enabeld = true", "enabled = false")));
            }),
            until("off: what is read of it holds", || !qt::is_on() && quick().is_none()),
            until("its tab in the window", || ordinary()[0].tabs.contains(&(kept(0) as u32))),
        ],
    )
}

// ---- 14 ----

fn a_question_on_it_is_a_sheet_that_holds_nothing_up() -> Vec<Step> {
    fn sheet() -> bool {
        quick().is_some_and(|w| w.sheet)
    }
    then(
        called(),
        [
            act("a program at work", || type_text("sleep 100\n")),
            pause(700),
            act("Cmd+W", || press("cmd+w")),
            until("a sheet with the keyboard", || sheet() && quick().unwrap().keys && !modal_open()),
            act("the shortcut", call),
            check("it hides, the question with it", || is(Phase::Hidden) && !sheet()),
            act("called again", call),
            until("shown, its tab alive, no question", || is(Phase::Shown) && !sheet() && quick_tabs().len() == 1),
            act("Cmd+W, then Cmd+Q", || {
                press("cmd+w");
            }),
            until("the first question", sheet),
            act("Cmd+Q", quit),
            until("the second in its place", || {
                sheet() && {
                    let s = quick_window().attachedSheet().unwrap();
                    texts(&s.contentView().unwrap()).iter().any(|t| t == "Quit Ferma?")
                }
            }),
            act("Cancel", || {
                let w = quick_window();
                w.endSheet_returnCode(&w.attachedSheet().unwrap(), 0);
            }),
            until("nothing ends", || !sheet() && !app::quitting()),
            act("Cmd+Q once more", quit),
            until("asks again", sheet),
            act("Cancel", || {
                let w = quick_window();
                w.endSheet_returnCode(&w.attachedSheet().unwrap(), 0);
            }),
            until("gone", || !sheet()),
            act("a program at work in the window, too", || {
                call();
                type_text("sleep 101\n");
            }),
            pause(700),
            act("the question on the quick terminal", || {
                call();
                press("cmd+w");
            }),
            until("asked", sheet),
            act("a tab of the window closed meanwhile", || {
                app::with_window(ordinary()[0].wid, |a| a.close_tab(false));
            }),
            until("that question in its place, once", || modal_or_sheet() && fermactl_lists(2)),
            act("Cancel", || {
                if modal_open() {
                    answer_modal_button(2);
                } else {
                    let w = quick_window();
                    w.endSheet_returnCode(&w.attachedSheet().unwrap(), 0);
                }
            }),
            until("no question", || !modal_open() && !sheet()),
            act("Close on the sheet closes the tab", || {
                if !is(Phase::Shown) {
                    call();
                }
            }),
            until("shown", || is(Phase::Shown) && quick().unwrap().keys),
            act("Cmd+W", || press("cmd+w")),
            until("asked", sheet),
            act("Close", || assert!(answer_sheet(quick().unwrap().wid, true))),
            until("the tab ended, the window hides", || quick_tabs().is_empty() && is(Phase::Hidden)),
        ],
    )
}

fn modal_or_sheet() -> bool {
    modal_open() || quick().is_some_and(|w| w.sheet)
}

fn fermactl_lists(n: usize) -> bool {
    fermactl(&["list", "--json"]).matches("\"id\"").count() == n
}

/// The texts of a window, for which question it asks.
fn texts(v: &objc2_app_kit::NSView) -> Vec<String> {
    let mut out: Vec<String> = v.subviews().iter().flat_map(|s| texts(&s)).collect();
    if let Some(f) = v.downcast_ref::<objc2_app_kit::NSTextField>() {
        out.push(f.stringValue().to_string());
    }
    out
}

fn a_question_elsewhere_is_shown_by_the_shortcut() -> Vec<Step> {
    then(
        started(),
        [
            act("a program at work", || type_text("sleep 100\n")),
            pause(700),
            act("Cmd+W asks", || press("cmd+w")),
            until("a dialog", modal_open),
            check("Hide Ferma can be chosen", || {
                let bar =
                    objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap()).mainMenu();
                let ferma = bar.unwrap().itemAtIndex(0).unwrap().submenu().unwrap();
                ferma.update();
                ferma.itemArray().iter().any(|i| i.title().to_string() == "Hide Ferma" && i.isEnabled())
            }),
            act("another app in front", finder_front),
            until("in front", || front_app() == FINDER),
            act("the shortcut", call),
            until("the dialog in front, not the quick terminal", || {
                let mtm = objc2::MainThreadMarker::new().unwrap();
                let ns = objc2_app_kit::NSApplication::sharedApplication(mtm);
                ns.isActive() && ns.modalWindow().is_some_and(|w| w.isKeyWindow()) && quick().is_none()
            }),
            act("Cancel", || answer_modal_button(2)),
            until("answered", || !modal_open()),
        ],
    )
}

// ---- 15 ----

fn a_fermad_that_is_not_there_is_started() -> Vec<Step> {
    then(
        started(),
        [
            act("fermad killed", || {
                let socket = ferma_client::socket_path();
                let _ = Command::new("/usr/bin/pkill").arg("-9").arg("-f").arg(socket.as_os_str()).status();
            }),
            pause(300),
            act("the shortcut", call),
            until("the window is there soon, whatever comes", || is(Phase::Shown)),
            Step::Until("a shell".into(), Box::new(ready), Duration::from_secs(20)),
        ],
    )
}

fn a_shell_that_does_not_start_leaves_its_card() -> Vec<Step> {
    // More than macOS takes for one program: no process, no tab.
    fn too_long() -> String {
        format!("command = [\"/bin/sh\", \"-c\", \"{}\"]", "x".repeat(1 << 21))
    }
    const SHELL: &str = "command = [\"/bin/sh\"]";
    then(
        started(),
        [
            act("a command that is not there", || {
                write(|t| t.replace(SHELL, "command = [\"/no/such/shell\"]"));
            }),
            pause(500),
            act("the shortcut", call),
            until("the window with a tab that says why", || {
                quick().is_some_and(|w| {
                    w.quick == Some(Phase::Shown) && w.screen.iter().any(|l| l.contains("/no/such/shell"))
                })
            }),
            act("Cmd+W", || press("cmd+w")),
            until("hidden, no tab", || is(Phase::Hidden) && quick_tabs().is_empty()),
            act("a command that cannot start", || {
                write(|t| t.replace("command = [\"/no/such/shell\"]", &too_long()));
            }),
            pause(700),
            act("the shortcut, and typing", || {
                call();
                type_text("echo nothing\n");
            }),
            until("the window with a card", || {
                quick().is_some_and(|w| {
                    w.quick == Some(Phase::Shown)
                        && w.keys
                        && w.banner.is_some_and(|b| b.contains("cannot start the shell"))
                })
            }),
            pause(400),
            check("it stays, without a tab", || is(Phase::Shown) && quick_tabs().is_empty()),
            act("typed with the card on it, then Cmd+T with the shell right again", || {
                type_text("echo nothing\n");
                write(|t| t.replace(&too_long(), SHELL));
            }),
            pause(500),
            act("Cmd+T", || press("cmd+t")),
            until("a shell", ready),
            pause(400),
            check("what was typed for no tab is not in it", || {
                !quick().unwrap().screen.iter().any(|l| l.contains("nothing"))
            }),
            act("Cmd+W", || press("cmd+w")),
            until("hidden, no tab", || is(Phase::Hidden) && quick_tabs().is_empty()),
            act("a command that cannot start", || write(|t| t.replace(SHELL, &too_long()))),
            pause(700),
            act("the shortcut, and typing", || {
                call();
                type_text("echo nothing\n");
            }),
            until("the window with a card", || {
                quick().is_some_and(|w| w.banner.is_some_and(|b| b.contains("cannot start the shell")))
            }),
            act("the shell is right again; hidden, called", || {
                write(|t| t.replace(&too_long(), SHELL));
                call();
            }),
            pause(500),
            act("called", call),
            until("a shell, without what was typed for the other", || {
                ready() && !quick().unwrap().screen.iter().any(|l| l.contains("nothing"))
            }),
        ],
    )
}

// ---- 5.10, 5.11, 5.9 ----

fn a_new_shortcut_is_taken_as_it_is_pressed() -> Vec<Step> {
    fn told() -> [String; 3] {
        app::quick_settings_told().unwrap_or_default()
    }
    fn wait() {
        app::later_settings(|a| a.settings_debug_set("quick_shortcut", ""));
    }
    then(
        started(),
        [
            act("Settings → Keyboard", || app::later_settings(|a| a.show_settings(Some(2)))),
            until("the shortcut in force", || told()[0].starts_with('⌥') && told()[1].starts_with("Click")),
            act("a press of the field", wait),
            until("it waits", || told()[0] == "Press keys…" && told()[1].starts_with("Esc")),
            act("Cmd+T", || press_in_settings(17, "t", Flags::Command)),
            until("taken, and said by what", || told()[2] == "⌘T is New Tab in Ferma."),
            check("no tab was opened, it waits on", || tabs().len() == 1 && told()[0] == "Press keys…"),
            act("Cmd+Option+→", || press_in_settings(124, "\u{F703}", Flags::Command | Flags::Option)),
            until("taken as well (FR-TAB-4)", || told()[2] == "⌥⌘→ is Next Tab in Ferma."),
            act("a plain letter", || press_in_settings(17, "t", Flags::empty())),
            until("not without Cmd, Ctrl or Option", || told()[2].starts_with("Add ⌘")),
            act("Esc", || press_in_settings(53, "\u{1b}", Flags::empty())),
            until("the old one stays", || told()[0].starts_with('⌥') && told()[2].starts_with("The key below Esc")),
            check("nothing in the file", || !config_text().contains("shortcut")),
            act("waits again", wait),
            until("it waits", || told()[0] == "Press keys…"),
            act("Ctrl+Option+F5", || press_in_settings(96, "\u{F708}", Flags::Control | Flags::Option)),
            until("taken, in the file", || told()[0] == "⌃⌥F5" && config_text().contains("\"ctrl+alt+f5\"")),
            check("the menu and the old call go on", qt::is_on),
        ],
    )
}

fn the_first_call_says_how_it_goes_away() -> Vec<Step> {
    then(
        called(),
        [
            check("told, with the sign of its key", || {
                quick().unwrap().banner.is_some_and(|b| b.starts_with("Press ⌥") && b.contains("again to hide"))
            }),
            act("hidden and called", || {
                call();
                call();
            }),
            until("shown", ready),
        ],
    )
}

fn its_settings_apply_at_once() -> Vec<Step> {
    then(
        called(),
        [
            act("Settings from the quick terminal", || app::later_settings(|a| a.show_settings(Some(2)))),
            until("Settings", || ordinary()[0].settings_open),
            act("kept open, called back", || {
                app::later_settings(|a| {
                    a.settings_debug_set("quick_keep_open", "on");
                });
                call();
            }),
            until("shown", || is(Phase::Shown)),
            act("Left edge, 30 % wide, 90 % high", || {
                app::later_settings(|a| {
                    a.settings_debug_set("quick_edge", "Left edge");
                });
                app::later_settings(|a| {
                    a.settings_debug_set("quick_width", "30");
                    a.settings_debug_set("quick_height", "90");
                });
            }),
            until("it moved there at once", || {
                let (f, s) = (quick_window().frame(), quick_window().screen().unwrap().visibleFrame());
                (f.origin.x - s.origin.x).abs() <= 1.0
                    && (f.size.width - (s.size.width * 0.3).max(320.0)).abs() <= 1.0
                    && (f.size.height - s.size.height * 0.9).abs() <= 1.0
            }),
            check("length is along the edge in the file", || {
                let t = config_text();
                t.contains("length = 90") && t.contains("depth = 30") && t.contains("edge = \"left\"")
            }),
        ],
    )
}

// ---- found by the review ----

fn settings_have_keys() -> bool {
    let ns = objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
    ns.keyWindow()
        .is_some_and(|w| ordinary()[0].settings_open && !w.title().to_string().contains(" — ") && !ordinary()[0].keys)
}

/// `fermactl focus` and a click on a notification, whether or not the quick terminal is on.
fn a_tab_asked_for_comes_over_the_settings() -> Vec<Step> {
    vec![
        until("the window", prompt),
        act("a second tab", || {
            keep([tabs()[0].into()]);
            press("cmd+t");
        }),
        until("in front", || tabs().len() == 2 && active() == tabs()[1]),
        act("Settings", || app::later_settings(|a| a.show_settings(None))),
        until("they have the keyboard", settings_have_keys),
        act("the first tab is asked for", || app::focus_anywhere(kept(0) as u32)),
        until("its window has the keyboard", || active() == kept(0) as u32 && ordinary()[0].keys),
    ]
}

/// The window is minimized: in the Dock, or beside the others with Stage Manager, where macOS does
/// not call it minimized and nothing has to bring it back.
fn turned_off_in_settings_leaves_the_keyboard_there() -> Vec<Step> {
    then(
        called(),
        [
            act("the window minimized", || {
                keep([quick_tabs()[0].into()]);
                window(ordinary()[0].wid).miniaturize(None);
            }),
            pause(1000),
            act("Settings", || {
                app::later_settings(|a| a.show_settings(Some(2)));
            }),
            until("they have the keyboard", settings_have_keys),
            act("turned off there", || app::later_settings(|a| a.settings_debug_set("quick", "off"))),
            until("the window is back with its tab", || {
                quick().is_none()
                    && !window(ordinary()[0].wid).isMiniaturized()
                    && ordinary()[0].tabs.contains(&(kept(0) as u32))
            }),
            pause(400),
            check("the keyboard stays at Settings", settings_have_keys),
        ],
    )
}

fn cmd_h_hides_it_alone() -> Vec<Step> {
    let visible = || window(ordinary()[0].wid).isVisible();
    then(
        called(),
        [
            act("Cmd+H", || press("cmd+h")),
            until("hidden", || is(Phase::Hidden)),
            pause(300),
            check("the window is still there, with the keyboard", move || visible() && ordinary()[0].keys),
            act("the shortcut", call),
            until("shown", ready),
            act("a program at work", || type_text("sleep 100\n")),
            pause(700),
            act("Cmd+W asks", || press("cmd+w")),
            until("a sheet", || quick().is_some_and(|w| w.sheet)),
            act("Cmd+H", || press("cmd+h")),
            until("hidden with its question", || quick().is_some_and(|w| w.quick == Some(Phase::Hidden) && !w.sheet)),
            pause(300),
            check("the window is still there", visible),
            act("Cmd+H in the window", || press("cmd+h")),
            until("Ferma is hidden", || {
                objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap()).isHidden()
            }),
        ],
    )
}

/// FR-VT-4, mode 1004.
fn a_program_in_it_is_told_of_the_focus() -> Vec<Step> {
    let told = |what: &'static str| move || quick().is_some_and(|w| w.screen.iter().any(|l| l == what));
    then(
        called(),
        [
            act("a program that asks for it", || type_text("printf '\\033[?1004h'; exec cat\n")),
            pause(700),
            act("the shortcut twice", || {
                call();
                call();
            }),
            until("told it left and came", told("^[[O^[[I")),
            // The user goes on: what comes right after the shortcut is not theirs.
            pause(300),
            act("another window has the keyboard", || window(ordinary()[0].wid).makeKeyAndOrderFront(None)),
            until("hidden", || is(Phase::Hidden)),
            act("the shortcut", call),
            until("told once each time", told("^[[O^[[I^[[O^[[I")),
        ],
    )
}

/// 6.2: an editor in front, the file saved, the shortcut.
fn the_shortcut_reads_the_settings_first() -> Vec<Step> {
    let save =
        |from: &'static str, to: &'static str| std::fs::write(config_file(), config_text().replace(from, to)).unwrap();
    then(
        called(),
        [
            act("hidden, another shortcut in the file", move || {
                call();
                save("enabled = true", "enabled = true\nquick_terminal.shortcut = \"cmd+t\"");
                call();
            }),
            until("shown, and the shortcut is refused", || {
                is(Phase::Shown) && ordinary()[0].banner.as_ref().is_some_and(|b| b.contains("New Tab"))
            }),
            act("hidden, turned off in the file", move || {
                call();
                save("enabled = true", "enabled = false");
                call();
            }),
            until("off", || quick().is_none() && !qt::is_on()),
        ],
    )
}

/// Ferma is the app in front, with this window.
fn come_with(wid: usize) {
    let ns = objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
    #[allow(deprecated)]
    ns.activateIgnoringOtherApps(true);
    window(wid).makeKeyAndOrderFront(None);
}

/// A click on the notification of its tab, which macOS then brings Ferma forward for.
fn click_its_notification() {
    let w = quick().unwrap();
    let run = app::with_window(w.wid, |a| a.run().to_string()).unwrap();
    app::focus_told(w.tabs[0], &run);
}

fn hidden_behind_another_app() -> [Step; 2] {
    [
        act("hidden, another app in front", || {
            if is(Phase::Shown) {
                call();
            }
            finder_front();
        }),
        until("in front", || front_app() == FINDER),
    ]
}

/// macOS brings Ferma forward for the click, before or after it says who was clicked, and may go
/// to the Space of its window for that.
fn a_click_on_its_notification_shows_it_for_good() -> Vec<Step> {
    let stays = || check("it stays", || is(Phase::Shown) && quick().unwrap().keys);
    let mut steps = called();
    steps.extend(hidden_behind_another_app());
    steps.extend([
        act("the click, and macOS goes to another Space", || {
            click_its_notification();
            qt::moved(false);
        }),
        until("shown", || is(Phase::Shown)),
        pause(300),
        stays(),
    ]);
    steps.extend(hidden_behind_another_app());
    steps.extend([
        act("the click, and a window of Ferma gets the keyboard", || {
            click_its_notification();
            come_with(ordinary()[0].wid);
        }),
        until("the keyboard is back", || quick().unwrap().keys),
        act("the window gets it again", || come_with(ordinary()[0].wid)),
        pause(50),
        act("and the Space of that window comes", || qt::moved(false)),
        pause(300),
        stays(),
    ]);
    steps
}

/// The mouse pressed on the title of the ordinary window, as from the window server.
fn press_on_the_window() {
    let w = window(ordinary()[0].wid);
    let ns = objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
    let at = objc2_foundation::NSPoint::new(w.frame().size.width / 2.0, w.frame().size.height - 4.0);
    for kind in [objc2_app_kit::NSEventType::LeftMouseDown, objc2_app_kit::NSEventType::LeftMouseUp] {
        let e = objc2_app_kit::NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, at, Flags::empty(), objc2_foundation::NSProcessInfo::processInfo().systemUptime(), w.windowNumber(), None, 0, 1, 1.0,
        );
        ns.postEvent_atStart(&e.unwrap(), false);
    }
}

/// What macOS does on its own is undone for a second; what the user does is not.
fn after_a_click_on_its_notification_the_user_chooses() -> Vec<Step> {
    let mut steps = called();
    for (what, choice) in [
        ("the user clicks the window", press_on_the_window as fn()),
        ("Settings", || app::later_settings(|a| a.show_settings(None))),
        ("a new window", || app::open_new_window(0)),
    ] {
        steps.extend(hidden_behind_another_app());
        steps.extend([
            act("the click, and Ferma comes forward", || {
                click_its_notification();
                come_with(ordinary()[0].wid);
            }),
            until("shown, with the keyboard", || is(Phase::Shown) && quick().unwrap().keys),
            act(what, choice),
            until("it hides", || is(Phase::Hidden)),
            pause(300),
            check("the keyboard is where the user went", || is(Phase::Hidden) && !quick().unwrap().keys),
        ]);
    }
    steps
}

fn turned_off_with_no_window_settings_keep_the_keyboard() -> Vec<Step> {
    then(
        called(),
        [
            act("the last tab of the window ends", || {
                keep([quick_tabs()[0].into()]);
                send_to(tabs()[0], b"exit\n");
            }),
            until("no ordinary window", || ordinary().iter().all(|w| !w.shown)),
            act("Settings", || app::later_settings(|a| a.show_settings(Some(2)))),
            until("they have the keyboard", settings_have_keys),
            act("turned off there", || app::later_settings(|a| a.settings_debug_set("quick", "off"))),
            until("its tab in a window on the screen", || {
                quick().is_none() && ordinary()[0].shown && ordinary()[0].tabs.contains(&(kept(0) as u32))
            }),
            pause(400),
            check("the keyboard stays at Settings", settings_have_keys),
            act("the tab is asked for", || app::focus_anywhere(kept(0) as u32)),
            until("the terminal has the keyboard", || ordinary()[0].keys),
        ],
    )
}

fn hide_is_about_it() -> bool {
    let bar = objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap()).mainMenu();
    let ferma = bar.unwrap().itemAtIndex(0).unwrap().submenu().unwrap();
    let hide = ferma.itemWithTitle(&objc2_foundation::NSString::from_str("Hide Ferma")).unwrap();
    hide.action() == Some(objc2::sel!(hideFerma:))
}

fn cmd_h_after_a_sheet_got_the_keyboard_back() -> Vec<Step> {
    let sheet = || quick_window().attachedSheet().unwrap();
    then(
        called(),
        [
            act("a program at work", || type_text("sleep 100\n")),
            pause(700),
            act("Cmd+W asks", || press("cmd+w")),
            until("a sheet", || quick().is_some_and(|w| w.sheet)),
            act("the ordinary window has the keyboard", || window(ordinary()[0].wid).makeKeyAndOrderFront(None)),
            pause(300),
            act("the sheet again", move || sheet().makeKeyAndOrderFront(None)),
            until("it has the keyboard", move || sheet().isKeyWindow()),
            check("Hide Ferma is about it", hide_is_about_it),
            act("Settings", || app::later_settings(|a| a.show_settings(None))),
            until("they have the keyboard, the sheet waits", || {
                settings_have_keys() && quick().is_some_and(|w| w.sheet)
            }),
            check("Hide Ferma is about all of it", || !hide_is_about_it()),
            act("the sheet again", move || sheet().makeKeyAndOrderFront(None)),
            until("it has the keyboard", move || sheet().isKeyWindow()),
            act("Cmd+H", || press("cmd+h")),
            until("hidden", || is(Phase::Hidden)),
            pause(300),
            check("Ferma is not", || {
                !objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap()).isHidden()
            }),
        ],
    )
}

/// `fermactl focus` from another app, the file edited before that.
fn a_tab_of_it_asked_for_reads_the_settings_first() -> Vec<Step> {
    let mut steps = called();
    steps.extend(hidden_behind_another_app());
    steps.extend([
        act("another edge in the file, and its tab is asked for", || {
            let text = config_text().replace("enabled = true", "enabled = true\nquick_terminal.edge = \"bottom\"");
            std::fs::write(config_file(), text).unwrap();
            fermactl(&["focus", &quick_tabs()[0].to_string()]);
        }),
        until("shown", ready),
        check("at the bottom", || {
            let (f, s) = (quick_window().frame(), quick_window().screen().unwrap().visibleFrame());
            (f.origin.y - s.origin.y).abs() <= 1.0
        }),
    ]);
    steps
}

/// Check for Updates… in its palette answers in an ordinary window.
fn a_command_of_ferma_in_it_brings_ferma_forward() -> Vec<Step> {
    then(
        started(),
        [
            act("another app in front", finder_front),
            until("in front", || front_app() == FINDER),
            act("the shortcut", call),
            until("shown", ready),
            act("a command that answers in a window", app::show_some_window),
            until("Ferma in front, with its window", || {
                ordinary()[0].keys
                    && objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap())
                        .isActive()
            }),
        ],
    )
}
