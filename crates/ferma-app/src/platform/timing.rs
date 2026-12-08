//! FERMA_DEBUG_TIMING=1: start-up and response marks on stderr, in milliseconds since the
//! process started (NFR-PERF-8; scripts/bench-terminals/startup.py reads them). Without the
//! variable every mark is one load of a flag.

use std::sync::OnceLock;
use std::time::SystemTime;

static START: OnceLock<Option<SystemTime>> = OnceLock::new();

/// The marks a window still owes to its next frames.
#[derive(Default)]
pub struct Timing {
    /// The next frame shown.
    pub frame: Option<&'static str>,
    /// The next frame with a screen from fermad.
    pub screen: Option<&'static str>,
    /// A new tab was asked for while this tab was in front: marked when another one is.
    pub tab_from: Option<u32>,
}

impl Timing {
    /// A frame went to the screen; `network`: it shows a screen from fermad.
    pub fn presented(&mut self, network: bool, active: u32) {
        if let Some(what) = self.frame.take() {
            mark(what);
        }
        if network && let Some(what) = self.screen.take() {
            mark(what);
        }
        if self.tab_from.is_some_and(|from| from != active) {
            self.tab_from = None;
            mark("tab_frame");
        }
    }
}

/// Whether marks are printed; read once.
pub fn on() -> bool {
    START.get_or_init(|| std::env::var_os("FERMA_DEBUG_TIMING").and_then(|_| ferma_pty::self_start_time())).is_some()
}

/// Prints `ferma: timing <what> <ms>`.
pub fn mark(what: &str) {
    if !on() {
        return;
    }
    let Some(Some(start)) = START.get() else { return };
    let ms = SystemTime::now().duration_since(*start).map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    eprintln!("ferma: timing {what} {ms:.1}");
}
