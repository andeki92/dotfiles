# pi

The [Pi coding agent](https://pi.dev), sandboxed by
[pi-sandbox](https://github.com/andeki92/pi-sandbox): file and shell tools run
in a Gondolin micro-VM, host-side tools are default-deny, and credentials stay
on the host. How the sandbox works, and what it doesn't protect, is in that
repo's README. This package holds only this repo's choices.

```text
config/pi/
├── .config/pi-sandbox/sandbox.toml   # the policy (stowed): repos, host tools, 1st bridge
└── setup/                            # not stowed; scripts/pi-setup.sh installs it
    ├── packages.json                 # extra Pi packages, pinned
    ├── AGENTS.md                     # ~/.pi/agent/AGENTS.md
    └── prompts/                      # ~/.pi/agent/prompts/
```

## Setup

`scripts/bootstrap.sh` runs `scripts/pi-setup.sh` for the `agents` role:

1. Checks out pi-sandbox at the release pinned in `PI_SANDBOX_REF`, into
   `~/.pi/agent/git/github.com/andeki92/pi-sandbox`, where Pi manages it.
2. Runs `pi-sandbox bootstrap --packages setup/packages.json`. This installs
   the latest Pi, the sandbox, the launcher and the guest image.
3. Turns codemode on and analytics off, and links `AGENTS.md` and the prompts.
4. Installs herdr's Pi integration.

Then `pi-sandbox verify` checks the whole thing against a real VM.

To update pi-sandbox, bump `PI_SANDBOX_REF` and re-run `scripts/pi-setup.sh`.
Its release tags can't be moved or deleted, so a ref always names the same
code. Pi itself follows upstream: run `pi update` when it says a release is
out.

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

`pi-unsafe` runs Pi without the VM (`PI_SANDBOX_UNSAFE=1`) and says so in the
footer.
