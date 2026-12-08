# Ferma shell integration for bash: OSC 133 marks (FR-HIS-8). Not added by itself; in
# ~/.bashrc: eval "$(fermactl shell-integration bash)". A marks the row a prompt starts on,
# C the start of a typed command, D its end with the exit code. bash 3.2 of macOS has no hook
# before a command: the DEBUG trap stands in for one, as in bash-preexec, whose hooks are used
# when it is loaded. With a DEBUG trap of someone else's only prompts are marked. No
# `return` here: in an eval it would end the file that holds the eval.
if [[ -z "${_ferma_marks-}" && $- == *i* ]]; then
  _ferma_marks=1
  _ferma_prompt() {
    if [[ -n "${_ferma_ran-}" ]]; then
      builtin printf '\e]133;D;%s\a' "${_ferma_status:-0}"
      _ferma_ran=
    fi
    builtin printf '\e]133;A\a'
    _ferma_ready=1
  }
  # The exit code of the user's command, as PROMPT_COMMAND starts.
  _ferma_end() {
    _ferma_status=$?
  }
  # Before a command: the first one after a prompt is the user's. An empty line or Ctrl+C
  # runs none: PROMPT_COMMAND comes first, and is not one.
  _ferma_preexec() {
    if [[ "$BASH_COMMAND" == _ferma_end ]]; then
      _ferma_ready=
    elif [[ -n "${_ferma_ready-}" ]]; then
      _ferma_ready=
      _ferma_ran=1
      builtin printf '\e]133;C\a'
    fi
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
      builtin trap '_ferma_preexec' DEBUG
    fi
    PROMPT_COMMAND="_ferma_end;${PROMPT_COMMAND:+$PROMPT_COMMAND;}_ferma_prompt"
  fi
fi
