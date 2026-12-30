//! What waits for what, drawn: a row of tasks per step, the first on top, and
//! lines from each task down to those that wait for it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::text;

/// A task to place. Those of one epic share a column.
#[derive(Clone, Debug)]
pub struct Node {
    pub number: u32,
    pub title: String,
    pub column: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub number: u32,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub lines: Vec<String>,
}

/// A line's character, and which tasks it joins: from, to.
pub type Wire = (char, Vec<(u32, u32)>);

#[derive(Debug, Default)]
pub struct Drawing {
    pub w: usize,
    pub h: usize,
    /// Where each column starts.
    pub columns: Vec<(usize, usize)>,
    pub nodes: Vec<Placed>,
    pub wires: BTreeMap<(usize, usize), Wire>,
}

/// How wide a task may be, from its mark to the space after its title.
const NARROW: usize = 28;
const WIDE: usize = 46;
/// From a task's mark to its title, room for `● #1234 `.
pub const HANG: usize = 9;
/// From a task's mark to the line down from it.
const PORT: usize = 2;
/// How wide a line is that passes a row.
const PASS: usize = 4;
/// How many lines a title may take.
const LINES: usize = 3;
/// Between two columns.
const GAP: usize = 3;

const UP: u8 = 1;
const DOWN: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;

/// A place in a row: a task, or a line that passes it.
struct Slot {
    node: Option<usize>,
    /// The number it is first ordered by.
    number: u32,
    column: usize,
    layer: usize,
    x: usize,
    /// The column its line leaves from.
    port: usize,
}

/// Part of the way from one task to another, from a row to the next.
struct Step {
    from: usize,
    to: usize,
    joins: (usize, usize),
}

/// Places `nodes` in about `room` columns of text. `edges` run from a task to
/// one that waits for it. One that would close a circle isn't drawn, nor one
/// that others already say.
pub fn lay(nodes: &[Node], edges: &[(usize, usize)], room: usize) -> Drawing {
    let edges = needed(nodes.len(), &open(nodes.len(), edges));
    let layers = layers(nodes.len(), &edges);
    let (mut slots, steps) = slots(nodes, &edges, &layers);
    let rows = order(&slots, &steps);
    let count = nodes.iter().map(|n| n.column + 1).max().unwrap_or(0);

    // The most tasks and passing lines side by side in each column.
    let most = |column: usize| {
        let row = |row: &Vec<usize>| {
            let own = row.iter().filter(|s| slots[**s].column == column);
            let (tasks, all) = own.fold((0, 0), |(t, n), s| {
                (t + usize::from(slots[*s].node.is_some()), n + 1)
            });
            (tasks, all - tasks)
        };
        rows.iter().map(row).max().unwrap_or((1, 0))
    };
    let wants: Vec<_> = (0..count).map(most).collect();
    let tasks: usize = wants.iter().map(|w| w.0.max(1)).sum();
    let taken = wants.iter().map(|w| w.1 * PASS).sum::<usize>() + GAP * count.saturating_sub(1);
    let wide = (room.saturating_sub(taken) / tasks.max(1)).clamp(NARROW, WIDE);

    let width = |s: &Slot| if s.node.is_some() { wide } else { PASS };
    let mut columns = Vec::new();
    let mut left = 0;
    for column in 0..count {
        let row = |row: &Vec<usize>| {
            let own = row.iter().map(|s| &slots[*s]);
            own.filter(|s| s.column == column).map(width).sum::<usize>()
        };
        let w = rows.iter().map(row).max().unwrap_or(0).max(wide);
        columns.push((left, w));
        left += w + GAP;
    }
    place(&mut slots, &steps, &rows, &columns, wide);

    let mut out = Drawing {
        w: left.saturating_sub(GAP),
        columns,
        ..Drawing::default()
    };
    let mut wires = Wires::default();
    let mut y = 0;
    for (layer, row) in rows.iter().enumerate() {
        let mut tall = 1;
        for s in row {
            let slot = &slots[*s];
            let Some(node) = slot.node.map(|n| &nodes[n]) else {
                continue;
            };
            let lines = text::wrap(&node.title, wide - HANG - 3, LINES);
            tall = tall.max(lines.len());
            out.nodes.push(Placed {
                number: node.number,
                x: slot.x,
                y,
                w: wide - 1,
                lines,
            });
        }
        let going: Vec<&Step> = steps
            .iter()
            .filter(|s| slots[s.from].layer == layer)
            .collect();
        if going.is_empty() {
            y += tall;
            continue;
        }
        y = wires.route(&mut slots, &going, y, y + tall.max(2)) + 1;
    }
    out.h = y;
    out.wires = wires.finish(|n| nodes[n].number);
    out
}

/// `edges` without those that lead back to where they came from.
fn open(count: usize, edges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    #[derive(Clone, Copy, PartialEq)]
    enum Seen {
        No,
        Now,
        Yes,
    }
    fn walk(n: usize, next: &[Vec<usize>], seen: &mut [Seen], kept: &mut BTreeSet<(usize, usize)>) {
        seen[n] = Seen::Now;
        for &to in &next[n] {
            if seen[to] == Seen::Now {
                continue;
            }
            kept.insert((n, to));
            if seen[to] == Seen::No {
                walk(to, next, seen, kept);
            }
        }
        seen[n] = Seen::Yes;
    }
    let mut next = vec![Vec::new(); count];
    for &(a, b) in edges {
        next[a].push(b);
    }
    let (mut seen, mut kept) = (vec![Seen::No; count], BTreeSet::new());
    for n in 0..count {
        if seen[n] == Seen::No {
            walk(n, &next, &mut seen, &mut kept);
        }
    }
    kept.into_iter().collect()
}

/// `edges` without those a longer way already says: of 1 before 2, 2 before 3
/// and 1 before 3, the last.
fn needed(count: usize, edges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    fn before(n: usize, from: &[Vec<usize>], known: &mut [Option<BTreeSet<usize>>]) {
        if known[n].is_some() {
            return;
        }
        let mut all = BTreeSet::new();
        for &a in &from[n] {
            before(a, from, known);
            all.insert(a);
            all.extend(known[a].iter().flatten());
        }
        known[n] = Some(all);
    }
    let mut from = vec![Vec::new(); count];
    for &(a, b) in edges {
        from[b].push(a);
    }
    let mut known = vec![None; count];
    for n in 0..count {
        before(n, &from, &mut known);
    }
    let said = |a: usize, b: usize| {
        let mut others = from[b].iter().filter(|o| **o != a);
        others.any(|o| known[*o].as_ref().is_some_and(|k| k.contains(&a)))
    };
    let all = edges.iter().copied();
    all.filter(|&(a, b)| !said(a, b)).collect()
}

/// The row of each: the one after the last it waits for.
fn layers(count: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut at = vec![0; count];
    // As many rounds as there can be rows; `edges` has no circles.
    for _ in 0..count {
        let mut moved = false;
        for &(a, b) in edges {
            if at[b] <= at[a] {
                at[b] = at[a] + 1;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    at
}

fn slots(nodes: &[Node], edges: &[(usize, usize)], layers: &[usize]) -> (Vec<Slot>, Vec<Step>) {
    let mut slots: Vec<Slot> = nodes
        .iter()
        .enumerate()
        .map(|(n, node)| Slot {
            node: Some(n),
            number: node.number,
            column: node.column,
            layer: layers[n],
            x: 0,
            port: 0,
        })
        .collect();
    let mut steps = Vec::new();
    // One line passes a row for all that wait for the same task.
    let mut passing = HashMap::new();
    for &(a, b) in edges {
        let mut from = a;
        for layer in layers[a] + 1..layers[b] {
            let to = *passing.entry((a, layer)).or_insert_with(|| {
                slots.push(Slot {
                    node: None,
                    number: nodes[a].number,
                    column: nodes[a].column,
                    layer,
                    x: 0,
                    port: 0,
                });
                slots.len() - 1
            });
            steps.push(Step {
                from,
                to,
                joins: (a, b),
            });
            from = to;
        }
        steps.push(Step {
            from,
            to: b,
            joins: (a, b),
        });
    }
    (slots, steps)
}

/// The slots of each row from left to right: by column, then near those they
/// are joined to.
fn order(slots: &[Slot], steps: &[Step]) -> Vec<Vec<usize>> {
    let count = slots.iter().map(|s| s.layer + 1).max().unwrap_or(0);
    let mut rows = vec![Vec::new(); count];
    for (s, slot) in slots.iter().enumerate() {
        rows[slot.layer].push(s);
    }
    for row in &mut rows {
        row.sort_by_key(|s| (slots[*s].column, slots[*s].number, slots[*s].node.is_none()));
    }
    let mut at = vec![0.0; slots.len()];
    let note = |row: &[usize], at: &mut Vec<f64>| {
        for (i, s) in row.iter().enumerate() {
            at[*s] = i as f64;
        }
    };
    rows.iter().for_each(|r| note(r, &mut at));
    for down in [true, false, true] {
        let turn: Vec<usize> = if down {
            (1..count).collect()
        } else {
            (0..count.saturating_sub(1)).rev().collect()
        };
        for layer in turn {
            let mean = |s: usize| {
                let ends = steps.iter().filter_map(|p| match down {
                    true => (p.to == s).then_some(p.from),
                    false => (p.from == s).then_some(p.to),
                });
                let (sum, n) = ends.fold((0.0, 0.0), |(t, n), e| (t + at[e], n + 1.0));
                if n > 0.0 { sum / n } else { at[s] }
            };
            let mut keyed: Vec<_> = rows[layer]
                .iter()
                .map(|s| (slots[*s].column, mean(*s), *s))
                .collect();
            keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            rows[layer] = keyed.into_iter().map(|k| k.2).collect();
            note(&rows[layer], &mut at);
        }
    }
    rows
}

/// Gives each slot its place: right below what it waits for where there is
/// room, so its line is straight.
fn place(
    slots: &mut [Slot],
    steps: &[Step],
    rows: &[Vec<usize>],
    columns: &[(usize, usize)],
    wide: usize,
) {
    for row in rows {
        for (column, &(left, w)) in columns.iter().enumerate() {
            let own: Vec<usize> = row
                .iter()
                .copied()
                .filter(|s| slots[*s].column == column)
                .collect();
            let width = |s: usize| if slots[s].node.is_some() { wide } else { PASS };
            let mut rest: usize = own.iter().map(|s| width(*s)).sum();
            let mut from = left;
            for s in own {
                let above = steps.iter().filter(|p| p.to == s);
                let above = above.map(|p| slots[p.from].x).min().unwrap_or(0);
                let own = if slots[s].node.is_some() { wide } else { PASS };
                let x = above.max(from).min(left + w - rest);
                (slots[s].x, slots[s].port) = (x, x + PORT);
                from = x + own;
                rest -= own;
            }
        }
    }
}

/// The column each step ends in, so that no line seems to lead where it
/// doesn't: only lines that lead nowhere else may meet, and none ends below a
/// task it doesn't come from.
fn doors(slots: &mut [Slot], going: &[&Step]) -> HashMap<(usize, usize), usize> {
    let mut to: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    let mut from: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for p in going {
        to.entry(p.to).or_default().insert(p.from);
        from.entry(p.from).or_default().insert(p.to);
    }
    let above: HashMap<usize, usize> = from.keys().map(|s| (slots[*s].port, *s)).collect();
    let mut doors = HashMap::new();
    for (t, all) in to {
        let (only, more): (Vec<usize>, Vec<usize>) = all.iter().partition(|s| from[s].len() == 1);
        let mut groups: Vec<Vec<usize>> = more.into_iter().map(|s| vec![s]).collect();
        if !only.is_empty() {
            groups.push(only);
        }
        let (x, own) = (slots[t].x, slots[t].port);
        let straight = |g: &Vec<usize>| g.iter().any(|s| slots[*s].port == own);
        groups.sort_by_key(|g| (!straight(g), g.iter().map(|s| slots[*s].port).min()));
        let mut free: Vec<usize> = if slots[t].node.is_some() {
            (x + PORT..x + NARROW - 1).step_by(2).collect()
        } else {
            // One line goes on, straight if it can.
            let on = all.iter().map(|s| slots[*s].port);
            let on = on.filter(|p| (x..x + PASS).contains(p));
            on.chain([own, x + 3, x + 1, x]).collect()
        };
        for g in groups {
            let fits = |c: &usize| above.get(c).is_none_or(|s| g.contains(s));
            let door = free.iter().copied().find(fits).unwrap_or(own);
            free.retain(|c| *c != door);
            doors.extend(g.iter().map(|s| ((*s, t), door)));
            if slots[t].node.is_none() {
                slots[t].port = door;
            }
        }
    }
    doors
}

/// What meets in one cell.
#[derive(Default)]
struct Wires(BTreeMap<(usize, usize), Vec<Arm>>);

/// A line's part in a cell.
struct Arm {
    ways: u8,
    joins: (usize, usize),
    /// The column it ends in. Two that end in the same one are to meet.
    door: usize,
}

impl Wires {
    /// Draws `going` from the row at `y`, whose text ends before `base`, and
    /// says where the arrows are: right above the next row.
    fn route(&mut self, slots: &mut [Slot], going: &[&Step], y: usize, base: usize) -> usize {
        let doors = doors(slots, going);
        // Each line that turns has a row of its own to turn in.
        let mut turns: Vec<usize> = going
            .iter()
            .filter(|p| slots[p.from].port != doors[&(p.from, p.to)])
            .map(|p| p.from)
            .collect();
        turns.sort_by_key(|s| (slots[*s].port, *s));
        turns.dedup();
        let end = base + turns.len();
        for p in going {
            let (x0, x1) = (slots[p.from].port, doors[&(p.from, p.to)]);
            let top = y + usize::from(slots[p.from].node.is_some());
            let mut add = |x: usize, y: usize, ways: u8| {
                self.0.entry((y, x)).or_default().push(Arm {
                    ways,
                    joins: p.joins,
                    door: x1,
                });
            };
            if x0 == x1 {
                (top..end).for_each(|y| add(x0, y, UP | DOWN));
            } else {
                let turn = base + turns.iter().position(|s| *s == p.from).unwrap_or(0);
                let (away, back) = if x1 > x0 {
                    (RIGHT, LEFT)
                } else {
                    (LEFT, RIGHT)
                };
                (top..turn).for_each(|y| add(x0, y, UP | DOWN));
                add(x0, turn, UP | away);
                (x0.min(x1) + 1..x0.max(x1)).for_each(|x| add(x, turn, LEFT | RIGHT));
                add(x1, turn, DOWN | back);
                (turn + 1..end).for_each(|y| add(x1, y, UP | DOWN));
            }
            // The arrow's own cell, or on through the next row.
            let ways = if slots[p.to].node.is_some() {
                0
            } else {
                UP | DOWN
            };
            add(x1, end, ways);
        }
        end
    }

    fn finish(self, number: impl Fn(usize) -> u32) -> BTreeMap<(usize, usize), Wire> {
        let cell = |all: Vec<Arm>| {
            let joins = all.iter().map(|a| (number(a.joins.0), number(a.joins.1)));
            (glyph(&all), joins.collect())
        };
        let all = self.0.into_iter();
        all.map(|(at, all)| (at, cell(all))).collect()
    }
}

fn glyph(all: &[Arm]) -> char {
    let ways = all.iter().fold(0, |w, a| w | a.ways);
    // Two lines that only cross: the one across goes behind, so it doesn't
    // look like a fork.
    if ways == UP | DOWN | LEFT | RIGHT {
        let of = |w: u8| all.iter().filter(move |a| a.ways == w);
        let plain = all
            .iter()
            .all(|a| [UP | DOWN, LEFT | RIGHT].contains(&a.ways));
        let apart = |a: &Arm| of(LEFT | RIGHT).all(|b| a.joins.0 != b.joins.0 && a.door != b.door);
        if plain && of(UP | DOWN).all(apart) {
            return '│';
        }
    }
    match ways {
        0 => '▼',
        w if w == UP | DOWN || w == UP || w == DOWN => '│',
        w if w == LEFT | RIGHT || w == LEFT || w == RIGHT => '─',
        w if w == UP | RIGHT => '└',
        w if w == UP | LEFT => '┘',
        w if w == DOWN | RIGHT => '┌',
        w if w == DOWN | LEFT => '┐',
        w if w == UP | DOWN | RIGHT => '├',
        w if w == UP | DOWN | LEFT => '┤',
        w if w == DOWN | LEFT | RIGHT => '┬',
        w if w == UP | LEFT | RIGHT => '┴',
        _ => '┼',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(columns: &[usize], edges: &[(usize, usize)], room: usize) -> String {
        let nodes: Vec<Node> = columns
            .iter()
            .enumerate()
            .map(|(n, column)| Node {
                number: n as u32 + 1,
                title: format!("Task {}", n + 1),
                column: *column,
            })
            .collect();
        let d = lay(&nodes, edges, room);
        let mut rows = vec![vec![' '; d.w]; d.h];
        for ((y, x), (c, _)) in &d.wires {
            rows[*y][*x] = *c;
        }
        for n in &d.nodes {
            for (i, line) in n.lines.iter().enumerate() {
                let head = if i == 0 {
                    format!("● #{:<6}{line}", n.number)
                } else {
                    format!("{:HANG$}{line}", "")
                };
                for (x, c) in head.chars().enumerate().filter(|c| c.1 != ' ') {
                    let at = &mut rows[n.y + i][n.x + x];
                    assert_eq!(*at, ' ', "a line runs through a task");
                    *at = c;
                }
            }
        }
        rows.iter()
            .map(|r| r.iter().collect::<String>().trim_end().to_owned() + "\n")
            .collect()
    }

    #[test]
    fn tasks_in_a_row_are_joined_straight_down() {
        assert_eq!(
            draw(&[0, 0, 0], &[(0, 1), (1, 2), (0, 2)], 40),
            "\
● #1     Task 1
  │
  ▼
● #2     Task 2
  │
  ▼
● #3     Task 3
"
        );
    }

    #[test]
    fn one_that_two_wait_for_forks_and_epics_stand_side_by_side() {
        assert_eq!(
            draw(&[0, 0, 0, 1], &[(0, 1), (0, 2), (0, 3)], 60),
            "\
● #1     Task 1
  │
  ├───────────────────────────┬──────────────────────────────┐
  ▼                           ▼                              ▼
● #2     Task 2             ● #3     Task 3                ● #4     Task 4
"
        );
    }

    #[test]
    fn a_line_passes_the_rows_between() {
        // 1 and 4 before 5, with 2 and 3 on the way from 1.
        assert_eq!(
            draw(&[0; 5], &[(0, 1), (1, 2), (2, 4), (3, 4)], 60),
            "\
● #1     Task 1               ● #4     Task 4
  │                             │
  ▼                             │
● #2     Task 2                 │
  │                             │
  ▼                             │
● #3     Task 3                 │
  │                             │
  ├─────────────────────────────┘
  ▼
● #5     Task 5
"
        );
    }

    #[test]
    fn tasks_that_wait_for_each_other_are_still_drawn() {
        let out = draw(&[0, 0, 0], &[(0, 1), (1, 0), (1, 2), (2, 2)], 40);
        for n in 1..=3 {
            assert_eq!(out.matches(&format!("#{n}")).count(), 1, "{out}");
        }
    }

    #[test]
    fn a_crossing_is_no_fork() {
        let arm = |ways, joins, door| Arm { ways, joins, door };
        let down = || arm(UP | DOWN, (0, 1), 2);
        assert_eq!(glyph(&[down(), arm(LEFT | RIGHT, (2, 3), 9)]), '│');
        assert_eq!(glyph(&[down(), arm(LEFT | RIGHT, (0, 3), 9)]), '┼');
        assert_eq!(glyph(&[down(), arm(UP | RIGHT, (0, 3), 9)]), '├');
    }

    #[test]
    fn a_big_tangle_stays_whole() {
        // Every task waits for the three before it, and some far ones.
        let count = 60;
        let mut edges = Vec::new();
        for b in 1..count {
            edges.extend(
                (b.max(3) - 3..b)
                    .filter(|a| (a + b) % 2 == 0)
                    .map(|a| (a, b)),
            );
            edges.push((b / 7, b));
        }
        let columns: Vec<usize> = (0..count).map(|n| n % 3).collect();
        let out = draw(&columns, &edges, 200);
        for n in 1..=count {
            let name = format!("Task {n}");
            let found = out
                .match_indices(&name)
                .filter(|(i, _)| !out[i + name.len()..].starts_with(|c: char| c.is_ascii_digit()))
                .count();
            assert_eq!(found, 1, "{n}");
        }
    }

    /// Where the line from below `from` leads, going by what is drawn alone.
    fn follow(d: &Drawing, from: &Placed) -> BTreeSet<u32> {
        let ways = |c: char| match c {
            '│' => UP | DOWN,
            '─' => LEFT | RIGHT,
            '└' => UP | RIGHT,
            '┘' => UP | LEFT,
            '┌' => DOWN | RIGHT,
            '┐' => DOWN | LEFT,
            '├' => UP | DOWN | RIGHT,
            '┤' => UP | DOWN | LEFT,
            '┬' => DOWN | LEFT | RIGHT,
            '┴' => UP | LEFT | RIGHT,
            '┼' => UP | DOWN | LEFT | RIGHT,
            c => panic!("{c}"),
        };
        let (mut found, mut seen) = (BTreeSet::new(), BTreeSet::new());
        let mut next = vec![(from.x + PORT, from.y + 1, DOWN)];
        while let Some((x, y, going)) = next.pop() {
            let Some((c, _)) = d.wires.get(&(y, x)) else {
                continue;
            };
            if !seen.insert((x, y, going)) {
                continue;
            }
            if *c == '▼' {
                let at = d
                    .nodes
                    .iter()
                    .find(|n| n.y == y + 1 && (n.x..n.x + n.w).contains(&x));
                found.insert(at.expect("an arrow is above a task").number);
                continue;
            }
            // One that comes from the side to an upright line passes behind it.
            let across = *c == '│' && going != DOWN;
            let ways = if across { going } else { ways(*c) };
            if ways & DOWN > 0 {
                next.push((x, y + 1, DOWN));
            }
            if ways & LEFT > 0 && going != RIGHT {
                next.push((x - 1, y, LEFT));
            }
            if ways & RIGHT > 0 && going != LEFT {
                next.push((x + 1, y, RIGHT));
            }
        }
        found
    }

    #[test]
    fn a_line_leads_to_what_waits_and_to_nothing_else() {
        let mut seed = 7_u64;
        let mut any = |below: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        for round in 0..600 {
            let count = 2 + any(14);
            let epics = 1 + any(3);
            let nodes: Vec<Node> = (0..count)
                .map(|n| Node {
                    number: n as u32 + 1,
                    title: "word ".repeat(1 + any(20)),
                    column: any(epics),
                })
                .collect();
            let edges: Vec<(usize, usize)> = (0..any(count * 2) + 1)
                .map(|_| (any(count), any(count)))
                .filter(|(a, b)| a < b)
                .collect();
            let d = lay(&nodes, &edges, 60 + any(150));
            let said = needed(count, &open(count, &edges));
            for from in &d.nodes {
                let to = said.iter().filter(|e| nodes[e.0].number == from.number);
                let to: BTreeSet<u32> = to.map(|e| nodes[e.1].number).collect();
                assert_eq!(
                    follow(&d, from),
                    to,
                    "round {round}, from #{}: {said:?}",
                    from.number
                );
            }
        }
    }
}
