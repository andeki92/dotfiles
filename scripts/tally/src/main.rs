use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, Zoned};
use tally::demo::demo;
use tally::history::{self, Day, Source};
use tally::report::trend::{self, By};
use tally::report::{self, print};
use tally::usage::{self, App};
use tally::{Env, Input, cache, draw, limits, theme};

const HELP: &str = "\
usage: tally [--demo]        the history as charts; --demo shows a made-up one
       tally report [...]    the same as text or JSON; --help says how
       tally statusline      Claude Code's status line, from its JSON on stdin
       tally history         bring the history up to date

The charts show what the work cost over time and who did it, what each issue
cost, which calls went to waste, and the plan windows.";

const REPORT_USAGE: &str = "\
usage: tally report [--days N] [--since DATE] [--until DATE]
                    [--by day|week|month] [--project NAME]
                    [--source claude|pi] [--json]

What Claude Code's and pi's work went to: by who did it, project and issue, with
the calls that were refused or failed. The last 14 days unless told otherwise.
DATE is 2026-12-28; --until leaves that day out, so two spans that share a date
don't overlap. --by shows how it changed instead, over the last 8 of them.
--json prints everything, for a program.";

fn main() -> ExitCode {
    let mut args = std::env::args();
    // Settings may still run the status line by the name this had first.
    let first_name = args
        .next()
        .is_some_and(|name| Path::new(&name).file_name() == Some(limits::FIRST_NAME.as_ref()));
    let args: Vec<String> = args.collect();
    let demo = args.iter().any(|a| a == "--demo");
    let result = match args.first().map(String::as_str) {
        Some("report") => report(&args[1..]),
        // What the status line starts once a day.
        Some("history") => history().map(|days| {
            let from = days.first().map_or("none yet", |d| &d.day);
            format!("{} days kept, from {from}\n", days.len())
        }),
        Some("statusline") => {
            status_line(demo);
            return ExitCode::SUCCESS;
        }
        // What the charts were opened with under the first name.
        Some("usage") => usage(demo).map(|()| String::new()),
        _ if first_name => {
            status_line(demo);
            return ExitCode::SUCCESS;
        }
        None | Some("--demo") => usage(demo).map(|()| String::new()),
        Some("-h" | "--help" | "help") => Ok(format!("{HELP}\n")),
        Some(other) => Err(format!("unknown argument {other}\n\n{HELP}")),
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
    let claude = agent_dir("CLAUDE_CONFIG_DIR", ".claude").map(|d| d.join("projects"));
    let pi = agent_dir("PI_CODING_AGENT_DIR", ".pi/agent").map(|d| d.join("sessions"));
    let (Some(claude), Some(pi)) = (claude, pi) else {
        return Err("no home directory to find transcripts in".into());
    };
    Ok(history::update(
        &history::dir(&state),
        [(Source::Claude, claude), (Source::Pi, pi)],
        &TimeZone::system(),
    ))
}

fn report(args: &[String]) -> Result<String, String> {
    let today = Zoned::now().date();
    let (mut days, mut since, mut until) = (14, None, None);
    let (mut project, mut by, mut source, mut json) = (None, None, None, false);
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
            "--source" => {
                let v = value()?;
                let known = Source::parse(v);
                source = Some(known.ok_or(format!("--source takes claude or pi, not {v}"))?);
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
    let mut kept = history()?;
    if let Some(source) = source {
        kept = history::only(&kept, source);
    }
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

fn usage(demo: bool) -> Result<(), String> {
    let (now, tz) = (Timestamp::now().as_second(), TimeZone::system());
    if demo {
        let days = usage::demo::days(now, &tz);
        let app = App::new(days, usage::demo::samples(now), tz, now);
        return usage::run(app, None::<fn() -> (Vec<Day>, Vec<limits::Sample>)>);
    }
    let state = limits::default_dir().ok_or("no home directory to keep a history in")?;
    let app = App::new(
        history::load(&history::dir(&state)),
        limits::load(&state),
        tz,
        now,
    );
    let update = move || (history().unwrap_or_default(), limits::load(&state));
    usage::run(app, Some(update))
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

/// Where an agent keeps its own files: what `variable` says, or else `folder`
/// at home.
fn agent_dir(variable: &str, folder: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(folder)))
}

fn status_line(show: bool) {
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
    if show {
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
