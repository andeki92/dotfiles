# snapshot-thinner

Keeps Time Machine's local snapshots from filling the disk. A local snapshot
is a snapshot of the whole volume: it holds every file deleted since it was
made, and Time Machine's exclusions don't apply to it. On a Mac that builds
all day, one hour's snapshot holds 5 to 15 GB of deleted build output, and
macOS thins them later than the disk can wait.

```bash
scripts/snapshot-thinner/snapshot-thinnerctl check     # what a run would do; changes nothing
scripts/snapshot-thinner/snapshot-thinnerctl install   # load the job
scripts/snapshot-thinner/snapshot-thinnerctl status    # free space, and what needs a look
```

`install` copies the script to `~/.local/libexec/snapshot-thinner/` and
loads a per-user launchd job that runs every ten minutes. `run` (now,
through launchd), `logs` and `uninstall` do what they say. Re-running
`install` is safe: it changes the job only when the plist would change, and
puts the old job back, code and plist, if the new one fails to load.
`scripts/bootstrap.sh` re-runs it on machines where the job is installed, so
a pull reaches the installed copy.

Where it finds the stopgap this replaces (`no.bacheklever.snapshot-thinner`,
a shell script put in place by hand), `install` unloads and removes it once
the new job has loaded. The new job writes to the same log.

## What a run does

1. **Thin.** When free space is under the floor (150 GiB), it asks
   `tmutil thinlocalsnapshots` to thin local snapshots, oldest first, until
   the target (300 GiB) is free.
2. **Remove what thinning passes over.** `tmutil` never thins a snapshot
   that is mounted. A backup mounts the snapshot it reads from, and one that
   ends badly can leave it mounted for good: it then holds every file deleted
   since, and `tmutil` passes over it while exiting 0. A snapshot older than
   the age limit (48 hours) that is still mounted while no backup runs is
   unmounted and deleted by name. Under the floor, so is an old one that is
   not mounted and that thinning left.
3. **Report what it could not do.** root mounts a backup's snapshot, so the
   job, which runs as you, usually cannot unmount it. What stays goes to
   `attention` in the state folder with the two commands for an
   administrator, and a new shell shows it
   (`config/zsh/.config/zsh/lazy/72-snapshot-thinner.zsh`). A macOS
   notification says so once (shown as Script Editor's, and hidden by Focus:
   the shell is the dependable signal). The report goes when the snapshot
   does.

Free space that stays under the floor for half an hour, with no stuck
snapshot to blame, is reported the same way: something other than snapshots
is filling the disk, and thinning will not help.

## What it leaves alone

| It leaves | Because |
|---|---|
| a mounted snapshot while a backup runs, or while `tmutil status` cannot be read | the backup may be reading it |
| a snapshot younger than the age limit, when it comes to deleting by name | only `tmutil`'s own thinning takes those, and only under the floor |
| an old snapshot that is not mounted, while free space is over the floor | it may be the one Time Machine compares the next backup with |

## Settings

`install --floor GIB --target GIB --max-age HOURS` sets them, and a setting
not given stays as it was. They reach the job as `SNAPSHOT_THINNER_FLOOR_GIB`,
`SNAPSHOT_THINNER_TARGET_GIB` and `SNAPSHOT_THINNER_MAX_AGE_HOURS` in its
plist.

## Knowing it works

Each run writes `status.json` in `~/.local/state/snapshot-thinner/`, and
`log` there gets a line only when a run thins, removes or fails. A new shell
says so when no run has written its status in a day.

## Notes

- It treats the symptom. Snapshots stop holding build output only when the
  build output lives on a volume that Time Machine does not back up, and so
  does not snapshot.
- The job runs at normal priority, not as a background job. With builds
  running on every core a background job waited minutes for its turn, and
  `tmutil` timed out before it answered.
- Tests: `python3 -I -m unittest discover -s scripts/snapshot-thinner -v`.
  The tool under test gets a `PATH` with nothing but stand-ins for `tmutil`,
  `umount`, `mount`, `df` and `launchctl`, so no test reaches this
  machine's snapshots or its job.
