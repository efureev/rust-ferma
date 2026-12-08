# Ferma shell integration for bash: OSC 133 marks (FR-HIS-8). Not added by itself; in
# ~/.bashrc: eval "$(fermactl shell-integration bash)". A marks the row a prompt starts on,
# C the start of a typed command, D its end with the exit code. bash 3.2 of macOS has no hook
# before a command: the DEBUG trap stands in for one, as in bash-preexec, whose hooks are used
# when it is loaded first. With a DEBUG trap of another program only prompts are marked. No
# return at the top here: in an eval it would end the file that holds the eval.
if [[ -z "${_ferma_marks-}" && $- == *i* ]]; then
  _ferma_marks=1
  _ferma_nl=$'\n'
  _ferma_ps1='\[\e]133;A\a\]'
  # PROMPT_COMMAND starts with the line _ferma_begin and ends with the line _ferma_prompt;
  # the trap ignores what runs between them. Lines, not semicolons: the prompt commands of
  # others stay as they were, a trailing ; or & and if ... fi over lines included. All of
  # them hand the exit code on to the prompt commands after them.
  _ferma_begin() {
    local code=$?
    _ferma_in_prompt=1
    if [[ -n "${_ferma_ran-}" ]]; then
      _ferma_status=$code
    fi
    return $code
  }
  _ferma_pass() {
    return $?
  }
  _ferma_code() {
    return "$1"
  }
  # The end of the command and the next prompt. $1: last says this runs after every other
  # prompt command, so A can go into PS1, written after the job notices bash prints once the
  # prompt commands ran. Else a later one may set PS1 yet: A goes out at once, and this
  # prompt starts no command (the ones after this still run).
  _ferma_prompt() {
    local code=$?
    if [[ -n "${_ferma_ran-}" ]]; then
      builtin printf '\e]133;D;%s\a' "${_ferma_status:-$code}"
      _ferma_ran=
    fi
    _ferma_in_prompt=
    if [[ "$1" == last ]]; then
      if [[ "$PS1" != *"$_ferma_ps1"* ]]; then
        PS1="$_ferma_ps1$PS1"
      fi
      _ferma_ready=1
    elif [[ "$PS1" != *"$_ferma_ps1"* ]]; then
      builtin printf '\e]133;A\a'
    fi
    return $code
  }
  # The last line of PROMPT_COMMAND. Prompt commands added after the eval: ours go to the
  # ends again; where they stood in the text of others, a command that passes the code on.
  _ferma_end() {
    local code=$? pc="$PROMPT_COMMAND"
    if [[ "$pc" == "_ferma_begin${_ferma_nl}"* && "$pc" == *"${_ferma_nl}_ferma_end" ]]; then
      _ferma_code $code
      _ferma_prompt last
    else
      pc="${pc//_ferma_begin${_ferma_nl}/}"
      pc="${pc%${_ferma_nl}_ferma_end}"
      pc="${pc//_ferma_begin/_ferma_pass}"
      pc="${pc//_ferma_end/_ferma_pass}"
      PROMPT_COMMAND="_ferma_begin${_ferma_nl}${pc:+$pc${_ferma_nl}}_ferma_end"
      _ferma_code $code
      _ferma_prompt
    fi
    return $code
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
    if [[ -n "${COMP_LINE-}" || -n "${READLINE_POINT+x}" || "${BASH_SUBSHELL:-0}" != 0 ]]; then
      return 0
    fi
    if [[ "$BASH_COMMAND" == _ferma_begin || -n "${_ferma_in_prompt-}" || "${FUNCNAME[1]-}" == _ferma_* ]]; then
      return 0
    fi
    _ferma_preexec
    return 0
  }
  if [[ -n "${bash_preexec_imported-}" ]]; then
    # Last of the precmd functions, as above: one added later goes before it for the next
    # prompt.
    _ferma_precmd() {
      _ferma_status=$?
      local n=${#precmd_functions[@]} f
      if [[ "${precmd_functions[n-1]}" == _ferma_precmd ]]; then
        _ferma_prompt last
      else
        local -a kept=()
        for f in "${precmd_functions[@]}"; do
          if [[ "$f" != _ferma_precmd ]]; then
            kept+=("$f")
          fi
        done
        precmd_functions=("${kept[@]}" _ferma_precmd)
        _ferma_prompt
      fi
    }
    precmd_functions+=(_ferma_precmd)
    preexec_functions+=(_ferma_preexec)
  else
    if [[ -z "$(builtin trap -p DEBUG)" ]]; then
      builtin trap '_ferma_debug' DEBUG
    fi
    PROMPT_COMMAND="_ferma_begin${_ferma_nl}${PROMPT_COMMAND:+$PROMPT_COMMAND${_ferma_nl}}_ferma_end"
  fi
fi
