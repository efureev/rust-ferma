# ADR-0020. The tab bar in the title bar: layers of their own, drawn off the main thread

**English** · [Русский](0020-tab-bar-title-bar.ru.md)

Status: accepted (2026-12-10). Supersedes, for the tab bar, "the tab bar is drawn with the cell grid in the font of the
terminal" (ADR-0003, ADR-0004); requirements FR-TAB-6, FR-TAB-7, FR-TAB-8, FR-TAB-13.

## Context

The window had the system's title bar (28 points, the title of the tab in front) and under it the tab bar, drawn in the
Metal frame as cells of the terminal's font. The owner asked for one bar as in Warp: the title bar's place taken by the
tabs, buttons and information panels, a professional look in the themes of Ferma; speed and a smooth interface first
(the design: the canvas "Ferma — своя полоса заголовка").

## Decision

- **One bar of 38 points at the top.** The window's content goes under the title bar (`FullSizeContentView`), the
  title bar is clear and its title hidden; the title is kept for Mission Control, the Window menu and the Dock. The
  window buttons (system ones) are moved to the middle of the bar's height, 13 points from the left; AppKit lays the
  title bar out again on a resize, a new title or a new appearance (light or dark), and the window puts them back each
  time. In full screen AppKit keeps
  them in a bar of its own and the tabs start at the edge. The grid starts under the bar: about a row more than before
  (28 points of the title bar given back, the bar a little higher than the old one).
- **Parts.** Left: the window buttons (78 points), the button of all sessions (a menu of every session of every window;
  a choice shows it wherever it is). Then the tabs, even widths from 104 to 240 points; "+" (a new tab) and beside it a
  chevron (New Tab, New Window). Right: the chip of background sessions (FR-TAB-13) as a pill. At least 40 points stay
  empty to drag the window by.
- **Narrow windows** give up, in this order: tab width down to 104 points; the chip, then the button of all sessions,
  when that lets every tab show; when not even that is enough, they stay, as many tabs as fit are shown, the active one
  always among them, and the rest go under a "+N" button (a menu of the window's tabs). The rules are a plain function (`ferma_app::tabbar::layout`), tested on their own.
- **A tab** shows its mark, its title in the system font (emphasized in front), centred, cut with "…", and its key
  (⌘1…⌘8, ⌘9 on the last tab, as the keys go; none on a tab narrower than 150 points). Its close button shows on the
  tab in front, which keeps room for it, and under the pointer, in place of the number or the share of context:
  they go as a whole, the end of the title and of the second line fades under it, and nothing moves. The tab in front has the terminal's ground, so the two
  are one, and a line of the theme's colour of progress along its top. Its name is typed in a field in the tab (FR-TAB-6).
- **Marks**, most urgent first, in the theme's colours of kinds (ADR-0019): ◆ waiting for the user, ▲ a failed program
  (a session that ended with an error, or a command that failed in a tab in the back, until the tab is shown), ● a bell,
  ✓ a command that ended in a tab in the back (any length: the user started it and went on), or an agent's turn done, ● at work (a command
  running by the shell's marks, output or none, or output coming), ○ at rest. "Failed"
  and "done" in the back come from the shell's marks (ADR-0016): without them there are none.
- **Layers of their own, pictures off the main thread.** The bar is a `CALayer` over the Metal layer with a layer per
  tab, button and pill. Grounds, the line of the tab in front, the separators and hovers are layer colours: a hover is a
  change of a colour (eased, 0.12 s), nothing drawn. The pictures (a tab's mark, title and number; the icons; the pill)
  are drawn by Core Graphics and Core Text (`ferma_render::tabbar`) on one thread for every window, which waits for work
  at rest; batches that come while it draws are merged, the newest picture of each place kept (a live resize asks for
  many). They are put in place when they come back; a place that now shows another tab is cleared until its own
  comes. A picture is asked for only when what it shows or its size changes.
- **No frame of the terminal for the bar.** The frame no longer draws a tab bar; a change of tabs (a status, a title,
  a tab in another window), a hover, a rename, a bell's flash draw no frame. What the bar shows is hashed in place on each call (no
  allocation): a frame of output finds it as before and does nothing more.
- **Mouse.** The view never lets AppKit move the window by itself (`mouseDownCanMoveWindow` is no: under the title
  bar's place a drag of a tab would move the window). A press on the empty bar drags the window (`performWindowDragWithEvent`, run by the view outside the
  app's borrow); a double click there does what System Settings say of a title bar (zoom, minimize or nothing). A
  double click on a tab renames it. A drag of a tab (past 4 points; not the window's only tab, which stays, unlit) lifts it: above the others, round corners, a quiet outline
  (the theme's colour of progress mixed into the tab's ground as little as reads against it and the bar, 2:1; a ground of
  one's own as light as that colour takes black or white instead), a shadow,
  it follows the pointer, and the others slide aside as fermad moves it in the list (FR-TAB-7). Out of the window a copy
  of it (a borderless window of its own that takes no clicks) follows the pointer and the tab pales in the bar; let go
  there, it goes to the window under the pointer or a new one (FR-WIN-4). A tab's layers stay with its session, so a
  close or a reorder slides the tabs to their places (0.18 s; none under Reduce Motion); the tab under a pointer that
  stands still shows its close button. The bar of a
  window in the back takes the first click, as a title bar does; the pointer leaving the window takes the bar's hover
  with it. Presses on the bar never reach the program.

## Numbers

`draw()` of a dense 200×60 frame: 150.2–154.3 µs before, 151.3–155.2 µs after (12 runs in turns): the same, the old
bar of one tab cost nothing measurable. A tab's picture 73–109 µs on the bar's thread (200 × 38 points at 2×), an icon
15–21 µs, the chip's pill 45–60 µs. Window with one tab at rest (`footprint` of the AppKit test process, 960×620
points at 2×, 4 runs each in turns): 36, 36, 45, 36 MB before, 36, 36, 33, 36 MB after. The `ferma` binary: 1,672,296
→ 1,750,984 bytes (+77 KB, +4.7%; no new crate); fermad and fermactl unchanged. A tab's picture is its pixels × 4
bytes: about 120 KB at 2×.

## Limits

- The window buttons are placed by moving AppKit's views of the title bar; a release of macOS that lays them out
  otherwise may put them back where it likes until the next resize.
- The debug snapshot (`FERMA_DEBUG_SNAPSHOT`) shows the bar but not the window buttons (they are AppKit's).
- "Failed" and "done" in the back need the shell's marks; a tab of a shell without them shows neither.
- The sidebar of the design is not there yet: the button of all sessions stands in its place.
- The menu of all sessions shows the sessions of windows by "This Window" and "Other Windows", not by window.
- The keys on the tabs are those of Ferma's defaults; keys set in `[keys]` are not shown there.
- In full screen the title bar AppKit slides down over the top may cover the button of all sessions while it shows.

## Alternatives

- **An NSToolbar in the unified compact style**: AppKit would centre the window buttons by itself, but the toolbar
  takes the presses of the title bar's place: the tabs, drawn on our layers under it, would not get them.
- **Keep drawing the bar in the Metal frame** in the terminal's font: every change of a tab would be a frame, and the
  system font (asked for) would need a second glyph atlas.
- **AppKit views (NSButton, NSTextField) for the tabs**: layout on the main thread, and a view per tab; layers with
  pictures made off the main thread cost less and draw the same.
