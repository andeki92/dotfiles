# worktree-sweep (scripts/worktree-sweep): say so at shell start when the
# daily job has not completed a run in two days, or its last run needs a look.
# Silent where the job isn't installed. One file read and two file tests, no
# subprocess.

_worktree_sweep_check() {
  local plist="$HOME/Library/LaunchAgents/local.worktree-sweep.plist"
  [[ -f "$plist" ]] || return 0
  # The state folder the job writes to: its plist names it, whatever this
  # shell's XDG_STATE_HOME says.
  local state="${XDG_STATE_HOME:-$HOME/.local/state}" job="$(<"$plist")"
  if [[ "$job" == *"<key>XDG_STATE_HOME</key>"* ]]; then
    state="${job#*<key>XDG_STATE_HOME</key>*<string>}"
    state="${${${state%%</string>*}//&lt;/<}//&gt;/>}"
    state="${state//&amp;/&}"  # last, or "&amp;lt;" would decode twice
  fi
  state+="/worktree-sweep"
  local ctl="worktree-sweepctl"
  (( $+functions[_dotfiles_root] )) && ctl="$(_dotfiles_root)/scripts/worktree-sweep/worktree-sweepctl"
  # (N.mh-48): the stamp, if it changed in the last 48 hours
  local -a fresh=( "$state"/completed.stamp(N.mh-48) )
  if (( ! $#fresh )); then
    echo "🧹 worktree-sweep has not completed a run in two days: $ctl status"
  elif [[ -e "$state/attention" ]]; then
    echo "🧹 worktree-sweep needs a look: $ctl report"
  fi
}

# -1 -2: zsh-defer sends a task's output to /dev/null by default.
zsh-defer -1 -2 _worktree_sweep_check
