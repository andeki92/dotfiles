//! The tasks of a project, and how each stands.

use std::collections::BTreeMap;
use std::time::SystemTime;

use jiff::{Span, Timestamp, Zoned};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Open,
    Done,
    Abandoned,
    Deferred,
    #[serde(other)]
    Unknown,
}

/// What a task waits for: `#5`, or a task of another repository as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocker {
    pub name: String,
    pub state: State,
    #[serde(default)]
    pub foreign: bool,
}

impl Blocker {
    /// Whether it still holds a task back, as `1st issue ready` reads it.
    pub fn stands(&self) -> bool {
        self.foreign || !matches!(self.state, State::Done | State::Abandoned)
    }

    /// Its number, when it is a task of this repository.
    pub fn number(&self) -> Option<u32> {
        (!self.foreign).then(|| self.name.strip_prefix('#')?.parse().ok())?
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub number: u32,
    pub title: String,
    pub state: State,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub parent: Option<u32>,
    /// Everything it waits for or waited for.
    pub needs: Vec<Blocker>,
    pub closed: Option<Timestamp>,
    pub url: String,
    /// Its epic couldn't be read, and is to be asked for again.
    #[serde(default)]
    pub unsure: bool,
}

/// How a task stands, in the order lists show them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mark {
    /// A session on this machine is at it.
    Working,
    /// It waits for an answer from its owner.
    Asking,
    /// Somebody has taken it.
    Claimed,
    /// Nothing holds it back and nobody has taken it.
    Ready,
    Waiting,
    Done,
    /// Closed without being done.
    Dropped,
}

/// The tasks somebody is at, and when they last were.
pub type Live = BTreeMap<u32, SystemTime>;

impl Task {
    pub fn mark(&self, live: &Live) -> Mark {
        match self.state {
            State::Done => return Mark::Done,
            State::Abandoned | State::Deferred => return Mark::Dropped,
            State::Open | State::Unknown => {}
        }
        if live.contains_key(&self.number) {
            Mark::Working
        } else if self.labels.iter().any(|l| l == "needs-answer") {
            Mark::Asking
        } else if !self.assignees.is_empty() {
            Mark::Claimed
        } else if self.needs.iter().any(Blocker::stands) {
            Mark::Waiting
        } else {
            Mark::Ready
        }
    }

    /// Whether it says itself that it is an epic. One that other tasks are
    /// part of is an epic too.
    pub fn says_epic(&self) -> bool {
        self.title.starts_with("Epic:")
            || self
                .labels
                .iter()
                .any(|l| l.rsplit(':').next() == Some("epic"))
    }

    /// Its title without what only says it is an epic.
    pub fn name(&self) -> &str {
        self.title
            .strip_prefix("Epic:")
            .map_or(&self.title, str::trim_start)
    }
}

/// From when on a finished task still counts as just finished: since midnight,
/// or for six hours, so the evening's work isn't gone right after it.
pub fn lately(now: &Zoned) -> Timestamp {
    let midnight = now.start_of_day().unwrap_or_else(|_| now.clone());
    let hours = now.checked_sub(Span::new().hours(6));
    midnight
        .timestamp()
        .min(hours.map_or(midnight.timestamp(), |t| t.timestamp()))
}

#[cfg(test)]
pub fn task(number: u32, parent: Option<u32>, needs: &[u32]) -> Task {
    Task {
        number,
        title: format!("Task {number}"),
        state: State::Open,
        labels: Vec::new(),
        assignees: Vec::new(),
        parent,
        needs: needs
            .iter()
            .map(|n| Blocker {
                name: format!("#{n}"),
                state: State::Open,
                foreign: false,
            })
            .collect(),
        closed: None,
        url: format!("https://example.com/issues/{number}"),
        unsure: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_is_ready_only_when_nothing_holds_it_and_nobody_has_it() {
        let none = Live::new();
        let free = task(1, None, &[]);
        assert_eq!(free.mark(&none), Mark::Ready);
        let mut held = task(2, None, &[1]);
        assert_eq!(held.mark(&none), Mark::Waiting);
        held.needs[0].state = State::Deferred;
        assert_eq!(held.mark(&none), Mark::Waiting, "put off, not done");
        held.needs[0].state = State::Abandoned;
        assert_eq!(held.mark(&none), Mark::Ready);
        held.needs[0].foreign = true;
        assert_eq!(held.mark(&none), Mark::Waiting, "never known");
        let mut asks = free.clone();
        asks.labels = vec!["needs-answer".into()];
        assert_eq!(asks.mark(&none), Mark::Asking);
        let mut taken = free.clone();
        taken.assignees = vec!["someone".into()];
        assert_eq!(taken.mark(&none), Mark::Claimed);
        let live = Live::from([(1, SystemTime::now())]);
        assert_eq!(taken.mark(&live), Mark::Working);
        taken.state = State::Done;
        assert_eq!(taken.mark(&live), Mark::Done, "closed under the session");
    }

    #[test]
    fn an_epic_is_known_by_its_label_or_title() {
        let mut t = task(1, None, &[]);
        assert!(!t.says_epic());
        for l in ["epic", "type:epic", "type::epic"] {
            t.labels = vec![l.into()];
            assert!(t.says_epic(), "{l}");
        }
        t.labels.clear();
        t.title = "Epic: Plant a tree".into();
        assert!(t.says_epic());
        assert_eq!(t.name(), "Plant a tree");
    }

    #[test]
    fn lately_is_today_and_at_least_six_hours() {
        let at = |s: &str| lately(&s.parse::<Zoned>().unwrap()).to_string();
        assert_eq!(at("2026-12-30T15:00[UTC]"), "2026-12-30T00:00:00Z");
        assert_eq!(at("2026-12-30T01:00[UTC]"), "2026-12-29T19:00:00Z");
    }
}
