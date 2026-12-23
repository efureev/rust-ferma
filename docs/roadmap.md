# Roadmap

**English** · [Русский](roadmap.ru.md)

Where to grow after the first release (0.1.0, stages 1–6 of [tz.md](tz.md)). The order follows the value for
the main use: long-running commands and AI agents (Claude Code first of all) on a Mac, all day. Every item names a requirement of the
specification; a new one is added to the specification before the work starts.

## Where Ferma stands (2026-12-07)

| What | Ferma | Best of the others | Source |
|---|---|---|---|
| 1 GB `cat` | 4.9 s | Ghostty 3.4 s | [testing.md](testing.md), 2.2 |
| CPU time for it | 4.8 s | Alacritty 7.7 s | same |
| Idle memory | 38 MB | Terminal 68 MB | same |
| Memory after 10 GB | 73 MB, history on disk | Alacritty 141 MB | same |
| Input latency, p50 | 9.7 ms | Alacritty 11.1 ms | same, 2.1 |

Known debts: the thresholds of stage 0 are not refined yet; its measurements are in [baseline.md](baseline.md). Ghostty prints
1 GB faster (3.4 s against 4.6 s in turns) at 1.6 times Ferma's CPU and 1.4–4.5 times its memory.

Done on 2026-12-07: updating Ferma no longer ends sessions (FR-SES-10); the "redrawing in the Stage Manager strip"
turned out to be a fault of the setup — a window there costs 0.000% CPU and 48–49 MB in 10 runs out of 10
([testing.md](testing.md), 2.2); the window takes 36–40 MB instead of 48–50: at rest it keeps one drawable instead of
two (NFR-MEM-5, [testing.md](testing.md), 2.1); lines are laid out again when the width changes, and recordings of
`ls`, `git log` and Claude Code come back cell for cell after a resize there and back (FR-VT-13); Cmd+click opens a
path from the output of cargo, tsc, pytest or Claude Code in the editor at its line, and a plain URL in the browser
(FR-IN-10, FR-IN-11). Scrolling inside a region (vim, less, tmux) is 6–10 times faster: in vtebench 86–158 → 15 ms,
ahead of Alacritty (NFR-PERF-2). Plain scrolling of short lines: 40 → 13 ms in vtebench, ahead of Ghostty and
Alacritty. Colourful output 16–54% faster in the core, Unicode 23% (testing.md, 2.1).

Done on 2026-12-08: the first frame comes 15–28 ms sooner (143 → 128 ms with `fermad` running, 159 → 131 without),
and the window is on the screen sooner than an empty AppKit window, Alacritty and Ghostty; the settings window is built in
61 ms instead of 121 and is on the screen in 91; a new tab takes 7 ms, a new window 27 (NFR-PERF-8, refined;
[testing.md](testing.md), 2.1). Resizing without flicker is the item of section 4. Closing and quitting work as on a Mac
(FR-WIN-3, ADR-0014). A gallery of twelve themes, Classic with the colours of xterm among them (mc looks as it was made
to), and import of `.itermcolors` and Alacritty themes; a theme changes without a restart, text keeps WCAG AA contrast
(FR-CFG-2, [settings.md](settings.md#themes)). Updates: a check once an hour in a program of its own, Update or Skip This
Version, the sessions go on through the update (FR-UPD-1, ADR-0015). Command marks of OSC 133: Cmd+↑/↓ walks the
commands in every tier, each with its result, exit code and duration; zsh gets them by itself; 8 bytes a prompt, inside
the history budget, and the same 813–864 MB/s of history as before (FR-HIS-8, ADR-0016).

## Rules for every item

Speed, memory and zero cost when idle are what sets Ferma apart; a new feature does not spend them.

- Numbers before and after by [testing.md](testing.md): the `scripts/bench-terminals` setup, the
  `throughput` example, keylat. A regression over 5% in any of the five numbers above means the item is not done.
- Nothing wakes up without an event (invariant 2): animations, timers, polling run only while seen, at a
  capped frame rate.
- Whatever grows with output or with the number of sessions has a budget in bytes (invariant 4).
- Looks are drawn by the GPU and once: pictures, glyphs, shadows go into an atlas or a layer, not into every frame.

## 1. Every day without fear (next)

Ferma becomes the terminal it is developed in.

| What | Requirement | Done when |
|---|---|---|
| ~~History search with Cmd+F, the cold tier included, with highlights~~ — done 2026-12-09 | FR-HIS-6, ADR-0017 | 1 GB of history in 0.7–1.2 s, `fermad` keeps its loop, ≤ 2 MB more at the peak ([testing.md](testing.md), 2.1) |

## 2. Claude Code and other agents — the main thing

Ferma exists to keep a dozen agents open and lose none of them. The AI stays outside (the specification,
section 3): Ferma does not call models; it reads what the agent reports itself — hooks, the status line, the
output, OSC sequences — and sends nothing anywhere.

**There already:** statuses "working", "waiting for input", "turn done", "idle", "exited" from the UserPromptSubmit, Notification, Stop and
SessionEnd hooks (`fermactl hooks print`) and from an output heuristic; macOS notifications and OSC 9/777; the
Dock badge; Cmd+J to the next waiting tab; `fermactl new -- claude`, `list`, `attach`, `send`; Shift+Enter,
Ctrl+V and synchronized output, which keeps Claude Code's screen from flickering.

| What | Requirement | Done when |
|---|---|---|
| ~~`fermactl hooks install`: hooks into `~/.claude/settings.json` with one command, showing the change and asking; `hooks uninstall`~~ — done 2026-12-14, also Install Agent Hooks… in the palette | FR-AG-3, extended | The user's own hooks stay; a second run changes nothing |
| ~~A status of its own for "waiting for permission": which tool and which command; such tabs come first for Cmd+J~~ — done 2026-12-17: "needs an answer", also for a question with choices and a plan | FR-AG-1, FR-AG-7, extended | A permission request in Claude Code changes the icon within a frame; the notification names the tool (the command itself is in Ferma, FR-AG-1) |
| ~~What the agent is doing now: the tool and file from the PreToolUse and PostToolUse hooks under the tab title ("editing term.rs", "cargo test, 2 min")~~ — done 2026-12-21: a line under the title, the time after a minute, Interrupt clears it | FR-AG-12 | The caption changes on the hook event, no polling; zero frames for a tab not seen |
| ~~The status line: `fermactl statusline` as Claude Code's `statusLine` prints the line and passes `fermad` the model, context use, cost and changed lines~~ — done 2026-12-21 another way (ADR-0022): the status line is `sh` alone, writing a file `fermad` reads when it is awake anyway; the context on the tab from 70%, the account's limit in the bar from 50%, model, effort, context and limits in the session line and the overview | FR-AG-13 | The same data shows in the tab and in the overview panel; local only |
| An agent overview panel: status, folder, branch, model, context, cost, duration, CPU and memory of the processes — done 2026-12-14 without branch, model, context and cost: Session Overview in the palette; model and context since 2026-12-21 (FR-AG-13), the account's limits above; since 2026-12-22 the branch too, in one list with Cmd+P | FR-TAB-12, FR-SES-8 | Opens within a frame; waiting agents on top; updates only while seen |
| Turn marks: where each `UserPromptSubmit` is in the history, to jump between one's requests to the agent as between shell prompts | FR-HIS-8, extended | Cmd+↑/↓ walks the requests, in the warm and cold tiers too |
| ~~Resuming: a tab remembers Claude Code's `session_id` and folder; after closing or a reboot, "Continue" runs `claude --resume` there~~ — done 2026-12-16 for pinned tabs ([agent-resume.md](design/agent-resume.md)) | FR-AG-11 | After a Mac reboot the agent tabs come back with their conversations |
| Deferred 2026-12-21. Agents in parallel: a new session in its own git worktree with one command; closing offers to remove the worktree. Claude Code has this itself (`fermactl new -- claude --worktree <name>`), and it blocks edits in the main copy. To be taken up again if other agents work in parallel too, or branches with names of one's own and a place beside the repository are wanted | FR-AG-8 | `fermactl new --worktree <branch> -- claude` |
| ~~OSC 9;4 progress in the tab bar~~ — done 2026-12-17: the strip goes evenly from share to share and stands still when the share is unknown; a running piece was not taken until its cost for WindowServer is measured on a quiet screen | FR-TAB-17 | The progress strip is a layer and does not redraw text |
| ~~Actions in a notification: "open the tab", "reply"; the reply goes to the session~~ — done 2026-12-22: Reply after a turn, Decline for a request, Open Tab always; no Allow while the notification does not show the command | FR-AG-14 | The reply arrives without opening a window |
| Input for agents: pasting a picture from the clipboard, dropping files as paths, Shift+Enter, Option as Meta — an AppKit scenario for each | FR-IN-*, AT-5 | The scenarios pass; a recording of real Claude Code output in `tests/fixtures/` |
| ~~The cost of a dozen agents: 10 Claude Code tabs, all working; background tabs are not drawn~~ — measured 2026-12-21 ([testing.md](testing.md), 2.1; `scripts/bench-agents`): ten working agents cost the window and `fermad` less than one in front and nine behind, background tabs draw no frame. What costs is the hooks of FR-AG-12: a process a call, 17–19 ms of CPU a second an agent, 20–27% on top of what Claude Code itself takes — the next item | NFR-IDLE-4 | CPU of the window and `fermad` with 10 working agents in testing.md; no more than one agent's × 10 |
| ~~Cheaper hooks of what the agent is doing~~ — done 2026-12-21 with the next: ~~`exec fermactl` in the command; the end of a call by PostToolBatch alone, without PostToolUse and PostToolUseFailure~~ — done 2026-12-21: the hooks of ten agents 142–150 → 88–92 ms/s, and the line shows the quick calls 0.1.31 missed ([testing.md](testing.md), 2.1). ~~The window's 1 ms or so a change of a line~~ — done the same day: the tab bar in one transaction, untouched tabs left alone; with ten behind 11–16 → 4.7–5.8 ms/s. ~~A lighter hook program~~ — done the same day: `fermactl` and `fermad` load no Foundation (it came in through dispatch2 and objc2), a hook with its `sh` takes 4.2 → 3.1 ms of CPU; on the turn with a status line the hooks of ten agents but that line take 68–74 → 53–60 ms/s. What a hook costs now is `sh` (1.9 ms) and the start of a program (0.9 ms); no process a call only with hooks of `type: "http"`, with `fermad` listening on a port (an ADR) | FR-AG-12, NFR-PERF-11 | `scripts/bench-agents`: the hooks of ten agents at most half of 140–157 ms/s, the window with ten behind no more than with the hooks of the statuses plus 3 ms/s |
| Soft session limits: priority and QoS class for an agent's builds | FR-SES-9 | A build in one tab does not slow typing in another (NFR-PERF-6) |
| ~~Detaching an agent's tab and bringing it back from a list~~ — done 2026-12-14: Keep Tab in Background, Enter in Cmd+P and the overview | FR-TAB-10 | The agent works without a window; the overview panel and `fermactl list` see it |

## 3. Pleasant to use

A terminal stays open all day; pleasure comes from small things that never get in the way and never lose
anything. Each one works from the keyboard and with the mouse, the macOS way, at no cost when idle.

**There already:** sessions live in `fermad`, so Cmd+Q and a closed window do not end the agents; a confirmation when
closing a tab with a running program; word and line selection with double and triple clicks, rectangles with Option;
Cmd+click on a link, a URL or a path in the output (`src/term.rs:120:5` opens in the editor at that line); the bell as
a flash of the tab, the sound by a setting; messages at the bottom of the window that say what happened and offer what
to do (fermad gone, disk full, a settings file with errors); dragging and renaming tabs; settings without a restart.

| What | Done when |
|---|---|
| ~~The session line under the terminal: folder, git branch, the command running with its time and how the last one ended~~ — done 2026-12-09 (FR-WIN-6, ADR-0018) | The frame costs no more (149.6–151.3 µs with the line and without); no frame and no wakeup in idle; a command's time changes a layer, not the frame |
| ~~First start: one card over the tab — Cmd+T, Cmd+J, "⌘/ — all commands" (FR-WIN-7), where the settings are, a "Connect the agent hooks" button~~ — done 2026-12-14 (FR-WIN-9): closed by its × or Cmd+., Esc stays the program's | Shown once, closed with Esc, costs nothing afterwards |
| ~~Bringing back a closed tab~~ — done 2026-12-14 (FR-TAB-3): Cmd+Shift+T is a new tab in the same folder with the same command, in its old place; the output does not come back (closing ended the programs). Was: Cmd+Shift+T while the session is still ending (`kill_grace`) cancels the close; later, a new tab in the same folder with the same command. The last tab is not covered: closing it quits Ferma (FR-WIN-3) | An accidental Cmd+W loses nothing |
| Copying the last answer: Cmd+Shift+C copies the output of the last command or the agent's last turn (OSC 133 and hook marks) — done 2026-12-14 (FR-HIS-8): the command's output by its marks, the agent's last answer by its Stop hook (`last_assistant_message`) | No trailing spaces, no control sequences |
| Scrolling: a thin marker of the place in the history while scrolling; a "new output below ↓" chip when scrolled up | The marker fades after a second; frames only while scrolling |
| First version done 2026-12-14: 8 commands, the tabs, Cmd+P; the item of the terminal's context menu comes with that menu, the "⌘/" line of the first start card with the card (neither exists yet). Command palette: Cmd+/ — a list of commands with a filter, like "/" in Claude Code but with Cmd: "/" itself stays with the shell and programs; the commands are the `[keys]` actions and the menu items; Cmd+P is the same panel at the search of tabs: name, folder, status; with the mouse — Window → Commands…, the first item of the "⌄" menu and of the context menu, no button of its own (FR-WIN-7) | Opens in the next frame, all from the keyboard; filtering 200 commands takes 1 ms at most; when closed it holds no memory and wakes nothing, typing draws no terminal frame; every `[keys]` action and every menu item is found by name; VoiceOver reads the selected row |
| ~~Folder of new tabs and windows: Settings → Shell — as in the current tab, the home folder or one of your own, separately for tabs and for windows~~ — done 2026-12-14 (FR-TAB-14) | Every way of opening (Cmd+T, +, Cmd+N, the Dock, windows in the background) lands in the right folder; a vanished, foreign or unreachable folder gives the home folder, a vanished folder of your own also a message, once; a tab after `ssh` does not take the remote path; a network disk that does not answer holds `fermad` up for 0.2 s at most, and once; a new tab and window are no slower than NFR-PERF-8 |
| ~~Quiet: "do not disturb" for a tab (no notifications, no badge count); macOS Focus is respected~~ — done 2026-12-14: Mute Tab in the palette, 🔕 by the title (FR-AG-10); the tab menu item comes with that menu | Toggled from the tab's menu |
| ~~Context menus for tabs and text: copy, paste, open link, find the selection, rename, close others~~ — done: the menu of a tab 2026-12-16 (FR-TAB-16), the menu of the text 2026-12-17 (FR-IN-13) | Every item also has a shortcut |
| ~~Planned 2026-12-14. Ferma from Finder~~ — done 2026-12-14 (FR-WIN-8): a macOS service (`NSServices` in Info.plist), "New Ferma Tab Here" and "New Ferma Window Here", for a folder, and on a file for its folder, in the Services submenu of the context menu; a folder dropped on the Dock icon or opened with "Open With → Ferma" opens a tab in it. The same path as New Tab in Folder… (`TabNewWith` and `WindowAttachIn` with a folder, the folder looked at as in FR-TAB-14). No Finder Sync extension (an item at the menu's top level): a separate process the system keeps, signed on its own | No new process, nothing woken when idle; the system starts Ferma when it is not running; a shortcut for the service is set in Keyboard Shortcuts |
| System accessibility settings: large text, "Increase contrast", "Reduce motion" (no scrolling animations) | Checked with each turned on |
| Deferred 2026-12-10. A composer for the line typed (Cmd+E): an editor on a layer of its own over the terminal, opened with the line typed so far — selection with Shift+arrows (Shift+Cmd/Option+←/→ by the same rules as FR-IN-12) and the mouse, copy and cut, several lines; Enter puts the text into the shell's line as a paste. The shell stays in charge: completion, history and plugins work as before | Opens within a frame, draws off the main thread, costs nothing while closed |
| Deferred 2026-12-10. Dragging the only tab of a window moves the window, as in Chrome (now it does not move at all) | The window follows the pointer from the first pixel |
| Planned 2026-12-10. Starting where you left off: when the last session ends (Cmd+Q with "End", the last tab closed), Ferma writes down each window — its size, place and screen — and each of its tabs: folder, name, order, the one in front. The next start with no sessions in `fermad` opens these windows with a fresh shell in each tab's folder (no programs, no history: that is FR-SES-11). A folder that is gone falls back to the home folder; a window whose screen is gone goes to the main one, inside its visible area. Today only the first window keeps its frame (AppKit autosave), the others cascade, and a fresh start has one tab in the home folder (a new tab takes the folder of the tab in front) | Shown before the first frame (NFR-PERF-8 unchanged); a setting to turn it off; nothing is written while sessions run |

## 4. Looks

Ferma should look as tidy as it works: no tricks that cost frames.

| What | Done when |
|---|---|
| Text drawn as well as Terminal: checked against snapshots of Terminal and iTerm2 for Monaco, Menlo, SF Mono, JetBrains Mono on Retina and on a 1× display; if the pictures show it closer, blending in linear light with a correction by text brightness instead of the fixed 1/1.4 curve | A picture test: edges have no more mid-tones than Terminal's |
| Padding, line height, cursor shape (block, bar, underline) in the settings | Values in `config.toml` and the settings window; zero frames when idle |
| A tab bar in the macOS 26 style: ~~status icons, command progress from OSC 9;4~~ — done (ADR-0020, FR-TAB-17); blur is left, only where the system has it on | The bar is a Core Animation layer and does not redraw the text |
| Smooth pixel scrolling with a trackpad: the frame moves by pixels in the vertex shader, with a spare row above and below; momentum and the bounce at the ends come from the phases of the system's events, no physics of our own | Frames only while the finger moves or momentum runs; 120 Hz on ProMotion; a frame within 2 ms of CPU (NFR-PERF-7); a mouse wheel still steps by lines |
| ~~A quick terminal: a window at an edge of the screen on a global shortcut, over any program, with tabs of its own (FR-WIN-11, FR-TAB-19)~~: done 2026-12-22 (ADR-0023, [design/quick-terminal.md](design/quick-terminal.md)) | Shows in 100 ms at most; zero frames while hidden |
| Starting Ferma at login, without a window: so that the key of the quick terminal works right after a restart of the Mac | Turned on in the settings; no window appears, zero frames until the first call |

### Metal and Core Animation

A window feels finished when motion is even and stops, text and colours are exactly as designed, and no frame is
stretched. Three rules on top of the rules above:

- Motion goes to Core Animation where it can: the render server moves or fades a layer while Ferma's process sleeps
  and the Metal driver holds no graphics memory (a blinking frame kept ~140 MB, a blinking layer 45 MB,
  [testing.md](testing.md), 2.1). A Metal frame is drawn only when the content itself changes.
- One clock per window: a display link that runs only while something moves, at the lowest rate that looks smooth.
  "Reduce motion", Low Power Mode and a covered window put an animation in its final state at once.
- Every item is measured with the frame HUD below: CPU and GPU time of a frame, footprint at rest and in motion,
  wakeups at idle.

| What the user sees | How | Requirement | Done when |
|---|---|---|---|
| A frame HUD for development: with `FERMA_DEBUG_HUD=1` a corner shows the CPU and GPU time of a frame, the wait for a drawable, frames per second, atlas fill and footprint; the same numbers in `fermactl stats` | GPU time from `GPUStartTime` and `GPUEndTime` of the command buffer in its completion handler, set only while the HUD is on. The HUD is cells of the same frame and is drawn only with a frame that is drawn anyway | NFR-PERF-7, FR-CLI-5 | GPU times agree with Metal System Trace within 10%; HUD off — no extra wakeup or allocation (NFR-MEM-7); HUD on at idle — zero frames |
| Everything that moves moves evenly and stops; at rest nothing ticks | One `CADisplayLink` per window (`NSView.displayLink`, macOS 14), paused by default: an animation resumes it, the last one to end pauses it. `preferredFrameRateRange` asks for 120 Hz only while a finger or momentum scrolls, 60 Hz for the rest | NFR-IDLE-1, NFR-IDLE-3, a new NFR | AT-7: 0 wakeups/s of the window; the link pauses within a frame after the last animation (a tick counter in `fermactl stats`); with "Reduce motion" — zero animation frames |
| Scrolling at 120 Hz on ProMotion without a stutter, and no memory paid for it the rest of the time | `maximumDrawableCount` 3 only while the clock runs at 120 Hz and a frame waited for `nextDrawable`; 2 again when the clock stops; the rest frees the spares as now | NFR-MEM-5, NFR-PERF-7 | Footprint at rest unchanged (≤ 40 MB); while scrolling at 120 Hz `nextDrawable` p99 ≤ 1 ms and no dropped frame in Metal System Trace; after the rest the third drawable is gone |
| Resizing the window: the text stays crisp and in place, no stretched frame, no jump; new columns appear with the edge | During a live resize only: `presentsWithTransaction`, so the frame and the window size change in one Core Animation transaction; `contentsGravity` top-left, the margin in the background colour. Outside a resize frames are presented as now, so latency does not grow | FR-VT-10, NFR-PERF-8 | A screen recording of 10 drags, looked at frame by frame: no stretched or shifted frame; keylat p50 within 5% |
| Pinching the trackpad zooms the text smoothly; on release it is crisp at the new size. Cmd+= and Cmd+- zoom the same way | While pinching, Core Animation scales the last frame (the layer's transform) and Ferma draws no Metal frame; on release, one new font size: the atlas is filled once, the program gets one resize | FR-WIN-2, extended | Zero Metal frames during the pinch (HUD); one SIGWINCH per gesture; a crisp frame within 100 ms after release on a full-screen 5K window; with "Reduce motion" the size steps |
| ~~Underlines as programs ask: double, curly, dotted, dashed (nvim and language servers mark errors with a curly one), in the colour of SGR 58~~ — done 2026-12-17 (FR-VT-3); a 5K screen covered with waves costs the GPU 12% (0.04 ms) more than straight lines, not 5%: a wave has six times the pixels | One instance per run of cells, as now; the fragment shader draws the shape from the pixel position — an anti-aliased wave, dots and dashes with a period tied to the cell, so a curly line runs on without seams. No textures | FR-VT-3 | A recording with all five styles in `tests/fixtures/`, a picture test at 1× and 2× (`crates/ferma-render/tests/render.rs`); the instance count does not grow; GPU time of a screen of curly lines within 5% of straight ones |
| ~~Colours as designed: a theme looks the same on the built-in P3 display, on an external monitor, next to Terminal and in a screenshot~~ — checked 2026-12-17, nothing had to change ([testing.md](testing.md), 2.1) | What this row said before, that the layer has no colour space and colours reach the display unmatched, did not hold: a Metal layer is sRGB by default, and the system takes the "device RGB" of the pictures and the emoji atlas for the same sRGB | FR-CFG-2 | Ferma and Terminal side by side with the same colour: `screencapture` gives the same values within 1/255 |
| Display P3 colours in a theme, for brighter accents: today the P3 colours of an imported theme are brought to sRGB | The layer gets Display P3 only for a theme that asks for it; the colours of programs (sRGB) are then converted to P3. Theme colours are converted once when the theme loads; drawables stay BGRA8 | FR-CFG-2, extended | A P3 accent is outside sRGB in a screenshot, the colours of programs are as before within 1/255; footprint and frame time within 5% |
| A blinking cursor fades out and in, as in macOS text fields, instead of switching | A repeating opacity animation on the cursor layer that exists already: the render server runs it, and Ferma no longer wakes for the blink at all. It is removed when the window loses focus; a key starts it again. With "Reduce motion", the plain blink | FR-VT-11, NFR-IDLE-2 | Window wakeups from blinking 0/s (now 2); footprint 45 MB as now; WindowServer CPU and GPU power (`powermetrics`) no more than with today's blink — otherwise the timer stays and only the edges fade |
| A track at the right edge while scrolling: marks of shell prompts, agent turns and Cmd+F hits, failed commands in red; a click on a mark goes there | A Core Animation layer over the frame; its picture is one pixel wide, stretched by the layer, and made again only when the marks change. It fades with the place marker of section 3. Marks come from `fermad` as positions (OSC 133, hooks, search); several on one pixel row become one | FR-HIS-6, FR-HIS-8, extended | The track costs its pixels and no more (≤ 16 KiB for a full-screen 5K window); zero frames while not scrolling; 100,000 marks are drawn within a frame |
| Tabs in motion: a dragged tab follows the pointer by pixels, the others step aside; a new tab grows in, a closed one folds; a status icon changes with a short fade | Builds on the tab bar as a layer (the row above): each tab is a sublayer whose picture is drawn once from atlas cells; Core Animation moves them; implicit animations stay off everywhere else | FR-TAB-7, AT-9 | The text frame is not drawn while tabs move (HUD); with 50 tabs (AT-9) a drag keeps the display rate; with "Reduce motion" the tabs jump into place; memory no more than the bar's pixels × 4 B |
| A translucent window, by choice: the desktop shows through the background with the system blur, text stays opaque and crisp; "Reduce transparency" makes it opaque | `NSVisualEffectView` under a Metal layer that is not opaque; the default background is drawn with alpha, cell backgrounds and text are not. The compositor blurs, not shaders of our own | FR-CFG-2, extended | Off by default, and then the layer stays opaque and nothing changes; on: 0 wakeups of Ferma at idle, footprint within 5%, WindowServer CPU with a video playing behind the window measured in testing.md; text contrast at least WCAG AA over a light and a dark desktop |

## 5. Release and trust

| What | Done when |
|---|---|
| Stage 0: the numbers of section 6 of the specification refined from [baseline.md](baseline.md) | A table from one machine and one macOS version |
| Measurements in CI: `criterion` against the `main` baseline, a nightly setup on a Mac | A regression over 5% fails the check (NFR-MAINT-5) |
| A Homebrew cask and a DMG; the signed and notarized zip is there already (`scripts/bundle.sh`) | `brew install --cask ferma` installs the latest version |
| Deferred 2026-12-10. The AppKit scenario `the_tab_bar_is_the_title_bar` failed once in a full run ("it is in front, not closed") while another app (Safari) was in front, and passed alone: find the cause | Passes 10 full runs in a row with another app in front |
| A project page: what it is, the table of measurements, a short video of agent statuses | The README and the page show the same numbers, linked to the method |

## 6. Later

| What | Requirement | Note |
|---|---|---|
| Panes within a tab | FR-TAB-11 | Each pane keeps a screen in the client only while seen (invariant 5) |
| Pictures: the kitty protocol | FR-VT-16 | A memory budget of their own; old pictures go to disk. In the window, a texture only for a picture on screen: decoded once, volatile at rest like the glyph atlas, one instance in the frame |
| Tabs and history after a reboot | FR-SES-11 | The cold tier is on disk already; the list of tabs and folders is needed |
| ~~Exporting history to a file~~ — done 2026-12-14: Save History to File… in the palette | FR-HIS-7 | Streamed from every tier, never loaded into memory |
| Linux | — | Once the macOS version is stable; `fermad` and the core carry over, the window is new |
| An iPad app: the tabs of a Ferma running on the Mac, on the tablet — to look, to answer an agent, to type | — | A specification first. iPadOS lets no app start programs, so sessions stay in `fermad` on the Mac and the app is one more client. The core and the protocol carry over; the window is new (UIKit, touch, the on-screen keyboard). The main question is the connection: `fermad` listens on a local socket only and accepts only the same user (NFR-SEC-1); pairing of devices and encryption are needed, in an ADR of their own. Until then: `fermactl attach` through an SSH app, or Sidecar |
| Deferred 2026-12-10. Input owned by Ferma, as in Warp: while the shell waits, the line is Ferma's editor and goes to the shell whole on Enter | FR-IN-12 | Only if the composer of section 3 is not enough: completion, history, line plugins (zsh-autosuggestions, fzf, vi mode) and ssh would have to be done anew |

## Not doing

As in [tz.md](tz.md), section 3: a built-in AI and calls to model APIs, a built-in SSH client, telemetry,
plugins and a scripting language, ligatures, Windows. Ferma attracts with speed, lightness and order among a
dozen agents, not with the number of features.
