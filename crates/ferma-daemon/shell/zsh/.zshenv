# Ferma shell integration (FR-HIS-8, docs/settings.md): Ferma started zsh with ZDOTDIR here.
# The user's ZDOTDIR comes back first, so zsh reads their own .zshenv, .zprofile, .zshrc and
# .zlogin as always; an interactive shell then gets the command marks.
if [[ -n "${FERMA_ZDOTDIR+set}" ]]; then
  ZDOTDIR="$FERMA_ZDOTDIR"
  unset FERMA_ZDOTDIR
else
  unset ZDOTDIR
fi
if [[ -f "${ZDOTDIR:-$HOME}/.zshenv" ]]; then
  builtin source "${ZDOTDIR:-$HOME}/.zshenv"
fi
if [[ -o interactive && -n "${FERMA_SHELL_INTEGRATION-}" ]]; then
  builtin source "$FERMA_SHELL_INTEGRATION/ferma.zsh"
fi
