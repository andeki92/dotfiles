//! Where the last run stopped reading the transcript.
//!
//! The status line redraws every second, and a long session's transcript runs
//! to tens of megabytes, so re-reading it each time would be nearly all of a
//! run's cost. A transcript only grows, so each run reads from the offset the
//! last one reached and saves the scan so far beside it. A transcript that
//! shrank, was replaced (a different inode), or was rewritten under the
//! offset (the bytes just before it changed) is read again from the start.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::input::{RateLimits, Window};
use crate::transcript::{Scan, SkillUse};

#[derive(Default, Serialize, Deserialize)]
struct State {
    inode: u64,
    offset: u64,
    /// The last bytes read before `offset`, to tell a transcript that grew
    /// from one rewritten in place.
    tail: Vec<u8>,
    scan: Scan,
}

const TAIL: usize = 64;
const CHUNK: usize = 1 << 20;

/// The default home for saved scans: one small file per session, in the
/// per-user temporary directory the OS clears on its own. It keeps the name
/// this program had first: akle-skills writes its runs there ([`crate::run`]).
///
/// Linux has one temporary directory for everyone, where another user may
/// have made a folder by this name. One that isn't ours is not used.
pub fn default_dir() -> PathBuf {
    let shared = std::env::temp_dir().join("claude-statusline");
    choose(shared, crate::limits::default_dir())
}

/// `shared` if it is ours, or else a folder in `state`. With neither, a place
/// that nothing can be kept in or read from: the panel does without.
fn choose(shared: PathBuf, state: Option<PathBuf>) -> PathBuf {
    if is_ours(&shared) {
        return shared;
    }
    state.map_or("/dev/null".into(), |state| state.join("cache"))
}

/// Whether `dir` is a folder of this user's that no one else can write in.
/// Makes it when nothing is there. One that its group can write in, as the
/// plugin makes it under a umask of 002, is closed to them first.
fn is_ours(dir: &Path) -> bool {
    let look = || fs::symlink_metadata(dir);
    let meta = look().or_else(|_| {
        fs::DirBuilder::new().mode(0o700).create(dir)?;
        look()
    });
    // SAFETY: geteuid takes nothing, touches no memory and can't fail.
    let me = unsafe { libc::geteuid() };
    let Ok(m) = meta else { return false };
    if !m.is_dir() || m.uid() != me || m.mode() & 0o002 != 0 {
        return false;
    }
    let closed = fs::Permissions::from_mode(m.mode() & 0o7755);
    m.mode() & 0o020 == 0 || fs::set_permissions(dir, closed).is_ok()
}

pub fn skills(transcript: &Path, dir: &Path) -> Vec<SkillUse> {
    let Ok(meta) = fs::metadata(transcript) else {
        return Vec::new();
    };
    let saved = state_path(transcript, dir);
    let fresh = || State {
        inode: meta.ino(),
        ..State::default()
    };
    let mut state = fs::read(&saved)
        .ok()
        .and_then(|b| serde_json::from_slice::<State>(&b).ok())
        .filter(|s| s.inode == meta.ino() && s.offset <= meta.len())
        .unwrap_or_else(fresh);

    let Ok(mut file) = File::open(transcript) else {
        return state.scan.skills;
    };
    let before = (state.offset, state.inode);
    let rewritten = !tail_matches(&mut file, &state);
    if rewritten {
        state = fresh();
    }
    if file.seek(SeekFrom::Start(state.offset)).is_ok() {
        read_on(&mut file, &mut state);
    }
    if rewritten || (state.offset, state.inode) != before {
        save(&saved, &state);
    }
    state.scan.skills
}

fn tail_matches(file: &mut File, state: &State) -> bool {
    let mut seen = vec![0; state.tail.len()];
    file.seek(SeekFrom::Start(state.offset - seen.len() as u64))
        .is_ok()
        && file.read_exact(&mut seen).is_ok()
        && seen == state.tail
}

/// Reads to the end a chunk at a time, so even the first read of a long
/// session holds a chunk and the longest line in memory, not the file.
fn read_on(file: &mut File, state: &mut State) {
    let mut chunk = vec![0; CHUNK];
    let mut pending = Vec::new();
    loop {
        let n = match file.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        pending.extend_from_slice(&chunk[..n]);
        let used = state.scan.feed_lines(&pending);
        if used == 0 {
            continue;
        }
        state
            .tail
            .extend_from_slice(&pending[used.saturating_sub(TAIL)..used]);
        state.tail.drain(..state.tail.len().saturating_sub(TAIL));
        state.offset += used as u64;
        pending.drain(..used);
    }
}

/// The usage windows, each one Claude Code left out filled from the last
/// reading of it that has not reset yet.
///
/// Claude Code sends `rate_limits` only some of the time: not before a
/// session's first response, and not on every redraw after it. The limits
/// belong to the account, not the session, so one reading serves every
/// session until its window resets. A remembered window is marked, since
/// usage only climbs within a window and a remembered figure may be low.
pub fn limits(sent: Option<&RateLimits>, dir: &Path, now: i64) -> RateLimits {
    let path = dir.join("rate-limits.json");
    let (merged, changed) = merge(sent, &path, now);
    // Written only when a reading changes, not on every redraw.
    if changed.is_none() {
        return merged;
    }
    // Another session may have written the other window meanwhile, so what is
    // there is read again by one at a time.
    // Without a turn nothing is written: the next redraw tries again.
    let Some(_held) = lock(dir) else {
        return merged;
    };
    let (merged, changed) = merge(sent, &path, now);
    if let Some(json) = changed {
        save_bytes(&path, &json);
    }
    merged
}

/// `sent` with its gaps filled from `path`, and what to write there if that
/// says something new.
fn merge(sent: Option<&RateLimits>, path: &Path, now: i64) -> (RateLimits, Option<Vec<u8>>) {
    let saved_bytes = fs::read(path).ok();
    let saved: RateLimits = saved_bytes
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();
    let pick = |sent: Option<&Window>, saved: Option<Window>| match sent {
        // An idle session goes on sending its last reading after the reset.
        Some(w) if w.used_percentage.is_some() && w.resets_at.is_none_or(|at| at > now) => {
            Some(w.clone())
        }
        _ => saved
            .filter(|w| w.resets_at.is_some_and(|at| at > now))
            .map(|w| Window {
                remembered: true,
                ..w
            }),
    };
    let merged = RateLimits {
        five_hour: pick(sent.and_then(|l| l.five_hour.as_ref()), saved.five_hour),
        seven_day: pick(sent.and_then(|l| l.seven_day.as_ref()), saved.seven_day),
    };
    let json = serde_json::to_vec(&merged).ok();
    let changed = json.filter(|json| saved_bytes.as_deref() != Some(&json[..]));
    (merged, changed)
}

/// Holds `dir` for one process at a time, until what is returned is dropped.
/// `None` when there is no lock to be had.
pub(crate) fn lock(dir: &Path) -> Option<File> {
    fs::create_dir_all(dir).ok()?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".lock"))
        .ok()?;
    file.lock().ok()?;
    Some(file)
}

fn state_path(transcript: &Path, dir: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    transcript.hash(&mut hasher);
    dir.join(format!("{:016x}.json", hasher.finish()))
}

/// Write-then-rename, so a run cancelled mid-write (Claude Code cancels one
/// when the next is due) never leaves a torn file for the next to read.
fn save(path: &Path, state: &State) {
    if let Ok(json) = serde_json::to_vec(state) {
        save_bytes(path, &json);
    }
}

/// Writes `path`, for this user alone to read. Whether `bytes` are in it now.
pub(crate) fn save_bytes(path: &Path, bytes: &[u8]) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let _ = fs::create_dir_all(dir);
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    // Only ever a new file: a link left by that name would be written through.
    let new = || {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
    };
    let file = new().or_else(|_| {
        fs::remove_file(&tmp)?;
        new()
    });
    let saved = file
        .and_then(|mut f| f.write_all(bytes))
        .and_then(|()| fs::rename(&tmp, path));
    if saved.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    saved.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::skills_in_context;
    use std::io::Write;

    fn scratch(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("tally-cache-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        (root.join("session.jsonl"), root.join("cache"))
    }

    fn skill(name: &str) -> String {
        serde_json::json!({
            "type": "user", "isMeta": true,
            "message": {"content": [{"type": "text", "text": format!("Base directory for this skill: /s/{name}\n\nbody")}]}
        })
        .to_string()
    }

    fn append(path: &Path, text: &str) {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    fn names(skills: &[SkillUse]) -> Vec<(&str, u32)> {
        skills.iter().map(|s| (&s.name[..], s.loads)).collect()
    }

    #[test]
    fn a_growing_transcript_reads_the_same_as_a_full_scan() {
        let (transcript, cache) = scratch("grow");
        append(&transcript, &format!("{}\n", skill("grill")));
        assert_eq!(names(&skills(&transcript, &cache)), [("grill", 1)]);

        // A line still being written is left for the next run, not lost.
        let next = skill("idea");
        let (head, tail) = next.split_at(20);
        append(&transcript, head);
        assert_eq!(names(&skills(&transcript, &cache)), [("grill", 1)]);
        append(&transcript, &format!("{tail}\n{}\n", skill("grill")));

        let resumed = skills(&transcript, &cache);
        assert_eq!(names(&resumed), [("grill", 2), ("idea", 1)]);
        assert_eq!(resumed, skills_in_context(File::open(&transcript).unwrap()));
    }

    #[test]
    fn a_replaced_transcript_is_read_again_from_the_start() {
        let (transcript, cache) = scratch("replace");
        append(
            &transcript,
            &format!("{}\n{}\n", skill("grill"), skill("idea")),
        );
        assert_eq!(skills(&transcript, &cache).len(), 2);

        fs::remove_file(&transcript).unwrap();
        append(&transcript, &format!("{}\n", skill("ship")));
        assert_eq!(names(&skills(&transcript, &cache)), [("ship", 1)]);
    }

    #[test]
    fn a_transcript_rewritten_in_place_is_read_again() {
        let (transcript, cache) = scratch("rewrite");
        append(
            &transcript,
            &format!("{}\n{}\n", skill("grill"), skill("idea")),
        );
        assert_eq!(skills(&transcript, &cache).len(), 2);

        // Same file, same inode, now longer: but not an append.
        let mut f = fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&transcript)
            .unwrap();
        write!(
            f,
            "{}\n{}\n{}\n",
            skill("implement"),
            skill("spec-review"),
            skill("ship")
        )
        .unwrap();
        drop(f);
        assert_eq!(
            names(&skills(&transcript, &cache)),
            [("implement", 1), ("spec-review", 1), ("ship", 1)]
        );
    }

    #[test]
    fn a_rewrite_of_the_same_length_is_read_again_once() {
        let (transcript, cache) = scratch("same-length");
        append(&transcript, &format!("{}\n", skill("grill")));
        let _ = skills(&transcript, &cache);
        fs::write(&transcript, format!("{}\n", skill("ships"))).unwrap();
        assert_eq!(names(&skills(&transcript, &cache)), [("ships", 1)]);
        let saved = fs::read_to_string(state_path(&transcript, &cache)).unwrap();
        assert!(saved.contains("ships"), "{saved}");
    }

    fn window(used: f64, resets_at: i64) -> Window {
        Window {
            used_percentage: Some(used),
            resets_at: Some(resets_at),
            remembered: false,
        }
    }

    #[test]
    fn a_folder_or_file_another_user_could_have_laid_out_is_not_used() {
        use std::os::unix::fs::symlink;
        let (_, root) = scratch("planted");
        fs::create_dir_all(&root).unwrap();
        let (dir, link) = (root.join("new"), root.join("link"));
        assert!(is_ours(&dir) && is_ours(&dir), "made, then found");
        symlink(&dir, &link).unwrap();
        assert!(!is_ours(&link));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!is_ours(&dir));
        assert_eq!(choose(dir.clone(), Some(root.clone())), root.join("cache"));
        let nowhere = choose(dir.clone(), None);
        assert!(!save_bytes(&nowhere.join("a.json"), b"x") && lock(&nowhere).is_none());

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o775)).unwrap();
        assert!(is_ours(&dir));
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o755);

        let (path, other) = (root.join("a.json"), root.join("other"));
        fs::write(&other, "theirs").unwrap();
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        symlink(&other, tmp).unwrap();
        assert!(save_bytes(&path, b"ours"));
        assert_eq!(fs::read_to_string(&other).unwrap(), "theirs");
        assert_eq!(fs::read_to_string(&path).unwrap(), "ours");
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_folder_is_held_by_one_at_a_time() {
        let (_, dir) = scratch("held");
        let held = lock(&dir);
        let file = File::open(dir.join(".lock")).unwrap();
        assert!(file.try_lock().is_err());
        drop(held);
        // No lock, no write: a folder where its file should be.
        let (_, dir) = scratch("no-lock");
        fs::create_dir_all(dir.join(".lock")).unwrap();
        let sent = RateLimits {
            five_hour: Some(window(22.0, 1_000)),
            seven_day: None,
        };
        assert!(limits(Some(&sent), &dir, 100).five_hour.is_some());
        assert!(!dir.join("rate-limits.json").exists());
        assert!(file.try_lock().is_ok());
    }

    #[test]
    fn a_window_left_out_is_filled_from_the_last_reading() {
        let (_, dir) = scratch("limits");
        let sent = RateLimits {
            five_hour: Some(window(22.0, 1_000)),
            seven_day: Some(window(48.0, 9_000)),
        };
        let first = limits(Some(&sent), &dir, 100);
        assert!(!first.five_hour.unwrap().remembered);

        // Next redraw: Claude Code sends the weekly window only.
        let only_week = RateLimits {
            five_hour: None,
            seven_day: Some(window(49.0, 9_000)),
        };
        let second = limits(Some(&only_week), &dir, 200);
        let five = second.five_hour.unwrap();
        assert_eq!((five.used_percentage, five.remembered), (Some(22.0), true));
        assert_eq!(second.seven_day.unwrap().used_percentage, Some(49.0));

        // Nothing sent at all, in another session: still both.
        let third = limits(None, &dir, 300);
        assert_eq!(third.seven_day.unwrap().used_percentage, Some(49.0));
    }

    #[test]
    fn a_remembered_window_is_dropped_once_it_resets() {
        let (_, dir) = scratch("reset");
        let sent = RateLimits {
            five_hour: Some(window(80.0, 1_000)),
            seven_day: None,
        };
        let _ = limits(Some(&sent), &dir, 100);
        assert!(limits(None, &dir, 999).five_hour.is_some());
        assert!(limits(None, &dir, 1_000).five_hour.is_none());
    }

    #[test]
    fn an_idle_sessions_reading_from_before_the_reset_gives_way_to_a_newer_one() {
        let (_, dir) = scratch("idle");
        let sent = |used, resets_at| RateLimits {
            five_hour: Some(window(used, resets_at)),
            seven_day: None,
        };
        assert!(
            limits(Some(&sent(95.0, 1_000)), &dir, 1_000)
                .five_hour
                .is_none()
        );
        let _ = limits(Some(&sent(3.0, 9_000)), &dir, 1_100);
        for _ in 0..2 {
            let five = limits(Some(&sent(95.0, 1_000)), &dir, 1_200).five_hour;
            assert_eq!(five.unwrap().used_percentage, Some(3.0));
        }
    }

    #[test]
    fn a_corrupt_saved_scan_is_ignored() {
        let (transcript, cache) = scratch("corrupt");
        append(&transcript, &format!("{}\n", skill("grill")));
        let _ = skills(&transcript, &cache);
        fs::write(state_path(&transcript, &cache), b"{not json").unwrap();
        assert_eq!(names(&skills(&transcript, &cache)), [("grill", 1)]);
    }
}
