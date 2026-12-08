# ADR-0013. A tab group per window, a connection per window

[Русский](0013-tab-group-per-window.ru.md) · **English**

Status: accepted, 2026-12-06. Refines ADR-0004. Closing a window and the last window changed in [ADR-0014](0014-closing-ends-sessions.md).

## Context
FR-WIN-4 asks for several windows and for moving a tab between them. ADR-0004 kept one tab list in `fermad` and one
window in the client; sessions must still outlive every window (FR-WIN-3, FR-TAB-9), and the client keeps the screen of
one tab per window only (NFR-MEM-6).

## Decision
`fermad` keeps one tab group per window: tabs, order, the tab in front, and the window client showing it. Each window of
the app has its own connection; tab messages act on that connection's group, and `WindowState` carries its tabs plus the
number of groups no window shows. Groups outlive their windows, so the next start opens all of them again. A tab moves
with `TabToWindow` or into a new window with `WindowAttach { adopt }`; closing a window moves its tabs into another
(`WindowClose`), and the last window only hides. Protocol version 6.

## Consequences
Every window costs a connection, a network thread, a renderer with its glyph atlas and a Metal layer, so memory grows
with windows, not with tabs. The client keeps windows in a list by number and routes AppKit callbacks by it. Shared
things (settings, the Dock badge, notifications) are coordinated across windows on the main thread.

## Rejected alternatives
- One connection for all windows with a window id in every message: fewer threads, but every message and the frame
  credit of section 5.3 would need a window id, and a slow window would hold the others back.
- Native NSWindow tabs: see ADR-0004.
- Closing a window kills its tabs: a session would end with a window, against FR-WIN-3.
