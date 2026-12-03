# mise-en-place: activate eagerly, so tools are on PATH before the prompt.
# Completion comes from Homebrew's site-functions/_mise, which compinit
# (lazy/60-completion.zsh) picks up; nothing to load here.
if (( $+commands[mise] )); then
  eval "$(mise activate zsh)"
else
  print -u2 "mise not found: add it to the Brewfile (config/brew) and run brew bundle --global."
fi

# No roles file: mise sees no role's tools (kubectl, java, go, ...) until
# scripts/bootstrap.sh chooses them, so say so in every new shell until then.
if [[ ! -r "${XDG_CONFIG_HOME:-$HOME/.config}/dotfiles/roles" ]]; then
  print -u2 "dotfiles: no roles chosen for this machine yet. Run ~/.dotfiles/scripts/bootstrap.sh (it keeps every role) or see scripts/roles.sh."
fi
