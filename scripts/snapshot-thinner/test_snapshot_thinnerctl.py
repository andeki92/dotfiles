"""Tests for snapshot-thinnerctl with a scratch HOME and a stand-in launchctl.

Run: python3 -I -m unittest discover -s scripts/snapshot-thinner -v
The real launchd is never asked: its labels are global, so a test that
reached it would unload this machine's own job.
"""
import json
import os
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

CTL = Path(__file__).with_name("snapshot-thinnerctl")
SHELL_CHECK = CTL.parents[2] / "config" / "zsh" / ".config" / "zsh" / "lazy" / "72-snapshot-thinner.zsh"
LABEL, OLD_LABEL = "local.snapshot-thinner", "no.bacheklever.snapshot-thinner"

# "loaded.LABEL" stands for a job being loaded; each line in "fail" makes one
# bootstrap fail. Every call is written to "calls".
LAUNCHCTL = """#!/bin/sh
cd "$FAKE_LAUNCHD" || exit 1
echo "$*" >>calls
label() { basename "$1" .plist; }
case "$1" in
  print)
    [ -e "loaded.$(label "$2")" ] || exit 1
    printf '\\tstate = not running\\n\\truns = 3\\n\\tlast exit code = 0\\n' ;;
  bootout) rm -f "loaded.$(label "$2")" ;;
  bootstrap)
    if [ -s fail ]; then sed 1d fail >rest; mv rest fail; echo "Bootstrap failed: 5" >&2; exit 5; fi
    touch "loaded.$(label "$3")" ;;
esac
"""


@unittest.skipUnless(sys.platform == "darwin", "launchd and plutil are macOS only")
class Ctl(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="snapctl-")).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.home = self.tmp / "home"
        self.launchd = self.tmp / "launchd"
        for d in (self.home, self.launchd, self.tmp / "bin"):
            d.mkdir()
        fake = self.tmp / "bin" / "launchctl"
        fake.write_text(LAUNCHCTL)
        fake.chmod(0o755)
        self.agents = self.home / "Library" / "LaunchAgents"
        self.plist = self.agents / f"{LABEL}.plist"
        self.libexec = self.home / ".local" / "libexec" / "snapshot-thinner"
        self.state = self.home / ".local" / "state" / "snapshot-thinner"

    def ctl(self, *args, **env):
        base = {k: v for k, v in os.environ.items() if not k.startswith(("XDG_", "SNAPSHOT_THINNER_"))}
        base |= {"HOME": str(self.home), "FAKE_LAUNCHD": str(self.launchd),
                 "PATH": f"{self.tmp / 'bin'}:{os.environ['PATH']}"}
        p = subprocess.run([str(CTL), *args], capture_output=True, text=True, env=base | env)
        return p.returncode, p.stdout + p.stderr

    def install(self, *args, **env):
        code, out = self.ctl("install", *args, **env)
        self.assertEqual(code, 0, out)
        return out

    def job(self):
        return plistlib.loads(self.plist.read_bytes())

    def loaded(self, label=LABEL):
        return (self.launchd / f"loaded.{label}").exists()

    def test_install_loads_a_job_that_runs_its_own_copy_every_ten_minutes(self):
        out = self.install()
        self.assertIn(f"loaded: {LABEL}, every ten minutes", out)
        self.assertIn("floor 150 GiB, target 300 GiB, snapshots left mounted go after 48 hours", out)
        job = self.job()
        self.assertEqual(job["ProgramArguments"], [str(self.libexec / "snapshot-thinner"), "--notify"])
        self.assertEqual((job["StartInterval"], job["RunAtLoad"]), (600, True))
        # As a background job it got no turn on a busy Mac, which is when the disk fills.
        self.assertNotIn("ProcessType", job)
        self.assertEqual(job["EnvironmentVariables"], {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LANG": "en_US.UTF-8",
                                                       "XDG_STATE_HOME": str(self.home / ".local" / "state")})
        self.assertEqual((self.libexec / "snapshot_thinner.py").read_bytes(), CTL.with_name("snapshot_thinner.py").read_bytes())
        launcher = (self.libexec / "snapshot-thinner").read_text()
        self.assertIn(f"-I {self.libexec / 'snapshot_thinner.py'}", launcher)
        self.assertTrue(self.loaded())
        self.assertIn("job unchanged", self.install())

    def test_settings_stay_until_they_are_given_again(self):
        self.install("--floor", "100", "--max-age", "24")
        env = self.job()["EnvironmentVariables"]
        self.assertEqual((env["SNAPSHOT_THINNER_FLOOR_GIB"], env["SNAPSHOT_THINNER_MAX_AGE_HOURS"]), ("100", "24"))
        self.assertNotIn("SNAPSHOT_THINNER_TARGET_GIB", env)
        self.assertIn("job unchanged", self.install())
        self.assertIn("floor 100 GiB, target 250 GiB, snapshots left mounted go after 24 hours", self.install("--target", "250"))
        self.assertEqual(self.job()["EnvironmentVariables"]["SNAPSHOT_THINNER_FLOOR_GIB"], "100")
        for args, why in ((("--floor", "0"), "whole number"), (("--target", "80"), "must be above the floor"),
                          (("--floor",), "needs a value"), (("--ceiling", "9"), "unknown argument")):
            with self.subTest(args):
                code, out = self.ctl("install", *args)
                self.assertEqual(code, 1, out)
                self.assertIn(why, out)
        self.assertEqual(self.job()["EnvironmentVariables"]["SNAPSHOT_THINNER_TARGET_GIB"], "250")

    def test_the_job_and_the_controller_share_a_custom_state_folder(self):
        custom = str(self.tmp / "state & co")
        self.install(XDG_STATE_HOME=custom)
        self.assertEqual(self.job()["EnvironmentVariables"]["XDG_STATE_HOME"], custom)
        state = Path(custom) / "snapshot-thinner"
        (state / "attention").write_text("one snapshot is stuck\n")
        # a shell without the variable still reads the job's state
        self.assertIn("  one snapshot is stuck", self.ctl("status")[1])
        self.assertIn("job unchanged", self.install())

    def test_install_retires_the_stopgap_once_the_new_job_is_loaded(self):
        old_plist, old_script = self.agents / f"{OLD_LABEL}.plist", self.home / ".local" / "bin" / "snapshot-thinner"
        for path in (old_plist, old_script):
            path.parent.mkdir(parents=True, exist_ok=True)
        old_plist.write_text("<plist/>\n")
        old_script.write_text('#!/bin/sh\ntmutil thinlocalsnapshots / "$purge_bytes" 4\n')
        (self.launchd / f"loaded.{OLD_LABEL}").touch()
        self.assertIn("is still installed", self.ctl("status")[1])
        # while the new job cannot load, the stopgap stays
        (self.launchd / "fail").write_text("x\n")
        self.assertEqual(self.ctl("install")[0], 1)
        self.assertTrue(old_plist.exists() and old_script.exists() and self.loaded(OLD_LABEL))
        out = self.install()
        self.assertIn(f"retired the stopgap {OLD_LABEL}", out)
        self.assertFalse(old_plist.exists() or old_script.exists() or self.loaded(OLD_LABEL))
        self.assertTrue(self.loaded())
        calls = (self.launchd / "calls").read_text().splitlines()
        self.assertLess(max(i for i, c in enumerate(calls) if c.startswith("bootstrap ")),
                        next(i for i, c in enumerate(calls) if c.endswith(OLD_LABEL) and c.startswith("bootout")))

    def test_another_program_of_the_stopgaps_name_stays(self):
        old_plist, other = self.agents / f"{OLD_LABEL}.plist", self.home / ".local" / "bin" / "snapshot-thinner"
        for path in (old_plist, other):
            path.parent.mkdir(parents=True, exist_ok=True)
        old_plist.write_text("<plist/>\n")
        other.write_text("#!/bin/sh\necho something else\n")
        self.install()
        self.assertFalse(old_plist.exists())
        self.assertTrue(other.exists())

    def test_a_failed_load_puts_the_code_and_the_plist_back(self):
        self.install()
        for name in ("snapshot_thinner.py", "snapshot-thinner"):
            (self.libexec / name).write_text("previous\n")
        before = {p.name: p.read_bytes() for p in (self.plist, *self.libexec.iterdir())}
        (self.launchd / "fail").write_text("x\n")
        code, out = self.ctl("install", "--floor", "90")
        self.assertEqual(code, 1, out)
        self.assertIn("the previous job and its code are back", out)
        self.assertEqual({p.name: p.read_bytes() for p in (self.plist, *self.libexec.iterdir())}, before)
        self.assertTrue(self.loaded())

    def test_a_failed_first_install_leaves_nothing(self):
        (self.launchd / "fail").write_text("x\n")
        code, out = self.ctl("install")
        self.assertEqual(code, 1, out)
        self.assertIn("nothing is installed", out)
        self.assertFalse(self.plist.exists())
        self.assertEqual(list(self.libexec.iterdir()), [])

    def test_uninstall_removes_the_job_and_keeps_its_state(self):
        self.install()
        (self.state / "log").write_text("history\n")
        code, out = self.ctl("uninstall")
        self.assertEqual(code, 0, out)
        self.assertFalse(self.plist.exists() or self.libexec.exists() or self.loaded())
        self.assertEqual((self.state / "log").read_text(), "history\n")
        self.assertIn("is not loaded", self.ctl("status")[1])

    def test_status_shows_the_last_run_and_what_needs_a_look(self):
        self.install()
        self.assertNotIn("last run", self.ctl("status")[1])
        (self.state / "status.json").write_text(json.dumps(
            {"version": 1, "code": "abc", "run_at": time.time(), "free_gib": 107, "floor_gib": 150, "target_gib": 300,
             "attention": ["2026-11-23-115752"]}))
        (self.state / "attention").write_text("a snapshot is 40 days old\n    sudo umount -f /x\n")
        out = self.ctl("status")[1]
        self.assertIn("state = not running", out)
        self.assertRegex(out, r"last run: \d{4}-\d\d-\d\d \d\d:\d\d, 107 GiB free \(floor 150, target 300; code abc\)")
        self.assertIn("needs a look:\n  a snapshot is 40 days old\n      sudo umount -f /x\n", out)

    def test_run_starts_the_job_through_launchd(self):
        self.assertIn("is not loaded", self.ctl("run")[1])
        self.install()
        code, out = self.ctl("run")
        self.assertEqual(code, 0, out)
        self.assertIn(f"kickstart gui/{os.getuid()}/{LABEL}", (self.launchd / "calls").read_text())

    def test_a_new_shell_says_when_the_job_is_quiet_or_needs_a_look(self):
        def check():
            env = {k: v for k, v in os.environ.items() if k != "XDG_STATE_HOME"} | {"HOME": str(self.home)}
            p = subprocess.run(["zsh", "-f", "-c", 'zsh-defer() { shift 2; "$@"; }; source "$1"', "zsh", str(SHELL_CHECK)],
                               capture_output=True, text=True, env=env)
            return p.stdout + p.stderr

        self.assertEqual(check(), "")  # not installed
        self.install(XDG_STATE_HOME=str(self.tmp / "state & co"))
        state = self.tmp / "state & co" / "snapshot-thinner"
        self.assertIn("has not run in a day", check())
        (state / "status.json").write_text("{}\n")
        self.assertEqual(check(), "")
        (state / "attention").write_text("a snapshot is 40 days old\n    sudo umount -f '/Volumes/a b'\n")
        self.assertIn("needs a look:\na snapshot is 40 days old\n    sudo umount -f '/Volumes/a b'\n", check())
        old = time.time() - 25 * 3600
        os.utime(state / "status.json", (old, old))
        self.assertIn("has not run in a day", check())


if __name__ == "__main__":
    unittest.main()
