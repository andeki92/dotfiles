//! A failure's text cut to one line that groups with others like it.

/// How long a reason may be, in characters.
const LONG: usize = 140;
/// Words this long without a space are ids, hashes or keys.
const OPAQUE: usize = 32;

/// `Exit code 2\n…` as its code and the rest.
pub fn exit_code(said: &str) -> (Option<i32>, &str) {
    let Some(rest) = said.trim_start().strip_prefix("Exit code ") else {
        return (None, said);
    };
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    (rest[..end].parse().ok(), &rest[end..])
}

/// What refused a call and why, without the lead-in every refusal shares or
/// the advice after it.
pub fn refusal(said: &str) -> String {
    let said = said.split_once("hook error: ").map_or(said, |(_, r)| r);
    let said = match said.split_once('\n') {
        Some((lead, rest)) if lead.ends_with("refused this Bash call:") => rest,
        _ => said,
    };
    if let Some((_, reason)) = said.split_once("auto mode classifier. Reason: ") {
        let end = reason.find(". ").unwrap_or(reason.len());
        return gist(&format!("auto mode: {}", &reason[..end]));
    }
    let said = said
        .strip_prefix("Permission denied for Bash: ")
        .unwrap_or(said);
    gist(said.split(" (hint: ").next().unwrap_or(said))
}

/// The line of a program's output that says what went wrong: the last one of
/// a Python traceback, else the first that sounds like an error, else the
/// first. A line that only introduces the next is passed over.
pub fn failure(said: &str) -> String {
    let said = said
        .split(" Note: your current working directory")
        .next()
        .unwrap_or(said);
    let mut lines = said.lines().map(str::trim).filter(|l| speaks(l));
    if said.contains("Traceback (most recent call last)") {
        return gist(lines.next_back().unwrap_or(""));
    }
    let is_error = |l: &&str| {
        let l = l.to_lowercase();
        !l.ends_with(':') && ERRORS.iter().any(|e| l.contains(e))
    };
    gist(
        lines
            .clone()
            .find(is_error)
            .or_else(|| lines.next())
            .unwrap_or(""),
    )
}

const ERRORS: &[&str] = &[
    "error:",
    "fatal:",
    "no such file",
    "not found",
    "command not found",
    "permission denied",
    "cannot ",
    "could not",
    "couldn't",
    "failed",
    "refused",
    "usage:",
    "unknown ",
    "invalid ",
];

fn speaks(line: &str) -> bool {
    line.chars().any(char::is_alphanumeric)
}

/// The first line that says something, its numbers, ids and folders blanked,
/// so the same failure in two places reads the same. Blanking ids also keeps
/// a key that a program printed out of the report.
fn gist(said: &str) -> String {
    let line = said
        .lines()
        .map(str::trim)
        .find(|l| speaks(l))
        .unwrap_or("");
    let line = line
        .trim_start_matches("<tool_use_error>")
        .trim_end_matches("</tool_use_error>");
    let mut named = false;
    let words: Vec<String> = line
        .split_whitespace()
        .map(|word| {
            let secret = is_secret(word, named);
            named = names_a_secret(word);
            if secret { "…".into() } else { blank(word) }
        })
        .collect();
    let line = words.join(" ");
    if line.chars().count() <= LONG {
        return line;
    }
    line.chars().take(LONG - 1).chain(['…']).collect()
}

/// How keys begin that say whose they are. Some are shorter than [`OPAQUE`].
const KEYS: &[&str] = &[
    "AKIA",
    "ghp_",
    "gho_",
    "ghr_",
    "ghs_",
    "ghu_",
    "github_pat_",
    "glpat-",
    "npm_",
    "sk-",
    "xoxb-",
    "xoxp-",
];

/// Whether what comes after `word` may be a secret: `key`, `API_KEY:`.
fn names_a_secret(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let last = word.rsplit(|c: char| !c.is_ascii_alphanumeric()).next();
    let last = last.unwrap_or(word);
    ["key", "apikey", "token", "secret", "password", "bearer"]
        .iter()
        .any(|name| last.eq_ignore_ascii_case(name))
}

/// Whether `word` may be a secret: `named` as one by the word before it and
/// long, or by itself, as `token=…` or in an address's `?token=…`. Letters alone
/// are enough here, and a `/` is as much part of a key as of a path.
fn is_secret(word: &str, named: bool) -> bool {
    let bare = |s: &'_ str| s.trim_matches(|c: char| !c.is_ascii_alphanumeric()).len();
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_-+=/\"'`,:;()<>[]{}".contains(&b);
    named && bare(word) >= 16 && word.bytes().all(plain)
        || word
            .match_indices(['=', ':'])
            .any(|(at, _)| names_a_secret(&word[..at]) && bare(&word[at + 1..]) >= 8)
}

/// Whether a part of `word` is a key, or an address someone gets mail at.
fn is_private(word: &str) -> bool {
    word.split(|c: char| !(c.is_ascii_alphanumeric() || "_-.@+".contains(c)))
        .any(|part| {
            // `npm_config_registry` is no key, and `pad@1.3.0` no address.
            let plain = |rest: &str| rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
            let key = |k: &str| part.strip_prefix(k).is_some_and(|rest| plain(rest) >= 12);
            let mail = |(name, host): (&str, &str)| {
                let end = host.trim_end_matches('.').rsplit_once('.').map(|h| h.1);
                !name.is_empty()
                    && end
                        .is_some_and(|e| e.len() > 1 && e.bytes().all(|b| b.is_ascii_alphabetic()))
            };
            KEYS.iter().any(|k| key(k)) || part.split_once('@').is_some_and(mail)
        })
}

fn blank(word: &str) -> String {
    if is_private(word) {
        return "…".into();
    }
    // A path keeps its last part: the folder is one checkout's.
    if let Some(at) = word.find('/')
        && word[at..].matches('/').count() >= 2
        && !word.contains("://")
    {
        let (before, path) = word.split_at(at);
        let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        return format!(
            "{}…/{}",
            if before.len() < 3 { before } else { "" },
            blank(last)
        );
    }
    let opaque = |c: char| c.is_ascii_alphanumeric() || "_-+=".contains(c);
    if word.len() >= OPAQUE
        && word.chars().filter(|c| opaque(*c)).count() + 4 >= word.chars().count()
        && word.chars().any(|c| c.is_ascii_digit())
    {
        return "…".into();
    }
    let mut out = String::new();
    let mut run = String::new();
    for c in word.chars().chain(['\0']) {
        if c.is_ascii_alphanumeric() {
            run.push(c);
            continue;
        }
        out.push_str(&number(&run));
        run.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// `N` for a number or a commit; `1st` and `utf8` are words.
fn number(run: &str) -> String {
    let digits = run.bytes().filter(u8::is_ascii_digit).count();
    let hex = run.len() >= 7 && digits > 0 && run.bytes().all(|b| b.is_ascii_hexdigit());
    if digits > 0 && (digits == run.len() || hex) {
        "N".into()
    } else {
        run.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exit_code_comes_off_the_front() {
        assert_eq!(exit_code("Exit code 15\npassed"), (Some(15), "\npassed"));
        assert_eq!(exit_code("No such file"), (None, "No such file"));
    }

    #[test]
    fn the_same_failure_reads_the_same_wherever_it_happened() {
        assert_eq!(
            gist("\n  answered 404 to reading #1133: \"Not Found\""),
            "answered N to reading #N: \"Not Found\""
        );
        assert_eq!(
            gist("ls: /u/a/b/x.rs: No such file"),
            "ls: …/x.rs: No such file"
        );
        assert_eq!(gist("bad object 9f3c2ab1"), "bad object N");
        assert_eq!(gist("1st guard refused utf8"), "1st guard refused utf8");
        assert_eq!(gist("===\n"), "");
    }

    #[test]
    fn a_key_a_program_printed_stays_out() {
        let said = format!("token sk-ant-{} is invalid", "a1B2".repeat(12));
        assert_eq!(gist(&said), "token … is invalid");
        // Shorter, and of letters alone.
        let said = format!(
            "bad token={}{} for ann@example.com",
            "glpat-", "abcdefghijkl"
        );
        assert_eq!(gist(&said), "bad … for …");
        let letters = "abcdefghij".repeat(4);
        for said in ["invalid API key", "bad token:", "wrong \"password\""] {
            assert_eq!(gist(&format!("{said} {letters}")), format!("{said} …"));
        }
        assert_eq!(gist(&format!("API_KEY={letters} is wrong")), "… is wrong");
        // With what a path has in it, too.
        let slashes = ["abcdefgh", "IJKLMNOP", "qrstuvwx"].join("/");
        for said in [
            format!("secret_access_key={slashes}"),
            format!("{{\"password\":\"{slashes}\"}}"),
            format!("https://example.com/a/b?token={slashes}"),
        ] {
            assert_eq!(gist(&said), "…", "{said}");
        }
        assert_eq!(gist(&format!("bad key: {slashes}")), "bad key: …");
        assert_eq!(gist("no key /u/a/b/x.rs"), "no key …/x.rs");
        assert_eq!(
            gist("unexpected token in the file"),
            "unexpected token in the file"
        );
        let test = "leavingTheEditorCannotClearItsWarningFromOverlappingReads";
        assert_eq!(gist(test), test);
        assert_eq!(gist("see @types/node"), "see @types/node");
        assert_eq!(gist("no npm_config_registry"), "no npm_config_registry");
        assert_eq!(gist("no pad@1.3.0 there"), "no pad@N.N.N there");
    }

    #[test]
    fn a_long_line_is_cut() {
        assert_eq!(gist(&"word ".repeat(80)).chars().count(), LONG);
    }

    #[test]
    fn a_refusal_keeps_its_rule_and_drops_the_rest() {
        let said = "Permission denied for Bash: PreToolUse:Bash hook error: 1st guard refused this Bash call:\n\
                    git-network: `git fetch` reaches the forge (hint: use `1st sync`)";
        assert_eq!(refusal(said), "git-network: `git fetch` reaches the forge");
        let said = "Permission for this action was denied by the Claude Code auto mode classifier. \
                    Reason: [Undermining Oversight]. If you have other tasks";
        assert_eq!(refusal(said), "auto mode: [Undermining Oversight]");
    }

    #[test]
    fn a_failure_is_the_line_that_says_so() {
        let trace = "ok\nTraceback (most recent call last):\n  File \"x\", line 1\nKeyError: 'a'\n";
        assert_eq!(failure(trace), "KeyError: 'a'");
        assert_eq!(
            failure("building\nerror: no space left\nbye"),
            "error: no space left"
        );
        assert_eq!(failure("one\ntwo"), "one");
        assert_eq!(
            failure("File does not exist. Note: your current working directory is /a/b/c."),
            "File does not exist."
        );
    }
}
