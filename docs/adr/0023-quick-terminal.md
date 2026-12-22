# ADR-0023. The quick terminal: a panel that does not bring Ferma forward, and a marked group of tabs

[Русский](0023-quick-terminal.ru.md) · **English**

Status: accepted, 2026-12-22. Refines ADR-0013 (each window has a group of its own), ADR-0014 and FR-WIN-3 (the last session
closed, Ferma quits).

## Context
FR-WIN-11: one window per Mac at an edge of the screen is called by a shortcut from any program, a full-screen one included, and
goes away the same way. It has to appear in 100 ms at most, cost nothing while hidden, and give the keyboard back where it was. What
and why: [design/quick-terminal.md](../design/quick-terminal.md).

## Decision
- **A panel that does not activate.** An `NSPanel` with `NonactivatingPanel`: it has the keyboard, and the program that was in front
  stays there. So over a full-screen program the Space does not change, and on hiding there is nobody to bring back. Its behavior is
  `FullScreenAuxiliary` and `CanJoinAllSpaces`; without Keep Open a change of the Space hides it.
- **The shortcut through Carbon** (`RegisterEventHotKey`, `platform/hotkey.rs`). macOS gives Ferma its own shortcut and nothing
  else, and no permission is needed. It is kept by the place of the key: `below_esc` takes both of its codes, 10 and 50.
- **The window is the same `App`,** with a field `quick`. Tabs, the bar, the session line, the palette and the cards are the same
  ones; only `platform/app/quick.rs` is its own: showing, hiding, place and size. The window is made at the first call, and at the start only when its tabs
  are there already. `ordinary()`
  tells it apart where an ordinary one is needed: Merge All Windows, the "in background" chip, Finder, the question about quitting.
- **One marked group in `fermad`** (`daemon/quick.rs`, protocol 35). Only `QuickAttach` shows it, no ordinary window
  gets it, and `fermactl new` lands in it only while it is on the screen and was used last. The mark outlives a quit (`tabs.state`) and the handover at an update (FRMD 8).
- **The keyboard at once, the picture when it is ready.** The window becomes key while transparent, `fermad` sends the screen, the
  frame is drawn, and only then does the content slide in; with no screen in 100 ms the window shows the background of the theme.
  What is typed before the screen waits (4 KiB at most) and never goes to a tab that waits for Enter.
- **The layer moves, not the window.** A window standing beyond the edge would flash on the monitor next to it.
- **Ferma without windows.** While the quick terminal is on, `fermad` sends no `NoSessions`, and closing the last window does not
  quit Ferma: otherwise the shortcut would stop working.

## Consequences
A quick terminal that is off creates nothing. A hidden one is detached from its sessions (`Detach`): it has no screen and draws no
frames, and the screen comes anew when it is shown. With a second screen AppKit gives the keyboard late to the window that was
active there (`activeDisplayNotificationHandler`); while the quick terminal is coming it takes the keyboard back, once. Questions in
it are sheets, not `runModal`: a modal loop would stop the shortcut and the other windows too.

The last frame of the hidden window stays in memory, as with any window of Ferma: about 10 MB for one as wide as the screen.
WindowServer holds it: neither empty contents of the layer, nor a frame of one pixel, nor a new layer helped (the measurement is in
docs/testing.md, 2.1).

## Rejected options
- An ordinary window with `activateIgnoringOtherApps`: over a full-screen program it switches the Space, and on hiding one has to
  guess whom to bring back to the front.
- `CGEventTap` or `addGlobalMonitorForEvents`: they see every key press and need the Input Monitoring permission.
- A separate program for the quick terminal: a second process with Metal and fonts for one window.
- Keeping the screen of the hidden window fresh: memory and frames for a few milliseconds at showing.
