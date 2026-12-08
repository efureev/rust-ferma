# Ferma shell integration for zsh: OSC 133 marks (FR-HIS-8). A marks the row a prompt
# starts on, C the start of a typed command, D its end with the exit code. Added by Ferma
# itself; by hand: eval "$(fermactl shell-integration zsh)" in ~/.zshrc. No `return` here:
# in an eval it would end the file that holds the eval.
if [[ -z "${_ferma_marks-}" ]]; then
  typeset -g _ferma_marks=1 _ferma_ran=0
  _ferma_precmd() {
    local code=$?
    if (( _ferma_ran )); then
      builtin print -n "\e]133;D;${code}\a"
      _ferma_ran=0
    fi
    builtin print -n "\e]133;A\a"
  }
  _ferma_preexec() {
    _ferma_ran=1
    builtin print -n "\e]133;C\a"
  }
  autoload -Uz add-zsh-hook
  add-zsh-hook precmd _ferma_precmd
  add-zsh-hook preexec _ferma_preexec
fi
