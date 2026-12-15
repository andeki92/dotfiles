---
name: jira
description: Read, search, create, and comment on Jira issues using the host-bridged `jira` CLI (`pi-jira`), hard-scoped to the configured Jira project. Use when the user asks to check, file, look up, or comment on Jira tickets or issues.
---

# Jira (Project-Scoped Host Gateway)

`jira` runs on the host via `pi-sandbox`'s `[host_commands.jira]` bridge (`pi-jira`). Credentials stay on the host and every operation is hard-scoped to a single configured project — cross-project keys, transitions, and deletes are rejected by design.

## Commands

```bash
# List / search issues (always scoped to the configured project)
jira list [--status "In progress"] [--assignee me|email] [--max 25] [--jql 'labels = infra'] [--json]

# Read one issue (fields, description, comments)
jira view <KEY> [--json]

# Discover valid issue types for this project before creating
jira types [--json]

# Create an issue (use `--description -` for multiline text via stdin)
jira create --summary "Concise title" --type Task [--priority Medium] [--labels a,b] [--parent <KEY>] --description - <<'EOF'
Context and acceptance criteria.
EOF

# Add a comment (use `--body -` for multiline text via stdin)
jira comment <KEY> --body - <<'EOF'
Update or findings.
EOF
```

## Guidelines

1. **Check before creating:** run `jira list` (or `--jql`) first to avoid filing duplicates, and run `jira types` if unsure which `--type` values the project accepts.
2. **Confirm writes when implicit:** if the user didn't explicitly ask to create an issue or post a comment, show the proposed title/body and confirm first.
3. **Prefer `--json` when parsing:** pass `--json` when filtering or summarizing multiple issues programmatically.
4. **Stay within scope:** never attempt to access other projects, transition statuses, or delete issues; if a status change or cross-project action is needed, tell the user to perform it in Jira directly.
