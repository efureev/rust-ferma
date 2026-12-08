# ADR-0016. Command marks: OSC 133 in the row, zsh by itself

[Русский](0016-shell-integration.ru.md) · **English**

Status: accepted, 2026-12-08. Refines FR-HIS-8.

## Context
FR-HIS-8 asks for jumps between prompts by OSC 133 marks. A shell prints them only when told to: zsh, bash and fish
print none by themselves (fish 4 marks its prompt only). The marks must cost no memory beyond the history budget,
reach rows in the warm and cold tiers, survive a hand-over to a new `fermad` (FR-SES-10), and wake nothing.

## Decision
- **Where a mark lives.** Four bits of the row's flag byte: *prompt* (OSC 133;A started a prompt on this row),
  *running* (133;C: the command typed after it started), *done* and *failed* (133;D, with its exit code, ended it). The byte already goes with the
  row everywhere: through reflow, into the warm and cold tiers (the record's flags) and to the window in `Screen`.
  C and D land on the nearest prompt row above the cursor that has no result yet, on the screen or in hot history; a
  prompt already in the warm tier keeps none.
- **Finding a prompt.** The history keeps the absolute numbers of its prompt rows in order (8 bytes a prompt,
  counted in `warm_bytes`); a jump is a binary search, and no block is read for it. The numbers go to a new
  `fermad` with the history (its part of the hand-over state is format 2 now; format 1 is read without them).
- **Exit code and duration.** `fermad` notes them (for a running command, how long it has run so far) for prompts
  still on the screen or in hot history; the window asks
  for them (`CommandInfo`) only when the pointer rests on a mark. They are not handed over.
- **Getting the marks.** zsh, the shell of macOS, gets them by itself: a session's default shell starts with
  `ZDOTDIR` at Ferma's folder in the per-user temporary folder (`ferma-shell-<version>`, 0700, ours only), whose
  `.zshenv` puts the user's `ZDOTDIR` back at once and reads their `.zshenv`; zsh then reads `.zprofile`, `.zshrc`
  and `.zlogin` of the user as always. Hooks go through `add-zsh-hook`. bash and fish get them by hand
  (`fermactl shell-integration bash|fish`), and `shell_integration = false` turns the automatic way off.
- **Keys.** Cmd+↑ and Cmd+↓ go to the previous and next prompt (`PromptJump`); past the last one the view follows
  the output again. The mark is a bar in the left padding: grey while the command runs, green when it ended well, red
  when it failed; a prompt still waiting for a command has none.

## Consequences
Marks add no memory per row and no work per printed byte; a jump into the cold tier reads only the block it lands in.
A command whose prompt has gone to the warm tier while it ran keeps its running mark and gets no result. A `ZDOTDIR`
set in `/etc/zshenv` wins: zsh then reads the user's files only, as always, and gets no marks by itself. A prompt
theme that empties `precmd_functions` loses the marks, as in other terminals; it can source the script again. bash
has no hook before a command (3.2 of macOS): its commands get no running mark and no duration, and an empty line also
counts as a command that ended well.
