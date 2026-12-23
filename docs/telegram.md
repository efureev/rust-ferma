# Messages in Telegram

[Русский](telegram.ru.md) · **English**

`ferma-telegram` writes to you in Telegram when an agent in Ferma has waited for you for a minute: it asks, waits for input or has
finished (FR-AG-18). It is not a part of `Ferma.app`: Ferma itself goes to the network for updates alone, and runs the command you
named ([ADR-0024](adr/0024-command-for-an-agent-that-waits.md)).

## Setting it up

1. Make a bot: write `/newbot` to [@BotFather](https://t.me/BotFather) and copy the token it gives.
2. Build the program from the sources of Ferma: `cargo install --path crates/ferma-telegram`.
3. `ferma-telegram setup`: paste the token (it is not shown), then open the link it prints and press Start. The link has a code for
   one use, so a stranger who finds the bot does not get your messages. "Ferma will write here…" comes to the chat.
4. Put the line it prints into `~/.config/ferma/config.toml`, above the first `[section]`:

   ```toml
   notifications.command = ["~/.cargo/bin/ferma-telegram"]
   ```

   Ferma reads the file when it comes to the front. How long to wait is `notifications.command_after`
   ([settings](settings.md#a-message-away-from-the-mac)).

`ferma-telegram test` sends a message to try it.

## What it looks like

```
✅ Home · Fix the build
Finished its turn
⏳ 1 background task still running
site · claude
```

The sign tells the kind: ❓ asks, 💬 waits for input, ✅ has finished, ⚠️ an error broke the turn off. ⏳ is there when the agent left
something running in the background: it will go on by itself when that ends. Claude Code alone tells of it.

## Several Macs

One bot can write to one chat from all of them: run `ferma-telegram setup` on each with the same token, one after another. So that a
message tells where it came from, give each Ferma a prefix in its `config.toml`, above the first `[section]`:

```toml
notifications.prefix = "Home"
```

The first line is then "Home · Fix the build". Up to 24 characters, emoji too.

Whoever has the token can write to you as the bot and read what you write to it. For a Mac that others manage, one at work say, make a
bot of its own.

## What goes out

A chat with a bot is not end-to-end encrypted, and Telegram keeps it. A message has:

- `notifications.prefix`, if you set it;
- the name of the tab. It is often the title the agent gave the conversation; a name of your own (Rename Tab) goes instead of it,
  and without either the folder and the agent, "~" for the home folder;
- "Allow Bash", "needs your answer", "waiting for input" or "finished its turn". A text the agent told with its status goes in their
  place, 200 characters at most: Claude Code tells of an error that ended the turn and of an agent behind that needs input, a script of
  yours whatever it gave `fermactl status waiting --message`;
- how many tasks run in the background, without what they are;
- the name of the folder and of the agent.

The command an agent asks for, its question and its answer stay in Ferma.

The token and the number of the chat are in `~/.config/ferma/telegram.json`, which only you can read.

## When nothing comes

- `ferma-telegram test` says what is wrong: no bot is connected, the bot was blocked, the token was revoked.
- `~/Library/Logs/Ferma/fermad.log` has a line "running …ferma-telegram" for each message, and the error after it.
- "another program reads the messages of this bot" during setup: a bot has one reader. Stop the other one (a Telegram channel of Claude
  Code, for one) until setup is done; sending does not get in its way.
- Without the network it tries for about a minute and gives up; that message does not come later. The same message twice: the
  connection broke before Telegram answered.
- What was written to the bot and nobody has read yet is gone after setup.

You cannot answer the agent from Telegram.
