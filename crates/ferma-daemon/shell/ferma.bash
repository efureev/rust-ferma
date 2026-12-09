# Ferma shell integration for bash: OSC 133 marks (FR-HIS-8). Not added by itself; in
# ~/.bashrc: eval "$(fermactl shell-integration bash)". A marks the row a prompt starts on,
# C the start of a typed command, D its end with the exit code. bash 3.2 of macOS has no hook
# before a command: the DEBUG trap stands in for one, as in bash-preexec, whose hooks are used
# when it is loaded (before the eval or after it). With a DEBUG trap of another program only
# prompts are marked. No return at the top here: in an eval it would end the file that holds
# the eval. Every variable is read with a default: set -u must not break a prompt.
if [[ -z "${_ferma_marks-}" && $- == *i* ]]; then
  _ferma_marks=1
  _ferma_nl=$'\n'
  _ferma_ps1='\[\e]133;A\a\]'
  # Our lines of PROMPT_COMMAND. They hand the code of the command on, and a code other than
  # 0 at the start of an && list sets off no ERR trap: with a plain call one of the user would
  # run after every failed command, and what it prints would pass for a typed command.
  _ferma_lb='_ferma_begin && _ferma_pass'
  _ferma_le='_ferma_end && _ferma_pass'
  _ferma_lp='_ferma_ps1 && _ferma_pass'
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
  }
  # A for this prompt, in PS1: written after the job notices bash prints once the prompt
  # commands ran, and after whatever they print. Never at once: a command that runs after
  # ours may print, and A would mark the row above the prompt. One that sets PS1 after ours
  # leaves that prompt unmarked; ours runs last again from the next prompt on.
  _ferma_a() {
    if [[ "${PS1-}" != *"$_ferma_ps1"* ]]; then
      # A read-only PS1 cannot take it: A is written at once then, as the last of the prompt
      # commands does this; an assignment would end the prompt command with an error.
      if _ferma_ps1_ro; then
        builtin printf '\e]133;A\a'
        return 0
      fi
      PS1="$_ferma_ps1${PS1-}"
    fi
  }
  # Whether PS1 is read-only: ${PS1@a} in bash 5.1 and later, as found at the eval in older ones.
  _ferma_ps1_ro() {
    if [[ -n "${_ferma_arrays-}" ]]; then
      [[ -n "${PS1+x}" && "${PS1@a}" == *r* ]]
      return
    fi
    [[ -n "${_ferma_ps1_ro-}" ]]
  }  # The prompt commands in $1 without our lines. Where a word of ours stands as a command among those of
  # others (y;$PROMPT_COMMAND, a; _ferma_end; b), a command that hands the code on takes its
  # place; names that only contain ours are left alone.
  _ferma_others() {
    local rest="${1-}${_ferma_nl}" line out="" tok pre post s
    while [[ -n "$rest" ]]; do
      line="${rest%%"$_ferma_nl"*}"
      rest="${rest#*"$_ferma_nl"}"
      case "$line" in
        _ferma_begin | _ferma_end | _ferma_ps1 | "$_ferma_lb" | "$_ferma_le" | "$_ferma_lp") continue ;;
      esac
      # Our lines at the start of a line, one after another ("_ferma_begin …;_ferma_end …; y").
      while [[ "$line" == "$_ferma_lb;"* || "$line" == "$_ferma_le;"* || "$line" == "$_ferma_lp;"* ]]; do
        line="${line#*;}"
      done
      # Our lines in the middle of a line (PROMPT_COMMAND="$PROMPT_COMMAND; …" sourced again).
      line="${line//";$_ferma_le"/}"
      line="${line//"$_ferma_lb;"/}"
      # Our last line after the commands of others on their line (_ferma_close).
      case "$line" in
        *";$_ferma_le") line="${line%";$_ferma_le"}" ;;
        *"$_ferma_le") line="${line%"$_ferma_le"}" ;;
      esac
      case "$line" in
        "" | " " | "$_ferma_lb" | "$_ferma_le" | "$_ferma_lp") continue ;;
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
    _ferma_joined="$_ferma_lb${t:+;$t}"
  }
  # Our last line after the commands in _ferma_joined: on their line after a ; when that is
  # one complete line, so that a hook put last there is followed by a ; as a program looking
  # for ";hook;" (direnv, mise) expects; else on a line of its own. A line that may be open (a
  # comment, a here document, a keyword or an operator at its end) gets a line break, two of
  # them: after a backslash at the end the first only goes on with the line.
  _ferma_close() {
    local t="$_ferma_joined"
    t="${t%"${t##*[![:space:]]}"}"
    case "$t" in
      *"$_ferma_nl"* | *"#"* | *"<<"* | *"&&" | *"||" | *"|" | *"\\" | *"\\;" | *"\\&" | *"{" | *"(" | *then | *do | *else | *elif | *in | *"!")
        _ferma_joined="$t${_ferma_nl}${_ferma_nl}$_ferma_le" ;;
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
  }
  # Whether PROMPT_COMMAND starts with our first line.
  _ferma_starts() {
    [[ "${1-}" == "$_ferma_lb" || "${1-}" == "$_ferma_lb;"* || "${1-}" == "$_ferma_lb${_ferma_nl}"* ]]
  }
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
    if [[ -n "$first" ]]; then
      out+=("$_ferma_lb")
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
      _ferma_a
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
      builtin printf '\e]133;C\a'
    fi
  }
  # Before every simple command: the first one after a prompt and outside PROMPT_COMMAND is
  # the command typed; an empty line or Ctrl+C runs only PROMPT_COMMAND. Completion, bind -x
  # (bash 4 and later) and subshells are not commands, nor are our own functions under set -T.
  # Returns 0 always: with extdebug another code would skip the command.
  _ferma_debug() {
    if [[ -n "${_ferma_bp-}" || -n "${COMP_LINE-}" || -n "${READLINE_POINT+x}" || "${BASH_SUBSHELL:-0}" != 0 ]]; then
      return 0
    fi
    if [[ "${BASH_COMMAND-}" == _ferma_* || -n "${_ferma_in_prompt-}" || "${FUNCNAME[1]-}" == _ferma_* ]]; then
      return 0
    fi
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
    if [[ -n "${_ferma_array-}" && -z "${_ferma_arrays-}" ]]; then
      _ferma_a
      return 0
    fi
    local e
    for e in "${PROMPT_COMMAND[@]}"; do
      case "${_ferma_nl}$e${_ferma_nl}" in
        *"${_ferma_nl}$_ferma_lp${_ferma_nl}"*)
          _ferma_a
          return 0
          ;;
      esac
    done
    _ferma_with_ps1
    _ferma_a
  }
  # Our hooks in the lists of bash-preexec, once each: asked by what is in them, since a file
  # sourced again may have set the lists anew (precmd_functions=(…)).
  _ferma_use_bp() {
    _ferma_bp=1
    if [[ " ${precmd_functions[*]-} " == *" _ferma_precmd "* ]]; then
      if [[ " ${preexec_functions[*]-} " != *" _ferma_preexec "* ]]; then
        preexec_functions+=(_ferma_preexec)
      fi
      return 0
    fi
    # First: a slow precmd function before ours, cut by Ctrl+C, would leave the code to the pass
    # bash 5.3 makes again, where it is 130. bash-preexec sets $? again for each function.
    precmd_functions=(_ferma_precmd ${precmd_functions[@]+"${precmd_functions[@]}"})
    if [[ " ${preexec_functions[*]-} " != *" _ferma_preexec "* ]]; then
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
      _ferma_a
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
    elif [[ -n "${_ferma_array-}" && -z "${_ferma_arrays-}" ]]; then
      _ferma_others "${PROMPT_COMMAND[0]-}"
      PROMPT_COMMAND[0]="$_ferma_left${_ferma_left:+$_ferma_nl}$_ferma_lp"
    else
      # The check of _ferma_ready in the trap itself: a loop typed at the prompt runs no
      # function per command once its first one started. "$_" is handed in, so that $_ after
      # the trap is what it was (mkdir d && cd "$_").
      # No trap of another program: none, or "trap -- - DEBUG", as bash 5.3 in POSIX mode says.
      local trap
      trap="$(builtin trap -p DEBUG)"
      if [[ -z "$trap" || "$trap" == "trap -- - DEBUG" ]]; then
        builtin trap '[[ -z ${_ferma_ready-} ]] || _ferma_debug "$_"' DEBUG
      fi
      if [[ -n "${_ferma_array-}" ]]; then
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
    _ferma_a
    return 0
  }
  _ferma_install
elif [[ $- == *i* ]]; then
  _ferma_install
fi
