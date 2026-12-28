//! The panel: phosphor on black, block gauges on a grid that fills the
//! terminal, an annunciator panel in the header.
//!
//! Alignment is structural. Each gauge is a label, a bar, a percentage and a
//! detail, each padded to a display width every gauge shares, and every row
//! is padded or right-aligned to the same panel edge, so no value can shift a
//! column. The [`Line`] builder counts display width apart from the escape
//! codes, which is what lets colour and no-colour output share one layout.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use unicode_width::UnicodeWidthStr;

use crate::input::{Input, Window};
use crate::readings::{self, FIVE_HOURS, Lamp, Level, SEVEN_DAYS};
use crate::run::{Move, Run};
use crate::theme::{Rgb, Theme, Zone};
use crate::transcript::SkillUse;

pub struct Env {
    /// Terminal width, from `COLUMNS`.
    pub columns: usize,
    pub now: Timestamp,
    pub tz: TimeZone,
    pub color: bool,
    pub theme: &'static Theme,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Style {
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    bold: bool,
}

const fn fg(c: Rgb) -> Style {
    Style {
        fg: Some(c),
        bg: None,
        bold: false,
    }
}

const fn bold(c: Rgb) -> Style {
    Style {
        fg: Some(c),
        bg: None,
        bold: true,
    }
}

const fn plate(ink: Rgb, bg: Rgb) -> Style {
    Style {
        fg: Some(ink),
        bg: Some(bg),
        bold: true,
    }
}

struct Line {
    out: String,
    width: usize,
    color: bool,
    /// Bytes of unstyled spaces at the end of `out`: padding, which a
    /// finished line drops. A styled space, like a lit lamp's, is drawn.
    padding: usize,
}

impl Line {
    fn new(color: bool) -> Self {
        Line {
            out: String::new(),
            width: 0,
            color,
            padding: 0,
        }
    }

    fn finish(mut self) -> String {
        self.out.truncate(self.out.len() - self.padding);
        self.out
    }

    fn push(&mut self, text: &str, style: Style) {
        self.width += text.width();
        if style == Style::default() && text.bytes().all(|b| b == b' ') {
            self.padding += text.len();
        } else {
            self.padding = 0;
        }
        if !self.color || style == Style::default() {
            self.out.push_str(text);
            return;
        }
        let mut codes = Vec::new();
        if style.bold {
            codes.push("1".to_owned());
        }
        if let Some(Rgb(r, g, b)) = style.fg {
            codes.push(format!("38;2;{r};{g};{b}"));
        }
        if let Some(Rgb(r, g, b)) = style.bg {
            codes.push(format!("48;2;{r};{g};{b}"));
        }
        self.out
            .push_str(&format!("\x1b[{}m{text}\x1b[0m", codes.join(";")));
    }

    fn pad_to(&mut self, col: usize) {
        if self.width < col {
            let gap = " ".repeat(col - self.width);
            self.push(&gap, Style::default());
        }
    }

    /// Pads so that `text` ends exactly at `edge`.
    fn push_right(&mut self, text: &str, style: Style, edge: usize) {
        self.pad_to(edge.saturating_sub(text.width()));
        self.push(text, style);
    }
}

/// The geometry of one gauge column. Every gauge shares it, so a column
/// starts at the same place on every row whatever the values in it.
#[derive(Clone, Copy)]
struct Column {
    bar: usize,
}

const LABEL: usize = 6;
const DETAIL: usize = 10;
/// Below this a bar stops reading as a gauge, so the layout drops to fewer
/// gauges per row instead.
const MIN_BAR: usize = 8;
/// Past this a bar only adds travel, not resolution.
const MAX_BAR: usize = 60;
const GUTTER: usize = 3;
/// Claude Code indents the status line; `COLUMNS` is the whole terminal.
pub const MARGIN: usize = 4;

impl Column {
    /// Label, bar, a space and `NNN%`, two spaces, the detail.
    const fn width(self) -> usize {
        LABEL + self.bar + 5 + 2 + DETAIL
    }
}

/// How the four gauges tile the terminal: four across, two by two, or
/// stacked, whichever gives the widest bars that still clear [`MIN_BAR`].
struct Layout {
    per_row: usize,
    column: Column,
    /// Where every row ends: the right edge the header and skills align to.
    edge: usize,
}

fn layout(columns: usize) -> Layout {
    let room = columns.saturating_sub(MARGIN);
    let fits = |per_row: usize| {
        let share = room.saturating_sub(GUTTER * (per_row - 1)) / per_row;
        share.saturating_sub(Column { bar: 0 }.width())
    };
    let per_row = [4, 2]
        .into_iter()
        .find(|&n| fits(n) >= MIN_BAR)
        .unwrap_or(1);
    let column = Column {
        bar: fits(per_row).clamp(MIN_BAR, MAX_BAR),
    };
    Layout {
        per_row,
        column,
        edge: per_row * column.width() + GUTTER * (per_row - 1),
    }
}

/// The width the panel takes in a terminal `columns` wide.
pub fn panel_width(columns: usize) -> usize {
    layout(columns).edge
}

fn zone(theme: &Theme, level: Level) -> Zone {
    match level {
        Level::Calm => theme.calm,
        Level::Warn => theme.warn,
        Level::Alert => theme.alert,
    }
}

struct Gauge {
    label: &'static str,
    percent: Option<f64>,
    detail: Option<(String, Style)>,
    /// Usage gauges are banded like a tachometer; the cache, where high is
    /// good, is not.
    banded: bool,
    /// How far through its window a usage limit is: the "now" tick.
    now: Option<f64>,
    /// A usage reading from an earlier run, not this one: drawn faint.
    remembered: bool,
}

// Block glyphs, which terminals like Ghostty draw themselves rather than take
// from the font, so every cell is the same height in any typeface. A segment
// is the left half of a cell, three quarters high (BLOCK OCTANT-357), which
// leaves a gap to the next segment and a gap to the row above. Lit and unlit
// segments are one glyph told apart by colour; without colour an unlit
// segment drops to a stub, the only way left to tell them apart. "Now" is a
// segment in the bright text colour, so nothing in a bar stands taller;
// without colour it is a thin needle instead.
const SEGMENT: &str = "\u{1CD48}";
const UNLIT_PLAIN: &str = "▖";
const NOW_PLAIN: &str = "▎";
/// "Resets at". An arrow every monospace font carries; `⟳` falls back to a
/// wider glyph in many and overlaps the time after it.
const RESETS: &str = "→";

fn push_gauge(line: &mut Line, col: Column, g: &Gauge, theme: &Theme) {
    let reading = match (g.banded, g.percent) {
        (true, Some(p)) => readings::level(p),
        _ => Level::Calm,
    };
    let start = line.width;
    line.push(g.label, bold(zone(theme, reading).lit));
    line.pad_to(start + LABEL);

    let filled = g.percent.map_or(0, |p| {
        let n = (p.clamp(0.0, 100.0) / 100.0 * col.bar as f64).round() as usize;
        if p > 0.0 { n.max(1) } else { n }
    });
    let tick = g
        .now
        .map(|f| ((f * col.bar as f64) as usize).min(col.bar - 1));
    for cell in 0..col.bar {
        // Each cell takes the band its own position falls in, so the empty
        // cells pre-paint the redline and the fill shades as it climbs.
        let band = if g.banded {
            zone(
                theme,
                readings::level((cell as f64 + 0.5) / col.bar as f64 * 100.0),
            )
        } else {
            theme.steady
        };
        if tick == Some(cell) {
            let now = if line.color { SEGMENT } else { NOW_PLAIN };
            line.push(now, bold(theme.bright));
        } else if cell + 1 == filled {
            line.push(SEGMENT, fg(band.glow));
        } else if cell < filled {
            line.push(SEGMENT, fg(band.lit));
        } else {
            let unlit = if line.color { SEGMENT } else { UNLIT_PLAIN };
            line.push(unlit, fg(band.dim));
        }
    }

    match g.percent {
        Some(p) => {
            let color = match reading {
                _ if g.remembered => theme.faint,
                Level::Calm => theme.bright,
                level => zone(theme, level).lit,
            };
            line.push(&format!(" {:>3}%", p.round().min(999.0) as u32), fg(color));
        }
        None => line.push("  --%", fg(theme.faint)),
    }
    line.push("  ", Style::default());
    if let Some((text, style)) = &g.detail {
        line.push(&truncate(text, DETAIL), *style);
    }
    line.pad_to(start + col.width());
}

pub fn render(
    input: &Input,
    branch: Option<&str>,
    skills: &[SkillUse],
    run: Option<&Run>,
    env: &Env,
) -> String {
    let Layout {
        per_row,
        column,
        edge,
    } = layout(env.columns);
    let theme = env.theme;

    let limits = input.rate_limits.as_ref();
    let gauges = [
        context_gauge(input, theme),
        cache_gauge(input, env),
        window_gauge(
            "5H",
            limits.and_then(|l| l.five_hour.as_ref()),
            FIVE_HOURS,
            "%H:%M",
            env,
        ),
        window_gauge(
            "7D",
            limits.and_then(|l| l.seven_day.as_ref()),
            SEVEN_DAYS,
            "%a %H:%M",
            env,
        ),
    ];

    let mut rows = vec![header(input, branch, edge, env)];
    rows.extend(run.map(|r| run_row(r, edge, env)));
    for chunk in gauges.chunks(per_row) {
        let mut line = Line::new(env.color);
        for (i, gauge) in chunk.iter().enumerate() {
            line.pad_to(i * (column.width() + GUTTER));
            push_gauge(&mut line, column, gauge, theme);
        }
        rows.push(line);
    }
    rows.push(skills_row(skills, edge, env));

    rows.into_iter()
        .map(Line::finish)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A lamp as drawn: lit lamps are solid tiles, dark ones faint lettering in
/// the same footprint. An alert lamp flashes with the one-second redraw.
fn lamp_style(lamp: &Lamp, env: &Env) -> Style {
    let flash_off = env.now.as_second() % 2 == 1;
    match lamp.level {
        Some(Level::Alert) if flash_off => fg(env.theme.alert.lit),
        Some(level) => plate(env.theme.ink, zone(env.theme, level).lit),
        None => fg(env.theme.faint),
    }
}

/// A lamp as drawn on a row: a reading's or the run's.
#[derive(Clone, Copy)]
struct Tile {
    name: &'static str,
    style: Style,
    dark: bool,
}

fn reading_tile(lamp: &Lamp, env: &Env) -> Tile {
    Tile {
        name: lamp.name,
        style: lamp_style(lamp, env),
        dark: lamp.level.is_none(),
    }
}

fn tiles_width(tiles: &[Tile]) -> usize {
    tiles.iter().map(|t| t.name.width() + 3).sum()
}

fn push_tiles(line: &mut Line, tiles: &[Tile]) {
    for tile in tiles {
        line.push(" ", Style::default());
        let text = format!(" {} ", tile.name);
        if !line.color && tile.dark {
            // Without colour a dark lamp would read as lit; leave its place.
            line.push(&" ".repeat(text.width()), Style::default());
        } else {
            line.push(&text, tile.style);
        }
    }
}

/// The run's lamps: `RISKY`, lit for a risky run and dark for one judged
/// safe, then whose move it is, always lit. Neither flashes nor trips master
/// caution: a risky run is a standing fact, not an alarm.
fn run_tiles(run: &Run, theme: &Theme) -> Vec<Tile> {
    let mut tiles = Vec::new();
    match run.risk.as_deref() {
        Some("risky") => tiles.push(Tile {
            name: "RISKY",
            style: plate(theme.ink, theme.alert.lit),
            dark: false,
        }),
        Some(_) => tiles.push(Tile {
            name: "RISKY",
            style: fg(theme.faint),
            dark: true,
        }),
        None => {}
    }
    let moves = run.moves.map(|m| match m {
        Move::Gate => ("GATE", theme.warn.lit),
        Move::Working => ("WORKING", theme.steady.lit),
        Move::Ticket => ("TICKET", theme.calm.lit),
    });
    if let Some((name, bg)) = moves {
        tiles.push(Tile {
            name,
            style: plate(theme.ink, bg),
            dark: false,
        });
    }
    tiles
}

fn header(input: &Input, branch: Option<&str>, edge: usize, env: &Env) -> Line {
    let theme = env.theme;
    let clock = input.cost.total_duration_ms.map(|ms| {
        let s = ms / 1000;
        format!("T+{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    });
    // A long name gives way to the model beside it, and both to the edge.
    let room = edge.saturating_sub(2 + 5 + 4);
    let model = truncate(&input.model_label(), room.saturating_sub(6).max(1));
    let name = input.project_name().to_uppercase();
    let name = truncate(&name, room.saturating_sub(model.width()).max(1));
    let lamps = readings::lamps(input, env.now);

    // Master caution: any alert lamp turns the plate red.
    let caution = lamps.iter().any(|l| l.level == Some(Level::Alert));
    let plate_bg = if caution {
        theme.alert.lit
    } else {
        theme.calm.lit
    };

    // What is left of the header when it must give: dark lamps go first,
    // then the branch shortens, then it goes, then the lit lamps.
    let left_fixed = name.width() + 2 + 5 + model.width() + 4;
    // The clock goes last of all, when the plate and model alone fill the row.
    let clock = clock.filter(|c| left_fixed + c.width() < edge);
    let clock_width = clock.as_ref().map_or(0, |c| c.width() + 1);
    let all: Vec<Tile> = lamps.iter().map(|l| reading_tile(l, env)).collect();
    let lit: Vec<Tile> = all.iter().copied().filter(|t| !t.dark).collect();
    let branch_width = |b: usize| if b == 0 { 0 } else { b + 3 };
    let natural = branch.map_or(0, |b| b.width());
    let fits = |tiles: &[Tile], branch: usize| {
        left_fixed + branch_width(branch) + tiles_width(tiles) + clock_width <= edge
    };
    let room_for_branch =
        |tiles: &[Tile]| edge.saturating_sub(left_fixed + tiles_width(tiles) + clock_width + 3);
    let (shown, branch_room): (&[Tile], usize) = if fits(&all, natural) {
        (&all, natural)
    } else if fits(&lit, natural) {
        (&lit, natural)
    } else if natural > 0 && room_for_branch(&lit) >= 6 {
        (&lit, room_for_branch(&lit))
    } else if fits(&lit, 0) {
        (&lit, 0)
    } else {
        (&[], room_for_branch(&[]).min(natural))
    };

    let mut line = Line::new(env.color);
    line.push("▐", fg(plate_bg));
    line.push(&name, plate(theme.ink, plate_bg));
    line.push("▌", fg(plate_bg));
    line.push(" ", Style::default());
    stripe(&mut line, theme.stripe, "░▒▓");
    line.push(" ", Style::default());
    if let Some(branch) = branch.filter(|_| branch_room > 1) {
        line.push(&truncate(branch, branch_room), fg(theme.bright));
        line.push(" · ", fg(theme.faint));
    }
    line.push(&model, bold(theme.calm.lit));
    line.push(" ", Style::default());
    let [a, b, c] = theme.stripe;
    stripe(&mut line, [c, b, a], "▓▒░");

    // A rule carries the eye from the model out to the lamps and the clock.
    let right = tiles_width(shown) + clock_width;
    let rule = edge.saturating_sub(line.width + right + 2);
    if rule >= 3 {
        line.push(" ", Style::default());
        line.push(&"─".repeat(rule), fg(theme.faint));
    }
    line.pad_to(edge.saturating_sub(right));
    push_tiles(&mut line, shown);
    if let Some(clock) = clock {
        line.push_right(&clock, fg(theme.calm.lit), edge);
    }
    line
}

/// The active run, on a row of its own under the header: its kind in the
/// label column, `SHIP  #127 ▸ IMPLEMENT`, and its lamps at the edge, under
/// the header's.
fn run_row(run: &Run, edge: usize, env: &Env) -> Line {
    let theme = env.theme;
    let issue = run.issue.map(|n| format!("#{n}"));
    let stage = run.stage_label();
    let all = run_tiles(run, theme);
    let lit: Vec<Tile> = all.iter().copied().filter(|t| !t.dark).collect();

    // What is left of the row when it must give: the dark lamp goes first,
    // then the stage shortens, then it goes, then the lamps.
    let issue_width = issue.as_ref().map_or(0, |i| i.width());
    let sep = if issue.is_some() { 3 } else { 0 };
    let natural = stage.as_ref().map_or(0, |s| sep + s.width());
    let used = |tiles: &[Tile]| LABEL + issue_width + tiles_width(tiles);
    let room = |tiles: &[Tile]| edge.saturating_sub(used(tiles));
    let (shown, stage_room): (&[Tile], usize) = if used(&all) + natural <= edge {
        (&all, natural)
    } else if used(&lit) + natural <= edge {
        (&lit, natural)
    } else if natural > 0 && room(&lit) >= sep + 6 {
        (&lit, room(&lit))
    } else if used(&lit) <= edge {
        (&lit, 0)
    } else {
        (&[], room(&[]).min(natural))
    };

    let mut line = Line::new(env.color);
    line.push(
        &truncate(&run.kind.to_uppercase(), LABEL - 1),
        bold(theme.calm.lit),
    );
    line.pad_to(LABEL);
    if let Some(issue) = &issue {
        line.push(issue, bold(theme.calm.lit));
    }
    if let Some(stage) = stage.filter(|_| stage_room > sep + 1) {
        if issue.is_some() {
            line.push(" ▸ ", fg(theme.faint));
        }
        line.push(&truncate(&stage, stage_room - sep), fg(theme.bright));
    }
    line.pad_to(edge.saturating_sub(tiles_width(shown)));
    push_tiles(&mut line, shown);
    line
}

fn stripe(line: &mut Line, colors: [Rgb; 3], glyphs: &str) {
    for (glyph, c) in glyphs.chars().zip(colors) {
        line.push(&glyph.to_string(), fg(c));
    }
}

fn context_gauge(input: &Input, theme: &Theme) -> Gauge {
    let cw = &input.context_window;
    let detail = match (cw.total_input_tokens, cw.context_window_size) {
        (Some(used), Some(size)) if used > 0 => Some((
            format!("{}/{}", tokens(used), tokens(size)),
            fg(theme.bright),
        )),
        _ => None,
    };
    Gauge {
        label: "CTX",
        percent: readings::context_percent(input),
        detail,
        banded: true,
        now: None,
        remembered: false,
    }
}

fn cache_gauge(input: &Input, env: &Env) -> Gauge {
    let theme = env.theme;
    let cache = input.prompt_cache.as_ref();
    let detail = match readings::cache_left(input, env.now) {
        Some(0) => Some(("COLD".to_owned(), fg(theme.warn.lit))),
        // The last minute is the time to answer before the cache goes cold.
        Some(left) => Some((
            format!("WARM {}:{:02}", left / 60, left % 60),
            fg(if left <= 60 {
                theme.warn.lit
            } else {
                theme.bright
            }),
        )),
        None => cache
            .and_then(|c| c.warm)
            .map(|_| ("WARM".to_owned(), fg(theme.bright))),
    };
    Gauge {
        label: "CACHE",
        percent: cache.and_then(|c| c.hit_ratio).map(|r| r * 100.0),
        detail,
        banded: false,
        now: None,
        remembered: false,
    }
}

fn window_gauge(
    label: &'static str,
    window: Option<&Window>,
    length: i64,
    format: &str,
    env: &Env,
) -> Gauge {
    let detail = window.and_then(|w| w.resets_at).and_then(|at| {
        let when = Timestamp::from_second(at).ok()?.to_zoned(env.tz.clone());
        Some((
            format!("{RESETS}{}", when.strftime(format)).to_uppercase(),
            fg(env.theme.bright),
        ))
    });
    Gauge {
        label,
        percent: window.and_then(|w| w.used_percentage),
        detail,
        banded: true,
        now: window.and_then(|w| readings::elapsed(w, length, env.now)),
        remembered: window.is_some_and(|w| w.remembered),
    }
}

fn skills_row(skills: &[SkillUse], edge: usize, env: &Env) -> Line {
    let theme = env.theme;
    let mut line = Line::new(env.color);
    line.push("SKL", bold(theme.calm.lit));
    line.pad_to(LABEL);
    if skills.is_empty() {
        line.push("—", fg(theme.faint));
        return line;
    }

    let total = format!("≈{}", tokens(skills.iter().map(|s| s.tokens).sum()));
    let items: Vec<(String, String)> = skills
        .iter()
        .map(|s| {
            let name = if s.loads > 1 {
                format!("{}×{}", s.name, s.loads)
            } else {
                s.name.clone()
            };
            (name, tokens(s.tokens))
        })
        .collect();
    let item_width = |(name, t): &(String, String)| name.width() + 1 + t.width();

    // The most recent loads matter most; older ones fold into a `+N` count.
    let room = edge.saturating_sub(LABEL + total.width() + 2);
    let mut shown = items.len();
    loop {
        let dropped = items.len() - shown;
        let prefix = if dropped > 0 {
            format!("+{dropped} · ").width()
        } else {
            0
        };
        let body: usize =
            items[dropped..].iter().map(item_width).sum::<usize>() + 3 * shown.saturating_sub(1);
        if shown == 0 || prefix + body <= room {
            break;
        }
        shown -= 1;
    }

    let dropped = items.len() - shown;
    if dropped > 0 {
        line.push(&format!("+{dropped}"), fg(theme.faint));
        if shown > 0 {
            line.push(" · ", fg(theme.faint));
        }
    }
    for (i, (name, t)) in items[dropped..].iter().enumerate() {
        if i > 0 {
            line.push(" · ", fg(theme.faint));
        }
        line.push(name, fg(theme.bright));
        line.push(" ", Style::default());
        line.push(t, fg(theme.calm.lit));
    }
    line.push_right(&total, bold(theme.calm.lit), edge);
    line
}

/// `0.8K`, `4.1K`, `312K`, `1M`, `1.2M`: tokens at a glance, always with a
/// unit, and a decimal only where it is most of the number.
fn tokens(n: u64) -> String {
    if n < 9_950 {
        let k = format!("{:.1}", n as f64 / 1_000.0);
        return format!("{}K", k.strip_suffix(".0").unwrap_or(&k));
    }
    let k = (n as f64 / 1_000.0).round() as u64;
    if k < 1_000 {
        return format!("{k}K");
    }
    if n.is_multiple_of(1_000_000) {
        return format!("{}M", n / 1_000_000);
    }
    format!("{:.1}M", n as f64 / 1_000_000.0)
}

fn truncate(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_owned();
    }
    let mut out = String::new();
    for c in text.chars() {
        if out.width() + c.to_string().width() + 1 > max {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_read_at_a_glance() {
        assert_eq!(tokens(828), "0.8K");
        assert_eq!(tokens(4_100), "4.1K");
        assert_eq!(tokens(5_000), "5K");
        assert_eq!(tokens(9_960), "10K");
        assert_eq!(tokens(312_400), "312K");
        assert_eq!(tokens(999_700), "1.0M");
        assert_eq!(tokens(1_000_000), "1M");
        assert_eq!(tokens(200_000), "200K");
    }

    #[test]
    fn truncate_keeps_the_width_and_marks_the_cut() {
        assert_eq!(truncate("worktree-statusline", 10), "worktree-…");
        assert_eq!(truncate("main", 10), "main");
    }
}
