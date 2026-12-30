//! The terminal, for as long as the usage screen has it: raw keys, the mouse,
//! the other screen, and all of it put back however the program ends.

use std::io::Write;
use std::sync::OnceLock;
use std::time::Duration;

use super::screen;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Esc,
    Tab,
    BackTab,
    /// The left button at a column and row, from 0.
    Click(usize, usize),
}

/// The settings to put back.
static BEFORE: OnceLock<libc::termios> = OnceLock::new();

pub struct Term;

impl Term {
    /// Takes the terminal over. `None` when standard input isn't one.
    pub fn open() -> Option<Self> {
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: tcgetattr writes a termios through the pointer; on failure
        // it isn't used.
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut t) } != 0 {
            return None;
        }
        let _ = BEFORE.set(t);
        // A release build aborts on a panic, so nothing is dropped: the hook
        // is what puts the terminal back.
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            hook(info);
        }));
        // SAFETY: cfmakeraw changes the struct it is given; tcsetattr reads it.
        unsafe {
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &t);
        }
        // The other screen, no cursor, clicks and the wheel as SGR reports.
        print("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h\x1b[2J");
        Some(Term)
    }

    /// Columns, rows, and a cell's size in pixels where the terminal says.
    pub fn size(&self) -> (usize, usize, Option<(usize, usize)>) {
        let mut s: libc::winsize = unsafe { std::mem::zeroed() };
        // SAFETY: TIOCGWINSZ writes a winsize through the pointer.
        unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut s) };
        let (cols, rows) = (usize::from(s.ws_col), usize::from(s.ws_row));
        if cols == 0 || rows == 0 {
            return (80, 24, None);
        }
        let cell = (
            usize::from(s.ws_xpixel) / cols,
            usize::from(s.ws_ypixel) / rows,
        );
        (cols, rows, Some(cell).filter(|c| c.0 > 0 && c.1 > 0))
    }

    /// The keys pressed within `wait`, none if it passes. `None` once the
    /// terminal is gone.
    pub fn keys(&self, wait: Duration) -> Option<Vec<Key>> {
        let mut fd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX);
        // SAFETY: one pollfd, and its count is 1.
        let ready = unsafe { libc::poll(&mut fd, 1, ms) };
        if ready <= 0 {
            // A signal, such as a resize, ends the wait early: no key.
            return Some(Vec::new());
        }
        let mut bytes = read()?;
        // Over a slow line an escape can come in two parts, and the first
        // alone would be the Esc key.
        while unfinished(&bytes) && unsafe { libc::poll(&mut fd, 1, 50) } > 0 {
            bytes.extend(read()?);
        }
        Some(parse(&bytes))
    }
}

/// What has been typed; `None` once the terminal is gone.
fn read() -> Option<Vec<u8>> {
    let mut buf = [0u8; 1024];
    // SAFETY: read writes at most the length given into buf.
    let n = unsafe { libc::read(libc::STDIN_FILENO, buf.as_mut_ptr().cast(), buf.len()) };
    let n = usize::try_from(n).ok().filter(|n| *n > 0)?;
    Some(buf[..n].to_vec())
}

/// Whether `bytes` ends within an escape.
fn unfinished(bytes: &[u8]) -> bool {
    let Some(at) = bytes.iter().rposition(|b| *b == 0x1b) else {
        return false;
    };
    match &bytes[at + 1..] {
        [] | [b'[' | b'O'] => true,
        [b'[', rest @ ..] => !rest.iter().any(|b| (b'@'..=b'~').contains(b)),
        _ => false,
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        restore();
    }
}

fn restore() {
    print(&screen::delete_all());
    print("\x1b[0m\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l");
    if let Some(t) = BEFORE.get() {
        // SAFETY: tcsetattr reads the termios saved by `open`.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, t) };
    }
}

/// Whether the terminal took all of it.
pub fn print(s: &str) -> bool {
    let mut out = std::io::stdout().lock();
    out.write_all(s.as_bytes())
        .and_then(|()| out.flush())
        .is_ok()
}

/// The keys in what a terminal sent. An escape it has no name for is dropped
/// whole, so its letters aren't taken for keys.
pub fn parse(bytes: &[u8]) -> Vec<Key> {
    let text = String::from_utf8_lossy(bytes);
    let mut rest = &*text;
    let mut keys = Vec::new();
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == '\x1b' && rest.starts_with(['[', 'O']) {
            let body = &rest[1..];
            let Some(end) = body.find(|c: char| ('@'..='~').contains(&c)) else {
                break;
            };
            keys.extend(escape(&body[..end], body.as_bytes()[end]));
            rest = &body[end + 1..];
            continue;
        }
        keys.push(match c {
            '\x1b' => Key::Esc,
            '\r' | '\n' => Key::Enter,
            '\t' => Key::Tab,
            // Raw mode hands Ctrl-C over as a key.
            '\x03' => Key::Char('q'),
            c if c.is_control() => continue,
            c => Key::Char(c),
        });
    }
    keys
}

fn escape(args: &str, end: u8) -> Option<Key> {
    Some(match (args, end) {
        (_, b'A') => Key::Up,
        (_, b'B') => Key::Down,
        (_, b'C') => Key::Right,
        (_, b'D') => Key::Left,
        ("5", b'~') => Key::PageUp,
        ("6", b'~') => Key::PageDown,
        (_, b'H') | ("1" | "7", b'~') => Key::Home,
        (_, b'F') | ("4" | "8", b'~') => Key::End,
        (_, b'Z') => Key::BackTab,
        (_, b'M') => {
            let mut n = args.strip_prefix('<')?.split(';').map(str::parse::<usize>);
            let (button, x, y) = (n.next()?.ok()?, n.next()?.ok()?, n.next()?.ok()?);
            match button {
                0 => Key::Click(x.checked_sub(1)?, y.checked_sub(1)?),
                64 => Key::Up,
                65 => Key::Down,
                _ => return None,
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_the_mouse_are_told_apart() {
        assert_eq!(
            parse(b"b\x1b[A\x1bOD\x1b[5~\x1b[Z\t\r\x1b[<0;12;3M\x1b[<0;12;3m\x1b[<65;1;1M"),
            [
                Key::Char('b'),
                Key::Up,
                Key::Left,
                Key::PageUp,
                Key::BackTab,
                Key::Tab,
                Key::Enter,
                Key::Click(11, 2),
                Key::Down,
            ]
        );
        assert_eq!(parse(b"\x1b"), [Key::Esc]);
        assert_eq!(parse(b"\x03"), [Key::Char('q')]);
        assert_eq!(parse(b"\x1b[200~"), []);
    }

    #[test]
    fn an_escape_cut_in_two_is_waited_for() {
        for part in [&b"\x1b"[..], b"j\x1b[", b"\x1b[<0;12", b"\x1bO"] {
            assert!(unfinished(part), "{part:?}");
        }
        for whole in [&b"q"[..], b"\x1b[A", b"\x1b[<0;12;3M", b"\x1bOD"] {
            assert!(!unfinished(whole), "{whole:?}");
        }
    }
}
