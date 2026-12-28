#!/usr/bin/env python3
"""worktree-sweep: remove finished git worktrees, safely, once a day.

A worktree is removed only when every check passes. A check that cannot be
made keeps the worktree (fail closed). Removal is always plain
'git worktree remove', without --force, so git's own cleanliness check is the
last guard. Branches are never deleted.

Checks, in order (README.md says why each one exists):
  inside   the worktree sits inside its repository's main checkout, not a symlink
  locked   a lock that is not a dead Claude Code session's keeps it
  in use   a process has its working directory inside it
  busy     a merge, rebase, cherry-pick, revert or bisect is in progress
  open MR  the forge has an open request from its branch ('1st pr list')
  clean    no uncommitted change and no untracked file
  ignored  ignored files outside the discard list are archived first; over the
           archive cap, or unreadable, they keep it
  marker   a keep marker such as .specs/ is present
  done     HEAD is in the default branch, or merging it into the default
           branch (both ways) changes nothing: squash-merged work
  idle     no git activity for idle_days

Usage:
  worktree_sweep.py [--apply] [--config PATH] [--no-sync] [--json] [--notify] [--launchd]
  worktree_sweep.py [--config PATH] --show-mode | --set-mode MODE | --set-roots DIR...

--launchd is the scheduled run. It skips when a run completed within
min_interval_hours (unless 'worktree-sweepctl run' left a run-now file),
defers quietly while the forge answers for no repository (until
escalate_hours), and prints nothing; status.json, completed.stamp and
attention in the state folder say how it went.

Every worktree is judged before any is removed, and judged again right before
its own removal, so work that started meanwhile keeps it.
"""
from __future__ import annotations

import argparse
import calendar
import fcntl
import fnmatch
import json
import os
import re
import signal
import subprocess
import sys
import tarfile
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

HOME = Path.home()
STATE = Path(os.environ.get("XDG_STATE_HOME") or HOME / ".local" / "state") / "worktree-sweep"
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or HOME / ".config") / "worktree-sweep" / "config.toml"

DEFAULTS = {
    "roots": [],
    "mode": "report",
    "idle_days": 3,
    "max_removals": 25,
    "scan_depth": 4,
    "first": "1st",
    "sync": True,
    "archive_max_mb": 100,
    # Ignored paths that may go without a copy. A pattern ending in "/" names
    # a directory anywhere in the tree; any other pattern matches a path or a
    # file name.
    "discard": [
        "target/", "node_modules/", ".build/", "DerivedData/", "dist/",
        ".venv/", "__pycache__/", ".next/", ".pytest_cache/", ".ruff_cache/",
        ".mypy_cache/", ".godot/", ".cache/", ".scratch/", ".DS_Store",
        ".claude/settings.local.json", "*.localhost.pem", "*.localhost-key.pem",
    ],
    "keep_markers": [".specs"],
    # --launchd: a scheduled run is skipped when one completed this recently...
    "min_interval_hours": 20,
    # ...and an unreachable forge defers it quietly until this long has passed.
    "escalate_hours": 48,
}

SKIP_DIRS = {".git", "node_modules", "target", ".build", "DerivedData", ".venv", ".claude", "worktrees"}
CLAUDE_LOCK = re.compile(r"^claude (?:session|agent) \S+ \(pid (\d+) start (.+)\)\s*$")
# sequencer: a cherry-pick or revert of several commits, which can be pending
# with no *_HEAD file (a conflict resolved with a plain 'git commit').
IN_PROGRESS = ("MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "BISECT_LOG", "rebase-merge", "rebase-apply",
               "sequencer", "index.lock")

CONFIG_TEMPLATE = """\
# worktree-sweep's machine-local settings (scripts/worktree-sweep/README.md).
# The folders scanned for git repositories and their worktrees:
roots = []
# "report" lists what a run would remove; "apply" removes it.
mode = "report"
# Further keys and their defaults: idle_days = 3, max_removals = 25,
# scan_depth = 4, archive_max_mb = 100, min_interval_hours = 20,
# escalate_hours = 48, discard = [...], keep_markers = [".specs"].
"""


class Refuse(Exception):
    """A whole run cannot be judged safely."""


def run(args: list[str], cwd: Path | None = None, timeout: int = 120) -> subprocess.CompletedProcess:
    """Run a command. A timeout or a missing program comes back as a failed
    result, never an exception, so one hung call cannot end the run unreported."""
    try:
        return subprocess.run(args, cwd=cwd, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return subprocess.CompletedProcess(args, 124, "", f"{args[0]} timed out after {timeout}s")
    except OSError as e:
        return subprocess.CompletedProcess(args, 127, "", f"{args[0]}: {e}")


def git(where: Path, *args: str) -> subprocess.CompletedProcess:
    # --no-optional-locks: a status check must not rewrite a live session's index
    return run(["git", "--no-optional-locks", "-C", str(where), *args])


def load_config(path: Path) -> dict:
    cfg = dict(DEFAULTS)
    if path.exists():
        with path.open("rb") as f:
            cfg.update(tomllib.load(f))
    cfg["roots"] = [Path(os.path.expanduser(r)) for r in cfg["roots"]]
    if cfg["mode"] not in ("report", "apply"):
        raise SystemExit(f"worktree-sweep: mode must be report or apply, not {cfg['mode']!r}")
    return cfg


def set_key(text: str, key: str, value) -> str:
    """The TOML text with one top-level key set, its other lines and the
    key's own trailing comment as they were."""
    new = f"{key} = {json.dumps(value, ensure_ascii=False)}"
    lines = re.split(r"(?<=\n)", text)
    starts = re.compile(rf"""\s*(?:{key}|"{key}"|'{key}')\s*=""")
    start = next((i for i, line in enumerate(lines) if starts.match(line)), None)
    if start is None:
        return new + "\n" + text  # first, so it lands outside any table

    def parses(s: str) -> bool:
        try:
            tomllib.loads(s)
        except tomllib.TOMLDecodeError:
            return False
        return True

    for end in range(start + 1, len(lines) + 1):  # a value can span lines
        old = "".join(lines[start:end])
        if parses(old):
            comment = next((old[m.start():].rstrip() for m in re.finditer(r"\s*#", old) if parses(old[:m.start()])), "")
            return "".join(lines[:start]) + new + comment + "\n" + "".join(lines[end:])
    return text


def edit_config(path: Path, changes: dict) -> None:
    """Set top-level keys and leave the rest of the file alone. The result is
    parsed as a run parses it, and replaces the file only when it differs in
    exactly these keys."""
    path = path.resolve()
    try:
        text = path.read_text() if path.exists() else CONFIG_TEMPLATE
        want = tomllib.loads(text) | changes
        for key, value in changes.items():
            text = set_key(text, key, value)
        done = tomllib.loads(text) == want
    except (OSError, ValueError) as e:
        raise SystemExit(f"worktree-sweep: cannot edit {path}: {e}")
    if not done:
        raise SystemExit(f"worktree-sweep: cannot set {', '.join(changes)} in {path}; edit it by hand")
    path.parent.mkdir(parents=True, exist_ok=True)
    write_private(path, text)


def set_roots(path: Path, dirs: list[str]) -> None:
    """Scan these folders, in report mode: new roots get a report before a removal."""
    for d in dirs:
        if not Path(d).is_dir():
            raise SystemExit(f"worktree-sweep: not a directory: {d}")
    was = load_config(path)["mode"]
    edit_config(path, {"roots": [str(Path(d).resolve()) for d in dirs], "mode": "report"})
    print(f"wrote {path}" + ("; mode is report again until the new roots are reviewed" if was == "apply" else ""))


def find_repos(roots: list[Path], depth: int) -> list[Path]:
    repos: list[Path] = []

    def walk(d: Path, left: int) -> None:
        if (d / ".git").is_dir():
            repos.append(d)
        if left == 0:
            return
        try:
            children = sorted(d.iterdir())
        except OSError:
            return
        for c in children:
            if c.name in SKIP_DIRS or c.is_symlink() or not c.is_dir():
                continue
            walk(c, left - 1)

    for root in roots:
        if root.is_dir() and not root.is_symlink():
            walk(root, depth)
    return repos


def live_cwds(timeout: int = 120) -> list[str]:
    p = run(["lsof", "-a", "-d", "cwd", "-Fn"], timeout=timeout)
    # Mounts it cannot stat only warn and leave the status 0; a failed scan can
    # have listed some processes and missed others.
    if p.returncode != 0:
        raise Refuse(f"lsof failed ({p.returncode}); cannot tell what is in use")
    lines = [line[1:] for line in p.stdout.splitlines() if line.startswith("n")]
    if not lines:
        raise Refuse("lsof listed no working directories; cannot tell what is in use")
    return lines


LSTART = "%a %b %d %H:%M:%S %Y"


def claude_lock_is_dead(reason: str) -> bool | None:
    """True when the lock is a Claude Code session's and its process is gone,
    False when it may be alive, None when the lock is not Claude's.

    Claude Code writes the start time in UTC; ps prints local time. A live pid
    counts as a different process only when both times parse and the lock's
    time, read as UTC or as local time, is more than two seconds off."""
    m = CLAUDE_LOCK.match(reason)
    if not m:
        return None
    p = subprocess.run(["ps", "-o", "lstart=", "-p", m.group(1)], capture_output=True, text=True,
                       env=dict(os.environ, LC_ALL="C"), timeout=30)
    if not p.stdout.strip():
        return True  # no such process
    try:
        started = time.mktime(time.strptime(" ".join(p.stdout.split()), LSTART))
        written = time.strptime(" ".join(m.group(2).split()), LSTART)
    except ValueError:
        return False  # cannot tell: treat as alive
    gap = min(abs(started - calendar.timegm(written)), abs(started - time.mktime(written)))
    return gap > 2


def open_request_branches(repo: Path, first: str) -> set[str] | None:
    try:
        p = run([first, "pr", "list", "--json"], cwd=repo)
        doc = json.loads(p.stdout) if p.returncode == 0 else None
    except (OSError, ValueError, subprocess.TimeoutExpired):
        return None
    if not isinstance(doc, dict) or not isinstance(doc.get("requests"), list):
        return None
    return {r["source"] for r in doc["requests"] if isinstance(r, dict) and isinstance(r.get("source"), str)}


def default_ref(repo: Path) -> str | None:
    p = git(repo, "symbolic-ref", "--short", "refs/remotes/origin/HEAD")
    ref = p.stdout.strip() if p.returncode == 0 else "origin/main"
    ok = git(repo, "rev-parse", "--verify", "--quiet", ref + "^{commit}").returncode == 0
    return ref if ok else None


def list_worktrees(repo: Path) -> list[dict]:
    p = git(repo, "worktree", "list", "--porcelain", "-z")
    if p.returncode != 0:
        raise Refuse(f"git worktree list failed in {repo}")
    recs, cur = [], {}
    for fld in p.stdout.split("\0"):
        if fld == "":
            if cur:
                recs.append(cur)
                cur = {}
            continue
        key, _, value = fld.partition(" ")
        cur[key] = value
    if cur:
        recs.append(cur)
    return recs[1:]  # the first record is the main checkout


def discardable(path: str, patterns: list[str]) -> bool:
    parts = path.rstrip("/").split("/")
    for pat in patterns:
        if pat.endswith("/"):
            if pat[:-1] in parts:
                return True
        elif fnmatch.fnmatch(path.rstrip("/"), pat) or fnmatch.fnmatch(parts[-1], pat):
            return True
    return False


def read_changes(wt: Path) -> tuple[int, list[str]] | None:
    """How many paths are changed or untracked, and the ignored paths; None when git fails."""
    st = git(wt, "status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignored=matching")
    if st.returncode != 0:
        return None
    fields = st.stdout.split("\0")
    changes, ignored, i = 0, [], 0
    while i < len(fields):
        entry = fields[i]
        i += 1
        if not entry:
            continue
        code, path = entry[:2], entry[3:]
        if code[0] in "RC":
            i += 1  # a rename or copy carries its source path next
        if code == "!!":
            ignored.append(path)
        else:
            changes += 1
    return changes, ignored


def files_to_archive(wt: Path, ignored: list[str], patterns: list[str]) -> dict[str, tuple[int, ...]]:
    """Each file and symlink under the ignored paths that the discard list does
    not cover, with its size and what tells a changed file: a copy that keeps
    size and mtime still moves the ctime or the inode. git names an ignored
    directory without its contents, so the list is applied at every level.
    Raises OSError when any of it cannot be read."""
    found: dict[str, tuple[int, ...]] = {}

    def add(rel: str) -> None:
        if not discardable(rel, patterns):
            st = (wt / rel).lstat()
            found[rel] = (st.st_size, st.st_mtime_ns, st.st_ctime_ns, st.st_ino)

    def fail(e: OSError) -> None:
        raise e

    for path in ignored:
        rel = path.rstrip("/")
        if discardable(path, patterns):
            continue
        if (wt / rel).is_symlink() or not (wt / rel).is_dir():
            add(rel)
            continue
        for dirpath, dirs, files in os.walk(wt / rel, onerror=fail, followlinks=False):
            here = Path(dirpath).relative_to(wt)
            links = [d for d in dirs if (wt / here / d).is_symlink()]
            dirs[:] = [d for d in dirs if d not in links and not discardable(f"{here / d}/", patterns)]
            for name in files + links:
                add(str(here / name))
    return found


@dataclass
class Verdict:
    repo: Path
    worktree: Path
    branch: str
    head: str = ""
    reasons: list[str] = field(default_factory=list)
    to_archive: dict[str, tuple[int, ...]] = field(default_factory=dict)
    stale_lock: str | None = None  # the reason of a dead session's lock
    done: str = ""
    idle_days: float | None = None

    @property
    def remove(self) -> bool:
        return not self.reasons

    def keep(self, why: str) -> None:
        self.reasons.append(why)


def judge(repo: Path, rec: dict, cfg: dict, cwds: list[str], requests: set[str] | None,
          default: str | None) -> Verdict:
    wt = Path(rec["worktree"])
    v = Verdict(repo, wt, rec.get("branch", "").removeprefix("refs/heads/") or "(detached)")
    keep = v.keep

    if not wt.is_dir():
        keep("directory is gone (git worktree prune clears it)")
        return v
    if wt.is_symlink() or repo.resolve() not in wt.resolve().parents:
        keep("outside its repository's checkout")
        return v

    if "locked" in rec:
        if claude_lock_is_dead(rec["locked"]):
            v.stale_lock = rec["locked"]
        else:
            keep("locked" + (f": {rec['locked']}" if rec["locked"] else ""))

    where = str(wt)
    if any(c == where or c.startswith(where + "/") for c in cwds):
        keep("a process is working inside it")

    gd = git(wt, "rev-parse", "--absolute-git-dir")
    if gd.returncode != 0:
        keep("cannot read its git directory")
        return v
    gitdir = Path(gd.stdout.strip())
    busy = [n for n in IN_PROGRESS if (gitdir / n).exists()]
    if busy:
        keep("git operation in progress: " + ", ".join(busy))

    if requests is None:
        keep("cannot list the forge's open requests")
    elif v.branch in requests:
        keep("open merge request")

    read = read_changes(wt)
    if read is None:
        keep("git status failed")
    else:
        changes, ignored = read
        if changes:
            keep(f"{changes} uncommitted or untracked path(s)")
        try:
            v.to_archive = files_to_archive(wt, ignored, cfg["discard"])
        except OSError:
            keep("cannot measure ignored files to archive")
        size = sum(n for n, *_ in v.to_archive.values())
        if size > cfg["archive_max_mb"] * 1024 * 1024:
            keep(f"ignored files to keep are {size // (1024 * 1024)} MB, over the archive cap")

    for marker in cfg["keep_markers"]:
        if (wt / marker).exists():
            keep(f"{marker} present")

    hp = git(wt, "rev-parse", "HEAD")
    v.head = hp.stdout.strip() if hp.returncode == 0 else ""
    if not v.head or default is None:
        keep("cannot compare with the default branch")
    else:
        anc = git(wt, "merge-base", "--is-ancestor", "HEAD", default)
        if anc.returncode == 0:
            v.done = "in " + default
        elif anc.returncode == 1:
            want = git(wt, "rev-parse", default + "^{tree}").stdout.strip()
            a = git(wt, "merge-tree", "--write-tree", default, "HEAD")
            b = git(wt, "merge-tree", "--write-tree", "HEAD", default)
            same = (want and a.returncode == 0 and b.returncode == 0
                    and a.stdout.split("\n")[0].strip() == want
                    and b.stdout.split("\n")[0].strip() == want)
            if same:
                v.done = "content already in " + default
            else:
                keep("has work that is not in " + default)
        else:
            keep("cannot compare with the default branch")

    newest = wt.stat().st_mtime
    for name in ("index", "HEAD", "logs/HEAD"):
        p = gitdir / name
        if p.exists():
            newest = max(newest, p.stat().st_mtime)
    v.idle_days = round((time.time() - newest) / 86400, 1)
    if v.idle_days < cfg["idle_days"]:
        keep(f"active {v.idle_days} day(s) ago")
    return v


def notify(message: str) -> None:
    run(["osascript", "-e", "on run argv", "-e",
         'display notification (item 1 of argv) with title "worktree-sweep"', "-e", "end run", message],
        timeout=15)


def archive(v: Verdict) -> Path:
    """Copy the worktree's ignored files to a private tarball (they can hold secrets)."""
    dest = STATE / "archive" / v.repo.name
    dest.mkdir(mode=0o700, parents=True, exist_ok=True)
    out = dest / f"{v.worktree.name}-{time.strftime('%Y%m%dT%H%M%S')}.tar.gz"
    fd = os.open(out, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        with os.fdopen(fd, "wb") as f, tarfile.open(fileobj=f, mode="w:gz", dereference=False) as tar:
            for rel in v.to_archive:
                tar.add(v.worktree / rel, arcname=rel, recursive=False)
    except (OSError, tarfile.TarError):
        out.unlink(missing_ok=True)
        raise
    return out


def write_private(path: Path, text: str) -> None:
    """Replace a file in one step, readable by this user only."""
    tmp = path.with_name(f".{path.name}.{os.getpid()}")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(text)
    os.replace(tmp, path)


def rotate(path: Path, max_bytes: int) -> None:
    """Keep one older generation of a log that has grown past max_bytes."""
    try:
        if path.stat().st_size > max_bytes:
            os.replace(path, path.with_name(path.name + ".1"))
    except FileNotFoundError:
        pass


def read_status() -> dict:
    try:
        doc = json.loads((STATE / "status.json").read_text())
    except (OSError, ValueError):
        return {}
    return doc if isinstance(doc, dict) else {}


def hours_since(stamp) -> float | None:
    return (time.time() - stamp) / 3600 if isinstance(stamp, (int, float)) else None


def hold_awake() -> None:
    """Keep the Mac from idle sleep until this process exits (no effect in dark wake)."""
    if os.path.exists("/usr/bin/caffeinate"):
        try:
            os.posix_spawn("/usr/bin/caffeinate", ["caffeinate", "-i", "-w", str(os.getpid())], os.environ)
        except OSError:
            pass


def sweep(cfg: dict, apply: bool, args, record, out: dict) -> None:
    """Judge every worktree and, in apply mode, remove the finished ones.
    Fills out as it goes, so a run stopped partway still reports what it did."""
    lines, problems = out["lines"], out["problems"]
    cwds = live_cwds()
    verdicts: list[Verdict] = []
    judged_with: dict[Path, tuple[set[str] | None, str | None]] = {}
    with_worktrees = forge_down = 0
    for repo in find_repos(cfg["roots"], cfg["scan_depth"]):
        try:
            recs = list_worktrees(repo)
        except Refuse as e:
            problems.append(str(e))
            continue
        if not recs:
            continue
        with_worktrees += 1
        if cfg["sync"] and not args.no_sync:
            s = run([cfg["first"], "sync"], cwd=repo)
            if s.returncode != 0:
                problems.append(f"1st sync failed in {repo}: {s.stderr.strip()[:200]}")
        default = default_ref(repo)
        requests = open_request_branches(repo, cfg["first"])
        if requests is None:
            forge_down += 1
            problems.append(f"cannot list open requests in {repo}; kept its worktrees")
        judged_with[repo] = (requests, default)
        for rec in recs:
            try:
                verdicts.append(judge(repo, rec, cfg, cwds, requests, default))
            except Stopped:
                raise
            except Exception as e:  # any surprise keeps the worktree
                v = Verdict(repo, Path(rec.get("worktree", "?")), "?")
                v.keep(f"error while judging: {e}")
                verdicts.append(v)
                problems.append(f"error while judging {v.worktree}: {e}")
    out["verdicts"] = verdicts
    out["forge_down"] = with_worktrees > 0 and forge_down == with_worktrees

    if apply and not out["forge_down"] and any(v.remove for v in verdicts):
        hold_awake()
    for v in sorted(verdicts, key=lambda x: (str(x.repo), str(x.worktree))):
        if not v.remove:
            lines.append(f"keep    {v.worktree}  [{v.branch}]  " + "; ".join(v.reasons))
            continue
        if not apply:
            extra = f", archive {len(v.to_archive)} ignored file(s)" if v.to_archive else ""
            lines.append(f"remove  {v.worktree}  [{v.branch}]  {v.done}, idle {v.idle_days}d{extra}")
            continue
        if out["removed"] >= cfg["max_removals"]:
            lines.append(f"later   {v.worktree}  [{v.branch}]  over this run's cap of {cfg['max_removals']}")
            continue
        judge_again(v, cfg, *judged_with[v.repo], problems)
        if not v.remove:
            lines.append(f"keep    {v.worktree}  [{v.branch}]  changed since it was judged: " + "; ".join(v.reasons))
            continue
        # A stop request waits for the removal in hand, then ends the run.
        _stop["critical"] = True
        try:
            remove_one(v, cfg, *judged_with[v.repo], record, out)
        finally:
            _stop["critical"] = False
        if _stop["requested"]:
            raise Stopped()

    if apply:
        gone = {v.repo for v in verdicts if v.reasons and v.reasons[0].startswith("directory is gone")}
        for repo in sorted(gone):
            p = git(repo, "worktree", "prune", "-v")
            record(event="pruned", repo=repo, entries=p.stderr.strip().splitlines(), ok=p.returncode == 0)
            if p.returncode != 0:
                problems.append(f"git worktree prune failed in {repo}: {p.stderr.strip()[:200]}")


def current_record(v: Verdict) -> dict | None:
    return next((r for r in list_worktrees(v.repo) if r.get("worktree") == str(v.worktree)), None)


def judge_again(v: Verdict, cfg: dict, requests: set[str] | None, default: str | None, problems: list[str]) -> None:
    """Replace a verdict with one made now. The first may be minutes old, and
    git removes a worktree with a process or a new ignored file in it."""
    try:
        rec = current_record(v)
        if rec is None:
            v.keep("no longer a worktree of its repository")
        else:
            vars(v).update(vars(judge(v.repo, rec, cfg, live_cwds(), requests, default)))
    except Stopped:
        raise
    except Exception as e:  # any surprise keeps the worktree
        v.keep(f"error while judging: {e}")
        problems.append(f"error while judging {v.worktree} again: {e}")


def remove_one(v: Verdict, cfg: dict, requests: set[str] | None, default: str | None, record, out: dict) -> None:
    lines = out["lines"]
    saved = None

    def keep(why: str, problem: bool = True) -> None:
        v.keep(why)
        lines.append(f"keep    {v.worktree}  [{v.branch}]  {why}")
        if problem:
            out["problems"].append(f"{v.worktree}: {why}")

    if v.to_archive:
        try:
            saved = archive(v)
        except (OSError, tarfile.TarError) as e:
            return keep(f"archiving failed: {e}")
    # Archiving takes time, so every check runs once more: nobody may have
    # moved in, the archive must hold what the removal deletes, and the lock
    # released must be the one judged dead. A stop request waits for this, so
    # lsof gets less than launchd's 60 seconds.
    why, failed = "", False
    try:
        rec = current_record(v)
        if rec is None:
            why = "no longer a worktree of its repository"
        else:
            last = judge(v.repo, rec, cfg, live_cwds(timeout=30), requests, default)
            why = "; ".join(last.reasons)
            if not why and (last.to_archive, last.stale_lock) != (v.to_archive, v.stale_lock):
                why = "its ignored files or its lock changed"
    except Exception as e:  # any surprise keeps the worktree
        why, failed = f"error in the last check: {e}", True
    if why:
        if saved:
            saved.unlink(missing_ok=True)  # the worktree still has the files
        return keep(why if failed else f"changed during the removal: {why}", problem=failed)
    if v.stale_lock is not None:
        u = git(v.repo, "worktree", "unlock", str(v.worktree))
        if u.returncode != 0:
            return keep(f"unlock failed: {u.stderr.strip()}")
    r = git(v.repo, "worktree", "remove", str(v.worktree))
    ok = r.returncode == 0
    out["removed" if ok else "refused"] += 1
    record(event="removed" if ok else "refused", repo=v.repo, worktree=v.worktree, branch=v.branch,
           head=v.head, done=v.done, archive=saved, why=None if ok else r.stderr.strip())
    lines.append(("removed " if ok else "refused ") + f"{v.worktree}  [{v.branch}]  head {v.head[:12]}"
                 + (f", archived to {saved}" if saved else "") + ("" if ok else f": {r.stderr.strip()}"))


class Stopped(Exception):
    """A SIGTERM (launchd stopping the job, logout, shutdown) ended the run."""


_stop = {"requested": False, "critical": False}


def _on_term(signum, frame) -> None:
    _stop["requested"] = True
    if not _stop["critical"]:
        raise Stopped()


def main() -> int:
    ap = argparse.ArgumentParser(description="Remove finished git worktrees.")
    ap.add_argument("--apply", action="store_true", help="remove; otherwise the config's mode decides")
    ap.add_argument("--config", type=Path, default=CONFIG)
    ap.add_argument("--no-sync", action="store_true", help="skip '1st sync' before judging")
    ap.add_argument("--json", action="store_true", help="print the verdicts as JSON")
    ap.add_argument("--notify", action="store_true", help="post a macOS notification when a run needs attention")
    ap.add_argument("--launchd", action="store_true",
                    help="the scheduled run: skip when a run completed within min_interval_hours, "
                         "defer quietly while the forge is unreachable, print nothing")
    config = ap.add_mutually_exclusive_group()
    config.add_argument("--show-mode", action="store_true", help="print the config's mode and exit")
    config.add_argument("--set-mode", choices=("report", "apply"), help="set the config's mode and exit")
    config.add_argument("--set-roots", nargs="+", metavar="DIR",
                        help="set the config's roots, back in report mode, and exit; writes a config where there is none")
    args = ap.parse_args()

    if args.set_roots:
        set_roots(args.config, args.set_roots)
        return 0
    if args.set_mode:
        edit_config(args.config, {"mode": args.set_mode})
        return 0
    cfg = load_config(args.config)
    if args.show_mode:
        print(cfg["mode"])
        return 0
    apply = args.apply or cfg["mode"] == "apply"
    if not cfg["roots"]:
        print(f"worktree-sweep: no roots in {args.config}", file=sys.stderr)
        return 2

    STATE.mkdir(mode=0o700, parents=True, exist_ok=True)
    lock = (STATE / "run.lock").open("w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        print("worktree-sweep: another run is in progress", file=sys.stderr)
        return 1

    prior = read_status()
    run_now = STATE / "run-now"  # written by 'worktree-sweepctl run' to skip the interval
    forced = run_now.exists()
    run_now.unlink(missing_ok=True)
    if args.launchd and not forced:
        since = hours_since(prior.get("completed_at"))
        if since is not None and since < cfg["min_interval_hours"]:
            return 0

    rotate(STATE / "log.jsonl", 5 << 20)
    log = os.fdopen(os.open(STATE / "log.jsonl", os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600), "a")

    def record(**kv) -> None:
        kv["at"] = time.strftime("%Y-%m-%dT%H:%M:%S")
        log.write(json.dumps(kv, default=str) + "\n")
        log.flush()

    signal.signal(signal.SIGTERM, _on_term)
    header = f"worktree-sweep {'apply' if apply else 'report'} {time.strftime('%Y-%m-%d %H:%M')}"
    out = {"lines": [header], "problems": [], "verdicts": [], "removed": 0, "refused": 0,
           "forge_down": None}  # None until every repository was asked
    outcome = None
    try:
        sweep(cfg, apply, args, record, out)
    except Refuse as e:
        outcome = "refused"
        out["problems"].append(f"{e}; nothing judged")
    except Stopped:
        outcome = "stopped"
        out["lines"].append("stopped: the run was asked to end (SIGTERM); nothing more removed")
    signal.signal(signal.SIGTERM, signal.SIG_DFL)

    problems, verdicts, removed, refused = out["problems"], out["verdicts"], out["removed"], out["refused"]
    now = time.time()
    # When the outage began, for a job that has never completed a run. A run
    # that ended before it knew carries it on; one the forge answered clears it.
    down_since = None
    if out["forge_down"]:
        down_since = prior.get("forge_down_since") or now
    elif out["forge_down"] is None:
        down_since = prior.get("forge_down_since")
    if outcome is None and out["forge_down"] and args.launchd:
        stale = hours_since(prior.get("completed_at") or down_since)
        if stale is None or stale < cfg["escalate_hours"]:
            outcome = "deferred"
            out["lines"].append("deferred: the forge did not answer for any repository; the next slot tries again")
        else:
            problems.append(f"the forge has not answered for {stale:.0f} hours; no run has completed since")
    if outcome is None:
        outcome = "problems" if problems or refused else "ok"

    keep_n = sum(1 for v in verdicts if not v.remove)
    lines = out["lines"]
    lines.append(f"{len(verdicts)} worktrees: {keep_n} kept, "
                 + (f"{removed} removed, {refused} refused" if apply else f"{len(verdicts) - keep_n} to remove"))
    lines += [f"problem: {p}" for p in problems]
    report = "\n".join(lines) + "\n"
    write_private(STATE / "last-report.txt", report)

    completed = outcome in ("ok", "problems")
    status = {
        "version": 1,
        "code": os.environ.get("WORKTREE_SWEEP_VERSION", "checkout"),
        "outcome": outcome,
        "mode": "apply" if apply else "report",
        "run_at": now,
        "completed_at": now if completed else prior.get("completed_at"),
        "forge_down_since": down_since,
        "worktrees": len(verdicts), "kept": keep_n, "removed": removed, "refused": refused,
        "problems": problems,
    }
    write_private(STATE / "status.json", json.dumps(status, indent=1) + "\n")
    if completed:
        (STATE / "completed.stamp").touch()
    attention = STATE / "attention"
    if outcome in ("problems", "refused"):
        write_private(attention, report)
    elif outcome == "ok":
        attention.unlink(missing_ok=True)
    record(event="run", outcome=outcome, mode=status["mode"], code=status["code"], worktrees=len(verdicts),
           kept=keep_n, removed=removed, refused=refused, problems=problems)

    if args.json:
        print(json.dumps([v.__dict__ | {"remove": v.remove} for v in verdicts], default=str, indent=1))
    elif not args.launchd:
        sys.stdout.write(report)
    elif outcome in ("problems", "refused"):
        print(f"worktree-sweep {outcome}: " + "; ".join(problems), file=sys.stderr)
    if args.notify and outcome in ("problems", "refused"):
        notify(f"worktree-sweep needs a look: {len(problems)} problem(s), {refused} refused. "
               f"See {STATE / 'last-report.txt'}")
    return {"ok": 0, "deferred": 0, "stopped": 143}.get(outcome, 1)


if __name__ == "__main__":
    sys.exit(main())
