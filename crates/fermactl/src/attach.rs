//! `fermactl attach`: shows a session in the current terminal (FR-CLI-6).

use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};

use ferma_client::Conn;
use ferma_core::{Attrs, CellKind, ColorKind, Style, UnderlineStyle};
use ferma_proto::{Event, Mirror, Msg};

/// Ctrl+] leaves attach mode, as in telnet.
const DETACH_KEY: u8 = 0x1d;

fn sgr(s: &Style, out: &mut String) {
    out.push_str("\x1b[0");
    let a = s.attrs;
    for (flag, code) in [
        (Attrs::BOLD, "1"),
        (Attrs::DIM, "2"),
        (Attrs::ITALIC, "3"),
        (Attrs::BLINK, "5"),
        (Attrs::INVERSE, "7"),
        (Attrs::HIDDEN, "8"),
        (Attrs::STRIKE, "9"),
    ] {
        if a.contains(flag) {
            out.push(';');
            out.push_str(code);
        }
    }
    match a.underline() {
        UnderlineStyle::None => {}
        UnderlineStyle::Double => out.push_str(";4:2"),
        UnderlineStyle::Curly => out.push_str(";4:3"),
        _ => out.push_str(";4"),
    }
    for (c, base) in [(s.fg, 38), (s.bg, 48)] {
        match c.kind() {
            ColorKind::Default => {}
            ColorKind::Indexed(i) => out.push_str(&format!(";{base};5;{i}")),
            ColorKind::Rgb(r, g, b) => out.push_str(&format!(";{base};2;{r};{g};{b}")),
        }
    }
    out.push('m');
}

fn draw(m: &mut Mirror, cols: usize, rows: usize, out: &mut String) {
    out.push_str("\x1b[?25l");
    for y in 0..m.rows.min(rows) {
        if !std::mem::take(&mut m.dirty[y]) {
            continue;
        }
        out.push_str(&format!("\x1b[{};1H", y + 1));
        let mut last: Option<Style> = None;
        let mut x = 0;
        for &cell in m.row(y).iter().take(cols) {
            if cell.kind() == CellKind::WideTail {
                continue;
            }
            if cell.kind() == CellKind::Wide && x + 1 >= cols {
                break;
            }
            let st = m.style(cell);
            if last != Some(st) {
                sgr(&st, out);
                last = Some(st);
            }
            if cell.is_empty() {
                out.push(' ');
            } else {
                m.text(cell, out);
            }
            x += if cell.kind() == CellKind::Wide { 2 } else { 1 };
        }
        out.push_str("\x1b[0m");
        // A row to the edge has nothing after it, and the cursor waits on its last cell, which
        // this would erase.
        if x < cols {
            out.push_str("\x1b[K");
        }
    }
    let c = m.cursor;
    out.push_str(&format!("\x1b[{};{}H", c.y.min(rows.saturating_sub(1)) + 1, c.x.min(cols.saturating_sub(1)) + 1));
    if c.visible {
        out.push_str("\x1b[?25h");
    }
}

pub fn run(mut conn: Conn, session: u32) -> io::Result<()> {
    if !ferma_pty::is_terminal(0) || !ferma_pty::is_terminal(1) {
        return Err(io::Error::other("attach needs a terminal"));
    }
    // The tab this runs in: what it shows would change what it shows, without end.
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    if is("FERMA_SESSION", &session.to_string()) && is("FERMA_RUN", conn.run()) {
        return Err(io::Error::other(format!("session {session} is the tab this runs in")));
    }
    // Before the terminal is changed: whatever ends attach gives it back as it was.
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGWINCH};
    let mut signals = signal_hook::iterator::Signals::new([SIGWINCH, SIGTERM, SIGHUP, SIGINT])?;
    let (cols, rows) = ferma_pty::terminal_size(1).unwrap_or((80, 24));
    let size = Arc::new(Mutex::new((cols, rows)));
    conn.send(&Msg::Attach { session, cols, rows })?;
    let writer = Arc::new(Mutex::new(conn.writer()?));
    let raw = ferma_pty::RawMode::enable(0)?;
    let mut stdout = io::stdout().lock();
    write!(stdout, "\x1b[?1049h\x1b[H\x1b[2J")?;
    stdout.flush()?;

    // Keyboard -> session.
    {
        let writer = Arc::clone(&writer);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut stdin = io::stdin().lock();
            loop {
                let n = stdin.read(&mut buf).unwrap_or(0);
                let mut w = writer.lock().unwrap();
                if n == 0 {
                    w.shutdown();
                    return;
                }
                let bytes = &buf[..n];
                if let Some(i) = bytes.iter().position(|&b| b == DETACH_KEY) {
                    let _ = w.send(&Msg::Input { session, bytes: &bytes[..i] });
                    w.shutdown();
                    return;
                }
                if w.send(&Msg::Input { session, bytes }).is_err() {
                    return;
                }
            }
        });
    }
    // Window size -> session.
    {
        let writer = Arc::clone(&writer);
        let size = Arc::clone(&size);
        std::thread::spawn(move || {
            for signal in signals.forever() {
                if signal != SIGWINCH {
                    writer.lock().unwrap().shutdown();
                    return;
                }
                if let Some((c, r)) = ferma_pty::terminal_size(1) {
                    *size.lock().unwrap() = (c, r);
                    let _ = writer.lock().unwrap().send(&Msg::Resize { session, cols: c, rows: r });
                }
            }
        });
    }

    let mut mirror = Mirror::default();
    let mut out = String::new();
    let mut note = None;
    let mut refused = None;
    while let Ok(msg) = conn.recv() {
        match msg {
            Msg::Screen(u) => {
                if mirror.apply(&u).is_err() {
                    // Give the credit back; fermad resends the whole screen. A failed send
                    // means Ctrl+] already closed the connection: attach is over.
                    if writer.lock().unwrap().send(&Msg::FrameReady).is_err() {
                        break;
                    }
                    continue;
                }
                let (c, r) = *size.lock().unwrap();
                if u.full {
                    out.push_str("\x1b[0m\x1b[H\x1b[2J");
                }
                draw(&mut mirror, c as usize, r as usize, &mut out);
                stdout.write_all(out.as_bytes())?;
                stdout.flush()?;
                out.clear();
                if writer.lock().unwrap().send(&Msg::FrameReady).is_err() {
                    break;
                }
            }
            Msg::SessionEvent { session: s, event: Event::Closed } if s == session => {
                note = Some(format!("session {session} closed"));
                break;
            }
            Msg::Error { text } => {
                refused = Some(text.to_string());
                break;
            }
            _ => {}
        }
    }
    write!(stdout, "\x1b[0m\x1b[?25h\x1b[?1049l")?;
    stdout.flush()?;
    drop(raw);
    if let Some(n) = note {
        eprintln!("fermactl: {n}");
    }
    refused.map_or(Ok(()), |e| Err(io::Error::other(e)))
}
