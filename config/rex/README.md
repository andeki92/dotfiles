# rex — terminal multiplexer

[Rex](https://www.superlogical.com/rex/docs) reads one Lua file,
`~/.config/rex/init.lua`. Here it does four things:

- It loads `~/.config/rex/rex-acp.lua`, which
  [rex-acp](https://gitlab.com/bache-klever/rex-acp) writes and keeps up to
  date: new work on `cmd+b`, the agent's questions in the command palette, and
  `cmd+r` to reload. Everything about them lives in rex-acp's README, under
  "Set up Rex"; change them there, not here.
- `cmd+u` opens [tally](../../scripts/tally/README.md#charts), what agents'
  work went to as charts, in a floating pane over the tab, and closes it again.
  It is also "Tally" in the command palette.
- `cmd+i` opens [grove](../../scripts/grove/README.md), the tasks of the project
  the focused pane is in as a tree, in the same way. `p` in it switches between
  the projects listed for `cmd+b` below. It is also "Grove" in the palette.
- It has Rex's [Program Resume](https://www.superlogical.com/rex/docs/features/session-restore)
  keep the environment `c` starts Claude Code with, so an agent that comes back
  after a server restart is set up as it was.

Over a session on another machine, both open there and show that machine's
usage and tasks. The program has to be installed on it; the pane says so when
it isn't. The keys come from the `init.lua` of the Mac they are pressed on. Its
project list stays behind, so there `p` in grove has nothing to switch to.

The server keeps its own state (`logs/`, `.claude/`) beside init.lua in
`~/.config/rex/`, so this package links the file, never the folder.

## Setup (once per machine)

```bash
mkdir -p ~/.config/rex      # so stow links the file, not the whole folder
stow rex
rex-acp rex-setup           # writes ~/.config/rex/rex-acp.lua and reloads Rex
rex skill setup --agent claude  # the hook that tells Rex which conversation to resume
```

Then list the machine's projects for `cmd+b` in `~/.config/rex/projects.lua`,
a plain file that is never committed, since it often names private folders:

```lua
return {
  { label = "dotfiles", dir = "~/.dotfiles" },
}
```

Without the `mkdir`, stow links `~/.config/rex` itself into this repository,
and Rex's logs and your projects would be written here. A machine that already
has a plain `~/.config/rex/init.lua` needs it removed before `stow rex`.
