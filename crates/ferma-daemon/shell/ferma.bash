# Ferma shell integration for bash: OSC 133 marks (FR-HIS-8). Not added by itself; in
# ~/.bashrc: eval "$(fermactl shell-integration bash)". A marks the row a prompt starts on,
# D the end of the command before it with its code. bash 3.2 of macOS has no hook before a
# command runs, so commands get no duration here. No `return` here: in an eval it would end
# the file that holds the eval.
if [[ -z "${_ferma_marks-}" && $- == *i* ]]; then
  _ferma_marks=1
  _ferma_prompt() {
    local code=$?
    if [[ -n "${_ferma_seen-}" ]]; then
      builtin printf '\e]133;D;%s\a' "$code"
    fi
    _ferma_seen=1
    builtin printf '\e]133;A\a'
    return $code
  }
  PROMPT_COMMAND="_ferma_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
fi
