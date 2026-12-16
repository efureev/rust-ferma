# Ferma — memory model

[Русский](memory-model.ru.md) · **English**

Memory is the top priority (docs/tz.md, section 1). This document describes where session data lives and how
its size is bounded.

## 1. Orders of magnitude

| Scenario | 24 B cell (as in Alacritty) | 8 B cell | Warm tier (≈1 B per character, ×5 compression) |
|---|---|---|---|
| 10k rows × 120 columns | ~29 MB | ~10 MB | ~0.3 MB |
| 10 sessions × 100k rows | ~2.9 GB | ~1 GB | ~30 MB |

Estimates are for fully filled rows. Hence the design: a small hot tier of 8-byte cells,
everything else in a compact compressed encoding.

## 2. Cell — 8 bytes

| Bits | Field |
|---|---|
| 0–20 | Unicode code point or cluster index in the grapheme table |
| 21–36 | Style index in the style table (`u16`, 0 — default style) |
| 37–38 | Kind: normal, wide, wide tail |
| 39 | Bits 0–20 hold a grapheme cluster index, not a code point |
| 40–55 | Hyperlink index (0 — no link) |
| 56–63 | Reserved |

A cell is `#[repr(transparent)] struct Cell(u64)` with accessor methods. Its size is pinned by a compile-time check.
An empty cell is code point 0; when erased it keeps the style with the background color (BCE).

## 3. Style, grapheme and link tables

A style is the foreground, background and underline color (default, palette index or RGB) and attributes (bold,
dim, italic, underline kind, blink, inverse, hidden, strikethrough), 16 bytes.

Styles, grapheme clusters and hyperlinks are stored **in one table per terminal** (screen and hot history
together) without duplicates. The pen's style index is computed once on an SGR change, so printing a run in one style
does not touch the table. An SGR that keeps the background keeps the erase style too, without a second lookup.
The tables hash with a keyed multiply-fold hash (`hash.rs`, as foldhash) instead of the standard SipHash: on
colourful output a lookup runs for every cell, and SipHash took a fifth of the core's time there. The key is drawn
per table, so output written to collide cannot aim at buckets it does not know.

The tables are bounded because program output fills them:

| Table | Limit |
|---|---|
| Styles | 16 Ki entries (up to 256 KiB of values plus the index); starts at 1024 and doubles |
| Grapheme clusters | 256 KiB of text; one cluster is at most 64 bytes, excess combining marks are dropped |
| Links | 256 KiB of URIs and ids; a URI longer than 2 KiB or an id longer than 256 bytes is dropped (the text is shown without a link) |

When a table is full, all tables are **compacted**: a pass over the hot tier cells and the cursor pens
marks live indices, the remaining entries are removed, the cells are renumbered. Code that holds a copy of
a cell or an index from a table re-reads them after a call that can compact the tables. If after
compaction a table is still more than three quarters full (very varied output), half of the hot
history moves to the warm tier, where rows are stored by value, and compaction is repeated. If the table
is still more than three quarters full (the visible screen itself holds more entries than the
budget allows), the next 1024 failures skip compaction: the new entry is dropped (character, link) or
replaced by the default style. The cost of compactions stays linear: a test requires at most one
compaction per kilobyte of hostile input.

Why not per-page tables as in Ghostty: the hot tier is small and bounded, so a full pass
over it is cheap and rare, and copying rows between pages does not require re-encoding styles.

## 4. Row ring

- Screen and hot history rows live in a **ring** on top of chunks of 64 rows of the current width.
- Chunks are added while the history grows to the limit; after that the ring rotates, and the oldest row
  moves to the warm tier (the `Scrollback` trait). While output is small, little memory is used: a session with short
  output holds one chunk.
- Rows move by number, not by cells: each ring position holds the number of a storage slot (four bytes a row),
  and a row's flags belong to its slot. Scrolling inside a region (DECSTBM, IL, DL, RI) rotates those numbers and
  clears the rows that come in, as Alacritty and Ghostty move row pointers; before, every row of the region was
  copied for each line, so a 40-row region cost forty row copies per newline. Until a region first scrolls, the
  slots are the positions and the hot path does not read them. A region from the first row on the main screen scrolls
  into the history (FR-VT-17): the screen goes up a row as a whole, and the rows below the region (usually one, a
  progress line) swap back down by slot number. A region that scrolls in place takes the soft wrap off the row
  moved up from its bottom, since what that row went on into stays below the region; a line wrapping right there gets
  it back (`wrap_line`), for it goes on in the row the region opened (FR-VT-13).
- Each slot also keeps how many cells from the start may hold something (four bytes, as Alacritty's `occ`): past it
  every cell is empty. Clearing a row that scrolls in and reading a row out into history stop there, so a short line
  costs what its text costs, not the width of the window. Writing to a row raises the mark (printing to the end of its
  run, any other change to the whole width); debug builds check the promise on every clear, so the fuzzers do.
- The **row header** is one byte of flags: soft wrap; *padding* (a wide character that did not fit left a blank in
  the last column); *fill* (the row was erased or scrolled in with a background colour, BCE: the blanks after its
  text reach the end of the row). They serve copying and reflow. Four more bits are the command marks of OSC 133
  (FR-HIS-8, ADR-0016): *prompt*, *running*, *done*, *failed*; they stay with the first row of their line through reflow and go
  with the row into every tier. The last bit, *current*, tells the core which prompt C and D mark; others do not see it.
- **Reflow** (FR-VT-13). A new width lays the primary screen and its hot history out again: rows joined by soft
  wrap become one line and are cut at the new width; padding is skipped while the next row still starts with its
  wide character, and a fill reaches the end of the line's last row at any width without making rows of its own.
  A row left without text by an erase or DCH is no longer the rest of the line above it. The cursor and the saved
  cursor follow their text; the cursor keeps its row on the screen, and the screen starts where it did when the
  cursor allows (short output at the top does not go up). Hot history keeps the cells it held, not its count of
  rows: narrower, the same text takes more rows and stays hot, so it comes back whole when the window is wide
  again; never more cells than before and never past 16 MiB. What does not fit goes to the warm tier numbered
  on. Not reflowed: the alternate screen (its program redraws on SIGWINCH), rows already in the warm and cold
  tiers (their numbers are fixed; a view scrolled that deep shows them as they were cut). The screen goes down
  for text below a cursor moved up as far as the cursor stays on it; what still does not fit below it is
  dropped. A saved cursor (DECSC) whose row went up into history comes back on the top row. A session handed
  over from a `fermad` without these marks keeps a cell a wide character left as a blank of its line. Two passes over the hot rows without a copy of them: 1.6–2.8 ms for
  2000 rows of 200 columns (testing.md, 2.1).
- A width change, history clear (ED 3) and history reset under style pressure rebuild the ring from scratch
  and free extra chunks.
- A chunk pool returning memory via `madvise` is not done yet: chunks are freed by the system allocator.
  Whether a pool is needed will be shown by a footprint measurement (NFR-MEM-8).

## 5. Screen and hot tier

- The **active area** is the screen rows. The **hot history** is the latest rows above the screen (2000 by
  default). Together they form the row ring (section 4). However many rows `history.hot_rows` sets, hot
  history cells take at most 16 MiB: on a wide screen there are fewer rows (2000 rows of 1000 columns
  fit).
- Every row has an absolute row number (`u64` since session start). Scrolling, selection and
  search address rows by it at any tier.
- The **alternate screen** is a separate ring without history; it is created on entry and freed on
  exit.
- **Dirty rows** — a bit set over screen rows. It is read by the credit-based frame
  (docs/architecture.md, section 5.3).

## 6. History tiers

| Tier | Where | Format | Default budget |
|---|---|---|---|
| Hot | Memory | Pages of 8 B cells | 2000 rows per session, at most 16 MiB of cells |
| Warm | Memory | Blocks of compact rows, lz4 | 8 MB per session, 64 MB total |
| Cold | Disk | Blocks, zstd, segment files | 1 GB per session, 10 GB total |

The implementation (`ferma-history`, stage 5) deviates from the original description in three places. The reasons are
simplicity and the same or lower memory use:

- A compact row is terminal output: UTF-8 text with minimal SGR and OSC 8 between cells where
  the style or link changes. For display such a row is replayed through the core into a separate screen, so
  there is no separate style decoder; for copying, the sequences are stripped from it.
- The cold block index is full (about 40 bytes per block of roughly 64 KiB of rows), not every 64th, and
  is limited to 64 Ki blocks per session and gigabyte of its cold budget; it is counted in the session's memory. A sparse index — if a measurement
  shows this is too much.
- The history of each `fermad` lives in its own directory (per socket) and is deleted on exit (pinned tabs: section 6.4); on startup
  leftovers of the previous run are deleted. ED 3 (`clear`) clears both the warm and cold tiers.
- Reading a cold block while scrolling happens on the I/O thread (`pread` of one block and zstd
  decompression — about a millisecond), not on the history thread.
- A search (FR-HIS-6, ADR-0017) reads the blocks without copying them: the warm ones are shared buffers, the cold ones
  are read a block at a time by the search thread into buffers it reuses. What it holds: the block being built (under
  64 KiB) and the hot tier and screen encoded once; a line held over a block edge at most 1024 rows and those of the block that joined it. `fermad` keeps the
  places of the newest 100,000 matches (16 bytes each) per open search and frees them with it.

### 6.1 Hot → warm

When the hot history exceeds the limit, the oldest row is encoded into compact form
(`ferma-history/src/row.rs`):

- record length (varint) and row flags — one byte (with the command marks); a prompt row's absolute number also goes
  into the history's index of prompts, 8 bytes each, counted in `warm_bytes`, at most 1/64 of the warm budget and
  forgotten with their rows;
- the row itself as terminal output: UTF-8 text without trailing spaces, and where the style or
  link changes, minimal SGR and OSC 8.

Rows are collected into a block of about 64 KiB before compression; the block is compressed with lz4. Encoding is done by the
I/O thread (it is fast); the row's slot in the ring is taken by a new row. A plain ASCII cell in the current style and
link — one mask and compare of the cell's bits — goes out as its byte; anything else takes the full way. The test
`the_fast_way_encodes_rows_as_the_full_way` (row.rs) checks that both ways give the same bytes.

A warm block lives in a buffer of whole 16 KiB pages, and the warm budget counts the buffer, not the compressed
length: at most a page more per block. When a block has gone to disk, its buffer goes back to a small pool (at most
33 blocks' worth, enough for everything the history thread can report at once) and takes the next block. Blocks
allocated on the I/O thread and freed on the history thread left the allocator holding freed memory in the footprint:
`fermad` peaked at 20 MB on a 1 GB stream and at 37 MB after 3 GB; with the pool, 15 MB (testing.md, 2.1). A block on its way to disk
is shared with the history thread (`Arc`), not copied. The pool is spare memory, not history: the warm budgets do not
count it (`fermactl stats`: `memory.history_spare_bytes`). Buffers go back to it only while the session streams
(a block was sealed since the last trim); it is freed when the session's output has been quiet for
`session.idle_after`, whatever sets its status, on memory pressure and when the history is cleared.

### 6.2 Warm → cold

When the warm tier of a session or of all sessions exceeds the budget, the oldest blocks are handed to the history
thread: it recompresses them with zstd (level 3) and appends them to the session's segment file. The thread keeps
its zstd context and its buffers between blocks.

**Segment file:** a header (`FRMH`, version 2), then blocks
`u32 length | u32 crc32 | u64 first row | u32 row count | u32 uncompressed length | zstd data`.
A segment is at most 64 MB and at most a quarter of the session's cold budget (but not less than 256 KiB). A
full block index (section 6) is kept in memory: one entry per block, at most 64 Ki blocks per session.
A block with a bad checksum or a missing segment file is replaced by a "part of history
unavailable" marker (NFR-REL-6).

The history thread skips writing a block if the session was cleared (Cmd+K,
ED 3) or closed after the block was queued: otherwise a late write would bring deleted files back to disk. A deletion that did not fit
into the full queue waits next to it and runs before the next write, not on the I/O thread.
Clearing an empty history queues nothing.

When the cold tier exceeds the budget, the oldest segments are deleted whole. For a session with disk
writing disabled (FR-HIS-4), warm blocks over the budget are simply deleted.

### 6.3 Reading history

Scrolling or copying from the warm tier: the block is decompressed into a small cache. From the cold tier, the block
is read from disk and decompressed into the same cache. The cache holds up to 4 blocks per session (about 256 KiB),
with least-recently-used eviction. A view scrolled deeper than the hot rows is assembled in a temporary
screen: rows from all tiers are replayed through the core, and the client receives an ordinary full frame with its own
style tables.

### 6.4 The history of a pinned tab (FR-HIS-9, ADR-0021)

`History::keep` moves the folder of the session into the one of pinned tabs; blocks already queued are written before the
move, and until it is done reading looks for a file in the old place too. From then on:

- **A full block goes to disk at once**; the warm budget is the room blocks wait in while the history thread is behind. After
  the 32 places for blocks and deletions its queue has 4 more for states only: no tab, an ordinary one neither, holds up a save
  or quitting. The picture of the screen
  is taken only when there is room (`Worker::has_room`); the history thread wakes the loop when there is some again.
- **The index of a segment** (`seg000000.ix`): 32 bytes a block — first row, rows, raw length, segment, offset, length.
  Written after the block, deleted with the segment. One that does not fit its segment, or is gone, is made again from the
  headers of the blocks.
- **The state** (`screen.state`): `FRMT`, format 1, length, crc32, zstd; inside are the description of the tab,
  `Terminal::snapshot`, `History::save_state` (as `hand_over`, without the index; blocks on their way are in it until the
  thread says that they are written) and, at the very end, the conversation with an agent (FR-AG-11; an older Ferma does not
  look there). `Job::Save` forces all segments of the tab written since its last save, with their indexes, to disk, writes the file
  beside and renames it. A save that failed gives the state back: there may be nothing to make it from again.
- **Opening** (`History::open`): blocks with rows newer than the state are cut off the files; segments missing at the front
  were deleted for the limit. A block written twice (a hand-over cut the history thread off) counts once. Without a state
  (`History::recover`) the rows of the segments remain. A panic while parsing loses only the block being filled
  (`keep_whole`).
- **The life of a history.** A write, a save and a move carry the owner and the generation; a history cleared or closed since
  does not carry them out. `clear` and `forget` delete the old folder as well as the new one (the move may have failed); after
  `clear` the folder stays, empty, after `forget` there is none. It is the same folder emptied (`wiped-…` meanwhile): a full
  disk has no room for a new one.
- **A program that erases the history with every frame** (ED 3, as agents draw). The first time the files go at once; while it
  erases more often than once a minute only memory is cleared (`clear_later`) and the files wait for a new state: once that is
  written, `Job::Save` deletes the segments before `first_segment`, and opening does not read them. Else a crash would find an
  empty folder nearly always. The state is taken in the pause between two frames; output that waits in the PTY is no pause.
- **Order.** Blocks are in a file in the order of their rows, and opening relies on it. When the disk refuses one, the history
  thread refuses all behind it too (`attempt`), and writing starts again with the refused one once all are back (`regroup`): a
  nearly full disk often takes the next block.
- **What could not be cut off.** A full APFS does not shorten files. Then the state remembers how far a segment is ours
  (`Limit`), the rest is not read, and new blocks go into a new segment.
- **Half a block** (the disk filled up) is cut off before the next write to that file (`cut_back`): blocks after it would not
  be found. Pinning takes the index from memory, and from the file only the blocks after it.
- **A gap.** Rows that found room neither in memory nor on a disk that is full, or too slow for the output, take one
  “unavailable” row: the blocks before the gap move up to it (`close_gaps`) — with Try Again, or as soon as nothing waits for
  the slow disk. The files keep the old numbers, and opening comes to the same. A search made before it skips the rows that
  have other numbers since (`numbered_anew`).
- **The limit.** `fullness` is the larger of the share of bytes and the share of blocks. Once an old segment was deleted the
  history starts with a line “older lines removed”: one more row before the first, not in the files.

## 7. Budget manager

- Keeps byte accounting per session and tier; the data is available via `fermactl stats`.
- When the total warm budget is exceeded, evicts blocks of the sessions that have gone longest without being shown
  (those shown now — last); for a session without disk writing the oldest blocks are deleted (FR-HIS-4).
- When the total cold budget is exceeded, deletes the oldest segments of ordinary sessions, then those of the largest
  pinned tab, asleep or not (FR-HIS-9).
- On a memory pressure signal, evicts the whole warm tier to disk, except sessions without disk writing.
- If writing to disk fails (disk full), switches the session to no-disk-writing mode and
  shows a warning (NFR-REL-5).

## 8. Client

The client holds only the active tab's screen in the same cell format and that session's style table, plus
tab metadata. Client memory does not depend on history length and hardly depends on the number of tabs
(NFR-MEM-6). The largest parts are Metal framebuffers and glyph atlases (docs/architecture.md, section 6).

## 9. Zero allocations on the hot path

Parsing, writing to cells, dirty marking, frame encoding and rendering use pre-allocated
and reused buffers. Allocations are allowed on the first appearance of a new style, grapheme cluster
or link, when the ring grows to the history limit, on table compaction, on titles, notifications
and the clipboard (events for the host), and when the glyph atlas grows. Verified by a test with an allocation counter
(docs/testing.md, section 3).

## 10. Parser

`vte` is used without the `std` feature: then the OSC buffer is a fixed 64 KiB array inside the parser,
not a `Vec` that grows without bound and never shrinks. A longer OSC string is truncated by the parser and
discarded entirely by the core.
