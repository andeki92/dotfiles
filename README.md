# Dotfiles

One repo for macOS and WSL2, ready for plain Linux. GNU Stow links each
`config/<package>/` into `$HOME`, Homebrew and mise install the tools, and each
machine's **roles** decide which optional tools it gets, so a machine carries
only what it uses.

## A new machine

1. Have git and curl. On macOS, `xcode-select --install` gives you git. On
   Ubuntu/WSL, `sudo apt install git curl` is enough. Bootstrap installs the
   rest of what Homebrew and native npm modules need to build.
2. Clone, choose roles, and bootstrap:

   ```bash
   git clone --recurse-submodules https://github.com/andeki92/dotfiles.git ~/.dotfiles
   cd ~/.dotfiles
   scripts/bootstrap.sh --roles "workstation infra agents" --dry-run   # see what it would do
   scripts/bootstrap.sh --roles "workstation infra agents"
   ```

3. Start zsh with the command the last step prints. On Linux that is the full
   path to Homebrew's zsh, because the shell you ran bootstrap from doesn't
   have Homebrew on its PATH yet. If your login shell isn't zsh, the last step
   also prints the `chsh` lines that make zsh the default.

Bootstrap installs things in the order they depend on each other. On
Ubuntu/WSL, it first installs the build tools (`build-essential procps curl
file git`) with apt; it asks for sudo only when one of them is missing. Then
Homebrew (the official installer, if brew is missing), then stow from Homebrew, then
it stows the packages, which places the Brewfile, and then `brew bundle`
installs zsh and the rest. You don't need zsh, stow or Homebrew installed
first.

`scripts/bootstrap.sh` is safe to re-run, and re-running it (without `--roles`)
is how an existing machine picks up changes to the package lists.

## Roles

Every machine gets the base set: zsh, git, the search, lint and TUI tools,
node, python, uv, starship, atuin, herdr and Claude Code. A role adds to it:

| Role | Adds |
|------|------|
| `infra` | kubectl, kubectx/kubens, helm, talosctl, cilium, sops, age, OpenTofu |
| `jvm` | Java (LTS), Gradle |
| `rust` | Rust, rust-analyzer, cargo-binstall; Claude Code's status line, which is built with it |
| `go` | Go |
| `agents` | the ant CLI on macOS; Pi in its [pi-sandbox](https://github.com/andeki92/pi-sandbox) micro-VM |
| `geo` | GDAL |
| `workstation` | your own machine's apps and logins: glab and git's gitlab.com login through it, `bw`; on macOS Ghostty, Zed, Karabiner, OrbStack, macFUSE, Obsidian, Git Credential Manager, asimov and the App Store apps |

A machine you sit at chooses `workstation`. A machine that runs work for you,
such as an agent host, leaves it out: no apps nobody looks at, and git there
holds no login of yours.

```bash
scripts/roles.sh               # the roles, this machine's starred
scripts/roles.sh infra jvm     # choose exactly these; then scripts/bootstrap.sh
scripts/roles.sh --all         # or --none
```

The choice is one file per machine, `~/.config/dotfiles/roles`, never
committed. The Brewfile reads it, and mise reads the role files
`scripts/roles.sh` links into `~/.config/mise/conf.d/`. On a machine without
the file, `scripts/bootstrap.sh` chooses every role, so after a pull that
adds roles, running it once gives back everything the machine had. Dropping a role doesn't uninstall anything; `brew bundle
cleanup --global --force` and `mise prune` do.

A role is `config/mise/.config/mise/roles/<role>.toml` (its mise tools; the
first line describes it) plus an `if role?("<role>")` block in the Brewfile.

## Which packages a machine links

| Machines | Packages |
|----------|----------|
| every machine | atuin brew claude git herdr mise starship yamllint zsh |
| macOS | rex rex-acp |
| role `workstation`, macOS | asimov ghostty karabiner zed |
| role `agents` | pi |

`scripts/bootstrap.sh` stows exactly these. To restow one package by hand:
`stow -R <package>` from the repo root. Never `stow -R .`, which links every
tool straight into `~/`, nor `stow -R $(ls config)`, which links other
platforms' packages too.

## Homebrew another account owns

On a machine whose admin account installed Homebrew, an agent host for
instance, a standard account can't write to it, and shouldn't: a binary that
account could replace may be one a root service runs. `scripts/bootstrap.sh`
notices that its Cellar isn't writable, installs nothing with Homebrew, prints
the `brew` commands for the Homebrew owner to run (the Brewfile read with
*this* account's roles), and does the rest. When stow itself is missing it
stops, since nothing can be linked without it.

```bash
scripts/bootstrap.sh --roles agents --dry-run   # lists what the owner installs
# as the Homebrew owner: the printed brew commands
scripts/bootstrap.sh --roles agents
```

Keeping Homebrew current is the owner's job there too: `update_brew` says so
and skips it, and the update reminder leaves it out.

## Keeping a machine current

`update_all` (lazy/70-updates.zsh) runs `update_dotfiles`, then
`update_brew`, `update_mise` and `update_1st`. `update_dotfiles` pulls this
repo's `main` and re-runs `scripts/bootstrap.sh`, but leaves a checkout on
another branch alone. Uncommitted changes don't stop it (Claude Code writes
through its stowed `settings.json`): the `--ff-only` pull refuses by itself
when an incoming commit touches a changed file. Every few days a new shell
reminds you of whichever is due. Claude Code updates itself, as does
pi-sandbox from its launcher; `pi update` takes Pi to a new release.

## Finished worktrees

Coding agents leave git worktrees behind. `scripts/worktree-sweep/` removes
the ones whose work is merged and idle, once a day, from a launchd job, and
keeps any it cannot prove finished
([its README](scripts/worktree-sweep/README.md)). Install it per machine with
`scripts/worktree-sweep/worktree-sweepctl install --root <dir>`; it starts in
report mode, and bootstrap keeps its installed copy current. A new shell
says when it has stopped completing runs.

## Local snapshots

Time Machine's local snapshots hold every file deleted since each was made,
build output included, whatever Time Machine is told to exclude.
`scripts/snapshot-thinner/` thins them when free space runs low, removes one
that a failed backup left mounted, and says so in a new shell when that takes
an administrator ([its README](scripts/snapshot-thinner/README.md)). Install
it per machine with `scripts/snapshot-thinner/snapshot-thinnerctl install`;
bootstrap keeps its installed copy current.

## Status line and usage charts

`scripts/tally/` is a small Rust program ([its README](scripts/tally/README.md))
that draws Claude Code's status line and keeps a history of what agents' work
went to. Bootstrap builds it into `~/.cargo/bin` where cargo is installed, so a
pull that changes it reaches the machine with the rest. `tally` (`cmd+u` in
Rex) shows days, weeks and months as charts, and `tally report` says what the
last two weeks went to and which calls were wasted.

## Tasks as a tree

`scripts/grove/` is another ([its README](scripts/grove/README.md)). It draws a
project's issues on GitHub, GitLab or Forgejo as a tree: what waits for what,
what is ready to start, and what an agent is working on right now. `cmd+i` in Rex
opens it for the project you are in. Bootstrap builds it the same way.

## Portability rules

- **No machine's paths in a tracked file.** Use `$HOME` or `~`. Whatever really
  differs per machine is found at setup and written to a machine-local file:
  `scripts/post-stow.sh` writes WSL's Git Credential Manager path to
  `~/.config/git/local/credential.gitconfig`, for example.
- **Machine-local files stay out of git:** `~/.config/dotfiles/roles`,
  `~/.config/git/local/`, `~/.config/rex/projects.lua`, `~/.shrc.d/` on WSL.
- **A tool's own directory exists before its package is stowed**, so stow
  links the files in it, not the directory. Otherwise everything the tool
  writes there lands in this repo. `scripts/bootstrap.sh` creates them.
- **Homebrew only gets what it keeps current** (config/brew/README.md).

## Layout

```text
.dotfiles/
├── config/<package>/     # stowed into $HOME (.stowrc)
├── scripts/
│   ├── bootstrap.sh      # the one entrypoint
│   ├── roles.sh          # this machine's roles
│   ├── post-stow.sh      # platform git config and identities
│   ├── grove/            # a project's tasks as a tree (Rust)
│   ├── installers.sh     # CLIs with their own installers (Claude Code, hf)
│   ├── *-setup.sh, pi-*  # per-role setup, run by bootstrap.sh
│   ├── snapshot-thinner/ # keeps Time Machine's local snapshots from filling the disk
│   ├── tally/            # Claude Code's status line and usage charts (Rust)
│   └── worktree-sweep/   # daily removal of finished git worktrees
├── CONTEXT.md            # vocabulary for people and agents
└── docs/
```

Each package's README covers its tool: [zsh](config/zsh/README.md) (load
order, keys, aliases), [git](config/git/README.md), [mise](config/mise/README.md),
[brew](config/brew/README.md), [claude](config/claude/README.md),
[herdr](config/herdr/README.md), [pi](config/pi/README.md).

## Shell startup

`./scripts/benchmark.sh` times `zsh -i -c exit`; `--save` records the result in
[docs/benchmarks.md](docs/benchmarks.md).
