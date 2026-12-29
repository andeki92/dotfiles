//! What agents' work went to, over a span of days: by project, by who did it
//! and by issue, and the calls that went to waste. Made to be read by a
//! person, and as JSON by a session about to change a skill.
//!
//! It adds up the days in [`crate::history`], which come from the transcripts
//! Claude Code and pi keep, and the plan windows [`crate::limits`] keeps.

pub mod command;
pub mod days;
pub mod pi;
pub mod prices;
pub mod print;
pub mod scan;
pub mod text;
pub mod trend;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use jiff::tz::TimeZone;
use serde::Serialize;

use crate::history::{self, Day, Miss, Source, Work};
use crate::limits::{Period, Sample, periods};
pub use scan::Span;
use scan::{Facts, Outcome};

/// Dollars at API list prices, the advisor's apart from the reply it advised.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct Value {
    pub own: f64,
    pub advisor: f64,
}

impl Value {
    pub fn total(self) -> f64 {
        self.own + self.advisor
    }

    pub fn add(&mut self, w: &Work) {
        if w.advice {
            self.advisor += w.usd;
        } else {
            self.own += w.usd;
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Row {
    pub name: String,
    #[serde(flatten)]
    pub value: Value,
    pub replies: usize,
    pub advisor_calls: usize,
    /// Subagents for an agent's row, sessions for any other.
    pub runs: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub project: String,
    /// `#123`, or `!45` when only its merge request is known.
    pub issue: String,
    #[serde(flatten)]
    pub value: Value,
    /// Dollars by who did the work, advice included.
    pub by: BTreeMap<String, f64>,
    pub sessions: usize,
    pub agents: usize,
    pub reviews: usize,
    pub compactions: usize,
    pub refused: usize,
    pub failed: usize,
    /// The first and last day worked on.
    pub first: String,
    pub last: String,
}

/// Calls that went the same way for the same reason.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Waste {
    pub what: String,
    pub why: String,
    pub count: usize,
    /// How many sessions it happened in: many calls in one is a loop there,
    /// the same in many is a habit.
    pub sessions: usize,
    /// Who made them, by count.
    pub by: BTreeMap<String, usize>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct Spread {
    pub count: usize,
    pub median: f64,
    pub p90: f64,
    pub max: f64,
}

/// This report's sum against Claude Code's own, for sessions that began in
/// the span and have both.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct Agreement {
    pub sessions: usize,
    pub computed: f64,
    pub recorded: f64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Report {
    /// The first and last day covered.
    pub from: String,
    pub through: String,
    pub project: Option<String>,
    pub prices_as_of: &'static str,
    pub unread_lines: usize,
    pub sessions: usize,
    pub replies: usize,
    #[serde(flatten)]
    pub value: Value,
    /// Replies by a model without a list price here, by model.
    pub unpriced: BTreeMap<String, usize>,
    pub agreement: Agreement,
    /// By the day here, oldest first.
    pub days: Vec<Row>,
    /// Claude Code and pi.
    pub sources: Vec<Row>,
    pub projects: Vec<Row>,
    pub actors: Vec<Row>,
    pub models: Vec<Row>,
    pub issues: Vec<Issue>,
    pub issue_value: Spread,
    pub issue_reviews: Spread,
    /// Work no issue could be found for.
    pub no_issue: Value,
    pub refused: Vec<Waste>,
    pub failed: Vec<Waste>,
    /// Tests, lints and builds that said no.
    pub checks_failed: Vec<Waste>,
    /// Nonzero exits that were answers.
    pub answers: usize,
    pub compactions: Spread,
    pub windows: Vec<Period>,
    /// Plan windows that turned a request away, by kind.
    pub limited: BTreeMap<String, usize>,
}

/// Reads every transcript under `root` that `span` can touch.
pub fn collect(source: Source, root: &Path, span: Span) -> Vec<Facts> {
    let read = match source {
        Source::Claude => scan::read,
        Source::Pi => pi::read,
    };
    read_all(&scan::transcripts(root, span.from), span, read)
}

/// Side by side, since a fortnight runs to gigabytes, and returned in the
/// order given, so a report comes out the same each time.
fn read_all(paths: &[PathBuf], span: Span, read: fn(&Path, Span) -> Facts) -> Vec<Facts> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(paths.len()));
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = paths.get(i) else { break };
                    let facts = read(path, span);
                    done.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((i, facts));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, f)| f).collect()
}

const REVIEWER: &str = "reviewer";

/// The part of `days` from the day `from` through the day `through`.
pub fn between<'a>(days: &'a [Day], from: &str, through: &str) -> &'a [Day] {
    let a = days.partition_point(|d| d.day.as_str() < from);
    let b = days.partition_point(|d| d.day.as_str() <= through);
    &days[a..b.max(a)]
}

/// Adds `all` up from the day `from` through the day `through`. `project`
/// keeps one repository's work only.
pub fn build(
    all: &[Day],
    samples: &[Sample],
    (from, through): (&str, &str),
    project: Option<&str>,
    tz: &TimeZone,
) -> Report {
    let days = between(all, from, through);
    let ours = |p: &str| project.is_none_or(|q| p == q);
    let mut report = Report {
        from: from.into(),
        through: through.into(),
        project: project.map(Into::into),
        prices_as_of: prices::AS_OF,
        ..Report::default()
    };
    let mut sessions: HashMap<&str, f64> = HashMap::new();
    let (mut by_day, mut projects) = (Table::default(), Table::default());
    let (mut actors, mut models) = (Table::default(), Table::default());
    let mut sources = Table::default();
    let mut limited = BTreeSet::new();
    let mut compacted = Vec::new();
    let mut recorded: HashMap<&str, &history::Recorded> = HashMap::new();
    for d in days {
        report.unread_lines += d.unread;
        limited.extend(&d.limited);
        for (session, r) in &d.recorded {
            let kept = recorded.entry(session).or_insert(r);
            if r.usd > kept.usd {
                *kept = r;
            }
        }
        for w in d.work.iter().filter(|w| ours(&w.project)) {
            report.value.add(w);
            if !w.advice {
                report.replies += w.calls;
            }
            if w.unpriced > 0 {
                *report.unpriced.entry(w.model.clone()).or_default() += w.unpriced;
            }
            *sessions.entry(&w.session).or_default() += w.usd;
            by_day.add(&d.day, w, &w.session);
            sources.add(w.source.name(), w, &w.session);
            projects.add(&w.project, w, &w.session);
            actors.add(&w.who, w, w.run());
            models.add(&w.model, w, &w.session);
            if w.issue.is_none() {
                report.no_issue.add(w);
            }
        }
        for m in d.misses.iter().filter(|m| ours(&m.project)) {
            if m.outcome == Outcome::Answer {
                report.answers += m.count;
            }
        }
        compacted.extend(
            d.compactions
                .iter()
                .filter(|c| ours(&c.project))
                .map(|c| c.tokens as f64),
        );
    }

    // Claude Code keeps one sum for a whole session, so only whole ones
    // compare: every project, and nothing cut off at the end.
    if project.is_none() && all.last().is_none_or(|d| d.day.as_str() <= through) {
        for (id, r) in recorded {
            if r.began.as_str() >= from
                && let Some(sum) = sessions.get(id)
            {
                report.agreement.sessions += 1;
                report.agreement.computed += sum;
                report.agreement.recorded += r.usd;
            }
        }
    }
    report.sessions = sessions.len();
    report.days = by_day.rows();
    report.days.sort_by(|a, b| a.name.cmp(&b.name));
    report.sources = sources.rows();
    report.projects = projects.rows();
    report.actors = actors.rows();
    report.models = models.rows();
    report.issues = issues(days, project);
    report.issue_value = spread(report.issues.iter().map(|i| i.value.total()));
    report.issue_reviews = spread(report.issues.iter().map(|i| i.reviews as f64));
    report.refused = wastes(days, Outcome::Refused, project);
    report.failed = wastes(days, Outcome::Failed, project);
    report.checks_failed = wastes(days, Outcome::Check, project);
    report.compactions = spread(compacted);
    report.windows = periods(samples)
        .into_iter()
        .filter(|p| {
            history::at(p.peak_at, tz).is_some_and(|(d, _)| (from..=through).contains(&d.as_str()))
        })
        .collect();
    for (kind, _) in limited {
        *report.limited.entry(kind.clone()).or_default() += 1;
    }
    report
}

/// The issues worked on in `days`, the dearest first.
pub fn issues(days: &[Day], project: Option<&str>) -> Vec<Issue> {
    #[derive(Default)]
    struct Heads<'a> {
        sessions: BTreeSet<&'a str>,
        agents: BTreeSet<&'a str>,
        reviews: BTreeSet<&'a str>,
    }
    let ours = |p: &str| project.is_none_or(|q| p == q);
    let mut all: BTreeMap<(&str, &str), (Issue, Heads)> = BTreeMap::new();
    for d in days {
        for w in d.work.iter().filter(|w| ours(&w.project)) {
            let Some(name) = w.issue.as_deref() else {
                continue;
            };
            let (issue, heads) = all.entry((&w.project, name)).or_default();
            issue.value.add(w);
            *issue.by.entry(w.who.clone()).or_default() += w.usd;
            if issue.first.is_empty() {
                issue.first.clone_from(&d.day);
            }
            issue.last.clone_from(&d.day);
            heads.sessions.insert(&w.session);
            if let Some(id) = &w.agent {
                heads.agents.insert(id);
                if w.who.contains(REVIEWER) {
                    heads.reviews.insert(id);
                }
            }
        }
    }
    for d in days {
        for m in &d.misses {
            let key = (m.project.as_str(), m.issue.as_deref().unwrap_or(""));
            if let Some((issue, _)) = all.get_mut(&key) {
                match m.outcome {
                    Outcome::Refused => issue.refused += m.count,
                    Outcome::Failed => issue.failed += m.count,
                    Outcome::Check | Outcome::Answer => {}
                }
            }
        }
        for c in &d.compactions {
            let key = (c.project.as_str(), c.issue.as_deref().unwrap_or(""));
            if let Some((issue, _)) = all.get_mut(&key) {
                issue.compactions += 1;
            }
        }
    }
    let mut out: Vec<Issue> = all
        .into_iter()
        .map(|((project, name), (issue, h))| Issue {
            project: project.into(),
            issue: name.into(),
            sessions: h.sessions.len(),
            agents: h.agents.len(),
            reviews: h.reviews.len(),
            ..issue
        })
        .collect();
    out.sort_by(|a, b| b.value.total().total_cmp(&a.value.total()));
    out
}

/// The calls in `days` that ended in `outcome`, the most frequent first.
pub fn wastes(days: &[Day], outcome: Outcome, project: Option<&str>) -> Vec<Waste> {
    let mut all: BTreeMap<(&str, &str), (Waste, BTreeSet<&str>)> = BTreeMap::new();
    let ours = |m: &&Miss| m.outcome == outcome && project.is_none_or(|p| m.project == p);
    for m in days.iter().flat_map(|d| &d.misses).filter(ours) {
        let (w, sessions) = all.entry((&m.what, &m.why)).or_default();
        w.count += m.count;
        *w.by.entry(m.who.clone()).or_default() += m.count;
        sessions.insert(&m.session);
    }
    let mut out: Vec<Waste> = all
        .into_iter()
        .map(|((what, why), (w, s))| Waste {
            what: what.into(),
            why: why.into(),
            sessions: s.len(),
            ..w
        })
        .collect();
    out.sort_by_key(|w| std::cmp::Reverse(w.count));
    out
}

#[derive(Default)]
struct Table<'a>(BTreeMap<&'a str, (Row, BTreeSet<&'a str>)>);

impl<'a> Table<'a> {
    fn add(&mut self, name: &'a str, w: &Work, run: &'a str) {
        let (row, runs) = self.0.entry(name).or_default();
        row.value.add(w);
        if w.advice {
            row.advisor_calls += w.calls;
        } else {
            row.replies += w.calls;
        }
        runs.insert(run);
    }

    fn rows(self) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .0
            .into_iter()
            .map(|(name, (row, runs))| Row {
                name: name.into(),
                runs: runs.len(),
                ..row
            })
            .collect();
        rows.sort_by(|a, b| b.value.total().total_cmp(&a.value.total()));
        rows
    }
}

pub fn spread(values: impl IntoIterator<Item = f64>) -> Spread {
    let mut v: Vec<f64> = values.into_iter().collect();
    v.sort_by(f64::total_cmp);
    let at = |share: f64| v[((v.len() - 1) as f64 * share).round() as usize];
    if v.is_empty() {
        return Spread::default();
    }
    Spread {
        count: v.len(),
        median: at(0.5),
        p90: at(0.9),
        max: at(1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spread_names_values_that_occurred() {
        let s = spread((1..=11).map(f64::from));
        assert_eq!((s.count, s.median, s.p90, s.max), (11, 6.0, 10.0, 11.0));
        assert_eq!(spread([]), Spread::default());
    }
}
