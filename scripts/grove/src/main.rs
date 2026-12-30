//! A project's tasks as a tree: what waits for what, what can be started, and
//! what somebody is at right now.

mod app;
mod demo;
mod forge;
mod graph;
mod live;
mod page;
mod project;
mod tasks;
mod text;
mod ui;

use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant, SystemTime};

use jiff::Timestamp;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind,
};
use ratatui::crossterm::execute;

use crate::app::{App, Ask};
use crate::project::Project;
use crate::tasks::{Live, Task};

const USAGE: &str = "usage: grove [--project LABEL=DIR]... [DIR]
       grove --demo

Shows the tasks of the project DIR is in, or else the folder it is run in, as
a tree. --project names another to switch to with p; it can be repeated.";

/// How often the tasks are read while the screen is open.
const EVERY: Duration = Duration::from_secs(5 * 60);

/// A kept copy this fresh is not read again on opening.
const FRESH: i64 = 30;

/// How often the sessions' logs are looked at.
const LOOK: Duration = Duration::from_secs(10);

/// Between two frames while something moves, and while nothing does.
const FRAME: Duration = Duration::from_millis(100);
const STILL: Duration = Duration::from_secs(1);

/// What a thread beside the screen has read, and for which project.
enum News {
    Tasks(Result<Vec<Task>, String>),
    /// Those there are so far.
    Early(Vec<Task>),
    Live(Live),
    Body(u32, Result<String, String>),
}

fn main() -> ExitCode {
    match args().and_then(|(app, demo)| run(app, demo).map_err(|e| e.to_string())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("grove: {e}");
            ExitCode::FAILURE
        }
    }
}

fn args() -> Result<(App, bool), String> {
    let mut args = std::env::args_os().skip(1);
    let (mut dir, mut projects) = (None, Vec::new());
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            Some("--demo") => {
                let project = Project {
                    label: "smallholding".into(),
                    root: PathBuf::new(),
                };
                return Ok((App::new(project, Vec::new()), true));
            }
            Some("--project") => {
                let value = args.next().ok_or("--project takes LABEL=DIR")?;
                let value = value.to_string_lossy().into_owned();
                let (label, dir) = value.split_once('=').ok_or("--project takes LABEL=DIR")?;
                // One that isn't on this machine is left out.
                projects.extend(Project::of(dir.as_ref()).map(|p| Project {
                    label: label.to_owned(),
                    ..p
                }));
            }
            Some(a) if a.starts_with('-') => {
                return Err(format!("unknown argument {a}\n\n{USAGE}"));
            }
            _ => dir = Some(PathBuf::from(arg)),
        }
    }
    let here = || std::env::current_dir().map_err(|e| e.to_string());
    let dir = dir.map_or_else(here, Ok)?;
    let own = Project::of(&dir);
    let known = |p: Project| {
        projects
            .iter()
            .find(|k| k.root == p.root)
            .cloned()
            .unwrap_or(p)
    };
    match own.map(known) {
        Some(own) => {
            // One that isn't listed can be switched back to.
            if !projects.is_empty() && !projects.contains(&own) {
                projects.insert(0, own.clone());
            }
            Ok((App::new(own, projects), false))
        }
        // Not in a project: choose one.
        None => {
            let first = projects.first().cloned();
            let first = first.ok_or(format!("{} is in no git repository", dir.display()))?;
            let mut app = App::new(first, projects);
            app.picking = Some(0);
            Ok((app, false))
        }
    }
}

fn run(mut app: App, demo: bool) -> std::io::Result<()> {
    urgent();
    let mut terminal = ratatui::init();
    // Whatever ends the program, the terminal gets its mouse back.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
        hook(info);
    }));
    execute!(std::io::stdout(), EnableMouseCapture)?;
    let done = screen(&mut terminal, &mut app, demo);
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
    ratatui::restore();
    done
}

fn screen(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    demo: bool,
) -> std::io::Result<()> {
    let (send, news) = mpsc::channel();
    let opened = Instant::now();
    let size = terminal.size()?;
    app.resize(ui::room(size.width, size.height));
    if demo {
        app.live = demo::live(SystemTime::now());
        app.fill(demo::tasks(Timestamp::now()), Timestamp::now());
    } else if app.picking.is_none() {
        start(app, &send);
    }
    let (mut read, mut looked) = (Instant::now(), Instant::now());
    loop {
        let size = terminal.size()?;
        app.resize(ui::room(size.width, size.height));
        terminal.draw(|f| ui::draw(f, app, opened.elapsed().as_millis()))?;

        // Until a key, news, or the next frame.
        let wait = if app.moves() { FRAME } else { STILL };
        let until = Instant::now() + wait;
        let mut asks = Vec::new();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if event::poll(left.min(FRAME))? {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => asks.extend(app.key(k)),
                    Event::Mouse(m) => asks.extend(app.mouse(m, ui::AT)),
                    _ => {}
                }
                // What else is there already goes into the same frame.
                if !event::poll(Duration::ZERO)? {
                    break;
                }
                continue;
            }
            if let Ok((root, news)) = news.try_recv() {
                if root == app.project.root {
                    take(app, news);
                }
                break;
            }
            if left.is_zero() {
                break;
            }
        }
        for ask in asks {
            match ask {
                Ask::Quit => return Ok(()),
                Ask::Browse(url) => browse(&url),
                Ask::Body(number) if demo => {
                    app.bodies.insert(number, Ok(demo::BODY.into()));
                }
                Ask::Body(number) => beside(app, &send, move |p| {
                    let body = forge::detail(p, number).map(|d| d.body);
                    News::Body(number, body)
                }),
                Ask::Read if demo => {}
                Ask::Read => {
                    fetch(app, &send);
                    read = Instant::now();
                }
                Ask::Switch(project) => {
                    let projects = std::mem::take(&mut app.projects);
                    let room = app.room;
                    *app = App::new(project, projects);
                    app.resize(room);
                    start(app, &send);
                    read = Instant::now();
                }
            }
        }
        if demo || app.asks() {
            continue;
        }
        if read.elapsed() > EVERY && !app.reading {
            fetch(app, &send);
            read = Instant::now();
        }
        if looked.elapsed() > LOOK {
            look(app, &send);
            looked = Instant::now();
        }
    }
}

fn take(app: &mut App, news: News) {
    match news {
        News::Tasks(Ok(tasks)) => {
            (app.reading, app.error) = (false, None);
            app.fill(tasks, Timestamp::now());
        }
        News::Early(tasks) => app.fill(tasks, Timestamp::now()),
        News::Tasks(Err(e)) => (app.reading, app.error) = (false, Some(e)),
        News::Live(live) => {
            app.watch(live);
        }
        News::Body(number, body) => {
            app.bodies.insert(number, body);
        }
    }
}

type Post = Sender<(PathBuf, News)>;

/// Does `work` for the project beside the screen.
fn beside(app: &App, send: &Post, work: impl FnOnce(&Project) -> News + Send + 'static) {
    let (project, send) = (app.project.clone(), send.clone());
    std::thread::spawn(move || {
        let news = work(&project);
        let _ = send.send((project.root, news));
    });
}

/// Shows the project's kept copy, and sees to a new one.
fn start(app: &mut App, send: &Post) {
    let kept = forge::state().and_then(|s| forge::load(&s, &app.project));
    // First, so what is being worked on is so from the first frame.
    if let Some(logs) = live::logs() {
        app.live = live::read(&logs, &app.project, SystemTime::now());
    }
    let fresh = kept.is_some_and(|k| {
        app.fill(k.tasks, k.at);
        // Not one that was left halfway.
        let whole = !app.epics_missing();
        whole && Timestamp::now().as_second() - k.at.as_second() < FRESH
    });
    if !fresh {
        fetch(app, send);
    }
}

fn fetch(app: &mut App, send: &Post) {
    app.reading = true;
    let before = forge::Copy {
        at: app.at.unwrap_or(Timestamp::UNIX_EPOCH),
        tasks: app.tasks.clone(),
    };
    let early = send.clone();
    beside(app, send, move |p| {
        let keep = |tasks: &[Task]| {
            let copy = forge::Copy {
                at: Timestamp::now(),
                tasks: tasks.to_vec(),
            };
            // Without it the page only opens empty.
            let _ = forge::state().map(|s| forge::save(&s, p, &copy));
        };
        let tasks = forge::list(p, &before, |tasks| {
            keep(tasks);
            let _ = early.send((p.root.clone(), News::Early(tasks.to_vec())));
        });
        if let Ok(tasks) = &tasks {
            keep(tasks);
        }
        News::Tasks(tasks)
    });
}

fn look(app: &App, send: &Post) {
    if let Some(logs) = live::logs() {
        beside(app, send, move |p| {
            News::Live(live::read(&logs, p, SystemTime::now()))
        });
    }
}

fn browse(url: &str) {
    let open = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut open = Command::new(open);
    open.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = open.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// Runs this thread ahead of work nobody is watching: on a Mac full of builds
/// the keys would wait in line behind them. Only a Mac has this; where it is
/// refused, the thread runs as it did.
fn urgent() {
    // SAFETY: changes this thread alone, and 0 is a valid offset.
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}
