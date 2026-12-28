//! The active ship or build run, as the akle-skills plugin publishes it.
//!
//! The plugin writes `run-<session_id>.json` into the same per-user temporary
//! directory the scan cache uses, whenever the run may have moved: its stage,
//! its risk, and whose move it is. The status line only reads it, so the
//! spec is parsed in one place, the plugin's, and a run costs one small read.
//! A missing, unreadable or unknown file draws the panel as if no run were
//! active.
//!
//! ```json
//! {"version": 1, "run": {"issue": 127, "kind": "ship", "stage": "implement",
//!  "risk": "risky", "move": "gate"}}
//! ```

use std::path::{Path, PathBuf};

use serde::Deserialize;

const VERSION: u64 = 1;
/// The longest label a stage off the pipeline gets: a Status written as
/// prose shows its first clause and no more.
const PROSE_STAGE: usize = 16;

/// Whose move it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// A turn or a background agent is at work.
    Working,
    /// Nothing is in flight: the partner's call at a gate.
    Gate,
    /// A stopped build waits on its ticket.
    Ticket,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub issue: Option<u64>,
    pub kind: String,
    pub stage: Option<String>,
    pub risk: Option<String>,
    /// `None` for a move this build does not know; the run still draws.
    pub moves: Option<Move>,
}

#[derive(Deserialize)]
struct Doc {
    version: u64,
    run: Option<RawRun>,
}

#[derive(Deserialize)]
struct RawRun {
    issue: Option<u64>,
    kind: String,
    stage: Option<String>,
    risk: Option<String>,
    #[serde(rename = "move")]
    moves: Option<String>,
}

/// Where the plugin writes the run for a session, or `None` for an id that
/// could name a path outside `dir`.
pub fn path(dir: &Path, session_id: &str) -> Option<PathBuf> {
    let safe = !session_id.is_empty()
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    safe.then(|| dir.join(format!("run-{session_id}.json")))
}

/// The session's active run, or `None` when there is none or it cannot be
/// read.
pub fn read(dir: &Path, session_id: &str) -> Option<Run> {
    let text = std::fs::read_to_string(path(dir, session_id)?).ok()?;
    parse(&text)
}

pub fn parse(text: &str) -> Option<Run> {
    let doc: Doc = serde_json::from_str(text).ok()?;
    if doc.version != VERSION {
        return None;
    }
    let raw = doc.run?;
    let moves = match raw.moves.as_deref() {
        Some("working") => Some(Move::Working),
        Some("gate") => Some(Move::Gate),
        Some("ticket") => Some(Move::Ticket),
        _ => None,
    };
    Some(Run {
        issue: raw.issue,
        kind: raw.kind,
        stage: raw.stage,
        risk: raw.risk,
        moves,
    })
}

impl Run {
    /// `SHIP #127`, or `SHIP` for a run with no issue.
    pub fn label(&self) -> String {
        let kind = self.kind.to_uppercase();
        match self.issue {
            Some(n) => format!("{kind} #{n}"),
            None => kind,
        }
    }

    /// The stage as the run row names it: the chain's own stages by a short
    /// name, anything else as the first clause of a prose Status.
    pub fn stage_label(&self) -> Option<String> {
        let stage = self.stage.as_deref()?;
        let label = match stage {
            "spec-critique" => "CRITIQUE".to_owned(),
            "implement" => "IMPLEMENT".to_owned(),
            "spec-review" => "REVIEW".to_owned(),
            "build" => "BUILD".to_owned(),
            prose => {
                let clause = prose
                    .split([',', ';', ':', '(', '—'])
                    .next()
                    .unwrap_or_default();
                clause
                    .trim()
                    .to_uppercase()
                    .chars()
                    .take(PROSE_STAGE)
                    .collect()
            }
        };
        (!label.is_empty()).then_some(label)
    }

    pub fn is_risky(&self) -> bool {
        self.risk.as_deref() == Some("risky")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(stage: &str) -> Run {
        Run {
            issue: Some(127),
            kind: "ship".into(),
            stage: Some(stage.into()),
            risk: None,
            moves: Some(Move::Gate),
        }
    }

    #[test]
    fn parses_the_plugin_document_and_ignores_unknown_fields() {
        let found = parse(
            r#"{"version":1,"extra":true,"run":{"issue":127,"kind":"ship","stage":"implement",
                "risk":"risky","move":"gate","dir":"2026-10-13-a-run"}}"#,
        );
        assert_eq!(
            found,
            Some(Run {
                issue: Some(127),
                kind: "ship".into(),
                stage: Some("implement".into()),
                risk: Some("risky".into()),
                moves: Some(Move::Gate),
            })
        );
    }

    #[test]
    fn no_run_another_version_or_a_bad_document_reads_as_none() {
        assert_eq!(parse(r#"{"version":1,"run":null}"#), None);
        assert_eq!(
            parse(
                r#"{"version":2,"run":{"issue":1,"kind":"ship","stage":null,"risk":null,"move":"gate"}}"#
            ),
            None
        );
        assert_eq!(parse(r#"{"run":{"kind":"ship"}}"#), None);
        assert_eq!(
            parse(r#"{"version":1,"run":{"issue":"127","kind":"ship"}}"#),
            None
        );
        assert_eq!(parse("Traceback (most recent call last):"), None);
    }

    #[test]
    fn an_unknown_move_still_draws_the_run() {
        let found = parse(r#"{"version":1,"run":{"issue":null,"kind":"build","move":"later"}}"#);
        assert_eq!(found.map(|r| r.moves), Some(None));
    }

    #[test]
    fn stages_read_as_the_run_row_names_them() {
        assert_eq!(
            run("spec-critique").stage_label().as_deref(),
            Some("CRITIQUE")
        );
        assert_eq!(run("implement").stage_label().as_deref(), Some("IMPLEMENT"));
        assert_eq!(run("spec-review").stage_label().as_deref(), Some("REVIEW"));
        assert_eq!(run("build").stage_label().as_deref(), Some("BUILD"));
        assert_eq!(
            run("built, awaiting review (critique skipped at the partner's call)")
                .stage_label()
                .as_deref(),
            Some("BUILT")
        );
        assert_eq!(
            run("a status far longer than any stage name")
                .stage_label()
                .as_deref(),
            Some("A STATUS FAR LON")
        );
        assert_eq!(run(" (no clause)").stage_label(), None);
    }

    #[test]
    fn the_label_carries_the_issue_when_there_is_one() {
        assert_eq!(run("implement").label(), "SHIP #127");
        let bare = Run {
            issue: None,
            ..run("implement")
        };
        assert_eq!(bare.label(), "SHIP");
    }

    #[test]
    fn a_session_id_that_could_leave_the_directory_names_no_path() {
        let dir = Path::new("/tmp/claude-statusline");
        assert_eq!(
            path(dir, "8ae5da67-7e31"),
            Some(dir.join("run-8ae5da67-7e31.json"))
        );
        assert_eq!(path(dir, "../etc/x"), None);
        assert_eq!(path(dir, ""), None);
    }
}
