//! What a shell command was, short enough to count by, and what its nonzero
//! exit means.

use super::scan::Outcome;

/// Programs whose first word says too little.
const WITH_SUBCOMMAND: &[&str] = &[
    "1st", "bun", "cargo", "docker", "gh", "git", "glab", "go", "just", "kubectl", "mise", "npm",
    "pnpm", "rex", "swift", "task", "uv", "xcrun",
];
/// Words that set a command up rather than being it.
const PREPARE: &[&str] = &[
    "cd", "export", "set", "source", ".", "unset", "ulimit", "mkdir", "sleep", "true", ":", "for",
    "case", "done", "fi", "esac", "}",
];
/// Words of the shell's own that a command can follow.
const KEYWORDS: &[&str] = &[
    "if", "then", "elif", "else", "while", "until", "do", "!", "{", "time",
];
/// Words that feed the command after the pipe.
const FEED: &[&str] = &["printf", "echo", "cat"];

/// A tool call, as far as judging how it ended needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Call {
    /// The tool, or for a shell command its program and subcommand.
    pub what: String,
    /// The skill at work when it was made.
    pub skill: Option<String>,
    /// The last command of a shell line, whose exit code is the line's.
    last: String,
    /// Whether a test, lint or build is anywhere in the line.
    checks: bool,
}

impl Call {
    pub fn tool(name: String) -> Self {
        Call {
            what: name,
            ..Call::default()
        }
    }

    pub fn shell(command: &str) -> Self {
        let parts = split(command);
        let labels: Vec<String> = parts
            .iter()
            .map(|(words, _)| program(words))
            .filter(|w| w.first().is_some_and(|w| !ENDS.contains(&&**w)))
            .map(label)
            .collect();
        Call {
            what: head(&parts),
            checks: labels.iter().any(|l| is_check(l)),
            last: labels.into_iter().next_back().unwrap_or_default(),
            skill: None,
        }
    }
}

/// What closes a loop or a test, and exits as the command before it did.
const ENDS: &[&str] = &["done", "fi", "esac", "}"];

/// `git -C ../x show HEAD` as `git show`, `cd a && cargo test` as
/// `cargo test`, `printf test | 1st pr log` as `1st pr log`.
fn head(parts: &[(Vec<String>, bool)]) -> String {
    let mut first = None;
    for (i, (words, piped)) in parts.iter().enumerate() {
        let words = program(words);
        let Some(name) = words.first() else { continue };
        first.get_or_insert_with(|| label(words));
        let feeds = *piped && FEED.contains(&&**name) && i + 1 < parts.len();
        if !PREPARE.contains(&&**name) && !feeds {
            return label(words);
        }
    }
    first.unwrap_or_else(|| "?".into())
}

/// A command's words after any `NAME=value` before it, and after a program
/// that only runs another (`mise exec -- cargo test`, `timeout 60 make`).
fn program(words: &[String]) -> &[String] {
    let words = assigned(words);
    match words {
        [a, rest @ ..] if KEYWORDS.contains(&&**a) && !rest.is_empty() => program(rest),
        [a, b, rest @ ..] if a == "mise" && (b == "exec" || b == "x") => {
            match rest.iter().position(|w| w == "--") {
                Some(i) if i + 1 < rest.len() => program(&rest[i + 1..]),
                _ => words,
            }
        }
        [a, time, rest @ ..] if a == "timeout" && !time.starts_with('-') && !rest.is_empty() => {
            program(rest)
        }
        [a, rest @ ..] if a == "env" && rest.first().is_some_and(|w| !w.starts_with('-')) => {
            program(rest)
        }
        _ => words,
    }
}

fn assigned(words: &[String]) -> &[String] {
    let skip = words
        .iter()
        .take_while(|w| {
            w.split_once('=').is_some_and(|(n, _)| {
                !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        })
        .count();
    &words[skip..]
}

fn label(words: &[String]) -> String {
    let name = words[0].rsplit('/').next().unwrap_or(&words[0]);
    let name: String = name.chars().take(24).collect();
    if !WITH_SUBCOMMAND.contains(&&*name) {
        return name;
    }
    let depth = if name == "1st" { 2 } else { 1 };
    let mut out = name;
    let mut rest = words[1..].iter();
    let mut found = 0;
    while found < depth {
        let Some(w) = rest.next() else { break };
        if w == "-C" {
            rest.next();
        } else if w.starts_with(|c: char| c.is_ascii_lowercase())
            && w.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
        {
            out = format!("{out} {w}");
            found += 1;
        } else if !w.starts_with(['-', '+']) || found > 0 {
            break;
        }
    }
    out
}

/// The simple commands of a line as words, each with whether a pipe follows.
/// Quotes hold a word together; a here-document ends the reading, since what
/// follows is its text.
fn split(command: &str) -> Vec<(Vec<String>, bool)> {
    let (mut out, mut words, mut word) = (Vec::new(), Vec::new(), String::new());
    let mut quote = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => word.push(c),
            (_, '\\') => {
                if let Some(next) = chars.next().filter(|n| *n != '\n') {
                    word.push(next);
                }
            }
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => quote = Some(c),
            (None, '<') if chars.peek() == Some(&'<') => break,
            (None, '#') if word.is_empty() => while chars.next_if(|c| *c != '\n').is_some() {},
            // `2>&1`, `>|` and `&>` redirect, and end nothing.
            (None, '&' | '|') if word.ends_with(['>', '<']) => word.push(c),
            (None, '&') if chars.peek() == Some(&'>') => word.push(c),
            (None, '&' | '|' | ';' | '\n' | '(' | ')') => {
                let double = chars.next_if_eq(&c).is_some();
                push(&mut words, &mut word);
                if !words.is_empty() {
                    out.push((std::mem::take(&mut words), c == '|' && !double));
                }
            }
            (None, c) if c.is_whitespace() => push(&mut words, &mut word),
            (None, c) => word.push(c),
        }
    }
    push(&mut words, &mut word);
    if !words.is_empty() {
        out.push((words, false));
    }
    out
}

fn push(words: &mut Vec<String>, word: &mut String) {
    if !word.is_empty() {
        words.push(std::mem::take(word));
    }
}

/// Programs that exit nonzero to report what they found in the code.
const CHECKS: &[&str] = &[
    "bats",
    "bun test",
    "cargo bench",
    "cargo build",
    "cargo check",
    "cargo clippy",
    "cargo fmt",
    "cargo nextest",
    "cargo run",
    "cargo test",
    "go test",
    "just check",
    "just test",
    "make",
    "npm test",
    "pytest",
    "ruff",
    "shellcheck",
    "swift build",
    "swift test",
    "swiftlint",
    "tsc",
    "xcodebuild",
];

/// A `task` is a project's own check or build.
fn is_check(label: &str) -> bool {
    CHECKS.contains(&label) || label.starts_with("task ")
}

/// Rust's and Python's test programs, run by a name of their own.
fn is_test_report(said: &str) -> bool {
    said.contains("test result: FAILED") || said.contains("\nFAILED (")
}

/// What a call that came back as an error was, by its exit code and output.
pub fn outcome(call: &Call, exit: Option<i32>, said: &str) -> Outcome {
    match (&*call.last, exit) {
        (
            "grep" | "rg" | "diff" | "cmp" | "test" | "[" | "git diff" | "git grep"
            | "git merge-base" | "pgrep",
            Some(1),
        ) => Outcome::Answer,
        // Its exit codes name the state it woke for: 15 is a passed pipeline.
        ("1st pr watch", Some(10..=15)) => Outcome::Answer,
        (_, Some(_)) if call.checks || is_test_report(said) => Outcome::Check,
        _ => Outcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_named_by_its_program_and_subcommand() {
        for (command, name) in [
            ("ls -la /tmp", "ls"),
            ("git -C ../x show HEAD:a", "git show"),
            ("git --no-pager log", "git log"),
            ("cd a/b && cargo test -q 2>&1 | tail -5", "cargo test"),
            ("FOO=1 BAR='x y' cargo +nightly fmt", "cargo fmt"),
            ("printf 'a | b\\n' | 1st pr log --tail 3", "1st pr log"),
            ("1st pr view 12", "1st pr view"),
            ("1st --help", "1st"),
            ("/usr/bin/python3 -I x.py", "python3"),
            ("# why\nrg foo", "rg"),
            ("cat > f <<'EOF'\ngit push\nEOF", "cat"),
            ("export A=1; mise exec node@24 -- npm test", "npm test"),
            ("mise exec", "mise exec"),
            ("timeout 60 env A=1 swift test", "swift test"),
            ("for f in a b; do rg x $f; done", "rg"),
            ("if git diff --quiet; then echo same; fi", "git diff"),
            ("task apple:check", "task apple:check"),
            ("cd /tmp", "cd"),
            ("", "?"),
        ] {
            assert_eq!(Call::shell(command).what, name, "{command}");
        }
    }

    #[test]
    fn an_exit_code_that_answers_is_no_failure() {
        let of = |command: &str, exit| outcome(&Call::shell(command), exit, "");
        assert_eq!(of("rg x", Some(1)), Outcome::Answer);
        assert_eq!(of("rg x", Some(2)), Outcome::Failed);
        assert_eq!(
            of("ls; for f in a; do rg x $f; done", Some(1)),
            Outcome::Answer
        );
        assert_eq!(of("rg x && ls y", Some(1)), Outcome::Failed);
        for redirected in ["rg x y 2>&1", "rg x &> out", "rg x >| out", "rg x &>> out"] {
            assert_eq!(of(redirected, Some(1)), Outcome::Answer, "{redirected}");
        }
        assert_eq!(of("rg x & ls y", Some(1)), Outcome::Failed);
        assert_eq!(of("1st pr watch 3", Some(15)), Outcome::Answer);
        assert_eq!(of("1st pr watch 3", Some(1)), Outcome::Failed);
        assert_eq!(of("cargo test", None), Outcome::Failed, "never ran");
        assert_eq!(
            outcome(&Call::tool("Read".into()), None, ""),
            Outcome::Failed
        );
    }

    #[test]
    fn a_check_that_says_no_is_no_failure() {
        let of = |command: &str, said| outcome(&Call::shell(command), Some(1), said);
        assert_eq!(of("cd a && cargo test -q | tail -5", ""), Outcome::Check);
        assert_eq!(of("task apple:check > out; tail out", ""), Outcome::Check);
        assert_eq!(
            of("./deps/it-3f", "test result: FAILED. 1 passed"),
            Outcome::Check
        );
    }
}
