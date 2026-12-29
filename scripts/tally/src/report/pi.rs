//! What a report needs from one of pi's session files, as [`super::scan`]
//! does from one of Claude Code's.
//!
//! A subagent's session is in a folder named after the session that started
//! it. pi-subagents keeps a second copy of it all in `subagent-artifacts`,
//! which [`super::scan::transcripts`] passes over.
//!
//! pi writes what each reply cost beside its tokens, by a price table it keeps
//! for every provider, so those dollars are taken as they are. The summary at
//! a compaction and a call that only keeps a cache warm are paid for too, and
//! count as replies.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use jiff::Timestamp;
use memchr::memmem;
use serde::Deserialize;

use super::command::{self, Call};
use super::scan::{self, Agent, At, Compaction, Facts, Miss, Outcome, Reply, Span, ToolInput};
use super::text;
use crate::history::{Source, Tokens};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    id: Option<String>,
    timestamp: Option<String>,
    /// The session's, on its first line.
    cwd: Option<String>,
    /// What the session is called.
    name: Option<String>,
    model_id: Option<String>,
    model: Option<String>,
    tokens_before: Option<u64>,
    usage: Option<Usage>,
    message: Option<Message>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Message {
    role: String,
    content: Option<Content>,
    model: Option<String>,
    usage: Option<Usage>,
    response_id: Option<String>,
    /// When it began, in milliseconds; the line's own is when it was over.
    timestamp: Option<f64>,
    tool_call_id: Option<String>,
    tool_name: Option<String>,
    is_error: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Parts(Vec<Part>),
    Other(serde::de::IgnoredAny),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Part {
    #[serde(rename = "type")]
    kind: Option<String>,
    text: Option<String>,
    id: Option<String>,
    name: Option<String>,
    arguments: Option<ToolInput>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Usage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    /// The part of `cache_write` kept for an hour.
    cache_write_1h: Option<u64>,
    cost: Option<Cost>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Cost {
    total: Option<f64>,
}

impl Usage {
    fn tokens(&self) -> Tokens {
        let hour = self.cache_write_1h.unwrap_or(0).min(self.cache_write);
        Tokens {
            input: self.input,
            write_5m: self.cache_write - hour,
            write_1h: hour,
            read: self.cache_read,
            output: self.output,
        }
    }
}

impl Content {
    fn text(&self) -> String {
        match self {
            Content::Text(t) => t.clone(),
            Content::Parts(parts) => parts
                .iter()
                .filter_map(|p| p.text.as_deref())
                .collect::<Vec<_>>()
                .join("\n"),
            Content::Other(_) => String::new(),
        }
    }
}

pub fn read(path: &Path, span: Span) -> Facts {
    let parent = parent(path);
    let mut facts = Facts {
        source: Source::Pi,
        ..Facts::default()
    };
    let Ok(file) = File::open(path) else {
        return facts;
    };
    let mut scan = Scan {
        at: At {
            session: parent.clone().unwrap_or_default(),
            ..At::default()
        },
        agent: parent.map(|_| Agent::default()),
        ..Scan::default()
    };
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => scan.feed(&line, span, &mut facts),
        }
    }
    facts.agent = scan.agent;
    facts
}

/// The session a subagent's is kept under: `…/<time>_<session>/<run>/run-0/`.
fn parent(path: &Path) -> Option<String> {
    let folders = path.parent()?.ancestors();
    folders
        .filter_map(|f| f.file_name()?.to_str()?.split_once("Z_"))
        .map(|(_, session)| session.to_owned())
        .last()
}

#[derive(Default)]
struct Scan {
    /// Where the session runs. It has one folder from start to end.
    at: At,
    agent: Option<Agent>,
    model: String,
    calls: HashMap<String, Call>,
}

impl Scan {
    fn feed(&mut self, line: &[u8], span: Span, facts: &mut Facts) {
        // What extensions keep, and results that went well, are most of it.
        let has = |s: &str| memmem::find(line, s.as_bytes()).is_some();
        if line.starts_with(b"{\"type\":\"custom")
            || has("\"role\":\"toolResult\"") && !has("\"isError\":true")
        {
            return;
        }
        let line: Line = match serde_json::from_slice(line) {
            Ok(l) => l,
            Err(_) => {
                facts.unread += 1;
                return;
            }
        };
        let written = line
            .timestamp
            .as_deref()
            .and_then(|t| t.parse::<Timestamp>().ok())
            .map_or(i64::MIN, Timestamp::as_second);
        // A line's own id is short and says little outside its file. With its
        // time it is the same line in a copy, as a forked session opens with.
        let key = format!(
            "{} {}",
            line.timestamp.as_deref().unwrap_or(""),
            line.id.as_deref().unwrap_or("")
        );
        match line.kind.as_str() {
            "session" => self.begin(line.id, line.cwd.as_deref()),
            "session_info" => {
                if let (Some(agent), Some(name)) = (&mut self.agent, &line.name)
                    && agent.kind.is_none()
                {
                    agent.kind = kind(name);
                }
            }
            "model_change" => self.model = line.model_id.unwrap_or_default(),
            "usage" | "compaction" | "branch_summary" => {
                if line.kind == "compaction" && span.holds(written) {
                    facts.compactions.push(Compaction {
                        id: format!("{key} compaction"),
                        at: self.at(written),
                        tokens: line.tokens_before.unwrap_or(0),
                    });
                }
                if let Some(usage) = line.usage {
                    let model = line.model.unwrap_or_else(|| self.model.clone());
                    self.reply(key, model, &usage, written, span, facts);
                }
            }
            "message" => {
                if let Some(message) = line.message {
                    self.message(message, key, written, span, facts);
                }
            }
            _ => {}
        }
    }

    fn begin(&mut self, id: Option<String>, cwd: Option<&str>) {
        self.at.project = scan::project(cwd.unwrap_or(""));
        self.at.issue = scan::place(None, cwd);
        match &mut self.agent {
            Some(agent) => agent.id = id.unwrap_or_default(),
            None => self.at.session = id.unwrap_or_default(),
        }
    }

    fn at(&self, t: i64) -> At {
        At {
            t,
            ..self.at.clone()
        }
    }

    fn message(&mut self, m: Message, key: String, written: i64, span: Span, facts: &mut Facts) {
        match m.role.as_str() {
            "user" => {
                if let (Some(agent), Some(content)) = (&mut self.agent, &m.content)
                    && agent.description.is_empty()
                {
                    let task = content.text();
                    let task = task_of(&task);
                    agent.description = opening(task).to_owned();
                    agent.prompt = task.chars().take(scan::PROMPT).collect();
                    // Most are started as a plain worker, whatever the task.
                    if agent.kind.as_deref().is_none_or(|k| k == "worker")
                        && asks_for_review(&agent.description)
                    {
                        agent.kind = Some("reviewer".into());
                    }
                }
            }
            "assistant" => {
                if let Some(Content::Parts(parts)) = m.content {
                    for part in parts {
                        self.call(part);
                    }
                }
                if let Some(model) = m.model {
                    self.model = model;
                }
                if let Some(usage) = m.usage {
                    let began = m.timestamp.map_or(written, |ms| (ms / 1000.0) as i64);
                    let id = m.response_id.unwrap_or(key);
                    self.reply(id, self.model.clone(), &usage, began, span, facts);
                }
            }
            "toolResult" if m.is_error && span.holds(written) => {
                let said = m.content.as_ref().map(Content::text).unwrap_or_default();
                let call = m.tool_call_id.and_then(|id| self.calls.get(&id).cloned());
                let call =
                    call.unwrap_or_else(|| Call::tool(m.tool_name.unwrap_or_else(|| "?".into())));
                if let Some((outcome, why)) = wrong(&call, &said) {
                    facts.misses.push(Miss {
                        id: key,
                        at: self.at(written),
                        outcome,
                        what: call.what,
                        why,
                        skill: None,
                    });
                }
            }
            _ => {}
        }
    }

    fn call(&mut self, part: Part) {
        if part.kind.as_deref() != Some("toolCall") {
            return;
        }
        let (Some(id), Some(name)) = (part.id, part.name) else {
            return;
        };
        let command = part.arguments.and_then(|a| a.command);
        let call = match command.as_ref().and_then(|c| c.as_str()) {
            Some(c) if name == "bash" => Call::shell(c),
            _ => Call::tool(name),
        };
        self.calls.insert(id, call);
    }

    fn reply(
        &self,
        id: String,
        model: String,
        usage: &Usage,
        t: i64,
        span: Span,
        facts: &mut Facts,
    ) {
        let tokens = usage.tokens();
        // One that failed or was stopped before it began.
        if !span.holds(t) || tokens == Tokens::default() {
            return;
        }
        facts.replies.push(Reply {
            id,
            at: self.at(t),
            skill: None,
            model,
            tokens,
            usd: usage.cost.as_ref().and_then(|c| c.total),
            advice: Vec::new(),
        });
    }
}

/// `worker` from `subagent-worker-<run>-1`, as pi-subagents names a session.
fn kind(name: &str) -> Option<String> {
    let rest = name.strip_prefix("subagent-")?;
    // The run is a UUID: five parts, and the child's number after them.
    let parts: Vec<&str> = rest.split('-').collect();
    let kind = parts.len().checked_sub(6).filter(|n| *n > 0)?;
    Some(parts[..kind].join("-"))
}

/// A subagent's task without what pi-subagents puts before it:
/// `Task: [Read from: …] `.
fn task_of(prompt: &str) -> &str {
    let task = prompt.trim_start();
    let task = task.strip_prefix("Task:").unwrap_or(task).trim_start();
    match task.strip_prefix("[Read from:") {
        Some(rest) => rest.split_once(']').map_or(task, |(_, t)| t.trim_start()),
        None => task,
    }
}

/// The first sentence, which says what the task is about; the ones after it
/// name what else to read.
fn opening(task: &str) -> &str {
    let line = task.lines().next().unwrap_or("");
    let line = line.split_once(". ").map_or(line, |(first, _)| first);
    line.char_indices()
        .nth(300)
        .map_or(line, |(i, _)| &line[..i])
}

/// Whether a task is to review something: it says so before it says what.
fn asks_for_review(opening: &str) -> bool {
    let names = |w: &str| {
        w.strip_prefix(['#', '!'])
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
    };
    let mut words = opening
        .split_whitespace()
        .take_while(|w| !names(w.trim_start_matches(['(', '"'])))
        .flat_map(|w| w.split('/'))
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .peekable();
    let mends = ["fix", "address", "resolve", "apply", "build", "continue"];
    if words.peek().is_none_or(|w| mends.contains(&w.as_str())) {
        return false;
    }
    words.any(|w| {
        matches!(
            w.as_str(),
            "review" | "reviewer" | "recheck" | "re-check" | "re-review"
        )
    })
}

/// How a call that ended in an error went, and why. `None` when a person
/// stopped it.
fn wrong(call: &Call, said: &str) -> Option<(Outcome, String)> {
    let said = said.trim_end();
    let (rest, last) = said.rsplit_once('\n').unwrap_or(("", said));
    if last == "Command aborted" || last == "Operation aborted" {
        return None;
    }
    if said.contains("Blocked by pi-sandbox") {
        return Some((Outcome::Refused, text::refusal(said)));
    }
    if last.starts_with("Command timed out") {
        return Some((Outcome::Failed, text::failure(last)));
    }
    if let Some(exit) = last.strip_prefix("Command exited with code ") {
        let exit = exit.trim().parse().ok();
        let why = match (text::failure(rest), exit) {
            (why, Some(exit)) if why.is_empty() => format!("exit {exit}, no output"),
            (why, _) => why,
        };
        return Some((command::outcome(call, exit, rest), why));
    }
    // A script that calls tools says how far it got, then what stopped it.
    let said = said.split_once("Script error:").map_or(said, |(_, e)| e);
    Some((command::outcome(call, None, said), text::failure(said)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subagent_is_known_by_its_folder_and_its_name() {
        let own = "/s/--u-shop--/2026-01-01T10-00-00-000Z_01a2.jsonl";
        assert_eq!(parent(Path::new(own)), None);
        let sub = "/s/--u-shop--/2026-01-01T10-00-00-000Z_01a2/77aa/run-0/session.jsonl";
        assert_eq!(parent(Path::new(sub)).as_deref(), Some("01a2"));
        let name = "subagent-code-scout-0a1b2c3d-1111-4222-8333-444455556666-1";
        assert_eq!(kind(name).as_deref(), Some("code-scout"));
        assert_eq!(kind("a name a person gave"), None);
    }

    #[test]
    fn a_task_says_first_what_it_is_about() {
        let task = task_of("Task: [Read from: /u/shop/context.md] Review !45 now. Read #7 too.");
        assert_eq!(opening(task), "Review !45 now");
        assert_eq!(opening(task_of("Build #12\nthen #13")), "Build #12");
    }

    #[test]
    fn a_review_is_told_from_work_that_mentions_one() {
        for t in [
            "Review !45",
            "Independent technical recheck !45 at abc",
            "Safety/rules review only !45",
            "Act as a fresh reviewer of #12",
        ] {
            assert!(asks_for_review(t), "{t}");
        }
        for t in [
            "Build #12 on the reviewed !45",
            "Continue !45 through review",
            "Fix review findings on !45",
            "Owner asks for !45 to go through review",
            "",
        ] {
            assert!(!asks_for_review(t), "{t}");
        }
    }

    #[test]
    fn each_way_to_go_wrong_is_read_as_what_it_was() {
        let grep = Call::shell("grep x y");
        assert_eq!(
            wrong(&grep, "\n\nCommand exited with code 1").map(|w| w.0),
            Some(Outcome::Answer)
        );
        let git = Call::shell("git status");
        assert_eq!(
            wrong(&git, "fatal: not a repo\n\nCommand exited with code 128"),
            Some((Outcome::Failed, "fatal: not a repo".into()))
        );
        assert_eq!(wrong(&git, "half\n\nCommand aborted"), None);
        assert_eq!(
            wrong(&git, "x\nCommand timed out after 30 seconds"),
            Some((Outcome::Failed, "Command timed out after N seconds".into()))
        );
        let script = Call::tool("codemode".into());
        let said = "Script failed\nWall time 0.0 seconds\nOutput:\n\nScript error:\nSyntaxError: \
                    Unexpected string\n    at codemode.js:1:81\n\nNo tool calls were made.";
        assert_eq!(
            wrong(&script, said),
            Some((Outcome::Failed, "SyntaxError: Unexpected string".into()))
        );
        let said = "Blocked by pi-sandbox: the user declined running \"x\" on the host.";
        assert_eq!(wrong(&script, said).map(|w| w.0), Some(Outcome::Refused));
    }
}
