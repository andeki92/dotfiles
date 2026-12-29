//! A made-up history, for `tally --demo`, tests and pictures of it to share.

use std::collections::BTreeMap;

use jiff::ToSpan;
use jiff::tz::TimeZone;

use crate::history::{Compaction, Day, Miss, Source, Tokens, Work, at};
use crate::limits::Sample;
use crate::report::scan::Outcome;

const DAYS: i64 = 130;
/// Who works, on what model, and about how many dollars a run.
const WHO: [(&str, &str, f64); 7] = [
    ("main", "claude-opus-5-6", 9.0),
    ("main/build", "claude-opus-5-6", 11.0),
    ("agent/general-purpose", "claude-opus-5-6", 8.0),
    ("agent/reviewer", "claude-fable-5-2", 4.5),
    ("agent/Explore", "claude-haiku-5-5", 0.6),
    ("main/plan", "claude-opus-5-6", 2.5),
    ("agent/web-fetch", "claude-sonnet-5-6", 0.4),
];
/// The same for pi, which joined five weeks ago.
const PI: [(&str, &str, f64); 3] = [
    ("pi", "gpt-6.3-astra", 7.0),
    ("pi/worker", "gpt-6.3-astra", 5.0),
    ("pi/reviewer", "gpt-6.3-astra", 2.5),
];
const PROJECTS: [&str; 5] = ["shop", "blog", "api", "infra", "docs"];
const WHY: [(Outcome, &str, &str); 7] = [
    (
        Outcome::Refused,
        "git push",
        "network: agents hold no credentials for the forge",
    ),
    (
        Outcome::Refused,
        "git tag",
        "read-only: the reviewer changes nothing",
    ),
    (Outcome::Refused, "Bash", "auto mode: [Data Exfiltration]"),
    (Outcome::Failed, "Read", "File does not exist."),
    (
        Outcome::Failed,
        "python3",
        "ModuleNotFoundError: No module named 'yaml'",
    ),
    (
        Outcome::Failed,
        "Edit",
        "File has not been read yet. Read it first before writing to it.",
    ),
    (
        Outcome::Check,
        "cargo test",
        "test result: FAILED. N passed; N failed",
    ),
];

/// The same numbers each time: a generator with a fixed start.
struct Dice(u64);

impl Dice {
    /// From 0 up to 1.
    fn roll(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f64 / (1u64 << 24) as f64
    }

    fn below(&mut self, n: usize) -> usize {
        (self.roll() * n as f64) as usize
    }
}

/// Some months of work up to `now`.
pub fn days(now: i64, tz: &TimeZone) -> Vec<Day> {
    let mut dice = Dice(42);
    let Some((today, hour_now)) = at(now, tz) else {
        return Vec::new();
    };
    let today: jiff::civil::Date = today.parse().unwrap_or_default();
    let mut out = Vec::new();
    for n in (0..DAYS).rev() {
        let Ok(date) = today.checked_sub(n.days()) else {
            continue;
        };
        let age = (DAYS - n) as f64 / DAYS as f64;
        let weekend = date.weekday().to_monday_zero_offset() >= 5;
        // Work comes in waves, grows, and rests a little at weekends.
        let wave = 1.0 + 0.55 * (n as f64 / 9.0).sin();
        let busy = (5.0 + 9.0 * age) * wave * if weekend { 0.35 } else { 1.0 };
        let mut day = Day {
            version: 1,
            day: date.to_string(),
            ..Day::default()
        };
        for run in 0..(busy * (0.7 + 0.6 * dice.roll())) as usize {
            let source = if n < 35 && dice.roll() < 0.25 {
                Source::Pi
            } else {
                Source::Claude
            };
            let (who, model, about) = match source {
                Source::Claude => WHO[(dice.roll() * dice.roll() * 7.5) as usize % 7],
                Source::Pi => PI[dice.below(3)],
            };
            let project = PROJECTS[(dice.roll() * dice.roll() * 5.0) as usize];
            let hour = 8 + (dice.roll() + dice.roll()) as u8 * 6 + dice.below(8) as u8;
            if n == 0 && hour > hour_now {
                continue;
            }
            // A reviewer grew dearer until something was done about it.
            let drift = match who {
                "agent/reviewer" if n > 24 => 0.6 + 1.3 * age,
                "agent/reviewer" => 0.8,
                _ => 1.0,
            };
            let usd = about * drift * (0.3 + 1.6 * dice.roll() * dice.roll() + 0.4 * dice.roll());
            let session = format!("s{n}-{}", run / 3);
            let issue =
                (dice.roll() < 0.8).then(|| format!("#{}", 100 + (DAYS - n) * 2 + run as i64 % 4));
            let prompt = (usd * 900_000.0) as u64;
            let cached = 0.9 + 0.07 * age + 0.02 * dice.roll();
            let row = Work {
                session: session.clone(),
                agent: (who.starts_with("agent") || who.starts_with("pi/"))
                    .then(|| format!("a{n}-{run}")),
                who: who.into(),
                source,
                project: project.into(),
                issue: issue.clone(),
                model: model.into(),
                calls: 5 + (usd * 4.0) as usize,
                usd: usd * 0.7,
                tokens: Tokens {
                    write_1h: (prompt as f64 * (1.0 - cached)) as u64,
                    read: (prompt as f64 * cached) as u64,
                    output: (usd * 9000.0) as u64,
                    ..Tokens::default()
                },
                hours: BTreeMap::from([(hour, usd * 0.7)]),
                ..Work::default()
            };
            let advice = Work {
                model: "claude-fable-5-2".into(),
                advice: true,
                calls: 1 + (usd / 6.0) as usize,
                usd: usd * 0.3,
                hours: BTreeMap::from([(hour, usd * 0.3)]),
                ..row.clone()
            };
            day.work.push(row);
            if source == Source::Claude {
                day.work.push(advice);
            }
            if dice.roll() < 0.12 {
                day.compactions.push(Compaction {
                    session: session.clone(),
                    project: project.into(),
                    issue: issue.clone(),
                    tokens: 360_000,
                    source,
                });
            }
            for (i, (outcome, what, why)) in WHY.into_iter().enumerate() {
                // The second refusal was fixed three weeks ago.
                if dice.roll() < 0.35 && !(i == 1 && n < 21) {
                    day.misses.push(Miss {
                        outcome,
                        what: what.into(),
                        why: why.into(),
                        who: who.into(),
                        project: project.into(),
                        session: session.clone(),
                        issue: issue.clone(),
                        count: 1 + dice.below(4),
                        source,
                    });
                }
            }
        }
        out.push(day);
    }
    out
}

/// Readings of the plan windows over the last weeks, and in those open now.
pub fn samples(now: i64) -> Vec<Sample> {
    let mut dice = Dice(7);
    let mut out = Vec::new();
    for (name, length, gone, windows) in [
        ("seven_day", 7 * 86400, 0.55, 9),
        ("five_hour", 5 * 3600, 0.7, 20),
    ] {
        let open = now + (length as f64 * (1.0 - gone)) as i64;
        for back in (0..windows).rev() {
            let reset = open - back * length;
            let peak = if back == 0 {
                0.44
            } else {
                0.3 + 0.7 * dice.roll()
            };
            for step in 1..=12 {
                let part = f64::from(step) / 12.0;
                let t = reset - length
                    + (length as f64 * part * if back == 0 { gone } else { 1.0 }) as i64;
                out.push(Sample {
                    t: t.min(now),
                    window: name.into(),
                    used: peak * part.powf(0.8),
                    reset,
                });
            }
        }
    }
    out.sort_by_key(|s| s.t);
    out
}
