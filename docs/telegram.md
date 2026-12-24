# Messages on the phone

[Русский](telegram.ru.md) · **English**

A macOS notification is seen at the Mac alone. When you have walked away from it, Ferma can write to your phone: an agent waits
for you, all agents have stopped, a limit of the account is nearly used up or has reset (FR-AG-17, FR-AG-19).

For this Ferma runs a program that you name in its settings. For Telegram there is one ready, `ferma-telegram`: it writes
through a bot of your own (FR-AG-18). It is not a part of `Ferma.app`: Ferma itself goes to the network for updates alone
([ADR-0024](adr/0024-command-for-an-agent-that-waits.md)). [A program of your own](#a-program-of-your-own) can take the messages
anywhere else.

The messages only tell: you cannot answer the agent from Telegram.

## Setting it up

1. Make a bot: write `/newbot` to [@BotFather](https://t.me/BotFather) and copy the token it gives.
2. Build the program in the folder with the sources of Ferma ([what it takes](building.md#requirements)):
   `cargo install --path crates/ferma-telegram`.
3. `ferma-telegram setup`: paste the token (it is not shown), then open the link it prints and press Start. The link has a code
   for one use, so a stranger who finds the bot does not get your messages. "Ferma will write here…" comes to the chat.
4. Put the line it prints into `~/.config/ferma/config.toml`, above the first `[section]`, and switch to Ferma: it reads the
   file when it comes to the front.

   ```toml
   notifications.command = ["~/.cargo/bin/ferma-telegram"]
   ```

5. `ferma-telegram test` sends a message to try it.

An update of Ferma does not touch the program: do step 2 again after it, to have what is new in the messages.

## Settings

All four are in the same file, above the first `[section]`; the Settings window does not have them.

| Key | By default | What it is |
|---|---|---|
| `notifications.command` | `[]` | The program and its arguments; empty: nothing is sent |
| `notifications.command_after` | `60` | After how many seconds without you a message comes, 0.1–86400 |
| `notifications.command_after_question` | `0` | The same for ❓ and 💬, when the agent stands until you answer. 0: as `command_after` |
| `notifications.prefix` | `""` | Which Mac calls, "Home" say: it stands at the start of every message. Up to 24 characters, emoji too (see [Several Macs](#several-macs)) |

20 is a good time for a question: Claude Code in auto mode denies some requests by itself when nobody has answered for about two
minutes. But then a question that you read at the Mac for longer than that, and touch nothing, comes to the phone too. Codex does not
tell the end of its turn from a question: both are 💬.

`notifications.enabled` is about the notifications of macOS and changes nothing here.

## The messages

The first line is bold: a sign, your prefix, and the name of the tab or what has happened. The sign tells the kind:

| Sign | What has happened | Sound | What to do |
|---|---|---|---|
| ❓ | [An agent](#an-agent-waits) asks | yes | Answer: it stands still until you do |
| 💬 | An agent waits for input | yes | Write to it |
| ✅ | An agent has finished its turn | no | Read the answer when you have the time |
| ⚠️ | An error broke the turn off | no | The work is not done: tell the agent to go on; if a limit ran out, 🔄 tells when |
| 😴 | [All agents have stopped](#all-agents-have-stopped) | no | Nothing gets done until you come back |
| 📊 | [A limit is nearly used up](#a-limit-is-nearly-used-up) | no | Choose what the rest of it goes to |
| 🔄 | [A limit has reset](#a-limit-has-reset) | no | Tell the agents that it stopped to go on |

❓ 💬 ✅ ⚠️ are about one tab. 😴 📊 🔄 are about all agents of the Mac, and come once you have not touched any tab for
`notifications.command_after` seconds.

The messages are in English. A tab with Mute Tab sends none.

### An agent waits

```
✅ Home · Fix the build
Finished its turn
⏳ 1 background task still running
Context 91% · week 74%, resets 27 Dec 15:00
2 working, 1 more waiting
site · claude
```

**Why it came.** The agent has waited for you for `notifications.command_after` seconds, with a question for
`notifications.command_after_question`, and you have not seen it. If you open the
tab in that time, from a macOS notification or by yourself, or go back to the window that shows it, the message is called off,
however long you read. Scrolling, a search and copying in the tab call it off too. Typing begins the count anew: you may leave a
draft and go. If the tab was in front all along and you touch nothing, the message comes: Ferma cannot tell if you are at the
screen. Each wait is told once; the next question and the end of the next turn are new ones.

**What it says,** line by line. A line that has nothing to tell is left out.

- **The name of the tab:** the one you gave it (Rename Tab) or the title the agent set. Without either it is the folder and the
  agent, `site — codex`, with "~" for the home folder. The title of a shell is not used: it may have your user name or the line
  you typed.
- **What it waits for:** "Allow Bash", "Needs your answer", "Waiting for input" or "Finished its turn". A text the agent told
  with its status stands in place of the last two, 200 characters at most: Claude Code tells of the error that ended the turn
  and of a subagent that needs input, a script of yours whatever it gave `fermactl status waiting --message`.
- **⏳ What runs in the background:** commands and monitors the agent left when its turn ended ("1 shell" at the prompt of Claude
  Code). When one of them ends, the agent goes on by itself. Subagents are not counted here: while they work the tab does not
  wait for you, and a message comes only if one of them asks.
- **The context and the limits:** how full the context of the agent is, and how much of the account's limits is used, "5h" for
  the five hours and "week", with the time of the reset. Each is there from 70% on. A reset today is the time alone:
  "resets 19:00".
- **The other tabs with agents:** how many work and how many wait for you too. "😴 No agent is working, 1 more waiting": nobody
  works any more. A tab with Mute Tab is counted while it works, but not while it waits.
- **The folder and the agent,** in italics, without what the name of the tab tells already.

### All agents have stopped

```
😴 Home · All agents have stopped
2 waiting for you
```

**Why it came.** The last agent at work has stopped, and no message about a wait could tell you: it is in a tab with Mute Tab,
or it ended by itself. After a message that said "No agent is working" this one does not come; nor does it when no agent waits
for you, or you have looked at any tab since.

If the agents left something running in the background, the line with ⏳ is here too.

### A limit is nearly used up

```
📊 Home · Week limit is at 91%
Resets 27 Dec 15:00
2 working, 1 waiting
```

**Why it came.** 90% of a limit of the account is used: of the week, or of the five hours ("5-hour limit is at 92%"). It comes
once until that limit resets. A limit that has stopped an agent already is told by ⚠️ instead. With one account on several Macs
it may come from each of them where agents work.

### A limit has reset

```
🔄 Home · Week limit has reset
1 agent stopped because of it
```

**Why it came.** The limit ran out, an agent stopped because of it, and `notifications.command_after` seconds after the reset it
still stands. If the limit stopped nobody, or the agents have gone on already, there is no message. An agent in a tab with Mute
Tab is not counted. A Mac that slept through the reset sends it only after it wakes.

### Where the figures come from

Claude Code alone tells of background tasks, the context and the limits, through the hooks of Ferma: Install Agent Hooks… in the
palette ([README, Agents](../README.md#agents)). The context and the limits come through its status line, so Ferma does not know
them if you have set a status line of your own. Without the limits 📊 and 🔄 do not come.

That an agent works, 😴 takes from its own word alone, from hooks for one. One that only prints is counted among those that work,
but its silence sends no 😴.

## Several Macs

One bot can write to one chat from all of them: run `ferma-telegram setup` on each with the same token, one after another. So
that a message tells where it came from, give each Ferma a prefix of its own:

```toml
notifications.prefix = "Home"
```

Ferma never takes the name of the computer by itself: it often has yours in it. A settings file that is the same on all your
Macs gives them one prefix.

Whoever has the token can write to you as the bot and read what you write to it. For a Mac that others manage, one at work say,
make a bot of its own.

## What goes out

A chat with a bot is not end-to-end encrypted, and Telegram keeps it. What you see in the examples above goes there and nothing
else: your prefix, the name of the tab, what the agent waits for, the names of the folder and of the agent, the context and the
limits, how many tasks and agents there are.

The command an agent asks for, its question, its answer and what it runs in the background stay in Ferma.

The token and the number of the chat are in `~/.config/ferma/telegram.json`, which only you can read.

## A program of your own

`notifications.command` may be any program: one that sends mail or turns on a lamp in the room. Ferma runs it once for each
message and gives it one line of JSON on stdin:

```json
{"event":"wait","status":"turn-done","text":"finished its turn","title":"Fix the build","cwd":"/Users/me/work/site","agent":"claude","session":3,"run":"66352754ab08f-3c49","wait":7,"background":1,"context":91,"limits":{"five_hour":{"used":41,"resets":1798300800},"seven_day":{"used":74,"resets":1798376400}},"working":2,"waiting":1,"prefix":"Home"}
```

`title`, `text` and `prefix` are in every line, so a program that shows only these works for all messages:

| `event` | Message | `title` | `text` |
|---|---|---|---|
| `wait` | ❓ 💬 ✅ ⚠️ | the name of the tab | what the agent waits for: "finished its turn" |
| `all-stopped` | 😴 | "All agents have stopped" | "2 waiting for you" |
| `limit` | 📊 | "Week limit is at 91%" | "Resets 27 Dec 15:00", empty when the time is not known |
| `limit-reset` | 🔄 | "Week limit has reset" | "1 agent stopped because of it" |

About the tab that waits, with `wait` only:

- `status`: `asking` (it needs an answer), `waiting` (waits for input), `turn-done`.
- `cwd`: the folder, the whole path. It has your user name; `ferma-telegram` sends only the name of the last folder in it.
- `agent`: `null` for a script that tells its status itself (`fermactl status`).
- `session`: the number of the tab in `fermactl list`; `run`: the run of `fermad` the number is of, as another one counts anew;
  `wait`: the number of the wait, 0 when it cannot be answered from outside the tab.
- `context`: how full the context of the agent is, in percent; `null` when it is not known.

The figures:

- `background`: how many tasks run in the background, of this agent with `wait`, of all with `all-stopped`; 0 when there are
  none or the agent does not tell.
- `limits`: `five_hour` and `seven_day`, only those that are known and have not reset yet. `used` is percent, below 70 as well;
  `resets` is Unix time in seconds, 0 when the agent did not tell it.
- `working`, `waiting`: how many tabs with agents work and wait for you; with `wait`, without the tab the line is of.
- `limit`: which one it is, `five_hour` or `seven_day`; with `limit` and `limit-reset`.
- `stopped`: how many agents the limit stopped; with `limit-reset`.

What [stays in Ferma](#what-goes-out) is not in the line either, nor is the text of a terminal signal (OSC 9): there may be a
secret in it.

The program runs without a shell; for one write it out: `["/bin/sh", "-c", "…"]`. `~/` at the start of its path is the home
folder. What it prints to stderr, and its end with an error, go to the [log](#when-nothing-comes).

## When nothing comes

`~/Library/Logs/Ferma/fermad.log` has a line "running …ferma-telegram" for each message, and the error after it.

**No such line:** Ferma had nothing to tell, or does not know whom to run.

- You have opened the tab or typed in it, or the agent went on or ended before the time came.
- The tab is muted: 🔕 stands before its title. Unmute Tab brings the messages back.
- There is no agent in the tab. The bell (BEL) of a plain shell calls nobody; a script does once it tells its status with
  `fermactl status`.
- Ferma has not read the setting: it stands below a `[section]`, or Ferma has not come to the front since.
- There is nothing about the limits when Ferma does not know them: [where the figures come from](#where-the-figures-come-from).

**The line is there, the message is not:**

- `ferma-telegram test` says what is wrong: no bot is connected, the bot was blocked, the token was revoked.
- Without the network the program tries for about a minute and gives up; that message does not come later. The same message
  twice: the connection broke before Telegram answered.

**During setup:**

- "another program reads the messages of this bot": a bot has one reader. Stop the other one (a Telegram channel of Claude Code,
  for one) until setup is done; sending does not get in its way.
- What was written to the bot and nobody has read yet is gone after setup.
