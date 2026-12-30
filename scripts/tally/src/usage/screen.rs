//! A grid of character cells with pictures laid over it, and the escapes that
//! show it.

use std::fmt::Write;

use unicode_width::UnicodeWidthChar;

use super::canvas::{self, Canvas, Rgb};
use crate::priority;

pub const BLUE: Rgb = (0x87, 0xaf, 0xff);
pub const ORANGE: Rgb = (0xff, 0x87, 0x5f);
pub const RED: Rgb = (0xff, 0x5f, 0x5f);
pub const GREEN: Rgb = (0x87, 0xd7, 0x87);
pub const AMBER: Rgb = (0xff, 0xd7, 0x5f);
pub const VIOLET: Rgb = (0xaf, 0x87, 0xff);
pub const TEAL: Rgb = (0x5f, 0xd7, 0xd7);
pub const PINK: Rgb = (0xff, 0x87, 0xd7);
pub const TEXT: Rgb = (0xd6, 0xd8, 0xe0);
pub const GREY: Rgb = (0x8e, 0x91, 0x9c);
pub const FAINT: Rgb = (0x4e, 0x51, 0x5c);
/// An empty gauge's track, and the row under the cursor.
pub const TRACK: Rgb = (0x2c, 0x31, 0x3c);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
}

pub fn fg(rgb: Rgb) -> Style {
    Style {
        fg: Some(rgb),
        ..Style::default()
    }
}

pub fn bold(rgb: Rgb) -> Style {
    Style {
        bold: true,
        ..fg(rgb)
    }
}

/// A box of cells.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub fn new(x: usize, y: usize, w: usize, h: usize) -> Self {
        Self { x, y, w, h }
    }

    pub fn holds(&self, x: usize, y: usize) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

#[derive(Clone, Debug)]
struct Picture {
    at: Rect,
    canvas: Canvas,
}

#[derive(Clone, Debug)]
pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    /// A cell's size in pixels.
    pub cell: (usize, usize),
    /// Whether pictures are sent as pixels, and not drawn in half blocks.
    pub pixels: bool,
    /// A character with its style; `None` right of a wide one.
    cells: Vec<(Option<char>, Style)>,
    pictures: Vec<Picture>,
}

impl Screen {
    /// `cell` is a cell's size in pixels where the terminal shows pictures.
    pub fn new(cols: usize, rows: usize, cell: Option<(usize, usize)>) -> Self {
        Self {
            cols,
            rows,
            // A half block is two pixels, one over the other.
            cell: cell.unwrap_or((1, 2)),
            pixels: cell.is_some(),
            cells: vec![(Some(' '), Style::default()); cols * rows],
            pictures: Vec::new(),
        }
    }

    /// Writes `text` from (x, y), cut at the edge; gives where it ended.
    pub fn put(&mut self, x: usize, y: usize, style: Style, text: &str) -> usize {
        self.put_in(x, y, self.cols.saturating_sub(x), style, text)
    }

    /// The same, cut to `width` columns with an ellipsis.
    pub fn put_in(&mut self, x: usize, y: usize, width: usize, style: Style, text: &str) -> usize {
        let end = (x + width).min(self.cols);
        if y >= self.rows {
            return x;
        }
        let wide = |c: char| c.width().unwrap_or(0);
        let fits = text.chars().map(wide).sum::<usize>() <= end.saturating_sub(x);
        let limit = if fits { end } else { end.saturating_sub(1) };
        let mut at = x;
        for c in text.chars().filter(|c| wide(*c) > 0) {
            if at + wide(c) > limit {
                break;
            }
            self.set(at, y, Some(c), style);
            if wide(c) == 2 {
                self.set(at + 1, y, None, style);
            }
            at += wide(c);
        }
        if !fits && at < end {
            self.set(at, y, Some('…'), style);
            at += 1;
        }
        at
    }

    /// Writes `text` so it ends before column `end`.
    pub fn put_right(&mut self, end: usize, y: usize, style: Style, text: &str) {
        let width = text.chars().filter_map(char::width).sum::<usize>();
        self.put(end.saturating_sub(width), y, style, text);
    }

    fn set(&mut self, x: usize, y: usize, c: Option<char>, style: Style) {
        if let Some(cell) = self.cells.get_mut(y * self.cols + x) {
            // Text keeps the background it is written on.
            let bg = style.bg.or(cell.1.bg);
            *cell = (c, Style { bg, ..style });
        }
    }

    /// Paints the background of `at`.
    pub fn shade(&mut self, at: Rect, rgb: Rgb) {
        for y in at.y..(at.y + at.h).min(self.rows) {
            for x in at.x..(at.x + at.w).min(self.cols) {
                self.cells[y * self.cols + x].1.bg = Some(rgb);
            }
        }
    }

    /// A canvas for the cells of `at`, to be given to [`Screen::lay`].
    pub fn canvas(&self, at: Rect) -> Canvas {
        let (w, h) = (at.w.min(canvas::MOST), at.h.min(canvas::MOST));
        Canvas::new(w * self.cell.0, h * self.cell.1)
    }

    /// How large a drawing's strokes are, for the pixels here: 1 at a cell
    /// 20 high.
    pub fn scale(&self) -> f64 {
        if self.pixels {
            (self.cell.1 as f64 / 20.0).clamp(0.5, 3.0)
        } else {
            0.4
        }
    }

    /// Lays `canvas` over the cells of `at`.
    pub fn lay(&mut self, at: Rect, canvas: Canvas) {
        let (w, h) = (canvas.w / self.cell.0, canvas.h / self.cell.1);
        if w == 0 || h == 0 || at.x + w > self.cols || at.y + h > self.rows {
            return;
        }
        if self.pixels {
            let at = Rect::new(at.x, at.y, w, h);
            self.pictures.push(Picture { at, canvas });
            return;
        }
        let px = canvas.paint();
        for y in 0..h {
            for x in 0..w {
                let i = (at.y + y) * self.cols + at.x + x;
                let below = self.cells[i].1.bg.unwrap_or((0x1f, 0x20, 0x28));
                let over = |[r, g, b, a]: [u8; 4]| {
                    let mix = |c: u8, d: u8| {
                        let a = u32::from(a);
                        ((u32::from(c) * a + u32::from(d) * (255 - a)) / 255) as u8
                    };
                    (mix(r, below.0), mix(g, below.1), mix(b, below.2))
                };
                let (top, low) = (px.pixel(x, 2 * y), px.pixel(x, 2 * y + 1));
                if top[3] > 0 || low[3] > 0 {
                    let style = Style {
                        fg: Some(over(top)),
                        bg: Some(over(low)),
                        bold: false,
                    };
                    self.cells[i] = (Some('▀'), style);
                }
            }
        }
    }

    /// The text alone, a line for each row: what tests read, and what a
    /// terminal without colour would show.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for row in self.cells.chunks(self.cols.max(1)) {
            let line: String = row.iter().filter_map(|c| c.0).collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    /// The pictures, each with the cells it covers.
    pub fn pictures(&self) -> impl Iterator<Item = (Rect, &Canvas)> {
        self.pictures.iter().map(|p| (p.at, &p.canvas))
    }

    /// Each row's escapes, with `ids` for the pictures in their order.
    pub fn lines(&self, ids: &[u8]) -> Vec<String> {
        // Which picture covers a cell, and where in it that is.
        let mut over = vec![None; self.cells.len()];
        for (p, id) in self.pictures.iter().zip(ids) {
            for y in 0..p.at.h {
                for x in 0..p.at.w {
                    over[(p.at.y + y) * self.cols + p.at.x + x] = Some((*id, y, x));
                }
            }
        }
        (0..self.rows)
            .map(|y| {
                let mut out = String::from("\x1b[0m");
                let mut last = (Style::default(), None);
                for x in 0..self.cols {
                    let i = y * self.cols + x;
                    let (c, style) = self.cells[i];
                    let id = over[i].map(|o| o.0);
                    if (style, id) != last {
                        out.push_str("\x1b[0m");
                        if let Some((r, g, b)) = style.bg {
                            let _ = write!(out, "\x1b[48;2;{r};{g};{b}m");
                        }
                        match (id, style.fg) {
                            (Some(id), _) => {
                                let _ = write!(out, "\x1b[38;5;{id}m");
                            }
                            (None, Some((r, g, b))) => {
                                let _ = write!(out, "\x1b[38;2;{r};{g};{b}m");
                            }
                            _ => {}
                        }
                        if style.bold && id.is_none() {
                            out.push_str("\x1b[1m");
                        }
                        last = (style, id);
                    }
                    match over[i] {
                        Some((_, row, col)) => out.extend(canvas::placeholder(row, col)),
                        None => out.extend(c),
                    }
                }
                out.push_str("\x1b[0m");
                out
            })
            .collect()
    }
}

/// What the terminal holds, so only what changed is painted and sent. A new
/// picture goes to an id it isn't showing, and the old one is deleted once the
/// cells that show the new are out, so a chart never blinks.
#[derive(Debug, Default)]
pub struct Held {
    /// By place among the pictures: the id, what it holds, and whether that is
    /// a sketch.
    shown: Vec<Option<(u8, u64, bool)>>,
    /// Each row as it was last sent.
    lines: Vec<String>,
}

/// The first id used; under 256, so a cell's colour can name it.
const FIRST: u8 = 70;

impl Held {
    /// The escapes that turn what was shown last into `screen`: none when that
    /// is the same.
    pub fn show(&mut self, screen: &Screen) -> String {
        self.turn(screen, false)
    }

    /// The same with the pictures that changed at half their resolution, for
    /// while the keys come faster than a terminal takes in whole ones.
    pub fn sketch(&mut self, screen: &Screen) -> String {
        self.turn(screen, true)
    }

    /// Whether a sketch is up, for [`Self::show`] to put right.
    pub fn rough(&self) -> bool {
        self.shown.iter().flatten().any(|s| s.2)
    }

    fn turn(&mut self, screen: &Screen, sketch: bool) -> String {
        let (mut fresh, mut ids) = (Vec::new(), Vec::new());
        let mut stale = String::new();
        let count = screen.pictures.len();
        self.shown.resize(self.shown.len().max(count), None);
        for (n, slot) in self.shown.iter_mut().enumerate() {
            let Some(p) = screen.pictures.get(n) else {
                if let Some((id, ..)) = slot.take() {
                    stale.push_str(&canvas::delete(id));
                }
                continue;
            };
            let digest = p.canvas.digest() ^ ((p.at.w as u64) << 32) ^ p.at.h as u64;
            if let Some((id, held, rough)) = *slot
                && held == digest
                && (sketch || !rough)
            {
                ids.push(id);
                continue;
            }
            let pair = FIRST + 2 * n as u8;
            let id = match *slot {
                Some((id, ..)) => {
                    stale.push_str(&canvas::delete(id));
                    if id == pair { pair + 1 } else { pair }
                }
                None => pair,
            };
            *slot = Some((id, digest, sketch));
            fresh.push((id, p));
            ids.push(id);
        }
        let mut out = send(&fresh, sketch);
        let lines = screen.lines(&ids);
        for (y, line) in lines.iter().enumerate() {
            if self.lines.get(y) != Some(line) {
                let _ = write!(out, "\x1b[{};1H{line}", y + 1);
            }
        }
        self.lines = lines;
        out.push_str(&stale);
        if out.is_empty() {
            return out;
        }
        format!("\x1b[?2026h{out}\x1b[?2026l")
    }
}

/// The escapes that send `pictures`, painted and compressed side by side.
fn send(pictures: &[(u8, &Picture)], sketch: bool) -> String {
    let one = |(id, p): &(u8, &Picture)| {
        let px = if sketch {
            p.canvas.half().paint()
        } else {
            p.canvas.paint()
        };
        canvas::transmit(*id, &px, p.at.w, p.at.h)
    };
    let Some((last, rest)) = pictures.split_last() else {
        return String::new();
    };
    let follow = priority::follow();
    std::thread::scope(|scope| {
        let side = |p| {
            scope.spawn(move || {
                follow();
                one(p)
            })
        };
        let rest: Vec<_> = rest.iter().map(side).collect();
        let last = one(last);
        let rest = rest.into_iter().map(|t| t.join().expect("a panic aborts"));
        rest.chain([last]).collect()
    })
}

/// The deletion of every picture [`Held`] can have sent.
pub fn delete_all() -> String {
    (FIRST..FIRST + 40).map(canvas::delete).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_to_its_room_with_an_ellipsis() {
        let mut s = Screen::new(10, 2, None);
        assert_eq!(s.put_in(0, 0, 5, fg(BLUE), "abcdefgh"), 5);
        s.put_right(10, 1, fg(BLUE), "end");
        s.put(8, 0, fg(BLUE), "wide");
        assert_eq!(s.text(), "abcd…   w…\n       end\n");
    }

    #[test]
    fn a_picture_is_sent_once_and_swapped_for_the_next() {
        let at = Rect::new(1, 0, 2, 1);
        let screen = |rgb| {
            let mut s = Screen::new(4, 1, Some((10, 20)));
            let mut c = s.canvas(at);
            c.rect((0.0, 0.0), (9.0, 9.0), rgb, 1.0);
            s.lay(at, c);
            s
        };
        let mut held = Held::default();
        let first = held.show(&screen(BLUE));
        assert!(first.contains("i=70,c=2,r=1") && first.contains("38;5;70m\u{10EEEE}"));
        assert!(!held.show(&screen(BLUE)).contains("a=T"), "held already");
        let next = held.show(&screen(RED));
        let (sent, gone) = (
            next.find("i=71,c=2").unwrap(),
            next.find("a=d,d=I,i=70").unwrap(),
        );
        assert!(sent < gone, "the new one first");
        assert!(
            held.show(&Screen::new(4, 1, Some((10, 20))))
                .contains("a=d,d=I,i=71")
        );
    }

    #[test]
    fn only_the_rows_that_changed_are_sent() {
        let at = Rect::new(0, 2, 2, 1);
        let screen = |top: &str, rgb| {
            let mut s = Screen::new(4, 3, Some((10, 20)));
            s.put(0, 0, fg(BLUE), top);
            s.put(0, 1, fg(BLUE), "same");
            let mut c = s.canvas(at);
            c.rect((0.0, 0.0), (9.0, 9.0), rgb, 1.0);
            s.lay(at, c);
            s
        };
        let rows = |out: &str| [1, 2, 3].map(|y| out.contains(&format!("\x1b[{y};1H")));
        let mut held = Held::default();
        assert_eq!(rows(&held.show(&screen("a", BLUE))), [true; 3]);
        assert_eq!(held.show(&screen("a", BLUE)), "");
        assert_eq!(rows(&held.show(&screen("b", BLUE))), [true, false, false]);
        // The new picture has another id, which its cells are to name.
        assert_eq!(rows(&held.show(&screen("b", RED))), [false, false, true]);
        assert_eq!(
            rows(&Held::default().show(&screen("b", RED))),
            [true; 3],
            "a terminal that holds nothing"
        );
    }

    #[test]
    fn a_sketch_is_put_right_and_what_was_sharp_stays() {
        let screen = |rgb| {
            let mut s = Screen::new(4, 1, Some((10, 20)));
            for (x, rgb) in [(0, BLUE), (2, rgb)] {
                let at = Rect::new(x, 0, 2, 1);
                let mut c = s.canvas(at);
                c.rect((0.0, 0.0), (9.0, 9.0), rgb, 1.0);
                s.lay(at, c);
            }
            s
        };
        let mut held = Held::default();
        held.show(&screen(BLUE));
        let out = held.sketch(&screen(RED));
        assert_eq!(out.matches("a=T").count(), 1, "the one that changed");
        assert!(out.contains("s=10,v=10,i=73,c=2,r=1"), "half: {out}");
        assert!(held.rough());
        assert_eq!(held.sketch(&screen(RED)), "", "good enough for now");
        let out = held.show(&screen(RED));
        assert_eq!(out.matches("a=T").count(), 1);
        assert!(out.contains("s=20,v=20,i=72,c=2,r=1"), "whole: {out}");
        assert!(!held.rough());
    }

    #[test]
    fn pictures_painted_side_by_side_are_sent_in_their_order() {
        let mut s = Screen::new(6, 1, Some((10, 20)));
        for x in 0..6 {
            let at = Rect::new(x, 0, 1, 1);
            let mut c = s.canvas(at);
            c.rect((0.0, 0.0), (1.0 + x as f64, 9.0), BLUE, 1.0);
            s.lay(at, c);
        }
        let out = Held::default().show(&s);
        let at: Vec<_> = (0..6)
            .map(|n| out.find(&format!("i={},", FIRST + 2 * n)).unwrap())
            .collect();
        assert!(at.is_sorted(), "{at:?}");
    }

    #[test]
    fn without_pictures_a_canvas_is_half_blocks() {
        let at = Rect::new(0, 0, 2, 1);
        let mut s = Screen::new(2, 1, None);
        let mut c = s.canvas(at);
        assert_eq!((c.w, c.h), (2, 2));
        c.rect((0.0, 0.0), (1.0, 1.0), BLUE, 1.0);
        s.lay(at, c);
        assert_eq!(s.text(), "▀\n");
        assert!(s.lines(&[])[0].contains("38;2;135;175;255m▀"));
    }
}
