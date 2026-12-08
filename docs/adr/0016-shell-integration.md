# ADR-0016. Command marks: OSC 133 in the row, zsh by itself

[Русский](0016-shell-integration.ru.md) · **English**

Status: accepted, 2026-12-08. Refines FR-HIS-8.

## Context
FR-HIS-8 asks for jumps between prompts by OSC 133 marks. A shell prints them only when told to: zsh, bash and fish
print none by themselves (fish 4 marks its prompt only). The marks must cost no memory beyond the history budget,
reach rows in the warm and cold tiers, survive a hand-over to a new `fermad` (FR-SES-10), and wake nothing.

## Decision
- **Where a mark lives.** Four bits of the row's flag byte: *prompt* (OSC 133;A started a prompt on this row),
  *running* (133;C: the command typed after it started), *done* and *failed* (133;D, with its exit code, ended it).
  The byte already goes with the row everywhere: into the warm and cold tiers (the record's flags) and to the window
  in `Screen`. In a reflow a mark goes with the first cell of its row, so a prompt that started on a row continuing a
  wrapped line stays on its line. C and D land on the nearest prompt row above the cursor that has no result yet, on
  the screen or in hot history; a prompt already in the warm tier keeps what it had. A row erased whole (ED, RIS,
  DECALN) loses its marks: what is printed there next is another command. The cursor's row keeps them under ED 0 and
  ED 1, with which shells redraw a prompt; prompts erased above or below the prompt being drawn (from its A to its
  C, found again from the rows after a reflow or a restore) when it is on the cursor's row were older ones (a shell
  drew its prompt at the top and erased the rest). When the newest prompts were erased (ED 2, RIS,
  DECALN, or ED 0 and ED 1 without a prompt on the cursor's row), C and D mark nothing until the next A: the prompt of
  that command is gone, and an older one must not get its result. `fermad` drops the records of erased prompts,
  older or newest. An A that comes while a full row waits to wrap marks the row the prompt's first character goes to;
  `fermad` counts it from its A. Both states travel in the terminal's snapshot (format 2; format 1 is read).
- **Finding a prompt.** The history keeps the absolute numbers of its prompt rows in order: 8 bytes a prompt,
  counted in `warm_bytes`, at most 1/64 of the warm budget (16 Ki prompts for 8 MB), the oldest dropped first.
  Rows with a mark and nothing else compress to almost nothing, so without the limit the index would grow with
  output. A jump is a binary search, and no block is read for it. The numbers go to a new `fermad` with the history
  (its part of the hand-over state is format 2 now; format 1 is read without them). A jump counts from what the
  window shows now, rows that came after its last frame included.
- **Exit code and duration.** `fermad` notes them (for a running command, how long it has run so far) for prompts
  still on the screen or in hot history; the window asks for them (`CommandInfo`) only when the pointer rests on a
  mark, once a row, and drops the tooltip when another row comes under the pointer (output, scrolling, another tab). They are not handed over.
- **Getting the marks.** zsh, the shell of macOS, gets them by itself: a session's default shell starts with
  `ZDOTDIR` at Ferma's folder `~/Library/Application Support/Ferma/shell-<version>` (0700, the owner of the home
  folder only), whose `.zshenv` puts the user's `ZDOTDIR` back at once and reads their `.zshenv`; zsh then reads
  `.zprofile`, `.zshrc` and `.zlogin` of the user as always. The folder is checked and written again for every
  new session: a `ZDOTDIR` without its `.zshenv` would make zsh skip the user's files. It is not in the temporary
  folder, whose files macOS deletes after three days. Hooks go through `add-zsh-hook`. bash and fish get the marks
  by hand (`fermactl shell-integration bash|fish`). In bash A is in `PS1`, since bash writes its job notices after
  the prompt commands: our last prompt command puts it there when it runs after every other one; when one was added
  after it, A goes out at once for that prompt and ours moves to the end. C comes from the hooks of bash-preexec, taken
  at once when it was loaded before and at the first prompt when after, else from a DEBUG trap of its own and two prompt commands on the first and last lines of
  `PROMPT_COMMAND`. Those lines go back to the ends at a prompt when something was added after them; the text of the
  other prompt commands is left as it is (where ours stood inside it, a command that passes the code on), and the code
  of the command reaches them as it was. With a DEBUG trap of another program bash marks
  prompts only. `shell_integration = false` turns
  the automatic way off. The scripts have no `return` at the top: in an `eval` it would end the user's file.
- **Keys.** Cmd+↑ and Cmd+↓ go to the previous and next prompt (`PromptJump`); past the last one the view follows
  the output again. The mark is a bar in the left padding: grey while the command runs, green when it ended well, red
  when it failed; a prompt still waiting for a command has none.

## Consequences
Marks add no memory per row and no work per printed byte; a jump into the cold tier reads only the block it lands in.
A command whose prompt has gone to the warm tier while it ran keeps its running mark and gets no result. After a
reflow to a wider window and back, a prompt that started inside a wrapped line has its mark on the first row of that
line. A `ZDOTDIR` set in `/etc/zshenv` wins: zsh then reads the user's files only, as always, and gets no marks by
itself. A prompt theme that empties `precmd_functions` loses the marks, as in other terminals; it can source the
script again. In bash a command in a subshell of its own, `( … )`, gets no mark: the DEBUG trap does not see it. In bash 3.2 a
key bound with `bind -x` looks like a command to the trap (bash 4 tells it by `READLINE_POINT`): the empty line
after such a key gets a mark.
