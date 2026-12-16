# ADR-0021. A pinned tab lives on disk and sleeps

**English** · [Русский](0021-pinned-tabs.ru.md)

Status: accepted (2026-12-15). Requirements FR-TAB-15, FR-TAB-16, FR-SES-12, FR-HIS-9; the design is
[docs/design/pinned-tabs.md](../design/pinned-tabs.md). For pinned tabs it changes ADR-0014 (closing and quitting end
sessions) and the rule “history files go with the session”.

## Context

The owner asked for some tabs to be there the next time Ferma opens, even when nothing runs in them, with their whole
history: the commands and the output. Until now `fermad` kept the history and deleted it at the end of the session, and it
leaves with the last one itself. Speed and looks come first.

## Decision

- **A tab is in one of three states.** A session with its program; a session without one (it ended, or nobody has pressed
  Enter yet); an entry in the memory of `fermad` (name, folder, command) with everything else on disk. A tab that is shown
  is read from the disk and becomes a session; without a program and shown by nobody it becomes an entry again. The number
  of the tab stays the same.
- **The shell starts when the tab is shown**, not all of them at the start: starting does not depend on the number of tabs,
  and one asleep costs neither a process nor a screen in memory. A tab with a command of its own waits for Enter: running
  `deploy.sh` again unasked is not an option.
- **What is kept is what two `fermad`s already hand to each other** (FR-SES-10): the picture of the screen
  (`Terminal::snapshot`) and the history outside the segments (`History::save_state`). There is no screen format of its own.
- **A full block of history goes to disk at once**, into segments of the format there was; beside each is its index, 32 bytes
  a block. The oldest segment goes, its index goes: nothing is rewritten or compacted. One index for all, in the state file,
  would have to be written whole at every save: up to 818 KB a minute for a tab at its limit.
- **The state is one file, replaced whole.** The history thread forces the blocks to disk first, then writes the new file and
  renames it. Blocks newer than the state (`kill -9` between a block and a save) are cut off when it is opened: their rows
  are on the saved screen.
- **Nothing is saved until the first input**, and “clear the screen” and “erase the history” in the shell's start-up files
  erase nothing saved (`Terminal::hold_scrollback`). Opened, looked at, closed: the files are as before.
- **`fermad` keeps the order:** pinned tabs stand first after any change of the list. One rule for every insert and move, the
  same for windows and `fermactl`.
- **Deleting is a promise.** Closing the tab asks and deletes its folder; Cmd+K and `clear` erase on disk too. What is queued
  for writing then belongs to a history that is over and is not written.
- **The folder counts for more than the list.** A tab that `tabs.state` does not name comes back from its folder: the list
  may not have been written (a full disk, `kill -9`), or a version that knew nothing of the tab kept it. A closed one is
  known by having no folder: that is renamed to `gone-…` first and deleted then; a cleared tab keeps an empty one.
- **The last word of a program is kept until the disk takes it.** After `exit` the screen has lines of Ferma's own, and the
  state before them cannot be taken again: a save that failed keeps it in memory and is tried once a minute, and quitting
  asks.
- **The folder of the tab is a checked one** (FR-TAB-14): the one a new tab would take is kept, not the one a program named.
  The folder of all of them is 0700, this user's own and out of Time Machine; if that fails, the tab is not pinned.

## Numbers

Measured on an Apple M5 Pro, macOS 27.2.1, 2026-12-16; the conditions and the spread are in docs/testing.md, 2.1.

| What | Measured | Target |
|---|---|---|
| Taking the state in the loop of `fermad` (a draft program, 2026-12-15) | 0.02–2.7 ms | ≤ 4 ms (NFR-PERF-14) |
| Opening a tab with 1 GB on disk, 18 million rows (the same) | 1.1 ms from the SSD | — |
| Opening a tab asleep with 20,000 rows, a command of its own | median 1.7–1.9 ms, worst 2.4 | ≤ 30 ms (NFR-PERF-13) |
| Cmd+Q, 20 changed tabs | 188–191 ms, worst 195 | ≤ 500 ms (NFR-PERF-16) |
| First frame of the window: 0 pinned / 20 | 166.0 / 167.1 ms | at most 5 ms later (NFR-PERF-12) |
| 1 GB of output: an ordinary tab / a pinned one | 246 / 246 MB/s, base64 277 / 276 | within 5% (NFR-PERF-15) |
| A tab asleep in the memory of `fermad` | 0.81 KiB | ≤ 2 KiB (NFR-MEM-10) |

Quitting takes longer than it could: the segments of every tab are forced to disk before its state (3–4 ms a tab), so that a
power cut leaves no hole in the history. Beside programs that write to the disk all the time (one flush takes 60–200 ms
instead of 4) it is seconds: 3–9 s for 20 tabs.

## Limits

- Programs themselves do not come back. A full-screen program leaves only its last frame (AT-5).
- The files can be read by their owner only, but Ferma does not encrypt them.
- A crash loses the output after the last save: a minute at the most (NFR-REL-8).

## Alternatives

- **`fermad` keeps pinned sessions after a quit.** Nearly free to build, but it does not survive a restart of the Mac, keeps
  processes and memory in the background and goes against ADR-0014.
- **A text file on closing, `cat` on opening.** Colours, links and marks are lost; a gigabyte is written again at every quit; a
  crash loses everything.
- **All the shells at the start.** Ten tabs are ten shells and their memory every time, even when one is opened.
