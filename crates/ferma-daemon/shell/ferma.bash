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
  # The code of the command goes on to the prompt commands after ours; with set -e a code
  # other than 0 would end the shell, so then 0.
  _ferma_ret() {
    if [[ $- == *e* ]]; then
      return 0
    fi
    return "${1-0}"
  }
  # Without bash-preexec PROMPT_COMMAND starts with the line _ferma_begin and ends with the
  # line _ferma_end; the trap ignores what runs between them. Lines, not semicolons: the
  # prompt commands of others stay as they were, a trailing ; or & and if ... fi over lines
  # included. With bash-preexec its own hooks tell the commands, and PROMPT_COMMAND only
  # ends with the line _ferma_ps1.
  _ferma_begin() {
    local code=$?
    _ferma_in_prompt=1
    if [[ -n "${_ferma_ran-}" ]]; then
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
  # A for this prompt. $1: last says no prompt command comes after (PS1 is final), so A goes
  # into PS1, written after the job notices bash prints once the prompt commands ran. Else
  # one may set PS1 yet: A goes out at once.
  _ferma_a() {
    if [[ "${1-}" == last ]]; then
      if [[ "${PS1-}" != *"$_ferma_ps1"* ]]; then
        PS1="$_ferma_ps1${PS1-}"
      fi
    elif [[ "${PS1-}" != *"$_ferma_ps1"* ]]; then
      builtin printf '\e]133;A\a'
    fi
  }
  # PROMPT_COMMAND without our lines. Where a word of ours stands as a command among those of
  # others (y;$PROMPT_COMMAND, a; _ferma_end; b), a command that hands the code on takes its
  # place; names that only contain ours are left alone.
  _ferma_others() {
    local rest="${PROMPT_COMMAND-}${_ferma_nl}" line out="" tok pre post s
    while [[ -n "$rest" ]]; do
      line="${rest%%"$_ferma_nl"*}"
      rest="${rest#*"$_ferma_nl"}"
      case "$line" in
        _ferma_begin | _ferma_end | _ferma_ps1) continue ;;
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
  # The last line of PROMPT_COMMAND without bash-preexec. Prompt commands added after the eval:
  # ours go to the ends again, and this prompt starts no command (the ones after this still
  # run). bash-preexec loaded after the eval: its hooks from here on.
  _ferma_end() {
    local code=$? pc="${PROMPT_COMMAND-}"
    _ferma_in_prompt=
    _ferma_done $code
    if [[ -n "${bash_preexec_imported-}" ]]; then
      _ferma_with_ps1
      _ferma_use_bp
      _ferma_a
    elif [[ "$pc" == "_ferma_begin${_ferma_nl}"* && "$pc" == *"${_ferma_nl}_ferma_end" ]]; then
      _ferma_a last
      _ferma_ready=1
    else
      _ferma_others
      PROMPT_COMMAND="_ferma_begin${_ferma_nl}${_ferma_left:+$_ferma_left${_ferma_nl}}_ferma_end"
      _ferma_a
    fi
    _ferma_ret $code
  }
  # PROMPT_COMMAND of others with the line _ferma_ps1 last, or before the last line of
  # bash-preexec: what runs after that is a command typed to it.
  _ferma_with_ps1() {
    _ferma_others
    local bp=__bp_interactive_mode
    if [[ "$_ferma_left" == "$bp" ]]; then
      PROMPT_COMMAND="_ferma_ps1${_ferma_nl}$bp"
    elif [[ "$_ferma_left" == *"${_ferma_nl}$bp" ]]; then
      PROMPT_COMMAND="${_ferma_left%"${_ferma_nl}$bp"}${_ferma_nl}_ferma_ps1${_ferma_nl}$bp"
    else
      PROMPT_COMMAND="${_ferma_left:+$_ferma_left${_ferma_nl}}_ferma_ps1"
    fi
  }
  # The last line of PROMPT_COMMAND with bash-preexec (or the one before its own last line).
  _ferma_ps1() {
    local code=$? pc="${PROMPT_COMMAND-}"
    if [[ "$pc" == *"${_ferma_nl}_ferma_ps1" || "$pc" == _ferma_ps1 || "$pc" == *"${_ferma_nl}_ferma_ps1${_ferma_nl}__bp_interactive_mode" || "$pc" == "_ferma_ps1${_ferma_nl}__bp_interactive_mode" ]]; then
      _ferma_a last
    else
      _ferma_with_ps1
      _ferma_a
    fi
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
    if [[ "${BASH_COMMAND-}" == _ferma_begin || -n "${_ferma_in_prompt-}" || "${FUNCNAME[1]-}" == _ferma_* ]]; then
      return 0
    fi
    _ferma_preexec
    return 0
  }
  # With bash-preexec: D, and the next command is told by its preexec hook. Our line goes
  # into PROMPT_COMMAND from here (bash-preexec calls this at its installing prompt too, its
  # own lines in place): added at the eval, it would run after the installing line and end
  # the mode in which bash-preexec tells the command typed. Added now, it runs from the next
  # prompt on. A for this prompt: into PS1 when a precmd function runs after this one (it
  # may print, and A printed now would be on a row above the prompt; one that sets PS1, as
  # starship does, leaves the first prompt unmarked), else at once.
  _ferma_precmd() {
    _ferma_status=$?
    _ferma_done
    _ferma_ready=1
    if [[ -z "${_ferma_array-}" ]]; then
      case "${_ferma_nl}${PROMPT_COMMAND-}${_ferma_nl}" in
        *"${_ferma_nl}_ferma_ps1${_ferma_nl}"*) ;;
        *)
          _ferma_with_ps1
          if _ferma_precmd_after; then
            _ferma_a last
          else
            _ferma_a
          fi
          ;;
      esac
    else
      _ferma_a last
    fi
  }
  # Whether a precmd function of others runs after ours.
  _ferma_precmd_after() {
    local f seen=""
    for f in "${precmd_functions[@]}"; do
      if [[ -n "$seen" ]] && builtin declare -F "$f" >/dev/null; then
        return 0
      fi
      if [[ "$f" == _ferma_precmd ]]; then
        seen=1
      fi
    done
    return 1
  }
  _ferma_use_bp() {
    _ferma_bp=1
    precmd_functions+=(_ferma_precmd)
    preexec_functions+=(_ferma_preexec)
  }
  # PROMPT_COMMAND as an array (bash 5.1 and later) is left as it is: A only, in PS1.
  if [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    _ferma_array=1
  fi
  if [[ -n "${bash_preexec_imported-}" ]]; then
    _ferma_use_bp
  elif [[ -n "${_ferma_array-}" ]]; then
    _ferma_a last
  else
    if [[ -z "$(builtin trap -p DEBUG)" ]]; then
      builtin trap '_ferma_debug' DEBUG
    fi
    PROMPT_COMMAND="_ferma_begin${_ferma_nl}${PROMPT_COMMAND:+$PROMPT_COMMAND${_ferma_nl}}_ferma_end"
  fi
fi
