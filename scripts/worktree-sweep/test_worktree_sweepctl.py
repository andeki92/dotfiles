"""Tests for worktree-sweepctl with a scratch HOME and a stand-in launchctl.

Run: python3 -I -m unittest discover -s scripts/worktree-sweep -v
The real launchd is never asked: its label is global, so a test that reached
it would unload this machine's own job.
"""
import os
import plistlib
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

CTL = Path(__file__).with_name("worktree-sweepctl")
SHELL_CHECK = CTL.parents[2] / "config" / "zsh" / ".config" / "zsh" / "lazy" / "71-worktree-sweep.zsh"

# "loaded" stands for the job being loaded; each line in "fail" makes one
# bootstrap fail. A kickstart moves "kick" to "states", and each print then
# shows its next line as the job's state until none is left.
LAUNCHCTL = """#!/bin/sh
cd "$FAKE_LAUNCHD" || exit 1
case "$1" in
  print)
    [ -e loaded ] || exit 1
    state="not running"
    if [ -s states ]; then state=$(head -1 states); sed 1d states >rest; mv rest states; fi
    printf '\\tstate = %s\\n\\t\\tstate = active\\n' "$state" ;;
  kickstart) if [ -e kick ]; then mv kick states; fi ;;
  bootout) rm -f loaded ;;
  bootstrap)
    if [ -s fail ]; then sed 1d fail >rest; mv rest fail; echo "Bootstrap failed: 5" >&2; exit 5; fi
    touch loaded ;;
esac
"""


@unittest.skipUnless(sys.platform == "darwin", "launchd and plutil are macOS only")
class Ctl(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="wtsctl-")).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.home = self.tmp / "home"
        self.launchd = self.tmp / "launchd"
        self.root = self.tmp / "projects"
        for d in (self.home, self.launchd, self.root, self.tmp / "bin"):
            d.mkdir()
        fake = self.tmp / "bin" / "launchctl"
        fake.write_text(LAUNCHCTL)
        fake.chmod(0o755)
        self.plist = self.home / "Library" / "LaunchAgents" / "local.worktree-sweep.plist"
        self.libexec = self.home / ".local" / "libexec" / "worktree-sweep"
        self.config = self.home / ".config" / "worktree-sweep" / "config.toml"

    def ctl(self, *args, **env):
        base = {k: v for k, v in os.environ.items() if not k.startswith(("XDG_", "WORKTREE_SWEEP_"))}
        base |= {"HOME": str(self.home), "FAKE_LAUNCHD": str(self.launchd),
                 "PATH": f"{self.tmp / 'bin'}:{os.environ['PATH']}"}
        p = subprocess.run([str(CTL), *args], capture_output=True, text=True, env=base | env)
        return p.returncode, p.stdout + p.stderr

    def install(self, *args, **env):
        code, out = self.ctl("install", *args, **env)
        self.assertEqual(code, 0, out)
        return out

    def job_files(self):
        return {p.name: p.read_bytes() for p in (self.plist, *self.libexec.iterdir())}

    def fail_bootstraps(self, n):
        (self.launchd / "fail").write_text("x\n" * n)

    def test_job_and_controller_share_custom_folders(self):
        custom = {"XDG_CONFIG_HOME": str(self.tmp / "conf & co"), "XDG_STATE_HOME": str(self.tmp / "state")}
        self.install("--root", str(self.root), **custom)
        env = plistlib.loads(self.plist.read_bytes())["EnvironmentVariables"]
        self.assertEqual({k: env[k] for k in custom}, custom)
        # a shell without those variables still reaches the job's config
        self.assertEqual(self.ctl("mode", "apply")[0], 0)
        config = tomllib.loads((self.tmp / "conf & co" / "worktree-sweep" / "config.toml").read_text())
        self.assertEqual(config["mode"], "apply")
        self.assertFalse(self.config.exists())
        self.assertIn("job unchanged", self.install())

    def test_mode_report_handles_other_toml_forms(self):
        self.install("--root", str(self.root))
        for line in ("mode = 'apply'", '  mode = "apply"'):
            with self.subTest(line):
                self.config.write_text(f'roots = ["{self.root}"]\n{line}\n')
                self.assertIn("mode: apply", self.ctl("status")[1])
                code, out = self.ctl("mode", "report")
                self.assertEqual(code, 0, out)
                self.assertEqual(tomllib.loads(self.config.read_text())["mode"], "report")

    def test_new_roots_keep_other_keys_and_go_back_to_report(self):
        self.install("--root", str(self.root))
        self.config.write_text('roots = ["/x"]\nmode = "apply"\nidle_days = 9\nmax_removals = 2\n')
        self.assertIn("mode is report again", self.install("--root", str(self.root)))
        self.assertEqual(tomllib.loads(self.config.read_text()),
                         {"roots": [str(self.root)], "mode": "report", "idle_days": 9, "max_removals": 2})

    def test_failed_load_puts_code_and_plist_back(self):
        self.install("--root", str(self.root))
        for name in ("worktree_sweep.py", "worktree-sweep"):
            (self.libexec / name).write_text("previous\n")
        before = self.job_files()
        self.fail_bootstraps(1)
        code, out = self.ctl("install", WORKTREE_SWEEP_TIMES="10:10")
        self.assertEqual(code, 1, out)
        self.assertIn("the previous job and its code are back", out)
        self.assertEqual(self.job_files(), before)
        self.assertTrue((self.launchd / "loaded").exists())

        self.fail_bootstraps(2)
        code, out = self.ctl("install", WORKTREE_SWEEP_TIMES="10:10")
        self.assertEqual(code, 1, out)
        self.assertIn("NOT loaded", out)
        self.assertNotIn("the previous job and its code are back", out)
        self.assertEqual(self.job_files(), before)
        self.assertEqual(list((self.home / ".local/state/worktree-sweep").glob("install.*")), [])

    def test_shell_check_reads_the_jobs_state_folder(self):
        state = self.tmp / "a <&lt;> b"
        self.install("--root", str(self.root), XDG_STATE_HOME=str(state))

        def check():
            env = {k: v for k, v in os.environ.items() if k != "XDG_STATE_HOME"} | {"HOME": str(self.home)}
            p = subprocess.run(["zsh", "-f", "-c", 'zsh-defer() { shift 2; "$@"; }; source "$1"', "zsh", str(SHELL_CHECK)],
                               capture_output=True, text=True, env=env)
            return p.stdout + p.stderr

        self.assertIn("has not completed a run", check())
        (state / "worktree-sweep" / "completed.stamp").touch()
        self.assertEqual(check(), "")
        (state / "worktree-sweep" / "attention").touch()
        self.assertIn("needs a look", check())

    def test_run_waits_while_launchd_starts_the_job(self):
        self.install("--root", str(self.root))
        (self.launchd / "kick").write_text("spawn scheduled\nxpcproxy\nrunning\nrunning\nrunning\n")
        code, out = self.ctl("run")
        self.assertEqual(code, 0, out)
        self.assertIn("state = not running", out)
        self.assertNotIn("xpcproxy", out)

    def test_failed_first_install_leaves_nothing(self):
        self.fail_bootstraps(1)
        code, out = self.ctl("install", "--root", str(self.root))
        self.assertEqual(code, 1, out)
        self.assertIn("nothing is installed", out)
        self.assertFalse(self.plist.exists())
        self.assertEqual(list(self.libexec.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
