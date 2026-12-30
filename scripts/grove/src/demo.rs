//! Made-up tasks, to see the page without a project.

use std::time::{Duration, SystemTime};

use jiff::Timestamp;

use crate::tasks::{Blocker, Live, State, Task};

/// Number, epic, what it waits for, how it stands, title. `*` is done lately,
/// `@` taken, `?` waiting for an answer.
type Row = (u32, u32, &'static [u32], char, &'static str);

const ROWS: &[Row] = &[
    (
        100,
        0,
        &[],
        ' ',
        "Epic: Turn the back field into an orchard",
    ),
    (101, 100, &[], '*', "Test the soil in all four corners"),
    (
        102,
        100,
        &[101],
        ' ',
        "Order the trees, with two kinds that flower at once",
    ),
    (
        103,
        100,
        &[101],
        '@',
        "Dig the holes before the ground freezes",
    ),
    (104, 100, &[102, 103], ' ', "Plant the trees"),
    (
        105,
        100,
        &[104],
        ' ',
        "Stake the young ones against the west wind",
    ),
    (
        106,
        100,
        &[104],
        ' ',
        "Wrap the trunks so the hares leave them alone",
    ),
    (
        107,
        100,
        &[],
        ' ',
        "Ask next door about their old cider press",
    ),
    (110, 0, &[], ' ', "Epic: Rebuild the stone wall by the road"),
    (111, 110, &[], '*', "Sort the fallen stones by size"),
    (112, 110, &[111], '@', "Lay the first course on firm ground"),
    (113, 110, &[112, 103], ' ', "Build up to the gate post"),
    (114, 110, &[113], ' ', "Hang the gate"),
    (120, 0, &[], ' ', "Epic: Keep bees"),
    (121, 120, &[], '?', "Choose between two hives and four"),
    (122, 120, &[121], ' ', "Build the stands"),
    (123, 120, &[], ' ', "Take the evening course in the village"),
    (130, 0, &[], ' ', "Mend the gutter over the back door"),
    (131, 0, &[], ' ', "Sharpen the scythe"),
    (132, 0, &[], '*', "Return the borrowed ladder"),
    (140, 0, &[], ' ', "Epic: Dig a pond"),
];

pub fn tasks(now: Timestamp) -> Vec<Task> {
    let done = |n: u32| ROWS.iter().any(|r| r.0 == n && r.3 == '*');
    let task = |(number, epic, needs, how, title): &Row| Task {
        number: *number,
        title: (*title).into(),
        state: if *how == '*' {
            State::Done
        } else {
            State::Open
        },
        labels: match how {
            '?' => vec!["needs-answer".into()],
            _ => Vec::new(),
        },
        assignees: match how {
            '@' => vec!["robin".into()],
            _ => Vec::new(),
        },
        parent: (*epic > 0).then_some(*epic),
        needs: needs
            .iter()
            .map(|n| Blocker {
                name: format!("#{n}"),
                state: if done(*n) { State::Done } else { State::Open },
                foreign: false,
            })
            .collect(),
        closed: (*how == '*').then_some(now),
        url: format!("https://example.com/issues/{number}"),
        unsure: false,
    };
    ROWS.iter().map(task).collect()
}

pub fn live(now: SystemTime) -> Live {
    let ago = |s| now - Duration::from_secs(s);
    Live::from([(103, ago(20)), (112, ago(200))])
}

pub const BODY: &str = "## What it should do

The hedge side gets the late kinds, since it is the last to lose the frost.

## Done when

- [ ] Every tree stands as deep as it did in its pot.
- [ ] Each has had two cans of water.";
