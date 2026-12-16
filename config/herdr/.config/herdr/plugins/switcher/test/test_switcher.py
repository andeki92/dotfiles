import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("switcher", ROOT / "switcher.py")
switcher = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = switcher
spec.loader.exec_module(switcher)
Item = switcher.Item


class SwitcherTests(unittest.TestCase):
    def test_load_groups_attention_and_sorts_workspaces(self):
        workspaces = [
            {"workspace_id": "w1", "label": "Zoo", "cwd": "/repo/zoo"},
            {"workspace_id": "w2", "label": "alpha"},
        ]
        agents = [
            {"pane_id": f"w1:p{n}", "workspace_id": "w1", "agent": name,
             "agent_status": status, "terminal_title_stripped": "task"}
            for n, (name, status) in enumerate([
                ("zebra", "working"), ("ready", "idle"), ("finished", "done"),
                ("approval", "blocked"), ("alpha", "working"),
            ])
        ]
        with patch.object(switcher, "herdr", side_effect=[
            {"workspaces": workspaces}, {"agents": agents},
        ]) as api:
            items = switcher.load_items()
        self.assertEqual([i.label for i in items],
                         ["approval", "finished", "alpha", "ready", "zebra", "alpha", "Zoo"])
        self.assertEqual([i.kind for i in items], ["Agents"] * 5 + ["Workspaces"] * 2)
        self.assertIn("Zoo / task / w1:p3", items[0].detail)
        self.assertEqual(api.call_args_list[0].args, ("workspace", "list"))
        self.assertEqual(api.call_args_list[1].args, ("agent", "list"))

    def test_missing_labels_titles_and_states_have_fallbacks(self):
        with patch.object(switcher, "herdr", side_effect=[
            {"workspaces": [{"workspace_id": "w1", "label": None}]},
            {"agents": [{"pane_id": "w2:p1", "workspace_id": "w2", "agent": "pi"}]},
        ]):
            items = switcher.load_items()
        self.assertEqual(items[0].status, "unknown")
        self.assertEqual(items[0].detail, "w2 / w2:p1")
        self.assertEqual(items[1].label, "w1")

    def test_control_characters_are_sanitized(self):
        self.assertEqual(switcher.clean("hello\nworld\x1b\x07"), "hello world  ")

    def test_filter_preserves_groups_and_matches_all_words(self):
        items = [Item("Agents", "w1:p2", "Pi", "Zoo / Fix tests", "blocked"),
                 Item("Agents", "w1:p1", "Claude", "Zoo", "working"),
                 Item("Workspaces", "w1", "Zoo", "/repo/zoo")]
        rows = switcher.visible_rows(items, "ZOO")
        self.assertEqual([text for text, item in rows if item is None],
                         ["Agents", "Workspaces"])
        rows = switcher.visible_rows(items, "fix PI")
        self.assertEqual(len(rows), 2)
        self.assertEqual(rows[1][1].target, "w1:p2")
        self.assertEqual(switcher.visible_rows(items, "missing"), [])

    def test_navigation_skips_headers_and_wraps(self):
        rows = [("Agents", None), ("pi", Item("Agents", "p1", "pi")),
                ("Workspaces", None), ("repo", Item("Workspaces", "w1", "repo"))]
        self.assertEqual(switcher.choose_index(rows, -1, 0), 1)
        self.assertEqual(switcher.choose_index(rows, 1, 1), 3)
        self.assertEqual(switcher.choose_index(rows, 3, 1), 1)
        self.assertEqual(switcher.choose_index(rows, 1, -1), 3)
        self.assertEqual(switcher.choose_index([], 3, 1), -1)

    def test_focus_uses_ids_not_untrusted_labels(self):
        with patch.object(switcher, "herdr") as api:
            switcher.focus(Item("Agents", "w1:p1", "$(bad command)"))
            switcher.focus(Item("Workspaces", "w1", "repo with spaces"))
        self.assertEqual([c.args for c in api.call_args_list],
                         [("agent", "focus", "w1:p1"), ("workspace", "focus", "w1")])

    def test_cli_uses_injected_binary_and_json_envelope(self):
        with patch.dict("os.environ", {"HERDR_BIN_PATH": "/test/herdr"}), patch.object(
            subprocess, "run", return_value=subprocess.CompletedProcess(
                [], 0, json.dumps({"result": {"agents": []}}), ""),
        ) as run:
            self.assertEqual(switcher.herdr("agent", "list"), {"agents": []})
        self.assertEqual(run.call_args.args[0], ["/test/herdr", "agent", "list"])
        self.assertTrue(run.call_args.kwargs["check"])
        self.assertEqual(run.call_args.kwargs["timeout"], 5)

    def test_cli_rejects_api_errors_and_malformed_json(self):
        for output in ('{"error": {"code": "ui_busy"}}', "not json"):
            with self.subTest(output=output), patch.object(
                subprocess, "run", return_value=subprocess.CompletedProcess([], 0, output, ""),
            ), self.assertRaises(ValueError):
                switcher.herdr("agent", "list")

    def test_cli_failure_is_not_an_empty_list(self):
        with patch.object(subprocess, "run", side_effect=subprocess.TimeoutExpired("herdr", 5)):
            with self.assertRaises(subprocess.TimeoutExpired):
                switcher.load_items()


class Screen:
    def __init__(self, keys, size=(20, 80)):
        self.keys = iter(keys)
        self.size = size
        self.drawn = []

    def keypad(self, value):
        pass

    def getmaxyx(self):
        return self.size

    def erase(self):
        pass

    def addnstr(self, y, x, text, width, attr):
        self.drawn.append(text)

    def refresh(self):
        pass

    def get_wch(self):
        return next(self.keys)


class InteractionTests(unittest.TestCase):
    def run_picker(self, keys, items=(), size=(20, 80), focus_error=None):
        screen = Screen(keys, size)
        with patch.object(switcher.curses, "curs_set"), patch.object(
            switcher.curses, "has_colors", return_value=False,
        ), patch.object(switcher, "load_items", return_value=list(items)), patch.object(
            switcher, "focus", side_effect=focus_error,
        ) as focus:
            switcher.picker(screen)
        return screen, focus

    def test_enter_selects_agent_and_arrows_skip_workspace_header(self):
        items = [Item("Agents", "p1", "pi"), Item("Workspaces", "w1", "repo")]
        _, focus = self.run_picker([switcher.curses.KEY_DOWN, "\n"], items)
        focus.assert_called_once_with(items[1])

    def test_typing_filters_then_enter_selects(self):
        items = [Item("Agents", "p1", "pi"), Item("Workspaces", "w1", "repo")]
        _, focus = self.run_picker(["r", "e", "p", "o", "\n"], items)
        focus.assert_called_once_with(items[1])

    def test_escape_and_empty_results_never_focus(self):
        for keys in (["\x1b"], ["\n", "\x03"]):
            _, focus = self.run_picker(keys)
            focus.assert_not_called()

    def test_section_counts_badges_and_selected_row(self):
        items = [Item("Agents", "p1", "pi", status="blocked"),
                 Item("Agents", "p2", "claude", status="done"),
                 Item("Workspaces", "w1", "repo")]
        screen, _ = self.run_picker(["\x1b"], items)
        self.assertIn("Agents  2", screen.drawn)
        self.assertIn("Workspaces  1", screen.drawn)
        self.assertEqual(screen.drawn.count("›"), 1)
        self.assertTrue(any("◆ blocked" in line for line in screen.drawn))
        self.assertFalse(any("─" in line for line in screen.drawn))
        self.assertTrue(any("✓ done" in line for line in screen.drawn))

    def test_clipping_respects_wide_and_combining_characters(self):
        self.assertEqual(switcher.fit("a界b", 2), "a")
        self.assertEqual(switcher.fit("a界b", 3), "a界")
        self.assertEqual(switcher.fit("e\u0301a", 1), "e\u0301")

    def test_stale_focus_error_remains_visible(self):
        screen, _ = self.run_picker(["\n", "\x1b"], [Item("Agents", "p1", "pi")],
                                    focus_error=ValueError("agent exited"))
        self.assertIn("agent exited", screen.drawn)

    def test_tiny_popup_and_resize_do_not_crash(self):
        self.run_picker([switcher.curses.KEY_RESIZE, "\x1b"], size=(3, 10))

    def test_load_error_can_be_refreshed(self):
        screen = Screen(["\x0c", "\n"])
        item = Item("Workspaces", "w1", "repo")
        with patch.object(switcher.curses, "curs_set"), patch.object(
            switcher.curses, "has_colors", return_value=False,
        ), patch.object(switcher, "load_items", side_effect=[ValueError("offline"), [item]]), patch.object(
            switcher, "focus",
        ) as focus:
            switcher.picker(screen)
        self.assertIn("offline", screen.drawn)
        focus.assert_called_once_with(item)


if __name__ == "__main__":
    unittest.main()
