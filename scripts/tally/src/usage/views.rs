//! The five views. Each is drawn whole from the [`App`], and leaves in it
//! where clicks go and what there is to choose from.

use std::collections::BTreeMap;

use jiff::civil::Date;

use super::burnup::Window;
use super::canvas::{MOST, Rgb};
use super::charts::{self, Along, Mark, Show};
use super::counts::In;
use super::screen::{
    AMBER, BLUE, FAINT, GREEN, GREY, ORANGE, PINK, Rect, Screen, TEAL, TEXT, TRACK, VIOLET, bold,
    fg,
};
use super::{App, Group, Hit, View};
use crate::history::{self, Source};
use crate::limits;
use crate::report::Issue;
use crate::report::scan::Outcome;
use crate::report::trend::{self, By, Metric, Of, Period, Series, rise};

/// Told apart at a glance; orange and red are kept for what needs a look.
const COLOURS: [Rgb; 6] = [BLUE, VIOLET, TEAL, GREEN, AMBER, PINK];
const LEAST: (usize, usize) = (76, 22);
/// The rows of a table that are copied, and all down to the last on screen.
const COPIED: usize = 25;

pub fn draw(app: &mut App, cols: usize, rows: usize, cell: Option<(usize, usize)>) -> Screen {
    let mut sc = Screen::new(cols, rows, cell);
    app.hits.clear();
    app.table.clear();
    app.rows = 0;
    if cols < LEAST.0 || rows < LEAST.1 {
        let say = format!("usage needs {} columns by {} rows", LEAST.0, LEAST.1);
        sc.put(1, rows / 2, fg(GREY), &say);
        return sc;
    }
    let periods = trend::periods(app.by, app.count(), &app.days, app.today());
    app.periods = periods.len();
    // With nothing read yet, the period to open on is still to come.
    if !app.days.is_empty() {
        app.back = app.back.min(periods.len() - 1);
    }
    let shown = Shown::new(&periods, app);
    head(&mut sc, app, &shown);
    // No larger than a picture can be, so labels and clicks stay on theirs.
    let body = Rect::new(1, 2, (cols - 2).min(MOST), (rows - 4).min(MOST));
    // The plan's readings are kept apart from the history.
    let limits = app.view == View::Limits && !app.samples.is_empty();
    if app.days.is_empty() && !limits {
        let say = if app.reading {
            "Reading a year of transcripts. This once it takes a moment…"
        } else {
            "No transcripts to show yet."
        };
        sc.put(body.x, body.y + 1, fg(TEXT), say);
    } else {
        match app.view {
            View::Overview => overview(&mut sc, app, &shown, body),
            View::Trends | View::Wasted => trends(&mut sc, app, &shown, body),
            View::Issues => costs(&mut sc, app, &shown, body),
            View::Limits => windows(&mut sc, app, body),
        }
    }
    foot(&mut sc, app);
    sc
}

/// The periods on screen, and the cursor among them.
struct Shown<'a> {
    periods: &'a [Period],
    labels: Vec<String>,
    whole: Vec<bool>,
    cursor: usize,
}

impl<'a> Shown<'a> {
    fn new(periods: &'a [Period], app: &App) -> Self {
        let label = |p: &Period| match app.by {
            By::Day => {
                let day: Date = p.from.parse().unwrap_or_default();
                day.strftime("%-d %b").to_string()
            }
            By::Week => p.name.clone(),
            By::Month => p.name[..3].to_owned(),
        };
        Self {
            labels: periods.iter().map(label).collect(),
            whole: periods.iter().map(|p| p.whole).collect(),
            cursor: (periods.len() - 1).saturating_sub(app.back),
            periods,
        }
    }

    fn along(&self) -> Along<'_> {
        Along {
            labels: &self.labels,
            whole: &self.whole,
            cursor: self.cursor,
        }
    }

    /// `values` without those of periods that aren't over: a small line has no
    /// room to say that its last point is still to grow.
    fn over(&self, values: &[Option<f64>]) -> Vec<Option<f64>> {
        let each = values.iter().zip(&self.whole);
        each.map(|(v, whole)| v.filter(|_| *whole)).collect()
    }

    /// What there is to count, for `app.counts`.
    fn of<'b>(&'b self, app: &'b App) -> In<'b> {
        In {
            days: &app.days,
            periods: self.periods,
            project: app.project.as_deref(),
        }
    }

    fn now(&self) -> &Period {
        &self.periods[self.cursor]
    }

    /// How `get` changed into the cursor's period from the one before.
    fn change(&self, get: impl Fn(usize) -> Option<f64>) -> Change {
        if !self.now().whole {
            return Change::SoFar;
        }
        let before = self.cursor.checked_sub(1).filter(|i| self.whole[*i]);
        before
            .and_then(|i| rise((get(i)?, get(self.cursor)?)))
            .map_or(Change::Unknown, Change::By)
    }
}

enum Change {
    By(f64),
    /// The period is under way or cut short: nothing to compare.
    SoFar,
    Unknown,
}

impl Change {
    fn text(&self) -> String {
        match self {
            Change::By(r) if r.abs() < 0.005 => "=".into(),
            // Past tenfold the number says nothing more.
            Change::By(r) if *r > 9.99 => "▲ >10×".into(),
            Change::By(r) if *r > 0.0 => format!("▲ {:.0}%", 100.0 * r),
            Change::By(r) => format!("▼ {:.0}%", -100.0 * r),
            Change::SoFar => "so far".into(),
            Change::Unknown => String::new(),
        }
    }

    /// Orange for a clear turn for the worse, green for the better.
    fn rgb(&self, more_is_worse: bool) -> Rgb {
        match self {
            Change::By(r) if r.abs() >= 0.1 && (*r > 0.0) == more_is_worse => ORANGE,
            Change::By(r) if r.abs() >= 0.1 => GREEN,
            _ => GREY,
        }
    }
}

pub fn usd(v: f64) -> String {
    match v {
        0.0 => "$0".into(),
        v if v < 9.995 => format!("${v:.2}"),
        v if v < 999.5 => format!("${v:.0}"),
        v => {
            let v = v.round() as u64;
            format!("${},{:03}", v / 1000, v % 1000)
        }
    }
}

/// Short enough for a chart's scale.
fn usd_short(v: f64) -> String {
    match v {
        v if v >= 10_000.0 => format!("${:.0}k", v / 1000.0),
        v if v >= 1000.0 => format!("${}k", trim(v / 1000.0)),
        v => format!("${}", trim(v)),
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn count(v: f64) -> String {
    match v {
        v if v >= 10_000.0 => format!("{:.0}k", v / 1000.0),
        v if v >= 1000.0 => format!("{},{:03}", v as u64 / 1000, v as u64 % 1000),
        v if v >= 100.0 => format!("{v:.0}"),
        v => format!("{}", (v * 10.0).round() / 10.0),
    }
}

fn share(v: f64) -> String {
    format!("{:.0}%", 100.0 * v)
}

fn head(sc: &mut Screen, app: &mut App, shown: &Shown) {
    let mut x = 1;
    for (i, (view, name)) in View::ALL.iter().enumerate() {
        let on = *view == app.view;
        let end = sc.put(
            x,
            0,
            fg(if on { ORANGE } else { FAINT }),
            &format!("{} ", i + 1),
        );
        let end = sc.put(end, 0, if on { bold(ORANGE) } else { fg(GREY) }, name);
        app.hits
            .push((Rect::new(x, 0, end - x, 1), Hit::View(*view)));
        x = end + 3;
    }
    if app.view == View::Limits {
        return;
    }
    let project = app.project.as_deref().unwrap_or("all projects");
    let project = match app.source {
        Some(source) => format!("{} · {project}", source.name()),
        None => project.to_owned(),
    };
    let p = shown.now();
    let dates = if p.from == p.through {
        p.from.clone()
    } else {
        format!("{} to {}", p.from, p.through)
    };
    let by = app.by.name();
    // As much as there is room for.
    let says = [
        format!("{project} · by {by} · {dates}"),
        format!("{project} · {dates}"),
        format!("{project} · {}", p.name),
    ];
    let room = sc.cols.saturating_sub(x + 1);
    let wide = |s: &String| s.chars().count();
    let say = says.iter().find(|s| wide(s) <= room).unwrap_or(&says[2]);
    let wide = wide(say).min(room);
    sc.put_in(sc.cols - 1 - wide, 0, wide, fg(TEXT), say);
}

fn foot(sc: &mut Screen, app: &App) {
    let y = sc.rows - 1;
    if let Some(said) = &app.said {
        sc.put(1, y, fg(GREEN), said);
        return;
    }
    let mut keys = vec![];
    if app.view != View::Limits {
        keys.extend([
            ("←→", app.by.name()),
            ("↑↓", "row"),
            ("b", "day/week/month"),
        ]);
        keys.extend([("p", "project"), ("s", "Claude/pi")]);
    }
    match app.view {
        View::Trends => keys.extend([("g", "model/who/project/source"), ("m", "measure")]),
        View::Wasted => keys.push(("g", "refused/failed/checks")),
        View::Overview => keys.extend([("g", "group"), ("⏎", "trend")]),
        _ => {}
    }
    keys.extend([("y", "copy"), ("r", "refresh"), ("q", "close")]);
    let mut x = 1;
    for (key, does) in keys {
        if x + key.chars().count() + does.len() + 1 >= sc.cols {
            break;
        }
        x = sc.put(x, y, fg(TEXT), key);
        x = sc.put(x + 1, y, fg(GREY), does) + 3;
    }
    if app.reading && x + 9 < sc.cols {
        sc.put_right(sc.cols - 1, y, fg(FAINT), "reading…");
    }
}

fn title(sc: &mut Screen, x: usize, y: usize, text: &str, note: &str) {
    let end = sc.put(x, y, bold(TEXT), text);
    sc.put(end + 2, y, fg(GREY), note);
}

/// The totals across the top, what the work was by model or another group,
/// and under that the period's own lists.
fn overview(sc: &mut Screen, app: &mut App, shown: &Shown, body: Rect) {
    let project = app.project.clone();
    let project = project.as_deref();
    let of = |of| app.counts.series(shown.of(app), of);
    let n = shown.periods.len();
    // Beside the group is the projects' list, unless they are the group.
    let beside = match app.group {
        Group::Project => Group::Model,
        _ => Group::Project,
    };
    let (all, each, others) = (of(Of::All), of(app.group.of().0), of(beside.of().0));
    let missed = |outcome| {
        let each = of(Of::Missed(outcome));
        let sum = |i: usize| each.iter().map(|s| s.points[i].calls as f64).sum();
        (0..n).map(|i| Some(sum(i))).collect::<Vec<Option<f64>>>()
    };
    let of_all = |m: Metric| -> Vec<Option<f64>> {
        let points = all.first().map(|s| &s.points);
        (0..n).map(|i| points.and_then(|p| p[i].get(m))).collect()
    };
    let issue: Vec<Option<f64>> =
        trend::issue_cost(&app.counts.issues(shown.of(app)), shown.periods)
            .iter()
            .map(|s| (s.count > 0).then_some(s.median))
            .collect();
    let tiles: [(&str, Vec<Option<f64>>, Show, bool); 5] = [
        ("cost", of_all(Metric::Cost), usd, true),
        ("median issue", issue, usd, true),
        ("refused calls", missed(Outcome::Refused), count, true),
        ("failed calls", missed(Outcome::Failed), count, true),
        ("prompt from cache", of_all(Metric::Cached), share, false),
    ];
    let wide = body.w / tiles.len();
    for (i, (name, values, show, worse)) in tiles.iter().enumerate() {
        let x = body.x + i * wide;
        sc.put_in(x, body.y, wide - 2, fg(GREY), name);
        let value = values[shown.cursor].map_or("–".into(), show);
        let end = sc.put(x, body.y + 1, bold(TEXT), &value);
        let change = shown.change(|i| values[i]);
        sc.put_in(
            end + 2,
            body.y + 1,
            (x + wide).saturating_sub(end + 3),
            fg(change.rgb(*worse)),
            &change.text(),
        );
        let at = Rect::new(x, body.y + 2, wide - 3, 2);
        charts::sparks(sc, at, &[(BLUE, shown.over(values))], shown.cursor);
    }

    let top = body.y + 5;
    let left = body.h - 5;
    let lists = (left * 2 / 5).clamp(6, 13);
    let colour = |i: usize| COLOURS.get(i).copied().unwrap_or(FAINT);
    let mut layers: Vec<(Rgb, Vec<f64>)> = each
        .iter()
        .take(COLOURS.len())
        .enumerate()
        .map(|(i, s)| {
            let cost = s.points.iter().map(|p| p.value.total());
            (colour(i), cost.collect())
        })
        .collect();
    let rest = |i: usize| {
        let rest = each.iter().skip(COLOURS.len());
        rest.map(|s| s.points[i].value.total()).sum()
    };
    layers.push((FAINT, (0..n).map(rest).collect()));
    let at = Rect::new(body.x, top, body.w, left - lists - 1);
    let hits = charts::stacked(sc, at, &layers, &shown.along(), usd_short);
    app.hits.extend(
        hits.into_iter()
            .enumerate()
            .map(|(i, r)| (r, Hit::Period(i))),
    );

    let y = top + left - lists;
    let rows = lists - 1;
    // The week by the hour takes 24 squares two cells wide, and its days.
    let hours = body.w >= 150;
    let when = if hours { 24 * 2 + 5 } else { 0 };
    let half = (body.w - when) / 2;
    list(
        sc,
        app,
        shown,
        &each,
        Rect::new(body.x, y, half - 3, rows + 1),
        app.group,
        true,
    );
    let at = Rect::new(body.x + half, y, half - 3, rows + 1);
    list(sc, app, shown, &others, at, beside, false);
    if hours {
        let x = body.x + body.w - when;
        title(sc, x, y, "When", "by the hour");
        let mut week = [[0.0; 24]; 7];
        let now = shown.now();
        for d in crate::report::between(&app.days, &now.from, &now.through) {
            let Ok(day) = d.day.parse::<Date>() else {
                continue;
            };
            let row = &mut week[day.weekday().to_monday_zero_offset() as usize];
            let ours = |w: &&history::Work| project.is_none_or(|p| w.project == p);
            for (h, usd) in d.work.iter().filter(ours).flat_map(|w| &w.hours) {
                row[usize::from(*h).min(23)] += usd;
            }
        }
        let tall = 7.min(rows.saturating_sub(1));
        for (i, d) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][..tall]
            .iter()
            .enumerate()
        {
            sc.put(x, y + 1 + i, fg(GREY), d);
        }
        charts::heat(sc, Rect::new(x + 4, y + 1, 48, tall), &week);
        for h in [0, 6, 12, 18] {
            sc.put(x + 4 + 2 * h, y + 1 + tall, fg(GREY), &format!("{h:02}"));
        }
    }
}

/// The dearest of `all` in the cursor's period, with a pill for each one's
/// part. `keys` lets rows be chosen, and matches the chart's colours.
fn list(
    sc: &mut Screen,
    app: &mut App,
    shown: &Shown,
    all: &[Series],
    at: Rect,
    group: Group,
    keys: bool,
) {
    let name = group.of().1;
    title(sc, at.x, at.y, name, "");
    let i = shown.cursor;
    let cost = |s: &Series| s.points[i].value.total();
    let mut rows: Vec<(usize, &Series)> = all
        .iter()
        .enumerate()
        .filter(|(_, s)| cost(s) > 0.0)
        .collect();
    rows.sort_by(|a, b| cost(b.1).total_cmp(&cost(a.1)));
    rows.truncate(at.h - 1);
    let sum: f64 = all.iter().map(cost).sum();
    let (value, change) = (8, 9);
    let label = (at.w * 2 / 5).clamp(14, 30);
    let bar = Rect::new(
        at.x + label + 1,
        at.y + 1,
        at.w.saturating_sub(label + value + change + 3),
        rows.len(),
    );
    if keys {
        app.rows = rows.len();
        // The row stays on its name when another period sorts them anew.
        let named = |c: &String| rows.iter().position(|r| r.1.name == *c);
        app.row = app.chosen.as_ref().and_then(named).unwrap_or(app.row);
        app.row = app.row.min(rows.len().saturating_sub(1));
        app.chosen = rows.get(app.row).map(|r| r.1.name.clone());
        app.table = format!(
            "| {name} | {} | change |\n|---|---|---|\n",
            shown.now().name
        );
    }
    let mut parts = Vec::new();
    for (r, (rank, s)) in rows.iter().enumerate() {
        let y = at.y + 1 + r;
        let rgb = match (keys, COLOURS.get(*rank)) {
            (true, Some(c)) => *c,
            (true, None) => GREY,
            (false, _) => BLUE,
        };
        if keys && r == app.row {
            sc.shade(Rect::new(at.x, y, at.w, 1), TRACK);
        }
        let mut x = at.x;
        if keys {
            x = sc.put(x, y, fg(rgb), "■") + 1;
        }
        sc.put_in(x, y, at.x + label - x, fg(TEXT), group.short(&s.name));
        let delta = shown.change(|i| Some(cost_at(s, i)));
        sc.put_right(at.x + at.w - change, y, fg(TEXT), &usd(cost(s)));
        sc.put_right(at.x + at.w, y, fg(delta.rgb(true)), &delta.text());
        parts.push(vec![(rgb, cost(s) / sum.max(f64::MIN_POSITIVE))]);
        if keys {
            app.hits.push((Rect::new(at.x, y, at.w, 1), Hit::Row(r)));
            app.table += &format!("| {} | {} | {} |\n", s.name, usd(cost(s)), delta.text());
        }
    }
    charts::pills(sc, bar, &parts);
}

fn cost_at(s: &Series, i: usize) -> f64 {
    s.points[i].value.total()
}

fn measure(m: Metric) -> (&'static str, Show, Show) {
    match m {
        Metric::Cost => ("cost", usd, usd_short),
        Metric::Each => ("cost of a run", usd, usd_short),
        Metric::Runs => ("runs", count, count),
        Metric::Calls => ("replies", count, count),
        Metric::Cached => ("prompt read from cache", share, share),
    }
}

/// One thing's line over time, above the list it is chosen from.
fn trends(sc: &mut Screen, app: &mut App, shown: &Shown, body: Rect) {
    let wasted = app.view == View::Wasted;
    let (of, name, metric) = match (wasted, app.group, app.outcome) {
        (true, _, Outcome::Failed) => (Of::Missed(Outcome::Failed), "Failed calls", Metric::Calls),
        (true, _, Outcome::Check) => {
            let of = Of::Missed(Outcome::Check);
            (of, "Failed tests, lints and builds", Metric::Calls)
        }
        (true, ..) => (Of::Missed(Outcome::Refused), "Refused calls", Metric::Calls),
        (false, group, _) => {
            let (of, name) = group.of();
            (of, name, app.metric)
        }
    };
    let (what, show, short) = if wasted {
        ("", count as Show, count as Show)
    } else {
        measure(metric)
    };
    let each = app.counts.series(shown.of(app), of);
    let mut every = Vec::new();
    if !wasted {
        every.clone_from(&app.counts.series(shown.of(app), Of::All));
        for s in &mut every {
            s.name = "everything".into();
        }
    }
    let all: Vec<&Series> = every.iter().chain(each.iter()).collect();
    app.rows = all.len();
    if let Some(at) = app
        .chosen
        .as_ref()
        .and_then(|c| all.iter().position(|s| s.name == *c))
    {
        app.row = at;
    }
    app.row = app.row.min(all.len().saturating_sub(1));
    let Some(chosen) = all.get(app.row) else {
        title(sc, body.x, body.y, name, "none in these periods");
        return;
    };
    app.chosen = Some(chosen.name.clone());

    let end = sc.put(body.x, body.y, bold(TEXT), name);
    let end = sc.put(end + 2, body.y, fg(GREY), what);
    let values: Vec<Option<f64>> = chosen.points.iter().map(|p| p.get(metric)).collect();
    let whole: Vec<f64> = values
        .iter()
        .zip(&shown.whole)
        .filter_map(|(v, w)| v.filter(|_| *w))
        .collect();
    let mean = (whole.len() > 1).then(|| whole.iter().sum::<f64>() / whole.len() as f64);
    if let Some(mean) = mean {
        let say = format!("┄ mean {}", show(mean));
        let x = (body.x + body.w).saturating_sub(say.chars().count());
        if x > end + 2 {
            sc.put(x, body.y, fg(GREY), &say);
        }
    }
    let notes = if wasted { 3 } else { 1 };
    // A short list leaves its room to the chart.
    let room = body.h - notes - 3;
    let tall = (room / 2).max(room.saturating_sub(all.len() + 1));
    if wasted {
        let each = app.counts.wastes(shown.of(app), app.outcome, shown.now());
        let named = |w: &&crate::report::Waste| waste_name(&w.what, &w.why) == chosen.name;
        for (i, line) in wrap(&chosen.name, body.w, 2).iter().enumerate() {
            sc.put(body.x, body.y + 1 + i, fg(ORANGE), line);
        }
        let by = each
            .iter()
            .find(named)
            .map_or("none in this period".into(), |w| {
                let mut by: Vec<_> = w.by.iter().collect();
                by.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
                let by: Vec<String> = by
                    .iter()
                    .take(5)
                    .map(|(who, n)| format!("{who} {n}"))
                    .collect();
                let sessions = if w.sessions == 1 {
                    "session"
                } else {
                    "sessions"
                };
                format!(
                    "{} in {} {sessions}: {}",
                    w.count,
                    w.sessions,
                    by.join(", ")
                )
            });
        sc.put_in(body.x, body.y + 3, body.w, fg(GREY), &by);
    } else {
        let v = values[shown.cursor].map_or("–".into(), show);
        let name = app.group.short(&chosen.name);
        let end = sc.put(body.x, body.y + 1, fg(ORANGE), name);
        let end = sc.put(end + 2, body.y + 1, bold(TEXT), &v);
        let change = shown.change(|i| values[i]);
        let rgb = change.rgb(metric != Metric::Cached);
        sc.put(end + 2, body.y + 1, fg(rgb), &change.text());
    }
    let at = Rect::new(body.x, body.y + notes + 1, body.w, tall);
    let hits = charts::curve(sc, at, &values, BLUE, mean, &shown.along(), short);
    app.hits.extend(
        hits.into_iter()
            .enumerate()
            .map(|(i, r)| (r, Hit::Period(i))),
    );

    // The list: a name, its line, this period's value, how it changed, and
    // the sum of all shown where values add up.
    let y = at.y + at.h + 1;
    let rows = (body.y + body.h).saturating_sub(y + 1);
    let from = scroll(app.row, all.len(), rows);
    let adds = matches!(metric, Metric::Cost | Metric::Calls);
    let (value, change, total) = (9, 10, if adds { 12 } else { 0 });
    let named = all
        .iter()
        .map(|s| s.name.chars().count())
        .max()
        .unwrap_or(0)
        + 2;
    let label = named.clamp(20, body.w / 2);
    let spark = body.w - label - value - change - total - 4;
    let edge = body.x + body.w;
    let columns = [
        (edge - change - total, shown.now().name.clone()),
        (edge - total, "change".into()),
        (
            edge,
            if adds {
                "all shown".into()
            } else {
                String::new()
            },
        ),
    ];
    for (end, name) in &columns {
        sc.put_right(*end, y, fg(GREY), name);
    }
    app.table = format!(
        "{name}, {what}\n\n| | {} | change |\n|---|---|---|\n",
        shown.labels.join(" | ")
    );
    app.table = app
        .table
        .replace("|---|---|---|", &"|---".repeat(shown.labels.len() + 2));
    app.table = app.table.replacen("|---\n", "|---|\n", 1);
    let mut lines = Vec::new();
    for (r, s) in all.iter().enumerate().skip(from).take(rows) {
        let y = y + 1 + r - from;
        let row = Rect::new(body.x, y, body.w, 1);
        if r == app.row {
            sc.shade(row, TRACK);
        }
        app.hits.push((row, Hit::Row(r)));
        let get = |i: usize| s.points[i].get(metric);
        let name = if wasted {
            &s.name
        } else {
            app.group.short(&s.name)
        };
        sc.put_in(body.x + 1, y, label - 1, fg(TEXT), name);
        let v = get(shown.cursor);
        let style = if v.is_some_and(|v| v > 0.0) {
            TEXT
        } else {
            FAINT
        };
        sc.put_right(
            edge - change - total,
            y,
            fg(style),
            &v.map_or("–".into(), show),
        );
        let delta = shown.change(get);
        let rgb = delta.rgb(metric != Metric::Cached);
        sc.put_right(edge - total, y, fg(rgb), &delta.text());
        if adds {
            sc.put_right(edge, y, fg(GREY), &show(s.total(metric)));
        }
        let rgb = if r == app.row { ORANGE } else { BLUE };
        let values: Vec<Option<f64>> = (0..s.points.len()).map(get).collect();
        lines.push((rgb, shown.over(&values)));
    }
    let at = Rect::new(body.x + label + 1, y + 1, spark, lines.len());
    charts::sparks(sc, at, &lines, shown.cursor);
    for s in all.iter().take(COPIED.max(from + rows)) {
        let cells: Vec<String> = s
            .points
            .iter()
            .map(|p| p.get(metric).map_or("–".into(), show))
            .collect();
        let delta = shown.change(|i| s.points[i].get(metric)).text();
        app.table += &format!(
            "| {} | {} | {delta} |\n",
            s.name.replace('|', "\\|"),
            cells.join(" | ")
        );
    }
}

fn waste_name(what: &str, why: &str) -> String {
    if why.is_empty() {
        what.into()
    } else {
        format!("{what}: {why}")
    }
}

/// The first row shown so that `row` is on screen, a third down where it can be.
fn scroll(row: usize, all: usize, shown: usize) -> usize {
    row.saturating_sub(shown / 3).min(all.saturating_sub(shown))
}

/// `text` in at most `most` lines of `width`, broken between words.
fn wrap(text: &str, width: usize, most: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.last_mut().expect("never empty");
        let wide = last.chars().count() + word.chars().count() + 1;
        if last.is_empty() || wide <= width || lines.len() == most {
            let last = lines.last_mut().expect("never empty");
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(word);
        } else {
            lines.push(word.into());
        }
    }
    lines
}

/// What each issue cost, as a dot where it ended, over the list of those that
/// ended in the cursor's period.
fn costs(sc: &mut Screen, app: &mut App, shown: &Shown, body: Rect) {
    let every = app.counts.issues(shown.of(app));
    let place = |i: &Issue| {
        let at = shown
            .periods
            .iter()
            .position(|p| p.from <= i.last && i.last <= p.through)?;
        let p = &shown.periods[at];
        let (from, last): (Date, Date) = (p.from.parse().ok()?, i.last.parse().ok()?);
        let through: Date = p.through.parse().ok()?;
        let days = |a: Date, b: Date| a.until(b).map_or(0, |s| s.get_days()) as f64;
        Some((
            at,
            at as f64 + (days(from, last) + 0.5) / (days(from, through) + 1.0),
        ))
    };
    let mut names: BTreeMap<&str, f64> = BTreeMap::new();
    for i in every.iter() {
        *names.entry(&i.project).or_default() += i.value.total();
    }
    let mut names: Vec<(&str, f64)> = names.into_iter().collect();
    names.sort_by(|a, b| b.1.total_cmp(&a.1));
    let colour = |p: &str| {
        let at = names.iter().position(|n| n.0 == p);
        at.and_then(|i| COLOURS.get(i)).copied().unwrap_or(GREY)
    };
    let placed: Vec<(&Issue, usize, f64)> = every
        .iter()
        .filter_map(|i| place(i).map(|(at, x)| (i, at, x)))
        .collect();
    let list: Vec<usize> = (0..placed.len())
        .filter(|n| placed[*n].1 == shown.cursor)
        .collect();
    app.rows = list.len();
    app.row = app.row.min(list.len().saturating_sub(1));

    let spread = trend::issue_cost(&every, shown.periods);
    let now = spread[shown.cursor];
    title(
        sc,
        body.x,
        body.y,
        "What an issue costs",
        "each on its last day; a line up is ten times as much",
    );
    let line = if now.count == 0 {
        "no issue ended in this period".to_owned()
    } else {
        let issues = if now.count == 1 { "issue" } else { "issues" };
        format!(
            "{} {issues}: median {}, one in ten over {}, most {}",
            now.count,
            usd(now.median),
            usd(now.p90),
            usd(now.max)
        )
    };
    let end = sc.put(body.x, body.y + 1, fg(TEXT), &line);
    let median = |i: usize| (spread[i].count > 0).then_some(spread[i].median);
    let change = shown.change(median);
    sc.put(end + 2, body.y + 1, fg(change.rgb(true)), &change.text());
    // The projects' colours, as room allows.
    let mut x = body.x;
    for (name, _) in names.iter().take(COLOURS.len()) {
        if x + name.chars().count() + 4 > body.x + body.w {
            break;
        }
        x = sc.put(x, body.y + 2, fg(colour(name)), "●");
        x = sc.put(x + 1, body.y + 2, fg(GREY), name) + 2;
    }
    if x + 8 < body.x + body.w {
        sc.put(x, body.y + 2, fg(GREY), "━ median");
    }

    // Beside one another within their day, so they don't stand in one line.
    let day = match app.by {
        By::Day => 1.0,
        By::Week => 1.0 / 7.0,
        By::Month => 1.0 / 31.0,
    };
    let aside = |n: usize| ((n as f64 * 0.618).fract() - 0.5) * 0.7 * day;
    let marks: Vec<Mark> = placed
        .iter()
        .enumerate()
        .map(|(n, (i, _, x))| Mark {
            x: *x + aside(n),
            value: i.value.total(),
            rgb: colour(&i.project),
        })
        .collect();
    let medians: Vec<Option<f64>> = (0..spread.len()).map(median).collect();
    let medians = shown.over(&medians);
    let tall = (body.h - 5) / 2;
    let at = Rect::new(body.x, body.y + 4, body.w, tall);
    let chosen = list.get(app.row).copied();
    let hits = charts::scatter(sc, at, &marks, &medians, chosen, &shown.along(), usd_short);
    app.hits.extend(
        hits.into_iter()
            .enumerate()
            .map(|(i, r)| (r, Hit::Period(i))),
    );

    let y = at.y + at.h + 1;
    let rows = (body.y + body.h).saturating_sub(y + 1);
    let from = scroll(app.row, list.len(), rows);
    const NUMBERS: [(&str, usize); 6] = [
        ("cost", 8),
        ("agents", 8),
        ("reviews", 9),
        ("compacted", 11),
        ("refused", 9),
        ("failed", 8),
    ];
    let numbers: usize = NUMBERS.iter().map(|n| n.1).sum();
    let label = body.w.saturating_sub(numbers + 2).min(24);
    let split = body.w.saturating_sub(label + numbers + 2);
    let mut x = body.x + label + split;
    let mut legend = body.x + label;
    for (rgb, name) in [(BLUE, "main"), (VIOLET, "agents"), (TEAL, "reviewers")] {
        if legend + name.len() + 4 < x {
            legend = sc.put(legend, y, fg(rgb), "■") + 1;
            legend = sc.put(legend, y, fg(GREY), name) + 2;
        }
    }
    app.table =
        String::from("| issue | cost | agents | reviews | compacted | refused | failed | days |\n");
    app.table += "|---|---|---|---|---|---|---|---|\n";
    for (name, wide) in NUMBERS {
        x += wide;
        sc.put_right(x, y, fg(GREY), name);
    }
    let dearest = list.first().map_or(1.0, |i| placed[*i].0.value.total());
    let mut parts = Vec::new();
    for (r, i) in list.iter().map(|i| placed[*i].0).enumerate() {
        let cells = [
            usd(i.value.total()),
            i.agents.to_string(),
            i.reviews.to_string(),
            i.compactions.to_string(),
            i.refused.to_string(),
            i.failed.to_string(),
        ];
        if r < COPIED.max(from + rows) {
            app.table += &format!(
                "| {} {} | {} | {} to {} |\n",
                i.project,
                i.issue,
                cells.join(" | "),
                i.first,
                i.last
            );
        }
        if r < from || r >= from + rows {
            continue;
        }
        let y = y + 1 + r - from;
        let row = Rect::new(body.x, y, body.w, 1);
        if r == app.row {
            sc.shade(row, TRACK);
        }
        app.hits.push((row, Hit::Row(r)));
        let at = sc.put(body.x + 1, y, fg(colour(&i.project)), "●");
        // The project gives way: the number is what tells two issues apart.
        let room = (label - 4).saturating_sub(i.issue.len() + 1);
        let at = sc.put_in(at + 1, y, room, fg(TEXT), &i.project);
        sc.put(at + 1, y, fg(TEXT), &i.issue);
        let mut x = body.x + label + split;
        for (n, ((_, wide), cell)) in NUMBERS.iter().zip(&cells).enumerate() {
            x += wide;
            let rgb = match (n, cell.as_str()) {
                (0, _) => TEXT,
                (_, "0") => FAINT,
                _ => GREY,
            };
            sc.put_right(x, y, fg(rgb), cell);
        }
        let part = |is: &dyn Fn(&str) -> bool| {
            let sum: f64 = i.by.iter().filter(|(w, _)| is(w)).map(|(_, v)| v).sum();
            sum / dearest
        };
        parts.push(vec![
            (BLUE, part(&is_main)),
            (VIOLET, part(&|w| !is_main(w) && !w.contains("reviewer"))),
            (TEAL, part(&|w| !is_main(w) && w.contains("reviewer"))),
        ]);
    }
    if split > 6 {
        let at = Rect::new(body.x + label, y + 1, split - 1, parts.len());
        charts::pills(sc, at, &parts);
    }
}

/// Whether a person's own session did it, and not a subagent.
fn is_main(who: &str) -> bool {
    who.starts_with("main") || who == "pi"
}

/// The plan windows open now, and how full the ones before them got.
fn windows(sc: &mut Screen, app: &mut App, body: Rect) {
    const EACH: [(&str, &str, i64); 2] = [
        ("seven_day", "7 days", 7 * 86400),
        ("five_hour", "5 hours", 5 * 3600),
    ];
    let mut work: Vec<(i64, f64)> = Vec::new();
    let recent = app.all.len().saturating_sub(9);
    for d in &app.all[recent..] {
        let mut hours = [0.0; 24];
        // The plan is read from Claude Code, so it is set beside its work alone.
        let ours = d.work.iter().filter(|w| w.source == Source::Claude);
        for (h, usd) in ours.flat_map(|w| &w.hours) {
            hours[usize::from(*h).min(23)] += usd;
        }
        let at = |h: u8| Some((history::hour(&d.day, h, &app.tz)?, hours[usize::from(h)]));
        work.extend((0..24).filter_map(at));
    }
    let past = limits::periods(&app.samples);
    app.table = String::from("| window | resets | peak |\n|---|---|---|\n");
    // A plan may have only one of them, which then has the screen.
    let seen = |name: &str| app.samples.iter().any(|s| s.window == name);
    let mut each: Vec<_> = EACH.into_iter().filter(|e| seen(e.0)).collect();
    if each.is_empty() {
        each.push(EACH[0]);
    }
    let tall = (body.h / each.len()).min(44);
    for (n, (name, label, length)) in each.into_iter().enumerate() {
        let y = body.y + n * tall;
        let side = (body.w / 4).clamp(18, 44);
        let at = Rect::new(body.x, y + 1, body.w - side - 3, tall - 4);
        match Window::open(name, length, &app.samples, &work, app.now) {
            Some(w) => window(sc, app, &w, label, at),
            None => title(sc, body.x, y, label, "no reading of an open window yet"),
        }
        let x = body.x + body.w - side;
        let ended: Vec<&limits::Period> = past
            .iter()
            .filter(|p| p.window == name && p.reset <= app.now)
            .collect();
        let most = if length > 86400 { 12 } else { 24 };
        let ended = &ended[ended.len().saturating_sub(most)..];
        let note = if ended.is_empty() {
            "none seen yet"
        } else {
            "how full they got"
        };
        title(sc, x, y, "Before", note);
        let peaks: Vec<f64> = ended.iter().map(|p| p.peak).collect();
        let wide = charts::peaks(sc, Rect::new(x, y + 1, side, tall - 4), &peaks);
        if let (Some(a), Some(b)) = (ended.first(), ended.last()) {
            let day =
                |t: i64| history::at(t, &app.tz).map_or(String::new(), |d| d.0[5..].to_owned());
            sc.put(x, y + tall - 3, fg(GREY), &day(a.reset));
            if ended.len() > 3 {
                let end = x + wide.clamp(12, side);
                sc.put_right(end, y + tall - 3, fg(GREY), &day(b.reset));
            }
        }
        for p in ended {
            let day = history::at(p.reset, &app.tz).map_or(String::new(), |d| d.0);
            app.table += &format!("| {label} | {day} | {} |\n", share(p.peak));
        }
    }
}

/// One open window: its numbers above the chart, its days below.
fn window(sc: &mut Screen, app: &App, w: &Window, label: &str, at: Rect) {
    let y = at.y - 1;
    let end = sc.put(at.x, y, bold(TEXT), label);
    let end = sc.put(end + 2, y, bold(w.rgb()), &share(w.used));
    let left = format!(
        "used · {} left · resets in {}",
        share(1.0 - w.used),
        span(w.reset - app.now)
    );
    let end = sc.put(end + 1, y, fg(GREY), &left);
    let (rgb, ahead) = match w.out_at() {
        Some(t) if t > app.now => (ORANGE, format!("at this pace out in {}", span(t - app.now))),
        Some(_) => (ORANGE, "used up".into()),
        None => (
            GREY,
            format!("at this pace {} at the reset", share(w.at_reset())),
        ),
    };
    sc.put_in(
        end + 2,
        y,
        (at.x + at.w).saturating_sub(end + 2),
        fg(rgb),
        &ahead,
    );
    let mut c = sc.canvas(at);
    w.draw(&mut c, sc.scale(), &app.tz);
    let bucket = span(w.bucket((c.w as f64 / sc.scale()) as usize));
    sc.lay(at, c);
    let mut free = at.x;
    for (t, name) in w.ticks(&app.tz) {
        let x = at.x + (w.along(t) * at.w as f64).round() as usize;
        if x >= free && x + name.len() <= at.x + at.w {
            free = sc.put(x, at.y + at.h, fg(GREY), &name) + 1;
        }
    }
    let legend = format!("▇ used in each {bucket} · ╱ an even pace · ┄ the pace so far");
    sc.put_in(at.x, at.y + at.h + 1, at.w, fg(FAINT), &legend);
}

/// `3d 4h`, `2h 10m`, `5m`.
fn span(secs: i64) -> String {
    let m = secs.max(0) / 60;
    match (m / 1440, m / 60 % 24, m % 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, 0) => format!("{h}h"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use jiff::tz::TimeZone;

    use super::*;
    use crate::usage::demo;
    use crate::usage::term::Key;

    /// Wednesday 2026-12-16, 14:00 UTC.
    const NOW: i64 = 1_797_429_600;

    fn app() -> App {
        let days = demo::days(NOW, &TimeZone::UTC);
        App::new(days, demo::samples(NOW), TimeZone::UTC, NOW)
    }

    fn shot(app: &mut App) -> String {
        draw(app, 160, 48, Some((8, 18))).text()
    }

    fn press(app: &mut App, keys: &str) -> String {
        let mut last = shot(app);
        for c in keys.chars() {
            assert!(app.press(match c {
                '<' => Key::Left,
                '>' => Key::Right,
                'v' => Key::Down,
                '^' => Key::Up,
                '.' => Key::Enter,
                c => Key::Char(c),
            }));
            last = shot(app);
        }
        last
    }

    #[test]
    fn it_opens_on_the_last_week_that_is_over() {
        let mut app = app();
        assert!(shot(&mut app).contains("2026-12-07 to 2026-12-13"));
        let now = press(&mut app, ">");
        assert!(now.contains("2026-12-14 to 2026-12-20") && now.contains("so far"));
        assert!(
            !now.contains('▲'),
            "a week under way isn't compared:\n{now}"
        );
    }

    #[test]
    fn every_view_draws_at_any_size_with_and_without_pictures() {
        let sizes = [
            (20, 5, None),
            (76, 22, Some((4, 9))),
            (100, 30, None),
            (230, 70, Some((4, 9))),
        ];
        for (cols, rows, cell) in sizes {
            let mut app = app();
            for by in [By::Day, By::Week, By::Month] {
                app.by = by;
                for (view, _) in View::ALL {
                    app.go(view);
                    let sc = draw(&mut app, cols, rows, cell);
                    assert_eq!(sc.text().lines().count(), rows);
                    let ids: Vec<u8> = (70..).take(sc.pictures().count()).collect();
                    assert_eq!(sc.lines(&ids).len(), rows);
                }
            }
        }
    }

    #[test]
    fn nothing_kept_yet_says_so_in_every_view() {
        let mut app = App::new(Vec::new(), Vec::new(), TimeZone::UTC, NOW);
        for view in "12345".chars() {
            let text = press(&mut app, &view.to_string());
            assert!(text.contains("No transcripts to show yet"), "{text}");
        }
    }

    #[test]
    fn a_row_chosen_in_the_overview_is_the_one_in_trends() {
        let mut app = app();
        press(&mut app, "vv");
        let name = app.chosen.clone().unwrap();
        let text = press(&mut app, ".");
        assert!(text.contains("2 Trends"));
        assert_eq!(app.chosen, Some(name.clone()));
        assert!(
            text.lines()
                .nth(3)
                .unwrap()
                .trim_start()
                .starts_with(Group::Model.short(&name)),
            "{text}"
        );
    }

    #[test]
    fn it_opens_on_the_models_of_claude_code_and_pi_together() {
        let mut app = app();
        // The week under way: pi has joined by then.
        let text = press(&mut app, ">");
        assert!(
            text.contains("Models") && text.contains("Projects"),
            "{text}"
        );
        assert!(text.contains("■ opus-5-6") && text.contains("■ gpt-6.3-astra"));
        assert!(app.table.contains("| claude-opus-5-6 |"), "{}", app.table);
        assert!(press(&mut app, "s").contains("■ opus-5-6"));
        let pi = press(&mut app, "s");
        assert!(pi.contains("■ gpt-6.3-astra") && !pi.contains("opus-5-6"));
    }

    #[test]
    fn the_overview_and_the_trends_are_of_the_same_group() {
        let mut app = app();
        let who = press(&mut app, "g");
        assert!(who.contains("Who did the work") && who.contains("■ main/build"));
        assert!(press(&mut app, ".").contains("Who did the work"));
        // Projects aren't listed twice.
        let projects = press(&mut app, "1g");
        assert!(projects.contains("■ shop") && projects.contains("Models"));
        assert_eq!(projects.matches("Projects").count(), 1, "{projects}");
        assert!(press(&mut app, "g").contains("■ Claude Code"));
        assert!(press(&mut app, "g").contains("■ opus-5-6"));
    }

    #[test]
    fn a_chosen_row_stays_chosen_from_period_to_period_and_measure_to_measure() {
        let mut app = app();
        press(&mut app, "2vvv");
        let name = app.chosen.clone();
        press(&mut app, "<<m>");
        assert_eq!(app.chosen, name);
    }

    #[test]
    fn a_name_chosen_in_the_overview_is_kept_when_its_row_moves() {
        let mut app = app();
        press(&mut app, "gv");
        let (name, mut rows) = (app.chosen.clone(), BTreeSet::new());
        for _ in 0..8 {
            press(&mut app, "<");
            assert_eq!(app.chosen, name);
            rows.insert(app.row);
        }
        assert!(rows.len() > 1, "it was never on another row");
    }

    #[test]
    fn the_plan_shows_without_any_transcripts() {
        let mut app = App::new(Vec::new(), demo::samples(NOW), TimeZone::UTC, NOW);
        let text = press(&mut app, "5");
        assert!(
            text.contains("7 days") && !text.contains("No transcripts"),
            "{text}"
        );
    }

    #[test]
    fn the_smallest_screen_has_room_for_every_number_of_an_issue() {
        let mut app = app();
        app.go(View::Issues);
        let text = draw(&mut app, LEAST.0, LEAST.1, None).text();
        let names = text.lines().find(|l| l.contains("compacted")).unwrap();
        assert!(names.trim_end().ends_with("failed"), "{text}");
    }

    #[test]
    fn a_long_project_gives_way_to_the_number_of_its_issue() {
        let mut app = app();
        let mut days = app.all.clone();
        for w in days.iter_mut().flat_map(|d| &mut d.work) {
            w.project = "a-project-with-a-long-name".into();
        }
        app.fill(days);
        app.go(View::Issues);
        let text = draw(&mut app, LEAST.0, LEAST.1, None).text();
        let row = text
            .lines()
            .find(|l| l.contains("a-proj") && l.contains('#'))
            .unwrap();
        let name = row.split_once('…').unwrap().1.split_whitespace().next();
        assert!(
            name.is_some_and(|n| n.len() >= 4 && n.starts_with('#')),
            "{text}"
        );
    }

    #[test]
    fn it_opens_on_the_last_week_that_is_over_also_after_the_first_reading() {
        let mut app = App::new(Vec::new(), Vec::new(), TimeZone::UTC, NOW);
        shot(&mut app);
        app.fill(demo::days(NOW, &TimeZone::UTC));
        assert!(shot(&mut app).contains("2026-12-07 to 2026-12-13"));
    }

    #[test]
    fn a_very_wide_chart_keeps_its_clicks_on_the_picture() {
        let mut app = app();
        for (view, _) in View::ALL {
            app.go(view);
            let sc = draw(&mut app, 420, 48, Some((4, 9)));
            let right = sc.pictures().map(|p| p.0.x + p.0.w).max().unwrap();
            let periods = app.hits.iter().filter(|h| matches!(h.1, Hit::Period(_)));
            assert!(periods.map(|h| h.0.x + h.0.w).max().unwrap_or(0) <= right);
            // Below the head, nothing is drawn past where a picture can reach.
            let text = sc.text();
            let past = |l: &str| l.chars().skip(1 + MOST).any(|c| c != ' ');
            assert!(!text.lines().skip(2).any(past), "{text}");
        }
    }

    #[test]
    fn projects_are_gone_through_and_back_to_all() {
        let mut app = app();
        let all = press(&mut app, "3");
        let one = press(&mut app, "p");
        assert!(all.contains("all projects") && one.contains("shop · by week"));
        assert!(!one.contains("blog #"), "{one}");
        press(&mut app, "P");
        assert_eq!(app.project, None);
        press(&mut app, "ppppp");
        assert!(press(&mut app, "p").contains("all projects"));
    }

    #[test]
    fn claude_code_and_pi_are_looked_at_together_or_apart() {
        let mut app = app();
        let both = press(&mut app, "2g");
        assert!(both.contains("pi/worker") && both.contains("main/build"));
        let claude = press(&mut app, "s");
        assert!(claude.contains("Claude Code · all projects") && !claude.contains("pi/worker"));
        let pi = press(&mut app, "s");
        assert!(pi.contains("pi · all projects") && !pi.contains("main/build"));
        // The plan is Claude's whatever is looked at.
        let limits = press(&mut app, "5");
        assert_eq!(limits, press(&mut app, "s"));
        assert_eq!(press(&mut app, "2s"), both);
    }

    #[test]
    fn new_days_are_counted_anew() {
        let mut app = app();
        for view in "1234".chars() {
            let had = press(&mut app, &view.to_string());
            let mut days = app.all.clone();
            for d in &mut days {
                for w in &mut d.work {
                    w.usd *= 3.0;
                }
                for m in &mut d.misses {
                    m.count *= 3;
                }
            }
            app.fill(days);
            assert_ne!(shot(&mut app), had, "view {view}");
        }
    }

    #[test]
    fn a_click_goes_where_it_lands() {
        let mut app = app();
        let text = press(&mut app, "4");
        let click = |app: &mut App, hit: Hit| {
            let at = app.hits.iter().find(|h| h.1 == hit).unwrap().0;
            app.press(Key::Click(at.x, at.y));
        };
        click(&mut app, Hit::Row(1));
        click(&mut app, Hit::Period(3));
        assert_ne!(shot(&mut app), text);
        assert_eq!((app.row, app.periods - 1 - app.back), (1, 3));
        click(&mut app, Hit::View(View::Limits));
        assert!(shot(&mut app).contains("7 days"));
    }

    #[test]
    fn the_table_copied_is_markdown_with_as_many_cells_in_each_row() {
        let mut app = app();
        for view in "12345".chars() {
            press(&mut app, &view.to_string());
            let rows: Vec<&str> = app.table.lines().filter(|l| l.starts_with('|')).collect();
            assert!(rows.len() > 2, "{}", app.table);
            let cells = |r: &str| r.matches('|').count();
            assert!(
                rows.iter().all(|r| cells(r) == cells(rows[0])),
                "{}",
                app.table
            );
        }
    }

    #[test]
    fn money_and_spans_read_short() {
        assert_eq!(
            (usd(0.0), usd(3.456), usd(12.4)),
            ("$0".into(), "$3.46".into(), "$12".into())
        );
        assert_eq!(
            (usd(999.7), usd_short(2500.0)),
            ("$1,000".into(), "$2.5k".into())
        );
        assert_eq!(
            (span(3 * 86400 + 3600), span(7800)),
            ("3d 1h".into(), "2h 10m".into())
        );
        assert_eq!(
            (count(2509.0), count(49.24)),
            ("2,509".into(), "49.2".into())
        );
    }
}
