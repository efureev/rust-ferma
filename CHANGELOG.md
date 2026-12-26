# Changelog

**English** · [Русский](CHANGELOG.ru.md)

What changed for people who use Ferma, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow [Semantic Versioning](https://semver.org/).
Each release on GitHub has the full notes with measurements; IDs like FR-IN-11 are requirements of
[docs/tz.md](docs/tz.md).

## [Unreleased]

## [0.1.44] — 2026-12-26

### Added

- Cmd+Option+← and Cmd+Option+→ go to the tab beside, as in Chrome and Firefox. Cmd+Shift+[ and Cmd+Shift+] work as before
  (FR-TAB-4).

### Changed

- ⌥⌘← and ⌥⌘→ are keys of Ferma's menu now: a quick terminal set to one of them says so and needs another shortcut (FR-TAB-4,
  FR-WIN-11).

### Fixed

- Fast presses of the next and the previous tab are not lost on a busy Mac: each one is a step (FR-TAB-4).
- Cmd+W and Cmd+K pressed right after a switch or Cmd+T closed and cleared the tab just left. Now they are about the one
  switched to, and while a new tab opens they touch no other (FR-TAB-4).
- Move Tab to New Window and the commands of the palette right after a switch took the tab just left, and Cmd+1…9 right after
  Cmd+T or Cmd+W counted the tabs of before (FR-TAB-4).
- Cmd+W right after Enter in the palette closed the tab in front instead of the one chosen, and right after Keep Tab in Background
  the very tab to be kept (FR-TAB-4, FR-TAB-10).
- What was typed or pasted right after a switch or Cmd+T went to the tab just left, and Cmd+F opened over it. Now it waits for the
  tab switched to and goes there in the order it was pressed (FR-TAB-4).
- Cmd+9 right after Merge All Windows could go to the last tab the window had before (FR-TAB-4).
- A switch to another tab right after a long output was copied could leave the old picture on the screen (FR-TAB-4).
- A `fermad` of another version is no longer said to have stopped on a busy Mac: its sessions are alive, and the message says so
  (NFR-REL-7).
- The quick terminal at the top edge no longer hangs 30 points below it over a full-screen app of the other screen. Kept open, it
  no longer stays under the Dock when you go from such an app to the desktop (FR-WIN-11).

## [0.1.43] — 2026-12-24

### Changed

- A limit of the account that agents have not told for 15 minutes is shown with the time it was told and not in red: "7d 91% as of
  15:02". Claude Code tells its limits only after its first answer, so a new session showed the figure of before, even when the
  limit had been reset (FR-AG-13).

### Fixed

- A limit that resets on another day says which: "until 27 Dec 15:00", not "until 15:00" (FR-AG-13).
- An agent's tab left open for long, whose mode was changed, does not bring an old limit back over a new one (FR-AG-13).
- A program stopped by a signal (`kill -STOP`, `suspend` in bash) is no longer taken for one that ended: its terminal was
  closed, and the program was lost (FR-SES-1).

## [0.1.42] — 2026-12-24

### Fixed

- The branch in the session line stayed the old one when another tab, an editor, a git client or the agent in the tab itself
  switched it: it changed only at the next prompt. Now it changes at once in every tab of the repository (FR-WIN-6).
- The folder in the session line could stay the old one when `fermactl list` had asked just before (FR-WIN-6).
- A repository made with `git init --ref-format=reftable` showed the branch ".invalid": it shows none now (FR-WIN-6).

## [0.1.41] — 2026-12-24

### Added

- A program of yours can be run when an agent has waited for you for a minute and you did not touch its tab:
  `notifications.command` and `notifications.command_after` in the settings file. It gets a line of JSON with the status, the tab and
  the folder (FR-AG-17).
- `ferma-telegram`, a program for that setting: a message in Telegram through a bot of your own. It is built from the sources and is
  not a part of Ferma.app ([docs/telegram.md](docs/telegram.md), FR-AG-18).
- That line of JSON and the message in Telegram tell how many tasks Claude Code left running in the background, how full its context
  is, how much of the account's limits is used, and how many other agents work and wait (FR-AG-17, FR-AG-18).
- Away from the Mac you also hear, once each, that all agents have stopped, that a limit of the account is at 90%, and that the limit
  that stopped an agent has reset. In Telegram only a question and "waits for input" come with a sound (FR-AG-18, FR-AG-19).
- Once you have opened the tab, from a macOS notification say, or looked through it, no message about it comes to the phone (FR-AG-17).
- `notifications.command_after_question`: a question of an agent may come to the phone sooner than the end of a turn, after 20 seconds
  say (FR-AG-17).
- `notifications.prefix`: a word of yours before the name of the tab in these messages, to tell one Mac from another (FR-AG-17).

### Fixed

- The tab of an agent stayed at "waiting for input" with the question of a server's form after the form was answered, when the
  agent had been allowed something else shortly before (FR-AG-1).
- The tab said "working" though an agent's request was still on the screen, when a click had missed the answers and a server then
  took its form back (FR-AG-1).
- Of two requests that came at once the tab went back to the one already answered, after a server's form ended or Ferma was
  updated (FR-AG-1, FR-SES-10).
- A bell no longer takes the text of the notification before it off the tab (FR-AG-2).
- The mark of the account's limit went back to an old figure when something happened in a tab that had been quiet for long, and was
  gone after an update of Ferma until an agent worked (FR-AG-13, FR-SES-10).

## [0.1.40] — 2026-12-23

### Changed

- Ferma looks for a new release once an hour when it comes to the front, not once a day (FR-UPD-1).
- The list of tabs (Cmd+P) is a tenth wider where the window has room for it (FR-TAB-12).

### Fixed

- What a check for updates found was lost until the next one when the windows were busy as the answer came (FR-UPD-1).
- The close button of a tab under the pointer came over a half of the share of context and cut the line under the title. It
  takes the place of the share or the number now (FR-TAB-1).
- A program that follows the focus (mode 1004: Claude Code, vim) now and then was not told that the quick terminal had hidden,
  or that its tab had come in front, nor of the tab's new size, until its next output (FR-VT-4).
- Ferma could quit unexpectedly when its windows stayed busy for a second or so while it had something to show in them.

## [0.1.39] — 2026-12-23

### Changed

- **Cmd+P shows what goes on in every tab** (FR-TAB-12). The list of tabs and Session Overview are one now. A tab has two
  lines: what its agent asks or does, the command that runs and for how long, how the last one ended, the folder and the
  branch; in columns the model, context, CPU and memory; the agent's logo and the mark of the status, as on the tab. All of
  it but the numbers and times can be searched, a branch or a command for example. The list opens as fast as before, the
  numbers come after. The words "session overview" in the palette find it too.

### Fixed

- A click on the mark of the account's limit in the tab bar did nothing. It opens the list of tabs with the limits (FR-AG-13).

## [0.1.38] — 2026-12-22

### Added

- **Quick terminal** (FR-WIN-11, FR-TAB-19). A window of Ferma slides in from an edge of the screen on a shortcut from any
  program, a full-screen one too, and the same shortcut hides it. It has tabs of its own, and the programs in them go on while
  it is hidden. The keyboard goes back where it was. Turn it on in Settings → Keyboard; the shortcut is ⌥ and the key under Esc
  unless you set another. The edge, the size and the screen are there too. The Keep Open pin leaves the window on the screen
  while you are in another one. Move Tab to Quick Terminal in the menu of a tab takes it there without interrupting its
  program. While the quick terminal is on, Ferma stays in the Dock without windows; Cmd+Q quits it.
- **Esc closes the Settings window** (FR-CFG-6), as Cmd+W does. An open list, a question or the field that waits for a new
  shortcut takes Esc first.

### Fixed

- After Keep Tab in Background, a tab from `fermactl new` went to the first window of Ferma, and a new window took its folder from
  there, not from the window used last (FR-TAB-14).

## [0.1.37] — 2026-12-22

### Added

- **A tab works while the subagents do** (FR-AG-15). Claude Code starts them in the background, answers and waits, and the
  tab showed ✓ at once, though they could go on for an hour. Now ✓ comes when the last of them is done, and until then the
  tab says "working", with "2 agents" or the description of the one left as its second line. There are two notifications:
  the agent has answered ("finished its turn, 2 agents still working"; Reply works), and all are done ("all its agents
  have finished"). Commands in the background, a development server say, do not hold the tab. The hooks need no
  installing again.

### Fixed

- **A tab asks until its request is answered** (FR-AG-1). The "?" went away when a subagent in the background waited for a
  permission and the agent itself ended its turn, began another one or took a message from you: the subagent stood still,
  and nothing told of it. Now the sign stays until the answer, and the end of the turn is told after it.
- When several subagents wait for a permission at once, the tab names the request on the screen, and with that one answered
  the next; the notification of it comes then, with a Decline of its own (FR-AG-1, FR-AG-14).
- When the agent asks for two things at once (to read two files, say), the "?" stays until you have answered both. And a
  click beside the choices no longer takes it away (FR-AG-1).
- Once the form of an MCP server is sent, the tab says "working" at once, not "waiting for input" (FR-AG-1).
- Ctrl+C no longer takes the "?" away: one press does not close a request of Claude Code (FR-AG-2).
- When you wrote to the agent while it worked, the tab showed ✓ after the first answer though it was already on the second,
  and did not tell of the end of that one. Now ✓ and the notification come when all is done; after Esc too, when a message
  was waiting (FR-AG-16).
- On a busy Mac the notification of the end of a turn could get lost (FR-AG-5).
- After it lost the connection to `fermad`, a hidden window could take the tab of `fermactl new` though another window is on
  the screen (FR-TAB-13).
- Once you name a tab with an agent, the agent's own title ("Fix the build") no longer goes away: it is the second line
  while the agent does nothing and asks nothing (FR-TAB-5).

## [0.1.36] — 2026-12-22

### Added

- **Answer an agent from its notification** (FR-AG-14), without opening Ferma: Reply when it ended its turn, Decline when
  it asks for a permission, Open Tab always. A notification answers only what it is about: after a new question, or once
  something was typed in the tab, it just opens the tab; so it does while an earlier request waits for you. A reply does
  not go where a draft lies in the agent's prompt, nor to a shell when the agent has ended: the tab opens and Copy Reply
  gives the text back. On a locked Mac the password or Touch ID is needed.

### Fixed

- A notice of Claude Code that asks nothing (a sign-in that completed, a background session that finished) no longer turns
  the tab into "waiting for input" (FR-AG-3).
- The question mark of a question with choices to tick stays until the answer is sent, not until the first tick (FR-AG-1).

## [0.1.35] — 2026-12-22

### Fixed

- **"Needs an answer" goes when you answer with the mouse** (FR-AG-2): after a click on "Yes" or on a choice the question
  mark stayed on the tab until the end of the turn, though the agent was at work. It now goes with the answer: Ferma sees
  in the title of Claude Code that it went on.
- After a flood of output the disk could not keep up with, the older history of the tab is back as soon as the disk caught
  up, not with the next output (NFR-REL-5); until then the tab also held up to twice its share of memory.

## [0.1.34] — 2026-12-22

### Changed

- **Each hook of an agent takes a quarter less CPU** (FR-AG-12): `fermactl` and `fermad` no longer load Foundation and
  the Objective-C runtime. A hook with its shell takes 3.1 ms of CPU instead of 4.2; the hooks of ten working agents but
  the status line 53–60 ms a second instead of 68–74. `fermad` takes 0.6 MB less.
- **What an agent told of its work ends with it** (FR-AG-2): one that was killed no longer leaves its tab "waiting for an
  answer", and after `/exit` the shell's own commands show as working again.
- **Programs hear of the focus and of the pointer** (FR-VT-4, FR-VT-14): the window tells that a tab got or lost the focus,
  and follows the pointer without a button held, when the program asked for it (Claude Code, vim, tmux).
- **A letter held down repeats**, as in other terminals, instead of opening the accents of macOS.
- Programs in tabs can ask for other apps, the microphone, the camera, contacts, calendars and photos: macOS asks in the
  name of Ferma, as it does for other terminals.

### Fixed

- **A full disk no longer ends every session** (NFR-REL-5): `fermad` fell when a line of its log could not be written.
- After an update of Ferma nobody came back to, `fermad` took a core of the Mac until a window opened; every tab in the back
  came back marked as new and at work.
- A `fermad` started by a script (`fermactl new`) held its pipes, locks and folder: the script's pipe did not end, its disk
  could not be ejected.
- `fermactl send` to a pinned tab without a program says so instead of losing the text.
- A tab pinned while the disk was full keeps its whole history (FR-HIS-9): after Try Again its older part was out of reach,
  and gone after the next start. An ordinary tab has its older history back too once the disk works again.
- Flags (🇺🇸) and emoji in a skin tone (👍🏽) take one position of two columns (FR-VT-9): they were drawn as two signs, and the
  rest of a program's row stood off.
- Scrolled back, a link that wraps over the edge of the window is whole again: Cmd+click opened the part of the address in
  the row under the pointer; find marks a match over the edge there too.
- A row written over one that wrapped is no longer joined with the next when copied or when the window widens; making the
  window lower keeps the text below the cursor; bytes that are no UTF-8 (a file in CP866) no longer move the cursor.
- A copy from the older history takes what was selected after a composed emoji (👩‍💻) too: it began a couple of characters to
  the left.
- Save History writes a line of any length without gathering it in memory, saves to disks without `F_FULLFSYNC`, and
  through a link whose file is not there yet. A link of another user, in /tmp say, is refused.
- **A question or a menu no longer stops the windows** (FR-TAB-3): while "Close this tab?" was open no output was drawn and
  no notification came.
- Update works with a sheet open too (Install Agent Hooks…): Ferma did not quit and said nothing (FR-UPD-1). If it cannot
  quit, the window says so and Update can be pressed again.
- Cmd+Q and closing a window work when `fermad` went in the middle of the question; a window does not wait without end for a
  `fermad` that keeps silent.
- An IME composition (FR-IN-3) stands in place of the text there, not over it, and shows at the right edge; paste and IME
  work in the name of a tab.
- A drag after a double or triple click selects by words or lines (FR-IN-8); a wide character is selected whole; slow
  scrolling on a trackpad is no longer lost; a button pressed in the window and released outside reaches the program.
- The block cursor covers a bold or coloured letter under it; the line at the left of the find field stands in its place.
- An address in quotes «» “” or before 。， opens without them (FR-IN-10).
- Ctrl+Shift+/ and other signs with Shift name the key itself in the kitty keyboard protocol.
- A typo in `[keys]` while the file is edited keeps the shortcut in force (FR-CFG-1); the settings window finds a line whose
  key is in quotes.
- A `fermad` that answers and closes the connection at once (tabs handed to a new version) is no longer taken for a
  refusal, "Invalid argument" (FR-SES-10).
- A click on an old notification does not open another's tab after `fermad` was started again.
- `fermactl hooks install` keeps what the agent saved in its settings meanwhile (FR-AG-3).
- `fermactl attach` shows the last column, gives the terminal back after `kill`, refuses the tab it runs in and fails for a
  number that is not there; `fermactl` commands do not wait without end on a socket with nobody behind it.

## [0.1.33] — 2026-12-21

### Added

- **What the agent tells of itself** (FR-AG-13): the model of Claude Code in a tab, how full its context is and the limits
  of the account (five hours and the week, or the week alone, as the plan has them). From 70% the share of context shows on the tab in place of its number (from 90% red); from 50% the
  account's limit shows at the right end of the tab bar (from 70% yellow, from 90% red with the time it resets); the session
  line of the agent's tab tells model, effort, context and limits, the session overview each agent's model and context.
  Install Agent Hooks… sets a status line for it that starts no program: the shell writes what Claude Code gives it to a
  file Ferma reads when it is awake anyway: a second after a turn starts or ends, at most every 10 s while the agent works;
  nothing at rest. What a conversation told goes with `/clear` and comes back with `/resume`. A status line of your own
  stays, and Install says that these data need it gone. `fermactl list --json` gives `model`, `effort`, `context`;
  `fermactl stats` the limits.

## [0.1.32] — 2026-12-21

### Changed

- **The hooks of what the agent is doing take 40% less CPU** (FR-AG-12): each hook command runs `fermactl` with `exec` (a
  process fewer a call), and the end of a call comes from PostToolBatch alone, without PostToolUse and PostToolUseFailure.
  Ten working agents started 142–150 ms of CPU a second of hook processes, now 88–92. The line under the title also shows
  quick calls that 0.1.31 often missed: a second hook with their end came before their start. Run Install Agent Hooks… once
  more: it updates Ferma's hooks in place and takes those two out.
- **Esc and an API error end the agent's turn in the tab at once** (FR-AG-3): after Esc, a "no" to its question, or a
  turn an API error ended (a rate limit, the account, a model), the tab said "working" until the agent's reminder a minute
  later — no Stop hook comes then. The Interrupt hook and the new StopFailure hook end the turn; the notification of an
  API error says what the agent shows of it. Run Install Agent Hooks… once more to get StopFailure.
- **A new line under a title redraws only that tab** (FR-AG-12): the tab bar set the layers of every tab for it, a
  transaction each. With ten working agents behind a shell the window takes 4.7–5.8 ms of CPU a second instead of 11–16.

## [0.1.31] — 2026-12-21

### Added

- **See what an agent is doing** (FR-AG-12): under the title of a tab with Claude Code, a line tells its latest action, also on a
  tab in the back: the command it runs, "Editing term.rs", "Reading README.md", a subagent's with its type ("Explore: ls -1").
  An action that runs over a minute shows its time ("cargo test · 2m"); while the agent asks, its question takes the line;
  the end of its turn takes it away. The palette and the session overview show it before the folder, `fermactl list --json`
  as `doing`. The hooks run in the background: the agent does not wait for them. Run Install Agent Hooks… once more to get
  them; they need Claude Code 2.1.335 or later, and Install says so for an older one.

## [0.1.30] — 2026-12-18

### Added

- **See which agent runs in a tab** (FR-TAB-18): its logo stands before the title, also when you gave the tab a name, and goes when the
  agent ends. Claude Code, Codex, OpenCode, GitHub Copilot, Gemini CLI, Antigravity, Cursor, Qwen Code, Kimi Code and Grok. The signs
  agents put into their titles themselves (✳ and ◐ of Claude Code, ◇ of Gemini) are not shown any more: the status icon of the
  tab says the same. An agent behind ssh or in tmux is not seen.
- `fermactl list --json` names the agent (`agent`).

### Changed

- An agent that only turns the sign in its title does not wake the window any more: with 30 tabs the window takes 0 ms of CPU a
  second instead of 6–19, `fermad` about 1 instead of 4–10.

## [0.1.29] — 2026-12-18

### Added

- **See which agent stands still and what it wants** (FR-AG-1): when Claude Code asks for a permission, has a question or shows
  a plan, its tab gets an orange disc with a question mark and a notification "Allow Bash" at once, not 6 seconds later and without the tool
  as before.
  The command itself ("Allow Bash: rm -rf node_modules") is not in the notification, as it may hold a secret; it is in the
  palette and the overview. Cmd+J goes to such tabs first, and the palette
  and the overview have them on top with what they ask. Once you answer, the status goes at once, not at the end of the turn.
  To have it at once and see the command, choose Install Agent Hooks… once more: it adds one hook, which only tells; you decide as before.
- **A menu of the text** (FR-IN-13): a right click or Ctrl+click in the terminal: Copy, Paste, open or copy the link or the path
  under the pointer, find the word in the whole history, copy the output of the last command, Select All, Commands…. With
  nothing selected it takes the word under the pointer. In programs that read the mouse (vim, mc): Shift+right click.
- `fermactl list --json` has what a status is about (`message`), and `fermactl status` knows `asking`.

### Changed

- The strip of progress on a tab (FR-TAB-17) moves evenly, not in jerks: between the messages of the program the system leads
  it, and Ferma does no work for that. With Reduce Motion it goes in steps as before.
- Output that changes nothing on the screen no longer draws frames (NFR-IDLE-3): an agent that only updates its title, or a
  program that tells its progress, does not keep the window at work. For a progress told 20 times a second the window takes
  3–6 ms of CPU a second instead of 15–29, and 33–36 MB instead of 143.

### Fixed

- Copy Path and Copy Folder Path quote an unusual name, as dropping a file does: pasted into a shell, a path stays a path, also
  with a space or a ";" in its name.

## [0.1.28] — 2026-12-17

### Added

- The progress of a program as a strip on its tab (FR-TAB-17), a tab in the back too: how much is done, red for an error, yellow
  for a pause, pale over the whole width for work whose share is unknown. For programs that tell it by OSC 9;4; cargo does with
  `progress.term-integration = true` in the `[term]` section of its `config.toml`.
- Double, curly, dotted and dashed underlines (FR-VT-3) are drawn as the program asks for them: vim, nvim and language servers
  mark mistakes with a wave in a colour of its own. Until now every underline was a straight line.

## [0.1.27] — 2026-12-17

### Fixed

- Continue Conversation no longer puts its command behind text that was typed ahead (FR-AG-11): typed right after Enter, before
  the shell had started the command, it ended as `git push claude --resume …`. Nothing ran by itself, the line waited for Enter.
  The same for text typed ahead while Ferma was updated.

## [0.1.26] — 2026-12-17

### Fixed

- `fermactl new` right after `fermactl shutdown` (FR-CLI-2): the new tab went to the fermad that was stopping and ended with it
  a few seconds later. Now `shutdown` comes back when fermad has left: at once, or up to 7 seconds later when a program does not
  want to end. While somebody else's `shutdown` is on its way, `new` waits and starts the tab in the next fermad.
- `fermactl list` and `fermactl shutdown` next to a fermad of another version, as right after an update (FR-CLI-1): `list` said
  that fermad is not running and `shutdown` did nothing without a word. Now both say what is wrong and end with an error.
- Ferma opened right after `fermactl shutdown` (FR-SES-7): its tab ended a few seconds later together with the fermad that was
  stopping. Now Ferma waits until that one has left, up to 7 seconds when a program does not want to end. New tabs and windows
  of a Ferma that is open say that fermad is stopping.
- After `exit` in a pinned tab the next shell could start in the folder where the tab began, not where the last one was
  (FR-TAB-15). It took a shell that does not name its folder, bash without Ferma's setup for one, and bad luck with the moment.

## [0.1.25] — 2026-12-16

### Added

- **A conversation with an agent goes on** (FR-AG-11): a pinned tab remembers the conversation with Claude Code that a quit, a
  restart or a crash cut short in it. When it comes back, `claude --resume …` is already on the line of the shell and Enter is
  all that is left; a tab opened with `claude` goes on with Enter, with its flags and without its first prompt. Nothing starts
  by itself. A conversation ended with `/exit` or `/clear` is not offered. Continue Conversation is in the menu of the tab and
  in the palette (Cmd+/). It needs the agent's hooks. The ones installed will do; for a conversation cut short in its first
  answer, or by an agent that was killed in a tab that lives on, choose Install Agent Hooks… once more.
- **What's New in the offer to update** (FR-UPD-3, FR-WIN-10): the button opens a window with the changes of every version after
  the installed one, in Russian on a Mac in Russian. From it you can update at once or open the difference in the code on GitHub.
  The window has the theme of Ferma. The changes are downloaded only when you press the button. It will be there in the offer of
  the next version.

### Fixed

- An agent started inside an agent (`claude -p` in one of its commands) no longer changes the status of the tab (FR-AG-11): its
  end made the tab “idle” while the main agent still worked.
- An agent in tmux or screen that outlived a quit of Ferma no longer changes the status of another tab (FR-AG-11): after the next
  start that tab had its number. There are no statuses from such a tmux until its server is started anew.

## [0.1.24] — 2026-12-16

### Added

- **Pinned tabs** (FR-TAB-15, FR-SES-12, FR-HIS-9): a tab you pin comes back after Cmd+Q, a restart of the Mac or a crash,
  in its place, with its name, its folder and its whole history — every command and everything printed, with colours and
  links. Pinned tabs stand at the left with a pin in place of the close button. They come back asleep: no program runs and
  no memory is used until you open one; then its history is there and a new shell starts under it, and a tab with a command
  of its own (`claude`, a server) waits for Enter. Pin with a right click, ⌃⌘P, Shell → Pin Tab or `fermactl pin ID`.
  Closing a pinned tab asks first, because its history is deleted with it; Cmd+K erases it on disk too. The history stays on
  this Mac, readable by you only, not in Time Machine and not encrypted by Ferma.
- **A menu for tabs** (FR-TAB-16): a right click or Ctrl+click on a tab: Pin, Rename, Mute, Restart Tab Command, Save
  History to File, Show Folder in Finder, Copy Folder Path, Move to New Window, Keep in Background, Close Other Tabs, Close.
  It acts on the tab you clicked and does not switch to it.
- Settings → History shows how many tabs are pinned and the room they take. A pinned tab says once when its history is
  near the limit.

### Changed

- The disk limit of one tab (`history.cold_mb`) now also lifts the limit on the number of blocks: a log of short lines
  reached that one first, and a larger setting did not help it.

### Fixed

- **Mute Tab stays through an update of Ferma** (FR-AG-10, FR-SES-10): an update unmuted the tabs.
- Ferma opened again right after Cmd+Q, while its background process was still leaving, could say “Ferma cannot start”
  (FR-SES-7). Now it starts a new one.

## [0.1.23] — 2026-12-15

### Fixed

- **Agent hooks are silent in other terminals** (FR-AG-3, FR-AG-4): Claude Code outside Ferma said "fermactl: command not
  found" at every prompt and every end of a turn. The hooks now call `fermactl` only in Ferma's tabs. Run Install Agent
  Hooks… (Cmd+/) or `fermactl hooks install` once more: it updates the hooks installed before, in their place.

## [0.1.22] — 2026-12-15

### Added

- **Check for Updates…** (FR-UPD-2): in the Ferma menu under About Ferma, and in the palette (Cmd+/). It looks for a
  newer release now and says what it found: the offer (a version skipped before too), that the latest version runs, or
  why the check failed. It works with `updates.check = false` as well.

### Fixed

- **A long line under a pinned header stays one line** (FR-VT-13): when a program keeps its first rows in place and
  scrolls the rest, a line wrapped at the bottom of the window lost its wrap. It was copied as two lines and did not
  join again in a wider window.

## [0.1.21] — 2026-12-14

### Added

- **Mute Tab** (FR-AG-10): from the palette (Cmd+/), a tab posts no notifications, plays no bell sound (it still
  flashes) and is not counted on the Dock badge or in the menu bar; 🔕 stands before its title. Unmute Tab brings it
  back. The flag is the same in every window; an update of Ferma that keeps the sessions resets it.
- **Install Agent Hooks…** (FR-AG-3): in the palette, or `fermactl hooks install` — Ferma's hooks go into
  `~/.claude/settings.json` after showing what is added, so agent tabs show working, waiting and done. Your own hooks,
  keys and values stay as they are; a second run changes nothing; `fermactl hooks uninstall` takes only Ferma's out.
- **Session Overview** (FR-TAB-12): in the palette, every session of every window, hidden ones too — folder, status,
  how long it has run, its processes, and the CPU and memory of its process tree, updated every 2 s while it is open.
  Enter goes to the session; Backspace in the empty field goes back to the commands. A closed overview costs nothing.
- **Keep Tab in Background** (FR-TAB-10): from the palette, the tab in front leaves the window and runs on in the
  background, as Keep in Background does when closing a tab with work. Go to Tab… (Cmd+P) and Session Overview mark it
  "in background", and Enter brings it into the window you are in, without showing the others kept there.
- **New Tab in Folder…** (FR-WIN-7): in the palette, the folders of the open tabs, recent ones, home and Choose in
  Finder…; Enter opens a tab there, Option+Enter a window, Cmd+Enter Claude Code. A folder that is gone, or on a disk
  that does not answer, opens no tab and says so (a window opens where new windows do). Typing "new tab" now finds
  New Tab first.
- **Save History to File…** (FR-HIS-7): in the palette, the whole history of the tab, from every tier, as plain text
  into a file picked on a save sheet: no escape sequences, wrapped lines joined back. fermad writes it on a thread
  without loading the history into memory; the file is readable by you only. A message says how many lines went where.
- **Restart Tab Command** (FR-SES-5): in the palette, for a tab whose command ended — the same command with the same
  arguments again, in the tab's folder and place, with its name. fermad keeps the command across an update too.
- **A card for the first start** (FR-WIN-9): once, "Welcome to Ferma" with ⌘T, ⌘J, ⌘/ and ⌘, (as your `[keys]` has
  them), and the buttons Commands… and Install Agent Hooks…. Closed by its × or Cmd+.; never shown again.
- **Copy the agent's last answer** (FR-HIS-8): in a Claude Code tab, Shift+Cmd+C copies what the agent last answered
  — its text, without the frame and the input box. It comes from the agent's Stop hook: run Install Agent Hooks…
  again to update the hook installed before.
- **Cmd+P shows the way to the commands** (FR-WIN-7): its footer says "⌘/ commands", with the shortcut `[keys]` gives
  the commands now.
- **Ferma from Finder** (FR-WIN-8): New Ferma Tab Here and New Ferma Window Here in Finder's context menu (Services),
  for a folder or a file's folder; a folder dropped on the Dock icon opens a tab there too. No extension, nothing
  running for it; Finder keeps opening folders itself.
- **Copy Last Command Output** (FR-HIS-8): Shift+Cmd+C (Edit → Copy Last Command Output, `copy_last_output` in
  `[keys]`) puts what the last command that ended printed on the clipboard — from every tier, wrapped lines joined, no
  trailing spaces, also when the output scrolled in a region (apt with its progress line) or was moved by IL/DL. It
  needs the shell's marks (zsh and fish 4 by themselves; `fermactl shell-integration` for bash).
- **Reopen Closed Tab** (FR-TAB-3): Shift+Cmd+T (Shell → Reopen Closed Tab, `reopen_closed_tab` in `[keys]`) brings
  back the last tab closed in the window — its command in its folder, in its place, with its name; again for the one
  before. The output does not come back.
- **Close Other Tabs** (FR-TAB-3): in the palette, every other tab of the window closes; when work runs in any of them,
  one question names it first.

### Fixed

- **Output above a progress line stays in the history** (FR-VT-17): apt (over ssh) keeps its progress on the last row
  and scrolls the rest in a region from the first row; the lines leaving its top were lost — now they go to the
  history, as in Alacritty and Ghostty, and Copy Last Command Output gets them too. Scrolling such a region costs
  about what scrolling the whole screen does.

## [0.1.20] — 2026-12-14

### Added

- **Command palette** (FR-WIN-7): Cmd+/ opens a list of commands over the terminal, like the "/" list of agents, while
  "/" itself stays with the shell and its programs. An empty field lists what has no shortcut of its own — a new Claude
  Code tab in this folder, Rename Tab, Move Tab to New Window, Merge All Windows, the folder in Finder, its path, the
  folder in your editor, a pane of Settings — and the tabs of every window, those waiting for input first; typing finds
  every command, with its shortcut beside it. Cmd+P opens it at the search of tabs. Also Window → Commands… and the menu
  beside "+". The palette is drawn off the main thread and costs nothing while closed.

## [0.1.19] — 2026-12-14

### Changed

- A `fermactl new` tab opens in the frontmost window, not in the window where a tab was opened last (FR-TAB-14).

### Added

- Settings → Shell: where new tabs and new windows open — in the folder of the current tab, the home folder or a
  folder of your own, separately for tabs and for windows (`new_tab_dir`, `new_window_dir`). Defaults are as before.
  A folder of your own that is gone gives the home folder and a message with a Settings… button, once (FR-TAB-14).

### Fixed

- A new tab after `ssh` no longer takes the folder of the remote computer (or the one of the same name here): it opens
  where `ssh` runs. A network disk that does not answer no longer stops Ferma when a tab opens in a folder on it
  (FR-TAB-14).
- A program that prints a path on a network share in its output (OSC 7, e.g. `/net/<host>/…`) no longer makes a new tab
  reach that server: such a folder is taken only when the program is really in it (FR-TAB-14).

## [0.1.18] — 2026-12-10

### Changed

- A program's copy to the clipboard (OSC 52, as Claude Code copies a selection) no longer leaves a card that stays.
  Right after your own key, click or paste in the tab it is a word in the session line for a moment, "✓ Copied 3
  lines"; a copy you did not ask for gets a card that names the program and the tab, "claude in tab 2 (api agent)
  copied 3 lines", and goes by itself; copies in a row make one card (NFR-SEC-3). Settings → Notifications, or
  `clipboard_notice` in the file: a card every time, or nothing.

## [0.1.17] — 2026-12-10

### Added

- Cmd+← and Cmd+→ go to the start and the end of the line typed; Option+← and Option+→ (either Option) go a word left
  and right, in zsh words parted by spaces (FR-IN-12). In vim and other full-screen programs Cmd+← and Cmd+→ are Home
  and End. A key bound in your own `.zshrc`, `.bashrc` or `.inputrc` stays yours.

## [0.1.16] — 2026-12-10

### Changed

- A new release is told only by the message at the bottom of the window, no longer by a notification of macOS.
- The Updates box is gone from Settings → Notifications: Ferma always looks for a new release. `updates.check = false`
  in the settings file still turns the check off (no request to the network at all).

## [0.1.15] — 2026-12-10

### Added

- **Keep in Background for a tab**: Cmd+W (or ×) on a tab with work offers it next to Close and Cancel, as closing the
  window does. The tab leaves the window and goes on; the "in background" chip brings it back (FR-TAB-13).

### Fixed

- The light of the close button of a tab in the back is the round one of the tab in front, not a wide rectangle over its
  number.
- A tab dragged in the bar moved the whole window instead of moving among the tabs (out of full screen). Now it is
  lifted, outlined in a quiet colour of the theme, and follows the pointer, the others sliding aside (the window's
  only tab stays); taken out of the window, its copy follows the pointer.
- Tabs closed one after another under a pointer standing still: the tab that slid under it now shows its close button.
- A tab running a command that prints nothing (`sleep`) went between ● and ○: it stays ● while the command runs (by the
  shell's marks). Any command that ends in a tab in the back gets its ✓ (before, only one of 10 s or more did).

## [0.1.14] — 2026-12-10

### Changed

- **The tab bar is the title bar** (ADR-0020): one bar of 38 points with the window buttons in it, the tabs in the
  system font (centred, ⌘1…⌘9, the one in front in the terminal's colour), a button of all sessions of every window,
  "+" with a menu (New Tab, New Window), the chip of background sessions as a pill, "+N" for tabs that do not fit. About
  a row more for the terminal. A tab in the back marks a command that failed (▲) or a long one that ended (✓) until it
  is shown. The bar is layers of its own drawn off the main thread: a change of tabs or a hover draws no frame. A double
  click on the empty bar now does what System Settings say of a title bar (zoom or minimize) instead of opening a tab:
  "+" does that.

## [0.1.13] — 2026-12-10

### Changed

- **Messages are cards** (ADR-0019) over the terminal, above the session line, in place of the red bar over its last
  row: an icon and a colour for what kind of news it is (error, warning, security, offer, progress, done, info), a title,
  a text and buttons in the system font; they rise in and fade out by Core Animation, drawn off the main thread, with no
  frame of the terminal. Done and info go by themselves; Cmd+. closes the one in front. Each theme has its own colours
  for them. New: "Connected to fermad again" after a reconnection.

## [0.1.12] — 2026-12-09

### Fixed

- A click on the folder of the session line (FR-WIN-6) no longer mounts the shares of a host a program named: the
  folder may come from a program's output (OSC 7), and `/net/<host>`, a path that leads there through `..` or a
  symlink, a network disk or a file in iCloud is no longer opened (a beep). Copy Path works as before.

## [0.1.11] — 2026-12-09

### Added

- **The session line** under the terminal (FR-WIN-6, ADR-0018): the folder of the tab and its git branch on the left,
  the command running with its time and how the last one ended (✓ or ✗ with the code, how long) on the right, from the
  shell's marks. A click on the folder shows it in Finder, a right click copies it. It draws no frame and wakes nothing
  in idle; `status_line = false` or the settings window turns it off.
- **History search** (FR-HIS-6, ADR-0017): Cmd+F searches the whole history of the tab, the cold tier on disk included,
  as you type: matches on the screen are marked, the current one brighter, the bar says "3 of 120"; Enter and Cmd+G go
  to older matches, Shift+Enter and Cmd+Shift+G to newer ones, Esc closes. Without a capital letter the case does not
  matter (Cyrillic too); a word broken by the edge of the window is found. 1 GB of history in 0.7–1.2 s, `fermad`
  keeps its loop meanwhile ([hotkeys.md](docs/hotkeys.md#find-bar)).

## [0.1.10] — 2026-12-09

### Added

- `fermactl` is found by name in every tab of Ferma: the folder of Ferma's programs ends the `PATH` of a session. Agent
  hooks and the bash line of command marks work without setting `PATH`.

### Fixed

- bash before 5.1 (bash 3.2 of macOS) with `PROMPT_COMMAND` as an array marks commands too, not only prompts; sourcing
  `~/.bashrc` again in such a tab no longer leaves the `source` running for ever.
- `fermactl shell-integration fish` in fish 4 no longer marks every command a second time: fish 4 marks by itself, the
  line is needed in fish 3 only (docs/settings.md, "Shell integration").
- bash 5.1 and later with `PROMPT_COMMAND` as an array: commands are marked, not prompts only; an element added to the
  array after the integration line no longer turns an empty line and Ctrl+C into "failed commands". With bash-preexec
  and starship (or another command that sets PS1) in bash 5.1 and later prompts get their mark again.
- bash with an ERR trap: after a failed command it no longer goes off again at every prompt, and an empty line is no
  longer marked as a failed command.
- bash with direnv (mise and others that put their hook first): sourcing `~/.bashrc` again no longer adds
  their hook to `PROMPT_COMMAND` once more. With `PROMPT_COMMAND` set anew after the integration line by a command
  that leaves PS1 alone, prompts are still marked.
- bash 5.3: Ctrl+C during a slow prompt command or precmd function (bash-preexec) no longer turns the last command
  that went well into "Exit code 130".
- bash: `mkdir d && cd "$_"` works again, the mark trap no longer spoils `$_`; loops typed at the prompt run 2.5–3.5 times
  faster; sourcing `~/.bashrc` again with `PROMPT_COMMAND` set anew no longer takes the marks away nor leaves the `source`
  itself running for ever (with bash-preexec, which stops working when loaded again, prompts keep their marks where it works through the DEBUG trap).
- bash with an exported `PROMPT_COMMAND` (before the integration line or after it): shells started from a tab no
  longer say "_ferma_begin: command not found" at every prompt.
- bash-preexec: sourcing `~/.bashrc` again with `precmd_functions` set anew no longer takes the marks away; version 0.4
  is known, and its preexec in bash 3.2 runs before the command again. A direnv hook sourced before the integration
  line is no longer doubled when the file is sourced again.
- bash: a read-only `PROMPT_COMMAND` or `PS1` no longer gives an error in every tab; a `PROMPT_COMMAND` ending in a
  backslash or `\;` no longer breaks the marks; `shopt -s nocasematch` with `set -E` no longer hides the code of the
  command from prompt commands; bash 5.3 in POSIX mode (`set -o posix`) marks commands.
- bash: the mark of a command start no longer goes into the file a compound command writes (`for …; done > file`,
  `{ …; } > file`): it goes to the screen, and the row gets it.
- bash 4 and later: the integration line in a `~/.bashrc` read by `~/.bash_profile` no longer puts its own DEBUG trap in
  place of the user's.
- bash with `set -T` and a DEBUG trap of another program that calls ours: no extra mark of a command start before every
  prompt any more, and empty lines are no longer marked as failed (except with starship 1.27 and older loaded after
  the integration line, which runs our prompt commands inside a function of its own).

## [0.1.9] — 2026-12-09

### Added

- **What goes on in the background** (FR-TAB-13): a window kept in the background is told at the right end of the tab
  bar — "◆ 2 in background · 1 waiting"; a click lists its sessions, Open Here brings one into this window.
- **Command marks** (FR-HIS-8): Cmd+↑ and Cmd+↓ go to the previous and next command in the whole history; a bar
  beside each prompt is grey while the command runs, green when it ended well, red when it failed, and the pointer on it
  shows the exit code and how long it ran. zsh gets the marks by itself; bash and fish by one line,
  `fermactl shell-integration bash` (docs/settings.md, "Shell integration"). Off: `shell_integration = false`
  (Settings → Shell).
- **The Dock menu lists working and waiting sessions** of every window (FR-AG-9); a click shows the session. The same
  list can be in the menu bar: `menu_bar_icon = true` (Settings → Notifications).
- **Every shortcut and mouse action on one page**: [docs/hotkeys.md](docs/hotkeys.md).

### Fixed

- Start fermad pressed in two windows at once no longer connects one of them twice (with a second shell).
- After fermad crashed, a window kept in the background no longer tells of its lost sessions: the chip and the Dock
  menu leave it out once the windows give up on it (about 10 s), and once fermad is started again (Start fermad) it hears its tabs are gone and closes.
- A session started with `fermactl new` no longer goes into a window kept in the background when that window was the
  last one used: it goes to a window that shows something.

### Changed

- A window no longer draws a frame when only a session of another window changes its status: 11–13 frames in 10 s
  before, none now.

## [0.1.8] — 2026-12-08

### Added

- **Updates** (FR-UPD-1): at start and then once a day Ferma looks for a new release and offers it at the bottom of the
  window: Update or Skip This Version. Update downloads it, checks that Apple notarized it and that it is signed with the
  same Developer ID, and puts it in place; the tabs and their programs go on. Skip This Version is quiet until the next
  one. The check runs in a small program of its own at a low priority and is the only network request of Ferma;
  `updates.check = false` (Settings → Notifications) turns it off.

## [0.1.7] — 2026-12-08

### Added

- **A theme gallery** (FR-CFG-2): twelve themes in Settings → Appearance — Ferma Dark and Light, **Classic** (the colours
  of xterm: mc, dialog and other programs that paint backgrounds look as they were made to), Solarized, Dracula, Nord,
  Gruvbox, Tokyo Night, Catppuccin. Text of each keeps WCAG AA contrast.
- **Your own themes**: Import Theme… takes an iTerm2 colour preset (`.itermcolors`) or an Alacritty theme (`.toml`).
- `dark_theme` and `light_theme`: the themes `theme = "system"` takes. All of it in
  [docs/settings.md](docs/settings.md#themes).

## [0.1.6] — 2026-12-08

### Changed

- **Closing and quitting work as on a Mac** (FR-WIN-3). Cmd+Q quits Ferma and the window's close button closes the
  window with its tabs; when they would cut work short (a program, a job in the background, an agent) Ferma asks: end
  it, keep it running in the background, or cancel. Closing the last session quits Ferma, so no empty window or idle
  shell is left behind. All cases are in [README.md](README.md#closing-and-quitting).
- **A job in the background counts as work** (FR-TAB-3): closing a tab with `npm run dev &` asks first.

## [0.1.5] — 2026-12-08

### Changed

- **Faster start.** The window appears 15–30 ms sooner, on the same Mac sooner than Alacritty's and Ghostty's;
  the settings window opens about 60 ms sooner (NFR-PERF-8).

## [0.1.4] — 2026-12-07

### Added

- **Files open in their default app.** Cmd+click on a path opens the file in the app Finder would open it with, when
  that app only shows files (an editor or IDE, Preview, TextEdit and others) and its signature holds; otherwise, and
  for projects and files that run themselves, in the editor of the `editor` setting (FR-IN-11,
  [docs/settings.md](docs/settings.md#links-and-paths)).
- **Bell** (FR-VT-12). BEL flashes its tab for 0.4 s. The `bell_sound` setting (Settings → Notifications → Bell)
  plays the alert sound too, at most once a second and only in the window that shows the tab.
- **Clear messages in the window** (NFR-REL-5, NFR-REL-7). A message at the bottom of the window says what happened
  and what to do, with a button where one helps: start `fermad` again after it stopped, retry a history disk that
  failed or is full, open the storage settings, open a settings file with an error. A disk failure that happened
  while no window was open is told to the next one; a `fermad` of another version that refuses the window is named.

### Changed

- **Scrolling inside a region** (vim, less, tmux) is 6–10 times faster: 12–13 ms instead of 86–158 in vtebench, ahead
  of Alacritty (NFR-PERF-2).
- **Plain scrolling** of short lines: 13 ms instead of 40 in vtebench, ahead of Ghostty and Alacritty.
- **Colourful output** is 16–54% faster and **Unicode** text (CJK, emoji, combining marks) 23% faster in the core.

### Documentation

- [docs/baseline.md](docs/baseline.md): vtebench in Ferma, Alacritty, Ghostty, iTerm2, Warp and Terminal on the same
  Mac.

## [0.1.3] — 2026-12-07

### Added

- **Paths in the output** (FR-IN-11). Cmd+click on `src/term.rs:120:5` opens the file at that line and column in the
  editor of the new `editor` setting. Places printed by rustc and cargo, tsc, pytest, Python tracebacks, grep `-n`,
  git diff and Claude Code are recognised; relative paths are looked for from the folders of the program in front and
  of its shell. Templates for common editors and IDEs are in [docs/settings.md](docs/settings.md#links-and-paths).
- **URLs in the text** (FR-IN-10). Plain `http`, `https` and `mailto` addresses open with Cmd+click.
- While Cmd is held, the link under the pointer is underlined. Nothing is looked up on network file systems.

## [0.1.2] — 2026-12-07

### Added

- **Reflow** (FR-VT-13). Soft-wrapped lines of the screen and of the history in memory are laid out again when the
  window changes width; the cursor follows its text, and the text comes back whole when the window is wide again.

### Fixed

- Copying a wrapped line no longer puts a space before a wide character that did not fit at the end of a row.

## [0.1.1] — 2026-12-07

### Changed

- **Updates keep the sessions** (FR-SES-10). A newer Ferma hands every session to its own `fermad` without stopping
  it. Updating from 0.1.0 still needs `fermactl shutdown` first.
- **A lighter window at rest** (NFR-MEM-5): 36–40 MB instead of 48–50, one frame buffer instead of two after five
  seconds without frames.
- Monaco 12 is the default font.

## [0.1.0] — 2026-12-06

First public build.

### Added

- Sessions live in `fermad` and survive closing the window; several windows with tabs; `fermactl` lists, opens,
  attaches to and closes sessions.
- Agent statuses (working, waiting, idle) from the agent's hooks or from the output, with notifications and a Dock
  badge.
- History in three tiers with budgets in bytes: rows in memory, lz4 blocks in memory, zstd segments on disk.
- Settings window (Cmd+,) over `~/.config/ferma/config.toml`, applied without a restart.

[Unreleased]: https://github.com/efureev/rust-ferma/compare/v0.1.44...HEAD
[0.1.44]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.44
[0.1.43]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.43
[0.1.42]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.42
[0.1.41]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.41
[0.1.40]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.40
[0.1.39]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.39
[0.1.38]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.38
[0.1.37]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.37
[0.1.36]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.36
[0.1.35]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.35
[0.1.34]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.34
[0.1.33]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.33
[0.1.32]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.32
[0.1.31]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.31
[0.1.30]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.30
[0.1.29]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.29
[0.1.28]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.28
[0.1.27]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.27
[0.1.26]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.26
[0.1.25]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.25
[0.1.24]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.24
[0.1.23]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.23
[0.1.22]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.22
[0.1.21]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.21
[0.1.20]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.20
[0.1.19]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.19
[0.1.18]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.18
[0.1.17]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.17
[0.1.16]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.16
[0.1.15]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.15
[0.1.14]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.14
[0.1.13]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.13
[0.1.12]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.12
[0.1.11]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.11
[0.1.10]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.10
[0.1.9]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.9
[0.1.8]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.8
[0.1.7]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.7
[0.1.6]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.6
[0.1.5]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.5
[0.1.4]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.4
[0.1.3]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.3
[0.1.2]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.2
[0.1.1]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.1
[0.1.0]: https://github.com/efureev/rust-ferma/releases/tag/v0.1.0
