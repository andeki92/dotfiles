#!/usr/bin/env bash
# roles.sh: choose this machine's roles, and link their mise tools.
#
#   scripts/roles.sh                 list the roles, starring this machine's
#   scripts/roles.sh infra agents    choose exactly these roles
#   scripts/roles.sh --all           choose every role
#   scripts/roles.sh --none          choose none: the base set only
#   scripts/roles.sh --sync          relink from the choice already made
#   scripts/roles.sh --chosen        print the chosen roles, one per line
#   scripts/roles.sh --available     print every role, one per line
#
# A role is config/mise/.config/mise/roles/<role>.toml (its mise tools) plus
# the `if role?("<role>")` blocks in the Brewfile (its Homebrew packages).
# The choice is one machine-local file, never committed:
# $XDG_CONFIG_HOME/dotfiles/roles, a role per line. The Brewfile reads it, and
# mise sees the chosen roles through the links this script keeps in
# ~/.config/mise/conf.d/. With no file the Brewfile installs every role but
# mise links none; scripts/bootstrap.sh writes the file (every role) on a
# machine that has none.

# Runs with macOS's bash 3.2: no associative arrays, and an array that can be
# empty is expanded as ${a[@]+"${a[@]}"} for set -u.
set -euo pipefail

DOTFILES_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROLES_SRC="$DOTFILES_ROOT/config/mise/.config/mise/roles"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
ROLES_FILE="$CONFIG_HOME/dotfiles/roles"
MISE_DIR="$CONFIG_HOME/mise"
CONF_D="$MISE_DIR/conf.d"

die() { printf 'roles: %s\n' "$*" >&2; exit 1; }
usage() { sed -n '2,/^$/s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"; }

available=()
for f in "$ROLES_SRC"/*.toml; do
  [[ -e "$f" ]] || continue
  f="${f##*/}"
  available+=("${f%.toml}")
done
(( ${#available[@]} )) || die "no roles in $ROLES_SRC"

contains() { # contains <word> [item...]
  local word="$1" item
  shift
  for item in "$@"; do
    if [[ "$item" == "$word" ]]; then return 0; fi
  done
  return 1
}

# The chosen roles, one per line: the roles file without its comments, or
# every role when there is no file.
chosen_roles() {
  if [[ -f "$ROLES_FILE" ]]; then
    sed 's/#.*//' "$ROLES_FILE" | tr -s '[:space:]' '\n' | grep -v '^$' || true
  else
    printf '%s\n' "${available[@]}"
  fi
}

write_roles() {
  local r
  for r in "$@"; do
    contains "$r" "${available[@]}" || die "unknown role '$r' (roles: ${available[*]})"
  done
  mkdir -p "${ROLES_FILE%/*}"
  {
    echo "# This machine's dotfiles roles, one per line (scripts/roles.sh)."
    if (( $# )); then printf '%s\n' "$@"; fi
  } > "$ROLES_FILE"
  echo "Wrote $ROLES_FILE: ${*:-no roles}"
}

sync_links() {
  local chosen=() r link target
  while IFS= read -r r; do chosen+=("$r"); done < <(chosen_roles)
  for r in ${chosen[@]+"${chosen[@]}"}; do
    contains "$r" "${available[@]}" || die "unknown role '$r' in $ROLES_FILE (roles: ${available[*]})"
  done

  # A folded ~/.config/mise is a link into this repo, and conf.d/ would be
  # written inside it.
  if [[ -L "$MISE_DIR" ]]; then
    die "$MISE_DIR is a link into the repo (stow folded it). Fix: stow -D mise && mkdir -p $CONF_D && stow mise"
  fi
  if [[ ! -d "$MISE_DIR/roles" ]]; then
    echo "roles: $MISE_DIR/roles is missing: stow mise, then run scripts/roles.sh --sync" >&2
    return 1
  fi
  mkdir -p "$CONF_D"

  for r in "${available[@]}"; do
    link="$CONF_D/$r.toml"
    target="../roles/$r.toml"
    if contains "$r" ${chosen[@]+"${chosen[@]}"}; then
      if [[ -L "$link" && "$(readlink "$link")" == "$target" ]]; then
        :
      elif [[ -e "$link" || -L "$link" ]]; then
        echo "  ! $link isn't this script's link: left alone" >&2
      else
        ln -s "$target" "$link"
        echo "  + $r"
      fi
    elif [[ -L "$link" && "$(readlink "$link")" == "$target" ]]; then
      rm "$link"
      echo "  - $r"
    fi
  done

  # Links to a role the repo no longer has.
  for link in "$CONF_D"/*.toml; do
    [[ -L "$link" && ! -e "$link" ]] || continue
    [[ "$(readlink "$link")" == ../roles/*.toml ]] || continue
    rm "$link"
    echo "  - ${link##*/} (no longer a role)"
  done
}

show() {
  local chosen=() r mark
  while IFS= read -r r; do chosen+=("$r"); done < <(chosen_roles)
  if [[ ! -f "$ROLES_FILE" ]]; then
    echo "No $ROLES_FILE yet: the Brewfile installs every role, but mise links none until scripts/bootstrap.sh runs."
  fi
  for r in "${available[@]}"; do
    mark=" "
    if contains "$r" ${chosen[@]+"${chosen[@]}"}; then mark="*"; fi
    printf ' %s %s\n' "$mark" "$(sed -n '1s/^# *//p' "$ROLES_SRC/$r.toml")"
  done
}

# After a new choice: link the roles when mise is stowed, and say what
# installs and removes the packages.
after_write() {
  if [[ -d "$MISE_DIR/roles" ]]; then sync_links; fi
  echo "Then: scripts/bootstrap.sh (or brew bundle --global && mise install)."
  echo "To remove what a dropped role installed: brew bundle cleanup --global --force && mise prune"
}

case "${1:-}" in
  "") show ;;
  --chosen) chosen_roles ;;
  --available) printf '%s\n' "${available[@]}" ;;
  --sync) sync_links ;;
  --all) write_roles "${available[@]}"; after_write ;;
  --none) write_roles; after_write ;;
  -h | --help) usage ;;
  -*) usage >&2; exit 2 ;;
  *) write_roles "$@"; after_write ;;
esac
