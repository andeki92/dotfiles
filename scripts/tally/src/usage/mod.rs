//! `tally`: the history as charts, to look around in.
//!
//! [`App`] is what is being looked at, [`views`] draws it, and [`run`] is the
//! loop between the two and the keys.

pub mod burnup;
pub mod canvas;
pub mod charts;
pub mod counts;
pub mod demo;
pub mod screen;
pub mod term;
pub mod views;

use std::sync::mpsc;
use std::time::{Duration, Instant};

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

use crate::history::{self, Day, Source};
use crate::limits::Sample;
use crate::report::scan::Outcome;
use crate::report::trend::{By, Metric, Of};
use counts::Counts;
use screen::{Held, Rect};
use term::{Key, Term};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Overview,
    Trends,
    Issues,
    Wasted,
    Limits,
}

impl View {
    pub const ALL: [(View, &str); 5] = [
        (View::Overview, "Overview"),
        (View::Trends, "Trends"),
        (View::Issues, "Issues"),
        (View::Wasted, "Wasted"),
        (View::Limits, "Limits"),
    ];
}

/// What the overview and the trends are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Model,
    Who,
    Project,
    Source,
}

impl Group {
    fn next(self) -> Self {
        match self {
            Group::Model => Group::Who,
            Group::Who => Group::Project,
            Group::Project => Group::Source,
            Group::Source => Group::Model,
        }
    }

    /// What to count for it, and what it is called.
    pub fn of(self) -> (Of, &'static str) {
        match self {
            Group::Model => (Of::Model, "Models"),
            Group::Who => (Of::Who, "Who did the work"),
            Group::Project => (Of::Project, "Projects"),
            Group::Source => (Of::Source, "Claude Code and pi"),
        }
    }

    /// `name` as there is room for it: every model would else start alike.
    pub fn short(self, name: &str) -> &str {
        match self {
            Group::Model => name.strip_prefix("claude-").unwrap_or(name),
            _ => name,
        }
    }
}

/// What a click on a part of the screen does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    View(View),
    Period(usize),
    Row(usize),
}

pub struct App {
    /// The days, and those with only the work looked at. Both are changed by
    /// `fill` alone, since `counts` are of them.
    all: Vec<Day>,
    days: Vec<Day>,
    counts: Counts,
    pub source: Option<Source>,
    pub samples: Vec<Sample>,
    pub tz: TimeZone,
    /// Seconds since the epoch.
    pub now: i64,
    pub view: View,
    pub by: By,
    pub group: Group,
    pub metric: Metric,
    pub outcome: Outcome,
    pub project: Option<String>,
    /// How many periods back from the current one the cursor is.
    pub back: usize,
    pub row: usize,
    /// Whether transcripts are being read.
    pub reading: bool,
    /// Said at the bottom until the next key.
    pub said: Option<String>,
    /// Where a click goes, from the last drawing.
    pub hits: Vec<(Rect, Hit)>,
    /// The rows and periods there were in it.
    pub rows: usize,
    pub periods: usize,
    /// The table as Markdown, to be copied.
    pub table: String,
    /// The name on the chosen row, kept when the rows are sorted again.
    pub chosen: Option<String>,
}

impl App {
    pub fn new(days: Vec<Day>, samples: Vec<Sample>, tz: TimeZone, now: i64) -> Self {
        Self {
            days: days.clone(),
            all: days,
            counts: Counts::default(),
            source: None,
            samples,
            tz,
            now,
            view: View::Overview,
            by: By::Week,
            group: Group::Model,
            metric: Metric::Cost,
            outcome: Outcome::Refused,
            project: None,
            // The last that is over: only that compares with the one before.
            back: 1,
            row: 0,
            reading: false,
            said: None,
            hits: Vec::new(),
            rows: 0,
            periods: 0,
            table: String::new(),
            chosen: None,
        }
    }

    /// Takes in `days`, and keeps to the source looked at.
    fn fill(&mut self, days: Vec<Day>) {
        self.days = match self.source {
            Some(source) => history::only(&days, source),
            None => days.clone(),
        };
        self.all = days;
        self.counts = Counts::default();
    }

    pub fn today(&self) -> Date {
        Timestamp::from_second(self.now)
            .map(|t| t.to_zoned(self.tz.clone()).date())
            .unwrap_or_default()
    }

    /// How many periods are shown.
    pub fn count(&self) -> usize {
        match self.by {
            By::Day => 35,
            By::Week => 18,
            By::Month => 13,
        }
    }

    /// The projects, the dearest in the periods shown first.
    fn projects(&self) -> Vec<String> {
        use crate::report::trend::{periods, series};
        let shown = periods(self.by, self.count(), &self.days, self.today());
        let of = series(&self.days, &shown, Of::Project, None);
        of.into_iter().take(12).map(|s| s.name).collect()
    }

    fn go(&mut self, view: View) {
        if self.view != view {
            (self.view, self.row, self.chosen) = (view, 0, None);
        }
    }

    /// Does what `key` asks. `false` when that is to leave.
    pub fn press(&mut self, key: Key) -> bool {
        self.said = None;
        let last = self.rows.saturating_sub(1);
        let oldest = self.periods.saturating_sub(1);
        match key {
            Key::Char('q') | Key::Esc => return false,
            Key::Char(c @ '1'..='5') => self.go(View::ALL[c as usize - '1' as usize].0),
            Key::Tab | Key::BackTab => {
                let n = View::ALL.len();
                let step = if key == Key::Tab { 1 } else { n - 1 };
                self.go(View::ALL[(self.view as usize + step) % n].0);
            }
            Key::Left | Key::Char('h') => self.back = (self.back + 1).min(oldest),
            Key::Right | Key::Char('l') => self.back = self.back.saturating_sub(1),
            Key::Home => self.back = oldest,
            Key::End => self.back = 0,
            Key::Down | Key::Char('j') => self.choose((self.row + 1).min(last)),
            Key::Up | Key::Char('k') => self.choose(self.row.saturating_sub(1)),
            Key::PageDown => self.choose((self.row + 10).min(last)),
            Key::PageUp => self.choose(self.row.saturating_sub(10)),
            Key::Char('b') => {
                self.by = match self.by {
                    By::Day => By::Week,
                    By::Week => By::Month,
                    By::Month => By::Day,
                };
                self.back = 1;
            }
            Key::Char('g') => {
                match self.view {
                    View::Wasted => {
                        self.outcome = match self.outcome {
                            Outcome::Refused => Outcome::Failed,
                            Outcome::Failed => Outcome::Check,
                            Outcome::Check | Outcome::Answer => Outcome::Refused,
                        }
                    }
                    View::Overview | View::Trends => self.group = self.group.next(),
                    _ => return true,
                }
                self.choose(0);
            }
            Key::Char('m') if self.view == View::Trends => {
                self.metric = match self.metric {
                    Metric::Cost => Metric::Each,
                    Metric::Each => Metric::Runs,
                    Metric::Runs => Metric::Calls,
                    Metric::Calls => Metric::Cached,
                    Metric::Cached => Metric::Cost,
                };
            }
            Key::Char(c @ ('p' | 'P')) => {
                let all = self.projects();
                // The place after the last stands for every project.
                let at = match &self.project {
                    Some(p) => all.iter().position(|q| q == p).unwrap_or(all.len()),
                    None => all.len(),
                };
                let n = all.len() + 1;
                let next = (at + if c == 'p' { 1 } else { n - 1 }) % n;
                self.project = all.get(next).cloned();
                self.choose(0);
            }
            Key::Char('a') => {
                self.project = None;
                self.choose(0);
            }
            Key::Enter if self.view == View::Overview => {
                let row = self.chosen.clone();
                self.metric = Metric::Cost;
                self.go(View::Trends);
                self.chosen = row;
            }
            // The plan's windows are Claude's whatever is looked at.
            Key::Char('s') if self.view != View::Limits => {
                self.source = match self.source {
                    None => Some(Source::Claude),
                    Some(Source::Claude) => Some(Source::Pi),
                    Some(Source::Pi) => None,
                };
                let all = std::mem::take(&mut self.all);
                self.fill(all);
                self.row = 0;
            }
            Key::Char('y') => {
                self.said = Some(if copy(&self.table) {
                    "copied the table as Markdown".into()
                } else {
                    "nothing here to copy with".into()
                });
            }
            Key::Click(x, y) => {
                let hit = self.hits.iter().find(|(r, _)| r.holds(x, y));
                match hit.map(|h| h.1) {
                    Some(Hit::View(v)) => self.go(v),
                    Some(Hit::Period(i)) => self.back = oldest.saturating_sub(i),
                    Some(Hit::Row(i)) => self.choose(i),
                    None => {}
                }
            }
            _ => {}
        }
        true
    }

    fn choose(&mut self, row: usize) {
        (self.row, self.chosen) = (row, None);
    }
}

/// Puts `text` on the clipboard.
fn copy(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let tools: [&[&str]; 3] = [&["pbcopy"], &["wl-copy"], &["clip.exe"]];
    tools.iter().any(|tool| {
        let child = Command::new(tool[0])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return false };
        let sent = child
            .stdin
            .take()
            .is_some_and(|mut i| i.write_all(text.as_bytes()).is_ok());
        child.wait().is_ok_and(|s| s.success()) && sent
    })
}

/// How often the transcripts are read again while the screen is open.
const EVERY: Duration = Duration::from_secs(300);

/// Keys closer together than this get sketches of the charts: a terminal takes
/// in whole ones about as fast as this, and what it hasn't yet piles up.
const HURRY: Duration = Duration::from_millis(250);

/// How long the keys rest before a sketch is drawn whole.
const REST: Duration = Duration::from_millis(150);

/// Shows `app` until it is left. `update` reads what is new; it takes a
/// moment, so it runs beside the screen.
pub fn run(
    mut app: App,
    update: Option<impl Fn() -> (Vec<Day>, Vec<Sample>) + Send + Sync + 'static>,
) -> Result<(), String> {
    let term = Term::open().ok_or("usage needs a terminal")?;
    let pictures = canvas::supported();
    let update = update.map(std::sync::Arc::new);
    let (send, receive) = mpsc::channel();
    let start = |app: &mut App| {
        if let Some(update) = update.clone() {
            app.reading = true;
            let send = send.clone();
            std::thread::spawn(move || send.send(update()));
        }
    };
    start(&mut app);
    let mut read = Instant::now();
    let mut held = Held::default();
    let mut drawn = None;
    // Whether a key asked for this frame, when the last such was out, and
    // whether this key came right after.
    let (mut pressed, mut answered, mut hurry) = (false, None::<Instant>, false);
    loop {
        let (cols, rows, cell) = term.size();
        // A new size may have cleared what the terminal held, and a refresh
        // is to put right whatever else did.
        let mut out = String::new();
        if drawn != Some((cols, rows, cell)) {
            out = screen::delete_all() + "\x1b[2J";
            held = Held::default();
        }
        let screen = views::draw(&mut app, cols, rows, cell.filter(|_| pictures));
        out.push_str(&if hurry {
            held.sketch(&screen)
        } else {
            held.show(&screen)
        });
        // Of a frame cut short nobody knows what arrived: all of it goes out
        // again.
        drawn = term::print(&out).then_some((cols, rows, cell));
        if pressed {
            answered = Some(Instant::now());
        }
        loop {
            let wait = if held.rough() {
                REST
            } else {
                Duration::from_millis(200)
            };
            let Some(keys) = term.keys(wait) else {
                return Ok(());
            };
            let refresh = keys.contains(&Key::Char('r'));
            if refresh {
                drawn = None;
            }
            let again = refresh || read.elapsed() > EVERY;
            if again && !app.reading {
                start(&mut app);
                read = Instant::now();
            }
            pressed = !keys.is_empty();
            hurry = pressed && answered.is_some_and(|t| t.elapsed() < HURRY);
            let mut stir = again || pressed || held.rough();
            for key in keys {
                if !app.press(key) {
                    return Ok(());
                }
            }
            if let Ok((days, samples)) = receive.try_recv() {
                app.fill(days);
                (app.samples, app.reading) = (samples, false);
                app.now = Zoned::now().timestamp().as_second();
                stir = true;
            }
            if stir || drawn != Some(term.size()) {
                break;
            }
        }
    }
}
