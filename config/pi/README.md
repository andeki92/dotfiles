# pi

The [Pi coding agent](https://pi.dev), sandboxed by
[pi-sandbox](https://github.com/andeki92/pi-sandbox): file and shell tools run
in a Gondolin micro-VM, host-side tools are default-deny, and credentials stay
on the host. How the sandbox works, and what it doesn't protect, is in that
repo's README. This package holds only this repo's choices.

```text
config/pi/
├── .config/pi-sandbox/sandbox.toml   # the policy (stowed): repos, host tools, 1st bridge
├── .local/bin/pi-jira                # project-scoped Jira host gateway (stowed)
└── setup/                            # not stowed; scripts/pi-setup.sh installs it
    ├── packages.json                 # extra Pi packages, pinned
    ├── AGENTS.md                     # ~/.pi/agent/AGENTS.md
    ├── models.json                   # ~/.pi/agent/models.json: local models on oMLX
    ├── prompts/                      # ~/.pi/agent/prompts/
    └── skills/                       # ~/.pi/agent/skills/
```

## Setup

`scripts/bootstrap.sh` runs `scripts/pi-setup.sh` for the `agents` role:

1. Brings pi-sandbox to its latest release, in
   `~/.pi/agent/git/github.com/andeki92/pi-sandbox`, where Pi manages it. An
   install that can update itself runs `pi-sandbox upgrade`; a fresh machine,
   or an older install, gets the latest release tag checked out, once it passes
   the checks the updater makes (an annotated tag on main whose
   `package.json` version matches).
2. Runs `pi-sandbox bootstrap --packages setup/packages.json`. This installs
   the latest Pi, the sandbox, the launcher and the guest image.
3. Turns codemode on and analytics off, and links `AGENTS.md`, `models.json`
   and the prompts.
4. Installs herdr's Pi integration.

Then `pi-sandbox verify` checks the whole thing against a real VM.

From v0.4.0, pi-sandbox keeps itself on its latest release: its `pi` launcher
checks at most once an hour and installs a newer release before a session
starts, and `pi-sandbox upgrade` does it now. For an older install, re-run
`scripts/pi-setup.sh` to bring it to the latest release. This repo pins no
version, since a pin would only move a self-updated machine back. Pi itself
follows upstream: run `pi update` when it says a release is out.

## Local models

`setup/models.json` adds an `omlx` provider for models served by
[oMLX](https://github.com/jundot/omlx) on `127.0.0.1:8000`. Pi reads the API
key from `~/.omlx/settings.json` when it sends a request, so no key is stored
here. Pi lists a provider whose key is a command without running it, so
`scripts/pi-setup.sh` links the file only where that settings file exists;
re-run it after installing oMLX. Pi itself runs on the host, so the sandbox's egress policy
doesn't apply to model requests.

The model is named for its role, `local-coder`, not for a checkpoint: oMLX
serves whichever model has that alias (its per-model `model_alias` setting),
so switching models is a change in oMLX, not here.

## Policy

`sandbox.toml` is shared by every machine:

- **Repositories:** only public ones. Private repositories, and
  `use_host_auth = true`, go in `~/.config/pi-sandbox/sandbox.local.toml`
  (untracked).
- **`[tools]`:** covers the extensions in `packages.json`. Session and UI tools
  are allowed. The web tools are `ask`, because they run on the host outside
  the egress allowlist. Any other host tool, MCP included, is denied.
- **`[host_commands.1st]`:** runs `1st` on the host from inside the VM, so its
  Keychain token never enters it. `self`, `auth`, `guard` and `clone` are left
  out.
- **`pi-jira` (`~/.local/bin/pi-jira`):** optional host-side Jira Cloud
  gateway for `[host_commands.jira]` in `sandbox.local.toml`. Reads
  `~/.config/pi-sandbox/jira.env` (mode `0600`: `JIRA_SITE`, `JIRA_PROJECT`,
  `JIRA_EMAIL`, `JIRA_API_TOKEN`) and hard-scopes `list`, `view`, `create`,
  `comment`, `types` and `me` to that single project so credentials never
  enter the VM.

The shell launchers (`config/zsh/.config/zsh/eager/47-ai.zsh`) set
`PI_CLIPBOARD_OSC52=1` for both `pi` and `pi-unsafe`, so copying uses the
terminal clipboard path (including through herdr) without requiring
`wl-clipboard` or Wayland access. The outer terminal must support OSC 52.

`pi-unsafe` runs Pi without the VM (`PI_SANDBOX_UNSAFE=1`) and says so in the
footer.
