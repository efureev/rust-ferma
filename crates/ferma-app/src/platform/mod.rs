//! The platform layer of the window: AppKit, Metal layers, notifications. `unsafe` is
//! allowed here with a `SAFETY:` comment (CLAUDE.md, invariant 7).

pub mod about;
pub mod app;
mod hotkey;
mod key_field;
mod net;
mod notices;
pub mod notify;
pub mod overview;
mod palette;
pub mod settings;
pub mod start;
mod tabbar;
#[cfg(feature = "appkit-tests")]
pub mod testing;
pub mod text_window;
pub mod timing;
pub mod update;
pub mod view;
