# Homebrew

`.config/homebrew/Brewfile` is stowed to `~/.config/homebrew/Brewfile`, the file
`brew bundle --global` reads. It lists, in order, what every machine gets, what
macOS gets (`if OS.mac?`), and what each role adds (`if role?("<role>")`,
reading `~/.config/dotfiles/roles`; see the root README).

## What belongs here

Homebrew installs what it keeps current: CLI formulae and the few apps whose
casks it updates, or that update themselves. `brew upgrade` leaves a cask marked
`auto_updates` to the app's own updater unless you pass `--greedy`. An app that
falls behind its vendor's releases when Homebrew owns it, such as a browser, is
installed from the vendor instead and isn't listed. Developer tools and
runtimes come from mise (config/mise), not here.

On a machine where another account owns Homebrew, `scripts/bootstrap.sh`
prints what that account should install instead of installing it (root
README, *Homebrew another account owns*).

## Usage

```bash
brew bundle --global                  # install what this machine's roles ask for
brew bundle check --global            # anything missing?
brew bundle cleanup --global          # list what is installed but not listed
brew bundle cleanup --global --force  # remove it (after dropping a role, say)
brewdump                              # installed packages as a Brewfile, to stdout
```

Edit the Brewfile by hand. `brew bundle dump` writes a flat list without the
OS and role conditions, so `brewdump` prints one to compare against instead.
More aliases: `config/zsh/.config/zsh/eager/41-brew-aliases.zsh`.
