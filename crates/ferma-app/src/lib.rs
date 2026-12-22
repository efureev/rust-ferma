//! The Ferma window. `draw`, `keys`, `links`, `state` and `theme` need no AppKit and are
//! tested as plain functions; `platform` is the AppKit layer.

pub mod clipboard;
pub mod draw;
pub mod find;
pub mod keys;
pub mod links;
pub mod palette;
#[allow(unsafe_code)]
pub mod platform;
pub mod quick;
pub mod state;
pub mod status;
pub mod tabbar;
pub mod theme;
