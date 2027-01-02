# snapshot-thinner (scripts/snapshot-thinner): say so at shell start when the
# job has not run in a day, or has found something it cannot put right, and
# show what that is: it comes with the commands for an administrator. Silent
# where the job isn't installed. Two file reads and two file tests, no
# subprocess.

_snapshot_thinner_check() {
  local plist="$HOME/Library/LaunchAgents/local.snapshot-thinner.plist"
  [[ -f "$plist" ]] || return 0
  # The state folder the job writes to: its plist names it, whatever this
  # shell's XDG_STATE_HOME says.
  local state="${XDG_STATE_HOME:-$HOME/.local/state}" job="$(<"$plist")"
  if [[ "$job" == *"<key>XDG_STATE_HOME</key>"* ]]; then
    state="${job#*<key>XDG_STATE_HOME</key>*<string>}"
    state="${${${state%%</string>*}//&lt;/<}//&gt;/>}"
    state="${state//&amp;/&}"  # last, or "&amp;lt;" would decode twice
  fi
  state+="/snapshot-thinner"
  local ctl="snapshot-thinnerctl"
  (( $+functions[_dotfiles_root] )) && ctl="$(_dotfiles_root)/scripts/snapshot-thinner/snapshot-thinnerctl"
  # (N.mh-24): the status, if a run wrote it in the last 24 hours
  local -a fresh=( "$state"/status.json(N.mh-24) )
  if (( ! $#fresh )); then
    echo "💾 snapshot-thinner has not run in a day: $ctl status"
  elif [[ -s "$state/attention" ]]; then
    echo "💾 snapshot-thinner needs a look:"
    print -r -- "$(<"$state/attention")"
  fi
}

# -1 -2: zsh-defer sends a task's output to /dev/null by default.
zsh-defer -1 -2 _snapshot_thinner_check
