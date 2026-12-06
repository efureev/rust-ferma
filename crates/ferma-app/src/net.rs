//! The network thread: blocking reads from fermad, updates applied to shared
//! state, then a wake-up of the main thread (docs/architecture.md, section 6.1).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferma_client::Conn;

pub use ferma_app::state::{Note, Shared, SharedRef};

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
                ferma_app::state::apply(&mut s, msg);
                drop(s);
                schedule(&scheduled, wid);
            }
        })
        .expect("network thread");
}
