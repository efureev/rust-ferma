//! A fermad that leaves while it is asked something (FR-SES-10).

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::sync::mpsc;
use std::time::Duration;

use ferma_client::Conn;
use ferma_proto::{ClientKind, Msg};

fn listen(name: &str) -> (std::path::PathBuf, UnixListener) {
    let path = std::env::temp_dir().join(format!("ferma-{name}-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    (path, listener)
}

fn send(s: &mut std::os::unix::net::UnixStream, m: &Msg<'_>) {
    let mut bytes = Vec::new();
    m.encode(&mut bytes);
    s.write_all(&bytes).unwrap();
}

#[test]
fn one_that_closed_the_connection_has_left() {
    // Review: macOS lets no time limit be set on such a connection, and `fermactl` said "invalid
    // argument" instead of taking fermad for gone.
    let (path, listener) = listen("left");
    let mut c = Conn::connect(&path).unwrap();
    drop(listener.accept().unwrap());
    let e = c.hello_within(ClientKind::Ctl, Duration::from_secs(5)).unwrap_err();
    let _ = std::fs::remove_file(&path);
    assert!(ferma_client::closed(&e), "{e:?}");
}

#[test]
fn one_that_keeps_silent_is_named() {
    // Review: the window said "Resource temporarily unavailable (os error 35)" and ended.
    let (path, _listener) = listen("mute");
    let mut c = Conn::connect(&path).unwrap();
    let e = c.hello_within(ClientKind::Window, Duration::from_millis(50)).unwrap_err();
    let _ = std::fs::remove_file(&path);
    assert_eq!(e.to_string(), "fermad does not answer");
}

#[test]
fn a_hand_over_that_closes_at_once_is_done() {
    // FR-SES-10, review: the exec closes the connection right after the answer; the window took
    // that for a refusal.
    let (path, listener) = listen("done");
    let program = std::path::Path::new("/bin/ls");
    let build = ferma_client::build_of(program);
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let _ = s.read(&mut [0u8; 4096]);
        send(&mut s, &Msg::Done);
        drop(s);
        let (mut s, _) = listener.accept().unwrap();
        let _ = s.read(&mut [0u8; 4096]);
        let hello = Msg::Welcome { version: ferma_proto::VERSION, daemon: "fermad", build: &build, run: "1" };
        send(&mut s, &hello);
    });
    let done = ferma_client::upgrade(&path, program);
    let _ = std::fs::remove_file(&path);
    // First: refused, nobody comes for the server's second answer.
    done.unwrap();
    server.join().unwrap();
}

#[test]
fn a_hand_over_ends_when_nobody_answers_after_it() {
    // Review: the new program took connections and said nothing: the window that started waited on
    // it without end, and none appeared.
    let (path, listener) = listen("silent");
    let (over, held) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let _ = s.read(&mut [0u8; 4096]);
        send(&mut s, &Msg::Done);
        drop(s);
        // The next ones wait in the listener's queue.
        let _ = held.recv_timeout(Duration::from_secs(60));
        drop(listener);
    });
    let (tx, rx) = mpsc::channel();
    let socket = path.clone();
    std::thread::spawn(move || tx.send(ferma_client::upgrade(&socket, std::path::Path::new("/bin/ls")).is_err()));
    let failed = rx.recv_timeout(Duration::from_secs(25));
    let _ = over.send(());
    server.join().unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(failed, Ok(true));
}
