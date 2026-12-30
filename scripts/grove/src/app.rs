//! What the screen shows and what the keys do to it.

use std::collections::HashMap;
use std::time::SystemTime;

use jiff::{Timestamp, Zoned};
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};

use crate::page::{self, Kind, Page, Place, Shown};
use crate::project::Project;
use crate::tasks::{Live, Mark, State, Task, lately};

/// What is left to do outside the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Quit,
    /// Read the tasks again.
    Read,
    /// Read what a task's own page says.
    Body(u32),
    Browse(String),
    Switch(Project),
}

pub struct App {
    pub project: Project,
    /// Those to switch between.
    pub projects: Vec<Project>,
    pub tasks: Vec<Task>,
    /// When the tasks were read.
    pub at: Option<Timestamp>,
    pub reading: bool,
    pub error: Option<String>,
    pub live: Live,
    pub finished: bool,
    pub only: Option<u32>,
    pub page: Page,
    /// The chosen place, by its place on the page.
    pub chosen: usize,
    /// The page's row and column at the top left.
    pub top: usize,
    pub left: usize,
    /// The room for the page: columns and rows.
    pub room: (usize, usize),
    /// The chosen task beside the page, from this line of it on.
    pub detail: Option<usize>,
    pub bodies: HashMap<u32, Result<String, String>>,
    /// The list of projects, with this one chosen.
    pub picking: Option<usize>,
}

impl App {
    pub fn new(project: Project, projects: Vec<Project>) -> Self {
        Self {
            project,
            projects,
            tasks: Vec::new(),
            at: None,
            reading: false,
            error: None,
            live: Live::new(),
            finished: false,
            only: None,
            page: Page::default(),
            chosen: 0,
            top: 0,
            left: 0,
            room: (0, 0),
            detail: None,
            bodies: HashMap::new(),
            picking: None,
        }
    }

    /// No project was chosen yet: there is nothing to show but the question.
    pub fn asks(&self) -> bool {
        self.at.is_none() && !self.reading && self.error.is_none()
    }

    /// Whether some open tasks' epics are still to be read.
    pub fn epics_missing(&self) -> bool {
        let mut tasks = self.tasks.iter();
        tasks.any(|t| t.unsure && t.state == State::Open)
    }

    pub fn place(&self) -> Option<&Place> {
        self.page.places.get(self.chosen)
    }

    pub fn task(&self, number: u32) -> Option<&Task> {
        self.tasks.iter().find(|t| t.number == number)
    }

    /// Takes in what was read. What was chosen stays so.
    pub fn fill(&mut self, tasks: Vec<Task>, at: Timestamp) {
        // A task's text may have changed with it.
        self.bodies.clear();
        (self.tasks, self.at) = (tasks, Some(at));
        self.lay();
    }

    /// Takes in who is at work. Says whether that changed the page.
    pub fn watch(&mut self, live: Live) -> bool {
        let same = live.keys().eq(self.live.keys());
        self.live = live;
        if !same {
            self.lay();
        }
        !same
    }

    pub fn resize(&mut self, room: (usize, usize)) {
        if room.0 != self.room.0 {
            self.room = room;
            self.lay();
        }
        self.room = room;
        self.scroll(0, 0);
    }

    /// Lays the page out anew.
    pub fn lay(&mut self) {
        let was = self.place().map(|p| (p.number, p.y));
        let shown = Shown {
            since: lately(&Zoned::now()),
            finished: self.finished,
            only: self.only,
        };
        self.page = page::build(&self.tasks, &self.live, shown, self.room.0);
        let places = &self.page.places;
        let same = |(number, _)| places.iter().position(|p| p.number == number);
        let near = |(_, y): (u32, usize)| {
            let all = places.iter().enumerate();
            all.min_by_key(|(_, p)| p.y.abs_diff(y)).map(|(i, _)| i)
        };
        // At first, what is most pressing.
        let first = || {
            let tasks = places.iter().enumerate().filter(|t| t.1.kind == Kind::Task);
            tasks.min_by_key(|(_, p)| p.mark).map(|(i, _)| i)
        };
        let chosen = was.map_or_else(first, |w| same(w).or_else(|| near(w)));
        self.chosen = chosen.unwrap_or(0);
        self.reveal();
    }

    /// Whether something on the screen moves by itself.
    pub fn moves(&self) -> bool {
        let seen = self.top..self.top + self.room.1;
        let mut places = self.page.places.iter();
        places.any(|p| p.mark == Mark::Working && seen.contains(&p.y))
    }

    pub fn scroll(&mut self, down: isize, right: isize) {
        let most = |all: usize, room: usize| all.saturating_sub(room);
        self.top = self
            .top
            .saturating_add_signed(down)
            .min(most(self.page.h, self.room.1));
        self.left = self
            .left
            .saturating_add_signed(right)
            .min(most(self.page.w, self.room.0));
    }

    /// Scrolls until the chosen place is in sight, with what is around it.
    fn reveal(&mut self) {
        let Some(p) = self.page.places.get(self.chosen) else {
            return;
        };
        let (w, h) = self.room;
        let end = p.y + p.lines.len();
        // An epic's first task brings its heading along.
        self.top = self.top.min(p.y.saturating_sub(4));
        self.top = self.top.max((end + 2).saturating_sub(h));
        self.left = self.left.min(p.x);
        self.left = self.left.max((p.x + p.w).saturating_sub(w));
        self.scroll(0, 0);
    }

    fn choose(&mut self, place: usize) -> Option<Ask> {
        self.chosen = place;
        self.reveal();
        self.detail.is_some().then(|| self.open())?
    }

    /// Shows the chosen task beside the page.
    fn open(&mut self) -> Option<Ask> {
        self.detail = Some(0);
        let number = self.place()?.number;
        (!self.bodies.contains_key(&number)).then_some(Ask::Body(number))
    }

    /// The nearest place in a direction: `down` and `right` are -1, 0 or 1.
    fn step(&mut self, down: isize, right: isize) -> Option<Ask> {
        let from = self.place()?;
        let (x, y) = (from.x as isize, from.y as isize);
        let all = self.page.places.iter().enumerate();
        let to = all
            .filter_map(|(i, p)| {
                let (dx, dy) = (p.x as isize - x, p.y as isize - y);
                let ahead = dy * down + dx * right;
                // Across, only what is about level counts.
                let level = right == 0 || dy.abs() <= 4;
                // Down, the next row comes first, whatever is below that.
                let far = if right == 0 {
                    (dy.abs(), dx.abs())
                } else {
                    (0, dx.abs() + dy.abs() * 2)
                };
                (ahead > 0 && level).then_some((far, i))
            })
            .min()?;
        self.choose(to.1)
    }

    /// The next epic's heading, or the one before.
    fn epic(&mut self, back: bool) -> Option<Ask> {
        let heads = self.page.places.iter().enumerate();
        let heads = heads.filter(|(_, p)| p.kind == Kind::Epic).map(|(i, _)| i);
        let to = if back {
            heads.rev().find(|i| *i < self.chosen)
        } else {
            heads.into_iter().find(|i| *i > self.chosen)
        }?;
        self.chosen = to;
        self.top = self.page.places[to].y;
        self.choose(to)
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Ask> {
        use ratatui::crossterm::event::KeyModifiers;
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(Ask::Quit);
        }
        if let Some(at) = self.picking {
            return self.pick(at, key.code);
        }
        let screen = self.room.1.saturating_sub(4).max(1) as isize;
        match key.code {
            KeyCode::Char('q') => return Some(Ask::Quit),
            KeyCode::Esc if self.detail.is_some() => self.detail = None,
            KeyCode::Esc if self.only.is_some() => {
                self.only = None;
                self.lay();
            }
            KeyCode::Esc => return Some(Ask::Quit),
            KeyCode::Down | KeyCode::Char('j') => return self.step(1, 0),
            KeyCode::Up | KeyCode::Char('k') => return self.step(-1, 0),
            KeyCode::Right | KeyCode::Char('l') => return self.step(0, 1),
            KeyCode::Left | KeyCode::Char('h') => return self.step(0, -1),
            KeyCode::Tab => return self.epic(false),
            KeyCode::BackTab => return self.epic(true),
            KeyCode::PageDown | KeyCode::PageUp => {
                let by = if key.code == KeyCode::PageDown {
                    screen
                } else {
                    -screen
                };
                match &mut self.detail {
                    Some(line) => *line = line.saturating_add_signed(by),
                    None => self.scroll(by, 0),
                }
            }
            KeyCode::Home | KeyCode::Char('g') => return self.choose(0),
            KeyCode::End | KeyCode::Char('G') => {
                return self.choose(self.page.places.len().saturating_sub(1));
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if self.detail.take().is_none() {
                    return self.open();
                }
            }
            KeyCode::Char('o') => {
                let url = &self.task(self.place()?.number)?.url;
                return url
                    .starts_with("https://")
                    .then(|| Ask::Browse(url.clone()));
            }
            KeyCode::Char('f') => {
                self.finished = !self.finished;
                self.lay();
            }
            KeyCode::Char('e') => {
                self.only = match self.only {
                    Some(_) => None,
                    None => {
                        let p = self.place()?;
                        let own = self.task(p.number).and_then(|t| t.parent);
                        let own = own.unwrap_or(0);
                        Some(if p.kind == Kind::Epic { p.number } else { own })
                    }
                };
                self.top = 0;
                self.lay();
            }
            KeyCode::Char('r') if !self.reading => return Some(Ask::Read),
            KeyCode::Char('p') if !self.projects.is_empty() => {
                let own = self
                    .projects
                    .iter()
                    .position(|p| p.root == self.project.root);
                self.picking = Some(own.unwrap_or(0));
            }
            _ => {}
        }
        None
    }

    fn pick(&mut self, at: usize, key: KeyCode) -> Option<Ask> {
        let last = self.projects.len().saturating_sub(1);
        match key {
            KeyCode::Down | KeyCode::Char('j') => self.picking = Some((at + 1).min(last)),
            KeyCode::Up | KeyCode::Char('k') => self.picking = Some(at.saturating_sub(1)),
            KeyCode::Enter => {
                self.picking = None;
                return self.projects.get(at).cloned().map(Ask::Switch);
            }
            KeyCode::Esc | KeyCode::Char('q' | 'p') if self.asks() => return Some(Ask::Quit),
            KeyCode::Esc | KeyCode::Char('q' | 'p') => self.picking = None,
            _ => {}
        }
        None
    }

    /// `at` is where the page starts on the screen.
    pub fn mouse(&mut self, event: MouseEvent, at: (usize, usize)) -> Option<Ask> {
        match event.kind {
            MouseEventKind::ScrollDown => self.scroll(3, 0),
            MouseEventKind::ScrollUp => self.scroll(-3, 0),
            MouseEventKind::ScrollRight => self.scroll(0, 6),
            MouseEventKind::ScrollLeft => self.scroll(0, -6),
            MouseEventKind::Down(MouseButton::Left) if self.picking.is_none() => {
                let x = usize::from(event.column).checked_sub(at.0)? + self.left;
                let y = usize::from(event.row).checked_sub(at.1)? + self.top;
                let within = |p: &Place| {
                    (p.x..p.x + p.w).contains(&x) && (p.y..p.y + p.lines.len()).contains(&y)
                };
                let to = self.page.places.iter().position(within)?;
                if to == self.chosen {
                    return self.open();
                }
                return self.choose(to);
            }
            _ => {}
        }
        None
    }

    /// How long ago a session last wrote about `number`, in minutes.
    pub fn wrote(&self, number: u32) -> Option<u64> {
        let when = self.live.get(&number)?;
        let ago = SystemTime::now().duration_since(*when).unwrap_or_default();
        Some(ago.as_secs() / 60)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::demo;

    pub fn demo() -> App {
        let project = Project {
            label: "orchard".into(),
            root: "/work/orchard".into(),
        };
        let mut app = App::new(project.clone(), vec![project]);
        app.live = demo::live(SystemTime::now());
        app.resize((150, 40));
        app.fill(demo::tasks(Timestamp::now()), Timestamp::now());
        app
    }

    fn press(app: &mut App, code: KeyCode) -> Option<Ask> {
        app.key(KeyEvent::from(code))
    }

    #[test]
    fn the_arrows_follow_the_drawing() {
        let mut app = demo();
        let number = |app: &App| app.place().unwrap().number;
        assert_eq!(number(&app), 103, "what is being worked on");
        press(&mut app, KeyCode::Left);
        assert_eq!(number(&app), 102);
        press(&mut app, KeyCode::Up);
        assert_eq!(number(&app), 101);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(number(&app), 104);
        press(&mut app, KeyCode::Char('g'));
        assert_eq!(press(&mut app, KeyCode::Up), None);
        press(&mut app, KeyCode::Char('G'));
        assert_eq!(number(&app), 140);
        assert!(app.top > 0, "scrolled to it");
    }

    #[test]
    fn what_is_chosen_stays_when_the_page_is_read_again() {
        let mut app = demo();
        let places = &app.page.places;
        app.chosen = places.iter().position(|p| p.number == 113).unwrap();
        let mut tasks = app.tasks.clone();
        tasks.retain(|t| t.number != 101);
        app.fill(tasks, Timestamp::now());
        assert_eq!(app.place().unwrap().number, 113);
        let mut tasks = app.tasks.clone();
        tasks.retain(|t| t.number != 113);
        app.fill(tasks, Timestamp::now());
        assert!(app.place().is_some(), "something near it");
    }

    #[test]
    fn a_task_is_read_once_when_it_is_opened() {
        let mut app = demo();
        assert_eq!(press(&mut app, KeyCode::Enter), Some(Ask::Body(103)));
        app.bodies.insert(103, Ok("text".into()));
        assert_eq!(press(&mut app, KeyCode::Left), Some(Ask::Body(102)));
        assert_eq!(press(&mut app, KeyCode::Right), None);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.detail, None);
        assert_eq!(press(&mut app, KeyCode::Down), None);
        assert_eq!(press(&mut app, KeyCode::Esc), Some(Ask::Quit));
    }

    #[test]
    fn one_epic_can_be_shown_alone() {
        let mut app = demo();
        press(&mut app, KeyCode::Char('e'));
        assert_eq!(app.only, Some(100));
        let epics = app.page.places.iter().filter(|p| p.kind == Kind::Epic);
        assert_eq!(epics.count(), 1);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.only, None);
    }

    #[test]
    fn another_project_is_chosen_from_the_list() {
        let project = |label: &str| Project {
            label: label.into(),
            root: format!("/work/{label}").into(),
        };
        let all = vec![project("orchard"), project("wall")];
        let mut app = App::new(all[0].clone(), all.clone());
        app.picking = Some(0);
        assert_eq!(
            press(&mut app, KeyCode::Esc),
            Some(Ask::Quit),
            "nothing to go back to"
        );
        press(&mut app, KeyCode::Down);
        let ask = press(&mut app, KeyCode::Enter);
        assert_eq!(ask, Some(Ask::Switch(all[1].clone())));

        app = demo();
        press(&mut app, KeyCode::Char('p'));
        assert_eq!(press(&mut app, KeyCode::Esc), None);
        assert_eq!(app.picking, None);
    }

    #[test]
    fn only_a_web_page_is_opened() {
        let mut app = demo();
        let url = "https://example.com/issues/103".to_owned();
        assert_eq!(press(&mut app, KeyCode::Char('o')), Some(Ask::Browse(url)));
        let at = app.tasks.iter().position(|t| t.number == 103).unwrap();
        app.tasks[at].url = "file:///etc/passwd".into();
        assert_eq!(press(&mut app, KeyCode::Char('o')), None);
    }
}
