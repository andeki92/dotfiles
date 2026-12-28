//! Which skills are in the context window, read from the session transcript.
//!
//! Claude Code does not hand a status line the per-source breakdown `/context`
//! shows, but the transcript records every skill load: a meta user message
//! whose text opens with `Base directory for this skill: <dir>` and carries
//! the whole SKILL.md body. A `compact_boundary` system entry marks a
//! compaction, after which those loads are summarised away.
//!
//! Token counts are estimates (characters / 4); the tokenizer is not
//! available here.

use std::io::Read;

use memchr::{memchr_iter, memmem};
use serde::{Deserialize, Serialize};

const SKILL_PREFIX: &str = "Base directory for this skill: ";
const CHARS_PER_TOKEN: usize = 4;

/// One skill's share of the context window: how many times it was loaded
/// since the last compaction and the estimated tokens those loads cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUse {
    pub name: String,
    pub loads: u32,
    pub tokens: u64,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    kind: Option<String>,
    subtype: Option<String>,
    #[serde(rename = "isMeta")]
    is_meta: Option<bool>,
    #[serde(rename = "isSidechain")]
    is_sidechain: Option<bool>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<serde_json::Value>,
}

/// The skills in context, built up one transcript line at a time, so a
/// later run can resume where an earlier one stopped.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Scan {
    pub skills: Vec<SkillUse>,
}

impl Scan {
    pub fn feed(&mut self, line: &[u8]) {
        // Only a sliver of lines can matter; skip parsing the rest, since
        // transcripts of long sessions run to tens of megabytes.
        let boundary = memmem::find(line, b"\"compact_boundary\"").is_some();
        if !boundary && memmem::find(line, SKILL_PREFIX.as_bytes()).is_none() {
            return;
        }
        let Ok(entry) = serde_json::from_slice::<Entry>(line) else {
            return;
        };
        if entry.is_sidechain == Some(true) {
            return;
        }
        if boundary
            && entry.kind.as_deref() == Some("system")
            && entry.subtype.as_deref() == Some("compact_boundary")
        {
            self.skills.clear();
            return;
        }
        if entry.kind.as_deref() != Some("user") || entry.is_meta != Some(true) {
            return;
        }
        let Some((name, tokens)) = entry.message.and_then(|m| skill_load(m.content?)) else {
            return;
        };
        match self.skills.iter_mut().find(|s| s.name == name) {
            Some(s) => {
                s.loads += 1;
                s.tokens += tokens;
            }
            None => self.skills.push(SkillUse {
                name,
                loads: 1,
                tokens,
            }),
        }
    }

    /// Feeds every complete line in `bytes` and returns how many bytes that
    /// took. A trailing partial line is one Claude Code is still writing; it
    /// waits for the next read.
    pub fn feed_lines(&mut self, bytes: &[u8]) -> usize {
        let mut used = 0;
        for end in memchr_iter(b'\n', bytes) {
            self.feed(&bytes[used..end]);
            used = end + 1;
        }
        used
    }
}

/// Skills loaded since the last compaction, in order of first load.
pub fn skills_in_context(mut transcript: impl Read) -> Vec<SkillUse> {
    let mut bytes = Vec::new();
    let _ = transcript.read_to_end(&mut bytes);
    let mut scan = Scan::default();
    let used = scan.feed_lines(&bytes);
    scan.feed(&bytes[used..]);
    scan.skills
}

fn skill_load(content: serde_json::Value) -> Option<(String, u64)> {
    let texts: Vec<String> = match content {
        serde_json::Value::String(s) => vec![s],
        serde_json::Value::Array(blocks) => blocks
            .into_iter()
            .filter_map(|b| b.get("text")?.as_str().map(str::to_owned))
            .collect(),
        _ => return None,
    };
    let text = texts.iter().find(|t| t.starts_with(SKILL_PREFIX))?;
    let dir = text[SKILL_PREFIX.len()..].lines().next()?.trim();
    let name = dir.rsplit('/').find(|s| !s.is_empty())?.to_owned();
    let chars: usize = texts.iter().map(|t| t.chars().count()).sum();
    Some((name, (chars / CHARS_PER_TOKEN) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill_line(name: &str, body_chars: usize) -> String {
        let text = format!(
            "{SKILL_PREFIX}/cache/akle-skills/0.9.1/skills/engineering/{name}\n\n{}",
            "x".repeat(body_chars)
        );
        serde_json::json!({
            "type": "user",
            "isMeta": true,
            "isSidechain": false,
            "message": {"role": "user", "content": [{"type": "text", "text": text}]}
        })
        .to_string()
    }

    const BOUNDARY: &str = r#"{"type":"system","subtype":"compact_boundary","isSidechain":false}"#;

    fn scan(lines: &[String]) -> Vec<SkillUse> {
        skills_in_context(lines.join("\n").as_bytes())
    }

    #[test]
    fn names_each_skill_and_estimates_its_tokens() {
        let skills = scan(&[skill_line("grill", 4000), skill_line("spec-write", 8000)]);
        assert_eq!(skills.len(), 2);
        assert_eq!(skills[0].name, "grill");
        assert_eq!(skills[1].name, "spec-write");
        // The header line and the body both count.
        assert!(
            (1000..1030).contains(&skills[0].tokens),
            "{}",
            skills[0].tokens
        );
    }

    #[test]
    fn a_repeat_load_adds_to_the_first() {
        let skills = scan(&[
            skill_line("grill", 400),
            skill_line("idea", 400),
            skill_line("grill", 400),
        ]);
        assert_eq!(
            skills
                .iter()
                .map(|s| (&s.name[..], s.loads))
                .collect::<Vec<_>>(),
            [("grill", 2), ("idea", 1)]
        );
    }

    #[test]
    fn compaction_clears_what_came_before() {
        let skills = scan(&[
            skill_line("grill", 400),
            BOUNDARY.into(),
            skill_line("implement", 400),
        ]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "implement");
    }

    #[test]
    fn a_skill_prefix_quoted_elsewhere_is_not_a_load() {
        // The phrase inside an assistant message, or a non-meta user message,
        // is conversation about skills, not a skill in context.
        let quoted = serde_json::json!({
            "type": "assistant",
            "message": {"content": [{"type": "text", "text": format!("{SKILL_PREFIX}/x/grill")}]}
        })
        .to_string();
        let sidechain =
            skill_line("grill", 10).replace("\"isSidechain\":false", "\"isSidechain\":true");
        assert!(scan(&[quoted, sidechain, "not json at all".into()]).is_empty());
    }
}
