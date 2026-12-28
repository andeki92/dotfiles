//! What agents' work went to, a file for each day.
//!
//! Claude Code deletes a transcript a year after it was last written, and
//! reading them all takes seconds, so each day's work is kept here in small:
//! `~/.local/state/tally/history/2026-12-28.json`, and pi's in `pi/` beside
//! it. Apart, since either's transcripts may be gone first. It holds facts
//! and not sums of them: a row for each session or subagent, by project,
//! issue and model, so any span of days adds up with its sessions counted
//! once and its medians true. Tokens are kept beside dollars, so a model that
//! had no price when it ran gets one when the table does.
//!
//! The newest day is unfinished, so an update reads that day again and all
//! since. A day is never replaced by one with fewer replies: that is what a
//! day looks like once its transcripts are gone.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::AddAssign;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::cache::save_bytes;
use crate::report::scan::{Outcome, Span};
use crate::report::{days, prices};

/// Goes up when a day read from transcripts would come out differently, so
/// the days whose transcripts are still there are read again.
const VERSION: u32 = 1;

/// Whose transcripts work was read from.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    #[default]
    Claude,
    Pi,
}

impl Source {
    pub const ALL: [Source; 2] = [Source::Claude, Source::Pi];

    pub fn name(self) -> &'static str {
        match self {
            Source::Claude => "Claude Code",
            Source::Pi => "pi",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(Source::Claude),
            "pi" => Some(Source::Pi),
            _ => None,
        }
    }

    fn folder(self, dir: &Path) -> PathBuf {
        match self {
            Source::Claude => dir.to_path_buf(),
            Source::Pi => dir.join("pi"),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tokens {
    pub input: u64,
    pub write_5m: u64,
    pub write_1h: u64,
    pub read: u64,
    pub output: u64,
}

impl Tokens {
    /// All that was sent, cached or not.
    pub fn prompt(&self) -> u64 {
        self.input + self.write_5m + self.write_1h + self.read
    }
}

impl AddAssign for Tokens {
    fn add_assign(&mut self, o: Self) {
        self.input += o.input;
        self.write_5m += o.write_5m;
        self.write_1h += o.write_1h;
        self.read += o.read;
        self.output += o.output;
    }
}

/// One session's or subagent's replies in a day by one model on one issue.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    pub session: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// `main`, `main/<skill>` or `agent/<kind>`; for pi `pi` or `pi/<kind>`.
    pub who: String,
    /// Said by the folder it is kept in.
    #[serde(skip)]
    pub source: Source,
    pub project: String,
    /// `#123`, or `!45` when only its merge request is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    pub model: String,
    /// Whether these are the advisor's calls and not replies.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub advice: bool,
    pub calls: usize,
    /// How many of them have no price in `usd`.
    #[serde(skip_serializing_if = "is_zero")]
    pub unpriced: usize,
    pub usd: f64,
    pub tokens: Tokens,
    /// `usd` by the hour here it was spent in.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub hours: BTreeMap<u8, f64>,
}

impl Work {
    /// What did it: the subagent, or else the session.
    pub fn run(&self) -> &str {
        self.agent.as_deref().unwrap_or(&self.session)
    }
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Calls that went the same way for the same reason, by one actor in one session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Miss {
    pub outcome: Outcome,
    pub what: String,
    pub why: String,
    pub who: String,
    pub project: String,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    pub count: usize,
    #[serde(skip)]
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Compaction {
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    pub tokens: u64,
    #[serde(skip)]
    pub source: Source,
}

/// Claude Code's own total for a session, from the day it began.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recorded {
    pub began: String,
    pub usd: f64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub version: u32,
    /// `2026-12-28`, here.
    pub day: String,
    pub work: Vec<Work>,
    pub misses: Vec<Miss>,
    pub compactions: Vec<Compaction>,
    /// By session.
    pub recorded: BTreeMap<String, Recorded>,
    /// Plan windows that turned a request away, with their resets.
    pub limited: BTreeSet<(String, i64)>,
    /// The issue each merge request is for, by project: `shop !45` is `#12`.
    pub requests: BTreeMap<String, String>,
    /// The issue or request each subagent was started for, for those it starts.
    pub agents: BTreeMap<String, String>,
    pub unread: usize,
}

impl Day {
    pub fn replies(&self) -> usize {
        self.work
            .iter()
            .filter(|w| !w.advice)
            .map(|w| w.calls)
            .sum()
    }
}

pub fn dir(state: &Path) -> PathBuf {
    state.join("history")
}

fn path(dir: &Path, day: &str) -> PathBuf {
    dir.join(format!("{day}.json"))
}

/// The days kept in `dir`, oldest first, as they were written.
fn read(dir: &Path) -> BTreeMap<String, Day> {
    let Ok(entries) = fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let day = name.strip_suffix(".json")?;
            day.parse::<Date>().ok()?;
            // One that doesn't read is as good as version 0: read again.
            let kept = fs::read(e.path())
                .ok()
                .and_then(|b| serde_json::from_slice::<Day>(&b).ok())
                .unwrap_or_default();
            Some((
                day.to_owned(),
                Day {
                    day: day.to_owned(),
                    ..kept
                },
            ))
        })
        .collect()
}

/// The days kept in `dir`, ready to add up.
pub fn load(dir: &Path) -> Vec<Day> {
    settle(Source::ALL.map(|source| (source, read(&source.folder(dir)))))
}

/// Brings `dir` up to date with the transcripts under each root, and loads it.
pub fn update(dir: &Path, roots: [(Source, PathBuf); 2], tz: &TimeZone) -> Vec<Day> {
    settle(roots.map(|(source, root)| (source, renew(source, &source.folder(dir), &root, tz))))
}

fn renew(source: Source, dir: &Path, root: &Path, tz: &TimeZone) -> BTreeMap<String, Day> {
    let mut kept = read(dir);
    let from = kept
        .values()
        .find(|d| d.version != VERSION)
        .or_else(|| kept.values().next_back())
        .and_then(|d| start(&d.day, tz))
        .unwrap_or(0);
    let span = Span { from, to: i64::MAX };
    let prior = kept.values().flat_map(|d| d.agents.clone()).collect();
    for (name, mut day) in days::split(crate::report::collect(source, root, span), &prior, tz) {
        day.version = VERSION;
        let old = kept.get(&name);
        if old.is_some_and(|old| old.replies() > day.replies() || *old == day) {
            continue;
        }
        if let Ok(json) = serde_json::to_vec(&day) {
            save_bytes(&path(dir, &name), &json);
        }
        kept.insert(name, day);
    }
    // A day of an older version that no transcript bettered is as good as it
    // gets, and is not worth reading everything since for again.
    for day in kept
        .values_mut()
        .filter(|d| d.version != VERSION && !d.work.is_empty())
    {
        day.version = VERSION;
        if let Ok(json) = serde_json::to_vec(day) {
            save_bytes(&path(dir, &day.day), &json);
        }
    }
    kept
}

/// `days` with the work of `source` alone. A day without any stays, so spans
/// of days are the same whatever is looked at.
pub fn only(days: &[Day], source: Source) -> Vec<Day> {
    let mut days = days.to_vec();
    for d in &mut days {
        d.work.retain(|w| w.source == source);
        d.misses.retain(|m| m.source == source);
        d.compactions.retain(|c| c.source == source);
        if source != Source::Claude {
            d.recorded.clear();
            d.limited.clear();
        }
    }
    days
}

/// The days of every source as one list.
fn join(kept: [(Source, BTreeMap<String, Day>); 2]) -> BTreeMap<String, Day> {
    let mut all: BTreeMap<String, Day> = BTreeMap::new();
    for (source, days) in kept {
        for (name, mut day) in days {
            day.work.iter_mut().for_each(|w| w.source = source);
            day.misses.iter_mut().for_each(|m| m.source = source);
            day.compactions.iter_mut().for_each(|c| c.source = source);
            let Some(into) = all.get_mut(&name) else {
                all.insert(name, day);
                continue;
            };
            into.work.append(&mut day.work);
            into.misses.append(&mut day.misses);
            into.compactions.append(&mut day.compactions);
            into.recorded.append(&mut day.recorded);
            into.limited.append(&mut day.limited);
            into.requests.append(&mut day.requests);
            into.agents.append(&mut day.agents);
            into.unread += day.unread;
        }
    }
    all
}

/// The first second of `day` here.
pub fn start(day: &str, tz: &TimeZone) -> Option<i64> {
    let day: Date = day.parse().ok()?;
    Some(day.to_zoned(tz.clone()).ok()?.timestamp().as_second())
}

/// The day `t` is on here, and its hour.
pub fn at(t: i64, tz: &TimeZone) -> Option<(String, u8)> {
    let z = Timestamp::from_second(t).ok()?.to_zoned(tz.clone());
    Some((z.date().to_string(), u8::try_from(z.hour()).ok()?))
}

/// What only all the days together say: which issue a request is for, which
/// may be learnt after the work on it, and a price the table has since got.
fn settle(kept: [(Source, BTreeMap<String, Day>); 2]) -> Vec<Day> {
    let mut days: Vec<Day> = join(kept)
        .into_values()
        .filter(|d| !d.day.is_empty())
        .collect();
    let requests: BTreeMap<String, String> = days.iter().flat_map(|d| d.requests.clone()).collect();
    let settle = |project: &str, issue: &mut Option<String>| {
        if let Some(i) = issue
            && i.starts_with('!')
            && let Some(known) = requests.get(&format!("{project} {i}"))
        {
            i.clone_from(known);
        }
    };
    for day in &mut days {
        for w in &mut day.work {
            settle(&w.project, &mut w.issue);
            if w.unpriced > 0
                && let Some(usd) = prices::cost(&w.model, &w.tokens)
            {
                (w.usd, w.unpriced) = (usd, 0);
            }
        }
        for m in &mut day.misses {
            settle(&m.project, &mut m.issue);
        }
        for c in &mut day.compactions {
            settle(&c.project, &mut c.issue);
        }
    }
    days
}

/// How long the history may go without an update before the status line
/// starts one.
const STALE: u64 = 20 * 3600;

/// Starts `tally history` in the background when none has for
/// most of a day, so days are kept that nobody asked for a report on. Costs a
/// redraw one look at a file's age.
pub fn refresh(state: &Path) {
    let stamp = dir(state).join(".started");
    let fresh = fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() < STALE));
    if fresh || fs::create_dir_all(dir(state)).is_err() || fs::write(&stamp, b"").is_err() {
        return;
    }
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command
        .arg("history")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid and nice are async-signal-safe and touch no memory. They
    // take the update out of the status line's process group, which Claude
    // Code may end, and behind whatever else the machine is doing.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            libc::nice(10);
            Ok(())
        });
    }
    let _ = command.spawn();
}
