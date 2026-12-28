use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use claude_statusline::demo::demo;
use claude_statusline::history::{self, Day};
use claude_statusline::report::trend::{self, By};
use claude_statusline::report::{self, print};
use claude_statusline::usage::{self, App};
use claude_statusline::{Env, Input, cache, draw, limits, theme};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, Zoned};

const REPORT_USAGE: &str = "\
usage: claude-statusline report [--days N] [--since DATE] [--until DATE]
                                [--by day|week|month] [--project NAME] [--json]

What Claude Code's work went to: by who did it, project and issue, with the
calls that were refused or failed. The last 14 days unless told otherwise.
DATE is 2026-12-28; --until leaves that day out, so two spans that share a date
don't overlap. --by shows how it changed instead, over the last 8 of them.
--json prints everything, for a program.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("report") => report(&args[1..]),
        Some("usage") => usage(&args[1..]).map(|()| String::new()),
        // What the status line starts once a day.
        Some("history") => history().map(|days| {
            let from = days.first().map_or("none yet", |d| &d.day);
            format!("{} days kept, from {from}\n", days.len())
        }),
        _ => {
            status_line();
            return ExitCode::SUCCESS;
        }
    };
    match result {
        Ok(text) => {
            // A reader that stops early, such as head, is no error.
            let _ = std::io::stdout().write_all(text.as_bytes());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

/// The history, brought up to date.
fn history() -> Result<Vec<Day>, String> {
    let state = limits::default_dir().ok_or("no home directory to keep a history in")?;
    let root = transcripts().ok_or("no home directory to find Claude Code's transcripts in")?;
    Ok(history::update(
        &history::dir(&state),
        &root,
        &TimeZone::system(),
    ))
}

fn report(args: &[String]) -> Result<String, String> {
    let today = Zoned::now().date();
    let (mut days, mut since, mut until) = (14, None, None);
    let (mut project, mut by, mut json) = (None, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or(format!("{arg} needs a value\n\n{REPORT_USAGE}"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(format!("{REPORT_USAGE}\n")),
            "--json" => json = true,
            "--project" => project = Some(value()?.clone()),
            "--since" => since = Some(date(value()?)?),
            "--until" => until = Some(date(value()?)?),
            "--by" => {
                let v = value()?;
                by = Some(By::parse(v).ok_or(format!("--by takes day, week or month, not {v}"))?);
            }
            "--days" => {
                let v = value()?;
                days = v
                    .parse::<i64>()
                    .ok()
                    .filter(|d| (1..=3660).contains(d))
                    .ok_or(format!("--days takes a number of days, not {v}"))?;
            }
            _ => return Err(format!("unknown argument {arg}\n\n{REPORT_USAGE}")),
        }
    }
    let kept = history()?;
    let project = project.as_deref();
    if let Some(by) = by {
        let trends = trend::trends(&kept, by, 8, today, project);
        return if json {
            to_json(&trends)
        } else {
            Ok(print::trends(&trends))
        };
    }
    let through = until.map_or(Ok(today), |d| d.yesterday().map_err(|e| e.to_string()))?;
    let from = match since {
        Some(d) => d,
        None => through
            .checked_sub((days - 1).days())
            .map_err(|e| e.to_string())?,
    };
    if from > through {
        return Err("--since must be before --until".into());
    }
    let samples = limits::default_dir()
        .map(|d| limits::load(&d))
        .unwrap_or_default();
    let tz = TimeZone::system();
    let span = (&*from.to_string(), &*through.to_string());
    let report = report::build(&kept, &samples, span, project, &tz);
    if json {
        to_json(&report)
    } else {
        Ok(print::text(&report, &tz))
    }
}

const USAGE_USAGE: &str = "\
usage: claude-statusline usage [--demo]

The history as charts: what the work cost over time and who did it, what each
issue cost, which calls went to waste, and the plan windows. --demo shows a
made-up one.";

fn usage(args: &[String]) -> Result<(), String> {
    let (now, tz) = (Timestamp::now().as_second(), TimeZone::system());
    let state = limits::default_dir().ok_or("no home directory to keep a history in")?;
    match args.first().map(String::as_str) {
        None => {
            let app = App::new(
                history::load(&history::dir(&state)),
                limits::load(&state),
                tz,
                now,
            );
            let update = move || (history().unwrap_or_default(), limits::load(&state));
            usage::run(app, Some(update))
        }
        Some("--demo") => {
            let days = usage::demo::days(now, &tz);
            let app = App::new(days, usage::demo::samples(now), tz, now);
            usage::run(app, None::<fn() -> (Vec<Day>, Vec<limits::Sample>)>)
        }
        Some("-h" | "--help") => {
            println!("{USAGE_USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown argument {other}\n\n{USAGE_USAGE}")),
    }
}

fn to_json(what: &impl serde::Serialize) -> Result<String, String> {
    serde_json::to_string_pretty(what)
        .map(|s| s + "\n")
        .map_err(|e| e.to_string())
}

fn date(s: &str) -> Result<Date, String> {
    s.parse()
        .map_err(|_| format!("{s} is no date like 2026-12-28"))
}

fn transcripts() -> Option<PathBuf> {
    let home = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".claude")))?;
    Some(home.join("projects"))
}

fn status_line() {
    let env = Env {
        columns: columns(),
        now: Timestamp::now(),
        tz: TimeZone::system(),
        color: std::env::var_os("NO_COLOR").is_none(),
        theme: std::env::var("CLAUDE_STATUSLINE_THEME")
            .ok()
            .and_then(|name| theme::by_name(&name))
            .unwrap_or(theme::DEFAULT),
    };
    if std::env::args().any(|a| a == "--demo") {
        println!("{}", demo(&env));
        return;
    }

    let mut json = String::new();
    // A status line has nowhere to report an error but itself, so a bad read
    // or bad JSON still draws a panel, from whatever parsed.
    let _ = std::io::stdin().read_to_string(&mut json);
    let input = Input::parse(&json).unwrap_or_default();
    println!("{}", draw(&input, &env, &cache::default_dir()));
    if let Some(dir) = limits::default_dir() {
        limits::record(input.rate_limits.as_ref(), &dir, env.now.as_second());
        history::refresh(&dir);
    }
}

/// Claude Code captures stdout and passes the width in `COLUMNS`. Run by
/// hand, as `--demo` is, a shell rarely exports `COLUMNS`, so ask the
/// terminal.
fn columns() -> usize {
    if let Some(c) = std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()) {
        return c;
    }
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: TIOCGWINSZ writes a `winsize` through the pointer and nothing
    // else; on failure it writes nothing and the zeroed struct stands.
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0;
    if ok && size.ws_col > 0 {
        size.ws_col as usize
    } else {
        80
    }
}
