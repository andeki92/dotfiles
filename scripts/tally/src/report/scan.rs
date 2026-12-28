//! What a report needs from one transcript, read a line at a time.
//!
//! A transcript is Claude Code's own file and its shape moves between
//! versions, so every field is optional and a line that doesn't read is
//! counted, not fatal. No conversation text leaves here, only the first line
//! of a failure or a refusal, shortened (see [`super::text::gist`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use memchr::memmem;
use serde::Deserialize;
use serde_json::Value;

use super::command::{self, Call};
use super::text;
use crate::history::{Source, Tokens};

/// The time a report covers, in seconds since the epoch: from, up to but not to.
#[derive(Debug, Clone, Copy)]
pub struct Span {
    pub from: i64,
    pub to: i64,
}

impl Span {
    pub fn holds(&self, t: i64) -> bool {
        (self.from..self.to).contains(&t)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Usage {
    #[serde(deserialize_with = "count")]
    pub input_tokens: u64,
    #[serde(deserialize_with = "count")]
    pub cache_creation_input_tokens: u64,
    #[serde(deserialize_with = "count")]
    pub cache_read_input_tokens: u64,
    #[serde(deserialize_with = "count")]
    pub output_tokens: u64,
    pub cache_creation: Option<CacheCreation>,
    /// The requests behind one reply. The advisor's are listed here and left
    /// out of the totals above.
    pub iterations: Option<Vec<Iteration>>,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct CacheCreation {
    #[serde(deserialize_with = "count")]
    pub ephemeral_5m_input_tokens: u64,
    #[serde(deserialize_with = "count")]
    pub ephemeral_1h_input_tokens: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Iteration {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub model: Option<String>,
    #[serde(flatten)]
    pub usage: Counts,
}

/// [`Usage`] without its iterations, which don't nest.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Counts {
    #[serde(deserialize_with = "count")]
    input_tokens: u64,
    #[serde(deserialize_with = "count")]
    cache_creation_input_tokens: u64,
    #[serde(deserialize_with = "count")]
    cache_read_input_tokens: u64,
    #[serde(deserialize_with = "count")]
    output_tokens: u64,
    cache_creation: Option<CacheCreation>,
}

impl From<Counts> for Usage {
    fn from(t: Counts) -> Self {
        Usage {
            input_tokens: t.input_tokens,
            cache_creation_input_tokens: t.cache_creation_input_tokens,
            cache_read_input_tokens: t.cache_read_input_tokens,
            output_tokens: t.output_tokens,
            cache_creation: t.cache_creation,
            iterations: None,
        }
    }
}

/// A token count, `null` where there is none.
fn count<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(Option::<u64>::deserialize(d)?.unwrap_or(0))
}

impl Usage {
    pub fn tokens(&self) -> Tokens {
        let (write_5m, write_1h) = match &self.cache_creation {
            Some(c) if c.ephemeral_5m_input_tokens + c.ephemeral_1h_input_tokens > 0 => {
                (c.ephemeral_5m_input_tokens, c.ephemeral_1h_input_tokens)
            }
            _ => (self.cache_creation_input_tokens, 0),
        };
        Tokens {
            input: self.input_tokens,
            write_5m,
            write_1h,
            read: self.cache_read_input_tokens,
            output: self.output_tokens,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    subtype: Option<String>,
    timestamp: Option<String>,
    uuid: Option<String>,
    session_id: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    is_sidechain: Option<bool>,
    attribution_agent: Option<String>,
    attribution_skill: Option<String>,
    tool_denial_kind: Option<String>,
    message: Option<Message>,
    compact_metadata: Option<Compact>,
    quota_limits: Option<Quota>,
    #[serde(rename = "totalCostUSD")]
    total_cost_usd: Option<f64>,
    /// Milliseconds.
    start_time: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
    content: Option<Content>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Blocks(Vec<Block>),
    Other(serde::de::IgnoredAny),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Block {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    name: Option<String>,
    input: Option<ToolInput>,
    tool_use_id: Option<String>,
    is_error: Option<bool>,
    text: Option<String>,
    content: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct ToolInput {
    pub command: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Compact {
    pre_tokens: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Quota {
    status: Option<String>,
    rate_limit_type: Option<String>,
    resets_at: Option<i64>,
}

/// Where a line was written from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct At {
    pub t: i64,
    pub session: String,
    pub project: String,
    /// The issue its branch or worktree is named after, as `#123`.
    pub issue: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub id: String,
    pub at: At,
    pub skill: Option<String>,
    pub model: String,
    pub tokens: Tokens,
    /// What it cost, where that was written down with it.
    pub usd: Option<f64>,
    /// Each call to the advisor: its model and tokens, which the reply's
    /// own leave out.
    pub advice: Vec<(String, Tokens)>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// A permission rule, a hook or auto mode said no.
    Refused,
    /// It ran and went wrong.
    Failed,
    /// A test, lint or build said no: what it is for.
    Check,
    /// A nonzero exit that is an answer, such as grep finding nothing.
    Answer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Miss {
    pub id: String,
    pub at: At,
    pub outcome: Outcome,
    /// The tool, or for a shell command its program and subcommand.
    pub what: String,
    pub why: String,
    pub skill: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Compaction {
    pub id: String,
    pub at: At,
    pub tokens: u64,
}

/// A subagent, from its transcript's name and the file beside it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Agent {
    pub id: String,
    pub kind: Option<String>,
    pub parent: Option<String>,
    pub worktree_branch: Option<String>,
    pub description: String,
    /// How its first prompt opens.
    pub prompt: String,
}

#[derive(Debug, Default)]
pub struct Facts {
    pub source: Source,
    pub agent: Option<Agent>,
    pub replies: Vec<Reply>,
    pub misses: Vec<Miss>,
    pub compactions: Vec<Compaction>,
    /// Claude Code's own total for a session: its id, start and dollars.
    pub recorded: Vec<(String, i64, f64)>,
    /// Plan windows that turned a request away: when, which, and its reset.
    pub limited: Vec<(i64, String, i64)>,
    pub unread: usize,
}

/// How much of a subagent's first prompt may name its issue.
pub(super) const PROMPT: usize = 1500;

/// Where pi-subagents puts copies of sessions kept elsewhere.
const COPIES: &str = "subagent-artifacts";

/// The transcripts under `root` written to since `from`, in a fixed order.
pub fn transcripts(root: &Path, from: i64) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if entry.file_name() != COPIES {
                    dirs.push(path);
                }
            } else if kind.is_file()
                && path.extension().is_some_and(|e| e == "jsonl")
                && modified(&entry).is_some_and(|t| t >= from)
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn modified(entry: &std::fs::DirEntry) -> Option<i64> {
    let t = entry.metadata().ok()?.modified().ok()?;
    let t = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(t.as_secs()).ok()
}

pub fn read(path: &Path, span: Span) -> Facts {
    let mut facts = Facts {
        agent: agent(path),
        ..Facts::default()
    };
    let Ok(file) = File::open(path) else {
        return facts;
    };
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut scan = Scan::default();
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => scan.feed(&line, span, &mut facts),
        }
    }
    facts.replies = scan.replies;
    facts
}

/// `agent-<id>.jsonl` is a subagent's, with what it was started as in
/// `agent-<id>.meta.json`.
fn agent(path: &Path) -> Option<Agent> {
    #[derive(Default, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Meta {
        agent_type: Option<String>,
        description: Option<String>,
        parent_agent_id: Option<String>,
        worktree_branch: Option<String>,
    }
    let id = path.file_stem()?.to_str()?.strip_prefix("agent-")?;
    let meta: Meta = std::fs::read(path.with_extension("meta.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    Some(Agent {
        id: id.into(),
        kind: meta.agent_type,
        parent: meta.parent_agent_id,
        worktree_branch: meta.worktree_branch,
        description: meta.description.unwrap_or_default(),
        prompt: String::new(),
    })
}

#[derive(Default)]
struct Scan {
    replies: Vec<Reply>,
    /// Where each reply is in `replies`: one is written as several lines, its
    /// usage growing, and the last has it whole.
    index: HashMap<String, usize>,
    /// Replies that began before the span, and may have lines in it.
    before: HashSet<String>,
    /// Each tool call by its id, for the result that names only that.
    calls: HashMap<String, Call>,
    prompted: bool,
}

impl Scan {
    fn feed(&mut self, line: &[u8], span: Span, facts: &mut Facts) {
        // Most of a transcript's bytes are records of requests and data
        // flow, with nothing here to read.
        let has = |s: &str| memmem::find(line, s.as_bytes()).is_some();
        if !(has("\"message\":") || has("\"compactMetadata\"") || has("\"totalCostUSD\"")) {
            return;
        }
        let line: Line = match serde_json::from_slice(line) {
            Ok(l) => l,
            Err(_) => {
                facts.unread += 1;
                return;
            }
        };
        if line.kind.as_deref() == Some("cost-state") {
            if let (Some(id), Some(usd)) = (line.session_id, line.total_cost_usd) {
                let start = line.start_time.unwrap_or(0.0) / 1000.0;
                facts.recorded.push((id, start as i64, usd));
            }
            return;
        }
        let t = line
            .timestamp
            .as_deref()
            .and_then(|t| t.parse::<Timestamp>().ok())
            .map_or(i64::MIN, Timestamp::as_second);
        let at = At {
            t,
            session: line.session_id.clone().unwrap_or_default(),
            project: project(line.cwd.as_deref().unwrap_or("")),
            issue: place(line.git_branch.as_deref(), line.cwd.as_deref()),
        };
        let inside = span.holds(t);
        if inside
            && line.subtype.as_deref() == Some("compact_boundary")
            && let Some(id) = &line.uuid
        {
            facts.compactions.push(Compaction {
                id: id.clone(),
                at: at.clone(),
                tokens: line
                    .compact_metadata
                    .as_ref()
                    .and_then(|c| c.pre_tokens)
                    .unwrap_or(0),
            });
        }
        if inside
            && let Some(q) = &line.quota_limits
            && q.status.as_deref() == Some("rejected")
            && let (Some(kind), Some(reset)) = (&q.rate_limit_type, q.resets_at)
        {
            facts.limited.push((t, kind.clone(), reset));
        }
        if let Some(agent) = &mut facts.agent
            && agent.kind.is_none()
        {
            agent.kind.clone_from(&line.attribution_agent);
        }
        let Some(message) = line.message else { return };
        if line.kind.as_deref() == Some("user")
            && line.is_sidechain == Some(true)
            && !self.prompted
            && let Some(agent) = &mut facts.agent
        {
            self.prompted = true;
            agent.prompt = opening(message.content.as_ref());
        }
        let blocks = match message.content {
            Some(Content::Blocks(b)) => b,
            _ => Vec::new(),
        };
        for block in blocks {
            match block.kind.as_deref() {
                Some("tool_use") => self.call(block, line.attribution_skill.clone()),
                Some("tool_result") if inside && block.is_error == Some(true) => {
                    let denial = line.tool_denial_kind.as_deref();
                    facts.misses.extend(self.miss(block, denial, &at));
                }
                _ => {}
            }
        }
        if let (Some(id), Some(model), Some(usage)) = (message.id, message.model, message.usage) {
            if t < span.from {
                self.before.insert(id);
            } else if inside && !self.before.contains(&id) {
                self.reply(id, model, usage, line.attribution_skill, at);
            }
        }
    }

    fn call(&mut self, block: Block, skill: Option<String>) {
        let (Some(id), Some(name)) = (block.id, block.name) else {
            return;
        };
        let command = block.input.and_then(|i| i.command);
        let mut call = match command.as_ref().and_then(Value::as_str) {
            Some(c) if name == "Bash" => Call::shell(c),
            _ => Call::tool(name),
        };
        call.skill = skill;
        self.calls.insert(id, call);
    }

    fn miss(&self, block: Block, denial: Option<&str>, at: &At) -> Option<Miss> {
        // Esc is the person's choice, not a wasted call.
        if denial == Some("interrupted") {
            return None;
        }
        let id = block.tool_use_id?;
        let call = match self.calls.get(&id) {
            Some(call) => call.clone(),
            None => Call::tool("?".into()),
        };
        let said = match block.content {
            Some(Value::String(s)) => s,
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|p| p.get("text")?.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if said.trim() == "Interrupted" {
            return None;
        }
        let (outcome, why) = if denial.is_some() {
            (Outcome::Refused, text::refusal(&said))
        } else {
            let (exit, rest) = text::exit_code(&said);
            let why = match (text::failure(rest), exit) {
                (why, Some(exit)) if why.is_empty() => format!("exit {exit}, no output"),
                (why, _) => why,
            };
            (command::outcome(&call, exit, rest), why)
        };
        Some(Miss {
            id,
            at: at.clone(),
            outcome,
            what: call.what,
            why,
            skill: call.skill,
        })
    }

    fn reply(&mut self, id: String, model: String, usage: Usage, skill: Option<String>, at: At) {
        // Written by Claude Code itself, with no request behind it.
        if model == "<synthetic>" {
            return;
        }
        let tokens = usage.tokens();
        let advice = usage
            .iterations
            .into_iter()
            .flatten()
            .filter(|i| i.kind.as_deref() == Some("advisor_message"))
            .map(|i| (i.model.unwrap_or_default(), Usage::from(i.usage).tokens()))
            .collect();
        let reply = Reply {
            id: id.clone(),
            at,
            skill,
            model,
            tokens,
            usd: None,
            advice,
        };
        match self.index.get(&id) {
            // Its day is the one it began on, however late its last line.
            Some(&i) => {
                let began = std::mem::take(&mut self.replies[i].at);
                self.replies[i] = Reply { at: began, ..reply };
            }
            None => {
                self.index.insert(id, self.replies.len());
                self.replies.push(reply);
            }
        }
    }
}

fn opening(content: Option<&Content>) -> String {
    let text = match content {
        Some(Content::Text(s)) => s.clone(),
        Some(Content::Blocks(b)) => b
            .iter()
            .filter_map(|b| b.text.as_deref())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    text.chars().take(PROMPT).collect()
}

/// Where a checkout's throwaway work goes, and clones of other repositories.
const SCRATCH: &str = "/.scratch/";
const CLONES: &str = "/.scratch/repos/";

/// Where worktrees are kept in a repository, by one tool or another.
const WORKTREES: [&str; 3] = ["/.claude/worktrees/", "/.worktrees/", "/worktrees/"];

/// `cwd` as the repository and what follows in its folder of worktrees.
fn worktree(cwd: &str) -> Option<(&str, &str)> {
    WORKTREES.iter().find_map(|w| cwd.split_once(w))
}

/// The repository's folder, for a worktree of it too, and for a folder in it
/// while that is still on disk. What is done in its scratch folder is done
/// for it, in a clone of another repository as well.
pub(super) fn project(cwd: &str) -> String {
    thread_local! {
        static KNOWN: RefCell<HashMap<String, String>> = RefCell::default();
    }
    if let Some(name) = KNOWN.with_borrow(|k| k.get(cwd).cloned()) {
        return name;
    }
    let root = cwd.split(SCRATCH).next().unwrap_or(cwd);
    let root = worktree(root).map_or(root, |(repo, _)| repo);
    let root = Path::new(root);
    let repo = root.ancestors().find(|p| p.join(".git").is_dir());
    let name = repo.unwrap_or(root).file_name();
    let name = name.map_or("?".into(), |n| n.to_string_lossy().into_owned());
    KNOWN.with_borrow_mut(|k| k.insert(cwd.into(), name.clone()));
    name
}

/// The issue a branch, or else a worktree's folder, is named after. A
/// clone's branches are named after the other repository's.
pub(super) fn place(branch: Option<&str>, cwd: Option<&str>) -> Option<String> {
    if cwd.is_some_and(|c| c.contains(CLONES)) {
        return None;
    }
    let folder = cwd
        .and_then(worktree)
        .map(|(_, rest)| rest.split('/').next().unwrap_or(""));
    branch
        .and_then(issue_of)
        .or_else(|| folder.and_then(issue_of))
}

/// `#123` from `123-flaky-tests`, also behind a prefix (`fix/123-…`,
/// `worktree-123-…`). A date is no issue.
pub fn issue_of(branch: &str) -> Option<String> {
    let name = branch.rsplit('/').next()?;
    let name = name.strip_prefix("worktree-").unwrap_or(name);
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &name[digits..];
    let dated = digits == 4 && rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
    ((1..=5).contains(&digits) && (rest.is_empty() || rest.starts_with('-')) && !dated)
        .then(|| format!("#{}", &name[..digits]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_issue_is_read_from_a_branch_name() {
        for b in [
            "123-flaky-tests",
            "fix/123-flaky",
            "worktree-123-flaky",
            "123",
        ] {
            assert_eq!(issue_of(b).as_deref(), Some("#123"), "{b}");
        }
        for b in [
            "main",
            "2026-12-28-notes",
            "123abc",
            "v2",
            "",
            "20251001-x",
            "2026økt",
        ] {
            assert_eq!(issue_of(b), None, "{b}");
        }
    }

    #[test]
    fn a_worktree_belongs_to_its_repository() {
        let cwd = "/u/code/acme/.claude/worktrees/42-login/ios";
        assert_eq!(project(cwd), "acme");
        assert_eq!(place(Some("main"), Some(cwd)).as_deref(), Some("#42"));
        let clone = "/u/code/acme/.scratch/repos/other/.claude/worktrees/7-cart";
        assert_eq!(project(clone), "acme");
        assert_eq!(place(Some("7-cart"), Some(clone)), None);
        assert_eq!(project("/u/code/acme/worktrees/42-cart/docs"), "acme");
        assert_eq!(project("/u/code/acme/.worktrees/42"), "acme");
        assert_eq!(project("/u/code/acme/"), "acme");
        assert_eq!(project(""), "?");
    }
}
