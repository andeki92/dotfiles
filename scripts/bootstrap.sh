#!/usr/bin/env bash
# bootstrap.sh: set this machine up from the repo, or bring it up to date.
# Safe to re-run. Needs git and curl and nothing else (it installs the build
# tools on Ubuntu/WSL, then Homebrew, then stow, itself), and runs with
# macOS's bash 3.2.
#
#   scripts/bootstrap.sh                          everything, for the chosen roles
#   scripts/bootstrap.sh --roles "infra agents"   choose the roles first
#   scripts/bootstrap.sh --roles all              (or none)
#   scripts/bootstrap.sh --dry-run                print the steps, change nothing
#
# 0. on Linux, the build tools from apt (sudo, only if one is missing); then
#    Homebrew (installed if missing), then stow from it: step 2 needs stow,
#    and `brew bundle` can't supply it, because the Brewfile it reads only
#    reaches ~/.config/homebrew/ through stow
# 1. work out the roles: --roles, the roles file, or every role (no file yet)
# 2. stow the packages for this OS and these roles (--dry-run simulates it)
# 3. write the roles and link their mise tools (scripts/roles.sh)
# 4. brew bundle --global, then mise install, then lefthook's git hooks
# 5. scripts/installers.sh, Claude Code's status line (built here with cargo)
#    and scripts/post-stow.sh
# 6. herdr's setup, then each chosen role's (agents: atuin, and Pi off macOS)
#
# Homebrew another account owns, as on a machine whose admin account keeps it
# while this one runs the work, is read and never written: the run installs
# nothing with it, prints what that account should install, and goes on.

set -euo pipefail

DOTFILES_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCRIPTS="$DOTFILES_ROOT/scripts"
# As config/zsh/.zshenv sets it, for a first run from a shell that hasn't read
# it yet (bash on a fresh machine). `brew bundle --global` only looks in
# ~/.config/homebrew/, where stow puts the Brewfile, when this is set;
# otherwise it wants ~/.Brewfile and stops with "No Brewfile found".
export XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
cd "$DOTFILES_ROOT" # .stowrc's --dir=./config is relative to the repo root

dry=0
roles=""
while (( $# )); do
  case "$1" in
    -n | --dry-run) dry=1 ;;
    --roles)
      [[ $# -ge 2 ]] || { echo "--roles needs a list, such as \"infra agents\"" >&2; exit 2; }
      roles="$2"
      shift
      ;;
    -h | --help) sed -n '2,/^$/s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

step() { printf '\n==> %s\n' "$*"; }
run() {
  printf '  $ %s\n' "$*"
  if (( ! dry )); then "$@"; fi
}
warn() { printf '  ! %s\n' "$*" >&2; }

case "$(uname -s)" in
  Darwin) os=macos ;;
  Linux)
    if [[ -e /proc/sys/fs/binfmt_misc/WSLInterop || -n "${WSL_DISTRO_NAME:-}" ]] ||
      grep -qi microsoft /proc/version 2>/dev/null; then
      os=wsl
    else
      os=linux
    fi
    ;;
  *) echo "unsupported OS: $(uname -s)" >&2; exit 1 ;;
esac

# --- 0. The system's build tools (Linux), then Homebrew, then stow. zsh
# comes later, from the Brewfile.
#
# On Linux, Homebrew needs a compiler, make and a few tools it doesn't install
# itself, and native npm modules (node-pty, for Pi's extensions) are built with
# them against the system's own libraries, so they come from the distro, not
# the Brewfile. On macOS, Homebrew's installer installs the Xcode Command Line
# Tools, which cover the same.
if [[ "$os" != macos ]]; then
  step "Build tools"
  apt_pkgs=(build-essential procps curl file git)
  if command -v apt-get >/dev/null 2>&1; then
    missing=()
    for p in "${apt_pkgs[@]}"; do
      dpkg-query -W -f='${Status}' "$p" 2>/dev/null | grep -q "install ok installed" || missing+=("$p")
    done
    if (( ${#missing[@]} )); then
      run sudo apt-get update
      run sudo apt-get install -y "${missing[@]}"
    else
      echo "  all installed: ${apt_pkgs[*]}"
    fi
  elif command -v make >/dev/null 2>&1 && command -v cc >/dev/null 2>&1 && command -v c++ >/dev/null 2>&1; then
    echo "  using $(command -v make), $(command -v cc), $(command -v c++)"
  else
    echo "Not an apt-based system: install make, a C and C++ compiler, procps, curl," >&2
    echo "file and git with its package manager, then run this again." >&2
    exit 1
  fi
fi

find_brew() {
  local b
  for b in "$(command -v brew 2>/dev/null || true)" /opt/homebrew/bin/brew /usr/local/bin/brew \
    /home/linuxbrew/.linuxbrew/bin/brew "$HOME/.linuxbrew/bin/brew"; do
    if [[ -n "$b" && -x "$b" ]]; then echo "$b"; return 0; fi
  done
  return 1
}
brew_install_url=https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh

step "Homebrew"
brew_bin="$(find_brew || true)"
if [[ -z "$brew_bin" ]]; then
  # The official installer: it asks for sudo once, and on Linux it names any
  # missing build prerequisites (build-essential procps curl file git).
  # shellcheck disable=SC2016 # printed as the command, not run
  printf '  $ /bin/bash -c "$(curl -fsSL %s)"\n' "$brew_install_url"
  if (( ! dry )); then
    /bin/bash -c "$(curl -fsSL "$brew_install_url")"
    brew_bin="$(find_brew || true)"
    [[ -n "$brew_bin" ]] || { echo "Homebrew's installer finished, but no brew was found" >&2; exit 1; }
  fi
fi
brew_ours=1
brew_owner=""
if [[ -n "$brew_bin" ]]; then
  eval "$("$brew_bin" shellenv)" # brew and what it installs on PATH for every step below
  echo "  using $brew_bin"
  brew_prefix="$("$brew_bin" --prefix)"
  # The Cellar is what an install writes, and what brew itself checks.
  brew_cellar="$brew_prefix/Cellar"
  [[ -d "$brew_cellar" ]] || brew_cellar="$brew_prefix"
  if [[ ! -w "$brew_cellar" ]]; then
    brew_ours=0
    if [[ "$os" == macos ]]; then
      brew_owner="$(stat -f %Su "$brew_cellar" 2>/dev/null || true)"
    else
      brew_owner="$(stat -c %U "$brew_cellar" 2>/dev/null || true)"
    fi
    brew_owner="${brew_owner:-the account that owns it}"
    warn "$brew_cellar belongs to $brew_owner, so this run installs nothing with Homebrew"
  fi
fi

# What the Brewfile asks for and Homebrew lacks, as the commands its owner
# runs. `brew bundle list` only reads the Brewfile: the repo's copy, which a
# dry run has before stow places it, with the roles chosen above, which the
# roles file may not hold yet. Whether each entry is there is read from
# Homebrew's folders, since brew run by an account that can't write them may
# try to and fail.
brew_missing_commands() {
  local kind name list missing taps="" formulae="" casks=""
  local repo
  repo="$("$brew_bin" --repository)"
  for kind in tap formula cask; do
    # As an account that can't write Homebrew's lock folder, brew prints the
    # list and then exits non-zero, failing to refresh its API data: keep the
    # list. The base set always has formulae, so an empty one is a failure.
    list="$(HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_DOTFILES_ROLES="$chosen" "$brew_bin" bundle list \
      --file="$DOTFILES_ROOT/config/brew/.config/homebrew/Brewfile" "--$kind" 2>/dev/null)" || true
    if [[ "$kind" == formula && -z "$list" ]]; then return 1; fi
    while IFS= read -r name; do
      [[ -n "$name" ]] || continue
      missing=0
      case "$kind" in
        tap) [[ -d "$repo/Library/Taps/${name%%/*}/homebrew-${name#*/}" ]] || missing=1 ;;
        formula) [[ -e "$brew_prefix/opt/${name##*/}" ]] || missing=1 ;;
        cask) [[ -d "$brew_prefix/Caskroom/${name##*/}" ]] || missing=1 ;;
      esac
      if (( missing )); then
        case "$kind" in
          tap) taps="$taps $name" ;;
          formula) formulae="$formulae $name" ;;
          cask) casks="$casks $name" ;;
        esac
      fi
    done <<< "$list"
  done
  if [[ -n "$taps" ]]; then echo "brew tap$taps"; fi
  if [[ -n "$formulae" ]]; then echo "brew install$formulae"; fi
  if [[ -n "$casks" ]]; then echo "brew install --cask$casks"; fi
}

step "stow"
if command -v stow >/dev/null 2>&1; then
  echo "  using $(command -v stow)"
elif [[ -n "$brew_bin" ]] && (( brew_ours )); then
  run "$brew_bin" install stow
elif [[ -n "$brew_bin" ]]; then
  # Step 2 can't run without it, and this account can't install it.
  warn "stow is missing. As $brew_owner: brew install stow"
  if (( ! dry )); then exit 1; fi
else
  printf '  $ brew install stow\n' # a dry run without Homebrew yet
fi

# --- 1. Which roles: --roles, else the roles file, else (a machine that never
# chose) every role, so nothing it had goes missing. Nothing is written until
# stow has succeeded.
roles_file="${XDG_CONFIG_HOME:-$HOME/.config}/dotfiles/roles"
if [[ -z "$roles" && ! -f "$roles_file" ]]; then roles=all; fi
case "$roles" in
  "") chosen="$("$SCRIPTS/roles.sh" --chosen)"; roles_args=(--sync) ;;
  all) chosen="$("$SCRIPTS/roles.sh" --available)"; roles_args=(--all) ;;
  none) chosen=""; roles_args=(--none) ;;
  *) chosen="$roles"; read -r -a roles_args <<< "$roles" ;;
esac
available=" $("$SCRIPTS/roles.sh" --available | tr '\n' ' ')"
for r in $chosen; do
  [[ "$available" == *" $r "* ]] || { echo "unknown role '$r' (roles:${available% })" >&2; exit 2; }
done
# shellcheck disable=SC2086 # unquoted on purpose: one line, words split
chosen=" $(printf '%s ' $chosen)" # a space on each side of every role
role_on() { [[ "$chosen" == *" $1 "* ]]; }

# The workstation role took your own machine's apps and logins out of the
# base set. A roles file written before it existed lacks it, and that machine
# would quietly stop getting them: say so where it still has them.
if [[ -z "$roles" && -f "$roles_file" ]] && ! role_on workstation; then
  if command -v glab >/dev/null 2>&1 || [[ -L "$HOME/.config/ghostty" ]]; then
    warn "this machine has glab or Ghostty's config, but its roles don't include workstation, which now holds them."
    warn "On your own machine, add it: scripts/roles.sh${chosen}workstation"
  fi
fi

# --- 2. Packages: every machine's, then this OS's, then the roles'.
packages=(atuin brew claude git herdr mise starship yamllint zsh)
if [[ "$os" == macos ]]; then packages+=(rex rex-acp); fi
if [[ "$os" == macos ]] && role_on workstation; then packages+=(asimov ghostty karabiner zed); fi
if role_on agents; then packages+=(pi); fi

# The submodules (zsh-defer) before stow, so their files are there to link.
# A clone without --recurse-submodules leaves them empty, and every zsh then
# runs without deferred loading (eager/15-defer.zsh).
step "Git submodules"
run git -C "$DOTFILES_ROOT" submodule update --init --recursive

step "Linking packages ($os, roles:${chosen% }): ${packages[*]}"
# A tool's own directory exists before stow runs, so stow links the files in
# it and never the directory itself, which would put every file the tool
# writes there into this repo.
own_dirs=("$HOME/.config/mise" "$HOME/.claude" "$HOME/.local/bin" "$HOME/.local/share" "$HOME/.config/pi-sandbox")
if [[ "$os" == macos ]]; then own_dirs+=("$HOME/.config/rex"); fi
for d in "${own_dirs[@]}"; do
  if [[ -L "$d" && "$(cd "$d" && pwd -P)" == "$DOTFILES_ROOT"/* ]]; then
    echo "$d is a link into this repo (stow linked the directory), so what the tool" >&2
    echo "writes there lands in the repo. Move anything untracked out of it, then:" >&2
    echo "  stow -D <package> && mkdir -p $d && scripts/bootstrap.sh" >&2
    exit 1
  fi
done
run mkdir -p "${own_dirs[@]}" "$HOME/.config/mise/conf.d"
if (( dry )); then
  # Read-only, and the step most likely to stop a real run: a real file where
  # a link should go is a conflict, and stow then changes nothing at all.
  printf '  $ stow --simulate --restow %s\n' "${packages[*]}"
  if command -v stow >/dev/null 2>&1; then
    # A dry run goes on past a conflict, so the steps after it still print.
    stow --simulate --restow "${packages[@]}" ||
      warn "a real run stops here: move the conflicting files above aside first"
  else
    warn "stow isn't installed yet, so the dry run can't check for conflicts"
  fi
else
  run stow --restow "${packages[@]}"
fi

# Links stow made for a package the repo has since dropped now point nowhere,
# and stow -D can't find them any more.
repo_name="${DOTFILES_ROOT##*/}"
for l in "$HOME"/.* "$HOME"/.config/* "$HOME"/.config/*/* "$HOME"/.local/bin/*; do
  if [[ -L "$l" && ! -e "$l" && "$(readlink "$l")" == *"$repo_name/config/"* ]]; then
    run rm "$l"
  fi
done

# --- 3. The roles: write the choice (when there is a new one) and link their
# mise tools.
step "Roles: ${chosen# }"
run "$SCRIPTS/roles.sh" "${roles_args[@]}"

# --- 4. Homebrew packages (zsh among them), then mise.
step "Homebrew packages"
if (( brew_ours )) || [[ -z "$brew_bin" ]]; then
  run "${brew_bin:-brew}" bundle --global
elif brew_cmds="$(brew_missing_commands)"; then
  if [[ -n "$brew_cmds" ]]; then
    warn "As $brew_owner, install what this machine's roles ask for and Homebrew lacks:"
    while IFS= read -r line; do printf '      %s\n' "$line" >&2; done <<< "$brew_cmds"
    warn "The steps below go on without them; run this again once they're in."
  else
    echo "  everything the Brewfile asks for is installed"
  fi
else
  warn "couldn't read the Brewfile with $brew_bin: compare brew list with config/brew/.config/homebrew/Brewfile and the roles above"
fi

step "mise tools"
if command -v mise >/dev/null 2>&1; then
  run mise install
  # The tools on PATH for the role setups below.
  if (( ! dry )); then eval "$(mise env -s bash)"; fi
else
  warn "mise not found: the Brewfile installs it (skipped in a dry run)."
fi

# lefthook's hooks live in .git/hooks, per-clone state that never travels with
# the repo: install them here so this machine's commits and pushes run the
# secrets detection and yamllint in lefthook.yaml. Idempotent. A dry run
# never loads mise's tools onto PATH, so it prints the step either way.
step "Git hooks"
if (( dry )) || command -v lefthook >/dev/null 2>&1; then
  run lefthook install
else
  warn "lefthook not found: no git hooks installed, so commits here skip the secrets scan (re-run bootstrap once mise has installed it)"
fi

# --- 5. CLI installers and the git platform config.
step "CLI installers"
run "$SCRIPTS/installers.sh" || warn "an installer failed: see above"

# settings.json runs it from ~/.cargo/bin, whatever cargo's own home is. Cargo
# rebuilds only what changed, so a pull that leaves the crate alone costs
# nothing here.
step "tally: Claude Code's status line and the usage charts"
if (( dry )) || command -v cargo >/dev/null 2>&1; then
  run cargo install --quiet --locked --root "$HOME/.cargo" --path "$SCRIPTS/tally" ||
    warn "tally didn't build: see above. Any earlier build stays in place."
else
  warn "cargo not found: Claude Code has no status line until the rust role is on (scripts/roles.sh), then run this again"
fi

# Rex runs it from there too (config/rex, cmd+i).
step "grove: a project's tasks as a tree"
if (( dry )) || command -v cargo >/dev/null 2>&1; then
  run cargo install --quiet --locked --root "$HOME/.cargo" --path "$SCRIPTS/grove" ||
    warn "grove didn't build: see above. Any earlier build stays in place."
else
  warn "cargo not found: no grove until the rust role is on (scripts/roles.sh), then run this again"
fi

step "Git platform config"
run "$SCRIPTS/post-stow.sh"

# worktree-sweep's launchd job runs an installed copy of its script, so a pull
# that changes the script needs a reinstall. Only where it was installed by
# hand: its config (which folders to sweep) is machine-local.
if [[ "$os" == macos && -f "$HOME/Library/LaunchAgents/local.worktree-sweep.plist" ]]; then
  step "worktree-sweep"
  run "$SCRIPTS/worktree-sweep/worktree-sweepctl" install || warn "worktree-sweep install failed: see above"
fi

# snapshot-thinner's job runs an installed copy too, and likewise only where
# it was installed by hand.
if [[ "$os" == macos && -f "$HOME/Library/LaunchAgents/local.snapshot-thinner.plist" ]]; then
  step "snapshot-thinner"
  run "$SCRIPTS/snapshot-thinner/snapshot-thinnerctl" install || warn "snapshot-thinner install failed: see above"
fi

# --- 6. herdr, then each role's own setup.
step "herdr"
if command -v herdr >/dev/null 2>&1; then
  run "$SCRIPTS/herdr-setup.sh"
else
  warn "herdr not found: skipped scripts/herdr-setup.sh"
fi

if role_on agents; then
  step "Role agents"
  run "$SCRIPTS/atuin-setup.sh" || warn "atuin-setup failed: see above"
  run "$SCRIPTS/pi-setup.sh"
fi

# The shell this ran from may not have Homebrew on its PATH (Linux, fresh
# install), so name the zsh by its full path.
zsh_bin="$(command -v zsh 2>/dev/null || echo zsh)"
step "Done. Start a new shell to pick it all up: exec $zsh_bin"
if [[ "${SHELL##*/}" != zsh && "$zsh_bin" == /* ]]; then
  echo "  Your login shell is $SHELL. To make zsh the default:"
  if ! grep -qx "$zsh_bin" /etc/shells 2>/dev/null; then
    echo "    echo $zsh_bin | sudo tee -a /etc/shells"
  fi
  echo "    chsh -s $zsh_bin"
fi
