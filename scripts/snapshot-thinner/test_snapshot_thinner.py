"""End-to-end tests for snapshot_thinner.py against stand-ins for macOS's tools.

Run: python3 -I -m unittest discover -s scripts/snapshot-thinner -v
The tool's PATH holds only the stand-ins, so no test can reach the real
tmutil or umount, and the snapshots of this machine are never touched.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from datetime import datetime, timedelta
from pathlib import Path

TOOL = Path(__file__).with_name("snapshot_thinner.py")
GIB = 1024 * 1024  # in KiB, as df counts

# One program under five names. world.json is the Mac: free space, the local
# snapshots and what each holds, which are mounted, and whether a backup runs.
# Every call is written down in "calls".
FAKE = r'''
import json, os, sys
path = os.environ["FAKE_WORLD"]
world = json.load(open(path))
tool, args = os.path.basename(sys.argv[0]), sys.argv[1:]
world["calls"].append([tool, *args])
code = 0

def name(date):
    return f"com.apple.TimeMachine.{date}.local"

def drop(date):
    world["snapshots"].remove(date)
    world["free_kib"] += world["holds_kib"].get(date, 0)

if tool == "df":
    print("Filesystem   1024-blocks       Used Available Capacity iused      ifree %iused  Mounted on")
    print(f"/dev/disk3s5  1948404040 1000000000 {world['free_kib']}    93% 1 1    1%   {args[-1]}")
elif tool == "mount":
    print("/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)")
    for date, where in world["mounted"].items():
        print(f"{name(date)}@/dev/disk3s5 on {where} (apfs, local, read-only, journaled, nobrowse)")
elif tool == "umount":
    date = next((d for d, where in world["mounted"].items() if where == args[-1]), None)
    if date is None or not world["unmount_ok"]:
        print(f"umount({args[-1]}): Operation not permitted -- try 'diskutil unmount'", file=sys.stderr)
        code = 1
    else:
        del world["mounted"][date]
elif tool == "tmutil" and args[0] == "listlocalsnapshotdates":
    print("Snapshot dates for volume group containing disk /:")
    print("\n".join(sorted(world["snapshots"])))
elif tool == "tmutil" and args[0] == "status":
    print('Backup session status:\n{\n    ClientID = "com.apple.backupd";\n    Running = %d;\n}' % world["backup_running"])
elif tool == "tmutil" and args[0] == "thinlocalsnapshots":
    print("Thinned local snapshots:")
    for date in sorted(world["snapshots"]):
        if date not in world["mounted"] and date not in world["thin_skips"]:
            drop(date)
            print(name(date))
elif tool == "tmutil" and args[0] == "deletelocalsnapshots":
    if args[1] in world["mounted"] or args[1] in world["delete_fails"]:
        print(f"Failed to delete local snapshot '{args[1]}'")
        code = world["delete_exit"]
    elif args[1] in world["snapshots"]:
        drop(args[1])
        print(f"Deleted local snapshot '{args[1]}'")
json.dump(world, open(path, "w"))
sys.exit(code)
'''


def made(hours_ago):
    """The date in a snapshot's name, for one made that long ago."""
    return (datetime.now() - timedelta(hours=hours_ago)).strftime("%Y-%m-%d-%H%M%S")


class Thinner(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="snapthin-")).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        for tool in ("df", "mount", "umount", "tmutil", "osascript"):
            fake = self.bin / tool
            fake.write_text(f"#!{sys.executable} -I\n{FAKE}")
            fake.chmod(0o755)
        self.state = self.tmp / "state" / "snapshot-thinner"
        self.world = self.tmp / "world.json"
        self.set(free_kib=400 * GIB, snapshots=[], holds_kib={}, mounted={}, unmount_ok=True, thin_skips=[],
                 delete_fails=[], delete_exit=1, backup_running=0, calls=[])

    def set(self, **changes):
        world = json.loads(self.world.read_text()) if self.world.exists() else {}
        self.world.write_text(json.dumps(world | changes))

    def get(self, key):
        return json.loads(self.world.read_text())[key]

    def calls(self, *start):
        return [c for c in self.get("calls") if tuple(c[:len(start)]) == start]

    def run_tool(self, *args, code=0, **env):
        p = subprocess.run([sys.executable, "-I", str(TOOL), *args], capture_output=True, text=True,
                           env={"PATH": str(self.bin), "HOME": str(self.tmp), "XDG_STATE_HOME": str(self.tmp / "state"),
                                "FAKE_WORLD": str(self.world)} | env)
        self.assertEqual(p.returncode, code, p.stdout + p.stderr)
        return p.stdout + p.stderr

    def log(self):
        path = self.state / "log"
        return path.read_text() if path.exists() else ""

    def attention(self):
        path = self.state / "attention"
        return path.read_text() if path.exists() else None

    def status(self):
        return json.loads((self.state / "status.json").read_text())

    def test_a_run_with_room_changes_nothing(self):
        self.set(snapshots=[made(1), made(2)])
        self.assertEqual(self.run_tool("--notify"), "")
        self.assertEqual(self.calls("tmutil", "thinlocalsnapshots"), [])
        self.assertEqual(self.calls("tmutil", "deletelocalsnapshots"), [])
        self.assertEqual(self.log(), "")
        self.assertIsNone(self.attention())
        self.assertEqual(self.status()["free_gib"], 400)

    def test_under_the_floor_it_asks_for_the_target(self):
        a, b = made(3), made(1)
        self.set(free_kib=120 * GIB, snapshots=[a, b], holds_kib={a: 30 * GIB, b: 20 * GIB})
        self.run_tool()
        self.assertEqual(self.calls("tmutil", "thinlocalsnapshots"),
                         [["tmutil", "thinlocalsnapshots", "/", str((300 - 120) * GIB * 1024), "4"]])
        self.assertEqual(self.get("snapshots"), [])
        self.assertIn("free 120GiB < 150GiB, 2 snapshots; asked to purge 180GiB; tmutil exit 0; thinned 2; free now 170GiB",
                      self.log())
        self.assertIsNone(self.attention())

    def test_the_floor_and_the_target_can_be_set(self):
        self.set(free_kib=120 * GIB, snapshots=[made(1)])
        self.run_tool(SNAPSHOT_THINNER_FLOOR_GIB="100")
        self.assertEqual(self.calls("tmutil", "thinlocalsnapshots"), [])
        self.run_tool(SNAPSHOT_THINNER_FLOOR_GIB="130", SNAPSHOT_THINNER_TARGET_GIB="200")
        self.assertEqual(self.calls("tmutil", "thinlocalsnapshots")[0][3], str((200 - 120) * GIB * 1024))
        self.assertIn("must be above the floor", self.run_tool(SNAPSHOT_THINNER_TARGET_GIB="150", code=1))
        self.assertIn("whole number", self.run_tool(SNAPSHOT_THINNER_FLOOR_GIB="lots", code=1))

    def test_a_snapshot_left_mounted_is_unmounted_and_deleted(self):
        old, place = made(24 * 40), "/Volumes/snaps/Anders’s MacBook Pro/old/Data"
        self.set(snapshots=[old, made(1)], mounted={old: place}, holds_kib={old: 600 * GIB})
        self.run_tool()
        self.assertEqual(self.calls("umount"), [["umount", place]])
        self.assertEqual(self.calls("tmutil", "deletelocalsnapshots"), [["tmutil", "deletelocalsnapshots", old]])
        self.assertEqual(len(self.get("snapshots")), 1)
        self.assertIn(f"removed com.apple.TimeMachine.{old}.local, 40 days old, which a backup had left mounted", self.log())
        self.assertIsNone(self.attention())

    def test_what_it_cannot_unmount_is_reported_once_with_the_commands(self):
        old, place = made(24 * 40), "/Volumes/snaps/Anders’s MacBook Pro/old/Data"
        self.set(snapshots=[old], mounted={old: place}, unmount_ok=False)
        self.run_tool("--notify")
        text = self.attention()
        self.assertIn(f"com.apple.TimeMachine.{old}.local is 40 days old and could not be removed "
                      f"(umount({place}): Operation not permitted -- try 'diskutil unmount'; tmutil deletelocalsnapshots: ", text)
        self.assertIn(f"    sudo umount -f '{place}'\n    tmutil deletelocalsnapshots {old}\n", text)
        self.assertEqual(self.status()["attention"], [old])
        self.assertEqual(len(self.calls("osascript")), 1)
        self.assertEqual(self.log().count("needs a look"), 1)
        # the next runs try again, and say nothing new
        self.run_tool("--notify")
        self.assertEqual(len(self.calls("umount")), 2)
        self.assertEqual(len(self.calls("osascript")), 1)
        self.assertEqual(self.log().count("needs a look"), 1)
        # once an administrator has removed it, the report goes
        self.set(snapshots=[], mounted={})
        self.run_tool("--notify")
        self.assertIsNone(self.attention())
        self.assertEqual(self.status()["attention"], [])

    def test_a_snapshot_tmutil_says_it_deleted_but_still_lists_is_reported(self):
        old = made(72)
        self.set(free_kib=100 * GIB, snapshots=[old], thin_skips=[old], delete_fails=[old], delete_exit=0)
        self.run_tool()
        self.assertIn("could not be removed (tmutil deletelocalsnapshots: it is still listed)", self.attention())
        self.assertIn(f"    sudo tmutil deletelocalsnapshots {old}\n", self.attention())

    def test_a_running_backup_keeps_its_mounted_snapshot(self):
        old = made(72)
        self.set(free_kib=100 * GIB, snapshots=[old], mounted={old: "/Volumes/snaps/old/Data"}, backup_running=1)
        self.run_tool()
        self.assertEqual(self.calls("umount"), [])
        self.assertEqual(self.calls("tmutil", "deletelocalsnapshots"), [])
        self.assertIsNone(self.attention())
        # however long space stays low, nothing else is blamed while that snapshot waits
        (self.state / "status.json").write_text(json.dumps(self.status() | {"low_since": time.time() - 31 * 60}))
        self.run_tool("--notify")
        self.assertIsNone(self.attention())
        self.assertEqual(self.calls("osascript"), [])

    def test_what_was_reported_stands_while_a_backup_runs(self):
        old, place = made(24 * 40), "/Volumes/snaps/old/Data"
        self.set(free_kib=100 * GIB, snapshots=[old], thin_skips=[old], mounted={old: place}, unmount_ok=False)
        self.run_tool("--notify")
        text = self.attention()
        self.assertIn("could not be removed", text)
        (self.state / "status.json").write_text(json.dumps(self.status() | {"low_since": time.time() - 31 * 60}))
        self.set(backup_running=1)
        self.run_tool("--notify")
        self.assertEqual(self.attention(), text)
        self.assertEqual(self.status()["attention"], [old])
        self.assertEqual((len(self.calls("umount")), len(self.calls("osascript"))), (1, 1))
        # when the backup is over it tries again, and still says nothing new
        self.set(backup_running=0)
        self.run_tool("--notify")
        self.assertEqual((len(self.calls("umount")), len(self.calls("osascript"))), (2, 1))

    def test_an_old_snapshot_that_is_not_mounted_is_time_machines_while_there_is_room(self):
        old = made(72)
        self.set(snapshots=[old])
        self.run_tool()
        self.assertEqual(self.get("snapshots"), [old])
        self.assertEqual(self.calls("tmutil", "deletelocalsnapshots"), [])

    def test_under_the_floor_an_old_snapshot_thinning_passed_over_goes_by_name(self):
        old = made(72)
        self.set(free_kib=100 * GIB, snapshots=[old], thin_skips=[old], holds_kib={old: 90 * GIB})
        self.run_tool()
        self.assertEqual(self.get("snapshots"), [])
        self.assertIn(f"removed com.apple.TimeMachine.{old}.local, 3 days old", self.log())
        self.assertIsNone(self.attention())

    def test_a_snapshot_younger_than_the_limit_is_never_deleted_by_name(self):
        young = made(40)
        self.set(free_kib=100 * GIB, snapshots=[young], mounted={young: "/Volumes/snaps/young/Data"})
        self.run_tool()
        self.assertEqual(self.calls("umount"), [])
        self.run_tool(SNAPSHOT_THINNER_MAX_AGE_HOURS="24")
        self.assertEqual(self.calls("umount"), [["umount", "/Volumes/snaps/young/Data"]])

    def test_space_that_stays_low_with_nothing_to_thin_is_reported_after_half_an_hour(self):
        self.set(free_kib=100 * GIB)
        self.run_tool("--notify")
        self.assertIsNone(self.attention())
        status = self.status()
        self.assertAlmostEqual(status["low_since"], time.time(), delta=60)
        (self.state / "status.json").write_text(json.dumps(status | {"low_since": time.time() - 31 * 60}))
        self.run_tool("--notify")
        self.assertIn("Free space is 100 GiB, under the floor of 150 GiB, and no local snapshot is left to thin.\n"
                      "Something other than snapshots is filling the disk.", self.attention())
        self.assertEqual(len(self.calls("osascript")), 1)
        self.set(free_kib=200 * GIB)
        self.run_tool("--notify")
        self.assertIsNone(self.attention())
        self.assertNotIn("low_since", self.status())

    def test_check_says_what_a_run_would_do_and_does_none_of_it(self):
        old = made(24 * 40)
        self.set(free_kib=100 * GIB, snapshots=[old, made(1)], mounted={old: "/Volumes/snaps/old/Data"})
        out = self.run_tool("--check")
        self.assertIn("free: 100 GiB (floor 150, target 300); 2 local snapshot(s)", out)
        self.assertIn("would ask tmutil to thin 200 GiB", out)
        self.assertIn("40 days old, mounted at /Volumes/snaps/old/Data; would unmount it and delete it by name", out)
        self.assertEqual({c[1] for c in self.calls("tmutil")}, {"listlocalsnapshotdates", "status"})
        self.assertEqual(self.calls("umount"), [])
        self.assertFalse(self.state.exists())

    def test_a_run_that_cannot_ask_tmutil_fails_and_says_so(self):
        (self.bin / "tmutil").unlink()
        self.assertIn("could not read the local snapshots", self.run_tool(code=1))
        self.assertIn("could not read the local snapshots", self.log())

    def test_a_second_run_leaves_while_the_first_holds_the_lock(self):
        import fcntl
        self.state.mkdir(parents=True)
        self.set(free_kib=100 * GIB, snapshots=[made(1)])
        with open(self.state / "run.lock", "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.run_tool()
        self.assertEqual(self.get("calls"), [])


if __name__ == "__main__":
    unittest.main()
