# A window for text, and What's New: what changed in the new version — specification

Status: approved 2026-12-16. Requirements in docs/tz.md: FR-WIN-10 (the shared window for text), FR-UPD-3 (What's New, the
first to use it); NFR-SEC-5 changes.

## 1. What the user gets

Ferma offers to update but does not say what for. The card gets a button, **What's New**. It opens a window with the changes of
**every version after the installed one**: with 0.1.22 installed and 0.1.24 out, it shows 0.1.24 and 0.1.23. From that window one
can update at once, or open the difference in the code on GitHub.

The window itself is **shared**: a header, text that scrolls, buttons at the bottom. Whoever opens it says what it shows. The next
long text needs no window of its own.

![The card with the What's New button and the window with the changes](../img/whats-new.png)

## 2. What to show: checked on 2026-12-16

| Option | What the user sees | Outcome |
|---|---|---|
| Comparison of versions on GitHub (`/compare/v0.1.22...v0.1.24`) | A list of 44 commits in Russian, 72 files of code in the second tab | The exact difference, but for a developer. Stays as a link in the window |
| The same, straight at the file CHANGELOG | The list of commits opens all the same, and the files load separately | Does not work |
| The release page on GitHub | Clear text, of the last version only | The versions skipped are not seen |
| **CHANGELOG in a window of our own (chosen)** | Clear text of every version skipped | The file is taken at the tag of the new version: 10 KB, 0.4 s |

## 3. What to show it with: measured with a draft program

Apple M5 Pro, macOS 27.2.1, the real CHANGELOG, 2–3 runs each. Memory is `footprint`. The program as it is now: the window after
150–170 ms (365–380 the first time after an install), 29–31 MB, 0.5 MB on disk; `ferma` with the window open and after, 47 → 48 MB.

| Option | Window on the screen | Memory while open | After closing |
|---|---|---|---|
| **A program of its own, the system's text (chosen)** | 130–150 ms from the start, 360 the first time | 23 MB | 0: the program is gone |
| The same inside `ferma` | 45–60 ms | +10 MB | +7–8 MB stay |
| A program of its own, the browser engine | 135–210 ms | 65 MB in four processes | 0 |

The window of `ferma` takes 36–40 MB at rest, and 7–8 MB more would stay in it until it quits. A program of its own leaves nothing
behind, and a crash of it does not touch the terminal. The price is one more file in the bundle. Its size is not measured; the
nearest one in kind, `ferma-update`, is 0.6 MB, the whole bundle 5.9 MB.

The browser engine is not needed: CHANGELOG has only headings, lists, bold, code and links.

## 4. Behaviour

### 4.0 The shared window

| Part | Required | What is in it |
|---|---|---|
| Title of the window | yes | One line |
| Header | no | A large line and a note under it. Not given: it takes no room |
| Text | yes | Scrolls, can be selected and copied. Markup: headings, lists, bold, code, links |
| A state instead of the text | no | “Loading…” or an error while there is no text |
| Bottom | no | Up to three buttons at the right, one of them may be the main one (Enter), and a link at the left. Nothing given: no bottom |

- The window decides nothing: scrolling, copying, links, Cmd+W and Esc are its own, and a button pressed it tells to whoever opened
  it. What comes next is theirs to decide.
- **The theme is that of Ferma's window**, not of the system: ground, text, links. The theme changes, and the open window with it
  (decided by the owner on 2026-12-16).
- A button that has just come to its place takes no press for half a second, in a window that has just opened too: the second click of
  a double one was meant for what had been there.
- What it shows can be replaced while it is open: “Loading…” → text → an error.
- One purpose, one window: the second call brings it to the front. Different purposes open side by side.
- Short questions (“close the tab?”) stay messages of the system. The window has no fields, lists to choose from or pictures.

### 4.1 The card

- Buttons: Update, What's New, Skip This Version. What's New does not close the card and does not answer the offer.
- Pressed again it brings the open window to the front and opens no second one.

### 4.2 The What's New window

- The title is “What's New in Ferma — since 0.1.22”, with no header. New versions come first.
- It opens at once with “Loading…” while the file is downloaded.
- **Language:** CHANGELOG.ru.md on a Mac in Russian, CHANGELOG.md otherwise. The buttons are in English, as all of Ferma.
- **Numbers of requirements** such as “(FR-TAB-15, FR-SES-12)” are not shown: they are for developers.
- **Update** does what it does in the card: the window closes, the install goes on as now. **Close**, Cmd+W, Esc close it.
- **Code Changes on GitHub** is the page that compares the two versions, in the browser.
- Not downloaded: the window says why and offers Try Again and the link to GitHub. While it loads again Try Again stays where it is and there is no Update.
- The file has no installed or no new version: what is newer than the installed one is shown; nothing found, the release page on
  GitHub.
- Ferma has quit or updates: the window closes.

### 4.3 What is not done

- The window never shows itself: neither when a version comes out nor after an update.
- The changes are not downloaded beforehand: GitHub is asked only when the button is pressed.

## 5. Security

- The address is made of version numbers that `ferma-update` has checked already (X.Y.Z) and always leads to our repository. https
  only; no more than 1 MB; 10 s for the answer.
- The window uses no network and reads no files: it shows only what it was given. `ferma-update` downloads, as now.
- What was downloaded is text: no HTML, pictures or scripts. Only `https://` links open, in the browser, with a click.
- NFR-SEC-5 grows: the third network request of Ferma is the CHANGELOG, with the What's New button.

## 6. How it is built

- **`ferma-text`** is a new program, the window itself. It knows nothing of versions, GitHub or updates. It is not in the Dock.
  In the bundle it is in `Contents/Helpers`: beside `ferma`, macOS would take it for a second Ferma.
- **`ferma-update notes --from 0.1.22 --to 0.1.24 --lang ru`** is a new command: it downloads CHANGELOG, cuts the versions out and
  prints the text ready to show.
- **`ferma`** joins them: it opens the window with “Loading…”, gets the text, hands it over, hears “update” and starts the install.
- `scripts/bundle.sh` builds, signs and notarizes the fifth program; `ferma-update` checks it with the bundle.

**The contract** is lines in stdin and stdout, as with `ferma-update`: no new dependencies, easy to try from a terminal.

```
→ title What's New in Ferma — since 0.1.22
→ status Loading…
→ link https://github.com/efureev/rust-ferma/compare/v0.1.22...v0.1.24 Code Changes on GitHub
→ button close Close
→ button update! Update                   “!”: the main button
→ show                                    the window appears
→ text 10240                              exactly 10240 bytes of markup follow; takes the place of the status
← pressed update                          a button was pressed
← closed                                  the window was closed
```

- `theme dark 1e1e1e d4d4d4 949494 86c4f7` are the colours: the kind of the buttons (`dark` or `light`), ground, text, small text,
  links. Not given, they are the system's.
- Four more lines: `header <large line>` and `note <text under it>` make the header; `front` brings the window to the front; `clear`
  takes the buttons and the link away, to give others (after an error Try Again is needed in place of Update).
- stdin closed: the window closes and the program exits: Ferma has quit or updates.
- An unknown line is skipped. The text is 1 MB at most, a line 4 KB; unknown markup is seen as it is.

**Who may use it later** (not part of this work): the list of shortcuts, the details of a failed update, licenses.

## 7. Requirements

| ID | Requirement | Threshold |
|---|---|---|
| FR-WIN-10 | The shared window: section 4.0 and the contract of section 6 | — |
| FR-UPD-3 | What's New: sections 4.1–4.3 | — |
| NFR-MEM-5, NFR-IDLE-3 | The window of Ferma while the window for text is open and after | Memory and frames as without it |
| NFR-PERF-8 | The start of Ferma | Does not change |
| — | The window for text on the screen | ≤ 300 ms from the click, without waiting for the network; ≤ 500 ms the first time after an install |
| — | Size of the bundle | +1 MB at most |

**Checked before the code:** the window of the other program comes to the front and gets the keyboard by itself, without
`yieldActivation`; closed, the focus goes back to Ferma (macOS 27.2.1).

**Tests:**
- the contract: no header, no bottom, empty text, 1 MB of text, an unknown line, text that comes in parts, stdin closed;
- cutting the versions out (one, several, no installed one, no new one, Unreleased) and the markup, on the real CHANGELOG of both
  languages;
- AppKit scenarios: the button, the second press, Update from the window, no network.

## 8. Decisions, approved 2026-12-16

| No. | Question | Decision |
|---|---|---|
| D-1 | Where What's New leads: a window of our own or straight to GitHub | A window of our own, with GitHub as a link in it |
| D-2 | Where the window lives | A program of its own, **shared**: whoever opens it gives the text and the buttons |
| D-3 | Language of the changes | Russian on a Mac in Russian, English otherwise |
| D-4 | Numbers of requirements in the text | Taken out |
| D-5 | An item “What's New” in the menu of Ferma, for the changes of the version already installed | Not in the first version: easy to add once the window is there |
| D-6 | What the shared window can do from the start | Only what What's New needs, and the header. The rest comes with whoever needs it |

Only those whose installed version has the button will see it: the offer to update is shown by the Ferma installed, not by the new
one.
