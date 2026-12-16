//! The shared window for a long text (FR-WIN-10), from Ferma's side: `ferma-text` runs as a program of
//! its own, so the text takes neither memory nor frames of the terminal. Ferma says what it shows
//! ([`Say`]) and hears which button was pressed ([`Told`]). One purpose, one window. It goes with
//! Ferma: the system closes its stdin then.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};

use ferma_text::{Say, Told};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSRunningApplication};

struct Open {
    purpose: &'static str,
    /// Tells a window from the one opened in its place.
    number: u64,
    pid: i32,
    /// Dropped, it closes the window.
    says: Sender<Say>,
}

thread_local! {
    /// The colours of Ferma's windows, for the next one opened.
    static THEME: Cell<Option<ferma_text::Theme>> = const { Cell::new(None) };
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
    static OPENED: Cell<u64> = const { Cell::new(0) };
}

/// In Ferma.app it is in Helpers: beside `ferma`, macOS would take it for a second Ferma. A build
/// without a bundle has it next to the window's program; FERMA_TEXT stands in for tests.
fn program() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("FERMA_TEXT") {
        return Some(PathBuf::from(p));
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let places = [dir.parent()?.join("Helpers/ferma-text"), dir.join("ferma-text")];
    places.into_iter().find(|p| p.exists())
}

/// Opens the window for `purpose` in place of the one it has. `on` hears the buttons on the main
/// thread, and [`Told::Closed`] when the user closed the window (not when Ferma did).
pub fn open(purpose: &'static str, says: Vec<Say>, on: fn(Told)) -> Result<(), String> {
    let exe = program().ok_or("ferma-text is not next to Ferma")?;
    let mut child = Command::new(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    let (Some(mut to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("ferma-text has no pipes".into());
    };
    let pid = child.id() as i32;
    let number = OPENED.with(|o| {
        o.set(o.get() + 1);
        o.get()
    });
    let (tx, rx) = channel::<Say>();
    // A text may be larger than a pipe takes at once: never on the main thread.
    let writer = std::thread::Builder::new().name("ferma-text-in".into()).spawn(move || {
        for s in rx {
            if s.write(&mut to).and_then(|()| to.flush()).is_err() {
                return;
            }
        }
    });
    let reader = std::thread::Builder::new().name("ferma-text-out".into()).spawn(move || {
        for line in std::io::BufReader::new(from).lines().map_while(Result::ok) {
            match Told::from_line(&line) {
                Some(Told::Pressed(id)) => dispatch2::DispatchQueue::main().exec_async(move || {
                    if is_open(purpose, number) {
                        on(Told::Pressed(id));
                    }
                }),
                Some(Told::Closed) => break,
                None => {}
            }
        }
        // Closed, or the program died.
        dispatch2::DispatchQueue::main().exec_async(move || {
            if is_open(purpose, number) {
                close(purpose);
                on(Told::Closed);
            }
        });
        let _ = child.wait();
    });
    writer.and(reader).map_err(|e| e.to_string())?;
    close(purpose);
    if let Some(t) = THEME.with(Cell::get) {
        let _ = tx.send(Say::Theme(t));
    }
    says.into_iter().for_each(|s| drop(tx.send(s)));
    OPEN.with(|o| o.borrow_mut().push(Open { purpose, number, pid, says: tx }));
    Ok(())
}

fn is_open(purpose: &str, number: u64) -> bool {
    OPEN.with(|o| o.borrow().iter().any(|w| w.purpose == purpose && w.number == number))
}

/// More for the window of `purpose`; false when there is none.
pub fn say(purpose: &str, says: Vec<Say>) -> bool {
    OPEN.with(|o| {
        let o = o.borrow();
        let Some(w) = o.iter().find(|w| w.purpose == purpose) else { return false };
        says.into_iter().all(|s| w.says.send(s).is_ok())
    })
}

/// The window of `purpose` comes to the front; false when there is none. Ferma is the active app and
/// gives way: macOS 14 and later may refuse the focus otherwise.
pub fn front(purpose: &str) -> bool {
    let pid = OPEN.with(|o| o.borrow().iter().find(|w| w.purpose == purpose).map(|w| w.pid));
    let app = pid.and_then(NSRunningApplication::runningApplicationWithProcessIdentifier);
    if let (Some(app), Some(mtm)) = (app, MainThreadMarker::new()) {
        NSApplication::sharedApplication(mtm).yieldActivationToApplication(&app);
    }
    say(purpose, vec![Say::Front])
}

/// Ferma's windows have these colours now: so do the windows for text, those open already too.
pub fn theme(t: ferma_text::Theme) {
    if THEME.with(|o| o.replace(Some(t))) == Some(t) {
        return;
    }
    OPEN.with(|o| o.borrow().iter().for_each(|w| drop(w.says.send(Say::Theme(t)))));
}

/// The window of `purpose` goes.
pub fn close(purpose: &str) {
    OPEN.with(|o| o.borrow_mut().retain(|w| w.purpose != purpose));
}
