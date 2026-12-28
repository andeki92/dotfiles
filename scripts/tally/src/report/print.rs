//! The report as text: the top of each list, widths made to line up.

use std::collections::BTreeMap;
use std::fmt::Write;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::trend::{By, Metric, Series, Trends, rise};
use super::{Issue, Report, Row, Spread, Waste};
use crate::history::Source;

/// Rows shown of a list; the JSON has them all.
const TOP: usize = 12;

pub fn text(r: &Report, tz: &TimeZone) -> String {
    let mut out = String::new();
    let o = &mut out;
    let total = r.value.total();
    let days = r
        .from
        .parse::<Date>()
        .ok()
        .zip(r.through.parse::<Date>().ok())
        .and_then(|(a, b)| u64::try_from(b.since(a).ok()?.get_days()).ok())
        .map_or(0, |d| d + 1);
    let days = counted(days, "day");
    let whose = r
        .project
        .as_deref()
        .map(|p| format!(" in {p}"))
        .unwrap_or_default();
    line(
        o,
        format!(
            "{}{whose}, {} to {} ({days})",
            named(r.sources.iter().map(|s| &*s.name)),
            r.from,
            r.through
        ),
    );
    line(
        o,
        format!(
            "{} at API list prices of {}: a measure of work, not a bill",
            usd(total),
            r.prices_as_of
        ),
    );
    if r.sources.iter().any(|s| s.name == Source::Pi.name()) {
        line(o, "pi's work is at the prices pi wrote down with it".into());
    }
    line(
        o,
        format!(
            "{}, {}",
            counted(r.sessions as u64, "session"),
            counted(r.replies as u64, "reply")
        ),
    );
    if r.agreement.recorded > 0.0 {
        let a = r.agreement;
        line(
            o,
            format!(
                "{:.0}% of what Claude Code recorded for the {} sessions that have both",
                100.0 * a.computed / a.recorded,
                a.sessions
            ),
        );
    }
    for (model, n) in &r.unpriced {
        line(
            o,
            format!("! {n} replies by {model} have no price here and count as $0"),
        );
    }
    if r.unread_lines > 0 {
        line(
            o,
            format!("! {} transcript lines could not be read", r.unread_lines),
        );
    }

    // The latest month: a longer span reads better as JSON.
    let from = r.days.len().saturating_sub(31);
    rows(o, "DAYS", &r.days[from..], total, "sessions", 31);
    more(o, r.days.len(), 31);
    if r.sources.len() > 1 {
        rows(o, "CLAUDE CODE AND PI", &r.sources, total, "sessions", TOP);
    }
    rows(o, "WHO DID THE WORK", &r.actors, total, "runs", TOP);
    rows(o, "PROJECTS", &r.projects, total, "sessions", TOP);
    rows(o, "MODELS", &r.models, total, "sessions", TOP);
    issues(o, r);
    wastes(o, "REFUSED: by a rule, a hook or auto mode", &r.refused);
    wastes(o, "FAILED: ran and went wrong", &r.failed);
    line(
        o,
        format!(
            "  not counted: {} failed tests, lints and builds (--json has them), {} exits that were answers",
            r.checks_failed.iter().map(|w| w.count).sum::<usize>(),
            r.answers
        ),
    );

    head(o, "CONTEXT");
    line(
        o,
        format!(
            "  {} compactions, median {:.0}K tokens before",
            r.compactions.count,
            r.compactions.median / 1000.0
        ),
    );
    head(o, "PLAN WINDOWS");
    if r.windows.is_empty() {
        line(
            o,
            "  no readings yet: the status line records them from now on".into(),
        );
    }
    let from = r.windows.len().saturating_sub(TOP);
    for w in &r.windows[from..] {
        line(
            o,
            format!(
                "  {:<10} resets {}  peak {:>3.0}%  {} readings",
                w.window,
                minute(w.reset, tz),
                100.0 * w.peak,
                w.readings
            ),
        );
    }
    for (kind, n) in &r.limited {
        line(
            o,
            format!(
                "  {kind} turned requests away in {n} window{}",
                if *n == 1 { "" } else { "s" }
            ),
        );
    }
    out
}

/// Whose work it is, for the first line.
fn named<'a>(sources: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<String> = sources.map(str::to_uppercase).collect();
    if names.is_empty() {
        "NO WORK".into()
    } else {
        names.join(" AND ")
    }
}

fn rows(o: &mut String, title: &str, rows: &[Row], total: f64, runs: &str, top: usize) {
    head(o, title);
    line(
        o,
        format!(
            "  {:<34}{:>9}{:>9}{:>9}{:>6}{:>10}{:>9}",
            "", "total", "own", "advisor", "", runs, "each"
        ),
    );
    for r in rows.iter().take(top) {
        let all = r.value.total();
        line(
            o,
            format!(
                "  {}{:>9}{:>9}{:>9}{:>5.0}%{:>10}{:>9}",
                fit(&r.name, 34),
                usd(all),
                usd(r.value.own),
                usd(r.value.advisor),
                100.0 * all / total.max(f64::MIN_POSITIVE),
                r.runs,
                usd(all / r.runs.max(1) as f64)
            ),
        );
    }
    more(o, rows.len(), top);
}

fn issues(o: &mut String, r: &Report) {
    head(o, "ISSUES");
    let (v, n) = (r.issue_value, r.issue_reviews);
    if v.count == 0 {
        return line(o, "  none found".into());
    }
    line(
        o,
        format!(
            "  {} issues: median {}, one in ten over {}, most {}",
            v.count,
            usd(v.median),
            usd(v.p90),
            usd(v.max)
        ),
    );
    line(
        o,
        format!(
            "  review runs each: median {:.0}, one in ten over {:.0}, most {:.0}",
            n.median, n.p90, n.max
        ),
    );
    line(
        o,
        format!("  {} of work names no issue", usd(r.no_issue.total())),
    );
    line(
        o,
        format!(
            "  {:<24}{:>8}{:>9}{:>8}{:>8}{:>9}{:>9}{:>8}  {}",
            "", "total", "advisor", "agents", "reviews", "compacts", "refused", "failed", "days"
        ),
    );
    for i in r.issues.iter().take(TOP) {
        let name = format!("{} {}", i.project, i.issue);
        line(
            o,
            format!(
                "  {}{:>8}{:>9}{:>8}{:>8}{:>9}{:>9}{:>8}  {}",
                fit(&name, 24),
                usd(i.value.total()),
                usd(i.value.advisor),
                i.agents,
                i.reviews,
                i.compactions,
                i.refused,
                i.failed,
                span(i)
            ),
        );
    }
    more(o, r.issues.len(), TOP);
}

fn span(i: &Issue) -> String {
    if i.first == i.last {
        i.first.clone()
    } else {
        format!("{} to {}", i.first, i.last)
    }
}

fn wastes(o: &mut String, title: &str, rows: &[Waste]) {
    head(o, title);
    let calls: usize = rows.iter().map(|w| w.count).sum();
    line(o, format!("  {calls} calls"));
    for w in rows.iter().take(TOP) {
        line(
            o,
            format!("  {:>5}  {}  {}", w.count, fit(&w.what, 18), w.why),
        );
        let sessions = counted(w.sessions as u64, "session");
        line(o, format!("{:29}in {sessions}, by {}", "", by(&w.by)));
    }
    more(o, rows.len(), TOP);
}

/// `1 day`, `2 days`, `2 replies`.
fn counted(n: u64, one: &str) -> String {
    match one.strip_suffix('y') {
        _ if n == 1 => format!("1 {one}"),
        Some(stem) if one != "day" => format!("{n} {stem}ies"),
        _ => format!("{n} {one}s"),
    }
}

/// The three who did it most.
fn by(counts: &BTreeMap<String, usize>) -> String {
    let mut v: Vec<_> = counts.iter().collect();
    v.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    v.iter()
        .take(3)
        .map(|(who, n)| format!("{who} {n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn head(o: &mut String, title: &str) {
    line(o, format!("\n{title}"));
}

fn more(o: &mut String, len: usize, top: usize) {
    if len > top {
        line(o, format!("  and {} more (--json has all)", len - top));
    }
}

fn line(o: &mut String, s: String) {
    let _ = writeln!(o, "{}", s.trim_end());
}

/// `s` padded or cut to `width` columns.
fn fit(s: &str, width: usize) -> String {
    let mut out = String::new();
    let whole = s.width() <= width;
    for c in s.chars() {
        if !whole && out.width() + c.width().unwrap_or(0) + 1 > width {
            out.push('…');
            break;
        }
        out.push(c);
    }
    let pad = width.saturating_sub(out.width());
    out + &" ".repeat(pad)
}

fn usd(v: f64) -> String {
    if v == 0.0 {
        "-".into()
    } else if v < 10.0 {
        format!("${v:.2}")
    } else {
        format!("${v:.0}")
    }
}

fn minute(t: i64, tz: &TimeZone) -> String {
    Timestamp::from_second(t).map_or_else(
        |_| "?".into(),
        |t| {
            t.to_zoned(tz.clone())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

/// Columns of periods that fit beside a name in 120.
const PERIODS: usize = 8;

/// The trends as tables: a column for each of the latest periods, then how
/// the last whole one compares with the one before it.
pub fn trends(t: &Trends) -> String {
    let mut out = String::new();
    let o = &mut out;
    let whose = t
        .project
        .as_deref()
        .map(|p| format!(" in {p}"))
        .unwrap_or_default();
    let names = named(t.sources.iter().map(|s| &*s.name));
    line(o, format!("{names}{whose}, by {}", t.by.name()));
    line(
        o,
        "at API list prices; ~ is under way or cut short, and is left out of the change".into(),
    );
    let money: fn(f64) -> String = usd;
    let count: fn(f64) -> String = |v| {
        if v == 0.0 {
            "-".into()
        } else {
            format!("{v:.0}")
        }
    };
    let share: fn(f64) -> String = |v| format!("{:.0}%", 100.0 * v);
    trend(o, t, "COST", &t.all, Metric::Cost, money);
    if t.sources.len() > 1 {
        trend(o, t, "CLAUDE CODE AND PI", &t.sources, Metric::Cost, money);
    }
    trend(o, t, "WHO DID THE WORK", &t.who, Metric::Cost, money);
    trend(o, t, "COST OF A RUN", &t.who, Metric::Each, money);
    trend(o, t, "PROJECTS", &t.projects, Metric::Cost, money);
    trend(o, t, "MODELS", &t.models, Metric::Cost, money);
    trend(
        o,
        t,
        "PROMPT READ FROM CACHE",
        &t.all,
        Metric::Cached,
        share,
    );

    head(o, "COST OF AN ISSUE, where it ended");
    let from = t.periods.len().saturating_sub(PERIODS);
    let spreads = &t.issue_cost[from..];
    for (name, get) in [
        ("issues", (|s| s.count as f64) as fn(&Spread) -> f64),
        ("median", |s| s.median),
        ("one in ten over", |s| s.p90),
    ] {
        let show = if name == "issues" { count } else { money };
        let cells: String = spreads
            .iter()
            .map(|s| format!("{:>9}", show(get(s))))
            .collect();
        line(o, format!("  {}{cells}", fit(name, 34)));
    }
    trend(o, t, "REFUSED", &t.refused, Metric::Calls, count);
    trend(o, t, "FAILED", &t.failed, Metric::Calls, count);
    out
}

fn trend(
    o: &mut String,
    t: &Trends,
    title: &str,
    rows: &[Series],
    metric: Metric,
    show: fn(f64) -> String,
) {
    head(o, title);
    let from = t.periods.len().saturating_sub(PERIODS);
    let heads: String = t.periods[from..]
        .iter()
        .map(|p| {
            let name = match t.by {
                By::Day => p.from[5..].to_owned(),
                By::Week => p.name.clone(),
                By::Month => p.from[..7].to_owned(),
            };
            format!("{:>9}", if p.whole { name } else { format!("~{name}") })
        })
        .collect();
    line(o, format!("  {:34}{heads}{:>9}", "", "change"));
    for s in rows.iter().take(TOP) {
        let cells: String = s.points[from..]
            .iter()
            .map(|p| format!("{:>9}", p.get(metric).map_or("-".into(), show)))
            .collect();
        let change = s
            .change(metric, &t.periods)
            .and_then(rise)
            .map_or(String::new(), |r| format!("{:+.0}%", 100.0 * r));
        line(o, format!("  {}{cells}{change:>9}", fit(&s.name, 34)));
    }
    more(o, rows.len(), TOP);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_cut_only_when_it_does_not_fit() {
        assert_eq!(fit("abcd", 4), "abcd");
        assert_eq!(fit("abcde", 4), "abc…");
        assert_eq!(fit("ab", 4), "ab  ");
        assert_eq!(fit("日本語", 5), "日本…");
    }
}
