# ADR-0001. Own emulation core on vte

[Русский](0001-own-core-on-vte.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
The top priority is memory. It is almost entirely determined by the grid and history format. In `alacritty_terminal` a cell
takes 24 bytes, and history is the same cells; 10 sessions of 100 thousand rows each come to about 2.9 GB.

## Decision
We take a ready-made parser (`vte`) and write the grid, styles and history ourselves (`ferma-core`, `ferma-history`):
an 8-byte cell, styles in a shared table without duplicates, old history in compressed form (docs/memory-model.md).

## Consequences
TUI compatibility is now our responsibility: we need recordings of real output, snapshots, esctest and vttest.
In return the memory model and the parsing fast path are under our control.

Clarifications after implementation (2026-12-05):
- `vte` is included without `std`, so that the OSC buffer is fixed (64 KiB) rather than growing without limit.
- In `vte` 0.15 a loss of bytes was found when UTF-8 is split between calls; the core works around it itself
  (docs/architecture.md, section 7). If the bug is fixed in `vte`, the workaround can be removed.

## Rejected alternatives
- `alacritty_terminal`: reliable, but the cell and history format cannot be changed.
- `vt100`: simpler, but also without history memory management.
- Own parser: `vte` is already good, there is no gain.
