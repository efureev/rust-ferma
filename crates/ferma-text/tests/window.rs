//! The real program and its window (FR-WIN-10), driven by its contract. Windows open on the screen of
//! the Mac they run on, so these are not part of `cargo test --workspace` and CI:
//!
//!     cargo test -p ferma-text --features window-tests --test window -- --test-threads 1

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use ferma_text::{MAX_TEXT, Say};

struct Program {
    child: Child,
    to: Option<ChildStdin>,
    told: Receiver<String>,
    /// Told while the test waited for something else.
    early: VecDeque<String>,
}

impl Program {
    fn start() -> Program {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ferma-text"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, told) = channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).for_each(|l| drop(tx.send(l))));
        Program { to: child.stdin.take(), child, told, early: VecDeque::new() }
    }

    fn say(&mut self, s: Say) -> &mut Self {
        let to = self.to.as_mut().unwrap();
        s.write(to).unwrap();
        to.flush().unwrap();
        self
    }

    fn button(&mut self, id: &str, main: bool) -> &mut Self {
        self.say(Say::Button { id: id.into(), label: id.to_uppercase(), main })
    }

    /// Past the time a button that has just come takes no press: from when all that was said is seen.
    fn settled(&mut self) -> &mut Self {
        self.press("ready");
        while let Ok(l) = self.told.recv_timeout(Duration::from_secs(10)) {
            if l == "pressed ready" {
                std::thread::sleep(Duration::from_millis(600));
                return self;
            }
            self.early.push_back(l);
        }
        panic!("the window is not there");
    }

    fn press(&mut self, what: &str) -> &mut Self {
        self.say(Say::Press(what.into()))
    }

    fn tells(&mut self) -> Option<String> {
        self.early.pop_front().or_else(|| self.told.recv_timeout(Duration::from_secs(10)).ok())
    }

    /// It exits by itself with 0; what it told since.
    fn ended(mut self) -> Vec<String> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                assert!(s.success(), "{s}");
                return self.early.iter().cloned().chain(self.told.iter()).collect();
            }
            if Instant::now() > end {
                self.child.kill().unwrap();
                panic!("it stays");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn the_buttons_are_told_and_can_be_replaced() {
    let mut p = Program::start();
    p.say(Say::Title("Buttons".into())).say(Say::Status("Loading…".into()));
    // The fourth is left out.
    for (id, main) in [("one", false), ("two", false), ("three", true), ("four", false)] {
        p.button(id, main);
    }
    p.say(Say::Show).settled().press("TWO").press("FOUR").press("THREE");
    assert_eq!((p.tells().unwrap(), p.tells().unwrap()), ("pressed two".into(), "pressed three".into()));
    p.say(Say::Clear).button("again", true).press("ONE").settled().press("AGAIN");
    assert_eq!(p.tells().unwrap(), "pressed again");
    p.press("esc");
    assert_eq!(p.ended(), ["closed"]);
}

#[test]
fn it_goes_with_the_one_who_opened_it() {
    // With a window and without one; nobody is there to be told.
    for show in [true, false] {
        let mut p = Program::start();
        p.say(Say::Title("Goes".into())).say(Say::Text("- one".into()));
        if show {
            p.say(Say::Show);
        }
        p.to = None;
        assert_eq!(p.ended(), [""; 0]);
    }
}

#[test]
fn a_button_in_the_place_of_another_is_not_pressed_by_the_same_hand() {
    // Review, round 2: a double click on Try Again pressed Update, which had come in its place.
    let mut p = Program::start();
    p.say(Say::Title("Twice".into()))
        .button("close", false)
        .button("again", true)
        .say(Say::Show)
        .settled()
        .press("AGAIN");
    assert_eq!(p.tells().unwrap(), "pressed again");
    p.say(Say::Clear).button("close", false).button("update", true);
    p.press("UPDATE").press("return").press("CLOSE");
    assert_eq!(p.tells().unwrap(), "pressed close", "Close was there before");
    p.settled().press("return");
    assert_eq!(p.tells().unwrap(), "pressed update");
    // Said anew with the text, as it was: no pause.
    p.say(Say::Clear).button("close", false).button("update", true).say(Say::Text("- one".into())).press("UPDATE");
    assert_eq!(p.tells().unwrap(), "pressed update");
    p.press("esc");
    assert_eq!(p.ended(), ["closed"]);
}

#[test]
fn the_second_click_is_not_for_what_came_to_its_place() {
    // Review, round 3: by the place, as a hand does it. Try Again went, and Close moved there; a
    // window that has just opened lies over the button that opened it.
    let mut p = Program::start();
    p.say(Say::Title("Place".into())).button("close", false).button("again", true).say(Say::Show);
    p.press("mark AGAIN").press("click").press("CLOSE").settled().press("click");
    assert_eq!(p.tells().unwrap(), "pressed again", "the first two came too early");
    p.say(Say::Clear).button("close", false).say(Say::Status("Loading…".into())).press("click").settled();
    p.press("click");
    assert_eq!(p.tells().unwrap(), "pressed close", "once, when it was seen there");
    p.settled().press("esc");
    assert_eq!(p.ended(), ["closed"]);
}

#[test]
fn the_window_that_comes_to_the_front_takes_no_second_click() {
    // Review, round 4: it lay behind, a double click on What's New brought it over the pointer, and
    // the second click pressed what was there.
    let mut p = Program::start();
    p.say(Say::Title("Front".into())).button("close", false).button("update", true).say(Say::Show).settled();
    p.press("mark UPDATE").say(Say::Front).press("click").settled().press("CLOSE");
    assert_eq!(p.tells().unwrap(), "pressed close", "not update");
    // Its edge dragged, the buttons are where they were: at the right.
    p.press("narrow").press("CLOSE");
    assert_eq!((p.tells().unwrap(), p.tells().unwrap()), ("pressed fits".into(), "pressed close".into()));
    p.press("esc");
    assert_eq!(p.ended(), ["closed"]);
}

#[test]
fn a_press_outlives_the_text_that_comes_meanwhile() {
    // Review, round 3: the buttons were made anew with every line, and the one held was gone.
    let mut p = Program::start();
    p.say(Say::Title("Held".into())).say(Say::Status("Loading…".into()));
    p.button("close", false).button("update", true).say(Say::Show).settled().press("mark UPDATE").press("hold");
    std::thread::sleep(Duration::from_millis(100));
    p.say(Say::Clear).button("close", false).button("update", true).say(Say::Text("- one".into()));
    assert_eq!(p.tells().unwrap(), "pressed update");
    p.press("esc");
    assert_eq!(p.ended(), ["closed"]);
}

#[test]
fn tab_leaves_the_keyboard_with_the_text() {
    // Review, round 2: one Tab, and Page Down and Cmd+A were gone until a click.
    let mut p = Program::start();
    p.say(Say::Title("Tab".into())).button("close", false).say(Say::Text("- one".into())).say(Say::Show);
    p.press("keyboard").press("tab").press("keyboard");
    let now = p.tells().unwrap();
    assert_eq!((now.as_str(), p.tells().unwrap().as_str()), ("pressed in the text", "pressed in the text"));
    p.press("esc");
    assert_eq!(p.ended(), ["closed"]);
}

#[test]
fn enter_is_the_main_button_wherever_the_keyboard_is() {
    // Review: while it loads the window has the keyboard; the text took it over with its arrival
    // never, and Enter stopped working once it had it.
    let mut p = Program::start();
    p.say(Say::Title("Enter".into())).say(Say::Status("Loading…".into()));
    p.button("close", false).button("update", true).say(Say::Show).settled().press("return");
    assert_eq!(p.tells().unwrap(), "pressed update");
    p.say(Say::Text("- one\n".repeat(200))).press("keyboard").press("return");
    assert_eq!((p.tells().unwrap(), p.tells().unwrap()), ("pressed in the text".into(), "pressed update".into()));
    // No main button: Enter is nobody's.
    p.say(Say::Clear).button("close", false).press("return").settled().press("CLOSE").press("esc");
    assert_eq!(p.ended(), ["pressed close", "closed"]);
}

#[test]
fn a_screen_smaller_than_the_window_is_no_trouble() {
    // Review: AppKit makes a window that does not fit smaller while it shows it, and the program
    // died of that (a MacBook Air with larger text).
    let mut p = Program::start();
    p.say(Say::Title("Tall".into())).button("close", false).say(Say::Text("- one".into())).say(Say::Show);
    p.press("tall");
    assert_eq!(p.tells(), Some("pressed fits".into()));
    p.press("esc");
    assert_eq!(p.ended(), ["closed"]);
}

#[test]
fn everything_fits_in_a_narrow_window() {
    // The header wraps anew when the edge is dragged, and the link gives way to the buttons.
    let mut p = Program::start();
    p.say(Say::Title("Narrow".into()))
        .say(Say::Header("A large line that does not fit in a narrow window".into()))
        .say(Say::Note(
            "A note that takes one more line when the window is narrow, and all of it is there to read.".into(),
        ))
        .say(Say::Link { url: "https://example.com".into(), label: "Code Changes on GitHub".into() });
    p.button("close", false).button("try again", false).button("update", true);
    p.say(Say::Text("- one".into())).say(Say::Show).press("narrow");
    assert_eq!(p.tells().unwrap(), "pressed fits");
    p.to = None;
    p.ended();
}

#[test]
fn the_largest_text_is_shown_soon() {
    // 1 MB, as the longest changelog may be, in the markup of one; Esc from inside the text.
    let mut p = Program::start();
    let item = "- **A change**: what it does, `code` and [a link](https://example.com/page).\n";
    p.say(Say::Title("Large".into())).button("ok", false).say(Say::Show).settled();
    let start = Instant::now();
    p.say(Say::Text(item.repeat(MAX_TEXT / item.len()))).press("OK");
    assert_eq!(p.tells().unwrap(), "pressed ok");
    let took = start.elapsed();
    eprintln!("1 MB of text: {took:?}");
    assert!(took < Duration::from_secs(8), "{took:?}");
    p.press("esc");
    assert_eq!(p.ended(), ["closed"]);
}
