# CONTEXT.md

Shared vocabulary for this repo — the terms an agent (or a person) needs to
read the codebase and this project's own docs the same way. Read by
`wait-what`, and worth citing from other skills or docs when a term is
load-bearing.

## Vocabulary

| Term | Means |
|---|---|
| `eager` / `lazy` | The two zsh load tiers under `config/zsh/.config/zsh/`: `eager/` runs synchronously at startup (numbered `NN-name.zsh`), `lazy/` is deferred with `zsh-defer` until after the prompt draws. |
| `herdr` | "Agent Multiplexer" (Brewfile's term) — a tmux-like terminal multiplexer, prefix `ctrl+a`, for running multiple coding-agent sessions in panes. |
| `role` | An optional set of tools a machine opts into (`infra`, `jvm`, `rust`, `go`, `agents`, `geo`, `workstation`): its mise tools in `config/mise/.config/mise/roles/<role>.toml`, its Homebrew packages in the Brewfile's `role?` blocks. The machine's choice is `~/.config/dotfiles/roles`, written by `scripts/roles.sh` (or by `scripts/bootstrap.sh`: every role, on a machine with none). |
| `stow` | GNU Stow, the symlink manager this whole repo is built around — turns each `config/<tool>/` tree into live files under `~` (see `.stowrc`). |
| `XDG` | The XDG Base Directory spec this repo mirrors: `config/<tool>/.config/<tool>/` becomes `~/.config/<tool>` once stowed. |

Keep it thin: define a term here only once someone would misread it without
the definition, or once it comes up more than once. A term used exactly
once in one place doesn't need an entry — define it inline instead.
