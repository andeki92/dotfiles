# Global Agent Instructions

## Build and test conventions
- Read existing repo docs (`README.md`, `AGENTS.md`, `Taskfile.yml`, `Makefile`) and follow the repository's own toolchain, formatting, and test commands before editing.
- Keep changes minimal, scoped to the request, and verified by running the relevant unit tests and linters before finishing.
- Never hardcode personal usernames, absolute home paths, or machine-local state in tracked files.
- Never commit secrets, tokens, kubeconfigs, or cloud credentials.

## Git and the forge
- Use `1st` for forge work when it is available: `1st commit check --file <msg>` before committing, `1st pr ...` for pull requests, `1st issue ...` for issues. In the sandbox it runs on the host, from inside the project.
- Use `jira` when it is available in the sandbox (`jira list`, `jira view <KEY>`, `jira create`, `jira comment <KEY>`, `jira types`, `jira me`). It runs on the host, hard-scoped to the configured Jira project.
