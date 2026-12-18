# worktree-sweep

Removes git worktrees whose work is finished, once a day, and keeps every
one it cannot prove finished. AI coding agents leave worktrees behind, each
with its own build output, and they reach tens of gigabytes. Claude Code's
own cleanup skips the ones that pile up: anything with changes, anything
outside `.claude/worktrees/`, and headless runs.

```bash
scripts/worktree-sweep/worktree-sweepctl install --root ~/code --root ~/.dotfiles
scripts/worktree-sweep/worktree-sweepctl report      # what the last run found
scripts/worktree-sweep/worktree-sweepctl mode apply  # once the reports look right
```

`install` writes the machine-local config
(`~/.config/worktree-sweep/config.toml`) and a launchd job that runs at
12:30 every day (`WORKTREE_SWEEP_HOUR` and `WORKTREE_SWEEP_MINUTE` change
it). It starts in report mode: a run lists what it would remove and removes
nothing. `status`, `run`, `logs` and `uninstall` do what they say.

## When a worktree goes

Every check must pass. A check that cannot be made keeps the worktree.

| Check | Keeps the worktree when |
|---|---|
| inside | it is not inside its repository's main checkout, or is a symlink |
| locked | it has a lock, unless the lock is a Claude Code session's whose process is gone |
| in use | a process has its working directory inside it |
| busy | a merge, rebase, cherry-pick, revert or bisect is in progress |
| open MR | `1st pr list` shows an open request from its branch, or cannot be read |
| clean | it has an uncommitted change or an untracked file |
| ignored | its ignored files outside the discard list are over `archive_max_mb` |
| marker | it holds a keep marker (`.specs/` by default) |
| done | HEAD is not in the default branch, and merging it in (either way) would change the default branch's tree |
| idle | git saw activity in it within `idle_days` (3) |

"Done" covers squash merges: GitLab squashes, so a merged branch's commits
are not in main, but merging the branch into main then changes nothing.

## What a removal does

1. Archives the ignored files outside the discard list (notes, `.env`,
   local certificates) to `~/.local/state/worktree-sweep/archive/<repo>/`.
2. Releases a dead Claude Code lock with `git worktree unlock`.
3. Runs `git worktree remove` without `--force`, so git refuses anything
   that is not clean.

The branch stays: `git worktree add <path> <branch>` brings the worktree
back. A run removes at most `max_removals` (25) worktrees, then runs
`git worktree prune` for entries whose directory is already gone. Every
removal is logged with its branch and commit in
`~/.local/state/worktree-sweep/log.jsonl`; the last report is
`last-report.txt` beside it. A run with problems or refusals posts a macOS
notification.

## The discard list

Ignored paths that go without a copy: build output and caches (`target/`,
`node_modules/`, `.build/`, `DerivedData/`, `dist/`, `.venv/`, `.next/`,
`.godot/`, `.cache/`, the Python tool caches), `.scratch/`,
`.claude/settings.local.json` and `*.localhost*.pem`. Set `discard` in the
config to replace it.

## Notes

- Freed space can take a day to show in `df`: Time Machine's hourly local
  snapshots hold deleted files for up to 24 hours.
- heim runs its own tidy (heim's `docs/tidy.md`) every four hours, with the
  same rules for heim's worktrees plus its build-directory budgets. The two
  don't conflict: whichever runs first removes a finished worktree.
- Tests: `python3 -I -m unittest discover -s scripts/worktree-sweep -v`.
  They build throwaway repositories and use a fake `1st`; nothing touches
  the network.
