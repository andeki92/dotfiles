//! A project: the main checkout of a repository.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub label: String,
    pub root: PathBuf,
}

impl Project {
    /// The one `dir` is in, a worktree's being that of its main checkout.
    pub fn of(dir: &Path) -> Option<Self> {
        let root = root(dir)?;
        let label = root.file_name()?.to_string_lossy().into_owned();
        Some(Self { label, root })
    }

    /// Where work on it goes on: the main checkout and each worktree.
    pub fn checkouts(&self) -> Vec<PathBuf> {
        let trees = fs::read_dir(self.root.join(".git/worktrees"));
        let trees = trees.into_iter().flatten().flatten().filter_map(|e| {
            let to = fs::read_to_string(e.path().join("gitdir")).ok()?;
            Some(Path::new(to.trim()).parent()?.to_owned())
        });
        std::iter::once(self.root.clone()).chain(trees).collect()
    }
}

/// `.git` is a folder in a main checkout. In a worktree it is a file that names
/// one, `<main>/.git/worktrees/<name>`.
fn root(dir: &Path) -> Option<PathBuf> {
    for at in dir.ancestors() {
        let git = at.join(".git");
        if git.is_dir() {
            return Some(at.to_owned());
        }
        if let Ok(to) = fs::read_to_string(&git) {
            let to = at.join(to.trim().strip_prefix("gitdir: ")?);
            // Not so a submodule's, which is its own project.
            let trees = to.parent().filter(|p| p.ends_with(".git/worktrees"));
            let main = trees.and_then(|t| t.parent()?.parent());
            return Some(main.unwrap_or(at).to_owned());
        }
    }
    None
}

#[cfg(test)]
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("grove-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worktree_belongs_to_its_main_checkout() {
        let dir = scratch("project");
        let main = dir.join("orchard");
        let tree = main.join(".claude/worktrees/7-wall");
        let named = main.join(".git/worktrees/7-wall");
        fs::create_dir_all(&named).unwrap();
        fs::create_dir_all(tree.join("src")).unwrap();
        fs::write(tree.join(".git"), format!("gitdir: {}\n", named.display())).unwrap();
        let back = tree.join(".git");
        fs::write(named.join("gitdir"), format!("{}\n", back.display())).unwrap();
        let project = Project::of(&tree.join("src")).unwrap();
        assert_eq!((project.label.as_str(), &project.root), ("orchard", &main));
        assert_eq!(project.checkouts(), [main, tree]);
        assert_eq!(Project::of(Path::new("/")), None);
    }
}
