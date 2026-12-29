//! What the numbers mean, apart from how they are drawn: which band a
//! percentage sits in, how far through its window a usage limit is, and
//! which annunciator lamps are lit.

use jiff::Timestamp;

use crate::input::{Input, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Calm,
    Warn,
    Alert,
}

/// Usage turns to warn at 60% and to alert at 85%.
pub fn level(percent: f64) -> Level {
    match percent {
        p if p >= 85.0 => Level::Alert,
        p if p >= 60.0 => Level::Warn,
        _ => Level::Calm,
    }
}

pub const FIVE_HOURS: i64 = 5 * 3600;
pub const SEVEN_DAYS: i64 = 7 * 86400;

pub fn context_percent(input: &Input) -> Option<f64> {
    let cw = &input.context_window;
    cw.used_percentage
        .or_else(|| match (cw.total_input_tokens, cw.context_window_size) {
            (Some(used), Some(size)) if size > 0 => Some(used as f64 * 100.0 / size as f64),
            _ => None,
        })
}

/// How far through its window a usage limit is, from 0 to 1.
pub fn elapsed(window: &Window, length: i64, now: Timestamp) -> Option<f64> {
    let left = window.resets_at? - now.as_second();
    Some((1.0 - left as f64 / length as f64).clamp(0.0, 1.0))
}

/// Where usage lands at the reset if it keeps its pace so far. Too early in
/// a window the pace is noise, so a projection waits for a tenth of it.
pub fn projected(window: &Window, length: i64, now: Timestamp) -> Option<f64> {
    let elapsed = elapsed(window, length, now)?;
    (elapsed >= 0.1).then(|| window.used_percentage.unwrap_or(0.0) / elapsed)
}

/// Seconds until the prompt cache goes cold: `None` without a cache, zero
/// once it is cold.
pub fn cache_left(input: &Input, now: Timestamp) -> Option<i64> {
    let cache = input.prompt_cache.as_ref()?;
    if cache.warm == Some(false) {
        return Some(0);
    }
    let expires = cache.expires_at?;
    Some((expires - now.as_second()).max(0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lamp {
    pub name: &'static str,
    /// Dark when `None`.
    pub level: Option<Level>,
}

/// The annunciator panel, always in the same order so the eye learns where
/// each lamp sits.
pub fn lamps(input: &Input, now: Timestamp) -> [Lamp; 4] {
    let compact = context_percent(input)
        .map(level)
        .filter(|&l| l > Level::Calm);
    let cold = cache_left(input, now)
        .filter(|&left| left == 0)
        .map(|_| Level::Warn);
    let limits = input.rate_limits.as_ref();
    let burn = |window: Option<&Window>, length| {
        let window = window?;
        if window.used_percentage? >= 90.0 {
            return Some(Level::Alert);
        }
        (projected(window, length, now)? >= 100.0).then_some(Level::Warn)
    };
    [
        Lamp {
            name: "COMPACT",
            level: compact,
        },
        Lamp {
            name: "COLD",
            level: cold,
        },
        Lamp {
            name: "BURN 5H",
            level: burn(limits.and_then(|l| l.five_hour.as_ref()), FIVE_HOURS),
        },
        Lamp {
            name: "BURN 7D",
            level: burn(limits.and_then(|l| l.seven_day.as_ref()), SEVEN_DAYS),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_790_506_800;

    fn now() -> Timestamp {
        Timestamp::from_second(NOW).unwrap()
    }

    fn window(used: f64, left: i64) -> Window {
        Window {
            used_percentage: Some(used),
            resets_at: Some(NOW + left),
            remembered: false,
        }
    }

    fn input(json: &str) -> Input {
        Input::parse(json).unwrap()
    }

    #[test]
    fn a_window_is_measured_from_its_reset() {
        let w = window(22.0, 3 * 3600);
        assert!((elapsed(&w, FIVE_HOURS, now()).unwrap() - 0.4).abs() < 1e-9);
        assert!((projected(&w, FIVE_HOURS, now()).unwrap() - 55.0).abs() < 1e-9);
    }

    #[test]
    fn the_first_tenth_of_a_window_projects_nothing() {
        assert_eq!(
            projected(&window(9.0, FIVE_HOURS - 60), FIVE_HOURS, now()),
            None
        );
    }

    #[test]
    fn burn_lights_when_the_pace_would_hit_the_limit_before_the_reset() {
        let lamp = |w: Window| {
            let i = Input {
                rate_limits: Some(crate::input::RateLimits {
                    five_hour: Some(w),
                    seven_day: None,
                }),
                ..Input::default()
            };
            lamps(&i, now())[2].level
        };
        // 40% through the window: 39% used is on pace for 98%, 41% for 103%.
        assert_eq!(lamp(window(39.0, 3 * 3600)), None);
        assert_eq!(lamp(window(41.0, 3 * 3600)), Some(Level::Warn));
        assert_eq!(lamp(window(92.0, 60)), Some(Level::Alert));
    }

    #[test]
    fn compact_follows_the_context_bands() {
        let at = |p: f64| {
            lamps(
                &input(&format!(
                    r#"{{"context_window":{{"used_percentage":{p}}}}}"#
                )),
                now(),
            )[0]
            .level
        };
        assert_eq!(at(59.0), None);
        assert_eq!(at(60.0), Some(Level::Warn));
        assert_eq!(at(85.0), Some(Level::Alert));
    }

    #[test]
    fn a_cache_is_cold_when_it_says_so_or_its_time_is_up() {
        let cold = |json: &str| lamps(&input(json), now())[1].level;
        assert_eq!(
            cold(r#"{"prompt_cache":{"warm":false}}"#),
            Some(Level::Warn)
        );
        assert_eq!(
            cold(&format!(
                r#"{{"prompt_cache":{{"warm":true,"expires_at":{}}}}}"#,
                NOW - 1
            )),
            Some(Level::Warn)
        );
        assert_eq!(
            cold(&format!(
                r#"{{"prompt_cache":{{"warm":true,"expires_at":{}}}}}"#,
                NOW + 90
            )),
            None
        );
        assert_eq!(cold("{}"), None);
    }
}
