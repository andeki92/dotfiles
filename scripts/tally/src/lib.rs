//! A Claude Code status line in the manner of a 1970s mission console:
//! context, prompt cache, the 5-hour and weekly usage windows, and the skills
//! currently loaded into the context window.

pub mod cache;
pub mod demo;
pub mod git;
pub mod history;
pub mod input;
pub mod limits;
pub mod priority;
pub mod readings;
pub mod render;
pub mod report;
pub mod run;
pub mod theme;
pub mod transcript;
pub mod usage;

use std::path::Path;

pub use input::Input;
pub use render::{Env, render};

/// Everything the panel needs beyond stdin: the branch from `HEAD` and the
/// skills from the transcript, resumed from the scan saved in `cache_dir`,
/// any usage window Claude Code left out, from the last reading saved there,
/// and the active run, from the file the akle-skills plugin writes there. Any
/// may be missing; the panel says so.
pub fn draw(input: &Input, env: &Env, cache_dir: &Path) -> String {
    let branch = input
        .worktree
        .as_ref()
        .and_then(|w| w.branch.clone())
        .or_else(|| git::branch(Path::new(input.dir()?)));
    let skills = input
        .transcript_path
        .as_deref()
        .map(|p| cache::skills(Path::new(p), cache_dir))
        .unwrap_or_default();
    let mut input = input.clone();
    input.rate_limits = Some(cache::limits(
        input.rate_limits.as_ref(),
        cache_dir,
        env.now.as_second(),
    ));
    let run = input
        .session_id
        .as_deref()
        .and_then(|id| run::read(cache_dir, id));
    render(&input, branch.as_deref(), &skills, run.as_ref(), env)
}
