# ADR-0012. Settings window over the settings file

[Русский](0012-settings-window-over-the-file.ru.md) · **English**

Status: accepted, 2026-12-06. Refines ADR-0011.

## Context
Settings live in `~/.config/ferma/config.toml` (FR-CFG-1), which people keep in their dotfiles, often as a symlink.
Editing it by hand needs the README at hand; nothing applied without a restart (FR-CFG-3). A settings window
(FR-CFG-6) must not take the file away from those who edit it, and must cost nothing while closed.

## Decision
A native window, Ferma → Settings… (Cmd+,), on AppKit controls, built when opened and released when closed. The file
stays the only source of truth: the window rewrites in place only the keys whose value changed, keeping comments,
order and unknown keys, and writes through a symlink. After a save, and when Ferma comes to the front with a changed
file, the window reads the file again and tells `fermad` to read it too (`ReloadSettings`, protocol version 4).

## Consequences
One place for settings, both for the window and for the file; hand edits apply on the next activation. The settings
crate gets a writer for its subset of TOML. Settings that shape a session at its start (command, history per session)
apply to new tabs; the panes say so.

## Rejected alternatives
- Settings drawn inside the terminal window: no VoiceOver, no system controls (colour panel, font list), more code.
- A separate store (`NSUserDefaults`) next to the file: two sources of truth that disagree.
- Watching the file all the time (kqueue): one more thread or source for a rare event; activation and the window's
  own saves cover how the file changes.
