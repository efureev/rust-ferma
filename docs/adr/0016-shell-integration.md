# ADR-0016. Command marks: OSC 133 in the row, zsh by itself

[Русский](0016-shell-integration.ru.md) · **English**

Status: accepted, 2026-12-08. Refines FR-HIS-8.

## Context
FR-HIS-8 asks for jumps between prompts by OSC 133 marks. zsh and bash print them only when told to; fish 4
prints A, C and D by itself. The marks must cost no memory beyond the history budget,
reach rows in the warm and cold tiers, survive a hand-over to a new `fermad` (FR-SES-10), and wake nothing.

## Decision
- **Where a mark lives.** Four bits of the row's flag byte: *prompt* (OSC 133;A started a prompt on this row),
  *running* (133;C: the command typed after it started), *done* and *failed* (133;D, with its exit code, ended it).
  The byte already goes with the row everywhere: into the warm and cold tiers (the record's flags) and to the window
  in `Screen`. In a reflow a mark goes with the first cell of its row, so a prompt that started on a row continuing a
  wrapped line stays on its line. An A that comes while a full row waits to wrap marks the row the prompt's first
  character goes to.
- **Which prompt C and D mark.** Only the prompt of the latest A of that screen (the primary and the alternate one
  each have theirs). Which one it is, is the last bit of the flag byte (128), *current*, that only the core sees: it goes
  with the row when lines scroll in a region, are inserted or deleted, or are laid out again. Without one — its A
  never came, it was erased, it went to the warm tier — they mark nothing rather than an older prompt. A row erased whole (ED, RIS,
  DECALN) loses its marks: what is printed there next is another command. The cursor's row keeps them under ED 0 and
  ED 1, with which shells redraw a prompt. Prompts erased with the current one were the newest; erased while it stays,
  older ones (a shell drew its prompt at the top and erased the rest); `fermad` drops the records of erased prompts
  either way. The current prompt travels in the terminal's snapshot with the flags, a prompt waiting for its row in
  a byte of its own (format 3; formats 1 and 2 are read: there the newest prompt row is the current one, unless format
  2 tells it was erased).
- **Finding a prompt.** The history keeps the absolute numbers of its prompt rows in order: 8 bytes a prompt,
  counted in `warm_bytes`, at most 1/64 of the warm budget (16 Ki prompts for 8 MB), the oldest dropped first.
  Rows with a mark and nothing else compress to almost nothing, so without the limit the index would grow with
  output. A jump is a binary search, and no block is read for it. The numbers go to a new `fermad` with the history
  (its part of the hand-over state is format 2 now; format 1 is read without them). A jump counts from what the
  window shows now, rows that came after its last frame included.
- **Exit code and duration.** `fermad` notes them (for a running command, how long it has run so far) for prompts
  still on the screen or in hot history; the window asks for them (`CommandInfo`) only when the pointer rests on a
  mark, once a row, and drops the tooltip when another row comes under the pointer (output, scrolling, another tab).
  They are not handed over.
- **zsh.** zsh, the shell of macOS, gets the marks by itself: a session's default shell starts with `ZDOTDIR` at
  Ferma's folder `~/Library/Application Support/Ferma/shell-<version>` (0700, the owner of the home folder only),
  whose `.zshenv` puts the user's `ZDOTDIR` back at once and reads their `.zshenv`; zsh then reads `.zprofile`,
  `.zshrc` and `.zlogin` of the user as always. The folder is checked and written again for every new session: a
  `ZDOTDIR` without its `.zshenv` would make zsh skip the user's files. It is not in the temporary folder, whose
  files macOS deletes after three days. Hooks go through `add-zsh-hook`. `shell_integration = false` turns this off.
- **fish 4** marks by itself: A with `click_events=1`, B, C with `cmdline_url=…`, D with the code, ST at the end. The core
  reads only the first letter, so the parameters are no trouble. The fish script (`fermactl shell-integration fish`)
  then stays quiet, or every command would be marked twice, and works only in fish 3 or with fish's marks turned off
  (`no-mark-prompt`, there from fish 4.0.6; in 4.0.0–4.0.5 fish's marks cannot be turned off): hooks `fish_prompt`,
  `fish_preexec`, `fish_postexec`.
- **bash** adds the marks by hand (`fermactl shell-integration bash`). bash has no hook before a
  command (3.2 of macOS), so C comes from the hooks of bash-preexec when it is loaded (before the eval, or after it
  from the first prompt on; our line goes into its `PROMPT_COMMAND` from our precmd function, after it installed
  itself), else from a DEBUG trap of its own and two prompt commands on the first and last lines of
  `PROMPT_COMMAND`, between which the trap stays quiet; in bash 5.1 and later with an array, at the start of its first
  element and as its last one. Our first line is joined to the commands of others after it by `;`: programs that put
  their hook first with a `;` (direnv, mise) look for `;hook;` and would add it again at every source of
  their file. If PROMPT_COMMAND is set anew after the integration line, none of our commands are in it, but A is in
  `PS1` from the integration on: prompts are marked, unless the new command sets `PS1` itself (`__git_ps1` with two
  arguments does); then there are no marks at all. Our lines have the form `_ferma_begin && _ferma_pass`: the code of the command reaches the prompt
  commands after them, and an ERR trap of the user does not go off on the first command of an `&&` list (with a plain
  call it would after every failed command, and what it prints would pass for a typed command). A is in `PS1`, since bash writes its job notices after the
  prompt commands; our last prompt command puts it there (with bash-preexec, a line of ours before its last one). A is
  never printed at once: a command that runs after ours may print, and A would mark the row above the prompt. When
  a prompt command was added after ours, ours go back to the ends; the text of the other
  prompt commands stays as it is (where a word of ours stood among them, a command that passes the code on), and the
  code of the command reaches them as it was (0 under `set -e`, where another code would end the shell). Every
  variable is read with a default for `set -u`. With a DEBUG trap of another program bash marks prompts only; it goes off on our commands at the end
  of `PROMPT_COMMAND` too (a title from `$BASH_COMMAND` shows `_ferma_pass`); the settings say how to skip them. Our
  trap is `_ferma_trap "$_"`: a function first and not `[[`, since starship up to 1.18 in bash before 4.4 calls the
  first word of the trap it finds on its own; its check of `_ferma_ready` keeps a loop typed at the prompt quick (a
  function call per command costs about 2.5 µs). The
  scripts have no `return` at the top: in an `eval` it would end the user's file.
- **Keys.** Cmd+↑ and Cmd+↓ go to the previous and next prompt (`PromptJump`); past the last one the view follows
  the output again. The mark is a bar in the left padding: grey while the command runs, green when it ended well, red
  when it failed; a prompt still waiting for a command has none.

## Consequences
Marks add no memory per row and no work per printed byte; a jump into the cold tier reads only the block it lands in.
A command whose prompt has gone to the warm tier while it ran keeps its running mark and gets no result. After a
reflow to a wider window and back, a prompt that started inside a wrapped line has its mark on the first row of that
line. A `ZDOTDIR` set in `/etc/zshenv` wins: zsh then reads the user's files only, as always, and gets no marks by
itself. A prompt theme that empties `precmd_functions` loses the marks, as in other terminals; it can source the
script again. In bash a command in a subshell of its own, `( … )`, gets no mark: the DEBUG trap does not see it; nor does it see a function defined at the command line. A signal trap of the user
(WINCH, USR1) that goes off at the prompt runs as a command, and the DEBUG trap takes it for a typed one: the next
empty line comes out as a "command that went well". C from `PS0` (bash 4.4 and later) in place of the DEBUG trap would
solve it; that is work of its own. In bash 3.2 the DEBUG trap spoils `PIPESTATUS`, as bash-preexec's does; prompt commands after our line, in any bash,
see the `PIPESTATUS` of our line: `$?` is handed on, `PIPESTATUS` is not (it could go into `BP_PIPESTATUS`, which
starship reads, but that name is someone else's). With no commands of bash-preexec in `PROMPT_COMMAND` (sourced again,
it left at once, and the file set `PROMPT_COMMAND` anew) our own lines work. When the prompt commands of others are
one complete line, our last command goes on it after a `;`, else a direnv hook sourced before the integration line
would stand before a line break and not be found. The lists of bash-preexec are checked by what is in them: a file
sourced again may have set them anew. bash-preexec 0.4 is known by `__bp_imported`. `PROMPT_COMMAND` set anew at the
command line takes our commands out: that command gets no result, and only prompts are marked after it. A read-only `PROMPT_COMMAND` is left alone: A in `PS1`, prompts. Commands bash 5.3 runs in the shell itself while
drawing the prompt (`${ …; }` and `${| …; }` in PS1) are taken by the DEBUG trap for a typed one: an empty line comes
out as a command. Telling them by output not to the terminal (as bash-preexec does) would lose the marks of a session
logged through `tee`. C from `PS0` solves it. For a compound command with a redirection (`for …; done > file`,
`{ …; } > file 2>&1`) the trap goes off with the redirection in place: C then goes to stdout only when that is the
terminal, or the pipe stderr goes to as well while the shell's own output at the prompt is a pipe (a session sent
through `tee` as a whole; a pipe of the command's own, `> >(…)` or a FIFO, is not); else to stderr when that is the
terminal or the pipe of such a session; else to
`/dev/tty`: the mark does not land in the user's file. Except in a session sent through `tee` as a whole, when the
command sends both stdout and stderr (`> >(…) 2>&1`), or stderr alone, to a pipe of its own: the script does not know
which pipe the session's own is (only a duplicate of the descriptor, bash 4.1+, could remember it), and C goes there.
D goes to stdout: in a session that sends only stdout through `tee` while bash prints PS1 to stderr, the A of the next
prompt can overtake D, and the result lands on the wrong row (so it was in 0.1.9 too). `_ferma_marks` holds the version of the script: a tab that
outlived an update of Ferma defines the functions anew when it sources the new script, and replaces the trap of 0.1.9
(`_ferma_debug`) with ours at the first prompt (bash 3.2 would put it back after `source`); with bash-preexec
`_ferma_debug` itself does it when the trap of 0.1.9 calls it directly (bash 4 and later). The deferred check of the
trap waits for a call from the top level one prompt at most: after Ctrl+C in a function bash 3.2 keeps it in
`FUNCNAME`. A read-only `PS1`: A is
written at once by our last prompt command (not at the integration nor in our precmd function: the line the startup file or the precmd functions after ours
print next is no prompt; with bash-preexec the line `_ferma_ps1` writes it; with a read-only `PROMPT_COMMAND` as well there are no marks at all); PS1 changes through `printf -v`, which does not end the prompt command
for such a variable, so a PS1 made `readonly` below the integration line in bash before 5.1 (no `${PS1@a}` there) is
seen at the first prompt. bash 5.3 in POSIX mode answers `trap -p DEBUG` with no trap as
`trap -- - DEBUG`: that is no trap of another program. Only a function with the trace attribute called from the top
level sees the trap of another program, and not inside `source`: bash 4 and later hide the trap while they read a file
and keep one set inside it. So the check is `_ferma_trapcheck` from the top level of the integration line, and inside `source` in bash 4 and
later (startup files bash reads itself count too, so in bash 5 this is the usual case) and inside a function of the
user (a lazy loader) the first command of the first prompt, which then takes itself out of `PROMPT_COMMAND`. The price:
a program loaded below the integration line that wraps the DEBUG trap already there into its own does not see ours,
and then only prompts are marked (none is known on macOS with bash 5: starship for bash 4.4 and later uses `PS0`). In bash 3.2 a program loaded below
the integration line by `source` inside a function of its own that sets a DEBUG trap as it loads loses it: bash 3.2
puts ours back when `source` ends (so it was before too; starship today loads through `eval`). After Ctrl+C in a function on a
builtin bash 3.2 keeps it in `FUNCNAME` for the rest of the tab, and a stale entry looks like a real one: so
`_ferma_end` does not check whether another function called it, and `set -T` with starship 1.27 or older loaded after
the integration line is a limitation. Our functions are looked for in the whole `FUNCNAME`: with `set -T` the trap goes off inside them too, also when a wrapper of another
program calls it. bash 3.2 puts back the trap from before `source` when it ends, so there ours goes in at once. The
lists of bash-preexec are checked item by item, not through `${list[*]}`, which joins them by the first character of
`IFS`. Our last line, on a line of its own, comes after two line
breaks: after a backslash at the end of a line of others the first only goes on with it. The trap
(`_ferma_trap "$_"`) checks `_ferma_ready` first: a loop typed at the prompt does not reach `_ferma_debug` after its
first command, and `$_` after the trap is what it was. A loop of 20,000 `:` commands in an interactive shell: bash
3.2 0.12–0.14 s (0.47–0.52 s in 0.1.9, 0.016–0.021 s without Ferma), bash 5.3 0.13–0.15 s (0.35–0.38 s in 0.1.9). Sourcing the file with the
integration line again puts our commands and A back: the file may have set `PS1` and `PROMPT_COMMAND` anew. The
integration line makes an exported `PROMPT_COMMAND` not exported: nested shells
would get our commands without our functions. In bash 3.2 a
key bound with `bind -x` looks like a command to the trap (bash 4 tells it by `READLINE_POINT`): the empty line
after such a key gets a mark. On a prompt where ours is not the last prompt
command yet (bash-preexec installing itself, before the eval or after it; a prompt command added after the eval), one
that runs after ours and sets PS1 (starship) takes A out of it: that prompt stays unmarked, the next ones are marked. On
the prompt where ours go back to the ends no command is marked: the commands of others still run after our last one,
and the trap could not tell them from a typed one. When the startup file adds a prompt command after the integration
line (direnv), that is the first prompt of every tab. In a `PROMPT_COMMAND` array
(bash 5.1 and later run all its elements) our first line is at the start of the first element and our last one is the last element, the commands of
others stay where they were; an element added after the eval puts ours back at the ends, as a line does. bash before 5.1 runs the
first element of an array only, as a string: our lines go into it as into a string (`PROMPT_COMMAND=…` sets that
element alone), and commands are marked there too. Checked on bash 3.2 (the one of
macOS) and 5.3, with the real bash-preexec and without. fish is checked on 4.9: its own
marks and our script with `no-mark-prompt` (the way it is meant to work in fish 3, which marks nothing); fish 3 itself has not been run.
