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
  # FR-IN-12: Ferma sends Option+← and Option+→ as Meta+B and Meta+F (ESC b, ESC f) on the
  # main screen, as Alt+arrows to a program on the alternate screen (tmux hands them on): the
  # cursor goes to the start of the word on its left, to the end of the word on its right; only
  # spaces part words. The emacs keymap only: in the vi ones ESC b is Esc pressed and then b.
  # Bound at the first prompt, once the user's files have run, and only where they bound
  # nothing to these keys or a plain word motion (the defaults).
  _ferma_word_left() {
    # Built in and linear: a pattern over LBUFFER took seconds on a pasted line of 30 KB.
    zle vi-backward-blank-word
  }
  _ferma_word_right() {
    emulate -L zsh -o extendedglob
    local r=$RBUFFER
    repeat ${NUMERIC:-1}; do
      r=${r##[[:space:]]#}
      r=${r##[^[:space:]]#}
    done
    CURSOR=$(( ${#BUFFER} - ${#r} ))
  }
  _ferma_keys() {
    add-zsh-hook -d precmd _ferma_keys
    zle -N _ferma_word_left
    zle -N _ferma_word_right
    local k w
    for k w in '^[b' _ferma_word_left '^[f' _ferma_word_right '^[[1;3D' _ferma_word_left '^[[1;3C' _ferma_word_right; do
      case "${$(bindkey -M emacs $k)##* }" in
        undefined-key|backward-word|forward-word|emacs-backward-word|emacs-forward-word)
          bindkey -M emacs $k $w ;;
      esac
    done
    # zsh-autosuggestions: Option+→ at the end takes the next word of the suggestion.
    if (( ${+ZSH_AUTOSUGGEST_PARTIAL_ACCEPT_WIDGETS} )); then
      ZSH_AUTOSUGGEST_PARTIAL_ACCEPT_WIDGETS+=(_ferma_word_right)
    fi
  }
  autoload -Uz add-zsh-hook
  add-zsh-hook precmd _ferma_precmd
  add-zsh-hook preexec _ferma_preexec
  add-zsh-hook precmd _ferma_keys
fi
