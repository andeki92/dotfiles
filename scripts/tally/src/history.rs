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
//! since. A session or subagent whose transcript is gone keeps what a day has
//! of it, beside what is new from the others ([`merge`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::AddAssign;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::cache::{lock, save_bytes};
use crate::priority;
use crate::report::scan::{Outcome, Span};
use crate::report::{days, prices};

/// Goes up when a day read from transcripts would come out differently, so
/// the days whose transcripts are still there are read again.
const VERSION: u32 = 2;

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
    /// Empty in a day of version 1.
    #[serde(default)]
    pub session: String,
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
    /// What a resumed or forked session has a copy of, by id, and the run it
    /// counts for: so it still does when that one's transcript is gone.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub copied: BTreeMap<String, String>,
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
    let days: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let day = name.strip_suffix(".json")?;
            day.parse::<Date>().ok()?;
            Some(day.to_owned())
        })
        .collect();
    let one = |day: &String| {
        // One that doesn't read is as good as version 0: read again.
        let kept = fs::read(path(dir, day))
            .ok()
            .and_then(|b| serde_json::from_slice::<Day>(&b).ok())
            .unwrap_or_default();
        let day = day.clone();
        (day.clone(), Day { day, ..kept })
    };
    // Side by side: the charts wait for a hundred of them to open.
    let follow = priority::follow();
    std::thread::scope(|scope| {
        let part = days.len().div_ceil(READERS).max(1);
        let parts: Vec<_> = days
            .chunks(part)
            .map(|days| {
                scope.spawn(move || {
                    follow();
                    days.iter().map(one).collect::<Vec<_>>()
                })
            })
            .collect();
        let read = parts.into_iter().map(|p| p.join().expect("a panic aborts"));
        read.flatten().collect()
    })
}

/// How many threads read the days kept.
const READERS: usize = 8;

/// The days kept in `dir`, ready to add up.
pub fn load(dir: &Path) -> Vec<Day> {
    settle(Source::ALL.map(|source| (source, read(&source.folder(dir)))))
}

/// Brings `dir` up to date with the transcripts under each root, and loads it.
pub fn update(dir: &Path, roots: [(Source, PathBuf); 2], tz: &TimeZone) -> Vec<Day> {
    // One at a time, from reading the days to writing them: the charts, a
    // report and the status line may all want to at once, and the slowest
    // would put back what it read first. Where there is no lock to be had, a
    // history that two may write at once is still better than none.
    let _held = lock(dir);
    settle(roots.map(|(source, root)| (source, renew(source, &source.folder(dir), &root, tz))))
}

fn renew(source: Source, dir: &Path, root: &Path, tz: &TimeZone) -> BTreeMap<String, Day> {
    let mut kept = read(dir);
    let from = kept
        .values()
        .find(|d| d.version != VERSION)
        .or_else(|| kept.values().next_back())
        // A reply may have been under way at midnight when the day before was
        // last read.
        .and_then(|d| {
            start(
                &d.day.parse::<Date>().ok()?.yesterday().ok()?.to_string(),
                tz,
            )
        })
        .unwrap_or(0);
    let span = Span { from, to: i64::MAX };
    let prior = days::Prior {
        issues: kept.values().flat_map(|d| d.agents.clone()).collect(),
        copied: kept.values().flat_map(|d| d.copied.clone()).collect(),
    };
    // Oldest first, and none after one that couldn't be written: the next
    // update starts at the newest there is.
    let mut writes = true;
    let mut save = |day: &Day| {
        writes = writes
            && serde_json::to_vec(day).is_ok_and(|json| save_bytes(&path(dir, &day.day), &json));
    };
    for (name, mut day) in days::split(crate::report::collect(source, root, span), &prior, tz) {
        day.version = VERSION;
        if let Some(old) = kept.get(&name) {
            day = merge(old, day);
            if *old == day {
                continue;
            }
        }
        save(&day);
        kept.insert(name, day);
    }
    // A day of an older version that no transcript bettered is as good as it
    // gets, and is not worth reading everything since for again.
    for day in kept
        .values_mut()
        // One that didn't read has version 0, and is still to be made good.
        .filter(|d| d.version != VERSION && d.version > 0)
    {
        day.version = VERSION;
        save(day);
    }
    kept
}

/// `new`, with what only `old` still knows: the rows of a session or subagent
/// whose transcript is gone, or was cut short since. When `old` is of another
/// version, a transcript that is still there is right, whatever it comes to.
fn merge(old: &Day, mut new: Day) -> Day {
    let same = old.version == new.version;
    let runs: BTreeSet<String> = new.work.iter().map(|w| w.run().to_owned()).collect();
    let sessions: BTreeSet<String> = new.work.iter().map(|w| w.session.clone()).collect();
    let gone = old.work.iter().any(|w| !runs.contains(w.run()));
    let replies = |w: &Work| if w.advice { 0 } else { w.calls };
    keep(&old.work, &mut new.work, same, &runs, Work::run, replies);
    let of = |m: &Miss| m.count;
    keep(
        &old.misses,
        &mut new.misses,
        same,
        &sessions,
        |m| &m.session,
        of,
    );
    if old.compactions.iter().all(|c| !c.session.is_empty()) {
        let (old, new) = (&old.compactions, &mut new.compactions);
        keep(old, new, same, &sessions, |c| &c.session, |_| 1);
    } else if old.compactions.len() > new.compactions.len() {
        new.compactions.clone_from(&old.compactions);
    }
    if same || gone {
        for (session, r) in &old.recorded {
            // One that went on to another day has its total there.
            if !sessions.contains(session) {
                new.recorded.entry(session.clone()).or_insert(r.clone());
            }
        }
        for (k, v) in &old.requests {
            new.requests.entry(k.clone()).or_insert(v.clone());
        }
        for (k, v) in &old.agents {
            new.agents.entry(k.clone()).or_insert(v.clone());
        }
        for (k, v) in &old.copied {
            new.copied.entry(k.clone()).or_insert(v.clone());
        }
        new.limited.extend(old.limited.iter().cloned());
    }
    new
}

/// Puts back into `new` the rows of `old` for each `of` that isn't `there` any
/// more, or in the `same` version has less by `size`.
fn keep<T: Clone>(
    old: &[T],
    new: &mut Vec<T>,
    same: bool,
    there: &BTreeSet<String>,
    of: impl Fn(&T) -> &str,
    size: impl Fn(&T) -> usize,
) {
    let sizes = |rows: &[T]| {
        let mut sizes: BTreeMap<String, usize> = BTreeMap::new();
        for r in rows {
            *sizes.entry(of(r).to_owned()).or_default() += size(r);
        }
        sizes
    };
    let (had, has) = (sizes(old), sizes(new));
    let stays = |r: &T| {
        let id = of(r);
        let had = had.get(id).copied();
        let has = has.get(id).copied().unwrap_or(0);
        had.is_some_and(|had| !there.contains(id) || same && had > has)
    };
    new.retain(|r| !stays(r));
    new.extend(old.iter().filter(|r| stays(r)).cloned());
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

/// When the hour `h` of `day` starts here. One that a change of the clocks
/// skips starts at the change, and one it repeats the first time.
pub fn hour(day: &str, h: u8, tz: &TimeZone) -> Option<i64> {
    let day: Date = day.parse().ok()?;
    let at = day.at(i8::try_from(h).ok()?, 0, 0, 0);
    Some(at.to_zoned(tz.clone()).ok()?.timestamp().as_second())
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
    if start_update().is_err() {
        // So the next redraw tries again.
        let _ = fs::remove_file(&stamp);
    }
}

fn start_update() -> std::io::Result<()> {
    let program = std::env::current_exe()?;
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
    command.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_follow_the_clocks_when_they_change() {
        let tz = TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        let at = |day: &str, h: u8| hour(day, h, &tz).unwrap() - start(day, &tz).unwrap();
        assert_eq!(at("2026-06-01", 12), 12 * 3600);
        assert_eq!(at("2026-03-29", 12), 11 * 3600);
        assert_eq!(at("2026-10-25", 12), 13 * 3600);
    }

    #[test]
    fn a_day_of_an_older_version_is_not_read_for_again() {
        let dir = std::env::temp_dir().join(format!("tally-stamp-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let day = r#"{"version": 1, "day": "2026-01-01", "misses": []}"#;
        fs::write(path(&dir, "2026-01-01"), day).unwrap();
        renew(Source::Claude, &dir, &dir.join("none"), &TimeZone::UTC);
        assert_eq!(read(&dir)["2026-01-01"].version, VERSION);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_day_of_an_older_version_gives_way_where_its_transcripts_are() {
        let work = |session: &str, calls: usize| Work {
            session: session.into(),
            calls,
            ..Work::default()
        };
        let miss = |session: &str| Miss {
            outcome: Outcome::Failed,
            what: "rg".into(),
            why: "exit N, no output".into(),
            who: "main".into(),
            project: "shop".into(),
            session: session.into(),
            issue: None,
            count: 1,
            source: Source::Claude,
        };
        let old = Day {
            version: VERSION - 1,
            work: vec![work("here", 3), work("gone", 2)],
            misses: vec![miss("here"), miss("gone")],
            ..Day::default()
        };
        let new = Day {
            version: VERSION,
            work: vec![work("here", 2)],
            ..Day::default()
        };
        let day = merge(&old, new);
        assert_eq!(day.work, [work("here", 2), work("gone", 2)]);
        assert_eq!(day.misses, [miss("gone")]);
    }
}
