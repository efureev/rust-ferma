# Ferma shell integration for bash: OSC 133 marks (FR-HIS-8). Not added by itself; in
# ~/.bashrc: eval "$(fermactl shell-integration bash)". A marks the row a prompt starts on,
# C the start of a typed command, D its end with the exit code. bash 3.2 of macOS has no hook
# before a command: the DEBUG trap stands in for one, as in bash-preexec, whose hooks are used
# when it is loaded. With a DEBUG trap of another program only prompts are marked. No
# return at the top here: in an eval it would end the file that holds the eval.
if [[ -z "${_ferma_marks-}" && $- == *i* ]]; then
  _ferma_marks=1
  # PROMPT_COMMAND starts with _ferma_begin and ends with _ferma_prompt; the trap ignores
  # what runs between them. Both hand the exit code on to the prompt commands after them.
  _ferma_begin() {
    local code=$?
    _ferma_in_prompt=1
    if [[ -n "${_ferma_ran-}" ]]; then
      _ferma_status=$code
    fi
    return $code
  }
  _ferma_prompt() {
    local code=$?
    if [[ -n "${_ferma_ran-}" ]]; then
      builtin printf '\e]133;D;%s\a' "${_ferma_status:-$code}"
      _ferma_ran=
    fi
    builtin printf '\e]133;A\a'
    _ferma_in_prompt=
    # Prompt commands added after the eval go between the two again. The ones after this
    # prompt command still run this time, so this prompt starts no command.
    local pc="$PROMPT_COMMAND" part kept="" nl=$'\n'
    if [[ -n "${bash_preexec_imported-}" ]] || [[ "$pc" == "_ferma_begin;"* && "$pc" == *";_ferma_prompt" ]]; then
      _ferma_ready=1
    else
      pc="${pc//$nl/;};"
      while [[ -n "$pc" ]]; do
        part="${pc%%;*}"
        pc="${pc#*;}"
        case "${part//[[:space:]]/}" in
          "" | _ferma_begin | _ferma_prompt) ;;
          *) kept="${kept:+$kept;}$part" ;;
        esac
      done
      PROMPT_COMMAND="_ferma_begin;${kept:+$kept;}_ferma_prompt"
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
  # and subshells are not commands, nor are our own functions under set -T. Returns 0 always:
  # with extdebug another code would skip the command.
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
    _ferma_precmd() {
      _ferma_status=$?
      _ferma_prompt
    }
    precmd_functions+=(_ferma_precmd)
    preexec_functions+=(_ferma_preexec)
  else
    if [[ -z "$(builtin trap -p DEBUG)" ]]; then
      builtin trap '_ferma_debug' DEBUG
    fi
    PROMPT_COMMAND="_ferma_begin;${PROMPT_COMMAND:+$PROMPT_COMMAND;}_ferma_prompt"
  fi
fi
