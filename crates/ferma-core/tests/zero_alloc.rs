//! NFR-MEM-7: after warm-up the hot path (parse + grid) does not allocate.

use ferma_core::{Config, NoScrollback, Terminal};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

/// Typical build/agent output: colours, wide and combined characters, wraps,
/// cursor movement, erasing, scrolling.
fn sample() -> Vec<u8> {
    let mut s = String::new();
    for i in 0..400 {
        s.push_str(&format!(
            "\x1b[32m✓\x1b[0m test {i} \x1b[1;38;5;{c}mok\x1b[0m 漢字 e\u{301} {pad}\r\n",
            c = i % 16,
            pad = "x".repeat(i % 150)
        ));
        if i % 50 == 0 {
            s.push_str("\x1b[2K\x1b[1A\x1b[3;1H\x1b[K progress 42%\r\x1b[38;2;10;20;30mbar\x1b[m\r\n");
        }
    }
    s.into_bytes()
}

#[test]
fn steady_state_output_does_not_allocate() {
    let _profiler = dhat::Profiler::builder().testing().build();
    let data = sample();
    let mut t = Terminal::new(120, 40, Config::default());
    // Warm up: fill hot history so the ring has all its chunks, intern styles and graphemes.
    while t.history_len() < 2000 {
        t.advance(&data, &mut NoScrollback);
    }
    t.advance(&data, &mut NoScrollback);

    let before = dhat::HeapStats::get();
    let mut fed = 0;
    while fed < 32 << 20 {
        t.advance(&data, &mut NoScrollback);
        t.clear_dirty();
        fed += data.len();
    }
    let after = dhat::HeapStats::get();
    assert_eq!(
        after.total_blocks - before.total_blocks,
        0,
        "{} allocations while feeding {} MiB",
        after.total_blocks - before.total_blocks,
        fed >> 20
    );
}
