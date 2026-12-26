# Ferma — specification

[Русский](tz.ru.md) · **English**

Version 0.1 of 2026-12-05. Status: draft for approval.

## 1. Purpose

Ferma is a terminal emulator for macOS designed for long-running console commands and AI agents
(primarily Claude Code). Priorities in descending order:

1. **Low memory use.** Memory is bounded by budgets and does not grow with running time.
2. **Speed.** High output throughput and low input latency.
3. **Zero cost when idle.** Without output, Ferma processes do not wake up.
4. **Session persistence.** Commands run independently of the window.
5. **Visibility.** It is visible which agent is working, which is waiting for input, which has finished.

When requirements conflict, this order decides, and disputed cases are decided by measurement (docs/testing.md).

## 2. User and scenarios

The user is a developer who runs several agents and long-running commands (builds,
servers, logs) at once, for hours and days.

| ID | Scenario |
|---|---|
| UC-1 | Open several tabs in different folders, start an agent in each |
| UC-2 | An agent asks for confirmation, the user gets a notification and jumps to the right tab with one key combination |
| UC-3 | A command produces huge output; memory does not grow beyond the budget, history is available for scrolling |
| UC-4 | Close the window for the night, open it in the morning: tabs and commands are in place |
| UC-5 | Work with full-screen programs: vim, htop, less, tmux |
| UC-6 | Manage sessions from scripts and hooks via `fermactl` |

## 3. Scope

**First version (MVP)** — all requirements with priority M (section 5).

**Next stages** — priorities S and C: multiple windows, panes, history search, line reflow,
mouse in TUI, Linux, updating `fermad` without stopping sessions.

**Not doing at all:** built-in AI and calls to model APIs, built-in SSH client, telemetry,
plugins and a scripting language, ligatures, Windows.

## 4. Terms

See docs/glossary.md.

## 5. Functional requirements

Priority: **M** — mandatory in the first version, **S** — next stage, **C** — if possible.

### 5.1 Window and tabs

- **FR-WIN-1 (M).** One application window. macOS full-screen mode. Correct density on Retina and when
  moving the window between monitors with different density.
- **FR-WIN-2 (M).** Font size: Cmd+= and Cmd+- change it, Cmd+0 resets it.
- **FR-WIN-3 (M).** Closing and quitting end sessions, and work never ends without a question. The window's close
  button ends its tabs, Cmd+Q every session. Work (FR-TAB-3) in them asks first: end it, keep it in the background (the
  windows hide, the work goes on in `fermad`, tabs with nothing running close, the application stays in the Dock with
  notifications and the icon badge), or cancel. When the last session is closed (a tab, a window, `exit`, Cmd+Q) the
  application quits and `fermad` follows (FR-SES-7); with the quick terminal on (FR-WIN-11) closing the last session does
  not quit it, only Cmd+Q does. A logout, restart or shut down asks nothing.
- **FR-WIN-4 (S).** Multiple windows, moving a tab between windows.
- **FR-WIN-5 (S).** Ferma → About Ferma: the standard macOS panel with the version, the build and a link to the site.
- **FR-WIN-6 (S).** The session line under the terminal (`status_line`, on by default): the folder of the tab in front
  and its git branch; the command running with its time and how the last one ended (exit code, duration), from the
  shell's marks (FR-HIS-8). A click on the folder shows it in Finder, a right click offers to copy it. It costs no
  frame and no wakeup in idle (ADR-0018).
  - **The branch changed by another program** — another tab, an editor, a git client, the agent that runs in the tab —
    is shown in every tab of that repository within 0.1 s, with no prompt; a worktree has its own. In a series (a rebase)
    twice a second. A repository made by another program where there was none is seen at the next prompt or when you
    come to the tab. A repository that keeps its branches in tables (`--ref-format=reftable`) shows none.
- **FR-WIN-7 (S).** Command palette. Cmd+/ (the `[keys]` action `command_palette`; the "/" key of the US layout, so
  it works in any layout) opens a field and a list of commands over the terminal, like the "/" list of Claude Code:
  name, description and shortcut; Cmd+/ again closes it. Typing filters by name, description and aliases, the match
  highlighted; ↑ and ↓ (and Ctrl+P, Ctrl+N) select, Tab completes a name, Enter runs, Esc closes. Ferma itself does not
  take "/": the line being typed belongs to the shell and the program (paths such as `cd /usr`, search in vim and
  less, the commands of Claude Code itself), and a terminal does not know where that line starts.
  - **Where the commands come from.** The `[keys]` actions and the menu items, with no list of their own: a new action
    shows in the palette by itself, and each has a shortcut or a menu item. A command whose feature does not exist yet
    comes with it.
  - **An empty field leaves out what the keyboard has.** An empty field shows only the commands without a shortcut of
    their own (the ones run last first, then the groups: agents, tabs, folder, Ferma) and the open tabs. Commands with
    a shortcut (⌘T, ⌘N, ⌘W, ⌘J, ⌘F, ⌘K, ⌘, and others) are found by typing, with their shortcut on the right: the
    palette teaches the shortcut rather than stands in for it. The rule follows the `[keys]` in force: a shortcut
    unbound brings its command back to the empty list, one bound takes it out.
  - **The first version: 8 commands and the tabs.** Agents: New Claude Code Tab Here (`claude` in the tab's folder).
    Tabs: Rename Tab, Move Tab to New Window, Merge All Windows. Folder: Show Folder in Finder, Copy Folder Path, Open
    Folder in Editor (the editor of `editor`). Ferma: Settings: <pane> — one row, opened into six panes by typing;
    Settings: Appearance has the aliases "theme", "colors", "font". No command of its own for the theme: it changes
    in Settings.
  - **Later, each with its feature.** Without a shortcut (in the empty list): Mute Tab, Install Agent Hooks…,
    Keep Tab in Background (FR-TAB-10), New Tab in Folder…, Save History to File…, Restart Tab
    Command (the own command of an ended tab, again in its folder), Close Other Tabs, Check for Updates… (FR-UPD-2).
    With a shortcut (by typing only): Reopen Closed Tab ⇧⌘T, Copy Last Command Output ⇧⌘C.
  - **A second step.** A command with a choice opens it in the same panel; ⌫ in an empty field goes back. New Tab in
    Folder… lists the folders of open tabs, recent ones, the home folder and Choose in Finder…; Enter opens a tab,
    Option+Enter a window, Cmd+Enter Claude Code in that folder.
    - The folders of open tabs: of every window, hidden ones too, each once, with the number of tabs in it. Recent:
      folders the tabs have been in since Ferma started and those chosen here, newest first, without the open ones; at
      most 16 and 4 KB of paths, in memory only. Then the home folder and Choose in Finder… (a sheet of the window to
      pick a folder; the key that opened it says tab, window or Claude Code). Typing filters by the path.
    - The folder is looked at by `fermad` as the folder of new tabs is (FR-TAB-14): one on a network disk that does not
      answer does not hold up the sessions. A folder that is gone, or does not answer, opens no tab and says so; a
      window opens all the same, where new windows open, and says so. The setting for new tabs and windows is not used
      here: the folder chosen is. Home and Choose in Finder… show at once; the other folders follow when looked at,
      off the main thread. The lists show only folders on this Mac's disks: a path a program named (OSC 7)
      never has Ferma look at a network disk; such a folder is picked with Choose in Finder….
  - **Cmd+P** (`quick_open`) is the same panel opened at the list of the tabs of all windows: what each does, where and
    what it uses (FR-TAB-12), those waiting for input on top. The palette opened by Cmd+/ finds tabs too, in a group after the commands.
    The footer of the Cmd+P list says how to get to the commands: "⌘/ commands", with the shortcut `[keys]` gives
    `command_palette` now; only one with Cmd (others go into the field while the panel is open), none when it has
    none. VoiceOver hears it when the list opens.
  - **Other ways to open it.** With the mouse: the item Window → Commands… with Cmd+/ (Help's search finds it too),
    the first item of the "⌄" menu at "+" and the first item of the terminal's context menu. No button of its own: the
    tab bar is the title bar (ADR-0020) and its room is for tabs, and the session line can be turned off. The first
    start card tells of the palette: "⌘/ — all commands".
  - **Your own shortcuts.** Cmd+/ and Cmd+P can be rebound in `[keys]` (for example `"cmd+shift+p" = "command_palette"`
    for VS Code habits).
  - **Costs nothing when closed.** The layer is made when it opens and goes when it closes; typing draws no terminal
    frame; a closed palette holds no layer and no picture and wakes nothing; after the first opening the window keeps
    Core Text's font caches (about 1 MB of live objects, measured in docs/architecture.md, 6.8). VoiceOver hears what
    opened and the chosen row at each change; with Reduce Motion the panel shows without animation.
- **FR-WIN-8 (S).** Ferma from Finder.
  - **Services.** "New Ferma Tab Here" and "New Ferma Window Here" in the context menu of Finder (Services, or at the
    end of the menu when few services are on), for a folder, and for a file its folder; the first item chosen counts.
    A tab opens in the window in front, or in a new window when none is shown; the window item opens a new window.
    A shortcut for either is set in System Settings → Keyboard → Keyboard Shortcuts → Services.
  - **The Dock icon.** A folder dropped on it, or opened with Open With → Ferma, opens a tab there the same way.
    Ferma does not become the app that opens folders: Finder keeps them.
  - The folder is looked at as for New Tab in Folder… (FR-WIN-7, FR-TAB-14); one that is gone says so. Nothing runs for
    it while idle: no process of its own (a Finder Sync extension would be one), macOS starts Ferma when it is not
    running. Then the windows Ferma keeps open as usual, and the tab comes beside them. The window that takes the tab
    is the one in front on the screen; it comes forward (out of the Dock too). A package (an app, a bundle) counts as a
    file. The services show once macOS has registered Ferma: from Applications, after its first start (else
    `/System/Library/CoreServices/pbs -update`, or log out and in).
- **FR-WIN-9 (S).** A card for the first start: once, over the terminal of the first window, a message (ADR-0019)
  "Welcome to Ferma" with what is worth knowing first — ⌘T a new tab, ⌘J the next session waiting for input, ⌘/ all
  commands, ⌘, settings (the shortcuts as `[keys]` has them now) — and two buttons: Commands… (the palette) and
  Install Agent Hooks… (FR-AG-3). It stays until closed (its ×, Cmd+.); Esc stays the program's. Once shown it is not
  shown again for this user (an update from a version before it shows it once too: it brings the palette). Any other message goes in
  front of it, and it comes back after. Nothing runs for it after: no timer, nothing checked at start but one flag.
- **FR-WIN-10 (S).** The shared window for text (docs/design/whats-new.md): a program of its own, `ferma-text`. A
  title, a header if wanted, text with simple markup that scrolls, and at the bottom, if wanted, up to three buttons
  and a link. Whoever opens it gives what it shows as lines in stdin, and may replace it while it is open; its theme
  is that of Ferma's window and changes with it; the window tells the button pressed and that it was closed. It uses
  no network and reads no files; stdin closed, it exits. It takes neither memory nor frames of the window of Ferma.
- **FR-WIN-11 (S).** The quick terminal (docs/design/quick-terminal.md, sections 4, 5.1–5.3, 5.8–5.11): one window of Ferma
  per Mac, which a global key shows at an edge of the screen over any program, a full-screen one too, without bringing
  Ferma to the front, and hides, giving the keyboard back to where it was. ⌥ and the key under Esc by default; the edge,
  the size, the screen and the keys are in `[quick_terminal]` and Settings → Keyboard. It hides when the keyboard goes to
  another window, unless its Keep Open pin is pressed. It asks for no permissions and sees no other keys. Off until the
  user turns it on.
- **FR-TAB-1 (M).** Tab bar at the top of the window. A tab shows the agent status icon (FR-AG-1),
  the title, a mark for new output in the background, an attention mark after BEL, and a close button on hover, in place of
  what stands at its end.
- **FR-TAB-2 (M).** Cmd+T opens a new tab in the working folder of the active tab (from OSC 7, otherwise from
  the current folder of the foreground process) with the default command.
- **FR-TAB-3 (M).** Cmd+W or the button closes the tab and terminates its session (FR-SES-4). If anything other
  than a shell waiting for input is running in the session (work: a program, a job of the shell in the background or
  stopped, a tab with a command of its own), confirmation is asked first.
  - **Close Other Tabs** in the palette (FR-WIN-7), when the window has more than one tab: every tab of this window but
    the one in front closes. When work runs in any of them, one question names it — Close Tabs or Cancel; nothing
    closes before the answer, and Close Tabs closes only the tabs the question was about (one that came meanwhile
    stays). The tabs of other windows are not touched.
  - **Reopen Closed Tab** (Shell → Reopen Closed Tab, ⇧⌘T, `[keys]` action `reopen_closed_tab`; the palette finds it):
    the last tab the user closed in this window (Cmd+W, its ×, Close Other Tabs) comes back in its place — its command
    with the same arguments in its folder, with its name and Mute Tab. Its output does not come back: closing ended its
    programs (FR-SES-4). Again and again: the one closed before. `fermad` keeps at most 10 closed tabs and 64 KB of
    them, in memory only; a tab whose command ended and that the user then closed is kept (it runs
    again, as Restart Tab Command does); a tab closed by its own `exit`, the tabs of a window closed whole, and tabs
    killed by `fermactl` are not. The last tab of a window that went comes back in another window, at the end. One
    whose command is bigger than the budget is not kept. Nothing to reopen, or its folder gone: a message says so, nothing opens.
- **FR-TAB-4 (M).** Switching: Cmd+1…Cmd+8 — by number, Cmd+9 — the last one, Cmd+Option+← and
  Cmd+Option+→ (as in Chrome and Firefox), Cmd+Shift+[ and Cmd+Shift+] — the adjacent one, in a circle, mouse click.
  Each press is a step, however fast they come, and a command about the tab in front (Cmd+W, Cmd+K, Cmd+J, pinning, Copy Last
  Command Output, Move Tab to New Window, those of the palette) right after a switch is about the tab switched to. While a new
  tab opens or one closes the steps, the numbers and Cmd+J wait for the tabs as they will be, and Cmd+W and Cmd+K touch no
  other tab. The same goes for a tab chosen in the palette, brought from another window or kept in the background, and for
  Cmd+1…Cmd+9 right after Merge All Windows. What is typed or pasted and Cmd+F right after a switch wait for the screen of the
  tab switched to, and everything pressed after them waits behind them, in its order. Once `fermad` has not answered for 1 s, a
  shortcut pressed then no longer waits (Cmd+Q works; Cmd+W and Cmd+K touch no tab until the answer), and a new tab or a click on
  one lets go of what was typed before it. Up to 256 presses wait; what follows the one let go is let go too. So is all that was
  pressed for a tab that did not come (it did not open, asks before it closes, has ended) before the window heard of it, and what
  was typed for a tab that waits for Enter to start its command (FR-SES-12).
- **FR-TAB-5 (M).** Tab title: name set by the user; otherwise title from the program (OSC 0/2);
  otherwise the name of the folder and of the foreground command. A name from the user does not hide the
  title of the agent: in a tab with an agent (FR-TAB-18) it is the second line while there is nothing the agent does or
  asks (FR-AG-12). There is no such line in a pinned tab, when the title is the same as the name, and when it only names
  the agent ("Claude Code").
- **FR-TAB-6 (M).** Renaming by double-clicking the tab or via `fermactl rename`. The current name is selected, as in Finder: typing replaces it, Enter keeps it, Esc cancels.
- **FR-TAB-7 (M).** Reordering tabs by dragging.
- **FR-TAB-8 (M).** When space runs out, tabs shrink to a minimum width, beyond that the bar scrolls;
  the active tab is always visible.
- **FR-TAB-9 (M).** The set of tabs, their order, names and the active tab are stored in `fermad` and restored
  when the window is reopened.
- **FR-TAB-10 (S).** Detach a tab: remove it from the window, leaving the session running in the background; bring it back via the session
  list or `fermactl focus`.
  - **Keep Tab in Background** in the palette (FR-WIN-7) takes the tab in front into the background, as Keep in
    Background does when a tab with work is closed (FR-WIN-3): into a hidden window, or, with none, a new one that
    never shows. With the last tab the window closes, as after Keep in Background (FR-WIN-3): Ferma stays in the Dock,
    and its icon brings back a window with the background tabs. An ended tab has no such command.
  - Back: Open Here in the menu of the background chip (FR-TAB-13); in Go to Tab… (Cmd+P) a
    background session is marked "in background", and Enter brings it into this window instead of showing the hidden
    window with all its tabs; so does the bar's button of all sessions (ADR-0020). The Dock menu, the menu bar and
    notifications show the session where it is. `fermactl focus` shows it where it is.
- **FR-TAB-11 (S).** Splitting a tab into panes.
- **FR-TAB-12 (S).** The list of tabs: what each does, where, what it uses. There is one: Cmd+P (`quick_open`), Go to
  Tab… in the palette (found by "session overview", "memory", "cpu" too) and a click on the mark of the limit open the
  same — the tabs of every window, those in the background and of the quick terminal too.
  - **A row has two lines.** The first: the mark of the status, as on the tab, the sign of the agent (FR-TAB-18), the
    name, the pin of a pinned one, "in background" or "in quick terminal"; at the right, under the names of the columns,
    the agent's model and effort, its share of context (yellow from 70%, red from 90%), CPU, memory. The second: what
    goes on — what the agent asks, what it does and for how long, the command with its progress (FR-TAB-17) and time, or
    how the last one ended ("make · exit 2 · 48 s") — and at the right the folder and the branch. A long path is cut at
    its start, a long command at its end; its code and time stay.
  - The tab in front has a bar at the edge and a bold name. Those waiting for input on top, then the order of the
    windows. A tab asleep says "Asleep" and has no numbers.
  - Typing searches all that the row says except times and numbers: they change by themselves. What was
    found stays in the list until the query changes, though its tab does something else by then. Enter goes there, Esc and
    Cmd+P again close; ⌫ in an empty field goes back to the commands when the list was opened from them.
  - In a narrow window the model and the limits of the footer go; "in background" and "in quick terminal" move to the
    second line. With no room there either, the branch gives way, then the folder, the command and that mark itself; the
    code and the time stay.
  - CPU is the share of one core over the last interval (100% is a whole core); before the second sample, "…".
    Memory is the physical footprint, as Activity Monitor shows it, of the shell and all its descendants (FR-SES-8).
  - The list shows at once, CPU and memory come after. All of the rows updates every 2 s, only while the list is open
    and the window is on screen and not covered; the chosen tab stays chosen. Sampling runs on a background thread of the
    window, one walk of the process list for all sessions; neither `fermad` nor the main thread computes anything. A
    closed list does nothing.
- **FR-TAB-13 (S).** Sessions of hidden windows (kept in the background) are told at the right end of the tab bar of a
  shown window: their number, how many wait for input and the mark of the most urgent. A click lists them; Open Here
  brings one into this window, Show Background Windows shows the hidden windows. The chip is a layer of its own: a
  change of it draws no frame.
- **FR-TAB-14 (S).** Folder of new tabs and windows. Settings → Shell: New tabs open in and New windows open in, each
  with three values — Same as Current Tab, Home Folder, Choose Folder… (a folder from the standard open panel, shown beside
  it with `~`). In the file — `new_tab_dir` and `new_window_dir`: `"current"`, `"home"` or a path, absolute or with
  `~`; any other value is an erroneous key (FR-CFG-1). Defaults keep the old behaviour: tabs `"current"`, windows
  `"home"`.
  - **Where it applies.** Everything that opens the default shell without naming a folder: Cmd+T, the + button,
    Shell → New Tab, Shell → New Window (Cmd+N), the menu items at + and in the Dock. It does not apply where the
    folder is already named: `fermactl new` (the caller's folder or `--cwd`), reopening a closed tab, continuing where
    Ferma left off, Move Tab to New Window.
  - **The current tab** is the one in front in the window it is opened from; for a new window, the tab in front in
    the frontmost window. No window shown (all kept in the background, opened from the Dock) — the last active tab;
    no sessions — the home folder. The tab's folder is as in FR-TAB-2, but a folder not on a local
    disk that a program named (OSC 7) is taken only when the process is in it too, otherwise the process's folder:
    text in the output must not send Ferma to a server. For an ended session, the last one known.
  - **ssh.** OSC 7 with a foreign host is not the tab's folder: there is no such folder on this Mac, and one with the
    same name (`/tmp`) is not it. Our host is empty, `localhost` or this Mac's name (any case, with `.local` or
    without). Then the folder of the foreground process is taken — where `ssh` was started.
  - **The folder is missing**, not a folder or not permitted — the home folder. For a folder of one's own (Choose Folder…)
    also a message at the bottom of the window with a Settings… button — once per value, not per tab; a vanished
    folder of the current tab is silent.
  - **Next to no waiting.** A look at a folder that is not on a local disk holds the event loop of `fermad` up for
    0.2 s at most; a folder that does not answer in that time gives the home folder, and while that look is out the
    folder is not waited for again. A new tab and window in a folder on a local disk are no slower than NFR-PERF-8;
    the folder is found only at the moment of opening, nothing is polled when idle.
- **FR-TAB-15 (S).** A pinned tab (docs/design/pinned-tabs.md, ADR-0021). Pin Tab in the context menu of the tab, in the
  Shell menu, in the palette and with ⌃⌘P (`[keys]` action `pin_tab`); `fermactl pin ID` and `unpin ID`.
  - **Place and look.** Pinned tabs stand at the left, before the others, with a gap; a drag changes the order inside
    their part, no tab crosses its edge. As wide as the name, 80 to 160 points; a pin in place of the close button,
    always shown, a click on it unpins. One asleep is marked ◌.
  - **Comes back.** After a quit, a restart of the Mac, a crash and an update the tab is in its place with its history
    (FR-SES-12, FR-HIS-9); windows with pinned tabs open with the size and place they had.
  - **Closes only with consent.** Cmd+W and Close Tab ask: its history is deleted with the tab. Close Other Tabs leaves it
    alone; `exit` and the end of its program leave the tab, Enter starts the program again. The close button of one of
    several windows moves its pinned tabs to another window, programs and all.
- **FR-TAB-16 (S).** The context menu of a tab: a right click or Ctrl+click on the tab, a system menu. It acts on the tab
  clicked and does not switch to it. Pin Tab / Unpin Tab, Rename…, Mute Tab / Unmute Tab, Restart Tab Command, Save History
  to File…, Show Folder in Finder, Copy Folder Path, Move Tab to New Window, Keep Tab in Background, Close Other Tabs, Close
  Tab; items that do not apply are not there. Every item has a way without the mouse.
- **FR-TAB-17 (S).** The progress of a program (OSC 9;4, as in ConEmu) is a strip at the bottom edge of its tab, a tab in the
  back too: a share from 0 to 100 in the colour of work, an error in red, a pause in yellow (without a share of their own both
  keep the one before, and without one before are full), "busy, share unknown" as an even pale strip of the whole
  width. It goes when the program takes it down, when the command ended or a prompt came (OSC 133), on a terminal reset
  (RIS) and with the end of the session; without the shell's marks, after `idle_after` of silence when no program but the shell
  itself is left in the session. The strip is a layer: the render server leads it evenly from a share to the next (60 frames/s at most; a step takes as
  long as the one before, 0.1–0.4 s; with Reduce Motion it is there at once), and between steps it stands still: no frame of
  the terminal, no work at rest; the window hears of it at most 10 times a second a tab, and the program's last word always comes. An update of Ferma
  (FR-SES-10) does not hand it over: the program's next message shows it.
- **FR-TAB-18 (S).** Which agent runs in a tab: its sign before the title, in the middle with it; in a pinned tab after the
  status. Known are Claude Code (its crab), Codex, OpenCode, GitHub Copilot CLI, Gemini CLI, Antigravity CLI, Cursor CLI, Qwen Code,
  Kimi Code and Grok: each has the mark its maker shows on its own site. It is there while the agent is the program in the
  foreground: typed in the shell, the command of the tab, in place of the shell (`exec`); Ctrl+Z and the end take it away.
  - The agent is known by its program, not by its output: the file's name, the folder of its installer
    (`~/.local/share/claude/versions/2.1.351`: macOS calls that process "2.1.351"), the script an interpreter runs, the name it
    gives itself (Kimi). Cursor started as `agent` is known too. An agent behind ssh, in tmux or screen, or started by another
    program (`caffeinate claude`) is not seen.
  - `fermad` looks when it makes the list of tabs, at each program once; at `env`, a script or an interpreter that is no agent yet three
    times more, within 5 s: agents start through them. Nothing runs for it at rest. It also looks when another
    program has come in front by the time something is printed: so the sign comes and goes in a shell without marks (OSC 133) too.
  - The sign an agent itself puts first in its title (Claude Code: ✳ at rest, ◐ ◑ at work; Gemini CLI: ◇ ✦ ✋; OpenCode: `OC |`) is
    taken off, and spaces at its end: the status says it. It does not come back when the agent ended, and no list of tabs is sent while it turns. One symbol (U+2190–U+2BFF) and a space; a word and an emoji stay. A name the
    user gave (FR-TAB-5) stays as it is.
  - Where the title would have less than 24 pt and needs more, there is no sign; nor while the tab is renamed. A sign of one colour
    reads at 3:1 on the tab in every theme, of several at least one of them does; a black and white mark takes the colour of the
    text. `fermactl list --json` has the agent as `agent`.
- **FR-TAB-19 (S).** The tabs of the quick terminal (docs/design/quick-terminal.md, sections 5.4–5.7): a group of their own, one
  per `fermad`, with all that ordinary tabs can do. Move Tab to New Window and Move Tab to Quick Terminal take a tab there and
  back without interrupting its program, the only tab too. A pinned one comes back to the quick terminal after a quit and a
  restart. The lists of sessions mark its tabs “in quick terminal” and show them where they are; a hidden quick terminal is not
  the background (FR-TAB-13). Turned off, all its tabs go to an ordinary window at once.

### 5.2 Sessions and processes

- **FR-SES-1 (M).** A session consists of a PTY, a command, screen state, history and metadata, and lives in `fermad`
  independently of the window. A program stopped by a signal (`kill -STOP`, `suspend` in bash) has not ended: the
  tab stays its own, and after `kill -CONT` it goes on.
- **FR-SES-2 (M).** The default command is the user's login shell (`$SHELL`, `argv[0]` prefixed with "-").
  Another command (for example, `claude`) can be set in the settings or in `fermactl new`.
- **FR-SES-3 (M).** Session environment: `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=Ferma`,
  `TERM_PROGRAM_VERSION`, `FERMA_SESSION=<id>`, `FERMA_RUN=<run of fermad>`, `FERMA_SOCKET=<path>`; `PATH` ends with the folder of `fermad`
  (in Ferma.app, the one of `fermactl` too), so `fermactl` is called by name. The rest of the environment is set up by
  the login shell.
- **FR-SES-4 (M).** Session termination: close the PTY (SIGHUP to the foreground group), after 3 s SIGTERM to all
  process groups of the session, after another 3 s SIGKILL. Timeouts are configurable.
- **FR-SES-5 (M).** The session process has exited. If it is the default shell and the code is 0 (the user typed `exit`
  or pressed Ctrl+D), the tab closes. If it is a custom command (`claude`, `fermactl new -- …`) or the code is not 0,
  the tab stays with the mark "finished, code N" and the finish time. The behavior is configurable.
  - **Restart Tab Command** in the palette (FR-WIN-7), only for an ended tab: the same command with the same arguments
    again in the tab's folder (the last one it reported, else the one it started in), in this tab's place and with its
    name (and its Mute Tab). The ended session's output goes with it. A folder that is gone, or on a disk that does not
    answer, restarts nothing and says so. `fermad` keeps the command, across an update without stopping the
    sessions too (FR-SES-10); a session started before a version that keeps it has no restart, and a message says
    why.
- **FR-SES-6 (M).** Sessions keep running with the window closed when the user keeps them in the background
  (FR-WIN-3), and after the client crashes.
- **FR-SES-7 (M).** `fermad` is started by the client or `fermactl` on first access and exits on its own
  when there are neither sessions nor connected clients left. One that is stopping starts no sessions: they go to the next.
- **FR-SES-8 (S).** Resource accounting for the session's process tree: CPU, memory, number of processes. The window
  computes it when the list of tabs asks (FR-TAB-12); descendants are found by parent process, and a process
  handed to launchd is not counted. CPU time is that of living processes and of children that ended (their time goes
  to the parent); never more than every core. Processes of another user (`sudo`) the system does not show; they are not counted. An ended session
  shows no numbers.
- **FR-SES-9 (S).** Per-session limits: `setrlimit` at startup, lowered priority and quality of service class
  (QoS) for background sessions.
- **FR-SES-10 (C).** Updating `fermad` without stopping sessions: handing PTY descriptors and state over to the new
  process.
- **FR-SES-11 (C).** Preserving the tab list and history across a computer reboot (processes are not
  restored).
- **FR-SES-12 (S).** A pinned tab (FR-TAB-15) without a program sleeps: no process, no screen in memory. Shown, it wakes: its
  history is on the screen, under a line “saved …” the default shell starts in its folder, and a tab with a command of its
  own waits for Enter. Until the first input nothing is saved, and a `clear` in the shell's start-up files erases nothing
  saved: opened, looked at, closed — the tab is as before. Waking does not change the number of the tab.

### 5.3 Terminal emulation

- **FR-VT-1 (M).** Parsing of UTF-8 and ECMA-48/xterm control sequences. Invalid bytes
  are displayed as U+FFFD; so are the C1 controls (U+0080–U+009F), as a byte or in UTF-8: only their forms with ESC
  control anything.
- **FR-VT-2 (M).** Cursor and editing: CUU, CUD, CUF, CUB, CUP, HVP, CHA, VPA, CNL, CPL, ED (0–3), EL,
  ICH, DCH, ECH, IL, DL, SU, SD, DECSTBM, IND, NEL, RI, HTS, TBC, CHT, CBT, DECSC, DECRC, REP, RIS, DECSTR.
- **FR-VT-3 (M).** SGR: bold, faint, italic, underline (single, double, curly, dotted,
  dashed), blink (without animation), inverse, hidden, strikethrough. Colors: 16, 256 and 24-bit, in both
  ";" and ":" forms. Underline color (SGR 58/59). Each underline is drawn in its own shape; a wave runs on from
  cell to cell without a seam and stays in its row.
- **FR-VT-4 (M).** DECSET/DECRST modes: 1, 6, 7, 12, 25, 47, 1047, 1049, 1004, 2004, 2026; IRM mode (4).
- **FR-VT-5 (M).** G0/G1 character sets with DEC Special Graphics (box drawing).
- **FR-VT-6 (M).** Terminal responses: DA1, DA2, DSR 5 and 6, DECRQM for supported modes, XTVERSION,
  OSC 10/11 (query of text and background colors).
- **FR-VT-7 (M).** OSC: 0 and 2 — title (1, the icon's name, is not shown), 7 — working folder, 8 — hyperlinks, 9 and 777 — notifications, 9;4 — progress (FR-TAB-17),
  52 — write to the clipboard from the tab in front (told as NFR-SEC-3 says; reading is forbidden). Limit — 1 MB; in the first
  version about 48 KB of text, because the parser's OSC buffer is 64 KiB (docs/memory-model.md, section 10). OSC 133 (prompt marks) — S.
- **FR-VT-8 (M).** kitty keyboard protocol: query, enable and disable (CSI ? u, CSI > u, CSI < u),
  the "disambiguate escape codes" flag — this is enough for Shift+Enter. Other flags — S.
- **FR-VT-9 (M).** Character width per Unicode 15 and newer. Wide characters occupy two cells. A grapheme cluster
  (emoji with ZWJ, modifiers, flags, combining marks) occupies one position.
- **FR-VT-10 (M).** Resizing: TIOCSWINSZ and SIGWINCH. Content without reflow (truncation or
  padding), the cursor stays within the screen. A new width reflows the primary screen since FR-VT-13.
- **FR-VT-11 (M).** Cursor shape DECSCUSR. Blinking is off by default; if enabled, the cursor blinks
  only when the window has focus.
- **FR-VT-12 (M).** BEL sets an attention mark on the tab and lights the tab for a moment when it can be seen (no
  frame for a window or a tab nobody sees); the system sound plays with the `bell_sound` setting, at most once a
  second; no sound by default.
- **FR-VT-13 (S).** Reflow of soft-wrapped lines when the width changes. A line wrapped at the bottom of a scroll
  region goes on in the row the region opens there, whether the region scrolls into the history or in place:
  reflow and copying keep it one line.
- **FR-VT-14 (S).** Mouse reports: modes 1000, 1002, 1003, 1006. A button pressed over the grid is released for
  the program wherever the pointer is; in 1003 a move without a button is told once a cell.
- **FR-VT-15 (S).** Box-drawing and block characters (U+2500–U+259F) are drawn programmatically, without gaps.
- **FR-VT-16 (C).** Images (kitty protocol, sixel).
- **FR-VT-17 (M).** A scroll region that begins on the screen's first row (DECSTBM; apt keeps its progress on the last
  row so) scrolls into the history, as the whole screen does: a line feed at its bottom (LF, IND, NEL) and SU send the
  rows leaving its top to the history, the rows below it stay. Only on the main screen (the alternate one has no
  history) and only for scrolling: IL and DL move rows in place, as in Ghostty. A region below the first row scrolls
  in place, as before. As Alacritty and Ghostty do.

### 5.4 Input, selection, clipboard

- **FR-IN-1 (M).** Key encoding as in xterm: function keys, arrows, Home/End, PgUp/PgDn
  with modifiers.
- **FR-IN-2 (M).** Option as Meta (ESC prefix): left, right, both or neither. Left by default.
- **FR-IN-3 (M).** macOS input methods and dead keys: the composition string is shown at the cursor
  in place of the text there, moved left at the right edge; the result goes to the PTY. The name of a tab and the find
  field take it the same way.
- **FR-IN-4 (M).** Ctrl+V is passed to the program as 0x16 (Claude Code uses it to paste an image from the
  clipboard). Text is pasted with Cmd+V.
- **FR-IN-5 (M).** In mode 2004 a paste is wrapped in `ESC[200~` and `ESC[201~`, and ESC characters inside
  the pasted text are removed.
- **FR-IN-6 (M).** A large paste (up to 100 MB) is written in chunks as the PTY becomes ready, the interface does not block.
  Ctrl+C during a paste cancels the remainder.
- **FR-IN-7 (M).** Dragging files into the window inserts their paths, escaped for the shell, separated by spaces.
- **FR-IN-8 (M).** Mouse selection: by character, by word (double click), by line (triple click),
  rectangular (with Option), with auto-scroll through history. Cmd+C copies: soft wraps do not produce line
  breaks, trailing spaces are trimmed.
- **FR-IN-9 (M).** Cmd+K clears the screen and the entire session history, including files on disk.
- **FR-IN-10 (M).** Cmd+click on an OSC 8 hyperlink or on a plain URL in the text (http, https, mailto) opens
  it in the browser; a `file://` link is shown in Finder. With Cmd held the link under the pointer is underlined.
- **FR-IN-11 (S).** Cmd+click on a path in the output (`src/term.rs:120:5`, `app.ts(1,7)`, `File "x.py", line 3`)
  opens the file in its default app when that app is a known editor, IDE or viewer — at that line and column in an
  editor or IDE — and otherwise (no default app, or one that might run the file rather than show it) in the editor
  of the `editor` setting (the
  default text editor of macOS without it); a folder is shown in Finder. A relative path is looked for from the folders of the program in
  front and of the shell and from the folders above them. With Cmd held the path is underlined; without Cmd nothing
  is looked for.
- **FR-IN-12 (S).** Moving along the line typed, as in a text field of macOS: Cmd+← and Cmd+→ go to its start and end
  (Ctrl+A and Ctrl+E; Home and End on the alternate screen); Option+← and Option+→, with either Option, go a word left
  and right (Meta+B and Meta+F; Alt+arrows on the alternate screen). The shell integration binds them to words parted
  by spaces in zsh, by the words of the shell in bash 4 and later, unless the user bound something else to them.
- **FR-IN-13 (S).** The context menu of the text: a right click or Ctrl+click in the terminal, a system menu. On the
  selection it acts on it; elsewhere the word under the pointer is selected, on a link or a path nothing is. Copy, Paste,
  Open Link / Open File / Show in Finder and Copy Link / Copy Path (FR-IN-10, FR-IN-11), Find "…" (what is selected within
  a line, FR-HIS-6), Copy Last Command Output (FR-HIS-8), Select All, Commands… (FR-WIN-7); items that do not apply are not
  there. A path is copied as a shell takes it when its name is unusual (quoted, as in FR-IN-7), here and in every menu.
  A program that reads the mouse gets the click itself; with Shift it is the menu's.

### 5.5 Scrollback history

- **FR-HIS-1 (M).** Scrolling with the wheel and trackpad, Shift+PgUp/PgDn, Cmd+Home/End. New output does not shift
  the position while the user is browsing history; keyboard input returns to the bottom.
- **FR-HIS-2 (M).** History is stored in three tiers: hot, warm and cold (docs/memory-model.md).
  Transitions between tiers are invisible to the user.
- **FR-HIS-3 (M).** Default budgets: hot tier — 2000 rows per session; warm — 8 MB per session
  and 64 MB in total; cold — 1 GB per session and 10 GB in total. When the cold budget is exceeded, the
  oldest blocks are deleted.
- **FR-HIS-4 (M).** Writing history to disk can be disabled for a session; then, when the warm tier overflows,
  the oldest rows are deleted.
- **FR-HIS-5 (M).** History files are deleted together with the session; those of a pinned tab with the tab (FR-HIS-9).
- **FR-HIS-6 (S).** History search (Cmd+F), including the cold tier, with match highlighting: plain text, any case
  without a capital letter, a line wrapped by the edge of the window is one line; 1 GB of history in under 2 s, the
  window does not freeze; refined in ADR-0017.
- **FR-HIS-7 (S).** Export of session history to a text file.
  - **Save History to File…** in the palette (FR-WIN-7): a save sheet of the window, then the whole history of the tab
    in front, every tier, oldest first, ending with the screen: plain text, no escape sequences, a line wrapped over
    the edge of the screen joined back, trailing spaces and the empty lines at the end left out. A message says how
    many lines went where; one that says what went wrong when it fails (blocks that could not be read are counted).
  - `fermad` writes the file on a thread of its own, from the blocks as they are (no copy of the history in memory),
    into a temporary file renamed into place when done: a failure leaves no half file. The file is the user's only
    (0600): a history holds what was typed. The tab and the window go on meanwhile; one save at a time per window. A file that
    is a symbolic link is written where it points, there or not yet; a link of another user is refused: in a folder
    everybody writes to it could lead the history into the user's home. While a full-screen program shows (the
    alternate screen), the file ends with its frame, as the search sees it (FR-HIS-6). A save under way when fermad
    hands over to a new version (FR-UPD-1) stops and leaves nothing.
- **FR-HIS-8 (S).** Jumping between prompts using OSC 133 marks: Cmd+↑/↓ go to the previous and next prompt in
  every tier; each command shows whether it ran, ended well or failed, and its exit code and duration on hover. zsh and
  fish 4 give the marks by themselves, bash and fish 3 by one line (`fermactl shell-integration`); refined in ADR-0016.
  - **Copy Last Command Output** (Edit → Copy Last Command Output, ⇧⌘C, `[keys]` action `copy_last_output`; the palette
    finds it): the output of the last command of the tab in front that ended, from where it started (OSC 133;C) to the
    next prompt, from every tier, goes to the clipboard as plain text: no escape sequences, wrapped lines joined, no
    spaces at the ends of lines and no empty lines at the end; the limits of Cmd+C hold (FR-IN-8). A message says how
    many lines. Without the marks (no shell integration, a program of its own) or with no command ended yet, a message
    says why and the clipboard stays as it was. A change of the window's width (lines laid out again) or the screen erased while the
    command runs (`clear` in it) keeps the right rows; Ctrl+L at the prompt erases the last output (a message says
    so). Output that scrolls in a region (DECSTBM: apt keeps its progress line so) or is moved by IL/DL keeps its rows;
    lines scrolled out of a region below the first row (into no history, FR-VT-17) are gone from the screen and so
    from the copy. Its start gone from the history (its budget): what is left. An
    update of Ferma without stopping the sessions forgets the last output; the next command is marked again.
  - **An agent's last answer.** In a tab of Claude Code with Ferma's hooks (FR-AG-3), ⇧⌘C copies the agent's last
    answer instead, while no command started after it (also once the agent itself ended, after /exit): the text the
    agent wrote (Markdown as it is), without the frame, tool calls and input box its screen shows, and no control
    characters; Cmd+K forgets it. Commands are told by the shell's marks: without them (no integration) the answer
    stays the last until the next one. Its Stop hook (`fermactl status turn-done --hook`)
    hands `fermad` the `last_assistant_message` Claude Code gives it; `fermad` keeps the last one a session, at most
    256 KB (longer: its start), in memory only. Hooks installed before this (Stop without `--hook`) give no answer
    until Install Agent Hooks… runs again; it updates that hook in place.
- **FR-HIS-9 (S).** The history of a pinned tab (FR-TAB-15) stays on disk after a quit too, in
  `~/Library/Application Support/Ferma/pinned`: everything typed and everything programs printed, with colours, links and
  the marks of commands, within FR-HIS-3. No time limit: it is deleted by closing the tab (after a question), by Cmd+K and
  `clear` (at once, on disk too) or by the size limit, the oldest lines.
  - Written when the output falls silent (at most once a minute), on quit and before a program ends; a full block of
    history at once. Nothing changed, nothing is written.
  - Opening reads the screen, the hot history and the index; the rest comes block by block when scrolled to.
  - Near its limit (90%) the tab says so once; a history whose oldest lines were removed starts with a line saying so. The
    limit of all tabs takes from the ordinary ones first. Settings → History shows the room taken.
  - A full-screen program leaves only its last frame (AT-5). `history.disk = false` is stronger than a pin.

### 5.6 Agent statuses and notifications

- **FR-AG-1 (M).** Each session has a status: "working", "needs an answer", "waiting for input", "turn finished", "idle",
  "finished (code N)", "unknown". The status is shown as an icon on the tab.
  - **"Needs an answer" (`asking`, S).** The agent stands still until you answer: it asks for a permission, has a question
    with choices or a plan. Which it is, in one line of up to 200 characters ("Allow Bash: rm -rf node_modules"; invisible characters and those that turn text round show as "�"): in the
    palette before the folder, in the list of tabs, in the menus of the Dock and the menu bar, in
    `fermactl list --json` (`message`). The notification names the tool alone ("Allow Bash"), a question and a plan as "needs
    your answer": a command may hold a secret, and the Notification Center keeps it. Such tabs come first wherever the waiting ones are listed.
    A key that answers ends it; at choices to tick, where a digit ticks one, only the agent tells that they were sent.
    A request holds the status until it is answered: neither the end of a turn, nor a new turn, nor a message sent past it
    takes its place. A subagent in the background stands and waits also when the agent itself has ended its turn. Of several
    requests the tab names the one on the screen, which is the first; with that one answered it names the next, and only
    then comes the notification of it. The tab tells of the end of the turn when no request is left on the screen. Two calls
    begun at once are two requests of one agent, one after the other. When it is not seen whether one was answered (a click
    may have missed), the agent's title settles it: while the sign in it stands, the last request waits. With no title the
    status gives way to the agent's next word, and its reminder brings the request back. A script that asks with the same
    words while its question stands reminds: there is no second notification.
- **FR-AG-2 (M).** Status sources by precedence: explicit (`fermactl status`); terminal signals (OSC 9, OSC 777, BEL →
  "waiting for input"); output heuristic (output in progress → "working", silence longer than a configurable threshold →
  "idle"). The heuristic does not override an explicit status until the next explicit status, until the process exits or
  until the agent that told it ends (killed, `/exit`; not Ctrl+Z): "working" and "waiting" then become "idle", and the
  shell's own commands show again. "Needs an answer" is the exception: no hook tells of the answer before the command it
  allowed has ended, so the keys that answer in this tab take it off (Enter, a digit, Shift+Tab, Esc), and the output
  speaks until the next hook. An answer with the mouse or from another device shows in the title: its sign stands while
  a request is on the agent's screen, also one of a subagent, and turns to work with the last answer (Claude Code: ✳ → ◐
  ◑; the signs are in FR-TAB-18). The click itself is no answer: it may have missed the choices. If the agent sets no
  title, the status stays after such an answer until the hook of the end of the calls it allowed, or of the turn. A
  question of N parts waits for N answers and one more for its Submit; Esc takes it off at once. Ctrl+C does not take
  off a request of Claude Code: in 2.1.355 one press only empties the field, and two at once end the turn, which the hook
  Interrupt tells; for other agents and programs it does. The own request of another agent is also over with its next
  "working" or "waiting for input": no hook of the end of its calls is expected. After text typed or pasted (for "no, and say
  why") a digit is part of the text, and Enter is the answer. A text pasted past "Allow …?" goes to the agent's prompt,
  and Enter sends it and answers nothing. `fermactl status` without `--hook` (a script) with any other status also ends
  what the tab itself asked: a script has no hook for the answer.
- **FR-AG-3 (M).** `fermactl hooks print` prints a Claude Code hook settings fragment: PermissionRequest →
  "needs an answer" (the hook only tells: the user answers as before), Notification →
  "waiting for input", but its reminder of a permission (`permission_prompt`) "needs an answer", leaving the text, and one that only tells of something (a sign-in that completed, a background session that finished) changes nothing, UserPromptSubmit → "working", Stop → "turn finished", SessionEnd → "idle"; PreToolUse, PermissionDenied, PostToolBatch and Interrupt → what the agent is doing (FR-AG-12). Interrupt (Esc, a "no" to a question) and StopFailure (an API error: a rate limit, the account, a model) also end the turn: "working" or "needs an answer" become "turn finished" — no Stop comes after them; after StopFailure with the error as the agent shows it ("API error: rate_limit" when it shows none), in the notification too. While its subagents work, the end of a turn leaves "working" (FR-AG-15). The number of the
  conversation comes with them (FR-AG-11).
  `fermactl hooks install` (S) adds the fragment to the chosen settings file after confirmation.
  - **Install** (`fermactl hooks install [--file FILE] [--yes] [--dry-run]`, `~/.claude/settings.json` by default): prints
    which hooks it adds and asks; without a terminal and without `--yes` it only prints and exits with code 1;
    `--dry-run` only prints; after "y" the file is read again (what the agent saved meanwhile stays). A hook already in
    its event is not added again — also with extra spaces or a full path to `fermactl`: a second run changes nothing. The user's
    own hooks, keys, their order and values stay as they were (strings and numbers byte for byte; the file's indent is
    two spaces, as Claude Code writes it). The file is replaced whole (a temporary file with the old one's permissions,
    then `rename`); a symbolic link is written where it points; a file with hard links is not written (in place it
    could be left half written), and the error offers `fermactl hooks print`. A file that is not JSON (by the grammar; a
    key twice in one object; a BOM), or whose `hooks` is not an object, is left as it is, and the error says so. No file
    — it is made.
  - **The command.** `[ -z "$FERMA_SOCKET" ] || exec fermactl status …`: the agent runs its hooks in every terminal, and
    only Ferma's tabs have `fermactl` in `PATH`; elsewhere the shell stops at the check (FR-AG-4). `exec`: the shell becomes
    `fermactl`, a process fewer a call. A hook installed before this (`fermactl status …` with no check, or the check
    without `exec`) gets them from Install where it is; one with a full path to `fermactl` is found everywhere and stays.
    Hooks Ferma installs no more (PostToolUse and PostToolUseFailure of 0.1.31) Install takes out, and says so.
  - **Uninstall** (`fermactl hooks uninstall`, the same options): removes only Ferma's hooks — the `fermactl status …`
    and `fermactl doing …` commands of the fragment; groups, events and `hooks` left empty go only when they emptied because of it.
  - **Palette** (FR-WIN-7): Install Agent Hooks… shows on a sheet of the window what it adds, and installs after
    Install; when all is there already it says so. The window parses no JSON: it asks `fermactl` (`--dry-run`, then
    `--yes`) off the main thread.
- **FR-AG-4 (M).** Without `FERMA_SOCKET` in the environment, `fermactl status` silently exits with code 0, and the
  installed hooks do not call it: in other terminals, where there is no `fermactl`, they print nothing and exit with
  code 0.
- **FR-AG-5 (M).** A macOS notification when a session moves to "needs an answer", "waiting for input", "turn finished" or "finished"
  while not visible to the user (the window is not in focus or the tab is not active). Clicking the notification opens
  the tab. From one session — no more often than once every 30 seconds (configurable); the question of an agent ("needs an answer")
  and the end of its last subagent (FR-AG-15) always.
- **FR-AG-6 (M).** The Dock icon badge — the number of sessions with the statuses "needs an answer" and "waiting for input".
- **FR-AG-7 (M).** Cmd+J jumps to the next session with status "needs an answer", with none of those "waiting for input", cyclically.
- **FR-AG-8 (S).** Deferred 2026-12-21 (roadmap, section 2); a draft follows. An agent in a git worktree of its own: the
  agents of one repository keep out of each other's way, each with its own branch and working copy. For any agent and any
  command (Claude Code has a `claude --worktree` of its own).
  - **The command.** `fermactl new --worktree BRANCH [--cwd DIR] [--name NAME] [-- COMMAND…]`. The repository is the one
    the folder is in (the current one by default); for a folder inside a worktree, its main repository. A new worktree goes
    beside it, in `<repository>.worktrees/<branch>` (`/` in the name of the branch becomes `-`). The tab is named after
    the branch unless `--name`.
  - **The branch.** Its worktree is there already: the tab opens in it. There is such a branch: it is taken as it is; only
    on the server: it is made from that one and tracks it, as `git worktree add` does; nowhere: it is made from the HEAD of
    the folder the command was called from. A folder outside a repository, a place taken by another branch (`feat/x` and
    `feat-x`), or git unable to (the branch is open elsewhere): no tab opens and nothing is made; the error says why, in
    git's words when git refused.
  - **What is in it.** Only what is in git: no uncommitted changes, no `.env`, no dependencies, no build. Ferma does not
    copy them.
  - **Closing.** A tab opened with `--worktree` asks when it closes (Cmd+W, its ×, Close in its menu), always, without work
    too. Before the question `fermad` learns from git what would be lost, off its loop and in 2 s at most.
    - Only files git ignores would be lost: the question has "Remove the worktree <branch>" ticked, and names those files
      (`.env`, `target/`, …).
    - Otherwise there is no checkbox, and the question says why the worktree stays: changes not in a commit or new files;
      commits on no branch; another tab at work in it; git does not take it away (submodules, `git worktree lock`) or did
      not answer.
    - The checkbox is for Close, not for Keep in Background. The worktree goes once the session has ended, without
      `--force`; the branch always stays. The last tab closes Ferma as usual, and `fermad` leaves when it has finished. If it
      cannot be taken away, the window says what is left on the disk.
    - `fermactl kill`, the end of the program, `exit` in a shell, Close Other Tabs, closing the window and quitting leave
      the worktree alone; `new --worktree` of the same branch opens a tab that asks again when it closes.
  - `fermactl list --json`: `worktree`, its folder. The tab remembers it through an update of Ferma (FR-SES-10), Restart Tab
    Command and Reopen Closed Tab; a pinned tab after a restart of the Mac does not, and the worktree stays.
- **FR-AG-9 (S).** The Dock menu lists the sessions that need an answer, wait for input and work, of every window, shown or hidden; a
  click shows the session. With `menu_bar_icon = true` the same list is in the menu bar, under an item with their
  number and a dot when one waits; the item is there only while something works or waits.
- **FR-AG-10 (S).** A tab without notifications: Mute Tab in the palette (FR-WIN-7) — Unmute Tab brings them back. Such
  a tab posts no macOS notifications, plays no bell sound (the flash stays), and is not counted in the Dock badge or the
  menu bar; 🔕 stands before its title in the tab bar. Its status, Cmd+J and the Dock menu are as for the others.
  `fermad` keeps the flag (the same in every window, it stays when the tab moves and through an update of Ferma).
  Ferma's notifications follow the macOS Focus mode by themselves.
- **FR-AG-11 (S).** Continuing a conversation (docs/design/agent-resume.md). A tab remembers the number of the conversation
  with Claude Code that was cut short in it: the hooks name it (FR-AG-3). Ended by the user (`/exit`, `/clear`), it is
  forgotten.
  - A pinned tab that comes back (FR-SES-12) with a shell types `claude --resume <number>` onto its line without Enter; one
    with the command `claude` of its own runs it on Enter, with the flags it had and without the first prompt. Nothing
    starts by itself.
  - Continue Conversation in the menu of a tab (FR-TAB-16) and in the palette (FR-WIN-7), while no agent runs in it.
  - The number is a UUID and nothing else, from the same user only, through the socket of `fermad`. One tab remembers a
    conversation.
  - An agent started inside an agent changes neither the conversation of the tab nor its status. While the agent of a tab
    lives (tmux, screen, Ctrl+Z) its conversation is not offered; one that outlived Ferma does not touch another tab.
- **FR-AG-12 (S).** What the agent is doing. While Claude Code works in a tab, a line under its title tells its latest
  action: a Bash command (its first line), "Editing term.rs", "Writing term.rs", "Reading term.rs", "Searching "two"",
  "Finding *.rs", "Fetching docs.rs", "Searching the web: <query>", "Agent: <description>", "Skill: <name>", "<server>: <tool>"
  for MCP, otherwise the name of the tool; a
  subagent's action with its type in front ("Explore: ls -1"). Bookkeeping calls (TodoWrite, the Task… ones, ToolSearch, a
  subagent handing its answer back, a question, a plan) leave the line as it is. The line is at most 80 characters; invisible characters and
  those that change the direction of text become "�", as in "asking".
  - The source is the hooks PreToolUse, PermissionDenied (auto mode denied the call), PostToolBatch (a batch of calls has
    ended: after an error, a "yes" to a question, a rule's or a hook's denial too) and Interrupt (Esc, a "no" to a
    question) (FR-AG-3): every end of a call comes by one of them, and the agent starts a process a hook — PostToolUse and
    PostToolUseFailure would tell the end once more (`scripts/bench-agents`: 17–19 ms of CPU a second an agent with
    them). `fermactl doing` still takes them, as 0.1.31 installed them. A batch longer than `fermactl` reads whole (8 MiB:
    pictures in base64 in the answers of its calls) is read to its end a piece at a time for the numbers of its calls.
    Calls run in parallel end together, with their batch: the line names the call that started last, and its time is the
    batch's. All but Interrupt
    run in the background (`async`): the agent does not wait for them. The start and the end of a call are tied by its
    number (`tool_use_id`): a late end does not dim the next call, a late start does not bring back one that has ended — after
    the end of the turn too. After the agent's session ended (SessionEnd) no new start is taken. The line does not change the
    status: a late hook does not take "asking" away (Interrupt and StopFailure do, as the end of the turn: FR-AG-3). A subagent is a call with the number of an agent (`agent_id`); a
    session started with `--agent` is no subagent.
  - An action that runs over a minute shows its time too ("cargo test · 2m"); a call that waited for an answer to a
    permission counts from the answer; when it ends, the time goes and the line stays
    until the next action. The line goes when the turn ends or is interrupted (Stop, Interrupt; while its subagents work,
    the line is of them: FR-AG-15), with a new prompt, with
    "waiting" and "idle", when the agent leaves the foreground, and with the end of the session. While the agent asks, what
    it asks is in its place.
  - Where it shows: under the title of the tab, of a tab in the back too (not of a pinned one: it has too little room); in
    the palette and the menus of sessions before the folder, in the list of tabs, like the agent's question; in `fermactl list --json` as the
    fields `doing` and `doing_ms` (how long it has run, `null` once it has ended).
  - Not a frame of the terminal: only the picture of the tab changes, and only when the line does; the window hears of the
    line at most 10 times a second a tab, and the last word always comes; the time changes once a minute and only on a tab
    that is shown, a window off the screen draws nothing. `fermactl doing --hook` stays within NFR-PERF-11.
  - Hooks installed before give no line until Install Agent Hooks… runs again: it adds the new ones. It adds them only when
    the user's Claude Code is 2.1.335 or later (the Interrupt event came with it): an older one shows a dialog about the
    unknown event at each start, and one older than 2.1.101 ignores the whole settings file. The version is the first
    line of `claude --version` within 5 s, of the one found in `PATH` or where its installers put it, npm under nvm, volta
    or bun too (Ferma's window has a short `PATH`). An older version gets only the hooks of the statuses, and those of the
    line it has are taken out; Install says to update Claude Code and run it again. A version that cannot be read neither
    adds nor takes them out; no Claude Code found — Install suggests `fermactl hooks install` in a tab of Ferma.
    `fermactl hooks print` says the version on stderr: its fragment is pasted by hand.

- **FR-AG-13 (S).** What the agent tells of itself: its model, how full its context is, and the limits of the account it
  runs on (five hours and the week, or the week alone: as the plan has them). Only for a tab where Ferma knows an agent
  (FR-TAB-18), each agent by its own source; Claude Code first.
  - **Claude Code** gives it to its status line command (`statusLine`), after each of its messages. Install Agent Hooks…
    sets one that starts no program: `sh` takes the JSON with its own `read` and writes it to a file of the tab beside the
    socket of `fermad`, and exits. Outside Ferma it does nothing. A status line of the user's own stays as it is, and
    Install says that these data need it gone; Uninstall takes out only Ferma's.
  - **Asynchronous, and nothing at rest.** Neither the agent nor `fermad` nor the window waits for it. `fermad` reads the
    file off its loop, only for a tab with an agent: a second after a hook of that tab (the agent runs its status line
    after the hook), and while the tab prints, at most once in 10 s; a tab at rest reads nothing. A file over 64 KB, not
    a plain file of the user, of another run of Ferma, or of another conversation than the tab's is not read. What a
    conversation told goes when it ends (`/clear`) or another agent takes the tab, and comes back with a prompt in the
    same one (`--resume`, `/resume`, `fg`); a hook of it late after its end does not bring it back. A window that opens
    later gets the limits at once. The limits stand in the files of all tabs: those of the file written last count, if its agent has had an answer of the API since the time before (`cost.total_api_duration_ms`): without one, when its mode changes, it repeats the old ones. Before its own first answer Claude Code knows no limits, and nothing else tells fresh ones: when nobody has told them for 15 minutes, they are shown with the time they were told and in no colour of alarm (the account may have been used elsewhere, or its limit reset early). They stay over
    an update of Ferma (FR-SES-10); the model and the context come again with the next hook. `fermad` takes away the files of runs whose `fermad` has gone when it starts.
    `fermactl stats`: `agents.files_read`.
  - **Where it shows.** The tab: the share of context from 70% on, in place of its number (from 90% red). The tab bar:
    one mark of the account's limit at its right end, from 50% on (70% yellow, 90% red, with the time it resets, or the day when that is not today: "7d 92% · 27 Dec"; an old figure: "7d 91% as of 15:02"). The
    session line of the tab in front: model, effort, context, limits ("7d 92% until 27 Dec 15:00"). The list of tabs (Cmd+P): model and context of each
    agent, the limits below; a click on the mark of the limit opens it too. `fermactl list --json`: `model`, `context`; `fermactl stats`: the limits.
  - **Cost:** the status line adds one `sh` an agent's message (0.6–0.75 a second in a busy turn), nothing else
    (`scripts/bench-agents`).
- **FR-AG-14 (S).** An answer to an agent from the macOS notification (FR-AG-5), without opening Ferma. For a tab with a known
  agent in front (FR-TAB-18) that told its status itself (FR-AG-3).
  - **Turn finished, waiting for input, or answered while its subagents work (FR-AG-15):** Reply with a field for the text. The text goes to the agent as a paste and Enter:
    a new line in it sends nothing by itself, a text that begins with `!` runs no command.
  - **Asks for a permission ("Allow …"):** Decline, which is Esc. There is no Allow: the command is not shown in the
    notification (FR-AG-1). The agent shows the requests of its subagents one at a time, and Esc goes to the first, so the
    notifications of the next request and of the end of the turn come once the earlier one is answered (FR-AG-1). A request
    is answered when the agent says that the calls of who asked have ended, or by a key that can only be its answer; after
    a click it may be. A reminder (`permission_prompt`) does not say whose request it is: Open Tab alone.
  - **A question with choices, a plan, a form of an MCP server:** answered in the tab only. Open Tab is always there and does what a click does.
  - **A notification answers only what it is about.** The agent worked again, asked anew, something was typed in the tab, or
    this notification was answered already: it only opens the tab. A reminder of the agent and scrolling do not make it old.
    `fermad` checks at the moment of the answer. After an update of Ferma earlier notifications only open the tab.
  - **A reply does not go** when the agent's prompt holds a draft that was not sent (Claude Code 2.1.355 joins the two into
    one message), or when the agent is no longer in front: the shell would run the text as a command. What was typed is a
    draft until the agent tells that it took the message (its hook UserPromptSubmit), also when Ctrl+C or Esc may have
    brought the message back; so is, in doubt, what was typed before an update from 0.1.35 or older. Nor does it go while
    the form of a server is open: a subagent may open one after the turn has ended, and the text would go into its field.
    Claude Code tells of a form after 6 seconds without a key; until then it is not known.
  - Not covered: an agent that hangs and reads nothing. A reply waits in its terminal, as typed keys do, and the shell gets
    it if the agent is killed.
  - A reply that was not sent is not lost: the tab opens, with "Your reply was not sent" at the bottom of the window, the
    reason and a Copy Reply button.
  - An answer counts as a look at the tab: what comes of it is notified at once, without the 30 seconds of FR-AG-5.
  - An agent is not answered from a locked Mac. macOS 27 shows no buttons on the lock screen: log in first, then answer
    (checked by hand with 0.1.36). Reply and Decline are marked as needing the password or Touch ID all the same, for a
    macOS that shows them there.
- **FR-AG-15 (S).** The agent has answered, and its subagents still work. Claude Code starts them in the background, ends
  its turn and waits at its prompt; they may go on for an hour. The tab says "working" until the last of them is done: ✓
  means that everything is.
  - **The second line** is "2 agents", and with one left, its description ("Fix the tests"); the time is shown as for an
    action (FR-AG-12), from the first of the turns that left somebody at work. The calls of the subagents do not change
    it. While the agent works on a message of yours, the line is of what it does itself; with the end of the turn it is of
    them again.
  - **There are two notifications.** "finished its turn, 2 agents still working": the agent has answered, the turn was of a
    message of yours. "all its agents have finished": a turn ended that leaves nobody at work, and it comes even when the
    last one was less than 30 seconds ago (FR-AG-5). The report of a subagent begins a turn by itself, and while others
    work there is no notification of it. A turn that ended with an error of the API tells the error.
  - **A reply** to the first one goes while they work (FR-AG-14): the agent waits at its prompt, and a message in the
    middle of a report it takes and answers after it. The reports of others do not make the notification old. A message
    that waited for the end of another turn has an end of its own, and a notification of it too.
  - **A request of a subagent** is "needs an answer", as ever (FR-AG-1); once it is answered, the tab tells of those at
    work again. When the agent answered with the request on the screen, the notification of that comes once the request is
    answered.
  - **What counts**: subagents and workflows, which end by themselves and report. A command in the background (a
    development server may live for days), a monitor, a teammate and a cloud session do not hold the tab.
  - **The source** is the hook Stop, which names all that work (`background_tasks`); who has reported, UserPromptSubmit
    tells. No new hooks are needed. Esc, an error of the API, `/clear` and `/resume` do not stop the subagents, and
    their hooks do not name them: those already known stay. The ones started in the very turn that was interrupted show with the next
    report. With the end of the agent (`/exit`, killed) they are gone. An update of Ferma keeps them.
  - Other agents do not tell of their subagents: the tab shows the end of the turn, as before.
- **FR-AG-16 (S).** A message sent while Claude Code works. When the agent takes it up after the end of the turn (or right
  after Esc), the tab says "working" all the while; ✓ and the notification come once, at the end of the last turn. When it
  took the message into the turn that runs, the end of that turn is the end.
  - No hook tells of such a next turn, the title does: after a real end "✳" stands 20–40 ms after the hook Stop, and with a
    next turn the sign of work goes on turning (2.1.355). So the end of a turn in which a message came waits for the title.
    A "✳" later than half a second and after a sign of work is for a request of the next turn, not the end.
  - With no sign of work in the title (tmux, titles turned off) the end of the turn shows at once, as before. If the title
    never stands, the agent's reminder of itself puts the status right ("waiting for input").
  - While subagents work, the tab says "working" anyway (FR-AG-15), and the sign in the title turns because of them: there is
    a notification of the end of each of the two turns, within the limit of FR-AG-5.
- **FR-AG-17 (S).** A command of your own when an agent waits and you do not answer: how one hears of it away from the Mac (a
  message to the phone). `notifications.command` in the settings file is a program with its arguments, empty for nothing;
  `notifications.command_after` is how many seconds later, 60 (ADR-0024). `notifications.command_after_question` is the same for "needs
  an answer" and "waiting for input", where the agent stands until it is answered; 0, the default: as `command_after`. Claude Code
  in auto mode denies some requests by itself after about two minutes.
  - **When.** The tab has stood at "needs an answer", "waiting for input" or "turn done" for that long without a break, and you
    have not seen it. Seen is a tab you switched to, or whose window came to the front with it, for a second at least (a click on a
    macOS notification does it), and one you looked through: scrolling (also to a command or a match), a search, copying, Cmd+K. Of
    this wait the command is told no more, however long you read. Typing and a paste begin the count anew: a draft may be left there.
    A tab that was on the screen all the while is not taken as seen: people walk away from a Mac with it there.
    `notifications.enabled` does not matter; a tab with Mute Tab
    (FR-AG-10) keeps quiet.
  - **Once a wait.** A reminder of the same turn or request makes no second time, and the end of a turn stays one, with its text and
    its time, though the status is "waiting for input" by then. The next request (FR-AG-1) is a new wait, and so
    are the end of the next turn, a subagent that needs input, a new "waiting for input" of a script, and OSC 9 with another text
    from an agent that tells of itself in no other way (Codex goes on with a message queued in it). An old
    Claude Code does not say that it reminds (`notification_type`), and a turn is told twice. While subagents work
    (FR-AG-15) the tab does not wait for you.
  - **An agent only.** A known agent in front (FR-TAB-18) or a status told explicitly (FR-AG-2): the BEL of a plain shell calls
    nobody. Nor does an agent that ended before the time came.
  - **What the command gets.** A line of JSON on stdin: `status`, `text` — the words of the macOS notification, `title` — the name
    of the tab, `cwd`, `agent`, `session`, `run` and `wait`, the number of the wait (FR-AG-14), 0 when it cannot be answered. The
    command of the agent and its question are not in `text`, as in the notification (FR-AG-1). Nor, unlike there, are the question
    in the form of a server and the text of a signal of the terminal (OSC 9): Codex writes the command there. `title` is a name
    of yours or the title the agent in front set itself; otherwise the folder (`~` for the home folder) and the agent. No other
    title is used, of a shell or of `ssh`: it may have the name of the user or the line that was typed. Nor is one that came as
    the agent started, when it is not known who wrote it.
  - **What runs in the background.** `background` in the line: how many tasks (commands, monitors) the agent left running when its turn
    ended; they do not hold the tab (FR-AG-15), but the agent goes on by itself when one ends. Of the hook Stop; 0 when it does not tell,
    and in the middle of a turn.
  - **Whether it is time to go back.** `context`: how full the context of the agent is, in percent, or null; `limits`: how much of the
    limits of the account is used and when each resets (FR-AG-13), without those that have reset; `working` and `waiting`: how many other
    tabs with agents work and wait for you, the waiting without those with Mute Tab. `event` is `wait`: the other lines are FR-AG-19.
  - **Which Ferma calls.** `notifications.prefix` in the settings file, up to 24 characters in one line, empty by default, goes into the
    line as `prefix`: with Ferma on several Macs the message tells which. The name of the computer is not used by itself: it may have
    the name of the user. A change applies to the next message.
  - **How it runs.** Without a shell; `~/` at the start of the path is the home folder; `FERMA_SOCKET` of this `fermad` is in the
    environment. One that does not start, or ends with an error, is a line in the log of `fermad`, and the tabs do not feel it. At
    most 16 at a time.
  - An update of Ferma (FR-SES-10) keeps the count, and does not repeat what was told.
- **FR-AG-18 (S).** `ferma-telegram`, a program for FR-AG-17: writes of an agent that waits to Telegram, through a bot of the
  user's. It is not in `Ferma.app` and is installed on its own (docs/telegram.md).
  - `ferma-telegram setup` reads the bot's token from stdin, gives a link with a code for one use, and remembers the chat the code
    came from: a stranger who wrote to the bot first does not become it. `ferma-telegram test` sends a message to try it.
  - Without arguments: a message made of the line of FR-AG-17. The first line, in bold: a sign of the kind (❓ asks, 💬 waits for input,
    ✅ has finished, ⚠️ an error broke the turn off), `prefix` and the name of the tab ("✅ Home · Notes"); then `text`; "⏳ 1 background
    task still running" when there are any; the context and the limits from 70% on ("Context 91% · week 74%, resets 27 Dec 15:00", a
    reset of today by its time alone); the others: "2 working, 1 more waiting" or "😴 No agent is working, 1 more waiting"; last, in
    italics, the folder and the agent, without what the name of the tab tells already. Nothing else of the line goes out.
  - The lines of FR-AG-19 are messages with 😴 (all have stopped), 📊 (a limit, with the line about the others) and 🔄 (it has reset).
  - ❓ and 💬 come with a sound, the others without: only a question cannot wait.
  - The token is in a file with mode 0600, and gets into neither the arguments of programs nor a log.
  - No network: a few tries within a minute, then a line in the log; a message that was lost is not told of again. When
    Telegram asks to wait, it waits for as long as it says, but not over 5 minutes.
- **FR-AG-19 (S).** The command of FR-AG-17 is told of all agents of this Mac too, by a line with another `event`, and only when
  nobody touched any tab for `notifications.command_after`: at the Mac one sees it. `title` and `text` are ready words in every one;
  `limits`, `working`, `waiting` and `prefix` as in FR-AG-17.
  - **`all-stopped`**: the last agent that worked, by its own word (FR-AG-2) and not by its output alone, has stopped, and some
    wait for you. Told by a line of its own only when no line of a wait told it (`working` 0) since or is still to, and you have
    come to no tab: the last one was in a tab with Mute Tab, or ended by itself. `background`: what they left running, all together.
  - **`limit`**: 90% of a limit of the account is used (`limit`: `five_hour` or `seven_day`). Once until that one resets; not of
    the one that stopped an agent, as the end of its turn told that, though the agent may be gone since.
  - **`limit-reset`**: the limit that broke off the turn of an agent has reset, and the agent still stands. It is an end of a turn by
    an error that speaks of a limit, with 95% or more of one used. The agent does not say which: of two it is the one more used by
    what was known when it stopped, of equal the one that resets later. It stands at that one until the same limit is used up anew
    before you were told, or another is used up whole (100%): then at this one, and nothing is told while it holds. `stopped`: how
    many stood at it; tabs with Mute Tab do not count. The Mac slept through the reset: when `fermad` first wakes after it.
  - An update of Ferma (FR-SES-10) repeats nothing that was told and keeps what waits to be.

### 5.7 fermactl command line

- **FR-CLI-1 (M).** `fermactl list`: id, name, folder, status, command; as a table or `--json`. Without `fermad` the list is
  empty; a `fermad` that answers with an error (another version) is an error, not an empty list.
- **FR-CLI-2 (M).** `fermactl new [--cwd DIR] [--name NAME] [-- COMMAND…]` — a new session in a tab if the window
  is open, otherwise in the background. While `fermad` stops, the command waits and starts the session in the next one.
  `fermactl shutdown` comes back when `fermad` has left.
- **FR-CLI-3 (M).** `fermactl status STATE [--message TEXT] [--session ID]`; for the agent's hooks also `fermactl doing --hook` (FR-AG-12).
- **FR-CLI-4 (M).** `fermactl kill ID`, `rename ID NAME`, `focus ID`, `pin ID`, `unpin ID` (FR-TAB-15).
- **FR-CLI-5 (M).** `fermactl stats`: memory by tier and session, throughput, frame count,
  wakeups. Needed to verify non-functional requirements.
- **FR-CLI-6 (M).** `fermactl attach ID` — text view of a session in the current terminal; needed for debugging
  and tests before the window exists.
- **FR-CLI-7 (S).** `fermactl send ID TEXT` — send input to a session.

### 5.8 Settings

- **FR-CFG-1 (M).** File `~/.config/ferma/config.toml`. Without the file, default values apply. An invalid
  key: a warning in the window and the default value; when the file is read again, the value in force stays.
- **FR-CFG-2 (M).** Configurable: font and size, theme (a gallery of built-in themes, Classic with the colours of
  xterm among them, and your own from `.itermcolors` files and Alacritty themes; 16-color palette, text, background,
  cursor and selection colors over the theme; text of a built-in theme on its background at WCAG AA contrast or more), default command, folder of new tabs and windows (FR-TAB-14), Option as Meta, history budgets,
  termination timeouts, notifications.
- **FR-CFG-3 (S).** Applying changes without a restart.
- **FR-CFG-4 (S).** The theme follows the system appearance.
- **FR-CFG-5 (C).** Custom key bindings.
- **FR-CFG-6 (S).** Settings window: Ferma → Settings… (Cmd+,). Every setting of FR-CFG-2, grouped in panes;
  a change is written to the settings file in place (comments, order and unknown keys stay) and applies
  without a restart (FR-CFG-3). Esc closes the window, as Cmd+W does, unless something in it waits for Esc: a list,
  a sheet or the shortcut field.

### 5.9 Updates

- **FR-UPD-1 (S).** Ferma looks for a newer release itself: 10 s after the start and, when it comes to the front, once
  an hour. The check is one request to GitHub made by a program of its own (`ferma-update`) at background priority; the
  window does not wait for it. A newer release is offered at the bottom of every window (not as a notification of
  macOS): Update or Skip This Version. Nothing is installed without Update. Skip This Version says nothing more of that
  version; a later one is offered again. Update downloads the release, checks its checksum, its signature (the same
  developer, notarized), its bundle and its version, and once Ferma has quit puts it in place of the app and starts it;
  the sessions go on (FR-SES-10). A failed install says why and offers the release page; a replacement that failed
  after Ferma quit is told at its next start. `updates.check = false` in the settings file (no box in Settings; on by
  default) turns the check off; a build without a Developer ID checks nothing.
- **FR-UPD-2 (S).** Ferma → Check for Updates…, under About Ferma, and the same command in the palette (FR-WIN-7):
  looks for a newer release now and tells the outcome, whatever it is, where FR-UPD-1 tells its offer. "Checking for
  updates…" stays until the answer. A newer release is offered, one skipped before too; with the latest one running the
  message says so and goes by itself; a check that failed says why and offers the release page; a build without a
  Developer ID says the releases do not update it. The answer goes in front of any other message but a lost connection,
  and what it covers comes back after it; with every window hidden or in the Dock one comes back to show it, and one
  behind Settings comes in front. An offer asked for stays until it is answered; Ferma's own checks take it down only
  when the release was taken back. `updates.check = false` does not stop it: that is about the checks Ferma makes by
  itself. Asked while a check runs, it tells that one's outcome; asked during an install, it shows the install again.
- **FR-UPD-3 (S).** What's New in the offer to update (docs/design/whats-new.md): a window for text (FR-WIN-10) with the changes
  of every version after the installed one up to the one offered, from the CHANGELOG of the new version, in Russian on a Mac
  in Russian, without the numbers of requirements. It opens at once with "Loading…"; Update in it does what it does in the
  offer; a link leads to the comparison of the versions on GitHub. Not downloaded, it says why and offers Try Again. It never
  opens by itself and downloads nothing beforehand; pressed again, the open window comes to the front; it closes when Ferma
  quits.

## 6. Non-functional requirements

The numeric targets are preliminary: at stage 0 they are refined by measurements of Alacritty, Ghostty and iTerm2 on the same
machine. Measurement methods — docs/testing.md. Reference machine — Apple Silicon M1 or newer, macOS 14+.

### 6.1 Memory

| ID | Requirement | Target |
|---|---|---|
| NFR-MEM-1 | `fermad` with one session, shell waiting for input | footprint ≤ 8 MB |
| NFR-MEM-2 | Hot tier of a session | ≤ rows × columns × 8 B + 64 KiB |
| NFR-MEM-3 | Warm and cold tiers | budget overrun of no more than one block |
| NFR-MEM-4 | A stream of 1 GB of output in one session | peak `fermad` footprint ≤ initial + session budgets + 8 MB |
| NFR-MEM-5 | Client: 120×40-cell window on Retina, one tab | footprint ≤ 40 MB, including framebuffers |
| NFR-MEM-6 | Client: each additional tab | ≤ 16 KiB (the client does not keep the screens of background tabs) |
| NFR-MEM-7 | Hot path of parsing, grid and frame | zero memory allocations after warm-up |
| NFR-MEM-8 | 24 hours of continuous output | footprint growth after reaching a plateau ≤ 1 MB |
| NFR-MEM-9 | Memory pressure in the system | the warm tier is flushed to disk, footprint drops |
| NFR-MEM-10 | A pinned tab asleep (FR-SES-12) | 0 processes, ≤ 2 KiB in `fermad`, ≤ 16 KiB in the window |
| NFR-MEM-11 | The quick terminal in `ferma` (FR-WIN-11) | on, not called and without tabs: no difference from off; hidden: no more than a second ordinary window at rest, side by side in the same measurement |

### 6.2 Speed

| ID | Requirement | Target |
|---|---|---|
| NFR-PERF-1 | Core (parsing + grid, no rendering), ASCII text | ≥ 1 GB/s |
| NFR-PERF-2 | End-to-end throughput (vtebench) | no worse than Alacritty and Ghostty |
| NFR-PERF-3 | From key event to submitting the frame to the screen, inside Ferma | p99 ≤ 4 ms |
| NFR-PERF-4 | From keypress to image (keylat) | no worse than Alacritty |
| NFR-PERF-5 | During a 1 GB stream | input latency p99 ≤ 16 ms; tab switch ≤ 1 frame; after Ctrl+C the screen settles ≤ 100 ms |
| NFR-PERF-6 | Fairness between sessions | a stream in one session slows down the output and input of another by no more than 10% |
| NFR-PERF-7 | Full-redraw frame, full-screen window on 5K | ≤ 2 ms of CPU; no more frames than the display refresh rate; no changes — zero frames |
| NFR-PERF-8 | Startup and response | from the start of the process to the first frame ≤ 150 ms with `fermad` running, and the window on the screen no later than an empty AppKit window; without `fermad` at most 20 ms more; a new tab and a new window ≤ 50 ms to their frame; the settings window ≤ 100 ms |
| NFR-PERF-9 | Tab switch | new screen no later than the next frame |
| NFR-PERF-10 | History scrolling | 60 frames/s over the warm tier; first load of a block from disk ≤ 20 ms |
| NFR-PERF-11 | `fermactl status` | ≤ 5 ms from start to exit |
| NFR-PERF-12 | Start with 20 pinned tabs | the first frame at most 5 ms later than without them (NFR-PERF-8) |
| NFR-PERF-13 | Opening a tab that sleeps | its history on the screen ≤ 30 ms after the press, without waiting for the shell |
| NFR-PERF-14 | Saving a pinned tab | the loop of `fermad` busy ≤ 4 ms; the disk only on the history thread |
| NFR-PERF-15 | 1 GB of output in a pinned tab | speed within 5% of an ordinary one, not one row lost beyond the budget |
| NFR-PERF-16 | Cmd+Q with 20 pinned tabs | everything on disk ≤ 0.5 s |
| NFR-PERF-17 | From the press to the quick terminal on the screen with a fresh frame, the first time too (FR-WIN-11) | ≤ 100 ms with `fermad` running; the window has the keyboard in ≤ 20 ms, and so does the program before when it hides |

### 6.3 Idle and energy

| ID | Requirement | Target |
|---|---|---|
| NFR-IDLE-1 | 10 sessions without output, window open | 0 wakeups/s for `fermad` and `ferma`, CPU 0.0% |
| NFR-IDLE-2 | Cursor blinking enabled, window in focus | ≤ 2 wakeups/s, the frame redraws only the cursor |
| NFR-IDLE-3 | Window minimized, occluded or closed; output that changes nothing on the screen | zero frames |
| NFR-IDLE-4 | Background tabs | not drawn; changes to their screens are not sent to the client |
| NFR-IDLE-5 | Pinned tabs at rest | 0 wakeups and 0 writes to disk |
| NFR-IDLE-6 | The quick terminal is hidden with 5 tabs that print (FR-WIN-11) | 0 frames; without output 0 wakeups/s for `ferma` and `fermad` |

### 6.4 Reliability

| ID | Requirement | Target |
|---|---|---|
| NFR-REL-1 | Client crash | sessions unaffected; reconnecting restores the tabs |
| NFR-REL-2 | Panic while processing one session | that session's screen is reset, its process keeps running, other sessions unaffected |
| NFR-REL-3 | Fuzzing of the parser and the core | 24 hours without panics before each release |
| NFR-REL-4 | 1000 cycles of creating and closing a session | descriptors, processes and footprint return to the initial values |
| NFR-REL-5 | Disk full or write error | history stays in memory within the budget, a message in the window with the reason and "Try the disk again" (and Storage settings for a full disk), the session keeps working |
| NFR-REL-6 | A history block or file is corrupted or deleted externally | in its place a mark "part of the history is unavailable", the rest of the history is readable, the session keeps working |
| NFR-REL-7 | Incompatible protocol version | a clear message in the client, sessions are not interrupted |
| NFR-REL-8 | `kill -9` of any process of Ferma or a power cut, with pinned tabs | the tab comes back in a state not older than 60 s |

### 6.5 Compatibility

| ID | Requirement | Target |
|---|---|---|
| NFR-COMPAT-1 | Claude Code | AT-1 and AT-2 without artifacts: no flicker, misaligned borders, lost keys |
| NFR-COMPAT-2 | vim, nvim, htop, less, tmux, fzf, mc, git (log -p, add -p) | correct appearance, including after resizing |
| NFR-COMPAT-3 | vttest | sections 1, 2, 3, 6, 8 with no discrepancies from xterm |
| NFR-COMPAT-4 | esctest | the selected set passes automatically, without regressions |

### 6.6 Security and privacy

| ID | Requirement |
|---|---|
| NFR-SEC-1 | `fermad` socket: directory 0700, socket 0600, peer UID check (`getpeereid`) |
| NFR-SEC-2 | History files: directory 0700, files 0600, deleted together with the session; those of a pinned tab with the tab or by Cmd+K (FR-HIS-9), never in Time Machine |
| NFR-SEC-3 | OSC 52: reading the clipboard is forbidden; writing is allowed, no more than 1 MB (in the first version about 48 KB), and is told every time: a copy within 2 s of the user's key, click or paste in that tab (not the wheel) with a word in the session line for 1.5 s; any other with a card that names the program and the tab and goes by itself 6 s after it is in front of a window that can be seen — a card waiting behind another, or in a hidden window, stays, with no timer meanwhile (copies in a row make one card; the program's and the tab's names lose control and direction marks). `clipboard_notice`: a card every time, or nothing |
| NFR-SEC-4 | Terminal responses do not return output-controlled data to the PTY (the window title is not reported: CSI 21 t is not supported) |
| NFR-SEC-5 | The only network requests of Ferma are the release check (FR-UPD-1, and FR-UPD-2 when asked for), the CHANGELOG of the new version with the What's New button (FR-UPD-3) and the download the user asked for with Update; no telemetry; `updates.check = false` leaves only the check asked for |

### 6.7 Platform and distribution

| ID | Requirement |
|---|---|
| NFR-PLAT-1 | macOS 14 and newer, Apple Silicon (arm64) only. Intel is not supported |
| NFR-PLAT-2 | Distribution — a signed Ferma.app bundle with `ferma`, `fermad`, `fermactl` and `ferma-update`; `fermactl` is installed into PATH as a link |
| NFR-PLAT-3 | Total size of executables ≤ 15 MB |
| NFR-PLAT-4 | Platform code (PTY, event waiting, rendering, notifications) is hidden behind traits so that Linux can be added |

### 6.8 Maintainability

| ID | Requirement |
|---|---|
| NFR-MAINT-1 | Rust stable, edition 2024, MSRV pinned in `Cargo.toml` |
| NFR-MAINT-2 | `clippy` without warnings, `rustfmt` |
| NFR-MAINT-3 | `unsafe` only in `ferma-pty`, `ferma-render` and the platform layer, each block with a `SAFETY:` comment |
| NFR-MAINT-4 | `ferma-core` without I/O and platform dependencies, covered by screen snapshot tests |
| NFR-MAINT-5 | A regression of `criterion` measurements by more than 5% is a check failure |
| NFR-MAINT-6 | Each new dependency is justified: size, memory allocations, maintenance. I/O on `mio` and threads, without an async runtime |

## 7. Acceptance scenarios

The first version is accepted when all scenarios pass. Each scenario ends with a window snapshot or
measurement output.

- **AT-1. Agents in tabs.** Three tabs with `claude` in different folders, hooks installed. One session
  asks for confirmation while the window is not in focus: the tab shows the "waiting for input" icon, a notification arrives,
  the Dock badge equals 1, Cmd+J switches to that tab.
- **AT-2. Input in Claude Code.** Shift+Enter inserts a line break. Ctrl+V pastes an image. Dragging
  a file inserts its path. A paste of 1 MB of text arrives in full, the interface stays responsive.
- **AT-3. Stream.** `cat` of a 1 GB file: NFR-MEM-4 and NFR-PERF-5 are met; after it ends, one can scroll back to
  the start of the output (cold tier).
- **AT-4. Closing the window.** In a tab a command writes a line once per second. The window is closed the normal way,
  another time the client is killed with `kill -9`. After reopening, the tabs, their order and the active tab
  are the same, the output produced in the meantime is in the history.
- **AT-5. TUI.** vim, htop, less, tmux look correct, including after resizing the window.
  The alternate screen does not end up in history.
- **AT-6. A day.** 10 tabs, in each a script prints 100 colored lines of varying length per second, for 24 hours:
  NFR-MEM-8 is met, no errors.
- **AT-7. Idle.** 10 tabs with shells without output, 10 minutes: NFR-IDLE-1 is met.
- **AT-8. Leaks.** 1000 cycles of `fermactl new` / `fermactl kill`: NFR-REL-4 is met.
- **AT-9. Many tabs.** 50 tabs: the bar scrolls, the active tab is visible, reordering and Cmd+1…9
  work, NFR-MEM-6 is met.
- **AT-10. Compatibility.** NFR-COMPAT-3 and NFR-COMPAT-4 are met.
- **AT-11. Pinned tabs.** Pinned: a shell with 5000 lines of coloured output, `claude` as a command of its own and a tab with
  1 GB of `cat`. After Cmd+Q, after `kill -9` of `fermad` and after a restart of the Mac the order, names, folders and
  screens are as before, scrolling reaches the start within the budget, Cmd+F finds what is old; NFR-PERF-12…16, NFR-MEM-10,
  NFR-IDLE-5 and NFR-REL-8 are met.
- **AT-12. Continuing a conversation.** Three pinned tabs: `claude` typed into a shell; `claude "the first prompt" --add-dir
  ~/lib` as a command of its own; a `claude` left with `/exit`. The first two have had a turn at least. After a restart of the
  Mac the command is on the line in the first and Enter goes on with the same conversation; in the second Enter goes on with
  it, with `--add-dir` and without the first prompt again; the third opens an ordinary shell.
- **AT-13. The quick terminal.** The tests and the checks by hand of section 12 of docs/design/quick-terminal.md; NFR-PERF-17,
  NFR-IDLE-6 and NFR-MEM-11 are met.

## 8. Stages

| Stage | Content | Done when |
|---|---|---|
| 0. Baseline | Measurements of Alacritty, Ghostty, iTerm2 per docs/testing.md; refinement of the numbers in section 6 | Measurement table in docs/baseline.md, section 6 updated |
| 1. Core | `ferma-core`: parsing on `vte`, row ring, style tables; behavior and property tests, fuzzing, measurements | NFR-PERF-1, NFR-MEM-7, NFR-MAINT-4 |
| 2. Background process | `ferma-pty`, `ferma-proto`, `fermad`, `fermactl` (list, new, kill, status, attach, stats) | Sessions live without a window; AT-7 and AT-8 for `fermad` |
| 3. Window | `ferma-render` (Metal, CoreText), `ferma`: one tab, input, IME, selection, clipboard; `verify` skill | AT-5, NFR-MEM-5, NFR-PERF-3 |
| 4. Tabs and agents | Tab bar, statuses, hooks, notifications, Dock, Cmd+J | AT-1, AT-4, AT-9 |
| 5. History | Warm and cold tiers, budgets, memory pressure | AT-3, AT-6 |
| 6. Compatibility and release | kitty protocol, synchronized output, OSC, vttest, esctest, Ferma.app, signing | AT-2, AT-10; all of AT-1…AT-13 |

## 9. Constraints and assumptions

- macOS only (ADR-0010).
- Agents are external programs. Ferma does not embed AI and does not call model APIs.
- The user's environment variables are set up by the login shell, not by the application's launch environment.
- macOS notifications require an application bundle with an identifier and a signature; this is verified at stage 4.

## 10. Risks

| Risk | What we do |
|---|---|
| Making our own core compatible with TUIs takes longer than expected | Tests on recordings of real output (Claude Code, vim, htop), esctest, comparison with xterm |
| A `fermad` crash terminates all sessions | Per-session panic isolation (ADR-0007), fuzzing, later FR-SES-10 |
| Metal framebuffers on large displays do not fit within NFR-MEM-5 | Two buffers, `framebufferOnly`, measurement at stage 3; the target is set for the reference window. At rest one buffer; the first frame after a pause makes the second again, about 1 ms (architecture.md, 6.3) |
| The fast path diverges from `vte` | Differential test on random data |
| Notifications require a developer signature | Verification at stage 4; fallback — notification via a system service without a bundle |
| Amount of manual work: tabs, fonts, IME without a UI framework | Strict adherence to the MVP, everything extra — to the next stages |
