# Update management for package managers and tools
# Provides notifications and commands for keeping tools updated

# Directory to store timestamps of last updates
UPDATE_TIMESTAMPS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/zsh/updates"
mkdir -p "$UPDATE_TIMESTAMPS_DIR"

# Config - how often to remind for updates (in days)
: ${UPDATE_REMINDER_DAYS:=3}  # Default to 3 days if not set elsewhere

# ==== Update Functions ====

# Homebrew this account can write. On a machine where another account owns
# it, keeping it current is that account's job, so update_brew and the
# reminder leave it alone. HOMEBREW_PREFIX is eager/30-brew.zsh's.
_brew_ours() {
  [[ -n "${HOMEBREW_PREFIX:-}" && -w "$HOMEBREW_PREFIX/Cellar" ]]
}

# Update Homebrew and all packages
update_brew() {
  if ! _brew_ours; then
    local owner
    zmodload -F zsh/stat b:zstat 2>/dev/null
    owner="$(zstat -s +uid "${HOMEBREW_PREFIX:-/opt/homebrew}/Cellar" 2>/dev/null)"
    echo "Homebrew belongs to ${owner:-another account}: as ${owner:-that account}, run brew update && brew upgrade"
    return 0
  fi
  echo "Updating Homebrew and packages..."
  brew update && brew upgrade && brew cleanup
  touch "$UPDATE_TIMESTAMPS_DIR/brew-update"
  echo "Homebrew update completed on $(date)"
}

# Update mise tools
update_mise() {
  echo "Updating mise and managed tools..."
  mise upgrade
  touch "$UPDATE_TIMESTAMPS_DIR/mise-update"
  echo "mise update completed on $(date)"
}

# Update 1st (0th's workflow CLI) when this machine has it. It replaces itself
# in cargo's bin folder and, on macOS, asks the Keychain to trust the new
# build, which needs this terminal. The newer release is named at each
# Claude session's start.
update_1st() {
  (( $+commands[1st] )) || return 0
  1st self update
}

# The dotfiles repo this shell was stowed from: ~/.config/zsh links into it.
_dotfiles_root() {
  local zdir="${XDG_CONFIG_HOME:-$HOME/.config}/zsh"
  zdir="${zdir:A}"
  [[ "$zdir" == */config/zsh/.config/zsh ]] || return 1
  print -r -- "${zdir%/config/zsh/.config/zsh}"
}

# Pull the dotfiles' main and re-run bootstrap, which links new files and
# installs what the package lists added. Only on main with no uncommitted
# changes: a checkout with work in progress is left alone.
update_dotfiles() {
  local repo branch
  repo="$(_dotfiles_root)" || { echo "update_dotfiles: ~/.config/zsh isn't stowed from a dotfiles repo" >&2; return 1; }
  branch="$(git -C "$repo" symbolic-ref --short -q HEAD)"
  if [[ "$branch" != main ]]; then
    echo "update_dotfiles: $repo is on ${branch:-a detached HEAD}, not main: left alone"
    return 0
  fi
  if [[ -n "$(git -C "$repo" status --porcelain --untracked-files=no)" ]]; then
    echo "update_dotfiles: $repo has uncommitted changes: left alone"
    return 0
  fi
  echo "Updating the dotfiles in $repo..."
  git -C "$repo" pull --ff-only &&
    "$repo/scripts/bootstrap.sh" &&
    touch "$UPDATE_TIMESTAMPS_DIR/dotfiles-update" &&
    echo "Dotfiles update completed on $(date). Start a new shell (rl) to load it."
}

# Update everything: the dotfiles first, since a pull can change what the
# others install.
update_all() {
  update_dotfiles
  update_brew
  update_mise
  update_1st
  echo "All updates completed!"
}

# ==== Check Functions ====

# Check if an update is needed based on timestamp file
_needs_update() {
  local timestamp_file="$UPDATE_TIMESTAMPS_DIR/$1-update"

  # Up to date when the timestamp was touched less than UPDATE_REMINDER_DAYS
  # ago. A glob qualifier (m: modified, h: hours) reads the age without
  # stat, whose flags differ between macOS and Linux. Missing file: due.
  local -a fresh=( $timestamp_file(N.mh-$(( UPDATE_REMINDER_DAYS * 24 ))) )
  (( ! $#fresh ))
}

# ==== Reminder System ====

# Check for updates needed and notify if so
check_updates() {
  local updates_needed=()

  if _needs_update "dotfiles"; then
    local repo
    # Only a checkout update_dotfiles would update: main, read without git.
    repo="$(_dotfiles_root)" && [[ -f "$repo/.git/HEAD" && "$(<"$repo/.git/HEAD")" == "ref: refs/heads/main" ]] &&
      updates_needed+=("dotfiles")
  fi

  if _brew_ours && _needs_update "brew"; then
    updates_needed+=("Homebrew")
  fi

  if _needs_update "mise"; then
    updates_needed+=("mise")
  fi

  if (( ${#updates_needed[@]} > 0 )); then
    echo "📦 Updates available for: ${updates_needed[*]}"
    echo "Run 'update_all' to update everything, or:"
    [[ " ${updates_needed[*]} " =~ " dotfiles " ]] && echo "- 'update_dotfiles' for the dotfiles"
    [[ " ${updates_needed[*]} " =~ " Homebrew " ]] && echo "- 'update_brew' for Homebrew"
    [[ " ${updates_needed[*]} " =~ " mise " ]] && echo "- 'update_mise' for mise"
  fi
}

# ==== Aliases ====

# Set up aliases for update commands
alias brewup="update_brew"
alias dotup="update_dotfiles"
alias miseup="update_mise"
alias updateall="update_all"

# ==== Auto-check on startup ====

# Run the check deferred so it doesn't slow down startup. -1 -2: zsh-defer
# sends a task's stdout and stderr to /dev/null by default, which hid this
# reminder.
zsh-defer -1 -2 check_updates
