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
(`~/.config/worktree-sweep/config.toml`), copies the script to
`~/.local/libexec/worktree-sweep/` and loads a per-user launchd job. It
starts in report mode: a run lists what it would remove and removes nothing.
`status`, `run` (now, through launchd), `logs` and `uninstall` do what
they say. Re-running `install` is safe: it changes the job only when the
plist would change, waits for a running sweep, and puts the old job back,
code and plist, if the new one fails to load. `scripts/bootstrap.sh` re-runs
it on machines where the job is installed, in either mode, so a pull reaches
the installed copy. `install --root` on an existing config changes the roots,
keeps the other keys and goes back to report mode, so new roots get a report
before a removal.

## How it runs

- **Schedule:** at 09:41, 12:41, 15:41 and 19:41 (`WORKTREE_SWEEP_TIMES`),
  but it sweeps at most once per `min_interval_hours` (20). launchd folds
  times missed in sleep into one run on wake; a time missed while the Mac is
  off or logged out is lost, so the later slots catch that day.
- **Its own copy:** the job runs the installed copy through a launcher named
  `worktree-sweep` (the name Login Items shows), never the checkout, which
  can be on another branch or mid-rebase. The launcher pins Python by minor
  version (`/opt/homebrew/opt/python@3.X`), so a Homebrew upgrade can't
  change the interpreter unannounced; `install` moves the pin on.
- **Environment:** a short `PATH` with Homebrew and the system first and
  `1st`'s folder last; background priority and low-priority I/O. It holds
  the Mac awake (`caffeinate -w`) only while removing. The plist carries the
  `XDG_CONFIG_HOME` and `XDG_STATE_HOME` of the shell that first installed
  it; `worktree-sweepctl` and the shell check read them from there, so all
  three use the same config and state. To move them, `uninstall` first.
- **Stopping:** on SIGTERM (logout, shutdown, `launchctl bootout`) it
  finishes the removal in hand and stops; the plist gives it 60 seconds.
- **Forge down:** when `1st` answers for no repository (no network after
  wake), the run defers quietly and the next slot tries again. After
  `escalate_hours` (48) without a completed run, or since the outage began
  where none has completed yet, it reports a problem. A forge failure in one
  repository is a problem at once.
- **Knowing it works:** each run writes `status.json`, touches
  `completed.stamp` when it completes, and leaves `attention` when it
  needs a look. A new shell says so when no run has completed in two days or
  `attention` is there (`config/zsh/.config/zsh/lazy/71-worktree-sweep.zsh`).
  A run prints nothing to the job's log unless it has problems.

## When a worktree goes

Every check must pass. A check that cannot be made keeps the worktree. All
worktrees are judged first, and each is judged again right before its own
removal, since the first verdict can be minutes old. Open requests and the
fetched default branch are not read again.

| Check | Keeps the worktree when |
|---|---|
| inside | it is not inside its repository's main checkout, or is a symlink |
| locked | it has a lock, unless the lock is a Claude Code session's whose process is gone |
| in use | a process has its working directory inside it |
| busy | a merge, rebase, cherry-pick, revert or bisect is in progress, or a sequence of picks or reverts is unfinished |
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
2. Runs every check once more, and keeps the worktree if one fails or an
   ignored file or the lock changed since the archive.
3. Releases a dead Claude Code lock with `git worktree unlock`.
4. Runs `git worktree remove` without `--force`, so git refuses anything
   that is not clean.

The branch stays: `git worktree add <path> <branch>` brings the worktree
back. A run removes at most `max_removals` (25) worktrees, then runs
`git worktree prune` for entries whose directory is already gone. Every
removal is logged with its branch and commit in
`~/.local/state/worktree-sweep/log.jsonl`; the last report is
`last-report.txt` beside it. A file written in the instant between the last
check and git's removal can still be lost: git has no way to hold a worktree
still. A failed archive, unlock or prune is a problem, like a refusal. A run
with problems or refusals posts a macOS notification (shown as Script
Editor's, and hidden by Focus: the shell check is the dependable signal).

## The discard list

Ignored paths that go without a copy: build output and caches (`target/`,
`node_modules/`, `.build/`, `DerivedData/`, `dist/`, `.venv/`, `.next/`,
`.godot/`, `.cache/`, the Python tool caches), `.scratch/`,
`.claude/settings.local.json` and `*.localhost*.pem`. It applies inside
ignored directories too: `local/node_modules/` goes, `local/todo.md` is
archived. Set `discard` in the config to replace it.

## Notes

- Freed space can take a day to show in `df`: Time Machine's hourly local
  snapshots hold deleted files for up to 24 hours.
- heim runs its own tidy (heim's `docs/tidy.md`) every four hours, with the
  same rules for heim's worktrees plus its build-directory budgets. The two
  don't conflict: whichever runs first removes a finished worktree.
- Tests: `python3 -I -m unittest discover -s scripts/worktree-sweep -v`.
  They build throwaway repositories and use a fake `1st` and `launchctl`;
  nothing touches the network or this machine's job.
