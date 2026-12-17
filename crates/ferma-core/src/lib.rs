//! Terminal state machine for Ferma: bytes in, screen state out.
//!
//! The crate does no I/O and has no platform dependencies. See docs/architecture.md
//! and docs/memory-model.md for the design.

mod cell;
mod charset;
pub mod find;
mod grid;
mod hash;
mod osc;
mod sgr;
mod style;
mod tables;
mod term;

pub use cell::{Cell, CellKind};
pub use grid::RowFlags;
pub use style::{Attrs, Color, ColorKind, Style, StyleId, StyleTable, UnderlineStyle};
pub use tables::{GraphemeTable, Link, LinkTable, cells_to_text};
pub use term::{
    Config, CursorShape, CursorView, Event, EvictedRow, Modes, NoScrollback, OSC_BUFFER, Progress, SNAPSHOT_FORMAT,
    Scrollback, Terminal,
};
