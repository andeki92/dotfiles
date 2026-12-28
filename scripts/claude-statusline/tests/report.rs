//! The report over a made-up transcript folder, laid out as Claude Code's is.

use std::fs;
use std::path::PathBuf;

use claude_statusline::history::{self, Day};
use claude_statusline::limits::Sample;
use claude_statusline::report::{Report, build, print};
use jiff::tz::TimeZone;
use serde_json::{Value, json};

/// The one day most of these report on.
const DAY: &str = "2026-01-01";
/// Its first second.
const START: i64 = 1_767_225_600;
const NOON: &str = "2026-01-01T12:00:00Z";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "claude-statusline-report-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        Folder(dir)
    }

    fn put(&self, path: &str, lines: &[Value]) -> &Self {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(path, text).unwrap();
        self
    }

    /// The history of the transcripts here, kept beside them.
    fn days(&self) -> Vec<Day> {
        history::update(&self.0.join("history"), &self.0.join("p"), &TimeZone::UTC)
    }

    fn report(&self, project: Option<&str>) -> Report {
        build(&self.days(), &[], (DAY, DAY), project, &TimeZone::UTC)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A reply of `output` million tokens by Opus 5.6, so $20 each.
fn reply(id: &str, branch: &str, output: f64) -> Value {
    json!({
        "type": "assistant", "timestamp": NOON, "sessionId": "s1",
        "cwd": "/u/code/shop", "gitBranch": branch,
        "message": {
            "id": id, "model": "claude-opus-5-6", "content": [],
            "usage": {"input_tokens": 0, "output_tokens": (output * 1e6) as u64},
        },
    })
}

fn with(mut line: Value, more: Value) -> Value {
    for (k, v) in more.as_object().unwrap() {
        line[k] = v.clone();
    }
    line
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn a_reply_written_twice_counts_once_at_its_last_usage() {
    let dir = Folder::new("dedupe");
    dir.put(
        "p/s1.jsonl",
        &[reply("m1", "main", 0.1), reply("m1", "main", 1.0)],
    );
    // A session resumed from the first opens with a copy of it.
    dir.put(
        "p/s2.jsonl",
        &[with(reply("m1", "main", 1.0), json!({"sessionId": "s2"}))],
    );
    let r = dir.report(None);
    assert_eq!((r.replies, r.sessions), (1, 1));
    assert!(close(r.value.own, 20.0), "{}", r.value.own);
}

#[test]
fn advice_is_priced_by_its_own_model_apart_from_the_reply() {
    let dir = Folder::new("advisor");
    let mut line = reply("m1", "main", 1.0);
    line["message"]["usage"]["iterations"] = json!([
        {"type": "message", "output_tokens": 1_000_000},
        {"type": "advisor_message", "model": "claude-fable-5-2", "input_tokens": 1_000_000, "output_tokens": 0},
    ]);
    dir.put("p/s1.jsonl", &[line]);
    let r = dir.report(None);
    assert!(
        close(r.value.own, 20.0) && close(r.value.advisor, 8.0),
        "{:?}",
        r.value
    );
    let names: Vec<&str> = r.models.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["claude-opus-5-6", "claude-fable-5-2"]);
}

#[test]
fn a_subagent_on_the_default_branch_counts_for_the_issue_it_was_started_for() {
    let dir = Folder::new("issue");
    let agent = |id: &str, meta: Value| {
        dir.put(&format!("p/s1/subagents/agent-{id}.meta.json"), &[meta]);
        dir.put(
            &format!("p/s1/subagents/agent-{id}.jsonl"),
            &[
                json!({"type": "user", "isSidechain": true, "timestamp": NOON, "message": {"content": "Go."}}),
                with(reply(id, "main", 1.0), json!({"isSidechain": true})),
            ],
        );
    };
    dir.put(
        "p/s1.jsonl",
        &[reply("m1", "12-cart", 1.0), reply("m2", "main", 1.0)],
    );
    agent(
        "build",
        json!({"agentType": "general-purpose", "description": "Build #12"}),
    );
    agent(
        "first",
        json!({"agentType": "workflow:reviewer", "description": "Review !40 for #12"}),
    );
    agent(
        "again",
        json!({"agentType": "workflow:reviewer", "description": "Second look at !40"}),
    );
    agent(
        "helper",
        json!({"agentType": "Explore", "description": "Find it", "parentAgentId": "build"}),
    );
    agent(
        "loose",
        json!({"agentType": "Explore", "description": "Look around"}),
    );

    let r = dir.report(None);
    assert_eq!(r.issues.len(), 1);
    let i = &r.issues[0];
    assert_eq!(
        (i.issue.as_str(), i.agents, i.reviews, i.sessions),
        ("#12", 4, 2, 1)
    );
    assert!(close(i.value.total(), 100.0), "{:?}", i.value);
    assert!(close(i.by["agent/workflow:reviewer"], 40.0));
    assert!(close(r.no_issue.total(), 40.0), "{:?}", r.no_issue);
}

#[test]
fn a_call_that_went_wrong_is_told_from_one_that_answered() {
    let dir = Folder::new("wasted");
    let mut lines = vec![reply("m1", "12-cart", 1.0)];
    let mut call = |id: &str, command: &str, said: &str, denial: Option<&str>| {
        let mut asked = reply(&format!("r{id}"), "12-cart", 0.0);
        asked["message"]["content"] =
            json!([{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}}]);
        lines.push(asked);
        lines.push(with(
            json!({
                "type": "user", "timestamp": NOON, "sessionId": "s1", "cwd": "/u/code/shop", "gitBranch": "12-cart",
                "message": {"content": [{"type": "tool_result", "tool_use_id": id, "is_error": true, "content": said}]},
            }),
            denial.map_or(json!({}), |d| json!({"toolDenialKind": d})),
        ));
    };
    call("t1", "rg nothing", "Exit code 1", None);
    call("t2", "cargo test", "Exit code 101\nfailed", None);
    call(
        "t3",
        "ls a",
        "Exit code 1\nls: /u/x/a: No such file or directory",
        None,
    );
    call(
        "t4",
        "ls b/a",
        "Exit code 1\nls: /u/y/a: No such file or directory",
        None,
    );
    call(
        "t5",
        "git push",
        "hook error: guard refused this Bash call:\nnetwork: no (hint: ask)",
        Some("permission-rule"),
    );
    call("t6", "ls", "stopped", Some("interrupted"));
    dir.put("p/s1.jsonl", &lines);

    let r = dir.report(None);
    assert_eq!((r.answers, r.checks_failed[0].count), (1, 1));
    assert_eq!(r.failed.len(), 1, "{:?}", r.failed);
    assert_eq!(
        (
            r.failed[0].count,
            r.failed[0].sessions,
            r.failed[0].what.as_str()
        ),
        (2, 1, "ls")
    );
    assert_eq!(
        (r.refused[0].what.as_str(), r.refused[0].why.as_str()),
        ("git push", "network: no")
    );
    assert_eq!((r.issues[0].failed, r.issues[0].refused), (2, 1));
}

#[test]
fn a_report_keeps_to_its_days_and_project() {
    let dir = Folder::new("span");
    dir.put(
        "p/s1.jsonl",
        &[
            with(
                reply("early", "main", 1.0),
                json!({"timestamp": "2025-12-31T23:59:59Z"}),
            ),
            reply("in", "main", 1.0),
            with(
                reply("late", "main", 1.0),
                json!({"timestamp": "2026-01-02T00:00:00Z"}),
            ),
            with(
                reply("other", "main", 1.0),
                json!({"cwd": "/u/code/blog/.claude/worktrees/x"}),
            ),
        ],
    );
    assert_eq!(dir.report(None).replies, 2);
    let r = dir.report(Some("blog"));
    assert_eq!((r.replies, r.projects[0].name.as_str()), (1, "blog"));
}

#[test]
fn what_cannot_be_priced_or_read_is_said() {
    let dir = Folder::new("unknown");
    let mut odd = reply("m1", "main", 1.0);
    odd["message"]["model"] = json!("claude-next-9");
    let mut own = reply("m2", "main", 1.0);
    own["message"]["model"] = json!("<synthetic>");
    dir.put("p/s1.jsonl", &[odd, own, json!({"message": 3})]);
    let r = dir.report(None);
    assert_eq!(
        (r.replies, r.unread_lines, r.unpriced["claude-next-9"]),
        (1, 1, 1)
    );
    let text = print::text(&r, &TimeZone::UTC);
    assert!(
        text.contains("! 1 replies by claude-next-9 have no price here"),
        "{text}"
    );
}

#[test]
fn an_empty_span_still_prints() {
    let samples = [Sample {
        t: START + 60,
        window: "five_hour".into(),
        used: 0.42,
        reset: START + 3600,
    }];
    let r = build(&[], &samples, (DAY, DAY), None, &TimeZone::UTC);
    let text = print::text(&r, &TimeZone::UTC);
    assert!(
        text.contains("five_hour  resets 2026-01-01 01:00  peak  42%"),
        "{text}"
    );
    assert!(!text.contains("NaN"), "{text}");
}

/// A reply on the first, the second or the third of January.
fn on(day: u8, id: &str, output: f64) -> Value {
    let t = format!("2026-01-0{day}T12:00:00Z");
    with(reply(id, "main", output), json!({"timestamp": t}))
}

fn total(days: &[Day]) -> f64 {
    let r = build(days, &[], (DAY, "2026-01-09"), None, &TimeZone::UTC);
    r.value.total()
}

#[test]
fn a_history_kept_day_by_day_is_the_one_read_at_once() {
    let (daily, once) = (Folder::new("daily"), Folder::new("once"));
    let lines = [on(1, "a", 1.0), on(2, "b", 0.5), on(3, "c", 2.0)];
    for n in 1..=lines.len() {
        daily.put("p/s1.jsonl", &lines[..n]);
        daily.days();
    }
    once.put("p/s1.jsonl", &lines);
    assert_eq!(daily.days(), once.days());
    assert!(close(total(&daily.days()), 70.0));
}

#[test]
fn a_reply_over_midnight_stays_on_the_day_it_began() {
    let dir = Folder::new("midnight");
    dir.put("p/s1.jsonl", &[on(1, "a", 0.1)]);
    dir.days();
    dir.put("p/s1.jsonl", &[on(1, "a", 0.1), on(2, "a", 1.0)]);
    let days = dir.days();
    assert_eq!(days.len(), 1);
    assert!(close(total(&days), 20.0), "once, at its last usage");
}

#[test]
fn a_day_outlives_its_transcripts() {
    let dir = Folder::new("outlive");
    dir.put("p/s1.jsonl", &[on(1, "a", 1.0), on(2, "b", 1.0)]);
    dir.put("p/s2.jsonl", &[on(2, "c", 1.0)]);
    assert!(close(total(&dir.days()), 60.0));
    fs::remove_file(dir.0.join("p/s1.jsonl")).unwrap();
    assert!(
        close(total(&dir.days()), 60.0),
        "the second had two replies"
    );
    dir.put("p/s2.jsonl", &[on(2, "c", 1.0), on(3, "d", 1.0)]);
    assert!(close(total(&dir.days()), 80.0), "and new days still come");
}

#[test]
fn a_damaged_day_is_read_again() {
    let dir = Folder::new("damaged");
    dir.put("p/s1.jsonl", &[on(1, "a", 1.0), on(2, "b", 1.0)]);
    dir.days();
    fs::write(dir.0.join("history/2026-01-01.json"), "{half").unwrap();
    assert!(close(total(&dir.days()), 40.0));
}

#[test]
fn a_request_learnt_of_later_names_the_work_before_it() {
    let dir = Folder::new("later");
    let agent = |id: &str, day: u8, description: &str| {
        let meta = json!({"agentType": "workflow:reviewer", "description": description});
        dir.put(&format!("p/s1/subagents/agent-{id}.meta.json"), &[meta]);
        dir.put(
            &format!("p/s1/subagents/agent-{id}.jsonl"),
            &[with(on(day, id, 1.0), json!({"isSidechain": true}))],
        );
    };
    agent("first", 1, "Review !40");
    dir.days();
    agent("again", 2, "Review !40 for #12");
    let days = dir.days();
    let r = build(&days, &[], (DAY, "2026-01-02"), None, &TimeZone::UTC);
    assert_eq!(r.issues.len(), 1, "{:?}", r.issues);
    assert_eq!(
        (r.issues[0].issue.as_str(), r.issues[0].reviews),
        ("#12", 2)
    );
}
