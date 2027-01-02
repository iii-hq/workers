//! A link and a path by the name a person would say.
//!
//! `https://github.com/iii-hq/app/pull/200` is said "github.com", and
//! `src/voice/Speaker.kt` "Speaker.kt". Nothing is put in the place of anything:
//! letters are left out, so what is said is still found where it was written.
//! `tests/fixtures/spoken-examples.json` has the rule and its examples; the iii
//! app reads the same.

use crate::speech_text::Prose;

/// One character, its place in the message, and whether it is inline code.
pub type Letter = (char, usize, bool);

const WEB: [&str; 8] = ["http", "https", "ws", "wss", "ftp", "ftps", "sftp", "ssh"];

/// Folders that everybody names so: what has one of them before its last part
/// is a path.
const FOLDERS: [&str; 14] = [
    "src",
    "lib",
    "libs",
    "node_modules",
    "bin",
    "dist",
    "pkg",
    "crates",
    ".github",
    ".git",
    ".claude",
    ".config",
    "usr",
    "tmp",
];

/// Folders whose names are ordinary words too: they make a path from three
/// parts on. "public/private" read as "private" says something else, while a
/// path read whole only takes longer.
const FOLDERS_FROM_THREE: [&str; 25] = [
    "public",
    "internal",
    "include",
    "target",
    "var",
    "tests",
    "docs",
    "assets",
    "components",
    "packages",
    "resources",
    "scripts",
    "hooks",
    "configs",
    "vendor",
    "utils",
    "fixtures",
    "migrations",
    "workflows",
    "cmd",
    "apps",
    "services",
    "modules",
    "controllers",
    "templates",
];

/// Ordinary words that go with those. What ends in one of either, as
/// "public/private/protected", is a list and not a path.
const WORDS: [&str; 45] = [
    "private",
    "protected",
    "external",
    "exclude",
    "source",
    "actual",
    "expected",
    "let",
    "const",
    "static",
    "final",
    "shared",
    "global",
    "local",
    "remote",
    "server",
    "client",
    "code",
    "test",
    "lint",
    "build",
    "deploy",
    "read",
    "write",
    "dst",
    "dest",
    "all",
    "none",
    "true",
    "false",
    "null",
    "undefined",
    "on",
    "off",
    "get",
    "post",
    "put",
    "patch",
    "delete",
    "info",
    "warn",
    "error",
    "debug",
    "asc",
    "desc",
];

/// How the name of a branch begins, in inline code.
const BRANCHES: [&str; 10] = [
    "feat", "feature", "fix", "bugfix", "hotfix", "chore", "refactor", "release", "origin",
    "upstream",
];

/// How the name of a file ends.
const ENDINGS: [&str; 91] = [
    "rs",
    "kt",
    "kts",
    "java",
    "swift",
    "m",
    "mm",
    "ts",
    "tsx",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "json",
    "json5",
    "jsonl",
    "yaml",
    "yml",
    "toml",
    "md",
    "mdx",
    "txt",
    "html",
    "htm",
    "css",
    "scss",
    "less",
    "vue",
    "svelte",
    "py",
    "rb",
    "go",
    "c",
    "h",
    "cc",
    "cpp",
    "hpp",
    "cs",
    "php",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "bat",
    "sql",
    "lock",
    "xml",
    "svg",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "ico",
    "pdf",
    "csv",
    "tsv",
    "log",
    "env",
    "ini",
    "cfg",
    "conf",
    "gradle",
    "properties",
    "plist",
    "proto",
    "graphql",
    "wasm",
    "zip",
    "tar",
    "gz",
    "tgz",
    "apk",
    "aab",
    "ipa",
    "dmg",
    "deb",
    "rpm",
    "exe",
    "dll",
    "mp3",
    "wav",
    "ogg",
    "opus",
    "mp4",
    "mov",
    "webm",
    "ipynb",
    "patch",
    "diff",
];

/// What parts a word from the next, inside a run without spaces.
const APART: &str = "\"'`<>()[]{}|,;=“”‘’«»";
/// What ends a sentence, or goes with it.
const TRAILS: &str = ".,;:!?…。！？";

/// `letters` without what of a link or a path is not said. `whole` keeps a word
/// as it is; without `links` nothing is said of an address.
pub fn shorten(letters: Vec<Letter>, links: bool, whole: impl Fn(&str) -> bool) -> Prose {
    let mut said = Prose::with_capacity(letters.len());
    for run in letters.chunk_by(|(a, ..), (b, ..)| a.is_whitespace() == b.is_whitespace()) {
        let keep = match run[0].0.is_whitespace() {
            // One space where an address went between two.
            true => vec![links || said.last().is_none_or(|(c, _)| *c != ' '); run.len()],
            false => said_of(run, links, &whole),
        };
        let kept = run.iter().zip(keep).filter(|(_, keep)| *keep);
        said.extend(kept.map(|((c, at, _), _)| (*c, *at)));
    }
    said
}

/// Whether what stands at the end of a text that still grows may be read
/// otherwise once it is whole.
pub fn may_change(word: &str) -> bool {
    word.contains(['/', '\\', '@']) || word.contains("://") || word.ends_with(':')
}

/// Which characters of `run`, which has no spaces, are said.
fn said_of(run: &[Letter], links: bool, whole: &impl Fn(&str) -> bool) -> Vec<bool> {
    let chars: Vec<char> = run.iter().map(|(c, ..)| *c).collect();
    let mut keep = vec![true; run.len()];
    let mut from = 0;
    while from < chars.len() {
        if let Some((start, end)) = link(&chars, from) {
            words(run, &chars, from..start, links, whole, &mut keep);
            let said = said_of_link(&chars[start..end]);
            for (at, keep) in keep[start..end].iter_mut().enumerate() {
                *keep = links && said.contains(&at);
            }
            from = end;
        } else {
            words(run, &chars, from..chars.len(), links, whole, &mut keep);
            break;
        }
    }
    keep
}

/// The next `scheme://…` from `from` on, without what closes a bracket or a
/// sentence around it.
fn link(chars: &[char], from: usize) -> Option<(usize, usize)> {
    let named = |c: &&char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.');
    let mut from = from;
    let (start, mark) = loop {
        let mark = (from..chars.len().saturating_sub(2))
            .find(|&at| chars[at..].starts_with(&[':', '/', '/']))?;
        let run = mark - chars[from..mark].iter().rev().take_while(named).count();
        // It begins with a letter: "2.https://…" is the second of a list.
        let first = chars[run..mark].iter().position(char::is_ascii_alphabetic);
        if let Some(first) = first {
            break (run + first, mark);
        }
        // Not a scheme: look behind it.
        from = mark + 3;
    };
    let closes = |c: char| "\"<>|`“”«»".contains(c);
    let mut end = mark + 3;
    // Where the last run of letters that may name a scheme begins.
    let mut name = end;
    while end < chars.len() && !closes(chars[end]) {
        // `https://a.test/x,https://b.test/y`
        if name > mark + 3
            && chars[name - 1] == ','
            && chars[name].is_ascii_alphabetic()
            && chars[end..].starts_with(&[':', '/', '/'])
        {
            end = name - 1;
            break;
        }
        if !named(&&chars[end]) {
            name = end + 1;
        }
        end += 1;
    }
    // How many more of each bracket close in it than open.
    let mut open = [('(', ')', 0_i64), ('[', ']', 0), ('{', '}', 0)];
    for c in &chars[start..end] {
        for (opens, closes, more) in &mut open {
            *more += i64::from(c == closes) - i64::from(c == opens);
        }
    }
    while end > mark + 3 {
        let last = chars[end - 1];
        let more = match open.iter_mut().find(|(_, closes, _)| *closes == last) {
            Some((.., more)) => more,
            _ if TRAILS.contains(last) || matches!(last, '\'' | '*' | '_' | '’') => {
                end -= 1;
                continue;
            }
            _ => break,
        };
        // One that the address itself opened belongs to it.
        if *more <= 0 {
            break;
        }
        *more -= 1;
        end -= 1;
    }
    Some((start, end))
}

type Span = std::ops::Range<usize>;

/// The part of a link that is said: the site, or the last name of what is not
/// on the web.
fn said_of_link(link: &[char]) -> Span {
    let mark = link.iter().position(|c| *c == ':').unwrap_or_default();
    let scheme: String = link[..mark].iter().collect::<String>().to_ascii_lowercase();
    let from = mark + 3;
    let until = |from: usize, ends: &str| {
        let end = link[from..].iter().position(|c| ends.contains(*c));
        end.map_or(link.len(), |at| from + at)
    };
    let authority = from..until(from, "/?#");
    // Never who signs in, nor their password.
    let user = link[authority.clone()].iter().rposition(|c| *c == '@');
    let host = authority.start + user.map_or(0, |at| at + 1)..authority.end;
    let mut said = host.clone();
    if !WEB.contains(&scheme.as_str()) {
        said = last_name(link, host.start..until(from, "?#"));
    }
    if said.start == host.start {
        said = site(link, said);
    }
    match (said.is_empty(), user) {
        (false, _) => said,
        (true, None) => 0..link.len(),
        (true, Some(_)) => 0..mark,
    }
}

/// `host` without `www.` and without its port.
fn site(chars: &[char], host: Span) -> Span {
    let Span { mut start, mut end } = host;
    // `[::1]:3000`
    if chars[start..end].first() == Some(&'[') {
        let close = chars[start..end].iter().position(|c| *c == ']');
        return start..close.map_or(end, |at| start + at + 1);
    }
    if let Some(colon) = chars[start..end].iter().position(|c| *c == ':') {
        end = start + colon;
    }
    let www = ['w', 'w', 'w', '.'];
    let begins = chars[start..end].iter().map(char::to_ascii_lowercase);
    if begins.take(4).eq(www) && end - start > 4 {
        start += 4;
    }
    start..end
}

/// The last part of `path` that has a name; empty when none has.
fn last_name(chars: &[char], path: Span) -> Span {
    let slash = |c: &char| matches!(c, '/' | '\\');
    let mut end = path.end;
    while end > path.start && slash(&chars[end - 1]) {
        end -= 1;
    }
    let part = &chars[path.start..end];
    let start = path.start + part.iter().rposition(slash).map_or(0, |at| at + 1);
    let named = chars[start..end].iter().any(|c| c.is_alphanumeric());
    if named { start..end } else { start..start }
}

/// The words of `span`, each by its own name.
fn words(
    run: &[Letter],
    chars: &[char],
    span: Span,
    links: bool,
    whole: &impl Fn(&str) -> bool,
    keep: &mut [bool],
) {
    let mut at = span.start;
    while at < span.end {
        if APART.contains(chars[at]) {
            at += 1;
            continue;
        }
        let len = chars[at..span.end].iter().position(|c| APART.contains(*c));
        let mut end = len.map_or(span.end, |len| at + len);
        let next = end;
        while end > at && TRAILS.contains(chars[end - 1]) {
            end -= 1;
        }
        let word = at..end;
        let text: String = chars[word.clone()].iter().collect();
        if end > at && !whole(&text) {
            let code = run[at].2;
            if let Some(said) = said_of_word(&chars[word.clone()], code, links) {
                for (place, keep) in keep[word].iter_mut().enumerate() {
                    *keep = said.contains(&place);
                }
            }
        }
        at = next;
    }
}

/// The part of `word` that is said; `None`: all of it. Without `links` nothing of
/// an address.
fn said_of_word(word: &[char], code: bool, links: bool) -> Option<Span> {
    let text: String = word.iter().collect();
    let all = 0..word.len();
    if let Some(at) = word.iter().position(|c| *c == '@') {
        let host = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
        // `git@github.com:acme/shop.git`; an address of mail has no path.
        let colon = word[at + 1..].iter().position(|c| *c == ':');
        let colon = colon.map(|len| at + 1 + len);
        if let Some(colon) = colon.filter(|colon| colon + 1 < word.len())
            && at > 0
            && colon > at + 1
            && word[..at].iter().chain(&word[at + 1..colon]).all(host)
        {
            return Some(if links { at + 1..colon } else { 0..0 });
        }
    }
    let drive = word.len() > 2
        && word[0].is_ascii_alphabetic()
        && word[1] == ':'
        && matches!(word[2], '\\' | '/');
    let marked = ["~/", "./", "../"]
        .iter()
        .any(|mark| text.starts_with(mark));
    if drive || marked {
        let from = if drive { 2 } else { 0 };
        let said = last_name(word, from..word.len());
        return (!said.is_empty()).then_some(said);
    }
    if !word.contains(&'/') {
        return None;
    }
    let parts: Vec<&str> = text.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    let digits = |part: &&str| part.chars().all(|c| c.is_ascii_digit());
    if parts.iter().all(digits) {
        return None;
    }
    if word[0] == '/' {
        return Some(last_name(word, all)).filter(|said| !said.is_empty());
    }
    if word[0] == '@' && parts.len() == 2 {
        return None;
    }
    if is_domain(parts[0]) {
        let end = word.iter().position(|c| *c == '/').unwrap_or(word.len());
        return Some(if links { site(word, 0..end) } else { 0..0 });
    }
    let (last, before) = parts.split_last()?;
    let one_of = |names: &[&str], part: &str| names.iter().any(|it| it.eq_ignore_ascii_case(part));
    let has = |names: &[&str]| before.iter().any(|part| one_of(names, part));
    let two = parts.len() == 2;
    let a_word = one_of(&WORDS, last);
    // Without one of these it is read whole. That only takes longer, while
    // "deny" of "allow/deny" says something else.
    let in_a_folder = has(&FOLDERS) && !(two && (a_word || one_of(&FOLDERS, last)));
    let deep = !two && !a_word && !one_of(&FOLDERS_FROM_THREE, last);
    let of_a_file = |part: &&str| is_file(part);
    let is_a_file = is_file(last) && !parts.iter().all(of_a_file) && !are_names(&parts);
    let joined = parts.iter().filter(|part| part.contains('_')).count();
    let path = in_a_folder
        || is_a_file
        || text.ends_with('/')
        || (deep && has(&FOLDERS_FROM_THREE))
        || (!two && joined > 0 && joined < parts.len())
        || (code && one_of(&BRANCHES, parts[0]) && last.contains('-'));
    path.then(|| last_name(word, all))
        .filter(|said| !said.is_empty())
}

/// `github.com` and `www.example.com:8080`: a dot inside, letters after the
/// last one, and not the name of a file.
fn is_domain(part: &str) -> bool {
    let host = part.split(':').next().unwrap_or(part);
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    let Some((name, end)) = host.rsplit_once('.') else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with('.')
        && host.chars().all(plain)
        && end.len() > 1
        && end.chars().all(|c| c.is_ascii_alphabetic())
        && !is_file(host)
}

/// `Speaker.kt`, `sync.ts:42` and `.gitignore`.
fn is_file(part: &str) -> bool {
    let name = part.split([':', '#']).next().unwrap_or(part);
    let Some((before, end)) = name.rsplit_once('.') else {
        return false;
    };
    // `.gitignore`, and not `.NET`.
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let hidden = before.is_empty() && end.len() > 1 && end != "net" && end.chars().all(plain);
    hidden || (!before.is_empty() && ENDINGS.contains(&end.to_ascii_lowercase().as_str()))
}

/// `Deno/Node.js`: what is written like two products is not a file in a folder.
fn are_names(parts: &[&str]) -> bool {
    let capital = |part: &&str| part.chars().next().is_some_and(char::is_uppercase);
    parts.len() == 2 && parts.iter().all(capital) && parts[1].ends_with(".js")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Examples {
        folders: Vec<String>,
        folders_from_three: Vec<String>,
        words: Vec<String>,
        branches: Vec<String>,
        endings: Vec<String>,
        examples: Vec<(String, String)>,
        code: Vec<(String, String)>,
    }

    fn fixture() -> Examples {
        serde_json::from_str(include_str!("../tests/fixtures/spoken-examples.json")).unwrap()
    }

    fn said(text: &str, code: bool) -> String {
        let letters = text.char_indices().map(|(at, c)| (c, at, code)).collect();
        let prose = shorten(letters, true, |_| false);
        assert!(prose.is_sorted_by_key(|(_, at)| *at), "{prose:?}");
        prose.into_iter().map(|(c, _)| c).collect()
    }

    #[test]
    fn a_link_and_a_path_are_said_by_their_names() {
        let fixture = fixture();
        assert_eq!(fixture.folders, FOLDERS, "the app reads the same list");
        let from_three = fixture.folders_from_three;
        assert_eq!(
            from_three, FOLDERS_FROM_THREE,
            "the app reads the same list"
        );
        assert_eq!(fixture.words, WORDS, "the app reads the same list");
        assert_eq!(fixture.branches, BRANCHES, "the app reads the same list");
        assert_eq!(fixture.endings, ENDINGS, "the app reads the same list");
        let mut wrong = Vec::new();
        for (code, examples) in [(false, fixture.examples), (true, fixture.code)] {
            for (text, wanted) in examples {
                let said = said(&text, code);
                if said != wanted {
                    wrong.push(format!("{text}: {said}, not {wanted}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_long_message_of_marks_takes_no_time_and_no_stack() {
        for text in [
            "://",
            "a://",
            "https://a",
            "a://a,",
            "a://a\"",
            ")",
            "@",
            "/",
            "a/",
            "a.",
            "1://",
        ] {
            let many = text.repeat(262_144 / text.len());
            for text in [many.clone(), format!("https://a{many}")] {
                let began = std::time::Instant::now();
                assert!(!said(&text, false).is_empty());
                let took = began.elapsed();
                assert!(
                    took < std::time::Duration::from_secs(1),
                    "{text:.20}: {took:?}"
                );
            }
        }
    }

    #[test]
    fn nothing_breaks_on_what_is_half_an_address() {
        for text in [
            "://",
            "http://",
            "https:///",
            "a://",
            "@:/",
            "~/",
            "../..",
            "/",
            "//",
            "C:\\",
            "@/x",
            "http://[::1]:3000/x",
            "x@y:",
            "https://user:pass@example.com/a",
            "https://user:pass@",
            "redis://:pass@:6379",
            "redis://:6379",
            "é/ü/ñ.rs",
        ] {
            let said = said(text, false);
            assert!(!said.is_empty(), "{text}");
            assert!(!said.contains("pass"), "{said}");
        }
    }
}
