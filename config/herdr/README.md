# herdr — agent multiplexer

[herdr](https://herdr.dev) hosts every Claude Code session here. This package
holds its config and two local plugins; the Claude side is two hooks in
`config/claude/.claude/hooks/` and the `claude()` and `c()` wrappers in
`config/zsh/.config/zsh/eager/47-ai.zsh`, which no longer open a new herdr
tab.

```
.config/herdr/
├── config.toml        prefix, sidebar rows ($pr, Claude's live title)
└── plugins/
    ├── pr-status/     $pr token: branch PR / MR + CI rollup on agent rows
    └── switcher/      grouped workspace / agent popup (Python stdlib)
```

## Setup (once per machine)

```bash
stow herdr claude
./scripts/herdr-setup.sh
```

The script links both plugins. herdr's Claude integration is already tracked
here (see below), so the script leaves it alone.

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+D` | Split vertically (side by side) |
| `Ctrl+Shift+D` | Split horizontally (top / bottom) |
| `Ctrl+N` | Create a new Space (workspace) |
| `Ctrl+T` | Create a new tab |
| `Ctrl+1` … `Ctrl+9` | Switch to tab 1–9 in the current Space |
| `Ctrl+W` | Close the focused pane |
| `Ctrl+K` | Popup: switch workspace or agent |
| `Ctrl+A`, then `Shift+R` | Reload herdr config |
| `Ctrl+Left/Down/Up/Right` | Focus the pane in that direction |

Except for reload, these work without the `Ctrl+A` prefix; the standard
prefix bindings remain available too. `Ctrl+D` is intercepted instead of sending EOF to the pane.
`Ctrl+W` and `Ctrl+Arrow` override pane applications’ word-deletion and
word-navigation shortcuts. `Ctrl+K` overrides delete-to-end-of-line in pane
applications. `Ctrl+R` stays available for Atuin history search.
Distinguishing `Ctrl+Shift+D` from `Ctrl+D` requires a terminal with extended
keyboard support, such as Ghostty, and no conflicting outer-terminal shortcut.
Reload with `Ctrl+A` then `Shift+R`, or `herdr server reload-config`.
Bare `Shift+R` is rejected by herdr because it would intercept typing `R`.

## Who does what

| Concern | Who | How |
|---|---|---|
| Working / idle / blocked | herdr | screen detection (`HERDR_AGENT=claude`) |
| Resume after server restart | herdr | `hooks/herdr-agent-state.sh`, written by herdr, tracked here |
| What the session is doing | Claude | its terminal title, shown via `terminal_title_stripped` |
| Worktree ↔ workspace | us | `hooks/herdr-worktree.sh` |
| PR / MR and CI | us | `pr-status` plugin, `$pr` token |

herdr cannot see a worktree Claude Code creates on its own, so
`herdr-worktree.sh` opens it as a workspace under the repo and moves the
Claude pane there on `EnterWorktree`, and back on `ExitWorktree`.

`herdr-agent-state.sh` is written by `herdr integration install claude`;
don't edit it. Its `settings.json` entry uses `$HOME`, so it works on every
machine. The installer writes the machine's absolute path instead, and adds a
second entry when it finds the `$HOME` one, so `scripts/herdr-setup.sh` doesn't
run it. After a herdr upgrade that changes the hook, run the installer by hand,
keep the script change, and drop the entry it added to `settings.json`.

Gitignored files a worktree needs (`.env`, ...) are each repo's own
`.worktreeinclude`, which Claude Code copies from when it creates a worktree.

## Workspace / agent switcher

`Ctrl+K` opens a modal popup without changing the split layout. It has two
sections: **Agents**, then **Workspaces**. Agents awaiting an approval or
answer (`blocked`) come first, followed by newly completed, unseen agents
(`done`), then other agents sorted by workspace and label. Workspaces sort
alphabetically. Here, “pending” means blocked or unseen-done, not working.
The server’s seen state is used, which can differ from a client’s Done badge.

Type to filter both sections (all words must match). Use Up/Down or Ctrl+P/N
to select, Enter to focus the workspace or agent, and Esc or Ctrl+C to cancel.
Section headings are not selectable. Ctrl+U clears the search; Ctrl+L refreshes
the snapshot and agent states. The list reloads each time the popup opens.
Errors remain visible in the popup so a stale target can be refreshed.

Requires Python 3 with curses (standard on macOS and the supported Linux
setup) and Herdr >= 0.9.1. No extra Python packages or background process.
Only local workspace/agent metadata is read, not terminal content.

After adding the plugin on an existing machine:

```bash
stow -R herdr
./scripts/herdr-setup.sh
herdr server reload-config
```

## pr-status

Runs on pane focus (throttled to 30 s per pane), on an agent finishing a
turn, and on a pane moving workspace. There is no background poll; refresh
by hand with `herdr plugin action invoke dotfiles.pr-status.refresh`. GitHub
remotes use `gh`, GitLab remotes `glab`.

## Tests

```bash
python3 -B -m unittest discover -s config/herdr/.config/herdr/plugins/switcher/test
bats config/herdr/.config/herdr/plugins/pr-status/test config/claude/.claude/hooks/test
```
