//! Facts from transcripts, sorted into the days they happened on.

use std::collections::{BTreeMap, HashMap, HashSet};

use jiff::tz::TimeZone;

use super::prices;
use super::scan::{self, Agent, At, Facts, Outcome};
use crate::history::{Compaction, Day, Miss, Recorded, Source, Tokens, Work, at};

/// A subagent's kind and the issue it was started for.
struct Known {
    kind: String,
    issue: Option<String>,
}

/// What tells one [`Work`] row from another in a day.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct WorkKey {
    session: String,
    agent: Option<String>,
    who: String,
    project: String,
    issue: Option<String>,
    model: String,
    advice: bool,
}

/// What tells one [`Miss`] row from another in a day.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct MissKey {
    outcome: Outcome,
    what: String,
    why: String,
    who: String,
    project: String,
    session: String,
    issue: Option<String>,
}

#[derive(Default)]
struct Rows {
    work: BTreeMap<WorkKey, Work>,
    misses: BTreeMap<MissKey, usize>,
    rest: Day,
}

/// What the days already kept know of transcripts the facts may leave out.
#[derive(Default)]
pub struct Prior {
    /// The issue each subagent was started for, for one whose parent is.
    pub issues: BTreeMap<String, String>,
    /// [`Day::copied`].
    pub copied: BTreeMap<String, String>,
}

/// Which run each reply, miss and compaction counts for: a resumed or forked
/// session opens with a copy of the first.
struct Seen<'a> {
    by: HashMap<String, String>,
    copied: &'a BTreeMap<String, String>,
    /// The runs there are transcripts of.
    here: HashSet<String>,
}

impl Seen<'_> {
    /// Whether `id` counts for `run`. A copy is noted in `day`.
    fn first(&mut self, id: String, run: &str, day: &mut Day) -> bool {
        let gone = |by: &&String| !self.here.contains(*by);
        let before = self.by.get(&id);
        let Some(by) = before.or_else(|| self.copied.get(&id).filter(gone)) else {
            self.by.insert(id, run.to_owned());
            return true;
        };
        if by != run {
            day.copied.insert(id, by.clone());
        }
        false
    }
}

/// The days `facts` cover.
pub fn split(facts: Vec<Facts>, prior: &Prior, tz: &TimeZone) -> BTreeMap<String, Day> {
    let Links { known, requests } = link(&facts, &prior.issues);
    let mut days: BTreeMap<String, Rows> = BTreeMap::new();
    let mut seen = Seen {
        by: HashMap::new(),
        copied: &prior.copied,
        here: facts.iter().flat_map(runs).collect(),
    };
    let mut recorded = Vec::new();
    // The last day each session worked, where its running total belongs.
    let mut ends: HashMap<String, String> = HashMap::new();

    for f in facts {
        let agent = f
            .agent
            .as_ref()
            .and_then(|a| Some((a.id.as_str(), known.get(&a.id)?)));
        let issue_at = |at: &At| {
            agent
                .and_then(|(_, k)| k.issue.clone())
                .or_else(|| at.issue.clone())
        };
        let mut end = None;
        let run = |at: &At| f.agent.as_ref().map_or(&at.session, |a| &a.id).clone();
        for r in f.replies {
            let Some((day, hour)) = at(r.at.t, tz) else {
                continue;
            };
            let rows = days.entry(day.clone()).or_default();
            if !seen.first(r.id, &run(&r.at), &mut rows.rest) {
                continue;
            }
            let who = actor(f.source, agent.map(|(_, k)| k), r.skill.as_deref());
            let own = std::iter::once((r.model, r.tokens, r.usd, false));
            let advice = r.advice.into_iter().map(|(m, t)| (m, t, None, true));
            for (model, tokens, usd, advice) in own.chain(advice) {
                let usd = usd.or_else(|| prices::cost(&model, &tokens));
                let key = WorkKey {
                    session: r.at.session.clone(),
                    agent: agent.map(|(id, _)| id.to_owned()),
                    who: who.clone(),
                    project: r.at.project.clone(),
                    issue: issue_at(&r.at),
                    model,
                    advice,
                };
                add(rows.work.entry(key).or_default(), usd, tokens, hour);
            }
            if let Some((id, Known { issue: Some(i), .. })) = agent {
                rows.rest.agents.insert(id.to_owned(), i.clone());
            }
            let last = ends.entry(r.at.session).or_default();
            if *last < day {
                last.clone_from(&day);
            }
            end = end.max(Some(day));
        }
        for m in f.misses {
            let Some((day, _)) = at(m.at.t, tz) else {
                continue;
            };
            let rows = days.entry(day).or_default();
            if !seen.first(m.id, &run(&m.at), &mut rows.rest) {
                continue;
            }
            let key = MissKey {
                outcome: m.outcome,
                what: m.what,
                // An answer is only counted.
                why: if m.outcome == Outcome::Answer {
                    String::new()
                } else {
                    m.why
                },
                who: actor(f.source, agent.map(|(_, k)| k), m.skill.as_deref()),
                issue: issue_at(&m.at),
                project: m.at.project,
                session: m.at.session,
            };
            *rows.misses.entry(key).or_default() += 1;
        }
        for c in f.compactions {
            let Some((day, _)) = at(c.at.t, tz) else {
                continue;
            };
            let rest = &mut days.entry(day).or_default().rest;
            if seen.first(c.id, &run(&c.at), rest) {
                rest.compactions.push(Compaction {
                    issue: issue_at(&c.at),
                    session: c.at.session,
                    project: c.at.project,
                    tokens: c.tokens,
                    source: Source::default(),
                });
            }
        }
        for (t, kind, reset) in f.limited {
            if let Some((day, _)) = at(t, tz) {
                days.entry(day)
                    .or_default()
                    .rest
                    .limited
                    .insert((kind, reset));
            }
        }
        if let Some(day) = &end {
            let rest = &mut days.entry(day.clone()).or_default().rest;
            rest.unread += f.unread;
            if let Some((id, _)) = agent {
                rest.requests.extend(requests.get(id).cloned());
            }
        }
        recorded.extend(f.recorded);
    }

    for (session, began, usd) in recorded {
        let (Some(day), Some((began, _))) = (ends.get(&session), at(began, tz)) else {
            continue;
        };
        let kept = &mut days.entry(day.clone()).or_default().rest.recorded;
        if kept.get(&session).is_none_or(|k| k.usd < usd) {
            kept.insert(session, Recorded { began, usd });
        }
    }
    days.into_iter()
        .map(|(day, rows)| (day.clone(), finish(day, rows)))
        .collect()
}

/// Whose transcript `f` was read from.
fn runs(f: &Facts) -> Vec<String> {
    match &f.agent {
        Some(agent) => vec![agent.id.clone()],
        None => f.replies.iter().map(|r| r.at.session.clone()).collect(),
    }
}

fn add(row: &mut Work, usd: Option<f64>, tokens: Tokens, hour: u8) {
    row.calls += 1;
    row.tokens += tokens;
    match usd {
        Some(usd) => {
            row.usd += usd;
            *row.hours.entry(hour).or_default() += usd;
        }
        None => row.unpriced += 1,
    }
}

fn finish(day: String, rows: Rows) -> Day {
    let work = rows.work.into_iter().map(|(k, row)| Work {
        session: k.session,
        agent: k.agent,
        who: k.who,
        project: k.project,
        issue: k.issue,
        model: k.model,
        advice: k.advice,
        ..row
    });
    let misses = rows.misses.into_iter().map(|(k, count)| Miss {
        outcome: k.outcome,
        what: k.what,
        why: k.why,
        who: k.who,
        project: k.project,
        session: k.session,
        issue: k.issue,
        count,
        source: Source::default(),
    });
    Day {
        day,
        work: work.collect(),
        misses: misses.collect(),
        ..rows.rest
    }
}

/// Who did a thing, named the same in every list of the report.
fn actor(source: Source, agent: Option<&Known>, skill: Option<&str>) -> String {
    match (source, agent, skill) {
        (Source::Claude, Some(k), _) => format!("agent/{}", k.kind),
        (Source::Claude, None, Some(skill)) => format!("main/{skill}"),
        (Source::Claude, None, None) => "main".into(),
        (Source::Pi, Some(k), _) => format!("pi/{}", k.kind),
        (Source::Pi, None, _) => "pi".into(),
    }
}

struct Links {
    /// By subagent.
    known: HashMap<String, Known>,
    /// The request a subagent's text ties to an issue, as `shop !45` and `#12`.
    requests: HashMap<String, (String, String)>,
}

/// Each subagent's kind and issue. A session that hands issues out sits on
/// the default branch and so do its subagents' replies, so what one was
/// started as says more than where it ran: its own worktree's branch, then
/// the issue its description names, then its merge request, whose issue may
/// be learnt from another ([`crate::history`] looks), then its prompt's.
fn link(facts: &[Facts], prior: &BTreeMap<String, String>) -> Links {
    let all: HashMap<&str, &Agent> = facts
        .iter()
        .filter_map(|f| f.agent.as_ref().map(|a| (a.id.as_str(), a)))
        .collect();
    let started_for = |a: &Agent| {
        a.worktree_branch
            .as_deref()
            .and_then(scan::issue_of)
            .or_else(|| refs(&a.description, '#').into_iter().next())
            .or_else(|| refs(&a.description, '!').into_iter().next())
            .or_else(|| {
                <[String; 1]>::try_from(refs(&a.prompt, '#'))
                    .ok()
                    .map(|[i]| i)
            })
    };
    let mut known = HashMap::new();
    let mut requests = HashMap::new();
    for f in facts {
        let Some(a) = &f.agent else { continue };
        let project = f.replies.first().map_or("", |r| r.at.project.as_str());
        let pair = match f.source {
            // The description before the prompt, which may name others in passing.
            Source::Claude => [&a.description, &a.prompt].into_iter().find_map(|text| {
                match (&refs(text, '#')[..], &refs(text, '!')[..]) {
                    ([issue], [request]) => Some((issue.clone(), request.clone())),
                    _ => None,
                }
            }),
            // A task also names the request its work starts from, which is
            // another issue's: `Build #12 on the reviewed !45`.
            Source::Pi => paired(&a.description),
        };
        if let Some((issue, request)) = pair {
            requests.insert(a.id.clone(), (format!("{project} {request}"), issue));
        }
        let mut issue = None;
        let mut at = Some(a.id.as_str());
        // Subagents nest a few deep; the bound only guards a loop.
        for _ in 0..8 {
            let Some(id) = at else { break };
            let up = all.get(id);
            issue = up
                .and_then(|up| started_for(up))
                .or_else(|| prior.get(id).cloned());
            if issue.is_some() {
                break;
            }
            at = up.and_then(|up| up.parent.as_deref());
        }
        let kind = a.kind.clone().unwrap_or_else(|| "unknown".into());
        known.insert(a.id.clone(), Known { kind, issue });
    }
    Links { known, requests }
}

/// An issue and the request for it, where they are named side by side:
/// `!45 #12`, `#12 MR !45` or `!45 for #12`.
fn paired(text: &str) -> Option<(String, String)> {
    const BETWEEN: [&str; 4] = ["mr", "draft", "issue", "for"];
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !BETWEEN.contains(&w.to_lowercase().as_str()))
        .collect();
    let one = |w: &str, sigil| <[String; 1]>::try_from(refs(w, sigil)).ok().map(|[r]| r);
    words.windows(2).find_map(|w| {
        let either = |a, b| Some((one(a, '#')?, one(b, '!')?));
        either(w[0], w[1]).or_else(|| either(w[1], w[0]))
    })
}

/// The distinct `#12` or `!12` in `text`, in order.
fn refs(text: &str, sigil: char) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        if c == sigil && !before.is_alphanumeric() && before != '&' {
            let rest = &text[i + 1..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let ends = !rest[digits..].starts_with(|c: char| c.is_alphanumeric());
            let name = format!("{sigil}{}", &rest[..digits]);
            if (1..=5).contains(&digits) && ends && !out.contains(&name) {
                out.push(name);
            }
        }
        before = c;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_and_requests_are_read_from_prose() {
        assert_eq!(
            refs("Review !45 for #12, then #12 again (#7).", '#'),
            ["#12", "#7"]
        );
        assert_eq!(refs("Review !45 for #12", '!'), ["!45"]);
        assert_eq!(refs("&#39; a#1 #12ab #123456", '#'), Vec::<String>::new());
    }

    #[test]
    fn a_request_is_for_the_issue_beside_it_and_no_other() {
        for t in [
            "Review !45 #12 at abc",
            "Independent review of #12 MR !45",
            "Fix round 1 for #12 draft !45",
            "Review !45 for #12",
            "Build #7 after !45 issue #12",
        ] {
            assert_eq!(paired(t), Some(("#12".into(), "!45".into())), "{t}");
        }
        for t in [
            "Build #12 on the reviewed !45",
            "Build issue #12 (not MR !12)",
            "Build #12 from clean tree at ready !45",
            "Continue !45 through review (#12 note 3)",
        ] {
            assert_eq!(paired(t), None, "{t}");
        }
    }
}
