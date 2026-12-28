"""End-to-end tests for worktree_sweep.py on throwaway repositories.

Run: python3 -I -m unittest discover -s scripts/worktree-sweep -v
No network: origin/main is set with update-ref and the forge is a fake '1st'.
"""
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import unittest
from pathlib import Path
from unittest import mock

TOOL = Path(__file__).with_name("worktree_sweep.py")


def sh(*args, cwd=None, check=True):
    p = subprocess.run(list(args), cwd=cwd, capture_output=True, text=True)
    if check and p.returncode != 0:
        raise AssertionError(f"{args} failed: {p.stderr}")
    return p.stdout.strip()


class Sweep(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="wts-")).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.root = self.tmp / "projects"
        self.repo = self.root / "app"
        self.state = self.tmp / "state"
        self.repo.mkdir(parents=True)
        g = self.git
        g("init", "-q", "-b", "main")
        g("config", "user.email", "t@example.invalid")
        g("config", "user.name", "t")
        g("config", "commit.gpgsign", "false")
        (self.repo / ".gitignore").write_text("target/\n*.notes\n.specs/\n.scratch/\nlocal/\n")
        (self.repo / "a.txt").write_text("one\ntwo\nthree\n")
        g("add", ".")
        g("commit", "-q", "-m", "base")
        self.publish()
        # a fake 1st: 'pr list --json' prints requests.json, 'sync' succeeds
        self.requests = self.tmp / "requests.json"
        self.requests.write_text(json.dumps({"version": 1, "requests": []}))
        self.first = self.tmp / "fake-1st"
        # a repo whose .git holds forge-down gets a failing 1st; pr-delay slows
        # 'pr list', and a repo's .git/on-pr runs during its 'pr list'
        self.first.write_text(
            "#!/bin/sh\n"
            '[ -e .git/forge-down ] && exit 1\n'
            f'[ -e "{self.tmp}/pr-delay" ] && [ "$1" = pr ] && sleep 5\n'
            '[ "$1" = pr ] && [ -e .git/on-pr ] && . ./.git/on-pr\n'
            f'if [ "$1" = pr ]; then cat "{self.requests}"; fi\n'
            "exit 0\n")
        self.first.chmod(0o755)

    # helpers
    def git(self, *args, cwd=None):
        return sh("git", "-C", str(cwd or self.repo), *args)

    def publish(self):
        self.git("update-ref", "refs/remotes/origin/main", "main")
        self.git("symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")

    def add(self, name, commits=0):
        wt = self.repo / ".claude" / "worktrees" / name
        self.git("worktree", "add", "-q", "-b", name, str(wt), "main")
        for i in range(commits):
            (wt / f"{name}-{i}.txt").write_text(f"{name} {i}\n")
            self.git("add", ".", cwd=wt)
            self.git("commit", "-q", "-m", f"{name} {i}", cwd=wt)
        return wt

    def sweep(self, *extra, idle_days=0, mode="apply", more="", sync=False, path=None):
        cfg = self.tmp / "config.toml"
        cfg.write_text(f'roots = ["{self.root}"]\nmode = "{mode}"\nidle_days = {idle_days}\n'
                       f'first = "{self.first}"\nsync = {str(sync).lower()}\n{more}')
        env = dict(os.environ, XDG_STATE_HOME=str(self.state))
        if path:
            env["PATH"] = f"{path}:{env['PATH']}"
        p = subprocess.run([sys.executable, "-I", str(TOOL), "--config", str(cfg), *extra],
                           capture_output=True, text=True, env=env)
        return p

    @property
    def status(self):
        return json.loads((self.state / "worktree-sweep" / "status.json").read_text())

    def merged(self, name):
        self.add(name, commits=1)
        self.git("merge", "-q", "--ff-only", name)
        self.publish()

    def other_repo(self):
        """A second repository with a worktree, judged after app."""
        other = self.root / "other"
        other.mkdir()
        sh("git", "-C", str(other), "init", "-q", "-b", "main")
        sh("git", "-C", str(other), "-c", "user.email=t@example.invalid", "-c", "user.name=t",
           "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "base")
        sh("git", "-C", str(other), "worktree", "add", "-q", "-b", "x", str(other / "wt"), "main")
        return other

    def archives(self, name):
        return list((self.state / "worktree-sweep" / "archive" / "app").glob(f"{name}-*.tar.gz"))

    def listed(self):
        out = self.git("worktree", "list", "--porcelain")
        return {Path(l.split(" ", 1)[1]).name for l in out.splitlines() if l.startswith("worktree ")}

    # tests
    def test_launchd_run_skips_within_interval_unless_asked(self):
        p = self.sweep("--launchd")
        self.assertEqual((p.returncode, p.stdout), (0, ""), p.stderr)
        self.assertEqual(self.status["outcome"], "ok")
        self.assertTrue((self.state / "worktree-sweep" / "completed.stamp").exists())
        self.merged("later")
        self.sweep("--launchd")
        self.assertIn("later", self.listed(), "a run within min_interval_hours must skip")
        (self.state / "worktree-sweep" / "run-now").touch()
        self.sweep("--launchd")
        self.assertNotIn("later", self.listed())
        self.assertFalse((self.state / "worktree-sweep" / "run-now").exists())

    def test_unreachable_forge_defers_quietly_then_escalates(self):
        self.merged("waiting")
        (self.repo / ".git" / "forge-down").touch()
        p = self.sweep("--launchd", "--no-sync")
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(self.status["outcome"], "deferred")
        self.assertIn("waiting", self.listed())
        self.assertFalse((self.state / "worktree-sweep" / "attention").exists())
        # no run has completed for 50 hours: a problem now
        st = self.status | {"completed_at": time.time() - 50 * 3600}
        (self.state / "worktree-sweep" / "status.json").write_text(json.dumps(st))
        p = self.sweep("--launchd", "--no-sync")
        self.assertEqual(p.returncode, 1)
        self.assertEqual(self.status["outcome"], "problems")
        self.assertTrue((self.state / "worktree-sweep" / "attention").exists())

    def test_outage_before_any_completed_run_escalates_too(self):
        self.merged("waiting")
        down = self.repo / ".git" / "forge-down"
        down.touch()
        self.sweep("--launchd", "--no-sync")
        self.assertEqual(self.status["outcome"], "deferred")
        self.assertIsNone(self.status["completed_at"])
        first = self.status["forge_down_since"]
        self.sweep("--launchd", "--no-sync")
        self.assertEqual(self.status["forge_down_since"], first, "a later attempt must not restart the clock")
        st = self.status | {"forge_down_since": time.time() - 50 * 3600}
        (self.state / "worktree-sweep" / "status.json").write_text(json.dumps(st))
        p = self.sweep("--launchd", "--no-sync")
        self.assertEqual((p.returncode, self.status["outcome"]), (1, "problems"))
        down.unlink()
        self.sweep("--no-sync")
        self.assertIsNone(self.status["forge_down_since"])

    def test_failed_lsof_scan_removes_nothing(self):
        self.merged("maybe-used")
        fake = self.tmp / "bin"
        fake.mkdir()
        (fake / "lsof").write_text("#!/bin/sh\necho p1\necho n/\nexit 1\n")
        (fake / "lsof").chmod(0o755)
        p = self.sweep(path=fake)
        self.assertEqual((p.returncode, self.status["outcome"]), (1, "refused"), p.stdout)
        self.assertIn("maybe-used", self.listed())

    def test_changes_after_judging_are_seen(self):
        late, locked, entered = self.add("late"), self.add("locked"), self.add("entered")
        (self.other_repo() / ".git" / "on-pr").write_text(
            f'echo remember > "{late}/todo.notes"\n'
            f'git -C "{self.repo}" worktree lock --reason mine "{locked}"\n'
            f'(cd "{entered}" && exec sleep 20) >/dev/null 2>&1 &\n')
        p = self.sweep()
        self.assertNotIn("late", self.listed(), p.stdout)
        (saved,) = self.archives("late")
        with tarfile.open(saved) as t:
            self.assertEqual(t.getnames(), ["todo.notes"])
        self.assertIn("locked", self.listed())
        self.assertIn("entered", self.listed())
        self.assertIn("changed since it was judged: locked: mine", p.stdout)
        self.assertIn("changed since it was judged: a process is working inside it", p.stdout)

    def test_changes_during_the_removal_keep_the_worktree(self):
        spec = importlib.util.spec_from_file_location("worktree_sweep", TOOL)
        m = importlib.util.module_from_spec(spec)
        with mock.patch.dict(sys.modules, worktree_sweep=m):
            spec.loader.exec_module(m)
        m.STATE = self.tmp / "own-state"
        cfg = m.DEFAULTS | {"idle_days": 0}
        archive = m.archive
        dead = "claude session x (pid 999999 start Mon Jan  1 00:00:00 2024)"

        def attempt(name, during):
            wt = self.add(name)
            (wt / "todo.notes").write_text("one\n")
            self.git("worktree", "lock", "--reason", dead, str(wt))
            rec = next(r for r in m.list_worktrees(self.repo) if r["worktree"] == str(wt))
            v = m.judge(self.repo, rec, cfg, [], set(), "origin/main")
            self.assertTrue(v.remove, v.reasons)

            def archive_then_change(v):
                saved = archive(v)
                during(wt)
                return saved
            out = {"lines": [], "problems": [], "removed": 0, "refused": 0}
            with mock.patch.object(m, "archive", archive_then_change):
                m.remove_one(v, cfg, set(), "origin/main", lambda **kv: None, out)
            return out

        def relock(wt):
            self.git("worktree", "unlock", str(wt))
            self.git("worktree", "lock", "--reason", "mine", str(wt))

        def replace(wt):
            """Same size, same mtime, other bytes: what 'cp -p' can leave."""
            old = (wt / "todo.notes").stat()
            (wt / "todo.notes").write_text("two\n")
            os.utime(wt / "todo.notes", ns=(old.st_atime_ns, old.st_mtime_ns))

        def enter(wt):
            proc = subprocess.Popen(["sleep", "30"], cwd=wt)
            self.addCleanup(proc.wait)
            self.addCleanup(proc.kill)
            time.sleep(0.3)

        self.assertEqual(attempt("replaced", replace)["removed"], 0)
        entered = attempt("entered", enter)
        self.assertEqual((entered["removed"], entered["problems"]), (0, []))
        self.assertIn("a process is working inside it", entered["lines"][0])
        self.assertEqual(attempt("quiet", lambda wt: None)["removed"], 1)
        self.assertEqual(attempt("written", lambda wt: (wt / "more.notes").write_text("two\n"))["removed"], 0)
        self.assertEqual(attempt("relocked", relock)["removed"], 0)
        self.assertIn("locked mine", self.git("worktree", "list", "--porcelain"))
        names = [p.name.split("-")[0] for p in (m.STATE / "archive" / "app").iterdir()]
        self.assertEqual(names, ["quiet"], "a kept worktree leaves no archive")

    def test_archive_failure_is_a_problem(self):
        (self.add("notes") / "todo.notes").write_text("remember this\n")
        (self.state / "worktree-sweep").mkdir(parents=True)
        (self.state / "worktree-sweep" / "archive").write_text("in the way\n")
        p = self.sweep()
        self.assertEqual((p.returncode, self.status["outcome"]), (1, "problems"), p.stdout)
        self.assertIn("notes", self.listed())
        self.assertEqual((self.status["kept"], self.status["removed"]), (1, 0))
        self.assertTrue((self.state / "worktree-sweep" / "attention").exists())

    def test_one_repo_unreachable_is_a_problem_not_a_deferral(self):
        (self.other_repo() / ".git" / "forge-down").touch()
        self.add("fine")
        p = self.sweep("--launchd")
        self.assertEqual(p.returncode, 1, p.stderr)
        self.assertEqual(self.status["outcome"], "problems")

    def test_missing_forge_cli_is_reported_not_a_crash(self):
        self.merged("kept")
        cfg_first, self.first = self.first, self.tmp / "no-such-1st"
        p = self.sweep(sync=True)
        self.first = cfg_first
        self.assertEqual(p.returncode, 1, p.stderr)
        self.assertIn("problem: 1st sync failed", p.stdout)
        self.assertNotIn("Traceback", p.stderr)
        self.assertIn("kept", self.listed())

    def test_sigterm_ends_the_run_cleanly(self):
        self.merged("halfway")
        (self.tmp / "pr-delay").touch()
        cfg = self.tmp / "config.toml"
        cfg.write_text(f'roots = ["{self.root}"]\nmode = "apply"\nidle_days = 0\nfirst = "{self.first}"\nsync = false\n')
        env = dict(os.environ, XDG_STATE_HOME=str(self.state))
        proc = subprocess.Popen([sys.executable, "-I", str(TOOL), "--config", str(cfg)],
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
        time.sleep(1.5)
        started = time.time()
        proc.terminate()
        out, err = proc.communicate(timeout=10)
        self.assertLess(time.time() - started, 4, "it must not wait for the slow call")
        self.assertEqual(proc.returncode, 143, err)
        self.assertEqual(self.status["outcome"], "stopped")
        self.assertIn("halfway", self.listed())

    def test_merged_is_removed_and_branch_kept(self):
        wt = self.add("merged", commits=1)
        self.git("merge", "-q", "--ff-only", "merged")
        self.publish()
        p = self.sweep()
        self.assertNotIn("merged", self.listed(), p.stdout + p.stderr)
        self.assertFalse(wt.exists())
        self.assertTrue(self.git("rev-parse", "--verify", "refs/heads/merged"))

    def test_squash_merged_is_removed(self):
        self.add("squashed", commits=2)
        self.git("merge", "-q", "--squash", "squashed")
        self.git("commit", "-q", "-m", "squash")
        self.publish()
        p = self.sweep()
        self.assertNotIn("squashed", self.listed(), p.stdout)

    def test_unmerged_work_is_kept(self):
        self.add("unmerged", commits=1)
        p = self.sweep()
        self.assertIn("unmerged", self.listed())
        self.assertIn("has work that is not in origin/main", p.stdout)

    def test_partly_squashed_work_is_kept(self):
        wt = self.add("partial", commits=2)
        self.git("cherry-pick", "partial~1")  # only the first commit lands
        self.publish()
        self.sweep()
        self.assertIn("partial", self.listed())

    def test_dirty_and_untracked_are_kept(self):
        d = self.add("dirty")
        (d / "a.txt").write_text("changed\n")
        u = self.add("untracked")
        (u / "new.txt").write_text("x\n")
        p = self.sweep()
        self.assertIn("dirty", self.listed())
        self.assertIn("untracked", self.listed())
        self.assertIn("uncommitted or untracked", p.stdout)

    def test_ignored_notes_are_archived_build_output_is_not(self):
        n = self.add("notes")
        (n / "todo.notes").write_text("remember this\n")
        b = self.add("build")
        (b / "target" / "debug").mkdir(parents=True)
        (b / "target" / "debug" / "bin").write_text("x" * 1000)
        p = self.sweep()
        self.assertNotIn("notes", self.listed(), p.stdout)
        self.assertNotIn("build", self.listed(), p.stdout)
        archives = list((self.state / "worktree-sweep" / "archive" / "app").glob("notes-*.tar.gz"))
        self.assertEqual(len(archives), 1)
        with tarfile.open(archives[0]) as t:
            self.assertEqual(t.getnames(), ["todo.notes"])
        self.assertEqual(archives[0].stat().st_mode & 0o777, 0o600)
        self.assertEqual(list((self.state / "worktree-sweep" / "archive" / "app").glob("build-*")), [])

    def test_discard_list_reaches_inside_ignored_directories(self):
        wt = self.add("nested")
        (wt / "local" / "node_modules" / "x").mkdir(parents=True)
        (wt / "local" / "node_modules" / "x" / "big").write_bytes(b"x" * (2 << 20))
        (wt / "local" / "keep.notes").write_text("keep\n")
        (wt / "local" / "link").symlink_to(self.tmp, target_is_directory=True)
        p = self.sweep(more="archive_max_mb = 1\n")
        self.assertNotIn("nested", self.listed(), p.stdout)
        (saved,) = self.archives("nested")
        with tarfile.open(saved) as t:
            self.assertEqual(sorted(t.getnames()), ["local/keep.notes", "local/link"])

    def test_config_edits_keep_the_rest_of_the_file(self):
        cfg = self.tmp / "edit.toml"

        def tool(*args):
            p = subprocess.run([sys.executable, "-I", str(TOOL), "--config", str(cfg), *args],
                               capture_output=True, text=True)
            return p.returncode, p.stdout.strip()

        for text in ("mode = 'apply'\n", '  mode = "apply"  # since May\n', '"mode"="apply"', "idle_days = 5\n",
                     'roots = [\n  "/a",  # one\n  "/b",\n]\nmode = "apply"\nidle_days = 5\n'):
            with self.subTest(text):
                cfg.write_text(text)
                before = tomllib.loads(text)
                self.assertEqual(tool("--set-mode", "report")[0], 0)
                self.assertEqual(tool("--show-mode"), (0, "report"))
                self.assertEqual(tomllib.loads(cfg.read_text()), before | {"mode": "report"})
                self.assertEqual("# since May" in cfg.read_text(), "# since May" in text)
                self.assertEqual(tool("--set-roots", str(self.root))[0], 0)
                self.assertEqual(tomllib.loads(cfg.read_text()), before | {"mode": "report", "roots": [str(self.root)]})
        cfg.write_text('x = """\nmode = "apply"\n"""\nmode = "apply"\n')
        self.assertNotEqual(tool("--set-mode", "report")[0], 0, "an edit it cannot make must fail")
        self.assertEqual(tool("--show-mode"), (0, "apply"))
        cfg.unlink()
        self.assertEqual(tool("--set-roots", str(self.root))[0], 0)
        self.assertEqual(tomllib.loads(cfg.read_text()), {"roots": [str(self.root)], "mode": "report"})

    def test_locks(self):
        user = self.add("userlock")
        self.git("worktree", "lock", "--reason", "keep me", str(user))
        dead = self.add("deadlock")
        self.git("worktree", "lock", "--reason",
                 "claude session deadlock (pid 999999 start Mon Jan  1 00:00:00 2024)", str(dead))
        # Claude Code writes the start time in UTC; ps prints local time
        fmt = "%a %b %d %H:%M:%S %Y"
        local = " ".join(subprocess.run(["ps", "-o", "lstart=", "-p", str(os.getpid())], capture_output=True,
                                        text=True, env=dict(os.environ, LC_ALL="C")).stdout.split())
        utc = time.strftime(fmt, time.gmtime(time.mktime(time.strptime(local, fmt))))
        for name, start in (("liveutc", utc), ("livelocal", local), ("liveodd", "yesterday-ish")):
            wt = self.add(name)
            self.git("worktree", "lock", "--reason",
                     f"claude session {name} (pid {os.getpid()} start {start})", str(wt))
        reused = self.add("reused")
        self.git("worktree", "lock", "--reason",
                 f"claude session reused (pid {os.getpid()} start Mon Jan  1 00:00:00 2024)", str(reused))
        p = self.sweep()
        names = self.listed()
        for kept in ("userlock", "liveutc", "livelocal", "liveodd"):
            self.assertIn(kept, names, p.stdout)
        self.assertNotIn("deadlock", names, p.stdout)
        self.assertNotIn("reused", names, p.stdout)

    def test_open_request_is_kept(self):
        self.add("inreview")
        self.requests.write_text(json.dumps({"version": 1, "requests": [{"number": 1, "source": "inreview"}]}))
        p = self.sweep()
        self.assertIn("inreview", self.listed())
        self.assertIn("open merge request", p.stdout)

    def test_forge_failure_keeps_everything_and_is_a_problem(self):
        self.add("clean")
        self.requests.write_text("not json")
        p = self.sweep()
        self.assertIn("clean", self.listed())
        self.assertIn("cannot list the forge's open requests", p.stdout)
        self.assertIn("problem: cannot list open requests", p.stdout)
        self.assertEqual(p.returncode, 1)

    def test_process_inside_is_kept(self):
        wt = self.add("busy")
        proc = subprocess.Popen(["sleep", "30"], cwd=wt)
        self.addCleanup(proc.wait)
        self.addCleanup(proc.kill)
        time.sleep(0.3)
        p = self.sweep()
        self.assertIn("busy", self.listed())
        self.assertIn("a process is working inside it", p.stdout)

    def test_specs_marker_and_merge_in_progress_are_kept(self):
        s = self.add("specs")
        (s / ".specs").mkdir()
        (s / ".specs" / "plan.md").write_text("plan\n")
        m = self.add("merging")
        gitdir = Path(self.git("rev-parse", "--absolute-git-dir", cwd=m))
        (gitdir / "MERGE_HEAD").write_text(self.git("rev-parse", "HEAD") + "\n")
        p = self.sweep()
        self.assertIn("specs", self.listed())
        self.assertIn("merging", self.listed())
        self.assertIn(".specs present", p.stdout)
        self.assertIn("git operation in progress", p.stdout)

    def test_unfinished_cherry_pick_sequence_is_kept(self):
        wt = self.add("picking")
        self.git("switch", "-q", "-c", "source")
        for text in ("source 1\n", "source 2\n"):
            (self.repo / "a.txt").write_text(text)
            self.git("commit", "-q", "-am", text.strip())
        self.git("switch", "-q", "main")
        (wt / "a.txt").write_text("other\n")
        self.git("commit", "-q", "-am", "other", cwd=wt)
        sh("git", "-C", str(wt), "cherry-pick", "source~2..source", check=False)
        (wt / "a.txt").write_text("resolved\n")
        self.git("commit", "-q", "-am", "resolved", cwd=wt)  # clears CHERRY_PICK_HEAD, leaves sequencer/
        self.git("merge", "-q", "--ff-only", "picking")
        self.publish()
        p = self.sweep()
        self.assertIn("picking", self.listed(), p.stdout)
        self.assertIn("git operation in progress: sequencer", p.stdout)

    def test_recent_activity_is_kept(self):
        self.add("fresh")
        p = self.sweep(idle_days=3)
        self.assertIn("fresh", self.listed())
        self.assertIn("active", p.stdout)

    def test_report_mode_removes_nothing(self):
        self.add("clean")
        p = self.sweep(mode="report")
        self.assertIn("clean", self.listed())
        self.assertIn("remove  ", p.stdout)

    def test_missing_directory_is_pruned(self):
        wt = self.add("vanished")
        shutil.rmtree(wt)
        p = self.sweep()
        self.assertNotIn("vanished", self.listed(), p.stdout)

    def test_cap_limits_removals(self):
        for i in range(3):
            self.add(f"c{i}")
        p = self.sweep(more="max_removals = 1\n")
        self.assertEqual(sum(1 for n in self.listed() if n.startswith("c")), 2, p.stdout)
        self.assertIn("over this run's cap of 1", p.stdout)


if __name__ == "__main__":
    unittest.main()
