//! The panel as a whole: stdin JSON and a transcript in, text out.
//!
//! The expected panels are written out in full so a layout change shows up
//! as a readable diff, and the grid tests check the property the layout
//! exists for: every column starts at the same place on every row, with and
//! without colour.

use std::path::PathBuf;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use tally::demo::demo;
use tally::render::{MARGIN, panel_width};
use tally::{Env, Input, draw};
use unicode_width::UnicodeWidthStr;

const FULL: &str = include_str!("fixtures/full.json");
const SKILL_PREFIX: &str =
    "Base directory for this skill: /cache/akle-skills/0.21.0/skills/engineering/";

fn transcript(name: &str, lines: &[String]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("tally-{name}-{}.jsonl", std::process::id()));
    // Claude Code ends every transcript line with a newline; a line without
    // one is still being written and is not read yet.
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    path
}

fn skill(name: &str, chars: usize) -> String {
    let text = format!("{SKILL_PREFIX}{name}\n\n{}", "x".repeat(chars));
    serde_json::json!({
        "type": "user", "isMeta": true, "isSidechain": false,
        "message": {"role": "user", "content": [{"type": "text", "text": text}]}
    })
    .to_string()
}

fn boundary() -> String {
    r#"{"type":"system","subtype":"compact_boundary","isSidechain":false}"#.into()
}

/// The fixture, reading its skills from a transcript of `lines`.
fn full_input(name: &str, lines: &[String]) -> Input {
    let mut input = Input::parse(FULL).unwrap();
    input.transcript_path = Some(transcript(name, lines).to_string_lossy().into_owned());
    input
}

/// A cache directory no other test writes to: saved usage readings are
/// shared by every run that uses a directory, as they are across sessions.
fn own_cache_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tally-test-cache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn cache_dir() -> PathBuf {
    std::env::temp_dir().join(format!("tally-test-cache-{}", std::process::id()))
}

fn env(columns: usize, color: bool) -> Env {
    Env {
        columns,
        // 3h before the fixture's 5-hour reset: 40% through that window.
        now: Timestamp::from_second(1_790_506_800).unwrap(),
        theme: tally::theme::DEFAULT,
        tz: TimeZone::UTC,
        color,
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for c in chars.by_ref() {
                if c == 'm' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn many_skills() -> Vec<String> {
    [
        "ship",
        "idea",
        "grill",
        "spec-write",
        "spec-critique",
        "implement",
        "spec-review",
        "git-commits",
    ]
    .iter()
    .map(|s| skill(s, 8_000))
    .collect()
}

fn with_skills() -> [String; 5] {
    [
        skill("ship", 9_000),
        boundary(),
        skill("grill", 16_000),
        skill("spec-write", 24_000),
        skill("spec-critique", 20_000),
    ]
}

/// `NOW` in the fixture's terms: 3h before its 5-hour reset (40% through
/// that window) and 4.9 days before its weekly one (30% through).
const NOW: i64 = 1_790_506_800;

fn at(columns: usize, color: bool, now: i64) -> Env {
    Env {
        now: Timestamp::from_second(now).unwrap(),
        ..env(columns, color)
    }
}

fn rgb(c: tally::theme::Rgb) -> String {
    format!("{};{};{}", c.0, c.1, c.2)
}

#[test]
fn an_eighty_column_terminal_sets_the_gauges_two_by_two() {
    let panel = draw(
        &full_input("two", &with_skills()),
        &env(80, false),
        &cache_dir(),
    );
    assert_eq!(
        panel,
        "\
▐ACME▌ ░▒▓ worktree-statusline · OPUS 5.5 ▓▒░ ───────   BURN 7D  T+01:42:00
CTX   𜵈𜵈𜵈𜵈▖▖▖▖▖▖▖▖▖  31%  312K/1M      CACHE 𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈▖▖  84%  WARM
5H    𜵈𜵈𜵈▖▖▎▖▖▖▖▖▖▖  22%  →14:00       7D    𜵈𜵈𜵈▎𜵈𜵈▖▖▖▖▖▖▖  48%  →FRI 09:00
SKL   grill 4K · spec-write 6K · spec-critique 5K                      ≈15K"
    );
}

#[test]
fn a_wide_terminal_sets_all_four_gauges_on_one_row() {
    let panel = draw(
        &full_input("four", &with_skills()),
        &env(160, false),
        &cache_dir(),
    );
    assert_eq!(panel, "\
▐ACME▌ ░▒▓ worktree-statusline · OPUS 5.5 ▓▒░ ──────────────────────────────────────────────────────────                              BURN 7D  T+01:42:00
CTX   𜵈𜵈𜵈𜵈▖▖▖▖▖▖▖▖▖  31%  312K/1M      CACHE 𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈▖▖  84%  WARM         5H    𜵈𜵈𜵈▖▖▎▖▖▖▖▖▖▖  22%  →14:00       7D    𜵈𜵈𜵈▎𜵈𜵈▖▖▖▖▖▖▖  48%  →FRI 09:00
SKL   grill 4K · spec-write 6K · spec-critique 5K                                                                                                    ≈15K");
}

#[test]
fn a_narrow_terminal_stacks_the_gauges() {
    let panel = draw(
        &full_input("narrow", &[skill("grill", 16_000)]),
        &env(50, false),
        &cache_dir(),
    );
    assert_eq!(
        panel,
        "\
▐ACME▌ ░▒▓ OPUS 5.5 ▓▒░    BURN 7D  T+01:42:00
CTX   𜵈𜵈𜵈𜵈𜵈𜵈𜵈▖▖▖▖▖▖▖▖▖▖▖▖▖▖▖▖  31%  312K/1M
CACHE 𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈▖▖▖▖  84%  WARM
5H    𜵈𜵈𜵈𜵈𜵈▖▖▖▖▎▖▖▖▖▖▖▖▖▖▖▖▖▖  22%  →14:00
7D    𜵈𜵈𜵈𜵈𜵈𜵈▎𜵈𜵈𜵈𜵈▖▖▖▖▖▖▖▖▖▖▖▖  48%  →FRI 09:00
SKL   grill 4K                             ≈4K"
    );
}

#[test]
fn before_the_first_response_every_gauge_reads_blank() {
    // What Claude Code sends at session start: no usage, no cache, no limits.
    let input = Input::parse(
        r#"{"model": {"id": "claude-sonnet-5"}, "context_window": {"used_percentage": null}}"#,
    )
    .unwrap();
    assert_eq!(
        draw(&input, &env(80, false), &own_cache_dir("blank")),
        "\
▐CLAUDE▌ ░▒▓ SONNET 5 ▓▒░ ───────────
CTX   ▖▖▖▖▖▖▖▖▖▖▖▖▖  --%               CACHE ▖▖▖▖▖▖▖▖▖▖▖▖▖  --%
5H    ▖▖▖▖▖▖▖▖▖▖▖▖▖  --%               7D    ▖▖▖▖▖▖▖▖▖▖▖▖▖  --%
SKL   —"
    );
}

#[test]
fn every_width_fills_the_terminal_on_one_grid() {
    // Values chosen to vary every part's natural width: one- to three-digit
    // percentages, short, long and missing details, lit and dark lamps.
    let mut input = full_input("grid", &many_skills());
    input.context_window.used_percentage = Some(100.0);
    let limits = input.rate_limits.as_mut().unwrap();
    limits.five_hour.as_mut().unwrap().used_percentage = Some(3.0);
    limits.seven_day.as_mut().unwrap().resets_at = None;

    for columns in 20..=300 {
        for color in [false, true] {
            let panel = strip_ansi(&draw(&input, &env(columns, color), &cache_dir()));
            let rows: Vec<&str> = panel.lines().collect();
            let edge = panel_width(columns);
            let gauges = &rows[1..rows.len() - 1];

            // Output drops trailing padding, so a row may stop short of the
            // edge but never pass it.
            for row in gauges {
                assert!(row.width() <= edge, "at {columns}: {row:?}");
            }
            // Every percentage sign, the one fixed-width landmark in each
            // gauge, sits at the same column on every row.
            let percents = |row: &str| -> Vec<usize> {
                row.match_indices('%')
                    .map(|(i, _)| row[..i].width())
                    .collect()
            };
            for row in gauges {
                assert_eq!(percents(row), percents(gauges[0]), "at {columns}");
            }
            // Header and skills end exactly at the same edge.
            assert_eq!(rows[0].width(), edge, "at {columns}: {:?}", rows[0]);
            assert_eq!(rows.last().unwrap().width(), edge, "at {columns}");

            // Nothing overflows once there is room for one gauge, and the
            // panel uses the terminal: only a gauge column's rounding is left.
            if columns >= 40 {
                assert!(edge <= columns - MARGIN, "at {columns}: {edge}");
            }
            if (40..=150).contains(&columns) {
                assert!(
                    columns - MARGIN - edge <= 3,
                    "at {columns}: {edge} leaves space"
                );
            }
        }
    }
}

#[test]
fn a_long_project_name_never_passes_the_edge() {
    let long = FULL.replace(
        r#""name": "acme""#,
        r#""name": "a-repository-with-a-very-long-name-that-goes-on""#,
    );
    let input = Input::parse(&long).unwrap();
    for columns in 20..=200 {
        let panel = strip_ansi(&draw(&input, &env(columns, false), &cache_dir()));
        let header = panel.lines().next().unwrap();
        assert!(
            header.width() <= panel_width(columns),
            "at {columns}: {header:?}"
        );
        assert!(
            columns < 40 || header.contains("OPUS 5.5"),
            "at {columns}: {header:?}"
        );
    }
}

#[test]
fn colour_does_not_move_anything() {
    let lines = [skill("grill", 16_000), skill("implement", 30_000)];
    for columns in [50, 80, 160] {
        let plain = draw(
            &full_input("plain", &lines),
            &env(columns, false),
            &cache_dir(),
        );
        let coloured = draw(
            &full_input("coloured", &lines),
            &env(columns, true),
            &cache_dir(),
        );
        assert!(coloured.contains("\x1b[38;2;"), "no colour in {coloured:?}");
        // Dark lamps are lettered in colour and blank without it, and an
        // unlit segment is a full segment in colour and a stub without it;
        // nothing else differs.
        let stripped = strip_ansi(&coloured);
        for (c, p) in stripped.lines().zip(plain.lines()) {
            assert_eq!(c.width(), p.width(), "{c:?} vs {p:?}");
        }
        assert_eq!(
            stripped.lines().skip(1).collect::<Vec<_>>(),
            plain
                .replace(['▖', '▎'], "\u{1CD48}")
                .lines()
                .skip(1)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn the_redline_is_painted_before_the_fill_reaches_it() {
    use tally::theme::DEFAULT as THEME;
    let mut input = full_input("redline", &[]);
    input.context_window.used_percentage = Some(10.0);
    let panel = draw(&input, &env(80, true), &cache_dir());
    let ctx = panel.lines().nth(1).unwrap();
    // Empty cells in the warn and alert bands carry those bands' dim colour.
    assert!(ctx.contains(&rgb(THEME.warn.dim)), "{ctx:?}");
    assert!(ctx.contains(&rgb(THEME.alert.dim)), "{ctx:?}");
    // The leading cell of the fill glows.
    assert!(ctx.contains(&rgb(THEME.calm.glow)), "{ctx:?}");
}

#[test]
fn a_usage_window_marks_how_far_through_it_is() {
    let panel = draw(&full_input("tick", &[]), &env(80, false), &cache_dir());
    let five = panel.lines().nth(2).unwrap();
    let bar: String = five
        .chars()
        .skip(6)
        .take_while(|c| "𜵈▖▎".contains(*c))
        .collect();
    // 40% of a 13-cell bar: the tick sits in the sixth cell.
    assert_eq!(bar.chars().position(|c| c == '▎'), Some(5), "{five:?}");
}

#[test]
fn an_alert_lamp_flashes_and_turns_the_plate_red() {
    use tally::theme::DEFAULT as THEME;
    let mut input = full_input("alert", &[]);
    input.context_window.used_percentage = Some(92.0);
    let lit = draw(&input, &at(120, true, NOW), &cache_dir());
    let dark = draw(&input, &at(120, true, NOW + 1), &cache_dir());
    let header = |p: &str| p.lines().next().unwrap().to_owned();
    let tile = format!("48;2;{}m COMPACT ", rgb(THEME.alert.lit));
    assert!(header(&lit).contains(&tile), "{:?}", header(&lit));
    assert!(!header(&dark).contains(&tile), "{:?}", header(&dark));
    // Master caution stays lit through the flash.
    let plate = format!("48;2;{}mACME", rgb(THEME.alert.lit));
    assert!(header(&lit).contains(&plate) && header(&dark).contains(&plate));
}

#[test]
fn the_cache_counts_down_to_cold() {
    let mut input = full_input("countdown", &[]);
    let cache = input.prompt_cache.as_mut().unwrap();
    cache.expires_at = Some(NOW + 272);
    let row = |input: &Input| {
        draw(input, &env(80, false), &cache_dir())
            .lines()
            .nth(1)
            .unwrap()
            .to_owned()
    };
    assert!(row(&input).ends_with("WARM 4:32"), "{}", row(&input));
    input.prompt_cache.as_mut().unwrap().expires_at = Some(NOW - 1);
    assert!(row(&input).ends_with("COLD"), "{}", row(&input));
}

#[test]
fn without_colour_a_dark_lamp_leaves_its_place_blank() {
    let panel = draw(&full_input("dark", &[]), &env(160, false), &cache_dir());
    let header = panel.lines().next().unwrap();
    assert!(!header.contains("COMPACT"), "{header:?}");
    assert!(
        header.contains("BURN 7D"),
        "the lit lamp still shows: {header:?}"
    );
}

#[test]
fn the_demo_draws_every_scenario_at_every_width() {
    for columns in 20..=200 {
        let out = demo(&env(columns, true));
        for title in ["LAUNCH", "CRUISE", "BURN", "RED LINE"] {
            assert!(out.contains(title), "{title} missing at {columns}");
        }
    }
}

#[test]
fn too_many_skills_fold_the_oldest_into_a_count() {
    let panel = draw(
        &full_input("many", &many_skills()),
        &env(80, false),
        &cache_dir(),
    );
    let row = panel.lines().last().unwrap();
    assert!(row.starts_with("SKL   +"), "{row}");
    assert!(
        row.contains("git-commits 2K"),
        "the latest load is always shown: {row}"
    );
    assert!(
        row.ends_with("≈16K"),
        "the total counts the folded skills too: {row}"
    );
}

#[test]
fn a_wider_terminal_shows_more_skills() {
    let count = |columns| {
        let panel = draw(
            &full_input("more", &many_skills()),
            &env(columns, false),
            &cache_dir(),
        );
        panel.lines().last().unwrap().matches(" · ").count()
    };
    assert!(count(160) > count(80));
}

#[test]
fn in_colour_every_segment_is_the_same_glyph() {
    // Lit and unlit cells differ by colour alone, so the bar keeps one
    // height from end to end.
    let panel = strip_ansi(&draw(
        &full_input("height", &[]),
        &env(80, true),
        &cache_dir(),
    ));
    let ctx = panel.lines().nth(1).unwrap();
    assert!(ctx.contains("𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈𜵈"), "{ctx:?}");
    assert!(!panel.contains('▖'), "{panel:?}");
}

#[test]
fn a_window_claude_code_left_out_shows_its_last_reading_faint() {
    use tally::theme::DEFAULT as THEME;
    let dir = own_cache_dir("remembered");
    let _ = draw(&full_input("seen", &[]), &env(80, true), &dir);

    // The next redraw, in any session, arrives without `rate_limits`.
    let mut input = full_input("unseen", &[]);
    input.rate_limits = None;
    let panel = draw(&input, &env(80, true), &dir);
    let five = panel.lines().nth(2).unwrap();
    assert!(
        five.contains(&format!("{}m  22%", rgb(THEME.faint))),
        "{five:?}"
    );
    assert!(strip_ansi(five).contains("→14:00"), "{five:?}");
}

/// A cache directory holding the fixture session's run file, as the
/// akle-skills plugin writes it.
fn run_dir(name: &str, doc: &str) -> PathBuf {
    let dir = own_cache_dir(&format!("run-{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("run-abc123.json"), doc).unwrap();
    dir
}

fn run_doc(stage: &str, risk: &str, moves: &str) -> String {
    format!(
        r#"{{"version":1,"run":{{"issue":127,"kind":"ship","stage":"{stage}","risk":{risk},"move":"{moves}"}}}}"#
    )
}

fn row_of(input: &Input, columns: usize, color: bool, dir: &std::path::Path, n: usize) -> String {
    draw(input, &env(columns, color), dir)
        .lines()
        .nth(n)
        .unwrap()
        .to_owned()
}

#[test]
fn the_active_run_has_a_row_of_its_own_under_the_header() {
    let input = full_input("run", &[]);
    let dir = run_dir("wide", &run_doc("implement", r#""risky""#, "gate"));
    let none = own_cache_dir("run-wide-none");
    for columns in [160, 120] {
        // The header is drawn as if there were no run.
        assert_eq!(
            row_of(&input, columns, false, &dir, 0),
            row_of(&input, columns, false, &none, 0),
            "at {columns}"
        );
        // The gauges and skills follow one row further down.
        let with: Vec<String> = draw(&input, &env(columns, false), &dir)
            .lines()
            .map(str::to_owned)
            .collect();
        let without: Vec<String> = draw(&input, &env(columns, false), &none)
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(with[2..], without[1..], "at {columns}");
    }
    assert_eq!(
        row_of(&input, 160, false, &dir, 1),
        "SHIP  #127 ▸ IMPLEMENT                                                                                                                      RISKY   GATE "
    );
    assert_eq!(
        row_of(&input, 120, false, &dir, 1),
        "SHIP  #127 ▸ IMPLEMENT                                                                                RISKY   GATE "
    );
}

#[test]
fn without_a_readable_run_the_panel_is_unchanged() {
    let input = full_input("norun", &[]);
    let today = draw(&input, &env(120, true), &own_cache_dir("run-absent"));
    for (name, doc) in [
        ("null", r#"{"version":1,"run":null}"#.to_owned()),
        (
            "v2",
            run_doc("implement", "null", "gate").replace(r#""version":1"#, r#""version":2"#),
        ),
        ("garbage", "Traceback (most recent call last):".to_owned()),
        (
            "kindless",
            r#"{"version":1,"run":{"issue":127}}"#.to_owned(),
        ),
    ] {
        assert_eq!(
            draw(&input, &env(120, true), &run_dir(name, &doc)),
            today,
            "{name}"
        );
    }

    // Another session's run is not this one's.
    let mut other = input.clone();
    other.session_id = Some("someone-else".into());
    let dir = run_dir("other", &run_doc("implement", "null", "gate"));
    assert_eq!(draw(&other, &env(120, true), &dir), today);
}

#[test]
fn a_prose_status_shows_its_first_clause() {
    let input = full_input("prose", &[]);
    let doc = run_doc(
        "built, awaiting review (critique skipped at the partner's call)",
        "null",
        "ticket",
    );
    let row = row_of(&input, 160, false, &run_dir("prose", &doc), 1);
    assert!(row.starts_with("SHIP  #127 ▸ BUILT "), "{row:?}");
    assert!(row.ends_with(" TICKET "), "{row:?}");
    assert!(!row.contains("RISKY"), "{row:?}");
}

#[test]
fn a_run_without_an_issue_names_its_stage_alone() {
    let input = full_input("issueless", &[]);
    let doc =
        r#"{"version":1,"run":{"issue":null,"kind":"build","stage":"build","move":"working"}}"#;
    let row = row_of(&input, 120, false, &run_dir("issueless", doc), 1);
    assert!(row.starts_with("BUILD BUILD "), "{row:?}");
}

#[test]
fn the_move_lamp_lights_in_its_zone_and_a_risky_run_trips_no_caution() {
    use tally::theme::DEFAULT as THEME;
    let input = full_input("moves", &[]);
    for (moves, name, zone) in [
        ("gate", "GATE", THEME.warn.lit),
        ("working", "WORKING", THEME.steady.lit),
        ("ticket", "TICKET", THEME.calm.lit),
    ] {
        let dir = run_dir(moves, &run_doc("implement", r#""risky""#, moves));
        let row = row_of(&input, 160, true, &dir, 1);
        let tile = format!("48;2;{}m {name} ", rgb(zone));
        assert!(row.contains(&tile), "{moves}: {row:?}");
        let risky = format!("48;2;{}m RISKY ", rgb(THEME.alert.lit));
        assert!(row.contains(&risky), "{moves}: {row:?}");
        // The plate stays calm: only a reading's alert is master caution.
        let header = row_of(&input, 160, true, &dir, 0);
        let plate = format!("48;2;{}mACME", rgb(THEME.calm.lit));
        assert!(header.contains(&plate), "{moves}: {header:?}");
    }

    // A run judged safe keeps its RISKY lamp dark.
    let dir = run_dir("safe", &run_doc("implement", r#""none""#, "gate"));
    let row = row_of(&input, 160, true, &dir, 1);
    assert!(
        row.contains(&format!("38;2;{}m RISKY ", rgb(THEME.faint))),
        "{row:?}"
    );
}

#[test]
fn a_run_sheds_its_dark_lamp_then_its_stage_then_its_lamps() {
    let input = full_input("shed", &[]);
    let dir = run_dir(
        "shed",
        &run_doc(
            "a status far longer than any stage name",
            r#""none""#,
            "working",
        ),
    );
    let at = |columns| row_of(&input, columns, true, &dir, 1);
    assert_eq!(
        [at(60), at(50), at(40), at(30)].map(|r| strip_ansi(&r)),
        [
            "SHIP  #127 ▸ A STATUS FAR LON           RISKY   WORKING ",
            "SHIP  #127 ▸ A STATUS FAR LON         WORKING ",
            "SHIP  #127 ▸ A STATUS FAR…  WORKING ",
            "SHIP  #127 ▸ A STATU…  WORKING ",
        ]
    );
}

#[test]
fn a_run_never_moves_the_grid_or_passes_the_edge() {
    let input = full_input("run-grid", &[]);
    let dir = run_dir(
        "grid",
        &run_doc(
            "a status far longer than any stage name",
            r#""risky""#,
            "working",
        ),
    );
    for columns in 20..=300 {
        for color in [false, true] {
            let panel = strip_ansi(&draw(&input, &env(columns, color), &dir));
            let row = panel.lines().nth(1).unwrap();
            assert!(row.starts_with("SHIP  #127"), "at {columns}: {row:?}");
            assert!(row.width() <= panel_width(columns), "at {columns}: {row:?}");
        }
    }
}
