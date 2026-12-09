# ADR-0017. History search in fermad, a find bar in the frame

**English** · [Русский](0017-history-search.ru.md)

Status: accepted (2026-12-09). Requirement: FR-HIS-6.

## Context

FR-HIS-6 asks for Cmd+F over the whole history, the cold tier included, with matches highlighted; the roadmap sets the
bar: 1 GB of history searched in under 2 s, the window does not freeze, memory within the budget. The window holds the
screen of the tab in front only (invariant 5); the history lives in `fermad`, in warm blocks (lz4, memory) and cold ones
(zstd, segment files). The window is drawn by Metal; its own UI (tab bar, the rename field, messages) is drawn in the frame.

## Decision

- **fermad searches, in a thread of its own.** `History::search_source` takes the cold index, the warm blocks (their
  buffers are `Arc`, shared, not copied) and the block being built (under 64 KiB, copied); `fermad` adds the hot tier and
  the screen, encoded as a block is. A thread per search scans from the newest rows to the oldest; a new query (or the
  window closing the bar, or its tab changing) sets the old one's stop flag, checked per block. The thread hands matches
  over in batches at most every 50 ms (it is called after every block, those without matches too, so what it holds goes
  on time), the first at once (the newest rows: the view goes to the nearest match without
  waiting for the whole history), and wakes the loop through its `mio::Waker`; the window hears the count at most every
  100 ms and the end at once. Every query has the window's number, and every answer carries it: answers to an older
  query are dropped.
- **What matches.** Plain text. Without capital letters case is ignored (Unicode lower case, Cyrillic too); with one it
  matches as typed. Rows wrapped into the next are one line, so a word broken by the edge of the window is found. Places
  are in cells. One set of rules (`ferma_core::find`) for `fermad` and for the window.
- **Fast without an index.** For each block one pass makes its text: escape sequences out, ASCII and basic Cyrillic
  capitals folded (the same length in bytes, so places keep), a newline between lines (not between the rows of a
  wrapped one), so that no byte match runs from one line into the next and takes the place of a true one. `memchr::memmem` looks there for the longest piece of the
  query whose byte fold is its Unicode fold (ASCII, а–я and ё, characters without case); only lines holding it are decoded
  into characters and compared. When the piece is the whole query, a byte match is the match, and nothing is compared.
  A query of letters the byte fold does not know (é) looks for its first character in every form instead (every
  character whose lower case begins with it: ß and ẞ, å and the Ångström sign). When the piece leaves such a letter out
  ("ms é", "für"), a line holding the piece must also hold that letter in one of its forms before it is decoded: a short
  or common piece alone would send nearly every line down the slow way.
- **Bounded.** `fermad` keeps the places of the newest 100,000 matches (16 bytes each, 1.6 MB a search, freed with it)
  and counts the rest; a block whose matches are still wanted is matched whole and keeps its newest. A line held over a
  block edge (output without a newline) is matched in parts past 1024 rows: it keeps 64 rows of its start and an overlap
  the length of the query, and matches told in the overlap are not told again (see Limits for a query that overlaps
  itself).
- **Stepping.** `SearchStep` goes to the next older match (Enter, Cmd+G) or newer (Shift+Enter, Shift+Cmd+G) from the
  current one, from the view before any; the view moves as Cmd+↑ does for a prompt, the match a third of the way down
  unless it is shown already (the top row does not count: the bar may cover it). The first count with matches steps
  once by itself: as you type, the view goes to the nearest match; Enter typed before anything is found waits for it.
  A count held back by the 100 ms limit is told when it falls due: it is a deadline of the loop of `fermad`.
- **The window marks what it shows.** It matches the rows of its mirror itself, by the same rules, only while the bar is
  open, into spans sorted by row: one binary search per row in the loop that already fills cell backgrounds, no message
  per frame. The current match is the theme's bright yellow with the text colour of more contrast, the others its yellow
  half way to the background.
- **The bar is drawn in the frame**, at the right of the top row of the grid, as the rename field of a tab is: the query
  with a bar cursor, "3 of 120", ↑ ↓ ×; while typing goes into it the terminal's cursor is hollow and does not blink, so an
  idle window draws no frame. Typing, Backspace (Option+Backspace a word), Cmd+V and IME go into it while it
  has the focus, and bindings of `[keys]` do not act there (as in a tab's name); a press on the bar is the bar's with
  its drag and release, while a drag begun in the terminal ends there as usual; a click in the terminal leaves typing to
  the program and the marks on; Esc closes it; Cmd+F opens it
  again with the last query. The cells under it are not drawn.
- **Protocol 14:** `Search`, `SearchStep` from the window; `SearchFound`, `SearchHit` from `fermad`; each with the
  number of the query.

## Numbers

`examples/search.rs` of `ferma-history`: 1 GB of coloured log lines through the core, 9.3 million rows, the cold tier
on disk (146 MB), one thread, release, Apple Silicon: no match 0.68–0.71 s; a rare word 0.78–0.79 s; "warning" (1.16
million) 0.82 s; "загрузка" 0.81 s; "é" 0.81 s; "e" (35.6 million) 1.16–1.22 s (the newline between lines costs about 5%
on it); a piece with a letter left out, "für", "ms é", "item é", "ée": 0.93–1.07 s (3.2–6.3 s before the letter
was looked for in the line). The peak footprint of that process
with all the searches 17.5–18.1 MB against 16.0–17.7 MB filling the history alone. The window's marks: 17–46 µs for a
200×60 screen, and a frame with them costs 0–8 µs more than one without, with 60 to 1380 spans (a fill per span over
the row's backgrounds); while the bar is closed a frame is drawn by the same code as before the search (a dense 200×60 frame
146–147 µs against 147–149 before it). The first match in the newest rows reaches the window in 1 ms with 6 million
rows of history behind them.

## Limits

- No regular expressions yet.
- A search sees the history as it was when the query was made: output after it is found when the query changes.
- A line begun above the view is matched in the window from its first row on the screen: a match that starts above it
  is not marked there (stepping to it shows it).
- The byte fold is ASCII and the basic Cyrillic letters: a character whose Unicode lower case is one of them while it is
  not (the Kelvin sign K, İ against a query of i and a combining dot) does not match a lower-case query.
- A block that cannot be read (deleted under the cold budget while the search runs, damaged) is skipped; the count does
  not say so.
- While a full-screen program (vim, less) is open the search sees its screen in place of the shell's: the last lines
  of the shell's output under it are found again once it is closed, as scrolling shows them.
- A query that overlaps itself ("abab") in a line longer than 1024 rows of the window may be counted once more at
  the edge where the line is cut: the exact count would hold the whole line, which the bound is there to prevent.
- In a window narrower than 24 columns there is no bar to draw: Cmd+F searches, the marks show, the count does not.
- The places of matches on the screen are those of the screen at the time of the query; a full-screen program that
  redraws moves them.

## Alternatives

- **Searching in the window**: it does not have the history, and fetching 1 GB from `fermad` costs more than the search.
- **An index of the history**: memory that grows with the output (invariant 4) for a search that is fast enough without.
- **Several threads**: one does 1 GB in 0.7–1.2 s; more would take cores from the programs for little.
- **A native NSSearchField over the frame**: another view to composite and focus juggling with the terminal view, while
  the frame already draws a text field (the rename of a tab) in the theme's colours.
