#!/usr/bin/env bash
set -euo pipefail

# herdr's Claude integration (config/claude/.claude/hooks/herdr-agent-state.sh
# and its SessionStart entry in settings.json) is tracked in this repo, with a
# $HOME path so it works on every machine. `herdr integration install claude`
# writes this machine's absolute path into the tracked settings.json instead,
# so it isn't run here. After a herdr upgrade that changes the hook, run it by
# hand and commit only the script: git diff shows the settings.json entry to
# drop.

herdr plugin link "$HOME/.config/herdr/plugins/pr-status"
herdr plugin link "$HOME/.config/herdr/plugins/switcher"
