# Dotfiles Backlog

Cross-cutting dotfiles work not tied to a single module.

1. **Notification hook for `Stop` / `Notification` events.** Investigate
   `ntfy.sh` push as a portable replacement for `terminal-notifier`.
2. **Provision what tracked config expects.** `settings.json`'s status line
   runs `~/.cargo/bin/claude-statusline`, and the workflow plugin's hook runs
   `1st`, and no manifest installs either. A fresh machine gets a silent
   status line and a Bash tool that refuses every call until `1st` is in
   `~/.cargo/bin` (from 0th's release; it updates itself after that).
3. **Move packages to `mise bootstrap`** once it has a few more months behind
   it (reported out of experimental in mise 2026.7.4). The roles map one-to-one: each
   `roles/<role>.toml` takes its Brewfile block as `[bootstrap.packages]`.
