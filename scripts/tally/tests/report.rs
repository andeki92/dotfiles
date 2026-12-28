//! The report over a made-up transcript folder, laid out as Claude Code's is.

use std::fs;
use std::path::PathBuf;

use jiff::tz::TimeZone;
use serde_json::{Value, json};
use tally::history::{self, Day, Source};
use tally::limits::Sample;
use tally::report::{Report, build, print};

/// The one day most of these report on.
const DAY: &str = "2026-01-01";
/// Its first second.
const START: i64 = 1_767_225_600;
const NOON: &str = "2026-01-01T12:00:00Z";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tally-report-{name}-{}", std::process::id()));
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
        let roots = [
            (Source::Claude, self.0.join("p")),
            (Source::Pi, self.0.join("pi")),
        ];
        history::update(&self.0.join("history"), roots, &TimeZone::UTC)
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
fn a_session_that_is_gone_stays_beside_what_is_new_from_the_others() {
    let dir = Folder::new("beside");
    let failed = |id: &str, session: &str| {
        let mut call = with(on(1, id, 1.0), json!({"sessionId": session}));
        call["message"]["content"] = json!([{"type": "tool_use", "id": format!("t{id}"), "name": "Bash", "input": {"command": "cp x y"}}]);
        let said = json!({
            "type": "user", "timestamp": NOON, "sessionId": session, "cwd": "/u/code/shop",
            "message": {"content": [{
                "type": "tool_result", "tool_use_id": format!("t{id}"), "is_error": true,
                "content": "Exit code 1\ncp: x: No such file",
            }]},
        });
        [call, said]
    };
    let squeezed = json!({
        "type": "system", "subtype": "compact_boundary", "uuid": "c1", "timestamp": NOON,
        "sessionId": "s1", "cwd": "/u/code/shop", "compactMetadata": {"preTokens": 9},
    });
    let mut first = failed("a", "s1").to_vec();
    first.push(squeezed);
    dir.put("p/s1.jsonl", &first);
    dir.put("p/s2.jsonl", &failed("b", "s2"));
    dir.days();
    fs::remove_file(dir.0.join("p/s1.jsonl")).unwrap();
    let more = [failed("b", "s2"), failed("c", "s2"), failed("d", "s2")].concat();
    dir.put("p/s2.jsonl", &more);
    let days = dir.days();
    assert!(close(total(&days), 80.0), "{}", total(&days));
    let failures: usize = days[0].misses.iter().map(|m| m.count).sum();
    assert_eq!((failures, days[0].compactions.len()), (4, 1));
    assert_eq!(dir.days(), days, "and again");
}

#[test]
fn what_a_forked_session_copied_counts_once_when_the_first_is_gone() {
    let dir = Folder::new("forked");
    let fork = |id| with(on(1, id, 1.0), json!({"sessionId": "s2"}));
    dir.put("p/s1.jsonl", &[on(1, "a", 1.0)]);
    dir.put("p/s2.jsonl", &[fork("a"), fork("b")]);
    assert!(close(total(&dir.days()), 40.0));
    fs::remove_file(dir.0.join("p/s1.jsonl")).unwrap();
    for more in [&["a", "b", "c"][..], &["a", "b", "c", "d"]] {
        dir.put(
            "p/s2.jsonl",
            &more.iter().map(|id| fork(id)).collect::<Vec<_>>(),
        );
        let days = dir.days();
        assert_eq!(days[0].replies(), more.len());
        assert!(close(total(&days), 20.0 * more.len() as f64));
    }
}

#[test]
fn a_reply_that_ends_after_the_next_day_began_counts_once() {
    let dir = Folder::new("late");
    let lines = [on(1, "a", 0.1), on(2, "b", 1.0), on(2, "a", 1.0)];
    dir.put("p/s1.jsonl", &lines[..2]);
    dir.days();
    dir.put("p/s1.jsonl", &lines);
    let days = dir.days();
    assert!(close(total(&days), 40.0), "{}", total(&days));
    assert_eq!(days.iter().map(Day::replies).collect::<Vec<_>>(), [1, 1]);
    // Later still, when the day it began on isn't read again.
    dir.put("p/s2.jsonl", &[on(3, "c", 1.0)]);
    dir.days();
    dir.put("p/s1.jsonl", &[&lines[..], &[on(3, "a", 1.0)]].concat());
    assert!(close(total(&dir.days()), 60.0));
}

#[test]
fn a_day_that_could_not_be_saved_is_read_again() {
    let dir = Folder::new("unsaved");
    dir.put("p/s1.jsonl", &[on(1, "a", 1.0), on(2, "b", 1.0)]);
    // A folder in its place can't be written over.
    let place = dir.0.join("history/2026-01-01.json");
    fs::create_dir_all(place.join("x")).unwrap();
    assert!(close(total(&dir.days()), 40.0), "shown all the same");
    assert!(!dir.0.join("history/2026-01-02.json").exists());
    fs::remove_dir_all(&place).unwrap();
    dir.days();
    assert!(place.is_file() && dir.0.join("history/2026-01-02.json").is_file());
    assert!(close(total(&dir.days()), 40.0));
}

#[test]
fn a_long_report_says_how_many_days_it_leaves_out() {
    let dir = Folder::new("long");
    let lines: Vec<Value> = (0..40)
        .map(|n| {
            let at = format!("2026-{:02}-{:02}T12:00:00Z", 1 + n / 28, 1 + n % 28);
            with(on(1, &format!("m{n}"), 1.0), json!({"timestamp": at}))
        })
        .collect();
    dir.put("p/s1.jsonl", &lines);
    let r = build(&dir.days(), &[], (DAY, "2026-02-28"), None, &TimeZone::UTC);
    assert!(print::text(&r, &TimeZone::UTC).contains("and 9 more (--json has all)"));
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

const PI_MAIN: &str = "pi/--u-code-shop--/2026-01-01T10-00-00-000Z_01aa";

/// A reply by a model only pi has a price for, at `usd`.
fn pi_reply(id: &str, usd: f64) -> Value {
    json!({
        "type": "message", "id": id, "timestamp": NOON,
        "message": {
            "role": "assistant", "model": "gpt-6", "responseId": format!("resp-{id}"),
            "timestamp": (START + 43_200) * 1000,
            "content": [{ "type": "toolCall", "id": format!("call-{id}"), "name": "bash",
                          "arguments": { "command": "cargo test" } }],
            "usage": { "input": 1000, "output": 10, "cacheRead": 3000, "cacheWrite": 0,
                       "totalTokens": 4010, "cost": { "total": usd } },
        },
    })
}

fn pi_error(id: &str, call: &str, said: &str) -> Value {
    json!({
        "type": "message", "id": id, "timestamp": NOON,
        "message": { "role": "toolResult", "toolCallId": call, "toolName": "bash",
                     "isError": true, "content": [{ "type": "text", "text": said }] },
    })
}

fn pi_session(id: &str) -> Value {
    json!({ "type": "session", "id": id, "timestamp": NOON, "cwd": "/u/code/shop" })
}

/// A session, a builder and a reviewer it started, and pi-subagents' copy.
fn pi_folder(name: &str) -> Folder {
    let f = Folder::new(name);
    let task = |text: &str| {
        json!({ "type": "message", "id": "u", "timestamp": NOON,
                "message": { "role": "user", "content": [{ "type": "text", "text": text }] } })
    };
    let called = |kind: &str| {
        let name = format!("subagent-{kind}-0a1b2c3d-1111-4222-8333-444455556666-1");
        json!({ "type": "session_info", "id": "n", "timestamp": NOON, "name": name })
    };
    let mut stopped = pi_reply("z", 0.0);
    stopped["message"]["usage"] = json!({ "input": 0, "output": 0, "cost": { "total": 0 } });
    f.put(
        &format!("{PI_MAIN}.jsonl"),
        &[
            pi_session("01aa"),
            pi_reply("a", 2.0),
            // Paid for outside any reply.
            json!({ "type": "compaction", "id": "c", "timestamp": NOON, "tokensBefore": 250_000,
                    "usage": { "input": 9, "output": 9, "cost": { "total": 1.0 } } }),
            // Stopped before it began.
            stopped,
        ],
    );
    let build = [
        pi_session("01bb"),
        called("worker"),
        task("Task: [Read from: /u/shop/context.md] Continue !45 #12 from abc. Read #7 first."),
        pi_reply("b", 4.0),
        pi_error("e1", "call-b", "1 failed\n\nCommand exited with code 101"),
        pi_error(
            "e2",
            "gone",
            "error: no space\n\nCommand exited with code 1",
        ),
        pi_error("e3", "call-b", "Command aborted"),
    ];
    f.put(&format!("{PI_MAIN}/r1/run-0/session.jsonl"), &build);
    f.put(
        "pi/--u-code-shop--/subagent-artifacts/r1_worker_transcript.jsonl",
        &build,
    );
    f.put(
        &format!("{PI_MAIN}/r2/run-0/session.jsonl"),
        &[
            pi_session("01cc"),
            called("worker"),
            task("Task: Independent review only !45. No edits."),
            pi_reply("d", 8.0),
        ],
    );
    f
}

#[test]
fn pi_counts_at_its_own_prices_and_each_reply_once() {
    let r = pi_folder("pi").report(None);
    assert!(close(r.value.total(), 15.0), "{:?}", r.value);
    assert!(r.unpriced.is_empty());
    assert_eq!((r.replies, r.sessions, r.compactions.count), (4, 1, 1));
    let who: Vec<_> = r.actors.iter().map(|a| (&*a.name, a.runs)).collect();
    assert_eq!(who, [("pi/reviewer", 1), ("pi/worker", 1), ("pi", 1)]);
    let models: Vec<_> = r.models.iter().map(|m| &*m.name).collect();
    assert_eq!(models, ["gpt-6"]);
}

#[test]
fn what_pi_built_and_reviewed_is_one_issue() {
    let r = pi_folder("pi-issue").report(None);
    let [issue] = &r.issues[..] else {
        panic!("{:?}", r.issues)
    };
    assert_eq!((&*issue.project, &*issue.issue), ("shop", "#12"));
    assert!(close(issue.value.total(), 12.0));
    assert_eq!((issue.agents, issue.reviews, issue.failed), (2, 1, 1));
    assert!(close(r.no_issue.total(), 3.0));
    // A test that said no is no failed call, and what a person stopped is none.
    assert_eq!(r.checks_failed.iter().map(|w| w.count).sum::<usize>(), 1);
    assert_eq!(&*r.failed[0].why, "error: no space");
}

#[test]
fn a_request_pi_builds_upon_stays_with_its_own_issue() {
    let f = pi_folder("pi-base");
    let text = "Task: Build #20 in a clean tree at the reviewed !45.";
    f.put(
        &format!("{PI_MAIN}/r3/run-0/session.jsonl"),
        &[
            pi_session("01dd"),
            json!({ "type": "message", "id": "u", "timestamp": NOON,
                    "message": { "role": "user", "content": text } }),
            pi_reply("e", 1.0),
        ],
    );
    let r = f.report(None);
    let issues: Vec<_> = r.issues.iter().map(|i| (&*i.issue, i.value.own)).collect();
    assert_eq!(issues, [("#12", 12.0), ("#20", 1.0)]);
}

#[test]
fn claude_code_and_pi_add_up_and_come_apart() {
    let f = pi_folder("both");
    f.put("p/shop/s1.jsonl", &[reply("m1", "12-cart", 1.0)]);
    let days = f.days();
    let r = f.report(None);
    assert!(close(r.value.total(), 35.0));
    let sources: Vec<_> = r.sources.iter().map(|s| &*s.name).collect();
    assert_eq!(sources, ["Claude Code", "pi"]);
    let issue = &r.issues[0];
    assert!(close(issue.value.total(), 32.0), "{issue:?}");
    let text = print::text(&r, &TimeZone::UTC);
    assert!(text.starts_with("CLAUDE CODE AND PI, "), "{text}");
    let alone = |s| total(&history::only(&days, s));
    assert!(close(alone(Source::Claude), 20.0) && close(alone(Source::Pi), 15.0));
}

#[test]
fn either_sources_days_outlive_its_transcripts_without_the_others() {
    let f = Folder::new("apart");
    let claude = [reply("m1", "main", 1.0), reply("m2", "main", 1.0)];
    f.put("p/shop/s1.jsonl", &claude);
    assert!(close(total(&f.days()), 40.0));
    // Claude Code's are gone when pi's few are first read, on the same day.
    fs::remove_dir_all(f.0.join("p")).unwrap();
    f.put(
        &format!("{PI_MAIN}.jsonl"),
        &[pi_session("01aa"), pi_reply("a", 2.0)],
    );
    assert!(close(total(&f.days()), 42.0));
    fs::remove_dir_all(f.0.join("pi")).unwrap();
    assert!(close(total(&f.days()), 42.0));
    assert!(close(total(&history::load(&f.0.join("history"))), 42.0));
}
