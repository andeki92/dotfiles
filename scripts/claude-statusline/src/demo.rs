//! `claude-statusline --demo`: the panel in four states, in real colour, to
//! judge a change by eye in the terminal it will run in.

use serde_json::json;

use crate::input::Input;
use crate::render::{Env, render};
use crate::run::{Move, Run};
use crate::transcript::SkillUse;

fn run(stage: &str, risk: Option<&str>, moves: Move) -> Option<Run> {
    Some(Run {
        issue: Some(127),
        kind: "ship".to_owned(),
        stage: Some(stage.to_owned()),
        risk: risk.map(str::to_owned),
        moves: Some(moves),
    })
}

fn skills(names: &[(&str, u64)]) -> Vec<SkillUse> {
    names
        .iter()
        .map(|&(name, tokens)| SkillUse {
            name: name.to_owned(),
            loads: 1,
            tokens,
        })
        .collect()
}

pub fn demo(env: &Env) -> String {
    let now = env.now.as_second();
    let scenarios = [
        (
            "LAUNCH · a fresh session, before the first response",
            json!({"model": {"id": "claude-opus-5-5[1m]"}, "workspace": {"repo": {"name": "acme"}},
                   "cost": {"total_duration_ms": 4_000}}),
            vec![],
            None,
        ),
        (
            "CRUISE · mid-run, everything in the green",
            json!({"model": {"id": "claude-opus-5-5[1m]"}, "workspace": {"repo": {"name": "acme"}},
                   "cost": {"total_duration_ms": 2_537_000},
                   "context_window": {"total_input_tokens": 214_000, "context_window_size": 1_000_000, "used_percentage": 21.4},
                   "prompt_cache": {"warm": true, "hit_ratio": 0.93, "expires_at": now + 3_312},
                   "rate_limits": {"five_hour": {"used_percentage": 18.0, "resets_at": now + 3 * 3600},
                                   "seven_day": {"used_percentage": 31.0, "resets_at": now + 4 * 86400}}}),
            skills(&[("ship", 2_300), ("grill", 4_100), ("spec-write", 6_000)]),
            run("spec-critique", Some("none"), Move::Working),
        ),
        (
            "BURN · spending faster than the window refills, cache about to go cold",
            json!({"model": {"id": "claude-opus-5-5[1m]"}, "workspace": {"repo": {"name": "acme"}},
                   "cost": {"total_duration_ms": 9_904_000},
                   "context_window": {"total_input_tokens": 684_000, "context_window_size": 1_000_000, "used_percentage": 68.4},
                   "prompt_cache": {"warm": true, "hit_ratio": 0.71, "expires_at": now + 38},
                   "rate_limits": {"five_hour": {"used_percentage": 64.0, "resets_at": now + 3 * 3600},
                                   "seven_day": {"used_percentage": 57.0, "resets_at": now + 4 * 86400}}}),
            skills(&[
                ("grill", 4_100),
                ("spec-write", 6_000),
                ("spec-critique", 5_200),
                ("implement", 7_400),
            ]),
            run("implement", Some("risky"), Move::Gate),
        ),
        (
            "RED LINE · compaction imminent, the 5-hour limit nearly spent",
            json!({"model": {"id": "claude-opus-5-5[1m]"}, "workspace": {"repo": {"name": "acme"}},
                   "cost": {"total_duration_ms": 16_211_000},
                   "context_window": {"total_input_tokens": 921_000, "context_window_size": 1_000_000, "used_percentage": 92.1},
                   "prompt_cache": {"warm": false, "hit_ratio": 0.58},
                   "rate_limits": {"five_hour": {"used_percentage": 94.0, "resets_at": now + 1_500},
                                   "seven_day": {"used_percentage": 88.0, "resets_at": now + 86400}}}),
            skills(&[
                ("implement", 7_400),
                ("spec-review", 5_900),
                ("git-commits", 1_300),
                ("git-pull-requests", 1_900),
            ]),
            run("built, awaiting review", Some("risky"), Move::Ticket),
        ),
    ];

    let mut out = Vec::new();
    for (title, json, skills, run) in scenarios {
        let input: Input = serde_json::from_value(json).unwrap_or_default();
        let title = if env.color {
            format!("\x1b[2m{title}\x1b[0m")
        } else {
            title.to_owned()
        };
        out.push(title);
        out.push(render(
            &input,
            Some("worktree-statusline"),
            &skills,
            run.as_ref(),
            env,
        ));
        out.push(String::new());
    }
    out.join("\n")
}
