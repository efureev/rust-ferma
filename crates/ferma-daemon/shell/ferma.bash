# Ferma shell integration for bash: OSC 133 marks (FR-HIS-8). Not added by itself; in
# ~/.bashrc: eval "$(fermactl shell-integration bash)". A marks the row a prompt starts on,
# C the start of a typed command, D its end with the exit code. bash 3.2 of macOS has no hook
# before a command: the DEBUG trap stands in for one, as in bash-preexec, whose hooks are used
# when it is loaded (before the eval or after it). With a DEBUG trap of another program only
# prompts are marked. No return at the top here: in an eval it would end the file that holds
# the eval. Every variable is read with a default: set -u must not break a prompt.
# _ferma_marks holds the version of this script: a tab that outlived an update of Ferma
# (fermactl upgrade hands the sessions over) sources a newer one, and its functions are
# defined anew instead of calling ones the old version did not have.
if [[ "${_ferma_marks-}" != 2 && $- == *i* ]]; then
  _ferma_from="${_ferma_marks-}"
  _ferma_marks=2
  _ferma_nl=$'\n'
  _ferma_ps1='\[\e]133;A\a\]'
  # Our lines of PROMPT_COMMAND. They hand the code of the command on, and a code other than
  # 0 at the start of an && list sets off no ERR trap: with a plain call one of the user would
  # run after every failed command, and what it prints would pass for a typed command.
  _ferma_lb='_ferma_begin && _ferma_pass'
  _ferma_le='_ferma_end && _ferma_pass'
  _ferma_lp='_ferma_ps1 && _ferma_pass'
  _ferma_lt='_ferma_trapcheck && _ferma_pass'
  # The code of the command goes on to the prompt commands after ours; with set -e a code
  # other than 0 would end the shell, so then 0.
  _ferma_ret() {
    if [[ -o errexit ]]; then
      return 0
    fi
    return "${1-0}"
  }
  # Without bash-preexec PROMPT_COMMAND starts with the line $_ferma_lb and ends with the
  # line $_ferma_le; the trap ignores what runs between them. Lines, not semicolons: the
  # prompt commands of others stay as they were, a trailing ; or & and if ... fi over lines
  # included. With bash-preexec its own hooks tell the commands, and PROMPT_COMMAND only
  # ends with the line $_ferma_lp.
  _ferma_begin() {
    local code=$?
    _ferma_in_prompt=1
    # Once a prompt: bash 5.3 runs PROMPT_COMMAND again after a Ctrl+C in it, with $? 130.
    if [[ -n "${_ferma_ran-}" && -z "${_ferma_status-}" ]]; then
      _ferma_status=$code
    fi
    _ferma_ret $code
  }
  _ferma_pass() {
    _ferma_ret $?
  }
  # D for the command that ran, with its code $1.
  _ferma_done() {
    if [[ -n "${_ferma_ran-}" ]]; then
      builtin printf '\e]133;D;%s\a' "${_ferma_status:-${1-0}}"
      _ferma_ran=
    fi
    # The output of the shell itself, at the prompt: a pipe in a session sent through tee as a
    # whole. A command that sends its own output to a pipe (> >(…), a FIFO) is no such session.
    if [[ -p /dev/fd/1 ]]; then
      _ferma_pipe=1
    else
      _ferma_pipe=
    fi
  }
  # A for this prompt, in PS1: written after the job notices bash prints once the prompt
  # commands ran, and after whatever they print. Never at once: a command that runs after
  # ours may print, and A would mark the row above the prompt. One that sets PS1 after ours
  # leaves that prompt unmarked; ours runs last again from the next prompt on.
  # With an argument (at install, in a precmd function): no A written at once with a read-only
  # PS1; the line printed next (by the startup file, by the precmd functions after ours) is no
  # prompt. Our line _ferma_ps1 writes it then, the last before the prompt.
  _ferma_a() {
    if [[ "${PS1-}" != *"$_ferma_ps1"* ]]; then
      # A read-only PS1 cannot take it: A is written at once then, as the last of the prompt
      # commands does this; an assignment would end the prompt command with an error.
      if _ferma_ps1_ro; then
        [[ -n "${1-}" ]] || builtin printf '\e]133;A\a'
        return 0
      fi
      # printf -v and not an assignment: a PS1 made read-only below our line (bash before 5.1
      # has no ${PS1@a} to tell) stays as it is, instead of the prompt command ending in an error.
      builtin printf -v PS1 '%s' "$_ferma_ps1${PS1-}" 2>/dev/null
      if [[ "${PS1-}" != *"$_ferma_ps1"* ]]; then
        _ferma_ps1_ro=1
        [[ -n "${1-}" ]] || builtin printf '\e]133;A\a'
      fi
    fi
  }
  # Whether PS1 is read-only: ${PS1@a} in bash 5.1 and later, as found at the eval in older ones.
  _ferma_ps1_ro() {
    if [[ -n "${_ferma_arrays-}" ]]; then
      [[ -n "${PS1+x}" && "${PS1@a}" == *r* ]]
      return
    fi
    [[ -n "${_ferma_ps1_ro-}" ]]
  }
  # The prompt commands in $1 without our lines. Where a word of ours stands as a command among those of
  # others (y;$PROMPT_COMMAND, a; _ferma_end; b), a command that hands the code on takes its
  # place; names that only contain ours are left alone.
  _ferma_others() {
    local rest="${1-}${_ferma_nl}" line out="" tok pre post s
    while [[ -n "$rest" ]]; do
      line="${rest%%"$_ferma_nl"*}"
      rest="${rest#*"$_ferma_nl"}"
      case "$line" in
        _ferma_begin | _ferma_end | _ferma_ps1 | _ferma_trapcheck | "$_ferma_lb" | "$_ferma_le" | "$_ferma_lp" | "$_ferma_lt") continue ;;
      esac
      # Our lines at the start of a line, one after another ("_ferma_begin …;_ferma_end …; y").
      while [[ "$line" == "$_ferma_lb;"* || "$line" == "$_ferma_le;"* || "$line" == "$_ferma_lp;"* || "$line" == "$_ferma_lt;"* ||
        "$line" == "$_ferma_lb ;"* || "$line" == "$_ferma_le ;"* ]]; do
        line="${line#*;}"
      done
      # Our lines in the middle of a line (PROMPT_COMMAND="$PROMPT_COMMAND; …" sourced again).
      # Also with a space by the semicolon ("$PROMPT_COMMAND ; y", as autojump writes it).
      line="${line//" ; $_ferma_le"/}"
      line="${line//"; $_ferma_le"/}"
      line="${line//" ;$_ferma_le"/}"
      line="${line//"$_ferma_le ;"/}"
      line="${line//";$_ferma_le"/}"
      line="${line//"$_ferma_lt;"/}"
      line="${line//";$_ferma_lt"/}"
      line="${line//"$_ferma_lb;"/}"
      line="${line//";$_ferma_lb"/}"
      line="${line//"; $_ferma_lb"/}"
      # Our last line after the commands of others on their line (_ferma_close).
      case "$line" in
        *";$_ferma_le") line="${line%";$_ferma_le"}" ;;
        *"$_ferma_le") line="${line%"$_ferma_le"}" ;;
      esac
      case "$line" in
        "" | " " | "$_ferma_lb" | "$_ferma_le" | "$_ferma_lp" | "$_ferma_lt" | _ferma_trapcheck) continue ;;
      esac
      for tok in _ferma_begin _ferma_end _ferma_ps1; do
        s="$line"
        line=""
        while [[ "$s" == *"$tok"* ]]; do
          pre="${s%%"$tok"*}"
          post="${s#*"$tok"}"
          if [[ ( -z "$pre" || "${pre: -1}" != [A-Za-z0-9_] ) && ( -z "$post" || "${post:0:1}" != [A-Za-z0-9_] ) ]]; then
            line="$line${pre}_ferma_pass"
          else
            line="$line$pre$tok"
          fi
          s="$post"
        done
        line="$line$s"
      done
      out="${out:+$out$_ferma_nl}$line"
    done
    _ferma_left="$out"
  }
  # bash 5.1 and later run every element of a PROMPT_COMMAND array, older ones the first only.
  if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
    _ferma_arrays=1
  fi
  # Our first line with the prompt commands of others in $1 after it, joined by ; on its line:
  # programs that put their hook first with a ; (direnv, mise, starship) look for ";hook;" in
  # PROMPT_COMMAND and would add it again at every source of their file after a line break.
  _ferma_first() {
    local t="${1-}"
    while [[ "$t" == [\;\ $'\t']* ]]; do
      t="${t:1}"
    done
    if [[ -n "${_ferma_check_later-}" ]]; then
      _ferma_joined="$_ferma_lb;$_ferma_lt${t:+;$t}"
    else
      _ferma_joined="$_ferma_lb${t:+;$t}"
    fi
  }
  # Our last line after the commands in _ferma_joined: on their line after a ; when that is
  # one complete line, so that a hook put last there is followed by a ; as a program looking
  # for ";hook;" (direnv, mise) expects; else on a line of its own. A line that may be open (a
  # comment, a here document, a keyword or an operator at its end) gets a line break, two of
  # them: after a backslash at the end the first only goes on with the line.
  _ferma_close() {
    local t="$_ferma_joined" w
    t="${t%"${t##*[![:space:]]}"}"
    # The last word: a keyword that wants more after it (then, do, in) takes no ; either.
    w="${t##*[[:space:];]}"
    case "$w" in
      then | do | else | elif | in) t="$t${_ferma_nl}" ;;
    esac
    case "$t" in
      *"$_ferma_nl"* | *"#"* | *"<<"* | *"&&" | *"||" | *"|" | *"\\" | *"\\;" | *"\\&" | *"{" | *"(" | *"!")
        _ferma_joined="${t%"$_ferma_nl"}${_ferma_nl}${_ferma_nl}$_ferma_le" ;;
      *";") _ferma_joined="$t$_ferma_le" ;;
      *"&") _ferma_joined="$t $_ferma_le" ;;
      *) _ferma_joined="$t;$_ferma_le" ;;
    esac
  }

  # Whether PROMPT_COMMAND as a string ends with our last line.
  _ferma_ends() {
    [[ "${1-}" == *"${_ferma_nl}$_ferma_le" || "${1-}" == *";$_ferma_le" || "${1-}" == *"& $_ferma_le" ]]
  }
  # An exported PROMPT_COMMAND would carry our commands into shells started from this one,
  # which have not our functions: "command not found" at every prompt there. Asked when our
  # lines are put in, which is seldom: declare -p is a subshell.
  _ferma_unexport() {
    _ferma_pc_flags
    if [[ "$_ferma_flags" == *x* && "$_ferma_flags" != *r* ]]; then
      builtin export -n PROMPT_COMMAND
    fi
  }
  # The attributes of PROMPT_COMMAND (declare -p: "declare -rx PROMPT_COMMAND=…"), without the
  # word declare, which has an r of its own.
  _ferma_pc_flags() {
    local decl
    decl="$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" || :
    decl="${decl#declare }"
    _ferma_flags="${decl%% *}"
    # bash 3.2 does not show a read-only variable with no value (readonly PROMPT_COMMAND):
    # printf -v leaves such a one unset without an error.
    if [[ -z "$decl" && -z "${PROMPT_COMMAND+x}" ]]; then
      builtin printf -v PROMPT_COMMAND '%s' '' 2>/dev/null
      if [[ -z "${PROMPT_COMMAND+x}" ]]; then
        _ferma_flags=r
      else
        builtin unset PROMPT_COMMAND
      fi
    fi
  }
  # Whether PROMPT_COMMAND starts with our first line.
  _ferma_starts() {
    [[ "${1-}" == "$_ferma_lb" || "${1-}" == "$_ferma_lb;"* || "${1-}" == "$_ferma_lb${_ferma_nl}"* ]]
  }
  # Whether $1 is one of the words after it (not by "${list[*]}": that joins by the first
  # character of IFS, which may be no space).
  _ferma_has() {
    local f="$1" e
    shift
    for e in "$@"; do
      if [[ "$e" == "$f" ]]; then
        return 0
      fi
    done
    return 1
  }
  # Our DEBUG trap, unless another program has one: none, or "trap -- - DEBUG" as bash 5.3 in
  # POSIX mode says. A function sees the trap only with the trace attribute and called from the
  # top level, and not inside source (bash takes the trap away while it reads a file): so this
  # runs from the top of the eval, or, inside source, as a command of the first prompt, which
  # it then takes out of PROMPT_COMMAND.
  _ferma_trapcheck() {
    local code=$? t rest
    # Decided already (a read-only PROMPT_COMMAND keeps this line): nothing to do.
    if [[ -z "${_ferma_check_trap-}" ]]; then
      _ferma_ret $code
      return
    fi
    # Called from another function (a program that runs our PROMPT_COMMAND inside its own, as
    # starship 1.27 does) it sees no trap: left for a prompt where it runs at the top level.
    t="$(builtin trap -p DEBUG)"
    # bash 3.2 keeps a function stopped by Ctrl+C on a builtin in FUNCNAME for the rest of the
    # tab, so a name there may be no caller: a trap seen here, or the second wait, means the top
    # level after all (a program that runs our lines in its own function does so at the first
    # prompt alone).
    if [[ ${#FUNCNAME[@]} -gt 1 && "${FUNCNAME[1]}" != main && "${FUNCNAME[1]}" != source && -z "$t" ]]; then
      _ferma_waits=$((${_ferma_waits:-0} + 1))
      if [[ $_ferma_waits -lt 2 ]]; then
        _ferma_ret $code
        return
      fi
    fi
    # No trap, or the one of Ferma 0.1.9 in a tab that outlived the update: ours.
    if [[ -z "$t" || "$t" == "trap -- - DEBUG" || "$t" == "trap -- '_ferma_debug' DEBUG" ]]; then
      builtin trap '_ferma_trap "$_"' DEBUG
    fi
    _ferma_check_trap=
    _ferma_waits=
    _ferma_from=
    if [[ -n "${_ferma_check_later-}" ]]; then
      _ferma_check_later=
      rest="${PROMPT_COMMAND[0]-}"
      _ferma_pc_flags
      # Read-only (set below our line): the line stays, and returns at once from now on.
      if [[ "$rest" == "$_ferma_lb;$_ferma_lt"* && "$_ferma_flags" != *r* ]]; then
        rest="${rest#"$_ferma_lb;$_ferma_lt"}"
        # By index only an array: PROMPT_COMMAND[0]=… would make a string one.
        if _ferma_is_array; then
          PROMPT_COMMAND[0]="$_ferma_lb$rest"
        else
          PROMPT_COMMAND="$_ferma_lb$rest"
        fi
      fi
    fi
    # The code of the command for the prompt commands after this one.
    _ferma_ret $code
  }
  declare -ft _ferma_trapcheck
  # Whether bash-preexec works: loaded, and its commands in PROMPT_COMMAND (installed, or still
  # to install itself at the next prompt). Sourced again it leaves at once, and a PROMPT_COMMAND
  # set anew by the file has none of them: then our own lines.
  _ferma_bp_alive() {
    [[ -n "${bash_preexec_imported-}${__bp_imported-}" && ( "${PROMPT_COMMAND[*]-}" == *__bp_precmd_invoke_cmd* || "${PROMPT_COMMAND[*]-}" == *__bp_install* ) ]]
  }
  # Whether PROMPT_COMMAND is an array: without a subshell in bash 5.1 and later, where it
  # is asked at every prompt; with ${PROMPT_COMMAND+x} empty (unset, or an array without
  # element 0) through declare -p.
  _ferma_is_array() {
    if [[ -n "${_ferma_arrays-}" && -n "${PROMPT_COMMAND+x}" ]]; then
      [[ "${PROMPT_COMMAND@a}" == *a* ]]
      return
    fi
    [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]
  }
  # Whether bash runs PROMPT_COMMAND as an array: bash 5.1 and later, with an array.
  _ferma_runs_array() {
    [[ -n "${_ferma_arrays-}" ]] && _ferma_is_array
  }
  # PROMPT_COMMAND as an array: the line _ferma_begin first in element 0, the element
  # _ferma_end last, the commands of others as they were without our lines. Element 0 keeps
  # those of others it had: programs look for their hook in $PROMPT_COMMAND, element 0, and
  # would add it again at every source of their file if it were ours alone.
  _ferma_to_array() {
    local e first=1 out=()
    for e in "${PROMPT_COMMAND[@]}"; do
      _ferma_others "$e"
      if [[ -n "$first" ]]; then
        _ferma_first "$_ferma_left"
        out+=("$_ferma_joined")
        first=
      elif [[ -n "$_ferma_left" ]]; then
        out+=("$_ferma_left")
      fi
    done
    # An empty array: our first line all the same, with the check of the trap when it waits.
    if [[ -n "$first" ]]; then
      _ferma_first ""
      out+=("$_ferma_joined")
    fi
    out+=("$_ferma_le")
    PROMPT_COMMAND=("${out[@]}")
  }
  # Whether PROMPT_COMMAND as an array is ours: dense, the line _ferma_begin first, the
  # element _ferma_end last.
  _ferma_array_ok() {
    local idx=("${!PROMPT_COMMAND[@]}") n first
    n=${#idx[@]}
    first="${PROMPT_COMMAND[0]-}"
    [[ $n -ge 2 && ${idx[n-1]} == $((n - 1)) && "${PROMPT_COMMAND[n-1]}" == "$_ferma_le" ]] && _ferma_starts "$first"
  }
  # The last line of PROMPT_COMMAND without bash-preexec (its last element, as an array).
  # Prompt commands added after the eval:
  # ours go to the ends again, and this prompt starts no command (the ones after this still
  # run). bash-preexec loaded after the eval: its hooks from here on.
  _ferma_end() {
    local code=$? pc="${PROMPT_COMMAND-}"
    # Once a prompt: called again after our own last line (our word in the middle of a line of
    # others) while PROMPT_COMMAND starts with our first line, it is not the end of the prompt
    # commands. Without that line it puts PROMPT_COMMAND back in order.
    if [[ -z "${_ferma_in_prompt-}" ]] && _ferma_starts "${PROMPT_COMMAND[0]-}"; then
      # A again: a command run in between (starship_precmd of starship 1.27 and older, which
      # runs the PROMPT_COMMAND it found, ours with it, and then sets PS1) may have taken it out.
      _ferma_a
      _ferma_ret $code
      return
    fi
    _ferma_in_prompt=
    _ferma_done $code
    if _ferma_bp_alive; then
      _ferma_with_ps1
      _ferma_use_bp
      _ferma_a quiet
    elif _ferma_runs_array; then
      if _ferma_array_ok; then
        _ferma_a
        _ferma_ready=1
      else
        _ferma_to_array
        _ferma_unexport
        _ferma_a
      fi
    elif _ferma_starts "$pc" && _ferma_ends "$pc"; then
      _ferma_a
      _ferma_ready=1
    else
      _ferma_others "$pc"
      _ferma_first "$_ferma_left"
      _ferma_close
      PROMPT_COMMAND="$_ferma_joined"
      _ferma_unexport
      _ferma_a
    fi
    _ferma_ret $code
  }
  # PROMPT_COMMAND of others with _ferma_ps1 last, or before the last command of
  # bash-preexec: what runs after that is a command typed to it. As an array (bash-preexec
  # makes one in bash 5.1 and later) _ferma_ps1 is an element of its own: every element runs.
  _ferma_with_ps1() {
    local bp=__bp_interactive_mode
    if _ferma_runs_array; then
      local e out=() n
      for e in "${PROMPT_COMMAND[@]}"; do
        _ferma_others "$e"
        if [[ -n "$_ferma_left" ]]; then
          out+=("$_ferma_left")
        fi
      done
      n=${#out[@]}
      if [[ $n -ge 1 && "${out[n-1]}" == "$bp" ]]; then
        out[n-1]="$_ferma_lp"
        out+=("$bp")
      elif [[ $n -ge 1 && "${out[n-1]}" == *"${_ferma_nl}$bp" ]]; then
        out[n-1]="${out[n-1]%"${_ferma_nl}$bp"}"
        out+=("$_ferma_lp" "$bp")
      else
        out+=("$_ferma_lp")
      fi
      PROMPT_COMMAND=("${out[@]}")
      return 0
    fi
    _ferma_others "${PROMPT_COMMAND-}"
    if [[ "$_ferma_left" == "$bp" ]]; then
      PROMPT_COMMAND="$_ferma_lp${_ferma_nl}$bp"
    elif [[ "$_ferma_left" == *"${_ferma_nl}$bp" ]]; then
      PROMPT_COMMAND="${_ferma_left%"${_ferma_nl}$bp"}${_ferma_nl}$_ferma_lp${_ferma_nl}$bp"
    else
      PROMPT_COMMAND="${_ferma_left:+$_ferma_left${_ferma_nl}}$_ferma_lp"
    fi
  }
  # Whether _ferma_ps1 runs last, or right before the last command of bash-preexec.
  _ferma_ps1_last() {
    local pc bp=__bp_interactive_mode
    if _ferma_runs_array; then
      local idx=("${!PROMPT_COMMAND[@]}") n
      n=${#idx[@]}
      pc="${PROMPT_COMMAND[${idx[n-1]}]-}"
      if [[ "$pc" == "$bp" && $n -ge 2 ]]; then
        pc="${PROMPT_COMMAND[${idx[n-2]}]-}${_ferma_nl}$bp"
      fi
    else
      pc="${PROMPT_COMMAND-}"
    fi
    [[ "$pc" == *"${_ferma_nl}$_ferma_lp" || "$pc" == "$_ferma_lp" || "$pc" == *"${_ferma_nl}$_ferma_lp${_ferma_nl}$bp" || "$pc" == "$_ferma_lp${_ferma_nl}$bp" ]]
  }
  # The last command of PROMPT_COMMAND with bash-preexec (or the one before its own last one).
  _ferma_ps1() {
    local code=$?
    if ! _ferma_ps1_last; then
      _ferma_with_ps1
    fi
    _ferma_a
    _ferma_ret $code
  }
  _ferma_preexec() {
    if [[ -n "${_ferma_ready-}" ]]; then
      _ferma_ready=
      _ferma_ran=1
      _ferma_status=
      # A command with its output sent elsewhere (for …; done > file): the trap goes off once the
      # redirection holds, and C would go into the file. Then to stderr, when that is the
      # terminal; a session sent through tee as a whole has neither, and C goes the way of the rest.
      # stdout the pipe stderr goes to as well, a pipe at the prompt too: the session sent through
      # tee as a whole, and C goes the way of the rest. Else stderr when that is the terminal or
      # the pipe of such a session (a command sending its output to a pipe of its own, > >(…),
      # in it); else, both elsewhere (… > file 2>/dev/null), the terminal itself.
      if [[ -t 1 ]] || [[ -n "${_ferma_pipe-}" && -p /dev/fd/1 && /dev/fd/1 -ef /dev/fd/2 ]]; then
        builtin printf '\e]133;C\a'
      elif [[ -t 2 ]] || [[ -n "${_ferma_pipe-}" && -p /dev/fd/2 ]]; then
        builtin printf '\e]133;C\a' >&2
      else
        builtin printf '\e]133;C\a' 2>/dev/null >/dev/tty
      fi
    fi
  }
  # Before every simple command: the first one after a prompt and outside PROMPT_COMMAND is
  # the command typed; an empty line or Ctrl+C runs only PROMPT_COMMAND. Completion, bind -x
  # (bash 4 and later) and subshells are not commands, nor are our own functions under set -T.
  # Returns 0 always: with extdebug another code would skip the command.
  # The DEBUG trap. A function first and not [[: starship up to 1.18 in bash before 4.4 calls
  # the first word of the trap it finds ($dbg_trap). The check of _ferma_ready here keeps a
  # loop typed at the prompt quick once its first command started; "$_" handed in keeps $_
  # after the trap what it was (mkdir d && cd "$_").
  _ferma_trap() {
    [[ -z ${_ferma_ready-} ]] || _ferma_debug "${1-}"
  }
  _ferma_debug() {
    # Called by the trap of Ferma 0.1.9 itself (a tab that outlived the update; with bash-preexec
    # _ferma_trapcheck does not run): ours from now on, also with bash-preexec, where it returns
    # at once (bash keeps a trap set here, not one taken away). bash 3.2 puts the trap back after
    # it, there _ferma_trapcheck replaces it at the first prompt.
    if [[ ${#FUNCNAME[@]} -eq 1 ]] && ((BASH_VERSINFO[0] >= 4)); then
      builtin trap '_ferma_trap "$_"' DEBUG
      return 0
    fi
    if [[ -n "${_ferma_bp-}" || -n "${COMP_LINE-}" || -n "${READLINE_POINT+x}" || "${BASH_SUBSHELL:-0}" != 0 ]]; then
      return 0
    fi
    if [[ "${BASH_COMMAND-}" == _ferma_* || -n "${_ferma_in_prompt-}" ]]; then
      return 0
    fi
    # A command inside one of our functions (set -T), also when the trap of another program
    # calls ours from a function of its own (starship in bash 3.2): ours anywhere in the stack.
    local f
    for f in "${FUNCNAME[@]:1}"; do
      if [[ "$f" == _ferma_* && "$f" != _ferma_trap ]]; then
        return 0
      fi
    done
    _ferma_preexec
    return 0
  }
  # With bash-preexec: D, and the next command is told by its preexec hook. Our line goes
  # into PROMPT_COMMAND from here (bash-preexec calls this at its installing prompt too, its
  # own lines in place): added at the eval, it would run after the installing line and end
  # the mode in which bash-preexec tells the command typed. Added now, it runs from the next
  # prompt on.
  _ferma_precmd() {
    local code=$?
    # Once a prompt: bash 5.3 runs PROMPT_COMMAND again after a Ctrl+C in it, and
    # bash-preexec hands its precmd functions $? 130 then.
    if [[ -z "${_ferma_status-}" ]]; then
      _ferma_status=$code
    fi
    _ferma_done
    _ferma_ready=1
    # bash before 5.1 runs element 0 alone: _ferma_ps1 there, as in a string.
    if [[ -n "${_ferma_array-}" && -z "${_ferma_arrays-}" ]]; then
      if ! _ferma_ps1_last; then
        _ferma_with_ps1
      fi
      _ferma_a quiet
      return 0
    fi
    local e
    for e in "${PROMPT_COMMAND[@]}"; do
      case "${_ferma_nl}$e${_ferma_nl}" in
        *"${_ferma_nl}$_ferma_lp${_ferma_nl}"*)
          _ferma_a quiet
          return 0
          ;;
      esac
    done
    _ferma_with_ps1
    _ferma_a quiet
  }
  # Our hooks in the lists of bash-preexec, once each: asked by what is in them, since a file
  # sourced again may have set the lists anew (precmd_functions=(…)).
  _ferma_use_bp() {
    _ferma_bp=1
    if _ferma_has _ferma_precmd ${precmd_functions[@]+"${precmd_functions[@]}"}; then
      if ! _ferma_has _ferma_preexec ${preexec_functions[@]+"${preexec_functions[@]}"}; then
        preexec_functions+=(_ferma_preexec)
      fi
      return 0
    fi
    # First: a slow precmd function before ours, cut by Ctrl+C, would leave the code to the pass
    # bash 5.3 makes again, where it is 130. bash-preexec sets $? again for each function.
    precmd_functions=(_ferma_precmd ${precmd_functions[@]+"${precmd_functions[@]}"})
    if ! _ferma_has _ferma_preexec ${preexec_functions[@]+"${preexec_functions[@]}"}; then
      preexec_functions+=(_ferma_preexec)
    fi
  }
  # Puts our commands in: at the eval, and again when the file that holds it is sourced anew
  # (source ~/.bashrc), which may have set PS1 and PROMPT_COMMAND anew and left no mark.
  # PROMPT_COMMAND as an array: our elements at its ends in bash 5.1 and later. Older ones run
  # its first element only, so there prompts only: A in PS1, put back by our line at the end
  # of element 0 (PS1 set after the eval would lose it). With bash-preexec its hooks. Returns
  # 0: it runs at the top of the user's file, where another code would set off an ERR trap.
  _ferma_install() {
    local ps1
    ps1="$(builtin declare -p PS1 2>/dev/null)" || :
    ps1="${ps1#declare }"
    _ferma_ps1_ro=
    if [[ "${ps1%% *}" == *r* ]]; then
      _ferma_ps1_ro=1
    fi
    _ferma_array=
    if _ferma_is_array; then
      _ferma_array=1
    fi
    # Read-only (audit settings on servers do that): left as it is; prompts are marked by A in
    # PS1, commands are not.
    _ferma_pc_flags
    if [[ "$_ferma_flags" == *r* ]]; then
      _ferma_a quiet
      return 0
    fi
    _ferma_unexport
    if _ferma_bp_alive; then
      _ferma_use_bp
    else
      _ferma_bp=
    fi
    if [[ -n "${_ferma_bp-}" ]]; then
      :
    else
      # The DEBUG trap (_ferma_trap): decided by _ferma_trapcheck from the top level (below), or at the first
      # prompt when this runs inside source, where the trap of another program is hidden.
      _ferma_check_trap=1
      _ferma_waits=
      _ferma_check_later=
      # bash 4 and later keep a trap set inside source and drop the one it hid, and the startup
      # files bash reads itself count as source too: there the check waits for the first prompt
      # (unless set -T). bash 3.2 puts the trap from before source back when it ends, so there
      # ours can go in at once.
      # Called from a function of the user (a wrapper that loads us lazily), the check from the
      # top of the eval would run inside that function and see nothing either.
      if ((BASH_VERSINFO[0] >= 4)) && ! [[ -o functrace ]] && _ferma_has source ${FUNCNAME[@]+"${FUNCNAME[@]}"}; then
        _ferma_check_later=1
      elif [[ ${#FUNCNAME[@]} -gt 1 && "${FUNCNAME[1]}" != main && "${FUNCNAME[1]}" != source ]]; then
        _ferma_check_later=1
      elif [[ "${_ferma_from-}" == 1 ]]; then
        # Over Ferma 0.1.9 in a tab that outlived the update (sourced again): bash 3.2 would
        # put its trap back after source; replaced at the first prompt.
        _ferma_check_later=1
      fi
      # bash before 5.1 runs element 0 of an array alone, as a string: our lines go there, and
      # PROMPT_COMMAND=… sets that element only.
      if [[ -n "${_ferma_array-}" && -n "${_ferma_arrays-}" ]]; then
        _ferma_to_array
      else
        _ferma_others "${PROMPT_COMMAND-}"
        _ferma_first "$_ferma_left"
        _ferma_close
        PROMPT_COMMAND="$_ferma_joined"
      fi
    fi
    # A from the first prompt on, even if PROMPT_COMMAND is set anew after the eval and our
    # lines are gone: then prompts are still marked.
    _ferma_a quiet
    return 0
  }
  _ferma_install
  if [[ -n "${_ferma_check_trap-}" && -z "${_ferma_check_later-}" ]]; then
    _ferma_trapcheck
  fi
elif [[ $- == *i* ]]; then
  _ferma_install
  if [[ -n "${_ferma_check_trap-}" && -z "${_ferma_check_later-}" ]]; then
    _ferma_trapcheck
  fi
fi
# FR-IN-12: Ferma sends Option+← and Option+→ as Meta+B and Meta+F (ESC b, ESC f) on the main
# screen, as Alt+arrows to a program on the alternate screen (tmux hands them on); in bash 4 and
# later they go by the words of the shell (parted by spaces and | ; & < > ( )), in bash 3.2 by
# those of readline. The emacs keymap only: in the vi ones ESC b is Esc pressed and then b. Only
# where these keys do nothing or the plain word motion of readline's defaults: a function, a
# macro or a bind -x of the user's stays (bash 3.2 does not list a bind -x). Not without line
# editing (bind fails there, and set -e would end the shell).
if [[ $- == *i* ]] && { [[ -o emacs ]] || [[ -o vi ]]; }; then
  _ferma_words() {
    local b k f l=backward-word r=forward-word
    if ((BASH_VERSINFO[0] >= 4)); then
      l=shell-backward-word r=shell-forward-word
    fi
    b="$(bind -m emacs -p 2>/dev/null; bind -m emacs -s 2>/dev/null; bind -m emacs -X 2>/dev/null)" || :
    for k in '\eb' '\ef' '\e[1;3D' '\e[1;3C'; do
      case $k in
        *b | *D) f=$l ;;
        *) f=$r ;;
      esac
      if [[ "$b" != *"\"$k\""* || "$b" == *"\"$k\": backward-word"* || "$b" == *"\"$k\": forward-word"* ]]; then
        bind -m emacs "\"$k\": $f" 2>/dev/null || :
      fi
    done
  }
  _ferma_words
  unset -f _ferma_words
fi
