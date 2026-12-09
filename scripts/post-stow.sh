#!/usr/bin/env bash
# One-shot post-stow setup: link the platform-specific git config,
# then report (via git itself) which email resolves in which context.
# Rules are discovered dynamically from the config file, not hardcoded.
# Safe to re-run any number of times.

set -euo pipefail

GIT_CONFIG_DIR="$HOME/.config/git"
PLATFORM_LINK="$GIT_CONFIG_DIR/config-platform"
LOCAL_DIR="$GIT_CONFIG_DIR/local"

if [[ ! -d "$GIT_CONFIG_DIR" ]]; then
  echo "$GIT_CONFIG_DIR does not exist — run scripts/bootstrap.sh (or \`stow -R git\`) first" >&2
  exit 1
fi

case "$(uname)" in
  Darwin)
    target="$GIT_CONFIG_DIR/config-macos"
    ;;
  Linux)
    if [[ -e /proc/sys/fs/binfmt_misc/WSLInterop ]] || \
       [[ "$(uname -r)" =~ [Mm]icrosoft ]] || \
       [[ -n "${WSL_DISTRO_NAME:-}" ]]; then
      target="$GIT_CONFIG_DIR/config-wsl"
    else
      target="$GIT_CONFIG_DIR/config-linux"
    fi
    ;;
  *)
    echo "Unsupported platform: $(uname)" >&2
    exit 1
    ;;
esac

if [[ ! -f "$target" ]]; then
  echo "Expected platform config not found: $target" >&2
  exit 1
fi

ln -sf "$target" "$PLATFORM_LINK"
echo "Linked $PLATFORM_LINK -> $target"
echo

# --- WSL: Git for Windows' credential manager lives at a per-machine path (a
# per-user or a system-wide install), so find it here and write it to a
# machine-local file config-wsl includes, rather than commit one path.
if [[ "$target" == */config-wsl ]]; then
  cred_file="$LOCAL_DIR/credential.gitconfig"
  gcm_candidates=("/mnt/c/Program Files/Git/mingw64/bin/git-credential-manager.exe")
  if command -v cmd.exe >/dev/null 2>&1 && command -v wslpath >/dev/null 2>&1; then
    local_app_data="$(cd /mnt/c 2>/dev/null && cmd.exe /c 'echo %LOCALAPPDATA%' 2>/dev/null | tr -d '\r')" || true
    if [[ -n "$local_app_data" && "$local_app_data" != *%* ]]; then
      gcm_candidates+=("$(wslpath "$local_app_data")/Programs/Git/mingw64/bin/git-credential-manager.exe")
    fi
  fi
  gcm=""
  for c in "${gcm_candidates[@]}"; do
    if [[ -x "$c" ]]; then gcm="$c"; break; fi
  done
  mkdir -p "$LOCAL_DIR"
  if [[ -n "$gcm" ]]; then
    printf '# Written by scripts/post-stow.sh for this machine.\n' > "$cred_file"
    # A helper is run by the shell, so the space in "Program Files" is escaped.
    git config -f "$cred_file" credential.helper "${gcm// /\\ }"
    echo "Credential helper: $gcm"
  else
    printf '# Written by scripts/post-stow.sh: no Git Credential Manager found.\n# Install Git for Windows, then run scripts/post-stow.sh again.\n' > "$cred_file"
    echo "⚠️  Git Credential Manager not found: install Git for Windows, then run this again." >&2
  fi
  echo
fi

# --- Discover ONLY conditional includeIf rules (gitdir-based) dynamically.
# Unconditional include.path entries deliberately excluded from this list —
# they're not "conditions", they just contribute to <default> below, which
# we always test directly via real git resolution regardless of whether
# such an entry exists.
rules="$(git config -f "$target" --get-regexp '^includeif\..*\.path$' || true)"

labels=()
dirs=()
local_paths=()

if [[ -n "$rules" ]]; then
  while IFS= read -r line; do
    key="${line%% *}"
    raw_path="${line#* }"
    expanded_path="${raw_path/#\~/$HOME}"
    local_paths+=("$expanded_path")

    condition="${key#includeif.}"
    condition="${condition%.path}"
    gd="${condition#gitdir:}"
    gd="${gd#gitdir/i:}"
    gd_expanded="${gd/#\~/$HOME}"
    labels+=("$gd")
    dirs+=("$gd_expanded")
  done <<< "$rules"
fi

# Also collect any unconditional include.path targets, purely so we can
# make sure their local files exist too (they still feed into <default>).
unconditional_rules="$(git config -f "$target" --get-regexp '^include\.path$' || true)"
if [[ -n "$unconditional_rules" ]]; then
  while IFS= read -r line; do
    raw_path="${line#* }"
    expanded_path="${raw_path/#\~/$HOME}"
    local_paths+=("$expanded_path")
  done <<< "$unconditional_rules"
fi

# --- Ensure every referenced local identity file exists ---
mkdir -p "$LOCAL_DIR"
stubbed=()
for f in "${local_paths[@]}"; do
  if [[ -n "$f" ]] && [[ ! -f "$f" ]]; then
    mkdir -p "$(dirname "$f")"
    cat > "$f" <<'EOF'
[user]
	email = # TODO: fill in and remove this comment
EOF
    stubbed+=("$f")
  fi
done
if [[ ${#stubbed[@]} -gt 0 ]]; then
  echo "⚠️  Created missing local identity file(s) (fill these in):" >&2
  for f in "${stubbed[@]}"; do echo "   - $f" >&2; done
  echo >&2
fi

# --- Ask git itself what email resolves in each context ---
report_context() {
  local label="$1" dir="$2"
  local created_dir=0 created_repo=0

  if [[ -n "$dir" ]]; then
    [[ -d "$dir" ]] || { mkdir -p "$dir"; created_dir=1; }
    [[ -d "$dir/.git" ]] || { git init -q "$dir"; created_repo=1; }
  else
    dir="$(mktemp -d)"
    created_dir=1 # tmp dir, deliberately outside any gitdir pattern
  fi

  local output rc=0
  output="$(git -C "$dir" config --show-origin --get user.email 2>&1)" || rc=$?

  if [[ $rc -eq 0 ]]; then
    local origin="${output%%$'\t'*}"
    local email="${output#*$'\t'}"
    origin="${origin#file:}"
    printf "  %-22s -> %-35s [%s]\n" "$label" "$email" "$origin"
  else
    printf "  %-22s -> (unresolved) %s\n" "$label" "$output"
  fi

  [[ $created_repo -eq 1 ]] && rm -rf "$dir/.git"
  [[ $created_dir -eq 1 ]] && rm -rf "$dir"
}

echo "Identity routing (as resolved by \`git config\`, target: $target):"
# <default> is always tested — regardless of whether $target contains an
# unconditional include — because the base ~/.gitconfig may set user.email
# on its own, with or without an override further down the include chain.
report_context "<default>" ""
for i in "${!labels[@]}"; do
  report_context "${labels[$i]}" "${dirs[$i]}"
done

# --- SSH commit signing. The base config includes local/signing.gitconfig;
# write it only where a private key that allowed_signers lists exists under
# ~/.ssh, so signing switches on by itself where the key is and stays off
# (a comment-only include, which git tolerates) where it isn't.
signing_file="$LOCAL_DIR/signing.gitconfig"
signers_file="$GIT_CONFIG_DIR/allowed_signers"
found_key=""
found_principal=""
if [[ -f "$signers_file" ]]; then
  while read -r principal keytype keyblob; do
    [[ -n "${keyblob:-}" && "${principal:0:1}" != "#" ]] || continue
    for pub in "$HOME"/.ssh/*.pub; do
      [[ -f "$pub" ]] || continue
      if [[ "$(awk '{print $2; exit}' "$pub")" == "$keyblob" ]]; then
        priv="${pub%.pub}"
        if [[ -f "$priv" ]]; then
          found_key="$priv"
          found_principal="$principal"
          break 2
        fi
      fi
    done
  done < "$signers_file"
fi

mkdir -p "$LOCAL_DIR"
if [[ -n "$found_key" ]]; then
  git config -f "$signing_file" user.signingKey "$found_key"
  git config -f "$signing_file" commit.gpgsign true
  git config -f "$signing_file" tag.gpgSign true
  echo "Commit signing: $found_key (allowed for $found_principal)"
  # Warn when the default identity's email has no allowed_signers entry for
  # the key: those commits sign, but git verifies them as bad signatures.
  probe_dir="$(mktemp -d)"
  default_email="$(git -C "$probe_dir" config --get user.email 2>/dev/null || true)"
  rm -rf "$probe_dir"
  if [[ -n "$default_email" && "$default_email" != "$found_principal" ]]; then
    echo "  ⚠️  the default identity is $default_email, but the key is allowed"
    echo "     for $found_principal: add $default_email to allowed_signers for"
    echo "     that key (or commit under $found_principal) or signatures verify as bad."
  fi
else
  {
    echo "# Written by scripts/post-stow.sh: no private key under ~/.ssh matches"
    echo "# a key allowed_signers lists, so commit signing stays off here. Add the"
    echo "# key (or list yours in allowed_signers) and re-run this script."
  } > "$signing_file"
  echo "Commit signing: off (no allowed_signers key under ~/.ssh)"
fi
