//! Facts from transcripts, sorted into the days they happened on.

use std::collections::{BTreeMap, HashMap, HashSet};

use jiff::tz::TimeZone;

use super::prices;
use super::scan::{self, Agent, At, Facts, Outcome};
use crate::history::{Compaction, Day, Miss, Recorded, Tokens, Work, at};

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

/// The days `facts` cover. `prior` has the issues of subagents from days
/// already kept, for one whose parent these facts leave out.
pub fn split(
    facts: Vec<Facts>,
    prior: &BTreeMap<String, String>,
    tz: &TimeZone,
) -> BTreeMap<String, Day> {
    let Links { known, requests } = link(&facts, prior);
    let mut days: BTreeMap<String, Rows> = BTreeMap::new();
    let mut seen = HashSet::new();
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
        for r in f.replies {
            // A resumed or forked session opens with a copy of the first.
            if !seen.insert(r.id) {
                continue;
            }
            let Some((day, hour)) = at(r.at.t, tz) else {
                continue;
            };
            let who = actor(agent.map(|(_, k)| k), r.skill.as_deref());
            let rows = days.entry(day.clone()).or_default();
            let own = std::iter::once((r.model, r.tokens, false));
            let advice = r.advice.into_iter().map(|(m, t)| (m, t, true));
            for (model, tokens, advice) in own.chain(advice) {
                let usd = prices::cost(&model, &tokens);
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
            if !seen.insert(m.id) {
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
                who: actor(agent.map(|(_, k)| k), m.skill.as_deref()),
                issue: issue_at(&m.at),
                project: m.at.project,
                session: m.at.session,
            };
            *days.entry(day).or_default().misses.entry(key).or_default() += 1;
        }
        for c in f.compactions {
            let Some((day, _)) = at(c.at.t, tz) else {
                continue;
            };
            if seen.insert(c.id) {
                days.entry(day)
                    .or_default()
                    .rest
                    .compactions
                    .push(Compaction {
                        issue: issue_at(&c.at),
                        project: c.at.project,
                        tokens: c.tokens,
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
    });
    Day {
        day,
        work: work.collect(),
        misses: misses.collect(),
        ..rows.rest
    }
}

/// Who did a thing, named the same in every list of the report.
fn actor(agent: Option<&Known>, skill: Option<&str>) -> String {
    match (agent, skill) {
        (Some(k), _) => format!("agent/{}", k.kind),
        (None, Some(skill)) => format!("main/{skill}"),
        (None, None) => "main".into(),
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
        // The description before the prompt, which may name others in passing.
        for text in [&a.description, &a.prompt] {
            if let ([issue], [request]) = (&refs(text, '#')[..], &refs(text, '!')[..]) {
                let request = format!("{project} {request}");
                requests.insert(a.id.clone(), (request, issue.clone()));
                break;
            }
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
}
