#!/usr/bin/env bash
# Pi, sandboxed by pi-sandbox (https://github.com/andeki92/pi-sandbox), with
# this repo's choices on top: pi-sandbox's latest release, extra packages,
# global AGENTS.md, prompts, codemode, and the herdr integration.
# The sandbox policy itself is config/pi/.config/pi-sandbox/sandbox.toml (stowed).
# Idempotent; scripts/bootstrap.sh runs it for the agents role.
set -euo pipefail

PI_SANDBOX_REPO="https://github.com/andeki92/pi-sandbox"
# No pin: pi-sandbox keeps itself on its latest release (`pi-sandbox upgrade`,
# which its `pi` launcher runs hourly), so a pin here would only move a
# self-updated machine back. This is only read to install it the first time.
PI_SANDBOX_LATEST_URL="https://api.github.com/repos/andeki92/pi-sandbox/releases/latest"

DOTFILES_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SETUP="$DOTFILES_ROOT/config/pi/setup"
AGENT_DIR="${PI_CODING_AGENT_DIR:-$HOME/.pi/agent}"
# Where Pi itself keeps a git package, so it manages this checkout as its own.
PKG_DIR="$AGENT_DIR/git/github.com/andeki92/pi-sandbox"

log() { printf '[pi-setup] %s\n' "$*"; }

# Links the old in-repo copy left behind (the sandbox package moved out).
for l in "$HOME/.local/share/pi-team-package" "$HOME/.local/bin/pi-self-update" "$HOME/.local/bin/pi-usage-report" "$HOME/.config/sandbox.toml"; do
  if [[ -L "$l" && ! -e "$l" ]]; then rm "$l" && log "Removed stale link $l"; fi
done

# Overrides from the old layout lived untracked in this repo (config/pi/.config/)
# and were stowed into ~/.config. pi-sandbox reads ~/.config/pi-sandbox/, and
# its bootstrap won't move a symlink, so move the files themselves, then the link.
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
move_legacy() { # old-name new-name
  local src="$DOTFILES_ROOT/config/pi/.config/$1" dest="$CONFIG_HOME/pi-sandbox/$2"
  [[ -f "$src" && ! -L "$src" ]] || return 0
  if [[ -e "$dest" ]]; then
    log "WARN: $src and $dest both exist; pi-sandbox reads $dest. Remove the other one."
    return 0
  fi
  mkdir -p "$CONFIG_HOME/pi-sandbox"
  mv "$src" "$dest" && log "Moved $src -> $dest"
  if [[ -L "$CONFIG_HOME/$1" && ! -e "$CONFIG_HOME/$1" ]]; then rm "$CONFIG_HOME/$1"; fi
}
move_legacy sandbox.local.toml sandbox.local.toml
move_legacy sandbox-gh-token gh-token

# 1. pi-sandbox at its latest release
if [[ -f "$PKG_DIR/libexec/upgrade.mjs" ]]; then
  # An install that updates itself: move it the way its launcher does. A refused
  # or failed upgrade rolls itself back, so carry on with the installed release.
  "$PKG_DIR/bin/pi-sandbox" upgrade ||
    log "WARN: pi-sandbox upgrade refused or failed (exit $?); carrying on with the installed release"
else
  # A fresh machine, or an install older than the updater: check out the latest
  # release tag. From a release with the updater on, pi-sandbox keeps itself current.
  tag="$(curl -fsSL --max-time 15 "$PI_SANDBOX_LATEST_URL" | node -e '
let tag = "";
try { tag = JSON.parse(require("node:fs").readFileSync(0, "utf8")).tag_name; } catch {}
process.stdout.write(typeof tag === "string" ? tag : "");
')" || tag=""
  if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    log "ERROR: could not read pi-sandbox's latest release tag from $PI_SANDBOX_LATEST_URL (got \"$tag\")"
    exit 1
  fi
  if [[ ! -d "$PKG_DIR/.git" ]]; then
    log "Cloning pi-sandbox $tag..."
    git clone --quiet "$PI_SANDBOX_REPO" "$PKG_DIR"
  fi
  git -C "$PKG_DIR" fetch --quiet --tags origin
  # The checks pi-sandbox upgrade makes before it installs a release: an
  # annotated tag, on origin's main, whose package.json names the tag's version.
  refuse() { log "ERROR: not installing pi-sandbox $tag: $*"; exit 1; }
  [[ "$(git -C "$PKG_DIR" cat-file -t "refs/tags/$tag" 2>/dev/null)" == tag ]] ||
    refuse "it is not an annotated tag"
  git -C "$PKG_DIR" merge-base --is-ancestor "refs/tags/$tag^{commit}" refs/remotes/origin/main 2>/dev/null ||
    refuse "it is not on origin's main"
  version="$(git -C "$PKG_DIR" show "refs/tags/$tag^{commit}:package.json" 2>/dev/null | node -e '
let v = "";
try { v = JSON.parse(require("node:fs").readFileSync(0, "utf8")).version; } catch {}
process.stdout.write(typeof v === "string" ? v : "");
')" || version=""
  [[ "$version" == "${tag#v}" ]] || refuse "its package.json gives version \"$version\""
  # The tag's commit, detached: a local branch of the same name can't stand in.
  git -C "$PKG_DIR" -c advice.detachedHead=false checkout --quiet --detach "refs/tags/$tag^{commit}"
fi

# 2. Pi, the sandbox, settings and launcher; plus this repo's pinned packages
"$PKG_DIR/bin/pi-sandbox" bootstrap --packages "$SETUP/packages.json"

# 3. Personal settings pi-sandbox leaves alone
node - "$AGENT_DIR/settings.json" <<'NODE'
const fs = require("node:fs");
const [file] = process.argv.slice(2);
const s = JSON.parse(fs.readFileSync(file, "utf8"));
const tools = Array.isArray(s.defaultTools) ? s.defaultTools : [];
if (!tools.some((t) => /^[+-]?codemode$/.test(t))) tools.push("+codemode");
s.defaultTools = tools;
s.codemode = { mode: "on", ...(s.codemode ?? {}) };
s.enableAnalytics = false;
fs.writeFileSync(file, `${JSON.stringify(s, null, 2)}\n`, { mode: 0o600 });
NODE

link() { # target link — only replaces a link, never a real file
  local target="$1" dest="$2"
  mkdir -p "$(dirname "$dest")"
  if [[ -e "$dest" && ! -L "$dest" ]]; then
    log "WARN: $dest is a real file; leaving it (wanted a link to $target)"
  else
    ln -sfn "$target" "$dest"
  fi
}
link "$SETUP/AGENTS.md" "$AGENT_DIR/AGENTS.md"
# Pi lists a provider whose apiKey is a command without running it, so the
# local models are linked only where oMLX is set up, or /model would offer
# models that fail on first use.
if [[ -f "$HOME/.omlx/settings.json" ]]; then
  link "$SETUP/models.json" "$AGENT_DIR/models.json"
elif [[ "$(readlink "$AGENT_DIR/models.json" 2>/dev/null)" == "$SETUP/models.json" ]]; then
  rm "$AGENT_DIR/models.json" && log "Removed the oMLX models link: oMLX is not set up"
else
  log "Skipped models.json: oMLX is not set up (~/.omlx/settings.json)"
fi
for p in "$SETUP"/prompts/*.md; do link "$p" "$AGENT_DIR/prompts/$(basename "$p")"; done
for s in "$SETUP"/skills/*; do [[ -d "$s" ]] && link "$s" "$AGENT_DIR/skills/$(basename "$s")"; done

# 4. herdr's agent-state hook
if command -v herdr >/dev/null 2>&1; then
  herdr integration install pi
fi

log "Done. Check the sandbox with: pi-sandbox verify"
