//! Feeds a byte recording to a terminal and prints the resulting screen.
//!
//!     cargo run -p ferma-core --example replay -- <file> [COLSxROWS]
//!
//! The screen is framed; the cursor cell is shown as '▒' when it is empty.

use ferma_core::{Config, NoScrollback, Terminal, cells_to_text};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: replay <file> [COLSxROWS]");
        std::process::exit(2);
    };
    let (cols, rows) = args
        .next()
        .and_then(|s| s.split_once('x').and_then(|(c, r)| Some((c.parse().ok()?, r.parse().ok()?))))
        .unwrap_or((100, 30));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        std::process::exit(1);
    });
    let mut t = Terminal::new(cols, rows, Config::default());
    t.advance(&bytes, &mut NoScrollback);
    let c = t.cursor();
    println!("┌{}┐", "─".repeat(cols));
    for y in 0..rows {
        let mut line = String::new();
        let row = t.row(y);
        for (x, cell) in row.iter().enumerate() {
            if cell.kind() == ferma_core::CellKind::WideTail {
                continue;
            }
            if (x, y) == (c.x, c.y) && cell.is_empty() {
                line.push('▒');
            } else {
                cells_to_text(std::slice::from_ref(cell), t.graphemes(), &mut line);
            }
        }
        println!("│{line}│");
    }
    println!("└{}┘", "─".repeat(cols));
    println!("cursor {},{}  history {} rows  heap {} KiB", c.x, c.y, t.history_len(), t.heap_bytes() / 1024);
}
