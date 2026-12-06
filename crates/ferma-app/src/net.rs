//! The network thread: blocking reads from fermad, updates applied to shared
//! state, then a wake-up of the main thread (docs/architecture.md, section 6.1).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ferma_client::Conn;
use ferma_proto::{Event, Mirror, Msg, Status};

use ferma_app::draw::Tab;

/// What the main thread has to act on besides the screen.
#[derive(Debug)]
pub enum Note {
    Bell(u32),
    Notification {
        session: u32,
        title: String,
        body: String,
    },
    StatusChanged {
        session: u32,
        status: Status,
        message: String,
    },
    Exited {
        session: u32,
        code: i32,
    },
    Clipboard {
        session: u32,
        data: Vec<u8>,
    },
    Text {
        request: u32,
        text: String,
    },
    Confirm {
        session: u32,
        what: String,
    },
    Focus(u32),
    /// fermad passed the last paste piece to the program (FR-IN-6).
    PasteTaken(u32),
    /// The session is gone (its tab was closed).
    Closed(u32),
    Error(String),
    Disconnected,
}

#[derive(Default)]
pub struct Shared {
    pub mirror: Mirror,
    /// A screen update arrived and is not drawn yet; a frame credit is owed.
    pub screen_pending: bool,
    pub tabs: Vec<Tab>,
    pub active: u32,
    pub tabs_changed: bool,
    pub notes: Vec<Note>,
    /// The tab group of this window in fermad and windows no one shows (FR-WIN-4).
    pub window: u32,
    pub unclaimed: u16,
}

pub type SharedRef = Arc<Mutex<Shared>>;

/// Runs the window's wake-up on the main thread once for any number of updates in a
/// row; every window has its own connection and flag.
fn schedule(scheduled: &Arc<AtomicBool>, wid: usize) {
    if !scheduled.swap(true, Ordering::AcqRel) {
        let flag = Arc::clone(scheduled);
        dispatch2::DispatchQueue::main().exec_async(move || {
            flag.store(false, Ordering::Release);
            crate::app::wake(wid);
        });
    }
}

pub fn spawn(mut conn: Conn, shared: SharedRef, wid: usize) {
    let scheduled = Arc::new(AtomicBool::new(false));
    std::thread::Builder::new()
        .name("ferma-net".into())
        .spawn(move || {
            loop {
                let msg = match conn.recv() {
                    Ok(m) => m,
                    Err(e) => {
                        let mut s = shared.lock().unwrap();
                        s.notes.push(Note::Error(format!("connection to fermad lost: {e}")));
                        s.notes.push(Note::Disconnected);
                        drop(s);
                        schedule(&scheduled, wid);
                        return;
                    }
                };
                let mut s = shared.lock().unwrap();
                match msg {
                    Msg::Screen(u) => {
                        if u.session == s.active || s.active == 0 {
                            if s.mirror.apply(&u).is_ok() {
                                s.screen_pending = true;
                            } else {
                                // A diff for another size: the next full update fixes it.
                                s.screen_pending = true;
                            }
                        } else {
                            // An update for a tab that is no longer shown still owes a credit.
                            s.screen_pending = true;
                        }
                    }
                    Msg::WindowState { window, active, unclaimed, tabs } => {
                        s.window = window;
                        s.unclaimed = unclaimed;
                        s.active = active;
                        s.tabs = tabs
                            .sessions()
                            .filter_map(Result::ok)
                            .map(|t| Tab {
                                id: t.id,
                                title: t.display_title(),
                                status: t.status,
                                exit_code: t.exit_code,
                                activity: t.activity,
                                attention: t.attention,
                            })
                            .collect();
                        s.tabs_changed = true;
                    }
                    Msg::SessionEvent { session, event } => {
                        let note = match event {
                            Event::Bell => Some(Note::Bell(session)),
                            Event::Notification { title, body } => {
                                Some(Note::Notification { session, title: title.into(), body: body.into() })
                            }
                            Event::Status { status, message } => {
                                Some(Note::StatusChanged { session, status, message: message.into() })
                            }
                            Event::Exited(code) => Some(Note::Exited { session, code }),
                            Event::Clipboard(data) => Some(Note::Clipboard { session, data: data.to_vec() }),
                            Event::Focus => Some(Note::Focus(session)),
                            Event::Closed => Some(Note::Closed(session)),
                            _ => None,
                        };
                        if let Some(n) = note {
                            s.notes.push(n);
                        }
                    }
                    Msg::Text { request, utf8 } => s.notes.push(Note::Text { request, text: utf8.into() }),
                    Msg::ConfirmClose { session, what } => s.notes.push(Note::Confirm { session, what: what.into() }),
                    Msg::Error { text } => s.notes.push(Note::Error(text.into())),
                    Msg::PasteTaken { session } => s.notes.push(Note::PasteTaken(session)),
                    _ => {}
                }
                drop(s);
                schedule(&scheduled, wid);
            }
        })
        .expect("network thread");
}
