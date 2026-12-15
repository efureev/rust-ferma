# ADR-0019. Messages as cards on layers of their own, drawn off the main thread

**English** · [Русский](0019-notices.ru.md)

Status: accepted (2026-12-09). Supersedes the red bar over the last row of the grid.

## Context

The window says things to its user: fermad is gone or back, the history cannot go to disk, the settings have lines
that cannot be used, a program wrote to the clipboard, a release of Ferma is out or being installed. Until now each was
a red bar of cells over the last row of the grid, drawn in every Metal frame while it showed, covering the row under it.
The owner asked for messages that look like the system's and cost nothing: performance and a smooth interface come
first in Ferma.

## Decision

- **A card per message**, over the terminal at the bottom right, above the session line (in the middle and wider, the
  grid dimmed, for the one that stops everything: fermad gone). The terminal under it is not resized. A card has a round
  icon, a title (what happened), a text (what it means), up to three buttons (the first in the colour of its kind) and a
  close button.
- **Kinds**: error, warning, security, offer, progress, done, info (`draw::Kind`). Their colour, their icon, and how
  long a card stays: done 3.5 s and info 6 s go by themselves (a line along the bottom shrinks with the time left), the
  others stay until answered. A message of the same topic replaces the one before; the most important shows in front,
  two more peek out under it. The card of the first start (FR-WIN-9) is an exception: it stays until closed, so
  any other message goes in front of it, and it comes back after. The answer to what the user just asked for (Check for
  Updates…, FR-UPD-2) goes in front of whatever is shown but a lost connection, and what it covers comes back after it.
  When a message goes, a waiting one that goes by itself (done) is shown before the more important ones, or it would come
  out long after what it tells of.
- **Drawn off the main thread.** A card's picture is made whole on the CPU by Core Graphics and Core Text in the system
  font (`ferma_render::notice`, thread-safe), on a thread of its own: 0.77–0.80 ms a card, none of it on the main
  thread. The picture comes back as a `CGImage` for a `CALayer` over the Metal layer; the frames of the terminal never
  draw it.
- **Motion by Core Animation.** Coming in (a rise of 12 points and a fade, 0.3 s, eased to a stop without overshoot),
  going (down 8 points, 0.2 s), the stack moving, a spinner turning, the time line shrinking: animations of layers run
  by the render server, not by the app. With Reduce Motion only fades. While no card moves nothing runs.
- **Colours from the theme.** Each theme of Ferma stores the colours of its messages (`NoticeColors` in
  `ferma_config::themes`): the card, its title and text, one a kind, chosen from its palette (red, green, blue and yellow,
  the bright ones in a dark theme when they are colours; the yellow turned to orange for a warning) and moved in
  lightness until a status stands out from the card by 3:1, the text of its button and of the message by 4.5:1, the
  title by 7:1. A theme of the user, an imported one, or colours of its own in `[colors]` get them made from the palette
  by the same rule (`notice_colors`).
- **Keys and mouse.** Typing stays the program's: no key, Esc neither, closes a card. Cmd+. closes the one in front,
  except "fermad has stopped" (it has no ×: nothing can be done without fermad); its × and
  buttons are clicked. A press on a card, its drag and release, never reach the program.

## Numbers

A card's picture: 0.77–0.80 ms on the card's thread (release, 380×116 points at 2×). `draw()` of a dense 200×60 frame:
150.3–158.2 µs before, 153.2–154.9 µs after (in turns): the frame no longer draws a message at all. A card that comes
and goes draws no frame of the terminal (AppKit `a_message_is_a_card_that_draws_no_frame_and_goes_by_itself`). The
`ferma` binary: 1,590,584 → 1,671,912 bytes (+79 KB, +5.1%; no new crate: Core Graphics, Core Text and Core Animation
were in already); fermad, fermactl and ferma-update unchanged. Memory: a card's picture is its size in pixels × 4 bytes,
about 0.6–0.8 MB at 2× (380×125 points: 760,000 bytes); three at most.

## Limits

- The debug snapshot (`FERMA_DEBUG_SNAPSHOT`) shows the cards without their shadows, and the back cards over the front
  one (it does not follow their order in depth); the screen does.
- A card does not stop its timer while the pointer is on it.

## Alternatives

- **In the Metal frame**, as before: a frame for each change and each step of motion, text in the terminal's font.
- **AppKit views** (`NSVisualEffectView`, `NSTextField`): the view of the window is a layer-hosting one, which takes
  no subviews; their layout and drawing run on the main thread.
