# worktree-sweep (scripts/worktree-sweep): say so at shell start when the
# daily job has not completed a run in two days, or its last run needs a look.
# Silent where the job isn't installed. Two file tests, no subprocess.

_worktree_sweep_check() {
  [[ -f "$HOME/Library/LaunchAgents/local.worktree-sweep.plist" ]] || return 0
  local state="${XDG_STATE_HOME:-$HOME/.local/state}/worktree-sweep"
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
