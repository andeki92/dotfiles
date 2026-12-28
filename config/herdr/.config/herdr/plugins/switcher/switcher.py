#!/usr/bin/env python3
"""A dependency-free Herdr popup; reads metadata only, never terminal content."""

import curses
import json
import os
import subprocess
import sys
import unicodedata
from collections import Counter
from dataclasses import dataclass


@dataclass(frozen=True)
class Item:
    kind: str
    target: str
    label: str
    detail: str = ""
    status: str = ""

    @property
    def text(self):
        return "  ".join(filter(None, (self.status, self.label, self.detail)))


def clean(value):
    """Keep terminal titles and labels from injecting control sequences."""
    return "".join(c if c.isprintable() else " " for c in str(value or ""))


def herdr(*args):
    result = subprocess.run(
        [os.environ.get("HERDR_BIN_PATH", "herdr"), *args],
        capture_output=True, text=True, timeout=5, check=True,
    )
    response = json.loads(result.stdout)
    if "error" in response:
        raise ValueError(str(response["error"]))
    return response["result"]


def load_items():
    workspaces = herdr("workspace", "list")["workspaces"]
    agents = herdr("agent", "list")["agents"]
    labels = {w["workspace_id"]: clean(w.get("label")) or w["workspace_id"]
              for w in workspaces}
    items = []
    for agent in agents:
        target = agent["pane_id"]
        workspace = labels.get(agent["workspace_id"], agent["workspace_id"])
        name = clean(agent.get("name") or agent.get("agent")) or target
        title = clean(agent.get("terminal_title_stripped") or agent.get("terminal_title"))
        status = clean(agent.get("agent_status")) or "unknown"
        detail = " / ".join(filter(None, (workspace, title, target)))
        items.append(Item("Agents", target, name, detail, status))
    # Pending attention: an approval/question first, then an unseen completion.
    # Idle is already-seen/ready, not a pending request.
    priority = {"blocked": 0, "done": 1}
    items.sort(key=lambda i: (priority.get(i.status, 2),
                              i.detail.split(" / ", 1)[0].casefold(),
                              i.label.casefold(), i.target))
    items.extend(Item("Workspaces", w["workspace_id"], labels[w["workspace_id"]],
                      clean(w.get("cwd")))
                 for w in sorted(workspaces,
                                 key=lambda w: (labels[w["workspace_id"]].casefold(),
                                                w["workspace_id"])))
    return items


def visible_rows(items, query):
    """Headers are display-only; filtering never changes attention/group order."""
    words = query.casefold().split()
    rows = []
    for kind in ("Agents", "Workspaces"):
        matches = [i for i in items if i.kind == kind
                   and all(w in (i.text + " " + i.target).casefold() for w in words)]
        if matches:
            rows.append((kind, None))
            rows.extend((i.text, i) for i in matches)
    return rows


def choose_index(rows, current, step):
    choices = [n for n, (_, item) in enumerate(rows) if item is not None]
    if not choices:
        return -1
    if current not in choices:
        return choices[0]
    return choices[(choices.index(current) + step) % len(choices)]


def focus(item):
    herdr("agent" if item.kind == "Agents" else "workspace", "focus", item.target)


def error_text(exc):
    if isinstance(exc, subprocess.CalledProcessError):
        return clean(exc.stderr or exc.stdout or str(exc))
    return clean(str(exc))


STATES = {
    "blocked": ("◆", curses.COLOR_YELLOW),
    "done": ("✓", curses.COLOR_GREEN),
    "working": ("●", curses.COLOR_CYAN),
    "idle": ("○", curses.COLOR_BLUE),
    "unknown": ("?", curses.COLOR_WHITE),
}


def palette():
    # Use the terminal's ANSI palette, including Ghostty's Macchiato colors.
    colors = {}
    if curses.has_colors():
        curses.start_color()
        try:
            curses.use_default_colors()
            for color in range(1, min(8, curses.COLORS, curses.COLOR_PAIRS)):
                curses.init_pair(color, color, -1)
                colors[color] = curses.color_pair(color)
        except curses.error:
            pass  # Keep labels and selection readable without color support.
    return colors


def fit(text, width):
    """Clip by terminal cells, not bytes; keep wide titles inside their row."""
    used = 0
    for index, char in enumerate(text):
        cells = 0 if unicodedata.combining(char) else 1
        if unicodedata.east_asian_width(char) in "WF":
            cells = 2
        if used + cells > width:
            text = text[:index]
            break
        used += cells
    return text


def draw(screen, rows, selected, offset, query, error, colors):
    height, width = screen.getmaxyx()
    accent = colors.get(curses.COLOR_MAGENTA, 0) | curses.A_BOLD
    screen.erase()

    def put(y, x, text, attr=0):
        if 0 <= y < height and x < width - 1:
            line = fit(text, width - x - 1)
            try:
                screen.addnstr(y, x, line, len(line), attr)
            except curses.error:
                pass  # A resize can invalidate the dimensions mid-draw.

    put(0, 1, "❯", accent)
    put(0, 3, query + "▏" if query else "Search agents or workspaces…",
        curses.A_BOLD if query else curses.A_DIM)
    counts = Counter(item.kind for _, item in rows if item)
    for y, (text, item) in enumerate(rows[offset:offset + max(1, height - 4)], 2):
        if not item:
            put(y, 1, f"{text}  {counts[text]}", accent)
            continue

        active = offset + y - 2 == selected
        symbol, color = STATES.get(item.status, STATES["unknown"])
        badge = f"{symbol} {item.status:<7}  " if item.status else "◇ "
        label = item.label
        if item.detail:
            label += "  ·  " + item.detail
        if active:
            put(y, 1, "›", accent)
        put(y, 3, badge, colors.get(color, 0) if item.status else accent)
        put(y, 3 + len(badge), label, curses.A_BOLD if active else curses.A_NORMAL)

    if not rows and not error:
        put(2, 3, "No matches" if query else "No agents or workspaces", curses.A_DIM)
    if error:
        put(height - 2, 1, error, colors.get(curses.COLOR_RED, 0) | curses.A_BOLD)
    help_text = "↑↓ Move   Enter Switch   Esc Close"
    if width >= 55:
        help_text += "   Ctrl+L Refresh"
    put(height - 1, 1, help_text, curses.A_DIM)
    screen.refresh()


def picker(screen):
    curses.curs_set(0)
    screen.keypad(True)
    colors = palette()
    items, query, selected, offset, error = [], "", -1, 0, ""

    def refresh():
        nonlocal items, error
        try:
            items = load_items()
            error = ""
        except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
            error = error_text(exc)

    refresh()
    while True:
        rows = visible_rows(items, query)
        selected = choose_index(rows, selected, 0)
        height, _ = screen.getmaxyx()
        available = max(1, height - 4)
        offset = max(0, min(offset, max(0, len(rows) - available)))
        if selected >= 0:
            offset = min(offset, selected)
            offset = max(offset, selected - available + 1)
        draw(screen, rows, selected, offset, query, error, colors)
        key = screen.get_wch()
        if key in ("\x1b", "\x03"):
            return
        if key in (curses.KEY_UP, "\x10"):
            selected = choose_index(rows, selected, -1)
        elif key in (curses.KEY_DOWN, "\x0e", "\t"):
            selected = choose_index(rows, selected, 1)
        elif key in ("\n", "\r", curses.KEY_ENTER):
            if selected >= 0:
                try:
                    focus(rows[selected][1])
                    return
                except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
                    error = error_text(exc)
        elif key == "\x0c":
            refresh()
        elif key in (curses.KEY_BACKSPACE, "\x7f", "\b"):
            query = query[:-1]
            selected, offset = -1, 0
        elif key == "\x15":
            query, selected, offset = "", -1, 0
        elif isinstance(key, str) and key.isprintable():
            query += key
            selected, offset = -1, 0


if __name__ == "__main__":
    if sys.argv[1:] == ["--open"]:
        try:
            herdr("plugin", "pane", "open", "--plugin", "dotfiles.switcher",
                  "--entrypoint", "picker")
        except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
            sys.exit(error_text(exc))
    else:
        curses.wrapper(picker)
