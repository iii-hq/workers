// Copyright (c) 2026 T3 Tools Inc.
// Ported from T3 Code (https://github.com/pingdotgg/t3code), MIT License: see
// `harness/NOTICE`.

//! Which pull requests a shell command opened, read from the command and what
//! it printed. T3 Code's rule (`changeRequestsCreatedBy`), and three cases
//! more: a pull request that `gh pr create` says existed already, one that a
//! command such as `gh pr view` may have printed after the create command
//! failed, and one that opens nothing, such as a dry run.
//!
//! Commands and output are anybody's text: every step is one pass over it.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::item::{LinkItemInput, LinkSource, LinkedItem, PULL_REQUEST};

pub(super) fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// A create command anywhere, in quotes too.
static MENTIONS_CREATE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b(?:gh\s+pr|glab\s+mr)\s+(?:create|new)\b"));
/// Words that run the command after them, such as `timeout 60` and
/// `env -u GITHUB_TOKEN`.
const WRAPPERS: &str =
    r"env(?:[^\S\n]+(?:-u[^\S\n]*|--unset(?:=|[^\S\n]+))\w+)*|time|nohup|timeout\s+\S+";
/// A create command where a shell starts one, past `NAME=value` assignments
/// and [`WRAPPERS`]. Anywhere else, as in
/// `echo "gh pr create"`, it is text.
static RUNS_CREATE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        &[
            r"(?:^|[;&|({`\n]|\b(?:do|then|else|if|elif|while|until)\s)\s*",
            r"(?:(?:\w+=(?:\$\([^()]*\)|\S)*|!|",
            WRAPPERS,
            r")[^\S\n]+)*",
            r"(?:\S*/)?(?:(?P<github>gh\s+pr)|glab\s+mr)\s+(?:create|new)",
        ]
        .concat(),
    )
});
/// A create command that ends well only when it opened something, at the start
/// of a command: `echo $(gh pr create)` ends well in any case.
pub(super) static STARTS_CREATE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        &[
            r"^\s*(?:(?:\w+=\S*|",
            WRAPPERS,
            r")[^\S\n]+)*(?:\w+=\$\()?\s*",
            r"(?:\S*/)?(?:gh\s+pr|glab\s+mr)\s+(?:create|new)\b",
        ]
        .concat(),
    )
});
/// `-R owner/name`, which can stand between the words of a command.
const REPO: &str = r"(?:(?:-R|--repo)[=\s]*\S+\s+)?";
/// Commands that print other pull requests' addresses, so output beside them
/// proves nothing.
static LISTS: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"\b(?:gh\s+{REPO}(?:pr\s+{REPO}(?:list|ls|status)|search\s+prs|api)|glab\s+{REPO}(?:mr\s+{REPO}(?:list|ls)|api))\b"
    ))
});
/// Commands that print the address of one pull request, which is the branch's
/// own when they name none. A `view` prints whatever it is asked for.
pub(super) static SHOWS: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"\b(?:gh\s+{REPO}pr\s+{REPO}(?:(?P<view>view)|edit|comment)|glab\s+{REPO}mr\s+{REPO}(?:(?P<show>view|show)|update|note|comment|merge|accept|close|reopen))(?:\s|$)"
    ))
});
static REPEATS: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(?:for|while|until|xargs|watch)\b"));
/// `&` by itself, not the one of `&&`, `2>&1` or `&>log`.
pub(super) static BACKGROUND: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:^|[^>&])&(?:[^>&]|$)"));
/// Codex runs each command as `/bin/zsh -lc <script>`, quoting the script in
/// pieces such as `"a "'`b`'" c"`.
static SHELL_WRAPPER: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"(?s)^\s*(?:\S*/)?(?:ba|z|da|k)?sh\s+(?:-\w+\s+(?:pipefail\s+)?)*-\w*c\s+(["'].*)$"#)
});
static WORD_PIECE: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?s)"((?:\\.|[^"\\])*)"|'([^']*)'|\\(.)|([^"'\\]+|.)"#));
static QUOTED_ESCAPE: LazyLock<Regex> = LazyLock::new(|| regex(r#"\\(["\\$`])"#));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?:^|[\s#/=("'])([0-9]+)"#));

/// Whether `command` can have created a pull request at all.
pub(super) fn mentions_create(command: &str) -> bool {
    MENTIONS_CREATE.is_match(command)
}

/// The pull request `line` names, as [`item`] reads it.
pub(super) fn pull_request(line: &str, provider: Option<&str>) -> Option<LinkedItem> {
    item(line, provider).filter(|item| item.kind == PULL_REQUEST)
}

/// The item `line` names, when it is an address and nothing else. `provider`
/// is the caller's word for the service.
pub(super) fn item(line: &str, provider: Option<&str>) -> Option<LinkedItem> {
    let line = line.trim();
    if !(line.starts_with("https://") || line.starts_with("http://"))
        || line.contains(char::is_whitespace)
    {
        return None;
    }
    let input = LinkItemInput {
        url: Some(line.into()),
        provider: provider.map(str::to_string),
        ..LinkItemInput::default()
    };
    input.into_item(LinkSource::Created, 0).ok()
}

/// The pull requests a shell command opened: addresses on lines of their own
/// in the output of a command that runs a service's create command. One the
/// command also names, as `gh pr view 12` does, existed before it ran, and so
/// did one that gh says so of, in the output or in `errors`. More addresses
/// than create commands means something else printed some, so none are taken.
/// Neither is one that no more lines have than [`may_show`] says.
pub(super) fn created_by(command: &str, output: &str, errors: &str) -> Vec<LinkedItem> {
    if !mentions_create(command) {
        return Vec::new();
    }
    let script = script_of(command);
    let code = code_of(&script);
    let creates = creates_in(&code);
    if creates.is_empty() {
        return Vec::new();
    }
    let Some(shown) = may_show(&code) else {
        return Vec::new();
    };
    let others = beside_creates(&script);
    let named = numbers_in(&others);
    // Only the service whose create command ran can have a new one.
    let services =
        ["github", "gitlab"].map(|service| creates.contains(&service).then_some(service));
    let mut created: Vec<LinkedItem> = Vec::new();
    let mut lines: HashMap<String, usize> = HashMap::new();
    for item in output.lines().filter_map(|line| pull_request(line, None)) {
        let count = lines.entry(item.id.clone()).or_default();
        *count += 1;
        if *count == 1 {
            created.push(item);
        }
    }
    let mut existed = existed_in(output);
    existed.extend(existed_in(errors));
    created.retain(|item| {
        services.contains(&Some(item.provider.as_str()))
            && !named.contains(item.key.as_str())
            && !existed.contains(&item.id)
            && lines[&item.id] > shown
    });
    if created.len() > creates.len() {
        created.clear();
    }
    created
}

/// The ids of the pull requests that gh says a branch has already.
fn existed_in(text: &str) -> HashSet<String> {
    let after = text.lines().skip(1);
    text.lines()
        .zip(after)
        .filter(|(line, _)| line.trim_end().ends_with("already exists:"))
        .filter_map(|(_, next)| Some(pull_request(next, None)?.id))
        .collect()
}

/// How many lines the commands of `code` may have printed that show a pull
/// request which was there: the create command may have failed, as it does on a
/// branch that has its own. One that names it by its number is no matter, and
/// one that only runs once a create command ended well shows the new one.
/// Nothing when there is no telling how many: beside a list or a `view`, and
/// when they may run or be printed again.
fn may_show(code: &str) -> Option<usize> {
    let mut shown = 0;
    for list in code.split(['\n', ';', '|']) {
        let mut created = false;
        for part in list.split("&&") {
            let creates = !creates_in(part).is_empty();
            if !creates && LISTS.is_match(part) {
                return None;
            }
            for show in SHOWS.captures_iter(part) {
                let end = show.get(0).map_or(part.len(), |all| all.end());
                let of = part[end..].split_whitespace().next().unwrap_or_default();
                let its_own = !of.starts_with(|c: char| c.is_alphanumeric());
                if (created && its_own) || (!creates && !numbers_in(of).is_empty()) {
                    continue;
                }
                if show.name("view").or(show.name("show")).is_some() {
                    return None;
                }
                shown += 1;
            }
            created |= creates && STARTS_CREATE.is_match(part) && !BACKGROUND.is_match(part);
        }
    }
    let once = !code.contains(['|', '`']) && !code.contains("$(") && !REPEATS.is_match(code);
    (shown == 0 || once).then_some(shown)
}

/// The service of each create command that `code` runs.
pub(super) fn creates_in(code: &str) -> Vec<&'static str> {
    let mut found = RUNS_CREATE.captures_iter(code).peekable();
    let mut creates = Vec::new();
    while let Some(create) = found.next() {
        let next = found.peek().and_then(|next| next.get(0));
        let end = create.get(0).map_or(code.len(), |all| all.end());
        let rest = &code[end..next.map_or(code.len(), |all| all.start())];
        // The subcommand must end its word: `gh pr create#x` is another.
        let ends = |c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | ')');
        if !rest.is_empty() && !rest.starts_with(ends) {
            continue;
        }
        let own = rest.split(['\n', ';', '|', '&']).next().unwrap_or(rest);
        if own.split_whitespace().any(opens_nothing) {
            continue;
        }
        creates.push(match create.name("github") {
            Some(_) => "github",
            None => "gitlab",
        });
    }
    creates
}

/// A flag with which a create command prints something else, or leaves the
/// rest to a browser.
fn opens_nothing(flag: &str) -> bool {
    matches!(flag, "--dry-run" | "--help" | "-h" | "--web" | "-w")
}

/// The numbers `text` names, as `120`, `#120` or the end of an address.
fn numbers_in(text: &str) -> HashSet<&str> {
    NUMBER
        .captures_iter(text)
        .filter_map(|found| found.get(1))
        .filter(|number| {
            text[number.end()..].chars().next().is_none_or(|c| {
                c.is_whitespace()
                    || matches!(c, ')' | ';' | '&' | '|' | '/' | '"' | '\'' | '#' | '?')
            })
        })
        .map(|number| number.as_str())
        .collect()
}

/// The script a command runs, unwrapped from `sh -lc`.
pub(super) fn script_of(command: &str) -> Cow<'_, str> {
    let Some(wrapped) = SHELL_WRAPPER
        .captures(command)
        .and_then(|found| found.get(1))
    else {
        return Cow::Borrowed(command);
    };
    let mut script = String::new();
    for piece in WORD_PIECE.captures_iter(wrapped.as_str()) {
        if let Some(double) = piece.get(1) {
            script.push_str(&QUOTED_ESCAPE.replace_all(double.as_str(), "$1"));
        } else if let Some(other) = piece.get(2).or(piece.get(3)).or(piece.get(4)) {
            script.push_str(other.as_str());
        }
    }
    Cow::Owned(script)
}

// ── what a script carries ──

enum Carried {
    Escape,
    /// A quoted string or a comment.
    Text,
    /// A heredoc's body, and where it was opened.
    Heredoc {
        opener: usize,
    },
}

/// The next `byte` from `from` on, or the script's end.
fn find(script: &[u8], from: usize, byte: u8) -> usize {
    let from = from.min(script.len());
    let at = script[from..].iter().position(|b| *b == byte);
    at.map_or(script.len(), |at| from + at)
}

/// The heredoc opened at `at`: where its opener ends, and its tag.
fn heredoc_opener(script: &[u8], at: usize) -> Option<(usize, &[u8])> {
    let rest = script.get(at..)?.strip_prefix(b"<<")?;
    let rest = rest.strip_prefix(b"-").unwrap_or(rest);
    let blanks = rest.iter().take_while(|b| matches!(b, b' ' | b'\t'));
    let rest = &rest[blanks.count()..];
    let quote = rest.first().copied().filter(|b| matches!(b, b'"' | b'\''));
    let rest = &rest[usize::from(quote.is_some())..];
    let word = rest
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_');
    let (tag, rest) = rest.split_at(word.count());
    let rest = match quote {
        Some(quote) => rest.strip_prefix(&[quote])?,
        None => rest,
    };
    (!tag.is_empty()).then_some((script.len() - rest.len(), tag))
}

/// Where a heredoc's body ends that starts after the newline at `line`: at
/// the end of its last line, or of the script.
fn heredoc_body_end(script: &[u8], mut line: usize, tag: &[u8]) -> usize {
    loop {
        let end = find(script, line + 1, b'\n');
        if end == script.len() || script[line + 1..end].trim_ascii() == tag {
            return end;
        }
        line = end;
    }
}

/// Where a double-quoted string opened at `at` ends. A heredoc that `$(`
/// opens inside it is read first. `last_line` is the script's last newline.
fn double_quote_end(script: &[u8], at: usize, last_line: usize) -> usize {
    let mut index = at + 1;
    while index < script.len() {
        match script[index] {
            b'"' => return index + 1,
            b'\\' => index += 2,
            b'$' if script[index..].starts_with(b"$(") => {
                let mut opener = index + 2;
                while opener < script.len()
                    && !matches!(script[opener], b'"' | b'(' | b')')
                    && !script[opener..].starts_with(b"<<")
                {
                    opener += 1;
                }
                index = match heredoc_opener(script, opener) {
                    Some((end, tag)) if end <= last_line => {
                        heredoc_body_end(script, find(script, end, b'\n'), tag)
                    }
                    _ => index + 2,
                };
            }
            _ => index += 1,
        }
    }
    script.len()
}

/// The text a script carries rather than runs, in one pass from left to right
/// as the shell reads it. A `#` opens a comment only at the start of a word.
/// An unclosed quote carries the rest.
fn carried(script: &str) -> Vec<(Range<usize>, Carried)> {
    let text = script;
    let script = script.as_bytes();
    let last_line = script.iter().rposition(|b| *b == b'\n').unwrap_or(0);
    let mut pieces = Vec::new();
    let mut pending: Vec<(usize, &[u8])> = Vec::new();
    let mut word_start = true;
    let mut index = 0;
    while index < script.len() {
        let rest = &script[index..];
        let (end, kind) = match rest[0] {
            b'\n' if !pending.is_empty() => {
                for (opener, tag) in pending.drain(..) {
                    if index < script.len() {
                        let end = heredoc_body_end(script, index, tag);
                        pieces.push((index..end, Carried::Heredoc { opener }));
                        index = end;
                    }
                }
                continue;
            }
            b'\\' => {
                let escaped = text[index + 1..].chars().next();
                let end = index + 1 + escaped.map_or(0, char::len_utf8);
                (end, Carried::Escape)
            }
            b'$' if rest.starts_with(b"$'") => {
                let mut end = index + 2;
                while end < script.len() && script[end] != b'\'' {
                    end += if script[end] == b'\\' { 2 } else { 1 };
                }
                (end + 1, Carried::Text)
            }
            b'\'' => (find(script, index + 1, b'\'') + 1, Carried::Text),
            b'"' => (double_quote_end(script, index, last_line), Carried::Text),
            b'#' if word_start => (find(script, index, b'\n'), Carried::Text),
            // A here-string, not a heredoc whose tag starts after its second `<`.
            b'<' if rest.starts_with(b"<<<") => {
                index += 3;
                word_start = false;
                continue;
            }
            byte => {
                if let Some((end, tag)) = heredoc_opener(script, index) {
                    pending.push((index, tag));
                    index = end;
                    word_start = false;
                } else {
                    word_start =
                        byte.is_ascii_whitespace() || matches!(byte, b';' | b'&' | b'|' | b'(');
                    index += 1;
                }
                continue;
            }
        };
        let end = end.min(script.len());
        pieces.push((index..end, kind));
        index = end;
        word_start = false;
    }
    pieces
}

/// The commands a script runs, without the text it carries.
pub(super) fn code_of(script: &str) -> String {
    code_with(script, |_| "''".into())
}

/// The same, with `kept` of each text in its place.
pub(super) fn code_with(script: &str, kept: impl Fn(&str) -> String) -> String {
    let mut code = String::with_capacity(script.len());
    let mut at = 0;
    for (range, kind) in carried(script) {
        code.push_str(&script[at..range.start]);
        at = range.end;
        match kind {
            // The line goes on.
            Carried::Escape if &script[range.clone()] == "\\\n" => code.push(' '),
            Carried::Escape => code.push_str(&script[range]),
            Carried::Text => code.push_str(&kept(&script[range])),
            Carried::Heredoc { .. } => {}
        }
    }
    code.push_str(&script[at..]);
    code
}

/// What the commands of a script that create nothing say, with the text they
/// carry: a heredoc's body goes with the command that opened it.
fn beside_creates(script: &str) -> String {
    let mut masked = script.as_bytes().to_vec();
    let mut bodies = Vec::new();
    for (range, kind) in carried(script) {
        masked[range.clone()].fill(b'_');
        if let Carried::Heredoc { opener } = kind {
            bodies.push((range, opener));
        }
    }
    let mut others = String::new();
    // Bodies already left out where they stand, and given to their command.
    let (mut skipped, mut given) = (0, 0);
    let mut start = 0;
    while start <= masked.len() {
        let rest = &masked[start..];
        let len = (0..rest.len())
            .find(|at| matches!(rest[*at], b';' | b'|' | b'\n') || rest[*at..].starts_with(b"&&"))
            .unwrap_or(rest.len());
        let end = start + len;
        let mut command = String::new();
        let mut at = start;
        while let Some((body, _)) = bodies.get(skipped).filter(|(body, _)| body.start < end) {
            command.push_str(&script[at..body.start]);
            at = body.end;
            skipped += 1;
        }
        command.push_str(&script[at..end]);
        while let Some((body, _)) = bodies.get(given).filter(|(_, opener)| *opener < end) {
            command.push_str(&script[body.clone()]);
            given += 1;
        }
        if creates_in(&code_of(&command)).is_empty() {
            others.push_str(&command);
            others.push('\n');
        }
        let separator = if rest[len..].starts_with(b"&&") { 2 } else { 1 };
        start = end + separator;
    }
    others
}
