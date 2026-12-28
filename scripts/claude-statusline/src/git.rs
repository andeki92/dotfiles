//! The checked-out branch, read from `HEAD` directly: spawning `git` on every
//! redraw costs more than the rest of the status line put together.

use std::fs;
use std::path::{Path, PathBuf};

pub fn branch(dir: &Path) -> Option<String> {
    let head = fs::read_to_string(git_dir(dir)?.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: ") {
        Some(r) => Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_owned()),
        // Detached: the short sha, as `git status` would name it.
        None => Some(head.chars().take(7).collect()),
    }
}

/// `.git` is a directory in a main checkout and a `gitdir:` pointer file in a
/// linked worktree.
fn git_dir(dir: &Path) -> Option<PathBuf> {
    for ancestor in dir.ancestors() {
        let dot_git = ancestor.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if dot_git.is_file() {
            let pointer = fs::read_to_string(&dot_git).ok()?;
            let target = pointer.trim().strip_prefix("gitdir: ")?;
            return Some(ancestor.join(target));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("claude-statusline-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_the_branch_from_a_parent_checkout() {
        let root = scratch("main");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        assert_eq!(branch(&root.join("src/deep")).as_deref(), Some("feature/x"));
    }

    #[test]
    fn follows_a_worktree_pointer_and_shortens_a_detached_head() {
        let root = scratch("wt");
        fs::create_dir_all(root.join("main/.git/worktrees/wt")).unwrap();
        fs::write(root.join("main/.git/worktrees/wt/HEAD"), "4e585b2c0ffee\n").unwrap();
        fs::create_dir_all(root.join("wt")).unwrap();
        fs::write(root.join("wt/.git"), "gitdir: ../main/.git/worktrees/wt\n").unwrap();
        assert_eq!(branch(&root.join("wt")).as_deref(), Some("4e585b2"));
    }

    #[test]
    fn nothing_outside_a_repository() {
        assert_eq!(branch(Path::new("/")), None);
    }
}
