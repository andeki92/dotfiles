//! The tasks as `1st` reads them from GitHub, GitLab or Forgejo, and the copy
//! of them kept here, so the page is there before the forge has answered.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use jiff::Timestamp;
use serde::{Deserialize, Deserializer, Serialize};

use crate::project::Project;
use crate::tasks::{Blocker, State, Task};
use crate::text::plain;

/// What was read, and when.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Copy {
    pub at: Timestamp,
    pub tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct List {
    issues: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    number: u32,
    title: String,
    state: State,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    assignees: Vec<String>,
    #[serde(default)]
    blockers: Vec<Blocker>,
    url: String,
    /// Absent before `1st` listed it, and null where there is none.
    #[serde(default, deserialize_with = "given")]
    parent: Option<Option<u32>>,
    #[serde(default)]
    cleared: Vec<Blocker>,
    #[serde(default)]
    closed: Option<Timestamp>,
}

fn given<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<u32>>, D::Error> {
    Option::deserialize(d).map(Some)
}

/// A task as its own page has it.
#[derive(Clone, Debug, Deserialize)]
pub struct Detail {
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    parent: Option<u32>,
    #[serde(default)]
    blockers: Vec<Blocker>,
}

/// Every task of `project`. `before` is what was known of them.
pub fn list(project: &Project, before: &[Task]) -> Result<Vec<Task>, String> {
    let out = first(project, &["issue", "list", "--state", "all", "--json"])?;
    let (mut tasks, whole) = parse(&out)?;
    if !whole {
        fill(&mut tasks, before, |n| detail(project, n).ok());
    }
    Ok(tasks)
}

pub fn detail(project: &Project, number: u32) -> Result<Detail, String> {
    let out = first(project, &["issue", "view", &number.to_string(), "--json"])?;
    let mut detail: Detail = json(&out)?;
    let lines = detail.body.lines().map(plain);
    detail.body = lines.collect::<Vec<_>>().join("\n");
    Ok(detail)
}

/// The tasks in what `1st issue list` printed, and whether it says which epic
/// each is part of.
fn parse(out: &str) -> Result<(Vec<Task>, bool), String> {
    let list: List = json(out)?;
    let whole = list.issues.iter().all(|r| r.parent.is_some());
    let task = |r: Row| Task {
        number: r.number,
        title: plain(&r.title),
        state: r.state,
        labels: r.labels,
        assignees: r.assignees,
        parent: r.parent.flatten().filter(|p| *p != r.number),
        needs: r.blockers.into_iter().chain(r.cleared).collect(),
        closed: r.closed,
        url: r.url,
        unsure: false,
    };
    Ok((list.issues.into_iter().map(task).collect(), whole))
}

/// `1st` up to 0.28 lists no epics. Each open task's own page has its epic,
/// which hardly ever changes, so it is asked for once.
fn fill(tasks: &mut [Task], before: &[Task], ask: impl Fn(u32) -> Option<Detail> + Sync) {
    let known = before.iter().filter(|t| !t.unsure);
    let known: HashMap<u32, &Task> = known.map(|t| (t.number, t)).collect();
    let mut new = Vec::new();
    for t in tasks.iter_mut() {
        if let Some(k) = known.get(&t.number) {
            t.parent = k.parent;
            let held = |b: &Blocker| t.needs.iter().any(|n| n.name == b.name);
            let gone: Vec<Blocker> = k.needs.iter().filter(|b| !held(b)).cloned().collect();
            // The list leaves out what no longer holds it back.
            t.needs.extend(gone.into_iter().map(|b| Blocker {
                state: State::Done,
                foreign: false,
                ..b
            }));
        } else if t.state == State::Open {
            new.push(Mutex::new(t));
        }
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(task) = new.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut task = task.lock().unwrap_or_else(|e| e.into_inner());
                    match ask(task.number) {
                        Some(d) => {
                            task.parent = d.parent.filter(|p| *p != task.number);
                            task.needs = d.blockers;
                        }
                        None => task.unsure = true,
                    }
                }
            });
        }
    });
}

/// The line that holds it: `1st` may say what to do next on another.
fn json<T: for<'a> Deserialize<'a>>(out: &str) -> Result<T, String> {
    let line = out.lines().find(|l| l.starts_with('{'));
    let line = line.ok_or("1st printed no JSON")?;
    serde_json::from_str(line).map_err(|e| format!("1st printed something unexpected: {e}"))
}

/// What `1st` prints for `args`, run in `project`.
fn first(project: &Project, args: &[&str]) -> Result<String, String> {
    // Cargo installs both beside each other, and a pane may have no PATH to
    // find it by.
    let beside = std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("1st"));
    let program = beside.filter(|p| p.is_file()).unwrap_or("1st".into());
    let out = Command::new(program)
        .args(args)
        .current_dir(&project.root)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("1st didn't start: {e}"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let said = said.lines().map(plain).find(|l| !l.trim().is_empty());
        return Err(said.unwrap_or_else(|| format!("1st ended with {}", out.status)));
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

/// Where the copies are kept.
pub fn state() -> Option<PathBuf> {
    let own = std::env::var_os("XDG_STATE_HOME").filter(|d| !d.is_empty());
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state"));
    Some(own.map(PathBuf::from).or_else(home)?.join("grove"))
}

fn path(state: &Path, project: &Project) -> PathBuf {
    let name = project.root.to_string_lossy().replace('/', "-");
    state.join(name + ".json")
}

pub fn load(state: &Path, project: &Project) -> Option<Copy> {
    serde_json::from_slice(&fs::read(path(state, project)).ok()?).ok()
}

/// Keeps `copy`, readable by its owner alone: titles can be private.
pub fn save(state: &Path, project: &Project, copy: &Copy) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let mut dir = fs::DirBuilder::new();
    dir.recursive(true).mode(0o700).create(state)?;
    let to = path(state, project);
    let part = to.with_extension(format!("{}.part", std::process::id()));
    let mut open = fs::OpenOptions::new();
    let mut file = open
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)?;
    file.write_all(&serde_json::to_vec(copy)?)?;
    fs::rename(part, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::scratch;
    use crate::tasks::task;

    /// As 0.28 prints it.
    const OLD: &str = r##"{"version":1,"issues":[{"number":3,"state":"open","labels":["task"],"assignees":[],"blockers":[{"name":"#2","state":"open","foreign":false}],"title":"Build the wall","url":"https://example.com/3"},{"number":2,"state":"open","labels":[],"assignees":["someone"],"blockers":[],"title":"Dig","url":"https://example.com/2"}]}
next: something
"##;
    const NEW: &str = r##"{"version":1,"issues":[{"number":3,"state":"open","labels":["task"],"assignees":[],"parent":1,"blockers":[{"name":"group/other#5","state":"unknown","foreign":true}],"cleared":[{"name":"#2","state":"done","foreign":false}],"closed":null,"title":"Build\tthe wall","url":"https://example.com/3"},{"number":2,"state":"done","labels":[],"assignees":[],"parent":null,"blockers":[],"cleared":[],"closed":"2026-12-30T07:00:00Z","title":"Dig","url":"https://example.com/2"}]}"##;

    #[test]
    fn a_list_with_epics_is_read_whole() {
        let (tasks, whole) = parse(NEW).unwrap();
        assert!(whole);
        assert_eq!((tasks[0].parent, tasks[1].parent), (Some(1), None));
        let needs = tasks[0].needs.iter().map(|b| (b.number(), b.stands()));
        assert_eq!(needs.collect::<Vec<_>>(), [(None, true), (Some(2), false)]);
        assert_eq!(tasks[0].title, "Build the wall");
        assert_eq!(tasks[1].closed.unwrap().to_string(), "2026-12-30T07:00:00Z");
    }

    #[test]
    fn a_list_without_them_is_filled_from_each_page_once() {
        let (mut tasks, whole) = parse(OLD).unwrap();
        assert!(!whole);
        let asked = Mutex::new(Vec::new());
        let ask = |n| {
            asked.lock().unwrap().push(n);
            let page = r##"{"parent":1,"body":"","blockers":[{"name":"#2","state":"open"}]}"##;
            serde_json::from_str(page).ok()
        };
        fill(&mut tasks, &[task(2, Some(1), &[9])], ask);
        assert_eq!(*asked.lock().unwrap(), [3], "2 is known");
        assert_eq!((tasks[0].parent, tasks[1].parent), (Some(1), Some(1)));
        assert_eq!(tasks[1].needs[0].state, State::Done, "9 no longer stands");

        let (mut tasks, _) = parse(OLD).unwrap();
        fill(&mut tasks, &[], |_| None);
        let before = tasks.clone();
        asked.lock().unwrap().clear();
        fill(&mut tasks, &before, ask);
        assert_eq!(asked.lock().unwrap().len(), 2, "not taken for an answer");
    }

    #[test]
    fn a_copy_is_kept_for_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("forge").join("state");
        let project = Project {
            label: "orchard".into(),
            root: "/work/orchard".into(),
        };
        assert!(load(&dir, &project).is_none());
        let copy = Copy {
            at: Timestamp::UNIX_EPOCH,
            tasks: vec![task(1, None, &[2])],
        };
        save(&dir, &project, &copy).unwrap();
        assert_eq!(load(&dir, &project).unwrap().tasks, copy.tasks);
        let about = fs::metadata(path(&dir, &project)).unwrap();
        assert_eq!(about.permissions().mode() & 0o777, 0o600);
    }
}
