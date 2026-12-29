//! The JSON Claude Code writes to a status line command's stdin.
//!
//! Every field is optional: Claude Code omits some until the first API
//! response (`rate_limits`, `prompt_cache`), nulls others early in a session
//! (`context_window.used_percentage`), and adds new ones between versions, so
//! nothing here may fail on absence or on a field it does not know.

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Input {
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub transcript_path: Option<String>,
    pub model: Model,
    pub workspace: Workspace,
    pub worktree: Option<Worktree>,
    pub cost: Cost,
    pub context_window: ContextWindow,
    pub prompt_cache: Option<PromptCache>,
    pub rate_limits: Option<RateLimits>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Model {
    pub id: Option<String>,
    pub display_name: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub current_dir: Option<String>,
    pub project_dir: Option<String>,
    pub repo: Option<Repo>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Repo {
    pub name: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Worktree {
    pub name: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Cost {
    pub total_duration_ms: Option<u64>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct ContextWindow {
    pub total_input_tokens: Option<u64>,
    pub context_window_size: Option<u64>,
    pub used_percentage: Option<f64>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct PromptCache {
    pub warm: Option<bool>,
    pub hit_ratio: Option<f64>,
    pub expires_at: Option<i64>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct RateLimits {
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Window {
    pub used_percentage: Option<f64>,
    pub resets_at: Option<i64>,
    /// Not from this input: the last reading saved by an earlier run, shown
    /// because Claude Code left the window out (see `cache::limits`).
    #[serde(skip)]
    pub remembered: bool,
}

impl Input {
    pub fn parse(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    pub fn dir(&self) -> Option<&str> {
        self.workspace
            .current_dir
            .as_deref()
            .or(self.cwd.as_deref())
    }

    /// The header's name: the repository from `origin`, else the directory
    /// Claude Code was launched in.
    pub fn project_name(&self) -> String {
        let repo = self.workspace.repo.as_ref().and_then(|r| r.name.clone());
        let dir = self
            .workspace
            .project_dir
            .as_deref()
            .or(self.dir())
            .and_then(|d| std::path::Path::new(d).file_name())
            .map(|n| n.to_string_lossy().into_owned());
        repo.or(dir).unwrap_or_else(|| "claude".into())
    }

    /// `claude-opus-5-5[1m]` reads as `OPUS 5.5`; the display name is the
    /// fallback for an id that does not follow the family-version shape.
    pub fn model_label(&self) -> String {
        if let Some(label) = self.model.id.as_deref().and_then(label_from_id) {
            return label;
        }
        self.model
            .display_name
            .as_deref()
            .unwrap_or("?")
            .to_uppercase()
    }
}

fn label_from_id(id: &str) -> Option<String> {
    let id = id.split('[').next()?;
    let id = id.strip_prefix("claude-").unwrap_or(id);
    let mut parts = id.split('-');
    let family = parts
        .next()
        .filter(|f| f.chars().all(|c| c.is_ascii_alphabetic()))?;
    // A trailing snapshot date (`20251001`) is not part of the version.
    let version: Vec<&str> = parts
        .filter(|p| !p.is_empty() && p.len() < 8 && p.chars().all(|c| c.is_ascii_digit()))
        .collect();
    if version.is_empty() {
        return None;
    }
    Some(format!("{} {}", family.to_uppercase(), version.join(".")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_id(id: &str) -> Input {
        Input {
            model: Model {
                id: Some(id.into()),
                display_name: Some("Opus".into()),
            },
            ..Default::default()
        }
    }

    #[test]
    fn model_label_reads_family_and_version_from_the_id() {
        assert_eq!(with_id("claude-opus-5-5[1m]").model_label(), "OPUS 5.5");
        assert_eq!(with_id("claude-sonnet-5").model_label(), "SONNET 5");
        assert_eq!(
            with_id("claude-haiku-4-5-20251001").model_label(),
            "HAIKU 4.5"
        );
    }

    #[test]
    fn model_label_falls_back_to_the_display_name() {
        assert_eq!(with_id("some-custom-model").model_label(), "OPUS");
    }

    #[test]
    fn unknown_and_missing_fields_parse() {
        let input =
            Input::parse(r#"{"brand_new_field": 1, "context_window": {"used_percentage": null}}"#)
                .unwrap();
        assert_eq!(input.context_window.used_percentage, None);
        assert!(input.rate_limits.is_none());
    }
}
