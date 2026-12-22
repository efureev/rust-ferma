# Pinned tabs and the context menu of a tab — specification

**English** · [Русский](pinned-tabs.ru.md)

Status: approved 2026-12-15, with the proposed options D-1…D-8. The requirements are in docs/tz.md (FR-TAB-15, FR-TAB-16,
FR-SES-12, FR-HIS-9), the decision and the measurements of what was built in ADR-0021.

## 1. What the user gets

A right click on a tab → **Pin Tab**. The tab goes to the left, with a pin in place of the close button. After a quit, a
restart of the Mac or a crash it comes back to its place with everything that was in it: the commands typed and all the
output. No program need run in it: the tab keeps its history without one.

![A window: pinned tabs at the left, the menu of a tab](../img/pinned-window.png)

Priorities: speed and looks. A pinned tab slows down neither the start, nor output, nor idling (section 7), and everything new
in the bar is drawn by the rules of ADR-0020: without a single frame of the terminal.

### What there was already, in the plans and in the code

| Found | Where | What is done with it |
|---|---|---|
| “Context menus of the tab and of the text” | roadmap, section 3 | The menu of the tab is made here whole; the menu of the text stays a task of its own |
| Mute Tab, “an item of the tab's menu together with this menu” | roadmap, FR-AG-10 | In the menu |
| “Tabs and history after a restart” | FR-SES-11 (C), roadmap, section 6 | Met for pinned tabs; open for the others |
| “Continue where I left off” (all tabs, no history) | roadmap, section 3 | A task of its own; the list of windows and tabs on disk made here will serve it |
| The picture of screen and history for an update without a stop | `handover.rs`, `snapshot.rs`, `History::hand_over` | The tab is saved in the same form: no format of its own |

There were no tasks on GitHub. A right click on the tab bar did nothing.

## 2. Scenarios

| ID | Scenario | What happens |
|---|---|---|
| P-1 | Pinned a tab, quit with Cmd+Q, opened Ferma the next day | The tab is at the left, the end of yesterday's output on the screen, a new shell in the same folder under a line |
| P-2 | Pinned ten tabs | One shell starts, in the tab in front. The others sleep: no process, no memory. Opened, a tab wakes |
| P-3 | The Mac restarted, Ferma crashed, the power went | The tab is there; at most the last minute of output is lost |
| P-4 | Typed `exit` in a pinned tab | The tab does not close: the history stays, Enter starts a new shell |
| P-5 | The tab held `claude` or a server started as its own command | What there was is shown; the command does not run until Enter is pressed |
| P-6 | Looking for yesterday's error | Scrolling, Cmd+F, Cmd+↑/↓ and Save History to File… work over all the history saved |
| P-7 | Cmd+W or the close button hit by mistake | A pinned tab has no close button, and Cmd+W asks: the saved history is deleted with the tab |
| P-8 | The tab is no longer needed | Unpin Tab (or a click on the pin): an ordinary tab that lives until it is closed |
| P-9 | Secrets in the history | Cmd+K and `clear` erase it on disk too, at once |

## 3. Looks

![States of a tab](../img/pinned-states.png)

- **Place.** Pinned tabs are at the left, before the others, with a gap of 9 pt between the two parts. A drag changes the order
  inside a part; no tab crosses the border. As the pinned ones are always first, their ⌘1…⌘8 do not change from start to start.
- **Width by the name:** 80 to 160 pt, the name at the left. Pinned tabs take at most half the room of the tabs; where room is
  short all but the one in front are at most 88 pt wide; those that still do not fit go under “+N” as the others do (FR-TAB-8).
  The one in front always shows.
- **The pin** is in the place of the close button and always shown: the tab is known at a glance, and the close button cannot be
  hit by mistake. It is drawn as an outline of its own, like the other signs of the bar; at least 3:1 to the ground in every
  built-in theme. Under the pointer it gets a ground, a click unpins.
- **The mark of sleep** is a circle of dashes ◌: no program, the history is there. The other marks are those of every tab: a
  pinned one shows ◆, ▲, ✓ and output in the back in the same way.
- **Motion.** Pin: the tab slides into its part and narrows (0.18 s, as when tabs are reordered), the close button turns into
  the pin (0.12 s). With Reduce Motion it is there at once.
- **Renaming** in a narrow tab: while the name is typed the tab widens to 160 pt.
- In lists (the menu of all sessions, “+N”, the palette) a pinned tab says “pinned”, one asleep “asleep”; in Cmd+P a pinned one has the pin.

### A tab that came back

![A tab with a shell and a tab with a command of its own](../img/pinned-restored.png)

- The history is on the screen before the shell has started: there is nothing to wait for.
- A quiet line `── saved Dec 15, 20:14 · new shell ──` parts the old from the new. The empty last prompt of the old shell is not
  shown (it is known by the marks of OSC 133).
- Opened, looked at and closed with nothing typed, the tab does not change: no lines and no empty prompts pile up, nothing is
  written to disk.

## 4. The context menu of a tab

A right click, Ctrl+click or a two-finger click on any tab. It acts on the tab that was clicked and does not switch to it; while
the menu is open that tab is lit.

| Item | When it is there |
|---|---|
| **Pin Tab** / **Unpin Tab** | always |
| **Rename…** | always |
| **Mute Tab** / **Unmute Tab** | always |
| — | |
| **Restart Tab Command** | the program ended or the tab sleeps |
| **Save History to File…** | always |
| **Show Folder in Finder**, **Copy Folder Path** | the folder is known and on this Mac |
| — | |
| **Move Tab to New Window** | the window has another tab |
| **Keep Tab in Background** | the program has not ended and the tab does not sleep (as in the palette) |
| — | |
| **Close Other Tabs** | there is something to close; pinned ones stay |
| **Close Tab** | always |

- A system menu (`NSMenu`): looks, keyboard and VoiceOver are those of macOS. Items that do not apply are hidden, not grey.
- No shortcuts in the menu: they act on the tab in front, the menu on the one that was clicked.
- Every item has a way without the mouse: Pin Tab is in the Shell menu, in the palette and on **⌃⌘P** (`[keys]` action `pin_tab`);
  the others are in the palette, where they were already.
- A right click inside the terminal is as before: it goes to the program that reads the mouse.

## 5. Behaviour

### 5.1 What is saved

The name, the folder, the command with its arguments, Mute Tab, the place among the tabs, the window with its size and place. The
history whole: the commands typed and all the output, with colours, links and the marks of commands, within the history budgets
(1 GB a tab by default).

Not saved: programs themselves and their environment; how long commands took, for the tooltip of a mark; tabs that are not
pinned. A full-screen program (vim, htop, an agent in full-screen mode) draws on the alternate screen and does not reach the
history (AT-5), so a whole conversation with such an agent cannot be brought back. Its last frame is kept, as rows at the end of
the history.

### 5.2 What each way of closing does

| Action | A pinned tab |
|---|---|
| Cmd+Q, the close button of the last window | Saved; a question only when work runs in it, as now (FR-WIN-3), and it says that the history stays |
| The close button with another window open | Moves to the other window, into its left part, with the program that runs in it |
| Keep in Background | With work, goes on with it; without, falls asleep |
| Cmd+W, Close Tab | A question: “Close pinned tab “api”? Its saved history (14,032 lines) will be deleted.” — Close and Delete History / Cancel |
| Close Other Tabs | Left alone |
| `exit`, Ctrl+D, the program ended | Stays with its history; Enter starts it again. Ferma does not quit |
| `fermactl kill` | The program ends, the tab stays |
| Log out, `fermactl shutdown` | Saved; with no time given, the last save stays |
| An update of Ferma | Programs go on, the pin stays |

### 5.3 Sleeping and waking

- A tab asleep wakes when it is shown. One with the default shell starts the shell by itself; one with a command of its own waits
  for Enter: running `deploy.sh` again unasked is dangerous.
- The folder is gone: the shell starts in the home folder, and the line says so; a command of one's own does not run (as Restart
  Tab Command).
- Until the user has typed something, a `clear` in the shell's start-up files erases nothing saved.
- At the start the windows that had pinned tabs open, with the size and place they had; when that screen is gone, on the main one.
  In front is the tab that was, or, when that one was not pinned, the pinned one opened last.
- One asleep sends no notifications, is not counted on the Dock, and Cmd+J passes it by.

**The history comes as it is scrolled to.** Opening a tab reads only the screen with the last 2000 rows (`screen.state`) and the
index of where each block is (`seg*.ix`). The history itself stays in the segments. Scrolling, Cmd+Home, a jump to a prompt or to a
match read one block (64 KiB of text, hundreds of rows) and keep four in memory at the most; the window gets only the rows that
are seen. The length of the history is known at once, without reading the rows. Ferma read its history this way before
(docs/memory-model.md, 6.3); only reading the index from disk is new. Only search and Save History to File… go through all of it,
on threads of their own and block by block.

### 5.4 Messages

- The first pin (once a user): ““api” is pinned. It comes back with its history when you open Ferma again; the history stays on
  this Mac.” It goes by itself.
- Unpinning: ““api” is unpinned. Its history goes when the tab closes.” with a button **Pin Again**; it goes by itself.
- Keeping history on disk is off (`history.disk = false`): the tab is pinned without its history, the message says so and leads to
  Settings → History. The setting is stronger than a pin: it was chosen for privacy. Turned off with tabs already pinned,
  nothing new is written; what was saved before stays until the tab is closed or cleared.
- The tab could not be saved on quitting (the disk is full): Ferma does not quit in silence but asks: Quit Anyway / Cancel.

### 5.5 How much is kept and when it is deleted

**There is no time limit:** the history is on disk as long as the tab is pinned, however long Ferma stays closed. Nothing is
deleted for its age (D-7).

| What was done | The history on disk |
|---|---|
| Cmd+W or Close Tab, answered with Close and Delete History | Deleted at once and for good: ⇧⌘T brings the tab back, but without the history |
| Cmd+K, `clear` | Erased at once, the tab stays pinned |
| Unpin Tab | Stays, but lives on as that of an ordinary tab: until it is closed or Ferma quits |
| The output outgrew the limit | Only the oldest lines go |
| Cmd+Q, a restart, a crash, an update, `exit` in the shell | Stays |
| Ferma was removed from the Mac | Stays until the folder of 6.2 is deleted |

| Limit | Default | Setting |
|---|---|---|
| A tab | 1 GB of compressed history; and at most 65,536 blocks, about 4 GB of text | `history.cold_mb` |
| All tabs, the ordinary ones too | 10 GB | `history.cold_total_mb` |

A log of 1 GB (9.3 million lines) takes 146 MB on disk (docs/testing.md, 2.1). Over the limit of all tabs the old lines of ordinary
tabs go first, then those of the largest pinned one; the tab itself never goes. The room pinned tabs take is a line in Settings →
History: “Pinned tabs: 3 tabs, 412 MB”.

### 5.6 When the room ends

Ferma used to say nothing of the history limit: old lines went in silence. That is enough for an ordinary tab, but a pinned one
promised to keep them, so the loss is told of beforehand.

![Cards about the limits](../img/pinned-limits.png)

| What happened | What is seen |
|---|---|
| A tab's history is 90% full | A card “History of “server logs” is 90% full” with the buttons **History Settings…** and **Save to File…** |
| The limit of the tab is reached | No new card: the oldest lines go, and the history starts with a line “older lines removed · history limit” |
| Pinned tabs took 90% of the limit of all tabs | A card “Pinned tabs use 9 GB of 10 GB” with the button **History Settings…** |
| No room on the disk | The card there was, “The disk is full” (NFR-REL-5); of a pinned tab it says that new output will not be saved |
| Quitting while the tab cannot be saved | A question in a window of its own: **Quit Anyway** / **Cancel**; the only one, the rest are cards |
| Many tabs are pinned | Nothing: their number has no limit, those that do not fit go under “+N” (section 3) |

- A card is an ordinary message of Ferma (ADR-0019): at the lower right, waiting for an answer; it takes no keys and draws no frames
  of the terminal. There are no macOS notifications: nothing urgent happened. The window that has the tab shows it.
- One a tab. It comes again only when the history was erased or the limit raised and it reached 90% once more; a restart of Ferma
  does not repeat it (the mark is in `tabs.state`). Output that ran past 90% to the limit at once gives one card, saying that old
  lines go already.
- The percentage is the larger of two: room on disk and the number of blocks. It is looked at when a block has landed on disk,
  without timers.
- A limit raised in the settings holds for a pinned tab at once (for others, for new tabs), and the limit on the number of blocks
  rises with it: otherwise the setting would not help logs, which reach the blocks first (721 MB in a measurement).

## 6. How it is built

### 6.1 The ways there were

| Way | For | Against |
|---|---|---|
| **A. The tab is saved to disk and sleeps (chosen)** | Survives a restart and a crash; one asleep costs nothing; nearly all the code is there: the form of the hand-over (FR-SES-10), history segments, groups of windows | Needs writing as it works and a folder of its own |
| B. `fermad` keeps pinned sessions after a quit | Nearly free to build | Does not survive a restart, processes and memory in the background, against ADR-0014 |
| C. Export to text on closing, `cat` on opening | Simple | Colours, links and marks are lost; a gigabyte is written again at every quit; a crash loses everything |

### 6.2 Storage

`~/Library/Application Support/Ferma/pinned/<socket>/`, folders 0700, files 0600. Not `Caches`: macOS clears that by itself. The
folder is kept out of Time Machine.

| File | What is in it | When it is written |
|---|---|---|
| `tabs.state` | Windows, order, names, folders, commands (about 200 B a tab) | On a change; the only one read at the start |
| `<tab>/screen.state` | Screen, hot history, the block being filled: `Terminal::snapshot` and `History::hand_over` without the index, zstd | By the rules of 6.3 |
| `<tab>/seg*.ix` | The index of a segment: 32 bytes a block of history; one that is lost is made again from the headers of the blocks | Appended with its segment, deleted with it |
| `<tab>/seg*.fz` | The rest of the history, in segments of the format there was | Appended while output comes |

- Pin moves the folder with the history already written by a rename: at once, whatever its size. Unpin moves it back.
- Every state file carries its format and a checksum and is replaced whole (`rename`). A damaged `tabs.state` is made again from
  the folders of the tabs; a damaged `screen.state` gives a tab with the history of its segments and a message. An older Ferma
  leaves a format it does not know alone. A tab that `tabs.state` does not name comes back from its folder; a closed one does
  not: its folder is gone.

### 6.3 When it is written

The loop of `fermad` takes the picture; compressing and the disk are the history thread's.

- **The output fell silent** for `idle_after` (5 s): there is a wakeup for that already. At most once a minute a tab; with output
  that never stops, once a minute.
- **A block of history is full:** into a segment at once, without waiting for the warm tier to overflow. The warm budget stays as a
  reserve for a slow disk, so no rows are lost in a flood either.
- **Quit, SIGTERM, `exit`, a restart of the command:** at once, before programs end.
- **Cmd+K, `clear`:** the files are deleted at once: what was erased does not come back after a crash either. The new state is
  written right after. With a program that erases the history with every frame (agents draw so) the old one waits for the new
  one, a minute at the most: else the tab would come back empty after a crash. So does a second `clear` within a minute, until
  5 s of silence; Cmd+K never waits.
- Nothing changed, nothing is written.

The disk budget of all tabs counts the pinned ones too, those asleep included (the size of their history is in `tabs.state`); what is
deleted first is in 5.5. Segments deleted for the budget while a tab sleeps are not taken for lost when it wakes: its history simply
starts later. There are no new settings.

### 6.4 What changes in the code

- **Protocol 26:** `SetPinned`, `WindowFrame`, `WindowPlaces`, `ConfirmUnsaved`; `SessionInfo` has bits for “pinned” and “asleep”;
  `ConfirmClose` carries the number of lines of saved history. Enter reaches a tab asleep as ordinary input. `fermad` keeps the order
  of the two parts: it is the same for all windows and `fermactl`.
- **Hand-over on an update:** format FRMD 4 adds the pin (and Mute Tab, which an update used to lose).
- **`fermactl`:** `pin ID`, `unpin ID`; `list` says “asleep”, `--json` has `pinned` and `asleep`.
- **The session** wakes in place: the same number of the tab, a new PTY under the screen and history there were.

## 7. Requirements for speed and memory

Measured before building, with a draft program over Ferma's core and history (release, Apple M5 Pro, macOS 27.2.1, medians of 40
runs, 2026-12-15):

| Tab | Picture in the loop | Compressing and writing on the history thread | File | Reading and restoring |
|---|---|---|---|---|
| 30 rows, 120×40 | 0.02 ms | 3.9 ms | < 1 KB | 0.08 ms |
| 400,000 rows of a log, 120×40 | 0.7 ms | 4.1 ms | 71 KB | 0.4 ms |
| 20,000 rows of a log, 120×40 | 1.9 ms | 5.3 ms | 65 KB | 1.0 ms |
| 20,000 dense rows, 220×60 | 2.7 ms | 4.2 ms | 37 KB | 3.1 ms |
| The disk limit: 1 GB of compressed history, 18 million rows | 0.7 ms | compressing 1.5 ms | 386 KB | 1.1 ms, from the SSD |
| The block limit: 4 GB of a log, 44 million rows, 721 MB on disk | 1.0 ms | compressing 3.8 ms | 818 KB | 2.4–2.7 ms, from the SSD |

For the last two (20 runs, the files put out of the system's cache): a jump to a random place of the history takes 0.2–0.3 ms, the
worst of 300 3.1 ms; the very beginning 0.2–0.4 ms. A process with such a tab open takes 6–9 MB, after 2000 jumps 7–10 MB.

| ID | Requirement | Target |
|---|---|---|
| NFR-PERF-12 | Start with 20 pinned tabs | the first frame at most 5 ms later than without them (NFR-PERF-8) |
| NFR-PERF-13 | Opening a tab that sleeps | its history on the screen ≤ 30 ms after the press, without waiting for the shell |
| NFR-PERF-14 | Saving a tab | the loop of `fermad` busy ≤ 4 ms (NFR-PERF-3); the disk only on the history thread |
| NFR-PERF-15 | 1 GB of output in a pinned tab | speed within 5% of an ordinary one, not one row lost beyond the budget |
| NFR-PERF-16 | Cmd+Q with 20 pinned tabs | the window goes at once, everything on disk ≤ 0.5 s |
| NFR-MEM-10 | A tab asleep | 0 processes, ≤ 2 KiB in `fermad`, ≤ 16 KiB in the window |
| NFR-IDLE-5 | Pinned tabs at rest | 0 wakeups and 0 writes to disk |
| NFR-REL-8 | `kill -9` of any process of Ferma, a power cut | the tab comes back in a state not older than 60 s |

With output that does not stop for a whole day this is about 100 MB written a tab besides the history itself (71 KB once a minute);
for a tab at its limit it would be up to 1.2 GB, as the index is in the same file in this measurement and is written whole. So it
went into files beside the segments that are only appended to (6.2).

## 8. Edge cases

| Case | Behaviour |
|---|---|
| All tabs are pinned, the last ordinary one was closed | The window stays with the pinned ones |
| The pinned tab is the only one, Cmd+W | The question; after the deletion Ferma quits, as now |
| ⇧⌘T after a pinned tab was deleted | Comes back as an ordinary tab without its history, as now |
| Merge All Windows, a move to another window | Stays pinned, goes into the left part |
| The window has another width | The history is laid out again (FR-VT-13) |
| Ferma is opened right after Cmd+Q while the old programs still end | The same `fermad` gives the tabs back, no second one starts |
| Started from Finder or by `fermactl new` | The pinned tabs come back, the new tab goes after them and in front |
| A file or a segment was deleted from outside | “part of the history is unavailable” (NFR-REL-6), the rest reads |
| Back to an older version of Ferma | Pinned tabs are not seen, the files are whole; a newer version brings them back |

## 9. What changes in rules made before

- FR-HIS-5, NFR-SEC-2 (“history files are deleted with the session”): for a pinned tab, with the tab or by Cmd+K. That is the point
  of the feature, but the trace on disk lives longer: only the owner can read the files, and they are not encrypted (only by
  FileVault).
- FR-SES-5 (`exit` closes the tab), FR-TAB-3 (Cmd+W), FR-WIN-3 and ADR-0014 (closing ends everything): an exception for pinned tabs,
  section 5.2.
- New requirements: FR-TAB-15 (a pinned tab), FR-TAB-16 (the context menu), FR-SES-12 (sleeping and waking), FR-HIS-9 (the saved
  history), acceptance AT-11.

## 10. Acceptance (AT-11)

1. Three tabs: a shell with 5000 rows of coloured output, `claude` as its own command, 1 GB of `cat`. Pin them, remember the screen,
   Cmd+Q, open: the order, names, folders and the screen are the same; scrolling reaches the start within the budget; Cmd+F finds
   what is old.
2. The same after `kill -9` of `fermad` and after a real restart of the Mac.
3. Every row of the tables in 5.2 and 8 is a test of `fermad` or an AppKit scenario, each with a red check.
4. The picture of a tab that came back equals the saved one cell by cell (recordings of Claude Code, vim, `git log`).
5. All the numbers of section 7, “before” and “after” by turns, in docs/testing.md.
6. Pictures of the window in the dark, the light and the Classic theme, at 1× and 2×, with 1, 10 and 50 tabs, with Reduce Motion; the
   contrast of the pin by a test over all built-in themes.

## 11. Order of work

1. Pinning and the menu: the two parts, the pin, motion, the menu, ⌃⌘P, the palette, `fermactl`.
2. Saving and coming back: the folder, writing, sleeping and waking, quitting and a restart.
3. Crashes and updates: a full disk, damaged files, `kill -9`, format FRMD 4, budgets.
4. Place and size of windows, measurements, documents in two languages, a check with the `verify` skill.

It is released only as a whole: Pin without saving would promise what it does not do.

## 12. Not now

Bringing programs back and `claude --resume` (a roadmap item of its own), bringing back tabs that are not pinned, groups and colours
of tabs, syncing between Macs, encrypting the history, the context menu of the terminal, a menu on the empty part of the bar.

## 13. Decisions

| № | Question | Decision | What else was looked at |
|---|---|---|---|
| D-1 | When the shell of a tab that came back starts | When the tab is opened: the start is instant with any number of tabs | All at once: ten shells and their memory at every start |
| D-2 | Cmd+W on a pinned tab | Ask: the history is deleted | Close in silence, or not close at all |
| D-3 | A tab with a command of its own | Waits for Enter | Run it by itself: what must not be repeated would be too |
| D-4 | One of several windows was closed | Its pinned tabs move to another window | They sleep until the next start: until then they are not seen |
| D-5 | Time Machine | Do not copy: histories hold secrets and change fast | Copy |
| D-6 | The shortcut of Pin Tab | ⌃⌘P, changed in `[keys]` | No shortcut |
| D-7 | How long the history is kept | No time limit: only the user or the size limit deletes | Delete lines older than N days: a new setting |
| D-8 | Whether to warn of the limit | One card a tab at 90% | In silence, as before; or a macOS notification |
