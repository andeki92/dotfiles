# grove

A project's tasks as a tree: what waits for what, what can be started, and what
somebody is at right now. The tasks are the issues of GitHub, GitLab or Forgejo,
read through [`1st`](https://gitlab.com/bache-klever/0th).

```text
EPIC #100   Turn the back field into an orchard                       EPIC #110   Rebuild the stone wall
1 being worked on · 1 ready · 2 waiting · 1 done                      1 being worked on · 1 waiting

✓ #101   Test the soil                                                ⠹ #112   Lay the first course
  │                                                                     │
  ├────────────────────────────────┐                                    │
  ▼                                ▼                                    │
● #102   Order the trees         ⠹ #103   Dig the holes                 │
  │                                │                                    │
  │ ┌──────────────────────────────┴────────────────────────────────────│─┐
  ▼ ▼                                                                   ▼ ▼
○ #104   Plant the trees                                              ○ #113   Build up to the gate post
```

`grove --demo` shows it with made-up tasks. In Rex, `cmd+i` opens it over the tab
for the project the focused pane is in, and closes it again
([config/rex](../../config/rex/README.md)).

## Marks

| Mark | The task |
|---|---|
| `⠹`, moving | is being worked on: a Claude Code session on this machine is at it |
| `?` | waits for an answer (the label `needs-answer`) |
| `◐` | is taken: assigned to somebody |
| `●` | is ready: open, nothing holds it back, and nobody has it |
| `○` | waits for another task |
| `✓`, `–` | was done or dropped since midnight, or in the last six hours if that is longer |

An epic is a task labelled or titled as one, or one that others name as theirs.
Epics whose tasks wait for each other's stand side by side as far as there is
room. Where there isn't, the other epic's task is drawn in italics beside the
one that waits for it. A line that a longer way already says isn't drawn, nor
one that would close a circle.

## Keys

| Key | Does |
|---|---|
| arrows or `h` `j` `k` `l` | move to the next task that way, and light up its lines |
| `tab`, `shift+tab` | next and previous epic |
| `enter` | read the task beside the page, and close it again |
| `page up`, `page down` | scroll the page, or the task being read |
| `o` | open the task in the browser |
| `e` | show only this epic |
| `f` | show all its finished tasks too |
| `p` | switch project, from those given with `--project LABEL=DIR` |
| `r` | read the tasks again |
| `q`, `esc` | close |

The mouse chooses and scrolls.

## Where it comes from

- **Tasks:** `1st issue list`, when it opens and every five minutes after. The
  last answer is kept in `~/.local/state/grove/`, readable by you alone, and is
  shown until a new one is there.
- **What is being worked on:** Claude Code's session logs in
  `~/.claude/projects/`, every ten seconds. A session counts while it has
  written within 15 minutes, for the task its branch is named after
  (`123-flaky-tests`), or else its worktree.
- **Epics and closing times:** the same list, where `1st` puts them in it. Up to
  0.28 it doesn't: then `grove` asks for each open task by itself the first
  time, which takes some seconds more, and can't show what was closed today.

It only reads. To change a task, use `1st` or the forge.

## Work on it

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -- --demo
```
