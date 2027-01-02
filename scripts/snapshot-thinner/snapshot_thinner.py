#!/usr/bin/env python3
"""snapshot-thinner: keep Time Machine's local snapshots from filling the disk.

A local snapshot is a snapshot of the whole volume, so it holds every file
deleted since it was made, whatever Time Machine is told to exclude. On a Mac
that builds all day an hour's snapshot holds gigabytes, and macOS thins them
too late.

Each run, every ten minutes from launchd:
  thin    Under the floor of free space, ask tmutil to thin local snapshots,
          oldest first, until the target is free.
  stale   tmutil never thins a snapshot that is mounted, and a backup that
          ends badly can leave its snapshot mounted for good. One older than
          the age limit, with no backup running, is unmounted and deleted by
          name.
  report  What a run could not remove goes to 'attention' in the state
          folder, with the commands that need an administrator, and a new
          shell shows it. So does free space that stays under the floor when
          no snapshot is to blame.

Usage:
  snapshot_thinner.py [--notify]   a run
  snapshot_thinner.py --check      say what a run would do, and change nothing

Settings, from the environment: SNAPSHOT_THINNER_FLOOR_GIB (150),
SNAPSHOT_THINNER_TARGET_GIB (300) and SNAPSHOT_THINNER_MAX_AGE_HOURS (48).
A run writes to the log only when it acts or fails.
"""
from __future__ import annotations

import argparse
import fcntl
import json
import os
import re
import shlex
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

STATE = Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local" / "state") / "snapshot-thinner"
# The volume that fills. tmutil is asked about "/", which is the same volume group.
VOLUME = "/System/Volumes/Data" if os.path.isdir("/System/Volumes/Data") else "/"
KIB_PER_GIB = 1024 * 1024
# Freed space can take a few minutes to show, so one low reading is not news.
LOW_MINUTES = 30

DATE = re.compile(r"\d{4}-\d{2}-\d{2}-\d{6}")
NAME = re.compile(rf"com\.apple\.TimeMachine\.({DATE.pattern})\.local")
# 'mount' prints a mounted snapshot as NAME@device on PLACE (options).
MOUNT = re.compile(rf"{NAME.pattern}@\S+ on (.+) \([^()]*\)")


def run(args: list[str], timeout: int = 120) -> subprocess.CompletedProcess:
    """Run a command. A timeout or a missing program comes back as a failed
    result, never an exception, so one hung call cannot end the run unreported."""
    try:
        return subprocess.run(args, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return subprocess.CompletedProcess(args, 124, "", f"{args[0]} timed out after {timeout}s")
    except OSError as e:
        return subprocess.CompletedProcess(args, 127, "", f"{args[0]}: {e}")


def last_line(out: subprocess.CompletedProcess) -> str:
    lines = [line.strip() for line in (out.stdout + "\n" + out.stderr).splitlines() if line.strip()]
    return lines[-1] if lines else f"exit {out.returncode}"


def setting(name: str, default: int) -> int:
    raw = os.environ.get(name, "")
    if not raw:
        return default
    if not raw.isdecimal() or int(raw) <= 0:
        sys.exit(f"snapshot-thinner: {name} must be a whole number above 0, not {raw!r}")
    return int(raw)


def free_kib() -> int | None:
    out = run(["df", "-k", VOLUME])
    try:
        return int(out.stdout.splitlines()[1].split()[3]) if out.returncode == 0 else None
    except (IndexError, ValueError):
        return None


def gib(kib: int) -> int:
    return kib // KIB_PER_GIB


def snapshots() -> list[str] | None:
    """The dates of the local snapshots, oldest first, or None when tmutil can't say."""
    out = run(["tmutil", "listlocalsnapshotdates", "/"])
    if out.returncode != 0:
        return None
    return sorted(line.strip() for line in out.stdout.splitlines() if DATE.fullmatch(line.strip()))


def age_hours(date: str) -> float:
    # tmutil names a snapshot by the local time it was made.
    return (datetime.now() - datetime.strptime(date, "%Y-%m-%d-%H%M%S")).total_seconds() / 3600


def mounted() -> dict[str, str]:
    """Where each mounted snapshot is mounted, by its date."""
    return {m[1]: m[2] for line in run(["mount"]).stdout.splitlines() if (m := MOUNT.fullmatch(line))}


def backup_running() -> bool | None:
    out = run(["tmutil", "status"])
    return bool(re.search(r"\bRunning = 1;", out.stdout)) if out.returncode == 0 else None


def remove(date: str, where: str | None) -> str | None:
    """Unmount one snapshot and delete it by name. None when it is gone, else why it is not."""
    why = []
    if where is not None:
        # Plain umount: a snapshot's mount is none of diskutil's disks.
        out = run(["umount", where])
        if out.returncode != 0:
            why.append(last_line(out))
    out = run(["tmutil", "deletelocalsnapshots", date], timeout=600)
    left = snapshots()
    if left is not None and date not in left:
        return None
    if out.returncode != 0 or not why:
        why.append("tmutil deletelocalsnapshots: " + (last_line(out) if out.returncode != 0 else "it is still listed"))
    return "; ".join(why)


def log(text: str) -> None:
    path = STATE / "log"
    try:
        if path.stat().st_size > 1024 * 1024:
            os.replace(path, path.with_name("log.1"))
    except FileNotFoundError:
        pass
    with open(path, "a") as f:
        f.write(f"{time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())} {text}\n")


def write_private(path: Path, text: str) -> None:
    """Replace a file in one step, readable by this user only."""
    tmp = path.with_name(f".{path.name}.{os.getpid()}")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(text)
    os.replace(tmp, path)


def read_status() -> dict:
    try:
        doc = json.loads((STATE / "status.json").read_text())
    except (OSError, ValueError):
        return {}
    return doc if isinstance(doc, dict) else {}


def notify(message: str) -> None:
    run(["osascript", "-e", "on run argv", "-e",
         'display notification (item 1 of argv) with title "snapshot-thinner"', "-e", "end run", message],
        timeout=15)


def main() -> int:
    ap = argparse.ArgumentParser(description="Keep Time Machine's local snapshots from filling the disk.")
    ap.add_argument("--check", action="store_true", help="say what a run would do, and change nothing")
    ap.add_argument("--notify", action="store_true", help="post a macOS notification when something new needs a look")
    args = ap.parse_args()
    floor = setting("SNAPSHOT_THINNER_FLOOR_GIB", 150)
    target = setting("SNAPSHOT_THINNER_TARGET_GIB", 300)
    max_age = setting("SNAPSHOT_THINNER_MAX_AGE_HOURS", 48)
    if target <= floor:
        sys.exit(f"snapshot-thinner: the target ({target} GiB) must be above the floor ({floor} GiB)")
    say = print if args.check else (lambda *_: None)

    if not args.check:
        STATE.mkdir(mode=0o700, parents=True, exist_ok=True)
        # One run at a time: a thinning can outlast the ten minutes to the next.
        lock = open(STATE / "run.lock", "w")
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            return 0

    before, dates = free_kib(), snapshots()
    if before is None or dates is None:
        what = f"could not read {'free space on ' + VOLUME if before is None else 'the local snapshots from tmutil'}"
        print(f"snapshot-thinner: {what}", file=sys.stderr)
        if not args.check:
            log(what)
        return 1
    low = before < floor * KIB_PER_GIB
    say(f"free: {gib(before)} GiB (floor {floor}, target {target}); {len(dates)} local snapshot(s)")

    if low and dates:
        purge = (target * KIB_PER_GIB - before) * 1024
        if args.check:
            say(f"would ask tmutil to thin {purge // 2**30} GiB of local snapshots")
        else:
            out = run(["tmutil", "thinlocalsnapshots", "/", str(purge), "4"], timeout=600)
            thinned = NAME.findall(out.stdout)
            left = snapshots()
            if thinned or out.returncode != 0:
                now = free_kib()
                log(f"free {gib(before)}GiB < {floor}GiB, {len(dates)} snapshots; asked to purge {purge // 2**30}GiB; "
                    f"tmutil exit {out.returncode}; thinned {len(thinned)}; free now {gib(now) if now is not None else '?'}GiB"
                    + (f"; {last_line(out)}" if out.returncode != 0 else ""))
            if left is not None:
                dates = left

    # What thinning passes over: a snapshot that is mounted, or one tmutil will not let go.
    stuck: dict[str, str] = {}
    waiting = False
    old = [d for d in dates if age_hours(d) > max_age]
    if old:
        places, running = mounted(), backup_running()
        for date in old:
            where, days = places.get(date), age_hours(date) / 24
            name = f"com.apple.TimeMachine.{date}.local"
            if where is None and not low:
                say(f"{name}: {days:.0f} days old and not mounted; Time Machine's to keep while there is room")
            elif where is not None and running is not False:
                waiting = True
                say(f"{name}: {days:.0f} days old and mounted; a backup is running and may be reading it, so it stays")
            elif args.check:
                say(f"{name}: {days:.0f} days old{f', mounted at {where}' if where else ''}; "
                    f"would {'unmount it and ' if where else ''}delete it by name")
            elif (why := remove(date, where)) is None:
                log(f"removed {name}, {days:.0f} days old{', which a backup had left mounted' if where else ''}")
            else:
                fix = (f"    sudo umount -f {shlex.quote(where)}\n    tmutil deletelocalsnapshots {date}"
                       if where else f"    sudo tmutil deletelocalsnapshots {date}")
                stuck[date] = (f"{name} is {days:.0f} days old and could not be removed ({why}).\n"
                               f"It holds every file deleted since it was made. In your own terminal:\n{fix}")

    now = time.time()
    after = before if args.check else free_kib()
    still_low = after is not None and after < floor * KIB_PER_GIB
    status = read_status()
    low_since = (status.get("low_since") or now) if still_low else None
    report = list(stuck.values())
    key = sorted(stuck)
    if still_low and not stuck and not waiting and now - low_since >= LOW_MINUTES * 60:
        left = snapshots() or []
        report.append(f"Free space is {gib(after)} GiB, under the floor of {floor} GiB, "
                      f"and {'no local snapshot is' if not left else f'only {len(left)} local snapshot(s) are'} left to thin.\n"
                      "Something other than snapshots is filling the disk.")
        key.append("low")

    if args.check:
        for text in report:
            say("would report:\n" + text)
        return 0
    attention = STATE / "attention"
    if report:
        write_private(attention, "\n\n".join(report) + "\n")
    elif waiting:
        # A backup may be reading a snapshot this run left alone, so the run
        # learnt nothing about it: what the last one reported stands.
        key = status.get("attention") or []
    else:
        attention.unlink(missing_ok=True)
    if key and key != status.get("attention"):
        log("needs a look: " + report[0].splitlines()[0])
        if args.notify:
            notify(report[0].splitlines()[0])
    # No nulls: snapshot-thinnerctl reads this with plutil, which has none.
    doc = {
        "version": 1,
        "code": os.environ.get("SNAPSHOT_THINNER_VERSION", "unknown"),
        "run_at": now,
        "free_gib": gib(after) if after is not None else None,
        "floor_gib": floor,
        "target_gib": target,
        "low_since": low_since,
        "attention": key,
    }
    write_private(STATE / "status.json", json.dumps({k: v for k, v in doc.items() if v is not None}, indent=1) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
