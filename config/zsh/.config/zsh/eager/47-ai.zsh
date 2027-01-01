# AI coding agents: Claude Code and Pi launchers.
#
# Defined with `function name { }`, not `name() { }`: an alias of the same
# name (the old `alias c='clear'`, say) survives `rl` and would rewrite a
# `c() { }` definition into `clear() { }`. The unalias clears one anyway.
unalias c claude pi pi-unsafe 2>/dev/null

# claude — every session starts without your gitlab.com credential helper, the
# GIT_CONFIG_* trio eager/10-platform.zsh exports, so agents reach gitlab.com
# only through 0th's `1st`. `claude plugin ...` keeps it: adding and updating
# the private zeroth marketplace needs your glab login.
#
# The count is set to 0, at which git ignores the other two, and not unset: Rex
# resumes an agent from a shell that exports the trio again, and can only give
# it back a value it had (config/rex's init.lua).
_claude_strip=(env -u GIT_CONFIG_KEY_0 -u GIT_CONFIG_VALUE_0 GIT_CONFIG_COUNT=0)
function claude {
  [[ "${1:-}" == plugin ]] && { command claude "$@"; return; }
  "${_claude_strip[@]}" claude "$@"
}

# c — Claude Code with tracking on, so the flag-gated features DO_NOT_TRACK
# hides work, on the latest Opus at high effort. An alias, not a version id, so
# a new model needs no edit here. --effort is passed because Opus 5.5 and later
# ignore the top-level effortLevel setting and start at medium; the flag ranks
# below /effort, so a level picked mid-session still wins.
#
# Code Mode (experimental) is on by default (0th's ADR-050); a session started
# in it resumes only with it on. `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=0 c` opts
# one launch out, for a session telemetry must trace: Code Mode won't start
# while CLAUDE_CODE_ENABLE_TELEMETRY is set.
#
# Workspace: plain `c` signs in with your /login, so it runs in the Console's
# Claude Code workspace. `c --sr` (first argument) runs in Security Research,
# the workspace with the Defense Access grant, through the Anthropic profile
# `ant auth login --profile security-research` wrote. A named profile ranks
# above /login; `/status` shows a Profile row when it is the one in use.
function c {
  local -a flags=(--model opus --effort high) profile=()
  if [[ "${1:-}" == --sr ]]; then
    shift
    profile=(ANTHROPIC_PROFILE=security-research)
  fi
  local mode="CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=${CLAUDE_CODE_EXPERIMENTAL_CODE_MODE:-1}"
  "${_claude_strip[@]}" "$mode" DO_NOT_TRACK=0 "${profile[@]}" claude "${flags[@]}" "$@"
}

# Pi coding agent, sandboxed by pi-sandbox (scripts/pi-setup.sh). Its launcher,
# ~/.pi/agent/bin/pi, runs the sandbox preflight before every session and
# refuses to start without the sandbox; `pi update` goes through pi-sandbox.
# The launcher is called by path: Homebrew, mise and /usr/local/bin come
# before ~/.local/bin on PATH, so another `pi` there would skip the preflight.
# NO_ANON_PING=1 (alongside DO_NOT_TRACK=1) disables @plannotator/pi-extension's daily ping.

# Shells from before pi-sandbox exported this, and `rl` (exec zsh) inherits it.
# Pi prefers it over settings.json's selfUpdateCommand, and its target is gone.
unset PI_SELF_UPDATE_COMMAND

function _pi_launch {
  local launcher="${PI_CODING_AGENT_DIR:-$HOME/.pi/agent}/bin/pi"
  if [[ ! -x "$launcher" ]]; then
    print -u2 "pi: the sandboxed launcher $launcher is missing; run scripts/pi-setup.sh"
    return 127
  fi
  NO_ANON_PING=1 DO_NOT_TRACK="${DO_NOT_TRACK:-1}" "$launcher" "$@"
}

function pi {
  # PI_SANDBOX_UNSAFE=0: a shell that inherited the escape hatch still gets the sandbox.
  PI_SANDBOX_UNSAFE=0 _pi_launch "$@"
}

# Explicit escape hatch: Pi's tools run directly on the host, with no VM.
function pi-unsafe {
  print -u2 "========================================================================"
  print -u2 "WARNING: Starting Pi WITHOUT the sandbox (pi-unsafe)."
  print -u2 "Built-in tools have FULL host filesystem, credential, and network access."
  print -u2 "========================================================================"
  PI_SANDBOX_UNSAFE=1 _pi_launch "$@"
}
