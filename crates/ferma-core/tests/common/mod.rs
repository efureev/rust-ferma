#![allow(dead_code)]

use ferma_core::{Config, EvictedRow, NoScrollback, Scrollback, Terminal};

pub fn term(cols: usize, rows: usize) -> Terminal {
    Terminal::new(cols, rows, Config::default())
}

pub fn term_with_history(cols: usize, rows: usize, max_history: usize) -> Terminal {
    Terminal::new(cols, rows, Config { max_history, ..Config::default() })
}

pub fn feed(t: &mut Terminal, s: &str) {
    t.advance(s.as_bytes(), &mut NoScrollback);
}

/// Visible text without trailing empty rows.
pub fn screen(t: &Terminal) -> String {
    t.visible_text().trim_end_matches('\n').to_string()
}

#[derive(Default)]
pub struct Collect(pub Vec<(u64, String)>);

impl Scrollback for Collect {
    fn evict(&mut self, row: EvictedRow<'_>) {
        self.0.push((row.abs, row.text()));
    }
}
