//! The screen: a line on top, the page, the keys below, and the chosen task
//! beside it.

use jiff::Timestamp;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::graph::HANG;
use crate::page::{EPIC, Kind, Place, sign, word};
use crate::tasks::{Blocker, Mark, Task};
use crate::text::{cut, wrap};

type Rgb = (u8, u8, u8);

const TEXT: Rgb = (0xd6, 0xd8, 0xe0);
const GREY: Rgb = (0x8e, 0x91, 0x9c);
const FAINT: Rgb = (0x5c, 0x60, 0x6e);
const TRACK: Rgb = (0x2c, 0x31, 0x3c);
const GREEN: Rgb = (0x87, 0xd7, 0x87);
const TEAL: Rgb = (0x5f, 0xd7, 0xd7);
const AMBER: Rgb = (0xff, 0xd7, 0x5f);
const PINK: Rgb = (0xff, 0x87, 0xd7);
const BLUE: Rgb = (0x87, 0xaf, 0xff);
const RED: Rgb = (0xff, 0x5f, 0x5f);
const WHITE: Rgb = (0xff, 0xff, 0xff);

/// Where the page starts on the screen.
pub const AT: (usize, usize) = (2, 3);

/// The room there is for the page on a screen of this size.
pub fn room(w: u16, h: u16) -> (usize, usize) {
    let (w, h) = (usize::from(w), usize::from(h));
    (w.saturating_sub(AT.0 * 2), h.saturating_sub(AT.1 + 2))
}

fn fg((r, g, b): Rgb) -> Style {
    Style::new().fg(Color::Rgb(r, g, b))
}

fn colour(mark: Mark) -> Rgb {
    match mark {
        Mark::Working => TEAL,
        Mark::Asking => PINK,
        Mark::Claimed => AMBER,
        Mark::Ready => GREEN,
        Mark::Waiting => GREY,
        Mark::Done | Mark::Dropped => FAINT,
    }
}

/// A part of the screen to write in, at places of its own.
struct Pane<'a> {
    buf: &'a mut Buffer,
    area: Rect,
    /// What is at its top left.
    from: (usize, usize),
}

impl Pane<'_> {
    fn put(&mut self, x: usize, y: usize, s: &str, style: Style) {
        for (i, c) in s.char_indices() {
            let x = x + s[..i].width();
            self.cell(x, y, c, style);
        }
    }

    fn cell(&mut self, x: usize, y: usize, c: char, style: Style) {
        let (Some(x), Some(y)) = (x.checked_sub(self.from.0), y.checked_sub(self.from.1)) else {
            return;
        };
        if x < usize::from(self.area.width) && y < usize::from(self.area.height) {
            let at = (self.area.x + x as u16, self.area.y + y as u16);
            self.buf[at].set_char(c).set_style(style);
        }
    }
}

/// Draws the screen as it is `ms` after it was opened.
pub fn draw(frame: &mut Frame, app: &App, ms: u128) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let part = |y: usize, h: usize| {
        let whole = Rect::new(2, y as u16, area.width.saturating_sub(4), h as u16);
        whole.intersection(area)
    };
    let (_, rows) = room(area.width, area.height);
    if let Some(at) = app.picking.filter(|_| app.asks()) {
        picker(buf, area, app, at);
        return;
    }
    top(buf, part(1, 1), app);
    let at = part(AT.1, rows);
    if app.page.places.is_empty() {
        let says = match (&app.error, app.reading) {
            (_, true) => "Reading the tasks …",
            (Some(e), _) => e,
            _ if app.only.is_some() => "Nothing is open in this epic.",
            _ => "No open tasks.",
        };
        for (says, y) in wrap(says, at.width.into(), 9).iter().zip(at.y..at.bottom()) {
            buf.set_stringn(at.x, y, says, at.width.into(), fg(GREY));
        }
    }
    page(buf, at, app, ms);
    keys(buf, part(AT.1 + rows + 1, 1), app);
    if let Some(from) = app.detail {
        detail(buf, area, app, from);
    }
    if let Some(at) = app.picking {
        picker(buf, area, app, at);
    }
}

fn top(buf: &mut Buffer, at: Rect, app: &App) {
    let room = usize::from(at.width);
    let mut pane = Pane {
        buf,
        area: at,
        from: (0, 0),
    };
    pane.put(
        0,
        0,
        &app.project.label,
        fg(WHITE).add_modifier(Modifier::BOLD),
    );
    let mut x = app.project.label.width() + 3;
    if let Some(e) = &app.error {
        pane.put(x, 0, &cut(e, room.saturating_sub(x)), fg(RED));
        return;
    }
    let counts = app.page.count.iter();
    let counts: Vec<_> = counts
        .map(|(m, n)| (*m, format!("{} {n}", sign(*m))))
        .collect();
    let short: usize = counts.iter().map(|(_, s)| s.width() + 3).sum();
    let words: usize = counts.iter().map(|(m, _)| word(*m).width() + 1).sum();
    // Where they don't fit, the signs say it alone.
    let words = x + short + words <= room;
    for (mark, says) in counts {
        pane.put(x, 0, &says, fg(colour(mark)));
        x += says.width() + 1;
        if words {
            pane.put(x, 0, word(mark), fg(GREY));
            x += word(mark).width() + 1;
        }
        x += 2;
    }
    let (says, ink) = match (app.reading, app.at) {
        (true, Some(_)) if app.epics_missing() => {
            ("reading which epics they are in …".into(), GREY)
        }
        (true, Some(at)) => (format!("read {}, reading again …", ago(at)), GREY),
        (false, Some(at)) => (format!("read {}", ago(at)), FAINT),
        (_, None) => return,
    };
    if x + says.width() <= room {
        pane.put(room - says.width(), 0, &says, fg(ink));
    }
}

fn ago(at: Timestamp) -> String {
    match (Timestamp::now().as_second() - at.as_second()) / 60 {
        ..1 => "just now".into(),
        m @ 1..60 => format!("{m} min ago"),
        m @ 60..2880 => format!("{} h ago", m / 60),
        m => format!("{} days ago", m / 1440),
    }
}

fn page(buf: &mut Buffer, area: Rect, app: &App, ms: u128) {
    let mut pane = Pane {
        buf,
        area,
        from: (app.left, app.top),
    };
    let chosen = app.place().map_or(0, |p| p.number);
    let rows = app.top..app.top + usize::from(area.height);
    for ((y, x), (c, joins)) in app.page.wires.range((rows.start, 0)..(rows.end, 0)) {
        let near = joins.iter().any(|(a, b)| [*a, *b].contains(&chosen));
        pane.cell(*x, *y, *c, fg(if near { TEXT } else { FAINT }));
    }
    for n in app.page.notes.iter().filter(|n| rows.contains(&n.y)) {
        // Headings are in capitals, the counts under them aren't.
        let head = !n.text.chars().any(char::is_lowercase);
        pane.put(n.x, n.y, &n.text, fg(if head { BLUE } else { FAINT }));
    }
    for (i, p) in app.page.places.iter().enumerate() {
        if p.y < rows.end && p.y + p.lines.len() > rows.start {
            place(&mut pane, p, i == app.chosen, ms);
        }
    }
}

fn place(pane: &mut Pane, p: &Place, chosen: bool, ms: u128) {
    let mut base = Style::new();
    if chosen {
        base = base.bg(Color::Rgb(TRACK.0, TRACK.1, TRACK.2));
        for y in p.y..p.y + p.lines.len() {
            // The lines beside a long title show through.
            let from = if y == p.y { 0 } else { HANG.min(p.w) };
            pane.put(p.x + from, y, &" ".repeat(p.w - from), base);
        }
    }
    let own = colour(p.mark);
    if p.kind == Kind::Epic {
        let style = base.patch(fg(BLUE)).add_modifier(Modifier::BOLD);
        pane.put(p.x, p.y, &format!("EPIC #{}", p.number), style);
        let style = base.patch(fg(TEXT)).add_modifier(Modifier::BOLD);
        pane.put(p.x + EPIC, p.y, &p.lines[0], style);
        return;
    }
    let mark = match p.mark {
        Mark::Working => SPIN[(ms / 100) as usize % SPIN.len()],
        m => sign(m),
    };
    let strong = matches!(p.mark, Mark::Working | Mark::Ready);
    let mut style = base.patch(fg(own));
    if strong {
        style = style.add_modifier(Modifier::BOLD);
    }
    pane.put(p.x, p.y, &mark.to_string(), style);
    pane.put(p.x + 2, p.y, &format!("#{}", p.number), style);
    let ink = match p.mark {
        Mark::Done | Mark::Dropped => FAINT,
        Mark::Waiting if !chosen => GREY,
        _ => TEXT,
    };
    // Another epic's is only here for the line from it.
    let guest = p.kind == Kind::Guest;
    let (ink, base) = match guest {
        true if !chosen => (GREY, base.add_modifier(Modifier::ITALIC)),
        true => (ink, base.add_modifier(Modifier::ITALIC)),
        false => (ink, base),
    };
    let mut before = 0;
    for (i, line) in p.lines.iter().enumerate() {
        let (x, y) = (p.x + HANG, p.y + i);
        if p.mark == Mark::Working && !guest {
            for (n, (at, c)) in line.char_indices().enumerate() {
                let ink = glow(before + n, ms);
                pane.cell(x + line[..at].width(), y, c, base.patch(fg(ink)));
            }
            before += line.chars().count();
        } else {
            pane.put(x, y, line, base.patch(fg(ink)));
        }
    }
}

const SPIN: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// The colour of a title's nth letter: a light that passes over it.
fn glow(n: usize, ms: u128) -> Rgb {
    /// How many letters it passes before it starts over.
    const ROUND: u128 = 70;
    let at = (ms / 40 % ROUND) as f64;
    let near = 1.0 - ((n as f64 - at + 6.0).abs() / 6.0).min(1.0);
    let mix = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * near) as u8;
    (
        mix(TEAL.0, WHITE.0),
        mix(TEAL.1, WHITE.1),
        mix(TEAL.2, WHITE.2),
    )
}

fn keys(buf: &mut Buffer, at: Rect, app: &App) {
    let finished = if app.finished {
        "hide finished"
    } else {
        "finished"
    };
    let only = if app.only.is_some() {
        "all epics"
    } else {
        "this epic"
    };
    let mut all = vec![
        ("↑↓←→", "move"),
        ("tab", "next epic"),
        ("enter", "read"),
        ("o", "browser"),
        ("e", only),
        ("f", finished),
    ];
    if !app.projects.is_empty() {
        all.push(("p", "project"));
    }
    all.extend([("r", "refresh"), ("q", "close")]);
    let wide = |(key, does): &(&str, &str)| key.width() + does.width() + 4;
    // Where they don't fit, the last ones go, but not how to get out.
    while all.len() > 1 && all.iter().map(wide).sum::<usize>() > usize::from(at.width) + 3 {
        all.remove(all.len() - 2);
    }
    let mut pane = Pane {
        buf,
        area: at,
        from: (0, 0),
    };
    let mut x = 0;
    for (key, does) in all {
        pane.put(x, 0, key, fg(GREY).add_modifier(Modifier::BOLD));
        pane.put(x + key.width() + 1, 0, does, fg(FAINT));
        x += key.width() + does.width() + 4;
    }
}

/// An empty box with an edge, and the area within it.
fn sheet(buf: &mut Buffer, area: Rect) -> Rect {
    use ratatui::widgets::{Block, BorderType, Clear, Padding, Widget};
    Clear.render(area, buf);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(fg(FAINT))
        .padding(Padding::horizontal(1));
    let within = block.inner(area);
    block.render(area, buf);
    within
}

fn detail(buf: &mut Buffer, area: Rect, app: &App, from: usize) {
    let Some(task) = app.place().and_then(|p| app.task(p.number)) else {
        return;
    };
    // Beside what is chosen, not over it.
    let w = (area.width / 2).clamp(40, 84).min(area.width);
    let h = area.height.saturating_sub(4);
    let chosen = app
        .place()
        .map_or(0, |p| p.x + p.w)
        .saturating_sub(app.left)
        + AT.0;
    let right = area.width - w;
    let x = if chosen > usize::from(right) {
        0
    } else {
        right
    };
    let within = sheet(buf, Rect::new(x, 2, w, h).intersection(area));
    let lines = about(app, task, within.width.into());
    let from = from.min(lines.len().saturating_sub(usize::from(within.height)));
    let mut pane = Pane {
        buf,
        area: within,
        from: (0, from),
    };
    for (y, (s, style)) in lines.iter().enumerate() {
        pane.put(0, y, s, *style);
    }
}

/// What there is to say of a task, line by line.
fn about(app: &App, task: &Task, w: usize) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    let mark = task.mark(&app.live);
    let head = format!("{} #{}  {}", sign(mark), task.number, word(mark));
    out.push((head, fg(colour(mark)).add_modifier(Modifier::BOLD)));
    let bold = fg(WHITE).add_modifier(Modifier::BOLD);
    out.extend(wrap(task.name(), w, 9).into_iter().map(|l| (l, bold)));
    out.push((String::new(), Style::new()));
    let mut say = |s: String, rgb: Rgb| {
        let lines = wrap(&s, w.saturating_sub(2), 3).into_iter().enumerate();
        out.extend(lines.map(|(i, l)| (if i > 0 { format!("  {l}") } else { l }, fg(rgb))));
    };
    if let Some(minutes) = app.wrote(task.number) {
        let when = match minutes {
            0 => "within the last minute".to_owned(),
            m => format!("{m} min ago"),
        };
        say(format!("A Claude session wrote {when}"), TEAL);
    }
    if !task.assignees.is_empty() {
        say(format!("Taken by {}", task.assignees.join(", ")), AMBER);
    }
    let named = |n: u32| app.task(n).map_or("", |t| t.name());
    if let Some(epic) = task.parent {
        say(format!("In #{epic} {}", named(epic)), GREY);
    }
    let need = |b: &Blocker| match b.number() {
        Some(n) => format!("#{n} {}", named(n)),
        None => b.name.clone(),
    };
    for b in task.needs.iter().filter(|b| b.stands()) {
        say(format!("Waits for {}", need(b)), TEXT);
    }
    for b in task.needs.iter().filter(|b| !b.stands()) {
        say(format!("✓ {}", need(b)), FAINT);
    }
    for t in &app.tasks {
        let held = t
            .needs
            .iter()
            .any(|b| b.stands() && b.number() == Some(task.number));
        if held
            && matches!(
                t.mark(&app.live),
                Mark::Waiting | Mark::Claimed | Mark::Working
            )
        {
            say(format!("Holds back #{} {}", t.number, t.name()), GREY);
        }
    }
    if !task.labels.is_empty() {
        say(task.labels.join(" · "), FAINT);
    }
    out.push((String::new(), Style::new()));
    match app.bodies.get(&task.number) {
        None => out.push(("Reading …".into(), fg(FAINT))),
        Some(Err(e)) => out.extend(wrap(e, w, 5).into_iter().map(|l| (l, fg(RED)))),
        Some(Ok(body)) => out.extend(body.lines().flat_map(|l| prose(l, w))),
    }
    out
}

/// A line of a task's text. Its marks stay, only headings stand out.
fn prose(line: &str, w: usize) -> Vec<(String, Style)> {
    let style = match line.starts_with('#') {
        true => fg(BLUE).add_modifier(Modifier::BOLD),
        false => fg(TEXT),
    };
    let line = line.trim_end();
    let bare = line.trim_start_matches(['#', ' ']);
    let text = if line.starts_with('#') { bare } else { line };
    // What a list's lines go on under.
    let indent = text.len() - text.trim_start().len();
    let item = text.trim_start().starts_with(['-', '*']);
    let hang = (indent + if item { 2 } else { 0 }).min(w / 2);
    let lines = wrap(text, w.saturating_sub(hang), usize::MAX);
    let first = " ".repeat(indent.min(w / 2));
    let lines = lines.into_iter().enumerate().map(|(i, l)| match i {
        0 => format!("{first}{l}"),
        _ => format!("{}{l}", " ".repeat(hang)),
    });
    lines.map(|l| (l, style)).collect()
}

fn picker(buf: &mut Buffer, area: Rect, app: &App, at: usize) {
    let names = app.projects.iter().map(|p| p.label.width());
    let w = (names.max().unwrap_or(0) as u16 + 8).max(30);
    let h = app.projects.len() as u16 + 2;
    let x = area.width.saturating_sub(w) / 2;
    let area = Rect::new(x, 3, w, h).intersection(area);
    let within = sheet(buf, area);
    let shown = usize::from(within.height);
    let mut pane = Pane {
        buf,
        area: within,
        from: (0, (at + 1).saturating_sub(shown)),
    };
    for (y, p) in app.projects.iter().enumerate() {
        let style = match y == at {
            true => fg(WHITE).bg(Color::Rgb(TRACK.0, TRACK.1, TRACK.2)),
            false => fg(GREY),
        };
        let line = format!(" {:<1$}", p.label, usize::from(within.width));
        pane.put(0, y, &line, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::demo;
    use crate::demo::BODY;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};

    fn shot(app: &mut App, w: u16, h: u16, ms: u128) -> Buffer {
        app.resize(room(w, h));
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| draw(f, app, ms)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn text(b: &Buffer) -> String {
        let row = |y| {
            (0..b.area.width)
                .map(|x| b[(x, y)].symbol())
                .collect::<String>()
        };
        (0..b.area.height).map(|y| row(y) + "\n").collect()
    }

    #[test]
    fn only_what_is_being_worked_on_moves() {
        let mut app = demo();
        let (a, b) = (shot(&mut app, 150, 60, 0), shot(&mut app, 150, 60, 500));
        let working: Vec<_> = app
            .page
            .places
            .iter()
            .filter(|p| p.mark == Mark::Working)
            .map(|p| p.y..p.y + p.lines.len())
            .collect();
        assert!(app.moves() && working.len() == 2);
        assert!(a != b);
        for y in 0..60 {
            let row = |b: &Buffer| (0..150).map(|x| b[(x, y)].clone()).collect::<Vec<_>>();
            let within = usize::from(y).checked_sub(AT.1).map(|y| y + app.top);
            if !within.is_some_and(|y| working.iter().any(|r| r.contains(&y))) {
                assert_eq!(row(&a), row(&b), "row {y}");
            }
        }
        app.watch(crate::tasks::Live::new());
        assert!(!app.moves());
        assert_eq!(shot(&mut app, 150, 60, 0), shot(&mut app, 150, 60, 500));
    }

    #[test]
    fn a_task_is_read_beside_the_page() {
        let mut app = demo();
        app.key(KeyEvent::from(KeyCode::Down));
        app.key(KeyEvent::from(KeyCode::Enter));
        let number = app.place().unwrap().number;
        app.bodies.insert(number, Ok(BODY.into()));
        let shown = text(&shot(&mut app, 150, 40, 0));
        for part in [
            "Waits for #",
            "Holds back #",
            "In #100 Turn",
            "Done when",
            "- [ ] Each",
        ] {
            assert!(shown.contains(part), "{part}\n{shown}");
        }
        assert!(!shown.contains("##"));
    }

    #[test]
    fn no_size_is_too_small() {
        for (w, h) in [(1, 1), (5, 3), (20, 5), (45, 12), (80, 24), (400, 100)] {
            let mut app = demo();
            app.projects = vec![app.project.clone(); 30];
            shot(&mut app, w, h, 0);
            app.key(KeyEvent::from(KeyCode::Char('G')));
            app.key(KeyEvent::from(KeyCode::Enter));
            shot(&mut app, w, h, 7);
            app.key(KeyEvent::from(KeyCode::Char('p')));
            shot(&mut app, w, h, 7);
        }
    }

    #[test]
    fn a_narrow_screen_still_says_how_things_stand_and_how_to_leave() {
        let shown = text(&shot(&mut demo(), 80, 24, 0));
        let lines: Vec<&str> = shown.lines().collect();
        assert!(lines[1].contains("◆ 2   ? 1   ● 5   ○ 6   ✓ 3"), "{shown}");
        assert!(lines[23].trim_end().ends_with("q close"), "{shown}");
        assert!(!lines[1].contains('…'));
    }

    #[test]
    fn what_went_wrong_is_said_on_top() {
        let mut app = demo();
        app.error = Some("no login for the forge".into());
        assert!(text(&shot(&mut app, 150, 40, 0)).contains("no login for the forge"));
        app.fill(Vec::new(), Timestamp::now());
        assert!(
            text(&shot(&mut app, 150, 40, 0))
                .matches("no login")
                .count()
                == 2
        );
    }
}
