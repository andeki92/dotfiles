//! How the work changed from one day, week or month to the next.
//!
//! A period still under way, or one the history starts in the middle of, is
//! drawn but never compared: half a week against a whole one is no trend.

use std::collections::{BTreeMap, BTreeSet};

use jiff::ToSpan;
use jiff::civil::{Date, Weekday};
use serde::Serialize;

use super::scan::Outcome;
use super::{Spread, Value, between, issues, spread};
use crate::history::{Day, Tokens};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Day,
    Week,
    Month,
}

impl By {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "day" => By::Day,
            "week" => By::Week,
            "month" => By::Month,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            By::Day => "day",
            By::Week => "week",
            By::Month => "month",
        }
    }

    fn start(self, d: Date) -> Date {
        match self {
            By::Day => d,
            By::Week => {
                let since = d.weekday().since(Weekday::Monday);
                d.checked_sub(i64::from(since).days()).unwrap_or(d)
            }
            By::Month => d.first_of_month(),
        }
    }

    /// The start of the period `n` after the one that starts on `d`.
    fn step(self, d: Date, n: i64) -> Date {
        let by = match self {
            By::Day => n.days(),
            By::Week => n.weeks(),
            By::Month => n.months(),
        };
        d.checked_add(by).unwrap_or(d)
    }

    fn label(self, d: Date) -> String {
        match self {
            By::Day => d.strftime("%a %d %b").to_string(),
            By::Week => format!("W{:02}", d.iso_week_date().week()),
            By::Month => d.strftime("%b %Y").to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Period {
    pub name: String,
    pub from: String,
    pub through: String,
    /// Over, and with history for all of it.
    pub whole: bool,
}

/// The `count` periods up to the one `today` is in, oldest first, none of
/// them all before the history does.
pub fn periods(by: By, count: usize, days: &[Day], today: Date) -> Vec<Period> {
    let first = days
        .first()
        .and_then(|d| d.day.parse().ok())
        // A clock that was ahead may have left only days still to come.
        .map_or(today, |first: Date| first.min(today));
    let now = by.start(today);
    let mut out: Vec<Period> = (0..count.max(1) as i64)
        .map(|n| by.step(now, -n))
        .take_while(|start| *start >= by.start(first))
        .map(|start| {
            let end = by.step(start, 1).yesterday().unwrap_or(start);
            Period {
                name: by.label(start),
                from: start.to_string(),
                through: end.to_string(),
                whole: end < today && start >= first,
            }
        })
        .collect();
    out.reverse();
    out
}

/// What a trend is drawn of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    All,
    Source,
    Who,
    Project,
    Model,
    Missed(Outcome),
}

/// One thing's sums in one period.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Point {
    #[serde(flatten)]
    pub value: Value,
    /// Replies, or for a refusal or failure the calls.
    pub calls: usize,
    /// Sessions, or subagents for one.
    pub runs: usize,
    pub tokens: Tokens,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Cost,
    /// Dollars for each run.
    Each,
    Runs,
    Calls,
    /// The share of the prompt read from the cache.
    Cached,
}

impl Point {
    /// `None` where there is nothing to divide by.
    pub fn get(&self, m: Metric) -> Option<f64> {
        let share = |a: f64, b: f64| (b > 0.0).then(|| a / b);
        match m {
            Metric::Cost => Some(self.value.total()),
            Metric::Each => share(self.value.total(), self.runs as f64),
            Metric::Runs => Some(self.runs as f64),
            Metric::Calls => Some(self.calls as f64),
            Metric::Cached => share(self.tokens.read as f64, self.tokens.prompt() as f64),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Series {
    pub name: String,
    /// One for each period.
    pub points: Vec<Point>,
}

impl Series {
    pub fn total(&self, m: Metric) -> f64 {
        self.points.iter().filter_map(|p| p.get(m)).sum()
    }

    /// The last two whole periods' values, the earlier first.
    pub fn change(&self, m: Metric, periods: &[Period]) -> Option<(f64, f64)> {
        let mut whole = self
            .points
            .iter()
            .zip(periods)
            .rev()
            .filter(|(_, p)| p.whole)
            .map(|(p, _)| p.get(m));
        let (now, before) = (whole.next()??, whole.next()??);
        Some((before, now))
    }
}

/// How far `now` is from `before`, as a share of it.
pub fn rise((before, now): (f64, f64)) -> Option<f64> {
    (before > 0.0).then(|| now / before - 1.0)
}

/// A series for each of `of`, the largest first: by dollars, or for calls
/// that went to waste by how many.
pub fn series(days: &[Day], periods: &[Period], of: Of, project: Option<&str>) -> Vec<Series> {
    let ours = |p: &str| project.is_none_or(|q| p == q);
    let mut all: BTreeMap<String, Vec<(Point, BTreeSet<&str>)>> = BTreeMap::new();
    for (i, period) in periods.iter().enumerate() {
        for d in between(days, &period.from, &period.through) {
            if let Of::Missed(outcome) = of {
                let ours = d
                    .misses
                    .iter()
                    .filter(|m| m.outcome == outcome && ours(&m.project));
                for m in ours {
                    let name = if m.why.is_empty() {
                        m.what.clone()
                    } else {
                        format!("{}: {}", m.what, m.why)
                    };
                    let points = all.entry(name).or_insert_with(|| blank(periods));
                    points[i].0.calls += m.count;
                    points[i].1.insert(&m.session);
                }
                continue;
            }
            for w in d.work.iter().filter(|w| ours(&w.project)) {
                let (name, run) = match of {
                    Of::Source => (w.source.name(), &*w.session),
                    Of::Who => (&*w.who, w.run()),
                    Of::Project => (&*w.project, &*w.session),
                    Of::Model => (&*w.model, &*w.session),
                    Of::All | Of::Missed(_) => ("all", &*w.session),
                };
                if !all.contains_key(name) {
                    all.insert(name.to_owned(), blank(periods));
                }
                let Some(points) = all.get_mut(name) else {
                    continue;
                };
                let (point, runs) = &mut points[i];
                point.value.add(w);
                if !w.advice {
                    point.calls += w.calls;
                    point.tokens += w.tokens;
                }
                runs.insert(run);
            }
        }
    }
    let mut out: Vec<Series> = all
        .into_iter()
        .map(|(name, points)| Series {
            name,
            points: points
                .into_iter()
                .map(|(p, runs)| Point {
                    runs: runs.len(),
                    ..p
                })
                .collect(),
        })
        .collect();
    let by = if matches!(of, Of::Missed(_)) {
        Metric::Calls
    } else {
        Metric::Cost
    };
    out.sort_by(|a, b| b.total(by).total_cmp(&a.total(by)));
    out
}

fn blank<'a>(periods: &[Period]) -> Vec<(Point, BTreeSet<&'a str>)> {
    vec![Default::default(); periods.len()]
}

/// What an issue cost in all, spread over those last worked on in each
/// period: a finished one counts once, where it ended.
pub fn issue_cost(days: &[Day], periods: &[Period], project: Option<&str>) -> Vec<Spread> {
    let all = issues(days, project);
    periods
        .iter()
        .map(|p| {
            let ended = all
                .iter()
                .filter(|i| i.last >= p.from && i.last <= p.through);
            spread(ended.map(|i| i.value.total()))
        })
        .collect()
}

/// Every trend at once, for `report --by`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trends {
    pub by: By,
    pub project: Option<String>,
    pub periods: Vec<Period>,
    pub all: Vec<Series>,
    /// Claude Code and pi.
    pub sources: Vec<Series>,
    pub who: Vec<Series>,
    pub projects: Vec<Series>,
    pub models: Vec<Series>,
    pub refused: Vec<Series>,
    pub failed: Vec<Series>,
    pub checks_failed: Vec<Series>,
    pub issue_cost: Vec<Spread>,
}

pub fn trends(days: &[Day], by: By, count: usize, today: Date, project: Option<&str>) -> Trends {
    let periods = periods(by, count, days, today);
    let of = |of| series(days, &periods, of, project);
    Trends {
        by,
        project: project.map(Into::into),
        all: of(Of::All),
        sources: of(Of::Source),
        who: of(Of::Who),
        projects: of(Of::Project),
        models: of(Of::Model),
        refused: of(Of::Missed(Outcome::Refused)),
        failed: of(Of::Missed(Outcome::Failed)),
        checks_failed: of(Of::Missed(Outcome::Check)),
        issue_cost: issue_cost(days, &periods, project),
        periods,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Work;
    use jiff::civil::date;

    fn day(day: &str, session: &str, usd: f64) -> Day {
        let work = Work {
            session: session.into(),
            who: "main".into(),
            calls: 1,
            usd,
            ..Work::default()
        };
        Day {
            day: day.into(),
            work: vec![work],
            ..Day::default()
        }
    }

    #[test]
    fn weeks_start_on_monday_and_the_ones_cut_short_are_not_whole() {
        // Wed 2 Dec to Mon 21 Dec.
        let days = [day("2026-12-02", "a", 1.0), day("2026-12-21", "b", 1.0)];
        let p = periods(By::Week, 10, &days, date(2026, 12, 21));
        let got: Vec<_> = p
            .iter()
            .map(|p| (p.name.as_str(), p.from.as_str(), p.whole))
            .collect();
        assert_eq!(
            got,
            [
                ("W49", "2026-11-30", false),
                ("W50", "2026-12-07", true),
                ("W51", "2026-12-14", true),
                ("W52", "2026-12-21", false),
            ]
        );
        assert_eq!(p[1].through, "2026-12-13");
    }

    #[test]
    fn days_still_to_come_leave_the_period_today_is_in() {
        let days = [day("2027-01-20", "a", 1.0)];
        for by in [By::Day, By::Week, By::Month] {
            assert_eq!(periods(by, 10, &days, date(2026, 12, 21)).len(), 1);
        }
    }

    #[test]
    fn months_step_over_their_different_lengths() {
        let days = [day("2026-01-31", "a", 1.0)];
        let p = periods(By::Month, 3, &days, date(2026, 3, 31));
        let got: Vec<_> = p
            .iter()
            .map(|p| (p.from.as_str(), p.through.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("2026-01-01", "2026-01-31"),
                ("2026-02-01", "2026-02-28"),
                ("2026-03-01", "2026-03-31"),
            ]
        );
    }

    #[test]
    fn a_change_leaves_the_period_under_way_out() {
        let days = [
            day("2026-12-07", "a", 10.0),
            day("2026-12-14", "b", 15.0),
            day("2026-12-21", "c", 1.0),
        ];
        let p = periods(By::Week, 9, &days, date(2026, 12, 22));
        let s = series(&days, &p, Of::All, None);
        assert_eq!(s[0].change(Metric::Cost, &p), Some((10.0, 15.0)));
        assert_eq!(rise((10.0, 15.0)), Some(0.5));
        assert_eq!(rise((0.0, 15.0)), None);
    }

    #[test]
    fn a_session_over_two_days_is_one_run_in_their_week() {
        let days = [day("2026-12-07", "a", 1.0), day("2026-12-08", "a", 3.0)];
        let p = periods(By::Week, 1, &days, date(2026, 12, 13));
        let s = series(&days, &p, Of::Who, None);
        assert_eq!(s[0].points[0].runs, 1);
        assert_eq!(s[0].points[0].get(Metric::Each), Some(4.0));
    }

    #[test]
    fn an_issue_counts_whole_where_it_ended() {
        let on = |d: &str, usd| {
            let mut d = day(d, "a", usd);
            d.work[0].issue = Some("#1".into());
            d
        };
        let days = [on("2026-12-07", 5.0), on("2026-12-14", 7.0)];
        let p = periods(By::Week, 2, &days, date(2026, 12, 20));
        let s = issue_cost(&days, &p, None);
        assert_eq!((s[0].count, s[1].count, s[1].median), (0, 1, 12.0));
    }
}
