//! A plan window's use over its period, as a burn-up chart: the share used,
//! filled from nothing at the window's start through each reading to now,
//! under a ceiling at 100%, so the gap up to it is what's left; an even pace
//! from empty at the start to full at the reset; where the pace so far ends;
//! and under it a bar for each stretch of time, on a scale of its own.
//!
//! Readings come only when the use has climbed, so a climb is spread over the
//! hours work was done in since the one before.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::canvas::{Canvas, Pen, Point, Rgb};
use super::screen::{BLUE, FAINT, GREY, ORANGE, RED};
use crate::limits::{RESET_SLACK, Sample};

const HOUR: i64 = 3600;

/// The lengths a bar may stand for: the shortest that fits is used.
const BUCKETS: [i64; 10] = [
    300,
    600,
    900,
    1800,
    HOUR,
    2 * HOUR,
    3 * HOUR,
    6 * HOUR,
    12 * HOUR,
    24 * HOUR,
];
/// A bar is at least this many pixels wide, gap included.
const BAR: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub start: i64,
    pub reset: i64,
    pub now: i64,
    pub used: f64,
    /// As (when, share used), each above the last.
    readings: Vec<(i64, f64)>,
    /// How much work was done in each hour, as (its start, its weight).
    work: Vec<(i64, f64)>,
}

impl Window {
    /// The window of `length` seconds named `name` that is open at `now`.
    pub fn open(
        name: &str,
        length: i64,
        samples: &[Sample],
        work: &[(i64, f64)],
        now: i64,
    ) -> Option<Self> {
        let of = || samples.iter().filter(|s| s.window == name);
        let reset = of().filter(|s| s.reset > now).map(|s| s.reset).max()?;
        let start = reset - length;
        let mut readings: Vec<(i64, f64)> = Vec::new();
        for s in of().filter(|s| (s.reset - reset).abs() <= RESET_SLACK && s.t <= now) {
            // Two sessions writing at once may leave a lower one behind.
            if readings.last().is_none_or(|r| s.used > r.1) {
                readings.push((s.t.max(start), s.used));
            }
        }
        let used = readings.last()?.1.min(1.0);
        let work = work
            .iter()
            .filter(|w| w.0 + HOUR > start && w.0 < now && w.1 > 0.0)
            .copied()
            .collect();
        Some(Self {
            start,
            reset,
            now: now.max(start + 1),
            used,
            readings,
            work,
        })
    }

    fn span(&self) -> f64 {
        (self.reset - self.start).max(1) as f64
    }

    /// The share an even pace would have used by now.
    pub fn even(&self) -> f64 {
        (self.now - self.start) as f64 / self.span()
    }

    /// The share used at the reset if the average pace so far holds.
    pub fn at_reset(&self) -> f64 {
        self.used / self.even().max(1e-6)
    }

    /// When the pace so far runs out, if it does before the reset.
    pub fn out_at(&self) -> Option<i64> {
        let end = self.at_reset();
        (end >= 1.0).then(|| self.start + (self.span() / end) as i64)
    }

    /// Blue, orange when ahead of the even pace, red past 90%.
    pub fn rgb(&self) -> Rgb {
        if self.used >= 0.9 {
            RED
        } else if self.used > self.even() + 0.02 {
            ORANGE
        } else {
            BLUE
        }
    }

    /// The share used over time: nothing at the start, then climbing with
    /// the work between two readings, or straight where there was none.
    pub fn curve(&self) -> Vec<(i64, f64)> {
        let mut out = vec![(self.start, 0.0)];
        let last = (self.now, self.used);
        for &(b, ub) in self.readings.iter().chain([&last]) {
            let (a, ua) = out[out.len() - 1];
            let parts: Vec<(i64, i64, f64)> = self
                .work
                .iter()
                .filter_map(|&(s, w)| {
                    let (from, to) = (s.max(a), (s + HOUR).min(b));
                    (to > from).then(|| (from, to, w * (to - from) as f64))
                })
                .collect();
            let total: f64 = parts.iter().map(|p| p.2).sum();
            if total > 0.0 && ub > ua {
                let mut sum = 0.0;
                for (from, to, w) in parts {
                    out.push((from, ua + (ub - ua) * sum / total));
                    sum += w;
                    out.push((to, ua + (ub - ua) * sum / total));
                }
            }
            out.push((b, ub.max(ua)));
        }
        out
    }

    /// The length a bar stands for in a chart `width` pixels wide.
    pub fn bucket(&self, width: usize) -> i64 {
        let most = (width / BAR).max(1) as f64;
        BUCKETS
            .into_iter()
            .find(|b| self.span() / *b as f64 <= most)
            .unwrap_or(24 * HOUR)
    }

    /// How much of the window each stretch of `bucket` seconds up to now used.
    pub fn rises(&self, bucket: i64) -> Vec<f64> {
        let curve: Vec<Point> = self.curve().iter().map(|p| (p.0 as f64, p.1)).collect();
        let at = |t: i64| super::canvas::interpolate(&curve, t as f64);
        let mut out = Vec::new();
        let mut t = self.start;
        while t < self.now {
            out.push(at((t + bucket).min(self.now)) - at(t));
            t += bucket;
        }
        out
    }

    /// Each local midnight by its weekday in a period longer than a day, each
    /// hour in a shorter one.
    pub fn ticks(&self, tz: &TimeZone) -> Vec<(i64, String)> {
        let days = self.reset - self.start > 24 * HOUR;
        let first = self.start.div_euclid(HOUR) * HOUR + HOUR;
        (0..)
            .map(|n| first + n * HOUR)
            .take_while(|t| *t < self.reset)
            .filter_map(|t| {
                let z = Timestamp::from_second(t).ok()?.to_zoned(tz.clone());
                match days {
                    true => (z.hour() == 0).then(|| (t, z.strftime("%a").to_string())),
                    false => Some((t, z.strftime("%H:%M").to_string())),
                }
            })
            .collect()
    }

    /// Where `t` is in the period, from 0 to 1.
    pub fn along(&self, t: i64) -> f64 {
        ((t - self.start) as f64 / self.span()).clamp(0.0, 1.0)
    }

    /// Draws the chart on all of `c`: the burn-up, and the bars under it.
    pub fn draw(&self, c: &mut Canvas, s: f64, tz: &TimeZone) {
        let (w, h, rgb) = (c.w as f64, c.h as f64, self.rgb());
        let bars = h * 0.2;
        let (top, bottom) = (1.5 * s, h - bars - 4.0 * s);
        let x = |t: i64| self.along(t) * w;
        let y = |u: f64| bottom - u.clamp(0.0, 1.0) * (bottom - top);
        let pen = |width: f64, rgb: Rgb, a: f64| Pen {
            width: width * s,
            rgb,
            a,
        };
        for (t, _) in self.ticks(tz) {
            let x = x(t);
            c.rect((x - s / 2.0, top), (x + s / 2.0, h), FAINT, 0.45);
        }
        c.dashed(
            (0.0, top),
            (w, top),
            (3.0 * s, 3.0 * s),
            pen(1.0, GREY, 0.6),
        );
        c.rect((0.0, bottom - s / 2.0), (w, bottom + s / 2.0), FAINT, 1.0);
        c.line(&[(0.0, bottom), (w, top)], pen(1.2, GREY, 0.45));
        let curve: Vec<Point> = self.curve().iter().map(|p| (x(p.0), y(p.1))).collect();
        c.area(&curve, bottom, rgb, 0.28);
        c.line(&curve, pen(2.2, rgb, 1.0));
        let here = (x(self.now), y(self.used));
        if self.now < self.reset {
            let end = match self.at_reset() {
                p if p > 1.0 => (w / p, top),
                p => (w, y(p)),
            };
            c.dashed(here, end, (5.0 * s, 4.0 * s), pen(1.8, rgb, 0.85));
        }
        c.rect(
            (here.0 - s / 2.0, top),
            (here.0 + s / 2.0, bottom),
            GREY,
            0.35,
        );
        c.dot(here, 12.0 * s, rgb, 0.3);
        c.dot(here, 7.0 * s, rgb, 1.0);

        let bucket = self.bucket((w / s) as usize);
        let rises = self.rises(bucket);
        let peak = rises.iter().copied().fold(0.0, f64::max);
        for (i, v) in rises.iter().enumerate().filter(|(_, v)| **v > 0.0) {
            let t = self.start + i as i64 * bucket;
            let (x0, x1) = (x(t), x((t + bucket).min(self.reset)));
            let gap = s.min((x1 - x0) / 3.0);
            let bar = (v / peak * bars).max(s);
            c.block((x0, h - bar), (x1 - gap, h), 1.5 * s, rgb, 0.9);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(t: i64, used: f64) -> Sample {
        Sample {
            t,
            window: "w".into(),
            used,
            reset: 100 * HOUR,
        }
    }

    fn window(samples: &[Sample], work: &[(i64, f64)], now: i64) -> Window {
        Window::open("w", 100 * HOUR, samples, work, now * HOUR).unwrap()
    }

    #[test]
    fn the_pace_so_far_says_where_it_ends() {
        let w = window(&[sample(20 * HOUR, 0.1)], &[], 50);
        assert_eq!((w.even(), w.at_reset(), w.out_at()), (0.5, 0.2, None));
        let w = window(&[sample(20 * HOUR, 0.5)], &[], 25);
        assert_eq!((w.at_reset(), w.out_at()), (2.0, Some(50 * HOUR)));
        assert_eq!(w.rgb(), ORANGE);
    }

    #[test]
    fn a_climb_is_spread_over_the_hours_worked() {
        // 40% more between hours 10 and 20, worked in 12 and, thrice as
        // much, in 15.
        let samples = [sample(10 * HOUR, 0.1), sample(20 * HOUR, 0.5)];
        let work = [(12 * HOUR, 1.0), (15 * HOUR, 3.0)];
        let rises = window(&samples, &work, 20).rises(HOUR);
        assert!((rises[12] - 0.1).abs() < 1e-9 && (rises[15] - 0.3).abs() < 1e-9);
        assert!(
            rises[13].abs() < 1e-9 && rises[19].abs() < 1e-9,
            "{rises:?}"
        );
    }

    #[test]
    fn a_lower_reading_left_behind_is_passed_over() {
        let samples = [
            sample(HOUR, 0.3),
            sample(2 * HOUR, 0.2),
            sample(3 * HOUR, 0.4),
        ];
        let curve = window(&samples, &[], 4).curve();
        assert!(curve.windows(2).all(|p| p[0].1 <= p[1].1), "{curve:?}");
    }

    #[test]
    fn a_window_that_has_reset_is_not_open() {
        assert_eq!(
            Window::open("w", HOUR, &[sample(0, 0.1)], &[], 100 * HOUR),
            None
        );
        assert_eq!(Window::open("v", HOUR, &[sample(0, 0.1)], &[], 0), None);
    }
}
