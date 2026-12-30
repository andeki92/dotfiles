//! Which tasks a Claude Code session on this machine is at. A session writes
//! to its log as it works, and each line says the branch, which is named after
//! the task.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::project::Project;
use crate::tasks::Live;

/// How long after its last word a session still counts as at work: a build or
/// a test run can take this long, and nothing is written while it does.
const QUIET: Duration = Duration::from_secs(15 * 60);

/// How much of a log's end is read. A line can hold a whole file.
const TAIL: u64 = 256 * 1024;

/// Where Claude Code keeps its logs.
pub fn logs() -> Option<PathBuf> {
    let own = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty());
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".claude"));
    Some(own.map(PathBuf::from).or_else(home)?.join("projects"))
}

/// The tasks of `project` with a session at them at `now`.
pub fn read(logs: &Path, project: &Project, now: SystemTime) -> Live {
    let checkouts = project.checkouts();
    // A folder per place a session was started in, named after its path.
    let names: Vec<String> = checkouts.iter().map(|c| folder(c)).collect();
    let mut live = Live::new();
    for dir in entries(logs) {
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        // In the checkout itself, or a folder of it.
        let ours = names.iter().any(|n| {
            let rest = name.strip_prefix(n.as_str());
            rest.is_some_and(|r| r.is_empty() || r.starts_with('-'))
        });
        if !ours {
            continue;
        }
        for at in entries(&dir) {
            // The agents a session started have logs of their own.
            let files = match at.extension() {
                Some(_) => vec![at],
                None => entries(&at.join("subagents")),
            };
            for (task, when) in files.iter().filter_map(|f| session(f, &checkouts, now)) {
                let last = live.entry(task).or_insert(when);
                *last = when.max(*last);
            }
        }
    }
    live
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(dir).into_iter().flatten().flatten();
    all.map(|e| e.path()).collect()
}

fn folder(path: &Path) -> String {
    let path = path.to_string_lossy();
    path.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The task the session with this log is at, and when it last wrote.
fn session(log: &Path, checkouts: &[PathBuf], now: SystemTime) -> Option<(u32, SystemTime)> {
    if log.extension()? != "jsonl" {
        return None;
    }
    let about = fs::metadata(log).ok()?;
    let when = about.modified().ok()?;
    if now.duration_since(when).is_ok_and(|ago| ago > QUIET) {
        return None;
    }
    let mut file = File::open(log).ok()?;
    file.seek(SeekFrom::Start(about.len().saturating_sub(TAIL)))
        .ok()?;
    let mut end = Vec::new();
    file.take(TAIL * 2).read_to_end(&mut end).ok()?;
    let end = String::from_utf8_lossy(&end);
    let line = end.lines().rev().find(|l| l.contains("\"gitBranch\":"))?;
    let cwd = PathBuf::from(last(line, "cwd")?);
    // The longest: worktrees may lie within the main checkout.
    let checkout = checkouts.iter().filter(|c| cwd.starts_with(c));
    let checkout = checkout.max_by_key(|c| c.components().count())?;
    let task = task_of(&last(line, "gitBranch")?).or_else(|| {
        // Between branches, or on one named after something else.
        let tree = *checkout != checkouts[0];
        task_of(&checkout.file_name()?.to_string_lossy()).filter(|_| tree)
    });
    Some((task?, when))
}

/// The last `key` in `line` with a text for its value.
fn last(line: &str, key: &str) -> Option<String> {
    let key = format!("\"{key}\":\"");
    let from = line.rfind(&key)? + key.len() - 1;
    let mut value = serde_json::Deserializer::from_str(&line[from..]).into_iter::<String>();
    value.next()?.ok()
}

/// 123 from `123-flaky-tests`, also behind a prefix (`fix/123-…`,
/// `worktree-123-…`). A date is no task.
fn task_of(branch: &str) -> Option<u32> {
    let name = branch.rsplit('/').next()?;
    let name = name.strip_prefix("worktree-").unwrap_or(name);
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &name[digits..];
    let dated = digits == 4 && rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
    let is = (1..=6).contains(&digits) && (rest.is_empty() || rest.starts_with('-')) && !dated;
    name[..digits].parse().ok().filter(|_| is)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::scratch;

    #[test]
    fn a_task_is_read_from_a_branch_name() {
        for b in [
            "123-flaky-tests",
            "fix/123-flaky",
            "worktree-123-flaky",
            "123",
        ] {
            assert_eq!(task_of(b), Some(123), "{b}");
        }
        for b in ["main", "2026-12-28-notes", "123abc", "v2", "", "20251001-x"] {
            assert_eq!(task_of(b), None, "{b}");
        }
    }

    #[test]
    fn a_session_is_at_the_task_its_last_line_names_and_only_in_its_own_project() {
        let dir = scratch("live");
        let root = dir.join("orchard");
        let tree = root.join(".claude/worktrees/7-wall");
        let named = root.join(".git/worktrees/7-wall");
        fs::create_dir_all(&named).unwrap();
        fs::write(named.join("gitdir"), tree.join(".git").to_str().unwrap()).unwrap();
        let logs = dir.join("logs");
        let write = |at: &Path, name: &str, lines: &[(&Path, &str)]| {
            let file = logs.join(folder(at)).join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let line = |(cwd, branch): &(&Path, &str)| {
                let cwd = cwd.display();
                format!("{{\"cwd\":\"{cwd}\",\"gitBranch\":\"{branch}\"}}\n")
            };
            let text: String = lines.iter().map(line).collect();
            fs::write(file, text + "{\"type\":\"other\"}\n").unwrap();
        };
        write(&root, "a.jsonl", &[(&root, "3-old"), (&root, "4-new")]);
        write(&root, "b.jsonl", &[(&root, "main")]);
        // One it started, in a worktree and on no branch of its own.
        write(&root, "b/subagents/agent-1.jsonl", &[(&tree, "HEAD")]);
        // A project whose name begins the same.
        let other = dir.join("orchard-two");
        write(&other, "c.jsonl", &[(&other, "9-theirs")]);
        let project = Project {
            label: "orchard".into(),
            root,
        };
        let now = SystemTime::now();
        let live = read(&logs, &project, now);
        assert_eq!(live.keys().copied().collect::<Vec<_>>(), [4, 7]);
        assert!(
            read(&logs, &project, now + QUIET * 2).is_empty(),
            "long quiet"
        );
    }
}
