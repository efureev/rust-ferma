//! The platform layer of the window: AppKit, Metal layers, notifications. `unsafe` is
//! allowed here with a `SAFETY:` comment (CLAUDE.md, invariant 7).

pub mod about;
pub mod app;
mod net;
pub mod notify;
pub mod settings;
pub mod start;
pub mod view;
