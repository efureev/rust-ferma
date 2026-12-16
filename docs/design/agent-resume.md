# Continuing a conversation with an agent — specification

**English** · [Русский](agent-resume.ru.md)

Status: specification and design approved 2026-12-16, with the options D-1…D-5. The requirements are in docs/tz.md
(FR-AG-11, AT-12).

## 1. What the user gets

A pinned tab comes back after a restart with its history, but the conversation with Claude Code in it has to be found by
hand: `claude --resume`, a list, a choice. Now the tab remembers which conversation was cut short in it and offers to go on.
Pressing Enter is all that is left.

![A tab where Claude was started from the shell, and a tab opened with Claude](../img/agent-resume-tabs.png)

- **`claude` was typed into a shell.** The command is already on the line and not run. Enter goes on with the conversation;
  not wanted, it is erased as any line (Ctrl+U) and work goes on.
- **The tab was opened with Claude** (`fermactl new -- claude`). It waits for Enter, as now, and shows what it will run. A new
  conversation instead of that one: Restart Tab Command in the menu of the tab.

### What we do not do

- **Nothing starts by itself.** Ten tabs after a restart do not bring up ten agents: that is their memory, and going on with a
  long conversation costs tokens.
- We neither read nor copy conversations: Ferma has the number only, Claude Code keeps the conversation.
- Other agents (Codex, Gemini) come later. The name of the agent is kept beside the number, so the format will not change.
- Tabs that are not pinned do not come back after a quit, as now. That is another item of the roadmap.

## 2. What there is now

| Found | What it means |
|---|---|
| Ferma's hooks on `Stop` and `Notification` already get Claude Code's JSON with `session_id` in it | The number of the conversation arrives today and `fermactl` drops it. The hooks installed already will do |
| The `UserPromptSubmit` hook does not read the JSON | A conversation cut short in its first turn is not remembered until the hooks are updated |
| A tab asleep with a command of its own waits for Enter | Only what Enter runs changes |
| A tab with a shell starts the shell by itself | We have to know when it is ready to take a line |

What the documentation of Claude Code promises (checked 2026-12-16, version 2.1.346):

- `claude --resume <number>` works from any folder; the permission mode and the model are restored, except
  `bypassPermissions`.
- Conversations are kept for 30 days (`cleanupPeriodDays`). A number that is not there: “No conversation found with session
  ID”.
- Two processes with one conversation write to one file, and messages may be lost.

What it does not say, checked with the real Claude Code 2.1.346 (2026-12-16, `fermad` 0.1.24, an empty folder):

| What was done | The number and the event |
|---|---|
| `/compact`, `--resume` | The same number |
| `/clear` | `SessionEnd` with the reason `clear`, then a new number |
| `/exit` | `SessionEnd`, reason `prompt_input_exit` |
| Ferma ended the tab | `SessionEnd`, reason `other`: it comes after the tab was saved |
| `claude -p` from a command of the agent | A number and a `SessionEnd` of its own, but from another process |
| `--resume` with an unknown number | “No conversation found with session ID: …”, exit code 1 |

## 3. The ways considered

| Way | For | Against |
|---|---|---|
| **A. The number from the hooks (chosen)** | Exact: the agent itself names it. The hooks are there already | Does not work without hooks |
| B. `claude --continue`: the last conversation in the folder | Needs no number | With two agents in one folder it goes on with the wrong one |
| C. Looking for the conversation in `~/.claude/projects` | Works without hooks | The format is internal and changes; it is reading somebody else's data |
| D. Starting `claude --session-id` with a number of ours | The number is known beforehand | Only for a command of the tab's own, not one typed into a shell |

## 4. Behaviour

### 4.1 Which conversation a tab remembers

The last one that was **cut short** in it: the agent worked or waited for an answer, and the tab, Ferma or the Mac went away.

| What happened | The conversation |
|---|---|
| The agent took a prompt or ended a turn | Its number is remembered, the one before is forgotten |
| `/exit`, Ctrl+D, `/clear`, `/resume` to another | Forgotten: the user ended it. The new one is remembered with its first prompt |
| Cmd+Q, a restart, a crash, `kill`, the agent itself crashed | Stays |
| An update of Ferma | Stays, the agent goes on |
| The same conversation went on in another tab | Moves there: two processes in one conversation lose messages |
| Cmd+K, `clear` | Stays: the output is erased, not the conversation |
| The pinned tab was closed, or unpinned and closed | Goes with the tab |

An agent started inside an agent (`claude -p` from one of its commands) does not count: there is another agent among the
ancestors of its process. It changes neither the conversation nor the status of the tab. Today the end of such a run makes the
tab “idle” while the main agent still works. The foreground of the terminal cannot tell it: an agent in tmux is not in ours.

### 4.2 A tab with a shell

- The shell starts as now. Once it is ready to take a line, Ferma types the command **without Enter**. The shell says so
  itself: it turns the paste mode on (DECSET 2004), as zsh, fish and bash 5.1+ do. There is no timer.
- The user began to type before that, or a program started in the shell at once: nothing is typed.
- Another shell (bash 3.2 of macOS, sh) does not say when it is ready: a line under the rule shows the whole command,
  `To continue: claude --resume 3f2a9c1e-…`.
- Looked at and closed with nothing typed, the tab is as it was, and next time the command is there again.
- Another command was run: it does not appear by itself any more, and stays in the menu of the tab (4.4).

### 4.3 A tab with a command of its own

- It applies when the program of the tab is `claude` (the file name, any path). A wrapper such as `sh -c '…claude…'` waits for
  Enter and runs its own command, as now.
- Enter runs `claude --resume <number>` with the flags the tab had: those the documentation says to pass again (`--add-dir`,
  `--mcp-config`, `--settings`, `--allowedTools` and the like), and the permission mode if one was given. The conversation
  remembers its model. Anything else, **the first prompt on the command line** included, is not passed: it would reach the agent
  a second time. A tab with `claude -p` continues nothing.
- The hint shows the very command that will run; the number in it is cut to its first eight characters.
- It could not go on (the conversation was deleted for its age): the answer of Claude Code stays on the screen, the number is
  forgotten, and the next Enter runs the command of the tab anew. Could not: it exited with an error before any event of the
  agent.
- The folder is gone: it does not start, as Restart Tab Command does not.

### 4.4 The menu and `fermactl`

- **Continue Conversation** in the menu of a tab and in the palette, while the tab remembers a conversation and no agent runs in
  it. In a tab with a shell it types the command, when the shell waits for input; in one with a command of its own it runs it.
  It works in a tab that is not pinned too: the agent crashed and the conversation is whole.
- `fermactl list --json`: the field `conversation`. The plain `list` does not change.

![Continue Conversation in the menu of a tab](../img/agent-resume-menu.png)

### 4.5 The other cases

![Old bash, flags, a deleted conversation, /exit, the light theme](../img/agent-resume-cases.png)

Nothing is new in the window but one item of a menu: all the rest is text in the terminal, in the colours of the theme.

## 5. Security

- Only a UUID is taken (8-4-4-4-12 hexadecimal digits). Any other text is dropped whole: nothing but a number can get onto the
  line of the shell.
- The number comes only through the socket of `fermad`, from the same user. The output of a program, over `ssh` too, cannot set
  it.
- Ferma does not press Enter for the user and does not add `--dangerously-skip-permissions`. That one stays only when it was in
  the command of the tab itself, and the hint shows it.

## 6. How it is built

- **`fermactl`:** `status … --hook` takes `session_id` and `reason` from the JSON and finds out which process of the agent
  called it. The hooks `UserPromptSubmit` and `SessionEnd` get `--hook`; Install Agent Hooks… run once more updates the old ones.
  With the old ones the number is remembered at the end of the first turn, and any `SessionEnd` while the tab lives forgets it.
  Nothing goes to stdout: for `UserPromptSubmit` Claude Code gives it to the agent as text.
- **Protocol 27:** the messages “the conversation of a tab” (agent, number) and “go on”; in `SessionInfo`, the number and whether
  it can go on now.
- **On disk:** the agent and the number (about 50 bytes a tab) are added at the end of `tabs.state` and `screen.state`. The format
  stays: Ferma 0.1.24 does not read the end and shows pinned tabs as before.
- **The hand-over of an update:** FRMD 5.

## 7. Requirements

| ID | Requirement | Limit |
|---|---|---|
| FR-AG-11 | All of section 4 | — |
| NFR-IDLE-5 | A tab that remembers a conversation, at rest | 0 wakeups, as one asleep |
| NFR-MEM-10 | A tab asleep with a conversation, in `fermad` | ≤ 2 KiB, as now |
| NFR-PERF-13 | Opening a tab asleep with a conversation | Its history is on the screen no later than without one |
| — | The hook of every prompt | At most 1 ms longer than now |

**AT-12.** Three pinned tabs: `claude` typed into a shell; `claude "the first prompt" --add-dir ~/lib` as a command of its own;
a `claude` left with `/exit`. The first two have had a turn at least. Restart the Mac. In the first the command is on the line
and Enter goes on with the same conversation. In the second Enter goes on with it, with `--add-dir` and without the first
prompt again. The third opens an ordinary shell.

## 8. Decisions (approved 2026-12-16)

| No. | Question | Decided |
|---|---|---|
| D-1 | A tab with a shell: type the command, show a card with a button, or run it at once | Typed without Enter: it shows what will run, and declining costs nothing |
| D-2 | A conversation ended with `/exit` | Not offered |
| D-3 | Declined (another command was run) | Does not appear by itself any more, stays in the menu |
| D-4 | The flags of a command of the tab's own | The known ones stay, the first prompt is not repeated |
| D-5 | ⇧⌘T of a tab closed during a conversation | In the first version as now: the command runs anew |
