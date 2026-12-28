//! The plan windows' use over time, one reading a line.
//!
//! Claude Code gives a status line the 5-hour and weekly windows as they
//! stand, and keeps no history of them, so what isn't written down here is
//! gone. The file outlives sessions: `~/.local/state/tally/
//! limits.jsonl`, in the shape rex-acp's own history has.
//!
//! Every open session redraws each second and repeats the reading its own
//! last response brought, however old. Use only climbs within a window, so a
//! reading counts only when it is above the last one kept for its window, or
//! opens a later window. That also means a window whose use is lowered
//! part-way is not written again until it passes its old height.
//!
//! Two sessions writing at once can still leave a lower reading after a higher
//! one, so a curve drawn from this takes the highest so far in each window.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cache::save_bytes;
use crate::input::{RateLimits, Window};

const FIVE_HOUR: (&str, i64) = ("five_hour", 5 * 3600);
const SEVEN_DAY: (&str, i64) = ("seven_day", 7 * 86400);
/// Resets this close together are one window: the time sent wavers.
pub const RESET_SLACK: i64 = 900;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// When it was read, in seconds since the epoch.
    pub t: i64,
    /// `five_hour` or `seven_day`.
    pub window: String,
    /// The share used, 0 to 1.
    pub used: f64,
    /// When the window resets, in seconds since the epoch.
    pub reset: i64,
}

/// What this program was called first, and still is to some: the folder its
/// readings may be in, and the name a status line may run it by.
pub const FIRST_NAME: &str = "claude-statusline";

/// Where what must outlast a reboot is kept. Readings kept under the first
/// name move here once.
pub fn default_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
    Some(settle(&base))
}

fn settle(base: &Path) -> PathBuf {
    let dir = base.join("tally");
    if !dir.exists() {
        // Another redraw may get there first, or there is nothing to move:
        // either way what is needed is there or made later.
        let _ = fs::rename(base.join(FIRST_NAME), &dir);
    }
    dir
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join("limits.jsonl")
}

/// Appends each window in `sent` that says something new. Failing to write
/// loses history and nothing else, so it is silent.
pub fn record(sent: Option<&RateLimits>, dir: &Path, now: i64) {
    let Some(sent) = sent else { return };
    // The last sample of each window, apart from the history so a redraw
    // reads a hundred bytes, not the file.
    let last_path = dir.join("limits-last.json");
    let mut last: Vec<Sample> = fs::read(&last_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut lines = String::new();
    for ((name, length), window) in [(FIVE_HOUR, &sent.five_hour), (SEVEN_DAY, &sent.seven_day)] {
        let Some(sample) = window.as_ref().and_then(|w| sample(name, length, w, now)) else {
            continue;
        };
        let old = last.iter().position(|s| s.window == name);
        if old.is_some_and(|i| !is_news(&sample, &last[i])) {
            continue;
        }
        let Ok(json) = serde_json::to_string(&sample) else {
            continue;
        };
        lines.push_str(&json);
        lines.push('\n');
        match old {
            Some(i) => last[i] = sample,
            None => last.push(sample),
        }
    }
    if lines.is_empty() || fs::create_dir_all(dir).is_err() {
        return;
    }
    // One write to a file opened for append, so lines from two sessions never
    // mix. Two may write the same reading; it reads the same twice.
    let appended = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path(dir))
        .and_then(|mut f| f.write_all(lines.as_bytes()));
    if appended.is_ok()
        && let Ok(json) = serde_json::to_vec(&last)
    {
        save_bytes(&last_path, &json);
    }
}

/// A window as a sample, if it is one that is open now: a reading left over
/// from a window that has reset says nothing about this one.
fn sample(name: &str, length: i64, w: &Window, now: i64) -> Option<Sample> {
    let (used, reset) = (w.used_percentage?, w.resets_at?);
    let open = reset > now && reset <= now + length + RESET_SLACK;
    (open && !w.remembered && used.is_finite()).then(|| Sample {
        t: now,
        window: name.into(),
        used: (used / 100.0).max(0.0),
        reset,
    })
}

fn is_news(new: &Sample, last: &Sample) -> bool {
    if new.reset > last.reset + RESET_SLACK {
        return true;
    }
    new.reset >= last.reset - RESET_SLACK && new.used > last.used
}

/// Every sample kept in `dir`, and those kept beside it by rex-acp and under
/// this program's first name, oldest first. Lines that don't read are skipped.
pub fn load(dir: &Path) -> Vec<Sample> {
    let read = |p: PathBuf| fs::read_to_string(p).unwrap_or_default();
    let beside = |name: &str| read(path(&dir.with_file_name(name)));
    let mut samples: Vec<Sample> = [beside("rex-acp"), beside(FIRST_NAME), read(path(dir))]
        .iter()
        .flat_map(|text| text.lines())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    samples.sort_by_key(|s| s.t);
    samples
}

/// One window from open to reset, by the highest reading in it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Period {
    pub window: String,
    pub reset: i64,
    pub peak: f64,
    /// When the peak was first read.
    pub peak_at: i64,
    pub readings: usize,
}

/// The windows in `samples`, oldest first.
pub fn periods(samples: &[Sample]) -> Vec<Period> {
    let mut out: Vec<Period> = Vec::new();
    for s in samples {
        match out
            .iter_mut()
            .find(|p| p.window == s.window && (p.reset - s.reset).abs() <= RESET_SLACK)
        {
            Some(p) => {
                p.readings += 1;
                if s.used > p.peak {
                    (p.peak, p.peak_at) = (s.used, s.t);
                }
            }
            None => out.push(Period {
                window: s.window.clone(),
                reset: s.reset,
                peak: s.used,
                peak_at: s.t,
                readings: 1,
            }),
        }
    }
    out.sort_by_key(|p| p.reset);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tally-limits-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn five(used: f64, reset: i64) -> RateLimits {
        RateLimits {
            five_hour: Some(Window {
                used_percentage: Some(used),
                resets_at: Some(reset),
                remembered: false,
            }),
            seven_day: None,
        }
    }

    fn used(dir: &Path) -> Vec<(i64, f64)> {
        load(dir).iter().map(|s| (s.t, s.used)).collect()
    }

    #[test]
    fn a_reading_is_kept_once_and_again_when_it_climbs() {
        let dir = scratch("climb");
        for (t, u) in [(0, 10.0), (1, 10.0), (2, 11.0), (3, 11.0)] {
            record(Some(&five(u, 10_000)), &dir, t);
        }
        assert_eq!(used(&dir), [(0, 0.1), (2, 0.11)]);
    }

    #[test]
    fn an_idle_session_repeating_an_old_reading_adds_nothing() {
        let dir = scratch("idle");
        record(Some(&five(40.0, 10_000)), &dir, 0);
        record(Some(&five(12.0, 10_000)), &dir, 1);
        record(Some(&five(41.0, 10_030)), &dir, 2);
        record(Some(&five(12.0, 10_000)), &dir, 3);
        assert_eq!(used(&dir), [(0, 0.4), (2, 0.41)]);
    }

    #[test]
    fn the_next_window_starts_over_and_the_last_one_stays_out() {
        let dir = scratch("next");
        record(Some(&five(90.0, 10_000)), &dir, 9_000);
        // Reset; another session still sends the window that closed.
        record(Some(&five(2.0, 28_000)), &dir, 10_500);
        record(Some(&five(95.0, 10_000)), &dir, 10_501);
        assert_eq!(used(&dir), [(9_000, 0.9), (10_500, 0.02)]);
        let p = periods(&load(&dir));
        assert_eq!(
            p.iter().map(|p| (p.reset, p.peak)).collect::<Vec<_>>(),
            [(10_000, 0.9), (28_000, 0.02)]
        );
    }

    #[test]
    fn a_reading_that_is_not_of_an_open_window_is_left_out() {
        let dir = scratch("closed");
        record(None, &dir, 0);
        record(Some(&RateLimits::default()), &dir, 0);
        record(Some(&five(22.4, 1_000)), &dir, 2_000);
        record(Some(&five(22.4, 9_000_000)), &dir, 2_000);
        let mut remembered = five(22.4, 3_000);
        remembered.five_hour.as_mut().unwrap().remembered = true;
        record(Some(&remembered), &dir, 2_000);
        assert!(!dir.exists(), "nothing worth a file");
    }

    #[test]
    fn readings_under_the_first_name_move_once_and_are_never_written_over() {
        let base = scratch("moved");
        let old = base.join(FIRST_NAME);
        record(Some(&five(10.0, 10_000)), &old, 0);
        let dir = settle(&base);
        assert_eq!(used(&dir), [(0, 0.1)]);
        assert!(!old.exists());
        // An older build still running writes there again.
        record(Some(&five(20.0, 10_000)), &old, 5);
        assert_eq!(settle(&base), dir);
        assert_eq!(used(&dir), [(0, 0.1), (5, 0.2)]);
    }

    #[test]
    fn a_damaged_history_still_loads_and_grows() {
        let dir = scratch("damaged");
        record(Some(&five(10.0, 10_000)), &dir, 0);
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(path(&dir))
            .unwrap();
        f.write_all(b"{half a li\n").unwrap();
        fs::write(dir.join("limits-last.json"), b"nope").unwrap();
        record(Some(&five(20.0, 10_000)), &dir, 5);
        assert_eq!(used(&dir), [(0, 0.1), (5, 0.2)]);
    }
}
