# Architecture decisions

[Русский](README.ru.md) · **English**

A new decision or the reversal of an old one is a new file `NNNN-short-name.md` with its Russian copy `NNNN-short-name.ru.md`, following the existing ones. A reversed decision
is not deleted: its status is changed and a link to the new one is added.

| ADR | Decision |
|---|---|
| [0001](0001-own-core-on-vte.md) | Own emulation core on vte |
| [0002](0002-daemon-from-day-one.md) | Background process fermad from the first version |
| [0003](0003-metal-renderer-without-ui-framework.md) | Metal rendering without a UI framework |
| [0004](0004-own-tabs-in-single-window.md) | Own tabs in a single window |
| [0005](0005-no-async-runtime.md) | No async runtime: one I/O thread on mio |
| [0006](0006-tiered-history-with-byte-budgets.md) | Three-tier history with a byte budget |
| [0007](0007-panic-isolation-in-daemon.md) | Panics in fermad are isolated per session |
| [0008](0008-own-pty-layer-on-rustix.md) | Own PTY wrapper on rustix |
| [0009](0009-agent-status-via-hooks.md) | Agent statuses via hooks and fermactl |
| [0010](0010-macos-first.md) | macOS first |
| [0011](0011-appkit-without-winit.md) | Window on AppKit via objc2, without winit |
| [0012](0012-settings-window-over-the-file.md) | Settings window over the settings file |
| [0013](0013-tab-group-per-window.md) | A tab group per window, a connection per window |
| [0014](0014-closing-ends-sessions.md) | Closing and quitting end sessions; work stays when the user chooses |
| [0015](0015-own-updater.md) | An updater of its own instead of Sparkle |
| [0016](0016-shell-integration.md) | Command marks: OSC 133 in the row, zsh by itself |
| [0017](0017-history-search.md) | History search in fermad, a find bar in the frame |
| [0018](0018-session-line.md) | The session line: text on layers of its own, news from the shell's marks |
| [0019](0019-notices.md) | Messages as cards on layers of their own, drawn off the main thread |
| [0020](0020-tab-bar-title-bar.md) | The tab bar in the title bar: layers of their own, drawn off the main thread |
| [0021](0021-pinned-tabs.md) | A pinned tab lives on disk and sleeps |
| [0022](0022-agent-info-through-a-file.md) | What an agent tells of itself: a file its shell writes, read off the loop |
| [0023](0023-quick-terminal.md) | The quick terminal: a panel that does not bring Ferma forward, and a marked group of tabs |
| [0024](0024-command-for-an-agent-that-waits.md) | A command of the user's tells of an agent that waits |
