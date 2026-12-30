# tally

What Claude Code's and [pi](../../config/pi/README.md)'s work went to, kept day
by day, and Claude Code's status line:

- `tally` shows the history as [charts](#charts) to look around in.
- `tally report` gives the same as [text or JSON](#report).
- `tally statusline` draws the [status line](#status-line).

## Status line

In the manner of a 1970s mission console: colour on dark, block gauges with a
painted redline, and an annunciator panel.

```
▐ACME▌ ░▒▓ worktree-statusline · OPUS 5.5 ▓▒░ ───────   BURN 7D  T+01:42:00
CTX   𜵈𜵈𜵈𜵈▖▖▖▖▖▖▖▖▖  31%  312K/1M      CACHE 𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈▖▖  84%  WARM 4:32
5H    𜵈𜵈𜵈▖▖▎▖▖▖▖▖▖▖  22%  →14:00       7D    𜵈𜵈𜵈▎𜵈𜵈▖▖▖▖▖▖▖  48%  →FRI 09:00
SKL   grill 4K · spec-write 6K · spec-critique 5K                      ≈15K
```

Run `tally statusline --demo` to see it in colour, in four states from a
fresh session to the red line.

- **CTX**: context window used, and tokens against the window's size.
- **CACHE**: prompt cache hit ratio for the session, and a countdown to the
  cache going cold, orange in its last minute.
- **5H / 7D**: the subscription usage windows and when each resets, in local
  time. The segment in the bright text colour is now: how far through the
  window you are, so fill ahead of it is spending faster than the window
  refills. Claude Code sends these only to Pro and Max subscribers, and not
  on every redraw, so a window it leaves out shows the last reading any
  session saw, faint, until that window resets.
- **SKL**: skills loaded into the context since the last compaction, with an
  estimated token cost each (characters / 4) and in total. Claude Code does
  not give a status line the `/context` breakdown, so this is read from the
  session transcript; the oldest loads fold into `+N` when the row is full.
- **T+**: the session's mission clock.

Usage bars are banded like a tachometer: the empty cells past 60% are
painted dim orange and past 85% dim red, so the redline shows before the
fill reaches it, and the fill takes each band's colour as it climbs.

The annunciator lamps sit dark until they matter:

| Lamp | Lights when |
|---|---|
| `COMPACT` | context passes 60% (orange) or 85% (red) |
| `COLD` | the prompt cache has gone cold |
| `BURN 5H`, `BURN 7D` | the pace so far would hit the limit before the reset (orange), or 90% is gone (red) |

A red lamp flashes, and while one is lit the project plate turns red: master
caution.

While an akle-skills ship or build
run is active, a row under the header names it, `SHIP  #127 ▸ IMPLEMENT`,
with two lamps of its own at the edge: `RISKY` (red, or dark for a run judged
safe) and whose move it is, `GATE` (yours), `WORKING` or `TICKET` (a stopped
build waiting on its ticket). The plugin writes the run to
`$TMPDIR/claude-statusline/run-<session_id>.json`; without that file there is
no run row.

When the header is short of room, dark lamps give way first, then the
branch, then lit lamps. The run row gives up its dark lamp, then shortens its
stage, then drops it.

The panel fills the terminal (`COLUMNS`, less a few columns for Claude
Code's own indent). The four gauges sit four across, two by two, or stacked,
whichever keeps every bar at least 8 cells long, and the bars stretch into
whatever is left. Every gauge shares one geometry, so the columns line up on
every row at every width.

The default palette is Catppuccin Macchiato, to match a terminal themed with
it. `CLAUDE_STATUSLINE_THEME=amber` or `=green` swaps it for amber or P1
green phosphor.
`NO_COLOR` drops the colour.

## Report

`tally report` reads Claude Code's and pi's transcripts and says what the
work went to: by day, by who did it (the main chat, a skill in it, a kind of
subagent), by project, model and issue, and which calls were refused or
failed, grouped by reason. It covers the last 14 days unless told otherwise.

```bash
tally report --days 30 --project acme
tally report --since 2026-12-01 --until 2026-12-15   # the 15th left out
tally report --source pi                             # or claude; both without it
tally report --json | jq '.refused[:20]'             # every row
```

- **Dollars** are API list prices, a measure of work and not a bill. The
  table is in `src/report/prices.rs` with the day it was read; a model
  missing from it is named at the top and counts as $0. The advisor has a
  column of its own, since Claude Code leaves it out of a reply's usage.
- **pi** writes what each reply cost beside it, so its dollars are its own, for
  every provider. A compaction's summary and a call that keeps a cache warm are
  paid for too, and count as replies. Its rows are `pi` for your own session and
  `pi/worker` or the like for a subagent; a plain worker whose task opens by
  asking for a review is a `pi/reviewer`.
- **Issues** come from branch and worktree names (`123-flaky-tests`). A
  subagent often runs on the default branch, so it goes by its own
  worktree's branch, then the `#123` or `!45` it was started for, then the
  agent that started it. Work with none of these is summed as naming no issue.
  pi doesn't write down the branch, so there it is the first `#123` or `!45` in
  the opening sentence of a subagent's task, then the worktree's name.
- **Failed** leaves out what a nonzero exit is for: a test, lint or build
  that says no, and a `grep` that finds nothing. Those are only counted.
- **Plan windows** come from the status line, which writes each rise in 5H
  and 7D to `~/.local/state/tally/limits.jsonl` (under
  `XDG_STATE_HOME` if set). Claude Code keeps no history of them, so it
  starts the day this version is installed.

`--by day`, `--by week` or `--by month` puts periods side by side instead, with
how the last whole one changed from the one before. A period under way, or cut
short by where the history starts, is marked `~` and never compared.

Your prompts and the replies to them are not in it, but each reason is a line of
a program's output, copied from the transcript. Numbers, ids, folders, addresses
and what looks like a key are blanked, but a name or a secret of plain letters
can get through, so read one before you share it.

### The history

Claude Code deletes transcripts after `cleanupPeriodDays`, and reading months
of them takes a while. So each day is kept as a small file in
`~/.local/state/tally/history/`: who did what work, on which issue
and model, with its tokens, and which calls were wasted and why. That reason is
one masked line of output, as above; prompts and replies are left out. The
report and the charts read those, after reading what is new since the newest
one. The first time reads every transcript there is. The status line
starts `tally history` in the background once a day, so days are
kept whether or not anyone looks. pi's days are in `pi/` in the same folder,
since either's transcripts may be gone before the other's.

A day outlives its transcripts: a session or subagent whose transcript is gone
keeps what the day has of it, beside what is new from the others.
Delete the folder to build it again from the transcripts still there.

## Charts

`tally` shows the history as charts to look around in; `tally --demo` shows a
made-up one.

| View | Shows |
|---|---|
| Overview | cost by model, the projects, the hours, and what changed |
| Trends | one model, skill, agent or project, or Claude Code beside pi, over time: its cost, cost a run, runs, replies or cache hits |
| Issues | what each issue cost, as a dot on its last day, and what went into it |
| Wasted | each kind of refused call, failed call or failed check, and whether it is going away |
| Limits | the plan windows open now, where the pace so far ends, and how full the ones before got |

`1` to `5` pick a view, the arrows a period and a row, and `b` goes between
days, weeks and months. `p` narrows everything to one project (`P` goes back,
`a` shows all), and `s` to Claude Code or pi. `g` groups Overview and Trends by
model, by who did the work, by project, or by Claude Code and pi. Limits always shows
Claude's plan, beside Claude Code's work alone. `y` copies the table on screen as Markdown, to hand to an agent
that is to improve a skill. The line at the bottom has the rest. A click works
too.

It opens on the last whole period, the newest that can be compared. The
charts are pictures where the terminal takes them by the Kitty graphics
protocol with placeholders (Rex, Ghostty, Kitty), and half blocks elsewhere.
`TALLY_GRAPHICS=0` or `=1` decides it by hand.

In Rex, `cmd+u` opens it over the tab and closes it again
([config/rex](../../config/rex/README.md)).

## Install

`scripts/bootstrap.sh` builds it into `~/.cargo/bin` on every run where cargo
is installed. To install a change from here at once:

```bash
cargo install --locked --root ~/.cargo --path .
```

`config/claude/.claude/settings.json` runs it:

```json
"statusLine": {
  "type": "command",
  "command": "~/.cargo/bin/tally statusline",
  "refreshInterval": 1
}
```

It belongs in user settings: a plugin cannot set the main status line.

A terminal resize is not one of the events that redraws the status line, so
`refreshInterval` redraws it every second to pick up the new `COLUMNS`, tick
the clock and the cache countdown, and flash the lamps. A run costs about
1.5 ms and 3 MB: the transcript scan resumes from where the last run
stopped, saved per session under `$TMPDIR/claude-statusline/`.

## Develop

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -q -- statusline --demo
cargo run -q -- --demo
NO_COLOR=1 COLUMNS=100 cargo run -q -- statusline < tests/fixtures/full.json
```

The stdin schema is at <https://code.claude.com/docs/en/statusline>.
