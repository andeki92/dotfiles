use std::io::{Read, Write};

use std::path::PathBuf;
use std::process::ExitCode;

use claude_statusline::demo::demo;
use claude_statusline::report::{self, Span};
use claude_statusline::{Env, Input, cache, draw, limits, theme};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

const REPORT_USAGE: &str = "\
usage: claude-statusline report [--days N] [--since DATE] [--until DATE]
                                [--project NAME] [--json]

What Claude Code's work went to, from its transcripts: by who did it, project
and issue, with the calls that were refused or failed. The last 14 days unless
told otherwise. DATE is 2026-12-28; --until leaves that day out, so two spans
that share a date don't overlap. --json prints everything, for a program.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "report") {
        return match report(&args[1..]) {
            Ok(text) => {
                // A reader that stops early, such as head, is no error.
                let _ = std::io::stdout().write_all(text.as_bytes());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(2)
            }
        };
    }
    status_line();
    ExitCode::SUCCESS
}

fn report(args: &[String]) -> Result<String, String> {
    let (now, tz) = (Timestamp::now(), TimeZone::system());
    let (mut days, mut since, mut until, mut project, mut json) = (14, None, None, None, false);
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
            "--since" => since = Some(date(value()?, &tz)?),
            "--until" => until = Some(date(value()?, &tz)?),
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
    let to = until.unwrap_or(now.as_second() + 1);
    let span = Span {
        from: since.unwrap_or_else(|| back(to, days)),
        to,
    };
    if span.from >= span.to {
        return Err("--since must be before --until".into());
    }
    let root = transcripts().ok_or("no home directory to find Claude Code's transcripts in")?;
    if !root.is_dir() {
        return Err(format!("no transcripts at {}", root.display()));
    }
    let samples = limits::default_dir()
        .map(|d| limits::load(&d))
        .unwrap_or_default();
    let report = report::build(
        report::collect(&root, span),
        &samples,
        span,
        project.as_deref(),
        now.as_second(),
        &tz,
    );
    if json {
        return serde_json::to_string_pretty(&report)
            .map(|s| s + "\n")
            .map_err(|e| e.to_string());
    }
    Ok(report::print::text(&report, &tz))
}

fn back(to: i64, days: i64) -> i64 {
    Timestamp::from_second(to)
        .ok()
        .and_then(|t| t.checked_sub((days * 24).hours()).ok())
        .map_or(0, Timestamp::as_second)
}

/// The start of a day, here.
fn date(s: &str, tz: &TimeZone) -> Result<i64, String> {
    s.parse::<Date>()
        .and_then(|d| d.to_zoned(tz.clone()))
        .map(|z| z.timestamp().as_second())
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
