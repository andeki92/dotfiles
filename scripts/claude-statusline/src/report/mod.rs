//! What Claude Code's work went to, over a span of days: by project, by who
//! did it and by issue, and the calls that went to waste. Made to be read by
//! a person, and as JSON by a session about to change a skill.
//!
//! Everything comes from the transcripts Claude Code keeps, read whole each
//! time, but for the plan windows, which only [`crate::limits`] keeps.

pub mod command;
pub mod prices;
pub mod print;
pub mod scan;
pub mod text;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use jiff::tz::TimeZone;
use serde::Serialize;

use crate::limits::{Period, Sample, periods};
pub use scan::Span;
use scan::{Agent, At, Facts, Miss, Outcome, Reply};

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

    fn add(&mut self, r: &Reply) {
        self.own += r.own.unwrap_or(0.0);
        self.advisor += r.advisor;
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Row {
    pub name: String,
    #[serde(flatten)]
    pub value: Value,
    pub replies: usize,
    pub advisor_calls: u32,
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
    pub first: i64,
    pub last: i64,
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
    pub from: i64,
    pub to: i64,
    pub project: Option<String>,
    pub prices_as_of: &'static str,
    pub transcripts: usize,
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
pub fn collect(root: &Path, span: Span) -> Vec<Facts> {
    read_all(&scan::transcripts(root, span.from), span)
}

/// Side by side, since a fortnight runs to gigabytes, and returned in the
/// order given, so a report comes out the same each time.
fn read_all(paths: &[PathBuf], span: Span) -> Vec<Facts> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(paths.len()));
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = paths.get(i) else { break };
                    let facts = scan::read(path, span);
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

/// A subagent's kind and the issue it was started for.
struct Known {
    kind: String,
    issue: Option<String>,
}

/// Who did a thing, named the same in every list of the report.
fn actor(agent: Option<&Known>, skill: Option<&str>) -> String {
    match (agent, skill) {
        (Some(k), _) => format!("agent/{}", k.kind),
        (None, Some(skill)) => format!("main/{skill}"),
        (None, None) => "main".into(),
    }
}

/// Sums `facts` up. `project` keeps one repository's work only.
pub fn build(
    facts: Vec<Facts>,
    samples: &[Sample],
    span: Span,
    project: Option<&str>,
    now: i64,
    tz: &TimeZone,
) -> Report {
    let known = agents(&facts);
    let mut report = Report {
        from: span.from,
        to: span.to,
        project: project.map(Into::into),
        prices_as_of: prices::AS_OF,
        transcripts: facts.len(),
        ..Report::default()
    };
    let ours = |at: &At| project.is_none_or(|p| at.project == p);

    let mut seen = HashSet::new();
    let mut sessions: HashMap<String, f64> = HashMap::new();
    let mut recorded: HashMap<String, (i64, f64)> = HashMap::new();
    let mut limited = BTreeSet::new();
    let mut compacted = Vec::new();
    let mut days = Table::default();
    let mut projects = Table::default();
    let mut actors = Table::default();
    let mut models = Table::default();
    let mut issues: BTreeMap<(String, String), (Issue, Heads)> = BTreeMap::new();
    let mut refused = Wastes::default();
    let mut failed = Wastes::default();
    let mut checks = Wastes::default();

    for f in facts {
        report.unread_lines += f.unread;
        let agent = f
            .agent
            .as_ref()
            .and_then(|a| Some((a.id.as_str(), known.get(&a.id)?)));
        let issue_at = |at: &At| {
            agent
                .and_then(|(_, k)| k.issue.clone())
                .or_else(|| at.issue.clone())
        };

        for r in f.replies.iter().filter(|r| ours(&r.at)) {
            // A resumed or forked session opens with a copy of the first.
            if !seen.insert(r.id.clone()) {
                continue;
            }
            report.replies += 1;
            report.value.add(r);
            if r.own.is_none() {
                *report.unpriced.entry(r.model.clone()).or_default() += 1;
            }
            *sessions.entry(r.at.session.clone()).or_default() += r.own.unwrap_or(0.0) + r.advisor;
            let who = actor(agent.map(|(_, k)| k), r.skill.as_deref());
            let run = agent.map_or(r.at.session.as_str(), |(id, _)| id);
            projects.add(&r.at.project, r, &r.at.session);
            days.add(&print::day(r.at.t, tz), r, &r.at.session);
            actors.add(&who, r, run);
            models.add_as(
                &r.model,
                Value {
                    own: r.own.unwrap_or(0.0),
                    advisor: 0.0,
                },
                1,
                0,
                &r.at.session,
            );
            if let Some(m) = &r.advisor_model {
                models.add_as(
                    m,
                    Value {
                        own: 0.0,
                        advisor: r.advisor,
                    },
                    0,
                    r.advisor_calls,
                    &r.at.session,
                );
            }

            let Some(name) = issue_at(&r.at) else {
                report.no_issue.add(r);
                continue;
            };
            let (issue, heads) = issues
                .entry((r.at.project.clone(), name.clone()))
                .or_insert_with(|| {
                    let new = Issue {
                        project: r.at.project.clone(),
                        issue: name,
                        first: r.at.t,
                        last: r.at.t,
                        ..Issue::default()
                    };
                    (new, Heads::default())
                });
            issue.value.add(r);
            *issue.by.entry(who).or_default() += r.own.unwrap_or(0.0) + r.advisor;
            issue.first = issue.first.min(r.at.t);
            issue.last = issue.last.max(r.at.t);
            heads.sessions.insert(r.at.session.clone());
            if let Some((id, k)) = agent {
                heads.agents.insert(id.to_owned());
                if k.kind.contains(REVIEWER) {
                    heads.reviews.insert(id.to_owned());
                }
            }
        }

        for m in f.misses.into_iter().filter(|m| ours(&m.at)) {
            if !seen.insert(m.id.clone()) {
                continue;
            }
            let on = issue_at(&m.at).and_then(|i| issues.get_mut(&(m.at.project.clone(), i)));
            let who = actor(agent.map(|(_, k)| k), m.skill.as_deref());
            match m.outcome {
                Outcome::Check => checks.add(m, &who),
                Outcome::Answer => report.answers += 1,
                Outcome::Refused => {
                    if let Some((i, _)) = on {
                        i.refused += 1;
                    }
                    refused.add(m, &who);
                }
                Outcome::Failed => {
                    if let Some((i, _)) = on {
                        i.failed += 1;
                    }
                    failed.add(m, &who);
                }
            }
        }

        for c in f.compactions.into_iter().filter(|c| ours(&c.at)) {
            if !seen.insert(c.id) {
                continue;
            }
            compacted.push(c.tokens as f64);
            if let Some((i, _)) = issue_at(&c.at).and_then(|i| issues.get_mut(&(c.at.project, i))) {
                i.compactions += 1;
            }
        }
        limited.extend(f.limited);
        for (id, start, usd) in f.recorded {
            let kept = recorded.entry(id).or_insert((start, usd));
            if usd > kept.1 {
                *kept = (start, usd);
            }
        }
    }

    // Claude Code keeps one sum for a whole session, so only whole ones
    // compare: every project, and nothing cut off at the end.
    if project.is_none() && span.to >= now {
        for (id, (start, usd)) in &recorded {
            if span.holds(*start)
                && let Some(sum) = sessions.get(id)
            {
                report.agreement.sessions += 1;
                report.agreement.computed += sum;
                report.agreement.recorded += usd;
            }
        }
    }
    report.sessions = sessions.len();
    report.days = days.rows();
    report.days.sort_by(|a, b| a.name.cmp(&b.name));
    report.projects = projects.rows();
    report.actors = actors.rows();
    report.models = models.rows();
    report.issues = issues
        .into_values()
        .map(|(mut i, h)| {
            (i.sessions, i.agents, i.reviews) = (h.sessions.len(), h.agents.len(), h.reviews.len());
            i
        })
        .collect();
    report
        .issues
        .sort_by(|a, b| b.value.total().total_cmp(&a.value.total()));
    report.issue_value = spread(report.issues.iter().map(|i| i.value.total()));
    report.issue_reviews = spread(report.issues.iter().map(|i| i.reviews as f64));
    report.refused = refused.rows();
    report.failed = failed.rows();
    report.checks_failed = checks.rows();
    report.compactions = spread(compacted);
    report.windows = periods(samples)
        .into_iter()
        .filter(|p| p.reset > span.from && p.peak_at < span.to)
        .collect();
    for (kind, _) in limited {
        *report.limited.entry(kind).or_default() += 1;
    }
    report
}

#[derive(Default)]
struct Heads {
    sessions: BTreeSet<String>,
    agents: BTreeSet<String>,
    reviews: BTreeSet<String>,
}

#[derive(Default)]
struct Table(BTreeMap<String, (Row, BTreeSet<String>)>);

impl Table {
    fn add(&mut self, name: &str, r: &Reply, run: &str) {
        let mut v = Value::default();
        v.add(r);
        self.add_as(name, v, 1, r.advisor_calls, run);
    }

    fn add_as(&mut self, name: &str, value: Value, replies: usize, advisor_calls: u32, run: &str) {
        let (row, runs) = self.0.entry(name.to_owned()).or_default();
        row.value.own += value.own;
        row.value.advisor += value.advisor;
        row.replies += replies;
        row.advisor_calls += advisor_calls;
        if !runs.contains(run) {
            runs.insert(run.to_owned());
        }
    }

    fn rows(self) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .0
            .into_iter()
            .map(|(name, (row, runs))| Row {
                name,
                runs: runs.len(),
                ..row
            })
            .collect();
        rows.sort_by(|a, b| b.value.total().total_cmp(&a.value.total()));
        rows
    }
}

#[derive(Default)]
struct Wastes(BTreeMap<(String, String), (Waste, BTreeSet<String>)>);

impl Wastes {
    fn add(&mut self, m: Miss, who: &str) {
        let (w, sessions) = self
            .0
            .entry((m.what.clone(), m.why.clone()))
            .or_insert_with(|| {
                let new = Waste {
                    what: m.what,
                    why: m.why,
                    ..Waste::default()
                };
                (new, BTreeSet::new())
            });
        w.count += 1;
        sessions.insert(m.at.session);
        *w.by.entry(who.to_owned()).or_default() += 1;
    }

    fn rows(self) -> Vec<Waste> {
        let mut rows: Vec<Waste> = self
            .0
            .into_values()
            .map(|(w, s)| Waste {
                sessions: s.len(),
                ..w
            })
            .collect();
        rows.sort_by_key(|w| std::cmp::Reverse(w.count));
        rows
    }
}

fn spread(values: impl IntoIterator<Item = f64>) -> Spread {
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

/// Each subagent's kind and issue. A session that hands issues out sits on
/// the default branch and so do its subagents' replies, so what one was
/// started as says more than where it ran: its own worktree's branch, then
/// the issue its description names, then its merge request's.
fn agents(facts: &[Facts]) -> HashMap<String, Known> {
    let all: HashMap<&str, (&Agent, &str)> = facts
        .iter()
        .filter_map(|f| {
            let at = f.replies.first().map_or("", |r| r.at.project.as_str());
            f.agent.as_ref().map(|a| (a.id.as_str(), (a, at)))
        })
        .collect();
    let mut requests: HashMap<(&str, String), String> = HashMap::new();
    for (a, project) in all.values() {
        for text in [&a.description, &a.prompt] {
            if let ([issue], [request]) = (&refs(text, '#')[..], &refs(text, '!')[..]) {
                requests.insert((project, request.clone()), issue.clone());
            }
        }
    }
    let started_for = |a: &Agent, project: &str| {
        let request = refs(&a.description, '!').into_iter().next();
        a.worktree_branch
            .as_deref()
            .and_then(scan::issue_of)
            .or_else(|| refs(&a.description, '#').into_iter().next())
            .or_else(|| requests.get(&(project, request.clone()?)).cloned())
            .or(request)
            .or_else(|| {
                <[String; 1]>::try_from(refs(&a.prompt, '#'))
                    .ok()
                    .map(|[i]| i)
            })
    };
    facts
        .iter()
        .filter_map(|f| f.agent.as_ref())
        .map(|a| {
            let mut issue = None;
            let mut at = Some(a.id.as_str());
            // Subagents nest a few deep; the bound only guards a loop.
            for _ in 0..8 {
                let Some((up, project)) = at.and_then(|id| all.get(id)) else {
                    break;
                };
                issue = started_for(up, project);
                if issue.is_some() {
                    break;
                }
                at = up.parent.as_deref();
            }
            let kind = a.kind.clone().unwrap_or_else(|| "unknown".into());
            (a.id.clone(), Known { kind, issue })
        })
        .collect()
}

/// The distinct `#12` or `!12` in `text`, in order.
fn refs(text: &str, sigil: char) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        if c == sigil && !before.is_alphanumeric() && before != '&' {
            let rest = &text[i + 1..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let ends = !rest[digits..].starts_with(|c: char| c.is_alphanumeric());
            let name = format!("{sigil}{}", &rest[..digits]);
            if (1..=5).contains(&digits) && ends && !out.contains(&name) {
                out.push(name);
            }
        }
        before = c;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_and_requests_are_read_from_prose() {
        assert_eq!(
            refs("Review !45 for #12, then #12 again (#7).", '#'),
            ["#12", "#7"]
        );
        assert_eq!(refs("Review !45 for #12", '!'), ["!45"]);
        assert_eq!(refs("&#39; a#1 #12ab #123456", '#'), Vec::<String>::new());
    }

    #[test]
    fn a_spread_names_values_that_occurred() {
        let s = spread((1..=11).map(f64::from));
        assert_eq!((s.count, s.median, s.p90, s.max), (11, 6.0, 10.0, 11.0));
        assert_eq!(spread([]), Spread::default());
    }
}
