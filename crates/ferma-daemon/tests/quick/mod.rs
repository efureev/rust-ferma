//! FR-WIN-11, FR-TAB-19 (AT-13): the group of the quick terminal, by the numbers of the
//! acceptance tests in docs/design/quick-terminal.md, section 12.

use super::*;

/// The window of the quick terminal, shown.
fn quick(h: &Home) -> Window {
    let mut q = Window::blank(h);
    q.call(0);
    q
}

impl Window {
    /// The key: the group of the quick terminal, with `adopt` taken into it.
    fn call(&mut self, adopt: u32) {
        self.send(&Msg::QuickAttach { adopt, cols: 60, rows: 10, hidden: false });
        while !matches!(self.next(), Got::Tabs) {}
    }

    /// Bound to it, not shown: as Ferma does at its start and after a lost connection.
    fn call_hidden(&mut self) {
        self.send(&Msg::QuickAttach { adopt: 0, cols: 60, rows: 10, hidden: true });
        while !matches!(self.next(), Got::Tabs) {}
    }

    fn hide(&mut self) {
        self.send(&Msg::Detach);
    }

    /// Everything sent so far was handled by fermad.
    fn settle(&mut self) {
        self.send(&Msg::SetPinned { session: u32::MAX, pinned: false });
        while !matches!(self.next(), Got::Error(_)) {}
        // The list of tabs comes at the end of a turn of the loop, after the answers.
        self.send(&Msg::SetPinned { session: u32::MAX, pinned: false });
        while !matches!(self.next(), Got::Error(_)) {}
    }

    /// Whether fermad tells Ferma to quit, after all it was asked.
    fn told_to_quit(&mut self) -> bool {
        let mut none = false;
        for _ in 0..2 {
            self.send(&Msg::SetPinned { session: u32::MAX, pinned: false });
            loop {
                match self.next() {
                    Got::NoSessions => none = true,
                    Got::Error(_) => break,
                    _ => {}
                }
            }
        }
        none
    }

    /// The red button or Cmd+Q, once its pinned tabs are saved; whether it tells Ferma to quit.
    fn end(&mut self, all: bool) -> bool {
        self.send(&Msg::End { all, how: EndHow::Force });
        let mut none = false;
        loop {
            match self.next() {
                Got::NoSessions => none = true,
                Got::Ended { .. } => return self.told_to_quit() || none,
                _ => {}
            }
        }
    }

    fn pid(&self, id: u32) -> i32 {
        self.tabs.iter().find(|t| t.id == id).map_or(0, |t| t.pid)
    }
}

/// Until fermad has seen the dropped connections go: `n` others are left.
fn wait_clients(h: &Home, n: u64) {
    let mut c = h.conn(ClientKind::Ctl);
    wait_for("the connections to go", || counter(&mut c, "daemon.clients") == n + 1);
}

#[test]
fn a_call_shows_its_tabs_with_what_they_printed_while_it_was_hidden() {
    // 1, 4: a shell of its own, the same one every time, however often the key is pressed.
    let h = Home::new("");
    let w = Window::open(&h);
    let mut q = quick(&h);
    q.prompt();
    let tab = q.active;
    assert!(q.id != w.id && !w.ids().contains(&tab));
    q.type_in("sleep 0.4; echo printed while hidden\r");
    q.hide();
    std::thread::sleep(Duration::from_millis(700));
    q.call(0);
    q.shows("\nprinted while hidden");
    for _ in 0..5 {
        q.hide();
        q.call(0);
    }
    q.settle();
    assert_eq!(q.ids(), [tab]);
}

#[test]
fn no_other_window_takes_its_group() {
    // 8: `attach_window`, `WindowPlaces.others`, `unclaimed`.
    let h = Home::new("");
    let mut q = quick(&h);
    q.prompt();
    let (group, tabs) = (q.id, q.ids());
    drop(q);
    wait_clients(&h, 0);
    let mut w = Window::open(&h);
    assert!(w.id != group && w.ids() != tabs, "a window of its own");
    w.settle();
    assert_eq!((w.unclaimed, w.others.len()), (0, 0), "nothing to open at the start");
    assert!(w.quick, "Ferma hears that the quick terminal has tabs");
    let mut v = Window::blank(&h);
    v.attach(group);
    assert!(v.id != group && v.ids() != tabs, "nor by its number");
    let mut q = quick(&h);
    assert_eq!((q.id, q.ids()), (group, tabs.clone()));
    // Its own number does not bind it either.
    let mut b = Window::blank(&h);
    b.send(&Msg::WindowBind { window: group });
    while !matches!(b.next(), Got::Tabs) {}
    q.settle();
    assert!(!q.gone && q.ids() == tabs && b.tabs.is_empty());
}

#[test]
fn merge_all_windows_neither_takes_its_tabs_nor_gives_it_any() {
    // FR-TAB-19, review: `TabsFrom` with the quick terminal on either side emptied its group, or left
    // the window the tabs were taken from without a connection.
    let h = Home::new("");
    let mut w = Window::open(&h);
    let mut q = quick(&h);
    let (mine, its) = (w.ids(), q.ids());
    w.send(&Msg::TabsFrom { window: q.id });
    q.send(&Msg::TabsFrom { window: w.id });
    w.settle();
    q.settle();
    assert_eq!((w.ids(), q.ids()), (mine, its));
    // Both windows still hear of their tabs.
    w.send(&Msg::TabNew { cols: 60, rows: 10 });
    while w.ids().len() < 2 {
        w.next();
    }
}

#[test]
fn a_new_session_goes_there_only_while_it_is_shown_and_was_used_last() {
    // 8: `new_session`, `current_tab`, `window_hides`, `WindowFront`, a lost connection.
    let h = Home::new("[general]\nnew_window_dir = \"current\"\n");
    let mut c = h.conn(ClientKind::Ctl);
    let mut a = Window::open(&h);
    let mut b = Window::open(&h);
    a.send(&Msg::WindowFront);
    a.settle();
    let (mut to_a, mut to_b) = (a.ids(), b.ids());
    let mut q = quick(&h);
    let mut to_q = q.ids();
    // Shown and used last.
    to_q.push(new_session(&mut c, &["/bin/sh"]));
    // An ordinary window comes to the front beside it (Keep Open).
    b.send(&Msg::WindowFront);
    b.settle();
    to_b.push(new_session(&mut c, &["/bin/sh"]));
    // Back to it, and hidden: the ordinary window used last, as before the call.
    q.send(&Msg::WindowFront);
    q.settle();
    to_q.push(new_session(&mut c, &["/bin/sh"]));
    q.hide();
    q.settle();
    to_b.push(new_session(&mut c, &["/bin/sh"]));
    a.send(&Msg::WindowFront);
    a.settle();
    q.call(0);
    drop(q);
    wait_clients(&h, 3);
    to_a.push(new_session(&mut c, &["/bin/sh"]));
    let mut q = Window::blank(&h);
    q.call_hidden();
    // What it says late does not count.
    q.send(&Msg::WindowFront);
    q.settle();
    to_a.push(new_session(&mut c, &["/bin/sh"]));
    a.until("had its tabs", |a| a.ids() == to_a);
    b.until("had its tabs", |b| b.ids() == to_b);
    q.until("had its tabs", |q| q.ids() == to_q);
}

#[test]
fn a_tab_kept_in_the_background_does_not_change_which_window_was_used_last() {
    // 5.4, FR-TAB-13: Keep Tab in Background makes a window that hides at once.
    let h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let mut a = Window::open(&h);
    let mut b = Window::open(&h);
    let (keep_b, keep_q) = (b.tab(), new_session(&mut c, &["/bin/sh"]));
    let background = |adopt: u32| {
        let mut w = Window::blank(&h);
        w.send(&Msg::WindowAttach { window: 0, adopt, cols: 60, rows: 10 });
        w.send(&Msg::Detach);
        w.settle();
        w
    };
    a.settle();
    let mut to_b = b.ids();
    to_b.retain(|t| *t != keep_b && *t != keep_q);
    // From the second of two ordinary windows: it was used last, not the first one.
    let _one = background(keep_b);
    to_b.push(keep_q);
    to_b.push(new_session(&mut c, &["/bin/sh"]));
    b.until("had its tab", |b| b.ids() == to_b);
    // From the quick terminal on the screen.
    let mut q = quick(&h);
    q.send(&Msg::TabToWindow { session: keep_q, window: q.id, index: 1 });
    q.until("took a tab", |q| q.ids().contains(&keep_q));
    let mut to_q: Vec<u32> = q.ids().into_iter().filter(|t| *t != keep_q).collect();
    let _two = background(keep_q);
    to_q.push(new_session(&mut c, &["/bin/sh"]));
    q.until("had its tab", |q| q.ids() == to_q);
}

#[test]
fn with_no_ordinary_window_a_new_session_makes_one() {
    // 8: never the quick terminal nobody looks at.
    let h = Home::new("");
    let mut q = quick(&h);
    let tabs = q.ids();
    q.hide();
    q.settle();
    let mut c = h.conn(ClientKind::Ctl);
    let s = new_session(&mut c, &["/bin/sh"]);
    q.settle();
    assert_eq!(q.ids(), tabs);
    let w = Window::open(&h);
    assert_eq!(w.ids(), [s]);
}

#[test]
fn turned_on_only_cmd_q_quits() {
    // 7: FR-WIN-3 with FR-WIN-11: `nothing_left`, `finish_one`.
    let h = Home::new("");
    let mut w = Window::blank(&h);
    w.send(&Msg::Quick { on: true });
    w.attach(0);
    w.prompt();
    // Cmd+W on the last tab.
    w.send(&Msg::TabClose { session: w.active, force: true });
    assert!(!w.told_to_quit());
    assert!(w.tabs.is_empty());
    // The red button, with a pinned tab that stays in this window.
    w.attach(0);
    w.prompt();
    w.pin(w.active, true).unwrap();
    let (id, tabs) = (w.id, w.ids());
    assert!(!w.end(false));
    w.attach(id);
    assert_eq!((w.id, w.ids()), (id, tabs));
    assert!(w.end(true));
}

#[test]
fn turned_off_the_last_session_quits_as_before() {
    // 7
    let h = Home::new("");
    let mut w = Window::blank(&h);
    w.send(&Msg::Quick { on: true });
    w.attach(0);
    w.prompt();
    w.send(&Msg::Quick { on: false });
    assert!(!w.told_to_quit(), "turning it off quits nothing");
    w.send(&Msg::TabClose { session: w.active, force: true });
    assert!(w.told_to_quit());
}

#[test]
fn its_tabs_keep_ferma_when_the_last_window_closes() {
    // 7: the group is not a second window: the pinned tabs of a closed one do not go there.
    let h = Home::new("");
    let mut w = Window::blank(&h);
    w.send(&Msg::Quick { on: true });
    w.attach(0);
    w.prompt();
    let (id, pinned) = (w.id, w.active);
    w.pin(pinned, true).unwrap();
    let mut q = quick(&h);
    q.prompt();
    let tabs = q.ids();
    assert!(!w.end(false));
    q.settle();
    assert_eq!(q.ids(), tabs);
    w.hide();
    w.attach(id);
    assert_eq!(w.ids(), [pinned]);
    // Closed for good into it: an ordinary group takes the tabs.
    let mut v = Window::open(&h);
    w.send(&Msg::WindowClose { into: q.id });
    v.until("had the tab", |v| v.ids().contains(&pinned));
    q.settle();
    assert_eq!(q.ids(), tabs);
}

#[test]
fn a_pinned_tab_comes_back_to_it() {
    // 9: after a quit and after `kill -9 fermad`.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    let mut q = quick(&h);
    q.prompt();
    q.type_in("echo pinned in the quick one\r");
    q.shows("\npinned in the quick one");
    q.pin(q.active, true).unwrap();
    let (mine, group) = (w.id, q.id);
    q.quit();
    drop((w, q));
    h.shut_down();
    for again in 0..2 {
        h.start();
        let mut w = Window::blank(&h);
        w.send(&Msg::Quick { on: true });
        w.attach(0);
        assert_eq!((w.id, w.tabs.len(), w.others.len(), w.quick), (mine, 1, 0, true), "run {again}");
        let mut q = quick(&h);
        assert_eq!((q.id, q.tabs.len()), (group, 1), "run {again}");
        q.shows("pinned in the quick one");
        q.prompt();
        std::thread::sleep(Duration::from_millis(300));
        drop((w, q));
        h.kill9();
    }
}

#[test]
fn turned_off_before_the_start_its_pinned_tab_is_in_an_ordinary_window() {
    // 9, 12: `on: false` before the window has a group: the mark goes, the group opens.
    let mut h = Home::new("");
    let mut q = quick(&h);
    q.prompt();
    q.pin(q.active, true).unwrap();
    q.type_in("echo not so quick\r");
    q.shows("\nnot so quick");
    q.quit();
    drop(q);
    h.shut_down();
    h.start();
    let mut w = Window::blank(&h);
    w.send(&Msg::Quick { on: false });
    w.attach(0);
    assert!(w.tabs.len() == 1 && w.tabs[0].pinned && !w.quick, "{:?}", w.tabs);
    w.shows("not so quick");
}

#[test]
fn a_pinned_tab_the_list_does_not_name_goes_to_an_ordinary_window() {
    // 8: `load_pins`: with nothing told of it, it is not put where nobody looks.
    let mut h = Home::new("");
    let mut q = quick(&h);
    q.prompt();
    q.pin(q.active, true).unwrap();
    wait_for("the list", || h.list_exists());
    std::thread::sleep(Duration::from_millis(200));
    let old = std::fs::read(h.list_file()).unwrap();
    let second = q.tab();
    q.pin(second, true).unwrap();
    q.quit();
    drop(q);
    h.shut_down();
    std::fs::write(h.list_file(), old).unwrap();
    h.start();
    let w = Window::open(&h);
    let q = quick(&h);
    assert_eq!((w.tabs.len(), q.tabs.len()), (1, 1), "{:?} {:?}", w.tabs, q.tabs);
    assert!(w.tabs[0].pinned && q.tabs[0].pinned);
}

#[test]
fn an_update_keeps_the_group_and_its_programs() {
    // 10: format 8 of the hand-over.
    let h = Home::new("");
    let mut w = Window::blank(&h);
    w.send(&Msg::Quick { on: true });
    w.attach(0);
    let mut q = quick(&h);
    q.prompt();
    q.type_in("sleep 100\r");
    let (tab, pid, group, mine) = (q.active, q.pid(q.active), q.id, w.id);
    std::thread::sleep(Duration::from_millis(200));
    q.hide();
    q.settle();
    drop((w, q));
    ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut q = Window::blank(&h);
    q.call_hidden();
    assert_eq!((q.id, q.ids(), q.pid(tab)), (group, vec![tab], pid));
    let mut w = Window::open(&h);
    assert_eq!(w.id, mine);
    // What an agent there says still comes, for a notification.
    let mut c = h.conn(ClientKind::Ctl);
    c.send(&Msg::SetStatus {
        session: tab,
        status: Status::Waiting,
        message: "need you",
        parts: 0,
        who: "",
        agents: "",
    })
    .unwrap();
    q.until("heard of it", |q| q.said.iter().any(|s| *s == (tab, "need you".into())));
    // Closing the ordinary tab quits nothing: the setting went over too.
    w.send(&Msg::TabClose { session: w.active, force: true });
    assert!(!w.told_to_quit());
}

#[test]
fn a_tab_goes_there_and_back_with_its_program_history_and_pin() {
    // 11: also the only one of its window.
    let h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let tab = w.active;
    w.pin(tab, true).unwrap();
    w.type_in("echo carried along\r");
    w.shows("\ncarried along");
    let pid = w.pid(tab);
    let mut q = Window::blank(&h);
    q.call(tab);
    assert_eq!((q.ids(), q.active, q.pid(tab), q.tabs[0].pinned), (vec![tab], tab, pid, true));
    q.shows("carried along");
    w.until("gave it away", |w| w.tabs.is_empty());
    // Into a group that has tabs: it comes to the front there.
    let mut v = Window::open(&h);
    v.prompt();
    let other = v.active;
    q.call(other);
    q.until("had both", |q| q.ids() == [tab, other] && q.active == other);
    // Back: a new window around it, then the only one left into that window.
    let mut n = Window::blank(&h);
    n.send(&Msg::WindowAttach { window: 0, adopt: tab, cols: 60, rows: 10 });
    while !matches!(n.next(), Got::Tabs) {}
    n.shows("carried along");
    assert_eq!((n.ids(), n.pid(tab), n.tabs[0].pinned), (vec![tab], pid, true));
    q.send(&Msg::TabToWindow { session: other, window: n.id, index: 9 });
    n.until("had both", |n| n.ids() == [tab, other]);
    q.until("was empty", |q| q.tabs.is_empty());
    // One that ended on the way: no shell in its place (the window hides, 6.4).
    q.call(4242);
    q.settle();
    assert!(q.tabs.is_empty(), "{:?}", q.tabs);
    q.call(0);
    assert_eq!(q.tabs.len(), 1, "the next call opens one");
}

#[test]
fn turned_off_its_tabs_go_to_the_window_that_says_so() {
    // 12: with a program at work and in one step; the hidden window is told to come forward.
    let h = Home::new("");
    let mut w = Window::blank(&h);
    w.send(&Msg::Quick { on: true });
    w.attach(0);
    w.prompt();
    let own = w.ids();
    let mut q = quick(&h);
    q.prompt();
    q.type_in("sleep 100\r");
    let (tab, pid) = (q.active, q.pid(q.active));
    std::thread::sleep(Duration::from_millis(200));
    w.hide();
    w.send(&Msg::Quick { on: false });
    w.settle();
    assert_eq!((w.ids(), w.pid(tab)), (vec![own[0], tab], pid));
    assert_eq!(w.focused, [tab], "nothing else tells the hidden window that they came");
    q.settle();
    assert!(q.gone);
    // A call that was on its way.
    let mut late = Window::blank(&h);
    late.send(&Msg::QuickAttach { adopt: 0, cols: 60, rows: 10, hidden: false });
    late.settle();
    assert!(late.gone && late.tabs.is_empty());
    let mut c = h.conn(ClientKind::Ctl);
    assert_eq!(list(&mut c).len(), 2, "no shell too many");
    // On again: a new group.
    w.send(&Msg::Quick { on: true });
    w.settle();
    late.call(0);
    assert_eq!(late.tabs.len(), 1);
}

#[test]
fn turned_off_its_tabs_go_behind_those_of_a_shown_window() {
    // 12: an empty hidden window gets them, a shown one keeps its tab in front.
    let h = Home::new("");
    let mut w = Window::blank(&h);
    w.send(&Msg::Quick { on: true });
    w.attach(0);
    let own = w.active;
    let q = quick(&h);
    let tab = q.active;
    w.send(&Msg::Quick { on: false });
    w.until("had it", |w| w.ids() == [own, tab]);
    w.settle();
    assert!(w.active == own && w.focused.is_empty());
    // Only the mark goes when nobody shows an ordinary window.
    w.send(&Msg::Quick { on: true });
    w.settle();
    let mut q2 = Window::blank(&h);
    q2.call(tab);
    let mut n = Window::blank(&h);
    n.send(&Msg::Quick { on: false });
    n.settle();
    q2.settle();
    assert!(q2.gone);
    n.attach(0);
    assert_eq!(n.ids(), [tab]);
    drop(q);
}

#[test]
fn who_asks_last_has_the_group() {
    // 15: a second Ferma, or this one before fermad saw its old connection go.
    let h = Home::new("");
    let mut first = quick(&h);
    first.prompt();
    let (group, tabs) = (first.id, first.ids());
    let mut second = Window::blank(&h);
    second.call_hidden();
    assert_eq!((second.id, second.ids()), (group, tabs.clone()));
    first.settle();
    assert!(first.gone);
    // What the old one still says does not count.
    first.send(&Msg::WindowFront);
    first.send(&Msg::Detach);
    first.settle();
    drop(first);
    second.call(0);
    assert_eq!(second.ids(), tabs);
    second.prompt();
}

#[test]
fn a_hidden_window_whose_group_is_gone_gets_an_empty_one() {
    // 15: fermad was killed while no ordinary window was on the screen, and the quick terminal
    // came back first: a session of `fermactl new` still has a window that tells of it.
    let mut h = Home::new("");
    let w = Window::open(&h);
    let (id, q) = (w.id, quick(&h));
    drop((w, q));
    h.kill9();
    h.start();
    let mut q = Window::blank(&h);
    q.call_hidden();
    let mut w = Window::blank(&h);
    w.send(&Msg::WindowBind { window: id });
    while !matches!(w.next(), Got::Tabs) {}
    assert!(w.id != 0 && w.id != q.id && w.tabs.is_empty());
    let mut c = h.conn(ClientKind::Ctl);
    let s = new_session(&mut c, &["/bin/sh"]);
    w.until("had the session", |w| w.ids() == [s]);
    c.send(&Msg::SetStatus { session: s, status: Status::Waiting, message: "look", parts: 0, who: "", agents: "" })
        .unwrap();
    w.until("heard of it", |w| w.said.iter().any(|x| *x == (s, "look".into())));
    q.settle();
    assert!(q.tabs.is_empty(), "bound hidden, it starts no shell");
}

#[test]
fn turned_off_without_a_connection_its_tabs_are_in_an_ordinary_window_after() {
    // 15: the window says so once it has its group again.
    let h = Home::new("");
    let mut w = Window::blank(&h);
    w.send(&Msg::Quick { on: true });
    w.attach(0);
    let own = w.ids();
    let q = quick(&h);
    let (id, tab) = (w.id, q.active);
    drop((w, q));
    wait_clients(&h, 0);
    let mut w = Window::blank(&h);
    w.attach(id);
    w.send(&Msg::Quick { on: false });
    w.until("had it", |w| w.ids() == [own[0], tab]);
}

#[test]
fn fermactl_focus_moves_no_tab_into_it_or_out_of_it() {
    // 8: `Focus`.
    let h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let focus = |c: &mut Conn, session: u32| {
        c.send(&Msg::Focus { session }).unwrap();
        while !matches!(c.recv().unwrap(), Msg::Done) {}
    };
    let mut w = Window::open(&h);
    let mut q = quick(&h);
    let first = q.active;
    let second = q.tab();
    // Hidden: its window shows itself with the tab.
    q.hide();
    focus(&mut c, first);
    q.settle();
    assert_eq!((q.focused.as_slice(), q.active), (&[first][..], first));
    let tabs = q.ids();
    drop(q);
    wait_clients(&h, 2);
    // Nobody shows it: the tab only comes to the front there.
    focus(&mut c, second);
    w.settle();
    assert!(!w.ids().contains(&second) && w.focused.is_empty());
    let mut q = quick(&h);
    assert_eq!((q.ids(), q.active), (tabs.clone(), second));
    // A tab of a window nobody shows does not come into it, not even with no other window.
    let mine = w.ids();
    drop(w);
    wait_clients(&h, 2);
    focus(&mut c, mine[0]);
    q.settle();
    assert_eq!(q.ids(), tabs);
}
