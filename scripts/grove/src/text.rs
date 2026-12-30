//! Text cut to its room, by how wide it is in a terminal.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// What came from a forge, without what could steer a terminal or turn the
/// text around.
pub fn plain(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// `s` in at most `room` columns, with an ellipsis where it was cut.
pub fn cut(s: &str, room: usize) -> String {
    if s.width() <= room {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut wide = 0;
    for c in s.chars() {
        wide += c.width().unwrap_or(0);
        if wide + 1 > room {
            break;
        }
        out.push(c);
    }
    let kept = out.trim_end().len();
    out.truncate(kept);
    if room > 0 {
        out.push('…');
    }
    out
}

/// `s` in lines of at most `room` columns, broken between words, and no more
/// than `most` of them.
pub fn wrap(s: &str, room: usize, most: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in s.split_whitespace() {
        let mut word = word.to_owned();
        let line = lines.last_mut().expect("never empty");
        if !line.is_empty() && line.width() + 1 + word.width() <= room {
            line.push(' ');
            line.push_str(&word);
            continue;
        }
        if !line.is_empty() {
            lines.push(String::new());
        }
        // One longer than a line is broken where it must be.
        while word.width() > room && room > 0 {
            let mut wide = 0;
            let fits = word.char_indices().find(|(_, c)| {
                wide += c.width().unwrap_or(0);
                wide > room
            });
            let at = fits.map_or(word.len(), |(i, _)| i);
            if at == 0 {
                break;
            }
            let rest = word.split_off(at);
            *lines.last_mut().expect("never empty") = word;
            lines.push(String::new());
            word = rest;
        }
        *lines.last_mut().expect("never empty") = word;
    }
    if lines.len() > most {
        lines.truncate(most);
        if let Some(last) = lines.last_mut() {
            *last = cut(&format!("{last}…"), room);
            if !last.ends_with('…') {
                last.push('…');
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_break_between_words_and_end_in_an_ellipsis() {
        assert_eq!(wrap("plant a tree", 7, 3), ["plant a", "tree"]);
        assert_eq!(
            wrap("plant a tree by the old wall", 7, 2),
            ["plant a", "tree b…"]
        );
        assert_eq!(wrap("", 7, 2), [""]);
        assert_eq!(wrap("unbreakable", 4, 9), ["unbr", "eaka", "ble"]);
        assert_eq!(wrap("森林の木", 4, 9), ["森林", "の木"]);
        assert_eq!(wrap("森", 1, 9), ["森"], "never stuck");
    }

    #[test]
    fn text_is_cut_by_its_width() {
        assert_eq!(cut("grove", 5), "grove");
        assert_eq!(cut("groves", 5), "grov…");
        assert_eq!(cut("森林の木", 5), "森林…");
    }

    #[test]
    fn nothing_from_a_forge_steers_the_terminal() {
        assert_eq!(plain("a\x1b[2Jb\u{202E}c\nd"), "a [2Jbc d");
    }
}
