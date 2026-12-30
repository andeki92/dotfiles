//! The whole project on one page: a graph for each epic, epics that wait for
//! each other side by side, and below it the tasks that wait for nothing and
//! that nothing waits for.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use jiff::Timestamp;

use crate::graph::{self, Node, Wire};
use crate::tasks::{Live, Mark, State, Task};
use crate::text;

/// What the page shows.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    /// Tasks closed since then.
    pub since: Timestamp,
    /// Finished ones from before that too.
    pub finished: bool,
    /// Only this epic's; 0 is for those of none.
    pub only: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Epic,
    Task,
    /// Another epic's, drawn because something here waits for it.
    Guest,
}

/// Something to choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub number: u32,
    pub kind: Kind,
    pub mark: Mark,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    /// The title, from [`graph::HANG`] columns in.
    pub lines: Vec<String>,
}

/// Words between the tasks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub x: usize,
    pub y: usize,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Page {
    pub w: usize,
    pub h: usize,
    pub places: Vec<Place>,
    pub notes: Vec<Note>,
    pub wires: BTreeMap<(usize, usize), Wire>,
    /// How many of the project's tasks stand how.
    pub count: BTreeMap<Mark, usize>,
}

/// An epic's tasks. 0 is for those of none.
struct Group<'a> {
    epic: u32,
    own: Vec<&'a Task>,
}

pub fn build(tasks: &[Task], live: &Live, shown: Shown, room: usize) -> Page {
    let by: HashMap<u32, &Task> = tasks.iter().map(|t| (t.number, t)).collect();
    let epics: BTreeSet<u32> = tasks
        .iter()
        .filter(|t| t.says_epic())
        .map(|t| t.number)
        .chain(tasks.iter().filter_map(|t| t.parent))
        .collect();
    let lately = |t: &Task| t.closed.is_some_and(|c| c >= shown.since);
    let seen = |t: &Task| match t.state {
        State::Open | State::Unknown => true,
        // One of unknown epic would seem to have none.
        State::Done => shown.finished && !t.unsure || lately(t),
        State::Abandoned => lately(t),
        State::Deferred => false,
    };
    let mut page = Page::default();
    let mut groups: BTreeMap<u32, Vec<&Task>> = BTreeMap::new();
    for t in tasks {
        if epics.contains(&t.number) || !seen(t) {
            continue;
        }
        *page.count.entry(t.mark(live)).or_default() += 1;
        groups.entry(t.parent.unwrap_or(0)).or_default().push(t);
    }
    // With finished tasks shown, epics of nothing else would fill the page.
    let busy = |all: &[&Task]| all.iter().any(|t| t.state == State::Open || lately(t));
    groups.retain(|epic, all| {
        all.sort_by_key(|t| t.number);
        shown.only.map_or_else(|| busy(all), |only| only == *epic)
    });
    let groups: Vec<Group> = groups
        .into_iter()
        .map(|(epic, own)| Group { epic, own })
        .collect();

    let build = Build { by, live, room };
    let mut clusters = build.clusters(&groups);
    clusters.sort_by_cached_key(|c| build.rank(&groups, c));
    for cluster in clusters {
        let all: Vec<&Group> = cluster.iter().map(|g| &groups[*g]).collect();
        build.put(&mut page, &all);
    }
    let empty: Vec<&Task> = tasks
        .iter()
        .filter(|t| epics.contains(&t.number) && t.state == State::Open)
        .filter(|t| shown.only.is_none() && !groups.iter().any(|g| g.epic == t.number))
        .collect();
    if !empty.is_empty() {
        build.list(&mut page, "EPICS WITH NO OPEN TASKS", &empty, Kind::Epic);
    }
    page.h = page.h.saturating_sub(1);
    page
}

/// A graph, whose tasks are another epic's, and each group's tasks that
/// aren't in it.
struct Graph<'a> {
    drawing: graph::Drawing,
    guests: BTreeSet<u32>,
    alone: Vec<Vec<&'a Task>>,
}

struct Build<'a> {
    by: HashMap<u32, &'a Task>,
    live: &'a Live,
    room: usize,
}

impl<'a> Build<'a> {
    /// What comes first: what is being worked on, then what could be. Those of
    /// no epic come last.
    fn rank(&self, groups: &[Group], cluster: &[usize]) -> (bool, Mark, std::cmp::Reverse<u32>) {
        let all = || cluster.iter().map(|g| &groups[*g]);
        let marks = all().flat_map(|g| g.own.iter().map(|t| t.mark(self.live)));
        let newest = all().map(|g| g.epic).max().unwrap_or(0);
        // Asked, taken and ready are all things to do now.
        let first = match marks.min().unwrap_or(Mark::Dropped) {
            Mark::Asking | Mark::Claimed => Mark::Ready,
            m => m,
        };
        (newest == 0, first, std::cmp::Reverse(newest))
    }

    /// The groups in sets, each to be drawn side by side: those with tasks that
    /// wait for each other's, as far as there is room to read them.
    fn clusters(&self, groups: &[Group<'a>]) -> Vec<Vec<usize>> {
        let home: HashMap<u32, usize> = groups
            .iter()
            .enumerate()
            .flat_map(|(g, group)| group.own.iter().map(move |t| (t.number, g)))
            .collect();
        let mut links: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for (g, group) in groups.iter().enumerate() {
            for need in group.own.iter().flat_map(|t| &t.needs) {
                let other = need.number().and_then(|n| home.get(&n));
                // Those of no epic can be hundreds, and come last.
                let apart = |o: usize| o != g && groups[o].epic > 0 && group.epic > 0;
                if let Some(o) = other.filter(|o| apart(**o)) {
                    *links.entry((g.min(*o), g.max(*o))).or_default() += 1;
                }
            }
        }
        // Those with the most between them first.
        let mut links: Vec<_> = links.into_iter().collect();
        links.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let mut sets: Vec<Vec<usize>> = (0..groups.len()).map(|g| vec![g]).collect();
        for ((a, b), _) in links {
            let of = |g| sets.iter().position(|s| s.contains(&g));
            let (Some(a), Some(b)) = (of(a), of(b)) else {
                continue;
            };
            if a == b {
                continue;
            }
            let mut both = [sets[a].as_slice(), &sets[b]].concat();
            both.sort_unstable();
            let all: Vec<&Group> = both.iter().map(|g| &groups[*g]).collect();
            let drawing = self.graph(&all).drawing;
            let fits = drawing.nodes.iter().all(|n| n.w >= READABLE);
            if fits && drawing.w <= self.room {
                sets[a] = both;
                sets.remove(b);
            }
        }
        sets
    }

    fn graph(&self, groups: &[&Group<'a>]) -> Graph<'a> {
        let mut nodes = Vec::new();
        let mut at = HashMap::new();
        for (column, g) in groups.iter().enumerate() {
            for t in &g.own {
                at.insert(t.number, nodes.len());
                nodes.push((*t, column));
            }
        }
        let own = nodes.len();
        let mut guests = BTreeSet::new();
        let mut edges = Vec::new();
        for b in 0..own {
            let (task, column) = nodes[b];
            for need in &task.needs {
                let Some(other) = need.number().and_then(|n| self.by.get(&n)) else {
                    continue;
                };
                let a = match at.get(&other.number) {
                    Some(a) => *a,
                    // Done with elsewhere: it says nothing about what's next.
                    None if !need.stands() => continue,
                    None => {
                        guests.insert(other.number);
                        at.insert(other.number, nodes.len());
                        nodes.push((*other, column));
                        nodes.len() - 1
                    }
                };
                edges.push((a, b));
            }
        }
        let joined: BTreeSet<usize> = edges.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let alone = groups.iter().map(|g| {
            let alone = g.own.iter().filter(|t| !joined.contains(&at[&t.number]));
            alone.copied().collect()
        });
        let alone = alone.collect();
        // Only what is joined is drawn.
        let index: HashMap<usize, usize> = joined.iter().zip(0..).map(|(n, i)| (*n, i)).collect();
        let shown: Vec<Node> = joined
            .iter()
            .map(|n| Node {
                number: nodes[*n].0.number,
                title: nodes[*n].0.title.clone(),
                column: nodes[*n].1,
            })
            .collect();
        let edges: Vec<_> = edges.iter().map(|(a, b)| (index[a], index[b])).collect();
        Graph {
            drawing: graph::lay(&shown, &edges, self.room),
            guests,
            alone,
        }
    }

    fn put(&self, page: &mut Page, groups: &[&Group<'a>]) {
        let graph = self.graph(groups);
        // An epic with nothing in the graph may have no column in it.
        let mut columns = graph.drawing.columns.clone();
        while columns.len() < groups.len() {
            let left = columns.last().map_or(0, |(x, w)| x + w + 3);
            columns.push((left, 28));
        }
        for (g, (x, w)) in groups.iter().zip(&columns) {
            self.head(page, g, *x, if groups.len() == 1 { self.room } else { *w });
        }
        page.h += 3;
        let top = page.h;
        for n in graph.drawing.nodes {
            page.places.push(Place {
                number: n.number,
                kind: if graph.guests.contains(&n.number) {
                    Kind::Guest
                } else {
                    Kind::Task
                },
                mark: self.by[&n.number].mark(self.live),
                x: n.x,
                y: top + n.y,
                w: n.w,
                lines: n.lines,
            });
        }
        for ((y, x), wire) in graph.drawing.wires {
            page.wires.insert((top + y, x), wire);
        }
        page.w = page.w.max(graph.drawing.w);
        let drawn = graph.drawing.h > 0;
        if drawn {
            page.h += graph.drawing.h + 1;
        }
        for (g, alone) in groups.iter().zip(&graph.alone) {
            if alone.is_empty() {
                continue;
            }
            let title = match (groups.len(), drawn, g.epic) {
                (1, false, _) => String::new(),
                (1, true, _) => "ON THEIR OWN".into(),
                (_, _, n) => format!("ON THEIR OWN IN #{n}"),
            };
            self.list(page, &title, alone, Kind::Task);
        }
        page.h += 1;
    }

    fn head(&self, page: &mut Page, g: &Group, x: usize, w: usize) {
        let mut count: BTreeMap<Mark, usize> = BTreeMap::new();
        for t in &g.own {
            *count.entry(t.mark(self.live)).or_default() += 1;
        }
        let says = count.iter().map(|(m, n)| format!("{n} {}", word(*m)));
        let says = says.collect::<Vec<_>>().join(" · ");
        let y = page.h;
        if let Some(epic) = self.by.get(&g.epic) {
            page.places.push(Place {
                number: epic.number,
                kind: Kind::Epic,
                mark: epic.mark(self.live),
                x,
                y,
                w,
                lines: vec![text::cut(epic.name(), w.saturating_sub(EPIC))],
            });
        } else {
            let text = match g.epic {
                0 => "NO EPIC".to_owned(),
                n => format!("EPIC #{n}"),
            };
            page.notes.push(Note { x, y, text });
        }
        let text = text::cut(&says, w);
        page.notes.push(Note { x, y: y + 1, text });
        page.w = page.w.max(x + w);
    }

    /// One line for each of `all`, what is most pressing first.
    fn list(&self, page: &mut Page, title: &str, all: &[&Task], kind: Kind) {
        if !title.is_empty() {
            page.notes.push(Note {
                x: 0,
                y: page.h,
                text: title.to_owned(),
            });
            page.h += 1;
        }
        let w = self.room.min(110);
        let mut all: Vec<_> = all.iter().map(|t| (t.mark(self.live), *t)).collect();
        all.sort_by_key(|(mark, t)| (*mark, t.number));
        for (mark, t) in all {
            page.places.push(Place {
                number: t.number,
                kind,
                mark,
                x: 0,
                y: page.h,
                w,
                lines: vec![text::cut(t.name(), w.saturating_sub(EPIC + 1))],
            });
            page.h += 1;
        }
        page.w = page.w.max(w);
        page.h += 1;
    }
}

/// How wide a task must be for epics to stand side by side.
const READABLE: usize = 35;

/// From an epic's place to its title: `EPIC #1234  `.
pub const EPIC: usize = 12;

pub fn word(mark: Mark) -> &'static str {
    match mark {
        Mark::Working => "being worked on",
        Mark::Asking => "waiting for an answer",
        Mark::Claimed => "taken",
        Mark::Ready => "ready",
        Mark::Waiting => "waiting",
        Mark::Done => "done",
        Mark::Dropped => "dropped",
    }
}

pub fn sign(mark: Mark) -> char {
    match mark {
        Mark::Working => '◆',
        Mark::Asking => '?',
        Mark::Claimed => '◐',
        Mark::Ready => '●',
        Mark::Waiting => '○',
        Mark::Done => '✓',
        Mark::Dropped => '–',
    }
}

#[cfg(test)]
impl Page {
    /// The page as plain text.
    pub fn text(&self) -> String {
        let notes = self.notes.iter().map(|n| n.x + n.text.chars().count());
        let w = self.w.max(notes.max().unwrap_or(0));
        let mut rows = vec![vec![' '; w + 1]; self.h + 1];
        let mut put = |x: usize, y: usize, s: &str| {
            for (i, c) in s.chars().enumerate().filter(|c| c.1 != ' ') {
                assert_eq!(rows[y][x + i], ' ', "drawn over at {x}, {y}: {s}");
                rows[y][x + i] = c;
            }
        };
        for ((y, x), (c, _)) in &self.wires {
            put(*x, *y, &c.to_string());
        }
        for n in &self.notes {
            put(n.x, n.y, &n.text);
        }
        for p in &self.places {
            let (head, hang) = match p.kind {
                Kind::Epic => (format!("EPIC #{}", p.number), EPIC),
                _ => (format!("{} #{}", sign(p.mark), p.number), graph::HANG),
            };
            put(p.x, p.y, &head);
            for (i, line) in p.lines.iter().enumerate() {
                put(p.x + hang, p.y + i, line);
            }
        }
        let line = |r: Vec<char>| r.into_iter().collect::<String>().trim_end().to_owned();
        let all: Vec<String> = rows.into_iter().map(line).collect();
        all.join("\n").trim_end().to_owned() + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::task;

    fn all() -> Shown {
        Shown {
            since: Timestamp::UNIX_EPOCH,
            finished: false,
            only: None,
        }
    }

    fn epic(number: u32, title: &str) -> Task {
        Task {
            title: format!("Epic: {title}"),
            ..task(number, None, &[])
        }
    }

    fn done(mut t: Task, closed: &str) -> Task {
        t.state = State::Done;
        t.closed = Some(closed.parse().unwrap());
        t
    }

    fn numbers(page: &Page) -> Vec<u32> {
        page.places.iter().map(|p| p.number).collect()
    }

    #[test]
    fn an_epic_has_its_graph_and_below_it_the_tasks_on_their_own() {
        let tasks = [
            epic(1, "Plant an orchard"),
            task(2, Some(1), &[]),
            task(3, Some(1), &[2]),
            task(4, Some(1), &[]),
            task(5, None, &[]),
        ];
        let live = Live::from([(2, std::time::SystemTime::now())]);
        assert_eq!(
            build(&tasks, &live, all(), 80).text(),
            "\
EPIC #1     Plant an orchard
1 being worked on · 1 ready · 1 waiting

◆ #2     Task 2
  │
  ▼
○ #3     Task 3

ON THEIR OWN
● #4     Task 4


NO EPIC
1 ready

● #5     Task 5
"
        );
    }

    #[test]
    fn epics_that_wait_for_each_other_stand_side_by_side_where_there_is_room() {
        let tasks = [
            epic(1, "Orchard"),
            epic(2, "Wall"),
            task(3, Some(1), &[]),
            task(4, Some(2), &[3]),
        ];
        let wide = build(&tasks, &Live::new(), all(), 100).text();
        assert!(wide.lines().next().unwrap().contains("EPIC #2"), "{wide}");
        assert_eq!(wide.matches("#3").count(), 1);
        let narrow = build(&tasks, &Live::new(), all(), 50);
        assert!(narrow.w <= 50);
        let guests = narrow.places.iter().filter(|p| p.kind == Kind::Guest);
        let guests: Vec<u32> = guests.map(|p| p.number).collect();
        assert_eq!(guests, [3], "beside what waits for it");
    }

    #[test]
    fn epics_are_joined_only_as_far_as_they_can_be_read() {
        let mut tasks = Vec::new();
        for n in 1..=5 {
            tasks.push(epic(n, "Part"));
            tasks.push(task(n + 10, Some(n), if n > 1 { &[11] } else { &[] }));
        }
        let page = build(&tasks, &Live::new(), all(), 120);
        assert!(page.w <= 120);
        let heads = page.places.iter().filter(|p| p.kind == Kind::Epic);
        let top = heads.filter(|p| p.y == page.places[0].y).count();
        assert_eq!(top, 3, "{}", page.text());
        let own = page.places.iter().filter(|p| p.kind != Kind::Epic);
        assert!(own.into_iter().all(|p| p.w >= READABLE));
    }

    #[test]
    fn what_was_closed_lately_stays_and_what_was_before_goes() {
        let mut tasks = [
            epic(1, "Orchard"),
            done(task(2, Some(1), &[]), "2026-12-29T10:00:00Z"),
            done(task(3, Some(1), &[2]), "2026-12-30T10:00:00Z"),
            task(4, Some(1), &[3]),
            epic(5, "Long finished"),
            done(task(6, Some(5), &[]), "2026-12-01T10:00:00Z"),
        ];
        for b in tasks.iter_mut().flat_map(|t| &mut t.needs) {
            b.state = State::Done;
        }
        let mut shown = Shown {
            since: "2026-12-30T00:00:00Z".parse().unwrap(),
            ..all()
        };
        let now = |shown| numbers(&build(&tasks, &Live::new(), shown, 80));
        assert_eq!(now(shown), [1, 3, 4, 5], "5 is open with nothing to do");
        shown.finished = true;
        assert_eq!(now(shown), [1, 2, 3, 4, 5]);
        shown.only = Some(5);
        assert_eq!(now(shown), [5, 6]);
        tasks[5].unsure = true;
        assert!(build(&tasks, &Live::new(), shown, 80).places.is_empty());
    }

    #[test]
    fn a_blocker_that_was_put_off_is_drawn_and_a_finished_one_is_not() {
        let mut tasks = [task(2, None, &[]), task(3, None, &[2])];
        for (state, count) in [(State::Deferred, 2), (State::Done, 1)] {
            tasks[0].state = state;
            tasks[1].needs[0].state = state;
            let page = build(&tasks, &Live::new(), all(), 80);
            assert_eq!(page.places.len(), count, "{}", page.text());
        }
    }

    #[test]
    fn what_is_being_worked_on_comes_first_and_no_epic_last() {
        let tasks = [
            task(1, None, &[]),
            epic(2, "A"),
            task(3, Some(2), &[]),
            epic(4, "B"),
            task(5, Some(4), &[]),
        ];
        let order = |live: &Live| numbers(&build(&tasks, live, all(), 80));
        assert_eq!(order(&Live::new()), [4, 5, 2, 3, 1]);
        let live = Live::from([(3, std::time::SystemTime::now())]);
        assert_eq!(order(&live), [2, 3, 4, 5, 1]);
    }
}
