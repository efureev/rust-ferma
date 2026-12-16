//! The real program and its window (FR-WIN-10), driven by its contract. Windows open on the screen of
//! the Mac they run on, so these are not part of `cargo test --workspace` and CI:
//!
//!     cargo test -p ferma-text --features window-tests --test window -- --test-threads 1

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use ferma_text::{MAX_TEXT, Say};

struct Program {
    child: Child,
    to: Option<ChildStdin>,
    told: Receiver<String>,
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
        Program { to: child.stdin.take(), child, told }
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

    fn press(&mut self, what: &str) -> &mut Self {
        self.say(Say::Press(what.into()))
    }

    fn tells(&self) -> Option<String> {
        self.told.recv_timeout(Duration::from_secs(10)).ok()
    }

    /// It exits by itself with 0; what it told since.
    fn ended(mut self) -> Vec<String> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                assert!(s.success(), "{s}");
                return self.told.iter().collect();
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
    p.say(Say::Show).press("TWO").press("FOUR").press("THREE");
    assert_eq!((p.tells().unwrap(), p.tells().unwrap()), ("pressed two".into(), "pressed three".into()));
    p.say(Say::Clear).button("again", true).press("ONE").press("AGAIN");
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
fn enter_is_the_main_button_wherever_the_keyboard_is() {
    // Review: while it loads the window has the keyboard; the text took it over with its arrival
    // never, and Enter stopped working once it had it.
    let mut p = Program::start();
    p.say(Say::Title("Enter".into())).say(Say::Status("Loading…".into()));
    p.button("close", false).button("update", true).say(Say::Show).press("return");
    assert_eq!(p.tells().unwrap(), "pressed update");
    p.say(Say::Text("- one\n".repeat(200))).press("keyboard").press("return");
    assert_eq!((p.tells().unwrap(), p.tells().unwrap()), ("pressed in the text".into(), "pressed update".into()));
    // No main button: Enter is nobody's.
    p.say(Say::Clear).button("close", false).press("return").press("CLOSE").press("esc");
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
    p.say(Say::Title("Large".into())).say(Say::Show);
    let start = Instant::now();
    p.say(Say::Text(item.repeat(MAX_TEXT / item.len()))).button("ok", false).press("OK");
    assert_eq!(p.tells().unwrap(), "pressed ok");
    let took = start.elapsed();
    eprintln!("1 MB of text: {took:?}");
    assert!(took < Duration::from_secs(8), "{took:?}");
    p.press("esc");
    assert_eq!(p.ended(), ["closed"]);
}
