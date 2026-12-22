# Glossary

[Русский](glossary.ru.md) · **English**

These words are used the same way in the documentation, code and commits.

**Absolute row number.** The sequence number of a row of session output from its start (`u64`). Does not change
when the row moves between history tiers. Scrolling, selection and search address rows by it.

**Agent status.** The state of a session from the user's point of view: working, needs an answer (the agent stands still), waiting for input, turn finished,
idle, exited, unknown.

**Budget.** A byte limit for a structure that grows with output: a history tier of a session or of all sessions
together. A budget is set in bytes, not in rows.

**Cell.** One grid position: 8 bytes, a character, a style number and flags.

**Changed rows (damage).** The set of screen rows that changed since the last sent frame.

**Client.** A process connected to `fermad`: the `ferma` window, `fermactl` or the text-mode `fermactl attach`.

**Cold tier.** zstd-compressed history blocks in files on disk.

**Conversation.** A talk with an agent, which the agent itself keeps under a number (a UUID). A tab remembers the number of the
one cut short in it (FR-AG-11). Not a session of Ferma, though Claude Code calls it a session.

**Fast path.** Parsing a run of printable ASCII bytes in bulk, bypassing the `vte` state machine.

**Footprint.** A process's physical memory use as estimated by macOS (`footprint`, Activity Monitor). The main
memory measure for non-functional requirements.

**Frame credit.** Permission from a client to send it the next frame. The client grants a credit after showing
the previous frame. This way `fermad` does not queue up frames for a slow client.

**Hook.** A command that an agent (Claude Code) runs on an event. Hooks call `fermactl status`.

**Hot tier.** The screen and the latest history rows in the row ring with cells. Fast random
access, mutable.

**Memory pressure.** The macOS signal that the system is low on memory. On it the warm tier is flushed to disk.

**Quick terminal.** A window at an edge of the screen that a shortcut calls from any program and hides (FR-WIN-11). One per Mac,
with tabs of its own. The other windows of Ferma are ordinary ones.

**Row ring.** Storage of the screen and hot history: rows in chunks of 64, the oldest row
is evicted when the ring rotates.

**Screen mirror.** A client-side copy of one session's screen (`ferma_proto::Mirror`): cells, the style,
grapheme and link tables, cursor and modes. Updated by `Screen` messages; its memory does not depend on history length.

**Session.** A PTY, the command started in it, screen state, history and metadata. Lives in `fermad`.

**Style.** Colors and text attributes. Stored in the terminal's style table; a cell holds a style number.

**Tab.** An element of the tab bar in a window. In the first version one tab shows exactly one session.

**Table compaction.** Removing styles, grapheme clusters and links that no cell refers to,
and renumbering the cells.

**Wakeup.** A thread leaving a wait in the kernel. When idle, Ferma processes have no wakeups.

**Warm tier.** Old rows in a compact encoding, lz4-compressed, in memory.

**Window.** An application window with a tab bar and the view of the active session. The app may have several; each
shows its own tab group kept in `fermad` (FR-WIN-4).

**Work (in a session).** What closing the session would cut short: a program in the foreground, a job of the shell
in the background or stopped, a tab with a command of its own. A shell waiting for input is not work. Ferma asks
before it cuts work short (FR-TAB-3, FR-WIN-3).
