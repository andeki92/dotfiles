//! The charts: each is drawn into a box of cells, its lines and fills as a
//! picture and its numbers and labels as text around it.

use super::canvas::{Canvas, Pen, Point, Rgb};
use super::screen::{AMBER, BLUE, FAINT, GREY, ORANGE, Rect, Screen, TEXT, TRACK, bold, fg};

/// Columns left of a chart for its scale.
pub const GUTTER: usize = 7;

/// Says a value as text.
pub type Show = fn(f64) -> String;

/// A scale from nothing to a round number at or over the largest value.
#[derive(Debug, Clone, PartialEq)]
pub struct Scale {
    pub top: f64,
    pub step: f64,
}

impl Scale {
    /// With a line about every four rows.
    pub fn new(max: f64, rows: usize) -> Self {
        let max = if max > 0.0 { max } else { 1.0 };
        let lines = (rows / 4).clamp(1, 5) as f64;
        let rough = max / lines;
        let ten = 10f64.powf(rough.log10().floor());
        let step = [1.0, 2.0, 2.5, 5.0, 10.0]
            .into_iter()
            .map(|m| m * ten)
            .find(|s| *s >= rough * 0.999)
            .unwrap_or(10.0 * ten);
        Self {
            top: (max / step - 0.001).ceil().max(1.0) * step,
            step,
        }
    }

    fn ticks(&self) -> impl Iterator<Item = f64> {
        let n = (self.top / self.step).round() as usize;
        let step = self.step;
        (0..=n).map(move |i| i as f64 * step)
    }
}

/// The periods along the bottom of a chart.
pub struct Along<'a> {
    pub labels: &'a [String],
    /// Whether each is over and all there: the others are drawn fainter.
    pub whole: &'a [bool],
    pub cursor: usize,
}

/// A chart's frame: where its picture goes, and how values and periods map
/// to pixels.
struct Frame {
    at: Rect,
    canvas: Canvas,
    scale: Scale,
    /// Line widths follow the pixels a cell has.
    s: f64,
    slot: f64,
    base: f64,
    head: f64,
}

impl Frame {
    /// Draws the scale's lines and numbers, the labels and the cursor's
    /// column. The lines go through the middles of rows, where their numbers
    /// are, so rows that don't divide evenly are left over at the top.
    fn new(
        sc: &mut Screen,
        at: Rect,
        scale: Scale,
        along: &Along,
        show: impl Fn(f64) -> String,
    ) -> Self {
        let s = sc.scale();
        let pic = Rect::new(
            at.x + GUTTER,
            at.y,
            at.w.saturating_sub(GUTTER),
            at.h.saturating_sub(1),
        );
        let mut canvas = sc.canvas(pic);
        let (w, h) = (canvas.w as f64, canvas.h as f64);
        let slot = w / along.labels.len().max(1) as f64;
        let high = sc.cell.1 as f64;
        let steps = (scale.top / scale.step).round().max(1.0) as usize;
        let each = (pic.h.saturating_sub(1) / steps).max(1);
        let mut f = Self {
            at: pic,
            scale,
            s,
            slot,
            base: h - high / 2.0,
            head: (h - high / 2.0 - (steps * each) as f64 * high).max(0.0),
            canvas: Canvas::new(0, 0),
        };
        let x = f.left(along.cursor);
        canvas.rect((x, 0.0), (x + slot, h), TRACK, 0.75);
        for v in f.scale.ticks() {
            let y = f.y(v);
            let a = if v == 0.0 { 1.0 } else { 0.45 };
            canvas.rect((0.0, y - s / 2.0), (w, y + s / 2.0), FAINT, a);
            let row = (y / sc.cell.1 as f64) as usize;
            let end = at.x + GUTTER - 1;
            sc.put_right(end, at.y + row.min(pic.h - 1), fg(GREY), &show(v));
        }
        f.canvas = canvas;
        labels(sc, pic, along);
        f
    }

    fn left(&self, i: usize) -> f64 {
        i as f64 * self.slot
    }

    fn middle(&self, i: usize) -> f64 {
        (i as f64 + 0.5) * self.slot
    }

    fn y(&self, v: f64) -> f64 {
        self.base - (v / self.scale.top).clamp(0.0, 1.0) * (self.base - self.head)
    }

    /// Puts the picture on screen, and gives each period's cells.
    fn lay(self, sc: &mut Screen, n: usize) -> Vec<Rect> {
        let at = self.at;
        sc.lay(at, self.canvas);
        columns(at, n)
    }
}

/// The cells of each of `n` periods in a chart whose picture is at `at`.
fn columns(at: Rect, n: usize) -> Vec<Rect> {
    let edge = |i: usize| at.x + (i * at.w + n / 2) / n.max(1);
    (0..n)
        .map(|i| Rect::new(edge(i), at.y, edge(i + 1) - edge(i), at.h + 1))
        .collect()
}

/// The period names under a chart: the cursor's always, then as many others
/// as fit without touching, from the last back.
fn labels(sc: &mut Screen, at: Rect, along: &Along) {
    let y = at.y + at.h;
    let n = along.labels.len();
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let order = std::iter::once(along.cursor).chain((0..n).rev());
    for i in order {
        let Some(label) = along.labels.get(i) else {
            continue;
        };
        let wide = label.chars().count();
        let middle = at.x as f64 + (i as f64 + 0.5) * at.w as f64 / n as f64;
        let most = (at.x + at.w).saturating_sub(wide);
        let x = ((middle - wide as f64 / 2.0).round().max(at.x as f64) as usize).min(most);
        let free = taken.iter().all(|(a, b)| x + wide < *a || x > *b);
        if !free {
            continue;
        }
        taken.push((x, x + wide));
        let style = if i == along.cursor {
            bold(TEXT)
        } else {
            fg(GREY)
        };
        sc.put(x, y, style, label);
    }
}

/// A bar for each period, in layers from the bottom: `layers` is a colour
/// and a value for each period.
pub fn stacked(
    sc: &mut Screen,
    at: Rect,
    layers: &[(Rgb, Vec<f64>)],
    along: &Along,
    show: Show,
) -> Vec<Rect> {
    let n = along.labels.len();
    let sum = |i: usize| layers.iter().map(|l| l.1[i]).sum::<f64>();
    let max = (0..n).map(sum).fold(0.0, f64::max);
    let mut f = Frame::new(sc, at, Scale::new(max, at.h), along, show);
    let gap = (f.slot * 0.22).clamp(1.0, 14.0 * f.s);
    for i in 0..n {
        let (x0, x1) = (f.left(i) + gap / 2.0, f.left(i) + f.slot - gap / 2.0);
        let a = match (i == along.cursor, along.whole[i]) {
            (true, _) => 1.0,
            (false, true) => 0.72,
            (false, false) => 0.42,
        };
        let last = layers.iter().rposition(|l| l.1[i] > 0.0);
        let mut below = 0.0;
        for (k, (rgb, values)) in layers.iter().enumerate() {
            let v = values[i];
            if v <= 0.0 {
                continue;
            }
            let (top, bottom) = (f.y(below + v), f.y(below));
            let r = if Some(k) == last { 3.0 * f.s } else { 0.0 };
            f.canvas.block((x0, top), (x1, bottom), r, *rgb, a);
            below += v;
        }
    }
    f.lay(sc, n)
}

/// A filled line through the periods' values, with `mean` dashed across it.
/// A period cut short hangs on by a dashed line: its value isn't its last.
pub fn curve(
    sc: &mut Screen,
    at: Rect,
    values: &[Option<f64>],
    rgb: Rgb,
    mean: Option<f64>,
    along: &Along,
    show: Show,
) -> Vec<Rect> {
    let n = values.len();
    let max = values.iter().flatten().copied().fold(0.0, f64::max);
    let mut f = Frame::new(sc, at, Scale::new(max, at.h), along, show);
    let (s, w) = (f.s, f.canvas.w as f64);
    if let Some(mean) = mean {
        let pen = Pen {
            width: 1.2 * s,
            rgb: GREY,
            a: 0.7,
        };
        let y = f.y(mean);
        f.canvas.dashed((0.0, y), (w, y), (5.0 * s, 5.0 * s), pen);
    }
    let point = |i: usize| values[i].map(|v| (f.middle(i), f.y(v)));
    // Runs of whole periods that have a value, one after another.
    let mut runs: Vec<Vec<Point>> = vec![Vec::new()];
    let mut loose = Vec::new();
    for i in 0..n {
        match point(i) {
            Some(p) if along.whole[i] => runs.last_mut().expect("never empty").push(p),
            Some(p) => {
                let beside = [i.checked_sub(1), Some(i + 1).filter(|j| *j < n)];
                let near = beside.into_iter().flatten().filter_map(point).next();
                loose.push((p, near));
                runs.push(Vec::new());
            }
            None => runs.push(Vec::new()),
        }
    }
    let base = f.base;
    let line = Pen {
        width: 2.2 * s,
        rgb,
        a: 1.0,
    };
    for run in &runs {
        f.canvas.area(run, base, rgb, 0.24);
        f.canvas.line(run, line);
    }
    for (p, near) in &loose {
        if let Some(near) = near {
            let pen = Pen { a: 0.7, ..line };
            f.canvas.dashed(*near, *p, (4.0 * s, 4.0 * s), pen);
        }
    }
    let small = if f.slot > 14.0 * s { 5.0 * s } else { 0.0 };
    let dots = runs.iter().flatten().chain(loose.iter().map(|l| &l.0));
    for p in dots.copied().collect::<Vec<_>>() {
        if small > 0.0 {
            f.canvas.dot(p, small, rgb, 1.0);
        }
    }
    if let Some(p) = values
        .get(along.cursor)
        .copied()
        .flatten()
        .map(|v| (f.middle(along.cursor), f.y(v)))
    {
        f.canvas.dot(p, 13.0 * s, rgb, 0.3);
        f.canvas.dot(p, 8.0 * s, TEXT, 1.0);
    }
    f.lay(sc, n)
}

/// One mark of a scatter: how far along the periods it is (1.5 is the middle
/// of the second), its value and colour.
pub struct Mark {
    pub x: f64,
    pub value: f64,
    pub rgb: Rgb,
}

/// Marks over the periods, on a scale where each step is ten times the last,
/// with a line through `middles`.
pub fn scatter(
    sc: &mut Screen,
    at: Rect,
    marks: &[Mark],
    middles: &[Option<f64>],
    chosen: Option<usize>,
    along: &Along,
    show: Show,
) -> Vec<Rect> {
    const LOW: f64 = 0.1;
    let max = marks.iter().map(|m| m.value).fold(1.0, f64::max);
    let decades = (max / LOW).log10().ceil().max(1.0);
    let place = |v: f64| (v.max(LOW) / LOW).log10();
    let scale = Scale {
        top: decades,
        step: 1.0,
    };
    let mut f = Frame::new(sc, at, scale, along, |d| show(LOW * 10f64.powf(d)));
    let s = f.s;
    let slot = f.slot;
    for m in marks {
        let p = (m.x * slot, f.y(place(m.value)));
        f.canvas.dot(p, 7.0 * s, m.rgb, 0.62);
    }
    let line: Vec<Point> = middles
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (f.middle(i), f.y(place(v)))))
        .collect();
    let pen = Pen {
        width: 2.2 * s,
        rgb: TEXT,
        a: 0.9,
    };
    f.canvas.line(&line, pen);
    if let Some(m) = chosen.and_then(|i| marks.get(i)) {
        let p = (m.x * slot, f.y(place(m.value)));
        f.canvas.dot(p, 17.0 * s, m.rgb, 0.35);
        f.canvas.dot(p, 10.0 * s, TEXT, 1.0);
        f.canvas.dot(p, 6.0 * s, m.rgb, 1.0);
    }
    f.lay(sc, along.labels.len())
}

/// A small filled line for each row of `at`, each on a scale of its own, with
/// the cursor's period dotted, and a gap where there is no value.
pub fn sparks(sc: &mut Screen, at: Rect, rows: &[(Rgb, Vec<Option<f64>>)], cursor: usize) {
    if at.w == 0 || rows.is_empty() {
        return;
    }
    let tall = at.h / rows.len().max(1);
    if !sc.pixels {
        for (r, (rgb, values)) in rows.iter().enumerate() {
            let y = at.y + r * tall + tall - 1;
            steps(sc, Rect::new(at.x, y, at.w, 1), *rgb, values, cursor);
        }
        return;
    }
    let mut c = sc.canvas(at);
    let (s, high) = (sc.scale(), (tall * sc.cell.1) as f64);
    for (r, (rgb, values)) in rows.iter().enumerate() {
        let max = values.iter().flatten().copied().fold(0.0, f64::max);
        if max <= 0.0 {
            continue;
        }
        let (pad, top) = (4.0 * s, r as f64 * high);
        let base = top + high - 2.0 * s;
        let step = (c.w as f64 - 2.0 * pad) / (values.len().max(2) - 1) as f64;
        let pen = Pen {
            width: 1.6 * s,
            rgb: *rgb,
            a: 1.0,
        };
        let point = |i: usize| {
            let up = values[i]? / max * (high - 6.0 * s);
            Some((pad + i as f64 * step, base - up))
        };
        let all: Vec<usize> = (0..values.len()).collect();
        for run in all.split(|i| values[*i].is_none()) {
            let points: Vec<Point> = run.iter().filter_map(|i| point(*i)).collect();
            c.area(&points, base, *rgb, 0.22);
            c.line(&points, pen);
        }
        if let Some(p) = (cursor < values.len()).then(|| point(cursor)).flatten() {
            c.dot(p, 5.5 * s, TEXT, 1.0);
        }
    }
    sc.lay(at, c);
}

/// [`sparks`] for one row in characters: a line has no room in half blocks.
fn steps(sc: &mut Screen, at: Rect, rgb: Rgb, values: &[Option<f64>], cursor: usize) {
    const STEPS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let max = values.iter().flatten().copied().fold(0.0, f64::max);
    if max <= 0.0 {
        return;
    }
    let n = values.len();
    let each = (at.w / n).clamp(1, 2);
    // The newest are kept where not all fit.
    let from = n.saturating_sub(at.w / each);
    for (x, i) in (from..n).enumerate() {
        let Some(v) = values[i] else { continue };
        let step = STEPS[((v / max * 7.0).round() as usize).min(7)];
        let rgb = if i == cursor { TEXT } else { rgb };
        let text = String::from(step).repeat(each);
        sc.put(at.x + x * each, at.y, fg(rgb), &text);
    }
}

/// A pill for each row of `at`: parts of 1, from the left, over a track.
pub fn pills(sc: &mut Screen, at: Rect, rows: &[Vec<(Rgb, f64)>]) {
    if at.w == 0 || rows.is_empty() {
        return;
    }
    if !sc.pixels {
        for (r, parts) in rows.iter().enumerate() {
            let y = at.y + r;
            sc.put(at.x, y, fg(TRACK), &"━".repeat(at.w));
            let (mut x, mut sum) = (at.x, 0.0);
            for (rgb, part) in parts.iter().filter(|p| p.1 > 0.0) {
                sum += part;
                let end = at.x + ((sum * at.w as f64).round() as usize).min(at.w);
                x = sc.put(x, y, fg(*rgb), &"━".repeat(end.saturating_sub(x)));
            }
        }
        return;
    }
    let mut c = sc.canvas(at);
    let (w, high) = (c.w as f64, sc.cell.1 as f64);
    let thick = (high * 0.34).max(1.0);
    for (r, parts) in rows.iter().enumerate() {
        let y = (r as f64 + 0.5) * high;
        c.pill((0.0, w), y, thick, TRACK, 1.0);
        // From the last part back, each laid over the one before.
        let mut end: f64 = parts.iter().map(|p| p.1).sum::<f64>().clamp(0.0, 1.0) * w;
        for (rgb, part) in parts.iter().rev() {
            if *part > 0.0 {
                c.pill((0.0, end.max(thick)), y, thick, *rgb, 1.0);
            }
            end -= part * w;
        }
    }
    sc.lay(at, c);
}

/// A week by the hour: a square for each, brighter the more went on. Rows are
/// days from Monday.
pub fn heat(sc: &mut Screen, at: Rect, hours: &[[f64; 24]; 7]) {
    let max = hours.iter().flatten().copied().fold(0.0, f64::max);
    let mut c = sc.canvas(at);
    let (w, h) = (c.w as f64 / 24.0, sc.cell.1 as f64);
    let gap = (w.min(h) * 0.14).max(if sc.pixels { 1.0 } else { 0.0 });
    for (d, row) in hours.iter().enumerate() {
        for (i, v) in row.iter().enumerate() {
            let (x, y) = (i as f64 * w, d as f64 * h);
            let (from, to) = ((x, y), (x + w - gap, y + h - gap));
            c.block(from, to, 2.0 * sc.scale(), TRACK, 1.0);
            if *v > 0.0 && max > 0.0 {
                // By the square root, so an ordinary hour still shows
                // beside the busiest.
                c.block(from, to, 2.0 * sc.scale(), BLUE, (v / max).sqrt());
            }
        }
    }
    sc.lay(at, c);
}

/// How full each past window got, as bars under a ceiling at 100%. Gives how
/// many columns they take.
pub fn peaks(sc: &mut Screen, at: Rect, peaks: &[f64]) -> usize {
    if peaks.is_empty() || at.w == 0 || at.h == 0 {
        return 0;
    }
    let mut c = sc.canvas(at);
    let (w, h, s) = (c.w as f64, c.h as f64, sc.scale());
    let top = 1.5 * s;
    let slot = (w / peaks.len() as f64).min(40.0 * s);
    let pen = Pen {
        width: s,
        rgb: GREY,
        a: 0.6,
    };
    c.dashed((0.0, top), (w, top), (3.0 * s, 3.0 * s), pen);
    c.rect((0.0, h - s), (w, h), FAINT, 1.0);
    for (i, p) in peaks.iter().enumerate() {
        let rgb = match p {
            p if *p >= 0.9 => super::screen::RED,
            p if *p >= 0.75 => ORANGE,
            p if *p >= 0.6 => AMBER,
            _ => BLUE,
        };
        let (x, y) = (i as f64 * slot, h - p.clamp(0.0, 1.0) * (h - top));
        let to = (x + slot * 0.78, h);
        c.block((x, y.min(h - s)), to, 3.0 * s, rgb, 0.85);
    }
    sc.lay(at, c);
    (slot * peaks.len() as f64 / sc.cell.0 as f64).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scale_ends_on_a_round_number_over_the_largest() {
        let top = |max, rows| Scale::new(max, rows).top;
        assert_eq!(top(87.0, 16), 100.0);
        assert_eq!(top(100.0, 16), 100.0);
        assert_eq!(top(3478.0, 16), 4000.0);
        assert_eq!(top(0.0, 16), 1.0);
        assert!((top(0.034, 8) - 0.04).abs() < 1e-9);
    }

    #[test]
    fn a_charts_columns_cover_it_side_by_side() {
        let c = columns(Rect::new(7, 2, 50, 9), 7);
        assert_eq!((c[0].x, c[6].x + c[6].w), (7, 57));
        assert!(c.windows(2).all(|p| p[0].x + p[0].w == p[1].x));
    }

    #[test]
    fn the_cursors_label_shows_and_others_only_where_they_fit() {
        let mut sc = Screen::new(20, 4, None);
        let labels: Vec<String> = (40..50).map(|w| format!("W{w}")).collect();
        let along = Along {
            labels: &labels,
            whole: &[true; 10],
            cursor: 4,
        };
        let layer = vec![(BLUE, vec![1.0; 10])];
        stacked(&mut sc, Rect::new(0, 0, 20, 4), &layer, &along, |v| {
            format!("{v}")
        });
        let text = sc.text();
        let last = text.lines().last().unwrap();
        assert!(last.contains("W44") && last.contains("W49"), "{text}");
        assert!(!last.contains("W45"), "{text}");
    }
}
