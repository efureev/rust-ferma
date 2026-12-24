# ADR-0018. The session line: text on layers of its own, news from the shell's marks

**English** · [Русский](0018-session-line.ru.md)

Status: accepted (2026-12-09). Requirement: FR-WIN-6.

## Context

The owner asked for a line under the terminal for tools and helpers, the folder of the session first. A terminal is open
all day: the line must cost nothing in idle, keep the frame as cheap as it is, and never make the program redraw. What
it shows is known by `fermad`: the folder of the session (OSC 7, else the folder of its process), the shell's marks
(OSC 133: a prompt, a command started, a command ended with its code). The window draws its own UI in the Metal frame
(the tab bar, the find bar); a few things that change on their own are Core Animation layers over it (the blinking
cursor, the chip of hidden windows), so a change of them draws no frame.

## Decision

- **Where.** A line under the grid, the height of a cell and 8 points, the ground and hairline of the tab bar. The grid
  gives it its rows once (when it is turned on, `status_line`): it stays under full-screen programs, so going in and
  out of vim resizes nothing.
- **What (first version).** On the left the folder (home as ~, names bright, slashes dim) and the git branch; on the
  right the command running, by the name of its process, with its time from 3 s on, and how the last one ended (✓ or ✗
  and the code, the name, how long). A narrow window gives up, in this order: the name of the last command, the middle
  of the path (~/projects/…/app), the last command, the name of the running one, the branch, all of the path but its
  last folder; the folder stays to the end.
- **Text on layers of its own.** The two sides are two `CALayer`s over the Metal layer; their pictures are made on the
  CPU with the glyphs of the terminal's font (`Renderer::strip_picture`, as the chip's), only when their text, colours,
  font or height change; a resize only moves them. The frame draws the ground and the hairline: two rectangles. So a new
  folder, a command starting or its time changing draw no frame, and a frame costs what it cost.
- **News, not polling.** `fermad` keeps per session its place (folder, the repository's HEAD file, the branch), the
  command running and the last one ended. At a prompt it reads the folder of the shell (0.5 µs) and looks for the repository
  and its HEAD again, `.git` upwards (23–32 µs: a checkout, a `git init` here or in a folder of the repository, a
  removed `.git`; a worktree's `.git` file is followed); a prompt with no end before it (`exec zsh`, a lost D) ends
  the command running, its end unknown. The folder may come
  from a program's output and a `.git` file from a cloned repository, and this runs on the loop: no look on a network
  disk or under /net however the path gets there (its `..` and symlinks are resolved a component at a time, each
  checked before it is looked at, by the device of the folder it is in, not by its name, which APFS does not tell from
  another case; a `gitdir:` too), the look for `.git` upwards goes no further than the disk the folder is on (as git's own does; a `gitdir:` or a
  `.git` symlink may lead to another local disk: a worktree there), nothing whose data is in the cloud (iCloud Drive,
  SF_DATALESS: opening it waits for the download), and only regular files are read, opened without waiting (a
  FIFO named HEAD would hang the loop); a branch is one line of printable text. OSC 133 C starts a command, D ends it. The command's name is the
  foreground process, looked for at the mark and, as the shell prints C before it forks, 50 ms and 500 ms later (a
  deadline of the loop, not a timer). A change marks the window state dirty: the window hears it in the next
  `WindowState`, as titles; `SessionInfo` carries `branch`, `running`, `running_ms`, `last`, `last_exit`,
  `last_ms` (protocol 15).
- **A branch changed by another program** (added 2026-12-24). A prompt alone was not enough: a checkout in another tab, in
  an editor, or by the agent that runs in the tab left the old name until the next prompt. `fermad` watches the HEAD file
  it has read (`ferma_pty::FileWatch`: a kqueue of its own with EVFILT_VNODE, itself a source of the loop's `poll`).
  The file, not the `.git` folder: git puts a new file over HEAD only when it changes, and `git status`, `commit` and `fetch`
  do not touch it, while in the folder each makes up to a dozen events and a rebase over a hundred. One watch a repository,
  shared by its tabs (`place::Heads`): the branch is read once for all of them, 50 ms after the change and at most twice a
  second, then the new file is watched. A HEAD that is gone is looked for three times more, half a second apart. The file is
  opened for events only (O_EVTONLY), so its disk can be ejected, under the same rules as for reading. macOS gives an app 256
  descriptors, and the tabs need them: the watches take a quarter at most. What nothing tells of (a repository past that
  quarter, one made where there was none or inside another, a `.git` folder put in the place of another) is seen at the
  next prompt and when the user comes to the tab: each time the look of a prompt.
- **The running command** shows from 0.3 s on (`ls` does not flash a mark for a frame), its time from 3 s on. While a
  pipeline runs whose first process ended (`echo x | fzf`), the folder is the shell's and the name that of a process
  still in the group.
- **The running time.** The window computes it from when the command started; one timer, set for the next change of
  the text (each second for the first minute, then each minute), and only while a command runs and the window can be
  seen. No command, no timer.
- **Mouse.** The folder under the pointer takes the theme's bright blue and the hand; a click on it (on the release,
  as a button) shows it in Finder; a right click (or Control+click) offers Copy Path and Show in Finder. The folder may
  come from a program's output (OSC 7): only a plain folder is opened in Finder (no extension, no Contents, not a
  package to LaunchServices), and anything else (a file, an app, a package, a folder with an extension) is only shown
  in its folder (`open -R`), never opened; a path that is not local all the way is not opened at all (a
  beep): it is resolved a step at a time, `..` and symlinks too, and a network disk, an automount (/net, /Network, in
  any case: a look there mounts a host's shares) or a file in the cloud stops it before it is looked at; the same
  `ferma_pty::resolve` as the branch's. Presses and moves on the line never reach the program; a
  drag begun in the terminal ends there as usual (a selection, a program's mouse report).

## Numbers

`draw()` of a dense 200×60 frame with the line and without it: 149.6–151.3 µs both (the stand of the find bar, in
turn). `fermad` per prompt: 23–32 µs (the repository looked for again). Each side is a picture of its cells × the cell width ×
the line's height × 4 bytes: about 100–300 KB for the two. The watch of HEAD: one descriptor per repository, no wakeup from `git status`
and `commit`; a change of the branch is two wakeups and 0.20–0.23 ms of CPU with 10 tabs as with 50, and reaches the window in
50–55 ms. 0.05–0.08 ms of it is the path of HEAD, checked anew before each reading: its folders may lead to a network
disk by then.

## Limits

- The name of a command is that of its process: `cargo`, not `cargo test`. A command run without job control (`sh
  -c`) has no process group of its own and no name; nor has one that ends before its process is seen (under 50 ms:
  `ls`), which shows as "✓ 3 ms".
- Marks of a shell inside the command (ssh to a host with integration, a nested shell) are taken as the outer
  shell's: the running time starts again at the inner command, and its end ends the outer one on the line.
- After an update of `fermad` the line knows no command running or ended until the next one.
- A timer set for the running time cannot be taken back (`dispatch_after`): when the command ends first, it wakes the
  window once more, for nothing.
- The number of changed files is not shown: `git status` is a process per prompt; a later version may offer it.
- With `--ref-format=reftable` HEAD is a stub and the branch is in a binary table: no branch is shown.
- Without the shell's marks (a shell without integration) there is no command on the right; the folder is read when
  the window state is sent.

## Alternatives

- **In the Metal frame**, as the tab bar: a running time would draw a frame a second, and so would every new folder.
- **A `CATextLayer`**: text drawn by Core Text in another font and size than the rest of the window, and laid out by
  the layer, not in cells.
- **Polling the folder and the branch**: a wakeup per tab per interval, in idle too (NFR-IDLE).
- **A watch per tab**: with 50 tabs of one repository a change cost 4.2 ms of CPU instead of 0.18, and half as many tabs fit
  the 256 descriptors (121 instead of 239).
- **Watching the `.git` folder (FSEvents or kqueue)**: it would also see a HEAD made anew, but wakes `fermad` for every
  git command of every agent.
