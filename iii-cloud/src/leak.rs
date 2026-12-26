//! What a fix would take to GitHub, read for secrets before it goes: the lines it adds, in every
//! commit that goes, and the commits' messages. The answer says where a secret is and of what
//! kind, never the secret.
//!
//! Two things are one: a value of the project that the machine knows, when it reads as a secret,
//! and a key of a known format. What a branch of origin already has in its files is not.

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::path::Path;

use iii_secret_shapes::SHAPES;

use crate::error::{CloudError, Res};
use crate::tool;

/// Whether a file is there to hold secrets, by a name on its way: a fix neither changes it with no OK
/// nor sends a new one. Any other file goes by what is in it, the code of a login (`auth.ts`) and a
/// `config` folder too, which `iii_open_files` closes to who reads with no OK.
pub(crate) fn holds_secrets(path: &Path) -> bool {
    path.components().any(|part| {
        let name = part.as_os_str().to_str().map(str::to_lowercase);
        name.is_none_or(|name| names_secrets(&name))
    })
}

/// `name`: in lowercase.
fn names_secrets(name: &str) -> bool {
    const WHOLE: [&str; 8] = [
        "id_rsa",
        "id_dsa",
        "id_ecdsa",
        "id_ed25519",
        ".netrc",
        ".pgpass",
        ".htpasswd",
        ".git-credentials",
    ];
    const ENDS: [&str; 11] = [
        "pem",
        "key",
        "p12",
        "pfx",
        "ppk",
        "jks",
        "keystore",
        "kdbx",
        "tfstate",
        "tfvars",
        "kubeconfig",
    ];
    const SHARED: [&str; 5] = ["example", "sample", "template", "dist", "defaults"];
    // Terraform keeps the state of before beside the state.
    let name = name.strip_suffix(".backup").unwrap_or(name);
    let end = name.rsplit('.').next().unwrap_or_default();
    let env = (end == "env" || name.starts_with(".env."))
        && !name.split('.').any(|part| SHARED.contains(&part));
    env || ENDS.contains(&end) || WHOLE.contains(&name)
}

/// Lines in a row that go to GitHub.
pub struct Piece {
    /// `None`: a commit's message.
    file: Option<String>,
    /// `None`: the one this call made.
    commit: Option<String>,
    /// The number of its first line.
    first: usize,
    text: String,
}

impl Piece {
    pub fn new(file: Option<&str>, text: &str) -> Self {
        Self {
            file: file.map(str::to_owned),
            commit: None,
            first: 1,
            text: text.to_owned(),
        }
    }

    fn place(&self, line: usize) -> String {
        let line = self.first + line;
        match (&self.file, &self.commit) {
            (Some(file), None) => format!("{file}:{line}"),
            (Some(file), Some(commit)) => format!("{file}:{line} of commit {commit}"),
            (None, None) => format!("line {line} of `message`"),
            (None, Some(commit)) => format!("line {line} of the message of commit {commit}"),
        }
    }
}

/// A secret in a [`Piece`].
#[derive(Debug, PartialEq)]
pub struct Leak {
    /// Where it is and what it is: `src/pay.ts:12 (stripe key)`.
    pub says: String,
    pub commit: Option<String>,
}

pub struct Secrets {
    /// Each value of the project as a file may have it written, and what it is.
    known: Vec<(String, String)>,
    /// The values the project itself calls public (`NEXT_PUBLIC_…`): a browser gets them anyway.
    public: HashSet<String>,
}

impl Secrets {
    /// `pairs`: the values the machine knows, each with its variable. Most are in any code (`true`,
    /// `3000`, `localhost`): only one that reads as a secret is kept.
    pub fn of(pairs: &[(Option<String>, String)]) -> Self {
        let named = |is: fn(&str) -> bool| -> HashSet<String> {
            let of_name = |name: &Option<String>| name.as_deref().is_some_and(is);
            let values = pairs.iter().filter(|(name, _)| of_name(name));
            values.map(|(_, value)| value.trim().to_owned()).collect()
        };
        let public = named(|name| {
            name.split('_')
                .any(|word| ["PUBLIC", "PUBLISHABLE"].contains(&word))
        });
        let ids = named(|name| name.ends_with("_ID"));
        let mut known = BTreeSet::new();
        for (name, value) in pairs {
            let value = value.trim();
            if public.contains(value) || ids.contains(value) {
                continue;
            }
            // A line of an env file that is no variable (a pasted address) has no name to show.
            let name = name.as_deref().filter(|n| is_name(n));
            let what = match name {
                Some(name) => format!("the value of {name}"),
                None => "a secret value of this project".to_owned(),
            };
            for secret in secrets_of(name.unwrap_or_default(), value) {
                let json = serde_json::to_string(secret).unwrap_or_default();
                let json = json.trim_matches('"').to_owned();
                for form in [secret.to_owned(), json, secret.replace('\'', "''")] {
                    known.insert((form, what.clone()));
                }
            }
        }
        Self {
            known: known.into_iter().collect(),
            public,
        }
    }

    /// The secrets of `pieces`, one for a line. `branches`: the ones of origin the fix is compared with.
    pub async fn leaks(&self, ws: &Path, branches: &[&str], pieces: &[Piece]) -> Res<Vec<Leak>> {
        let mut found = vec![];
        for piece in pieces {
            for (span, what) in self.find(&piece.text) {
                let line = piece.text[..span.start].matches('\n').count();
                // A key of several lines is told by its longest one.
                let lines = piece.text[span].lines().map(str::trim);
                let trace = lines.max_by_key(|l| l.len()).unwrap_or_default();
                found.push((piece, line, what, trace));
            }
        }
        if found.is_empty() {
            return Ok(vec![]);
        }
        let traces: BTreeSet<&str> = found.iter().map(|(_, _, _, trace)| *trace).collect();
        let there = on_origin(ws, branches, &traces).await?;
        let mut told = HashSet::new();
        found.retain(|(piece, line, _, trace)| {
            !there.contains(*trace) && told.insert(piece.place(*line))
        });
        let leak = |(piece, line, what, _): (&Piece, usize, String, &str)| Leak {
            // A file's name could hold one too.
            says: self.hide(&format!("{} ({what})", piece.place(line))),
            commit: piece.commit.clone(),
        };
        Ok(found.into_iter().map(leak).collect())
    }

    fn find(&self, text: &str) -> Vec<(Range<usize>, String)> {
        let mut found = vec![];
        for (form, what) in &self.known {
            for (at, _) in text.match_indices(form.as_str()) {
                let span = at..at + form.len();
                // A short one may be a part of a longer word.
                if form.len() >= LONG || stands_alone(text, &span) {
                    found.push((span, what.clone()));
                }
            }
        }
        for (span, label) in formats(text) {
            if !self.public.contains(&text[span.clone()]) {
                found.push((span, label.replace('_', " ")));
            }
        }
        found
    }

    fn hide(&self, text: &str) -> String {
        let known: Vec<String> = self.known.iter().map(|(form, _)| form.clone()).collect();
        crate::redact::redact(text, &known)
    }
}

// --- what reads as a secret -----------------------------------------------------------------

/// From this length on, no code has by chance what a variable of a credential holds.
const LONG: usize = 16;

fn is_name(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// What of a variable's value is a secret: all of it, the password of an address too, or nothing.
fn secrets_of<'a>(name: &str, value: &'a str) -> Vec<&'a str> {
    let keys = formats(value);
    if !keys.is_empty() {
        let passwords = keys.into_iter().filter(|(_, label)| *label == ADDRESS);
        let password = |(span, _): (Range<usize>, _)| password_of(&value[span]);
        return std::iter::once(value)
            .chain(passwords.map(password))
            .collect();
    }
    if value.contains('\n') {
        let lines = value.lines().map(str::trim);
        return lines.filter(|line| is_random(line, 32)).collect();
    }
    let secret = !value.contains("://") && !names_another(value) && !is_placeholder(value) && {
        let name = name.to_ascii_lowercase();
        let credential = iii_open_files::is_credential_key(&name)
            || name.ends_with("_pass")
            || name.ends_with("_pwd");
        match credential {
            true => value.len() >= LONG || (value.len() >= 6 && is_mixed(value)),
            false => is_random(value, if name.ends_with("key") { LONG } else { 32 }),
        }
    };
    if secret { vec![value] } else { vec![] }
}

/// Where a value is, and not the value: another variable, a path, a file.
fn names_another(value: &str) -> bool {
    let variable = value.strip_prefix('$').map(|v| v.trim_matches(['{', '}']));
    let file = Path::new(value).extension().and_then(|e| e.to_str());
    variable.is_some_and(is_name)
        || (value.starts_with(['/', '~', '.']) && is_words(value))
        || file.is_some_and(|e| ["json", "pem", "key", "crt", "txt", "yaml", "yml"].contains(&e))
}

/// What a person writes where a secret goes.
fn is_placeholder(value: &str) -> bool {
    const WORDS: [&str; 11] = [
        "example",
        "placeholder",
        "changeme",
        "change-me",
        "change_me",
        "redacted",
        "your-",
        "your_",
        "yourapikey",
        "xxxx",
        "****",
    ];
    let value = value.to_ascii_lowercase();
    WORDS.iter().any(|word| value.contains(word))
}

/// A letter, and a digit or a sign no plain name has.
fn is_mixed(value: &str) -> bool {
    value.contains(|c: char| c.is_ascii_alphabetic())
        && value.contains(|c: char| !c.is_ascii_alphabetic() && !"_-./: ".contains(c))
}

/// A long run of letters and digits that no words make.
fn is_random(value: &str, least: usize) -> bool {
    value.len() >= least
        && is_mixed(value)
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(c))
        && !is_words(value)
        // Without its dashes it may as well be a key.
        && !(value.contains('-') && uuid::Uuid::parse_str(value).is_ok())
}

/// `acme-uploads-us-east-1`: words and numbers, a version at most joined to a word.
fn is_words(value: &str) -> bool {
    value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .all(|part| {
            let word = part.trim_end_matches(|c: char| c.is_ascii_digit());
            word.is_empty()
                || (part.len() - word.len() <= 4 && word.chars().all(|c| c.is_ascii_alphabetic()))
        })
}

fn stands_alone(text: &str, span: &Range<usize>) -> bool {
    let of_a_word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    !of_a_word(text[..span.start].chars().next_back())
        && !of_a_word(text[span.end..].chars().next())
}

/// The label of a password in an address.
const ADDRESS: &str = "url_credentials";

/// `user:password`
fn password_of(credentials: &str) -> &str {
    credentials.split_once(':').map_or("", |(_, p)| p)
}

/// The keys of a known format in `text`, but for the ones that only show the format.
fn formats(text: &str) -> Vec<(Range<usize>, &'static str)> {
    let mut found = vec![];
    // `password = …` is a line of any code, and no format.
    for shape in SHAPES.iter().filter(|shape| shape.label != "credential") {
        for span in shape.find(text) {
            if is_real(shape.label, &text[span.clone()], &text[span.end..]) {
                found.push((span, shape.label));
            }
        }
    }
    found
}

fn is_real(label: &str, value: &str, after: &str) -> bool {
    match label {
        // With its body: a header alone, or one with `...` under it, is about a key.
        "private_key" => value
            .split(|c: char| !(c.is_ascii_alphanumeric() || "+/=".contains(c)))
            .any(|run| run.len() >= 40),
        ADDRESS => {
            let password = password_of(value);
            let template = password.starts_with('$')
                || password.contains(['{', '}', '<', '>', '(', '[', ']', '"', '\'', '`'])
                || password.contains("%s");
            password.len() >= 6
                && is_mixed(password)
                && !template
                && !is_placeholder(password)
                && !is_near(after.trim_start_matches('@'))
        }
        "bearer_token" => !is_made_up(value) && !is_words(value),
        _ => !is_made_up(value),
    }
}

/// Whether an address begins with a host nobody reaches from outside: this machine, a name of a
/// compose file's own network (`db`), or one kept for examples.
fn is_near(address: &str) -> bool {
    let end = address.find(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)));
    let host = address[..end.unwrap_or(address.len())].to_ascii_lowercase();
    let examples = [
        ".example",
        ".test",
        ".localhost",
        "example.com",
        "example.org",
        "example.net",
    ];
    address.starts_with("[::1]")
        || ["127.0.0.1", "0.0.0.0", "host.docker.internal"].contains(&host.as_str())
        || (!host.is_empty() && !host.contains('.'))
        || examples.iter().any(|end| host.ends_with(end))
}

/// A key typed by hand to show the format: `sk_live_xxxx`, `ghp_0000`, `ghp_abcdefgh`.
fn is_made_up(value: &str) -> bool {
    let bytes = value.as_bytes();
    is_placeholder(value)
        || bytes.windows(8).any(|run| run.iter().all(|b| *b == run[0]))
        || ["12345678", "abcdefgh"]
            .iter()
            .any(|run| value.to_ascii_lowercase().contains(run))
}

// --- what goes ------------------------------------------------------------------------------

/// A patch with the lines alone, whatever the person's git is set to.
const PATCH: [&str; 9] = [
    "--patch",
    "--text",
    "--unified=0",
    "--find-renames",
    "--no-prefix",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--submodule=short",
];

/// What goes to GitHub: every commit that is on no branch of origin, the oldest first. `now` is the
/// one this call made, whose lines are told as the agent has them, in its files and its `message`.
pub async fn going(ws: &Path, now: Option<&str>) -> Res<Vec<Piece>> {
    // `-c`: of a merge, only what is in neither side.
    let mut args = vec!["-c", "core.quotePath=false", "log", "-c", "--reverse"];
    args.extend(PATCH);
    args.extend(["--no-show-signature", "--format=%x00%H%n%B%n%x00"]);
    args.extend(["HEAD", "--not", "--remotes=origin"]);
    let mut pieces = added(&tool::git(ws, &args).await?);
    for piece in &mut pieces {
        piece.commit = match piece.commit.take() {
            Some(sha) if Some(sha.as_str()) != now => Some(sha.chars().take(10).collect()),
            _ => None,
        };
    }
    Ok(pieces)
}

/// The same of a call that is not made yet: its commit would have these files, as they are now, and `message`.
pub async fn would_go(ws: &Path, files: &[String], message: &str) -> Res<Vec<Piece>> {
    let mut pieces = going(ws, None).await?;
    if files.is_empty() {
        return Ok(pieces);
    }
    pieces.push(Piece::new(None, message));
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut args = vec![
        "-c",
        "core.quotePath=false",
        "--literal-pathspecs",
        "diff",
        "HEAD",
    ];
    args.extend(PATCH);
    args.push("--");
    args.extend(&names);
    pieces.extend(added(&tool::git(ws, &args).await?));
    // Git has nothing to compare a new file with.
    let mut new = vec!["--literal-pathspecs", "ls-files", "--others", "-z", "--"];
    new.extend(&names);
    let new = tool::git(ws, &new).await?;
    for file in new.split('\0').filter(|file| !file.is_empty()) {
        let bytes = crate::bounded::plain(&ws.join(file), crate::bounded::LONG);
        let text = bytes.map(|b| String::from_utf8_lossy(&b).into_owned());
        pieces.extend(text.ok().map(|text| Piece::new(Some(file), &text)));
    }
    Ok(pieces)
}

/// The lines a patch adds, with their numbers, and the message of each commit it is of.
fn added(patch: &str) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = vec![];
    let (mut commit, mut file) = (None, String::new());
    let mut lines = patch.split('\n');
    while let Some(line) = lines.next() {
        if let Some(sha) = line.strip_prefix('\0') {
            commit = Some(sha.to_owned());
            let message: Vec<&str> = lines.by_ref().take_while(|l| *l != "\0").collect();
            pieces.push(Piece {
                commit: commit.clone(),
                ..Piece::new(None, &message.join("\n"))
            });
        } else if let Some(name) = line.strip_prefix("+++ ") {
            file = name.trim_end_matches('\t').to_owned();
        } else if line.starts_with("@@") {
            // `@@ -1,2 +3,4 @@`, with one more `@` and one more `-` for each other side of a merge.
            let sides = line.bytes().take_while(|b| *b == b'@').count() - 1;
            let count = |range: &str| {
                range
                    .split_once(',')
                    .map_or(Some(1), |(_, n)| n.parse().ok())
            };
            let ranges: Vec<&str> = line.split(' ').skip(1).take(sides + 1).collect();
            let Some((new, old)) = ranges.split_last() else {
                continue;
            };
            let mut old: Vec<usize> = old.iter().map(|r| count(r).unwrap_or(0)).collect();
            let mut left = count(new).unwrap_or(0);
            let start = new.trim_start_matches('+').split(',').next();
            let mut number: usize = start.and_then(|n| n.parse().ok()).unwrap_or(0);
            let mut in_a_row = false;
            while left > 0 || old.iter().any(|n| *n > 0) {
                let Some(line) = lines.next() else { break };
                // "\ No newline at end of file"
                if line.starts_with('\\') {
                    continue;
                }
                let (marks, text) = line.split_at_checked(sides).unwrap_or((line, ""));
                let gone = marks.contains('-');
                for (i, old) in old.iter_mut().enumerate() {
                    let mark = marks.as_bytes().get(i).unwrap_or(&b' ');
                    if *mark == if gone { b'-' } else { b' ' } {
                        *old = old.saturating_sub(1);
                    }
                }
                if gone {
                    continue;
                }
                let new = !marks.is_empty() && marks.bytes().all(|mark| mark == b'+');
                match pieces.last_mut() {
                    Some(piece) if new && in_a_row => {
                        piece.text.push('\n');
                        piece.text.push_str(text);
                    }
                    _ if new => pieces.push(Piece {
                        commit: commit.clone(),
                        first: number,
                        ..Piece::new(Some(&file), text)
                    }),
                    _ => {}
                }
                in_a_row = new;
                number += 1;
                left = left.saturating_sub(1);
            }
        }
    }
    pieces
}

/// The ones of `texts`, a line each, that a file of these branches of origin has.
async fn on_origin<'a>(
    ws: &Path,
    branches: &[&str],
    texts: &BTreeSet<&'a str>,
) -> Res<HashSet<&'a str>> {
    let patterns: String = texts.iter().flat_map(|text| [text, "\n"]).collect();
    let mut there = HashSet::new();
    for branch in branches {
        let tree = format!("refs/remotes/origin/{branch}");
        let known = ["rev-parse", "--verify", "--quiet", &tree];
        if !tool::run("git", &known, Some(ws), None, "TOOL_MISSING")
            .await?
            .ok()
        {
            continue;
        }
        // On its input: arguments are for anybody on the machine to read.
        let grep = [
            "grep",
            "--fixed-strings",
            "--text",
            "--only-matching",
            "--no-color",
            "--no-line-number",
            "--no-column",
            "-h",
            "-f",
            "-",
            &tree,
        ];
        let input = Some(patterns.as_bytes());
        let out = tool::run("git", &grep, Some(ws), input, "TOOL_MISSING").await?;
        // 1: it has none.
        if !matches!(out.code, Some(0 | 1)) {
            return Err(CloudError::new(
                "GIT_FAILED",
                "git can't say what origin's branches have.",
            ));
        }
        let has = |text: &&&str| out.stdout.lines().any(|line| line.contains(**text));
        there.extend(texts.iter().filter(has).copied());
    }
    Ok(there)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written in parts: GitHub refuses a push with a key in it, a made-up one too.
    fn key(prefix: &str) -> String {
        format!("{prefix}{}", "Zq7Kx2Lm9Rb4Tn6Wd8Vh".repeat(2))
    }

    fn kept(name: &str, value: &str) -> bool {
        let pairs = [(Some(name.to_owned()), value.to_owned())];
        !Secrets::of(&pairs).known.is_empty()
    }

    #[test]
    fn an_ordinary_value_is_no_secret_whatever_its_variable() {
        for (name, value) in [
            ("DEBUG", "true"),
            ("PORT", "3000"),
            ("HOST", "localhost"),
            ("API_TOKEN", "true"),
            ("AUTH_SECRET", "3000"),
            ("SMTP_AUTH", "disabled"),
            ("DB_PASSWORD", "postgres"),
            ("AUTH_TOKEN", "${GITHUB_TOKEN}"),
            ("AUTH_TOKEN", "$GITHUB_TOKEN_OF_THE_BOT"),
            ("API_TOKEN", "your-api-token-goes-here"),
            (
                "STRIPE_API_KEY",
                concat!("sk_test_", "xxxxxxxxxxxxxxxxxxxxxxxx"),
            ),
            ("GOOGLE_APPLICATION_CREDENTIALS", "service-account.json"),
            ("DB_PASSWORD", "/run/secrets/db_password"),
            ("APP_URL", "https://app.acme.com/callback?next=1"),
            ("DATABASE_URL", "postgres://app:s3cr3tpw@localhost:5432/app"),
            (
                "DATABASE_URL",
                "postgres://postgres:postgres@db.acme.com/app",
            ),
            ("BUCKET", "acme-production-uploads-us-east-1-backup2"),
            ("S3_KEY", "uploads/2026/reports-v2"),
            ("TENANT", "550e8400-e29b-41d4-a716-446655440000"),
            ("CLIENT_ID", "9f8e7d6c5b4a39281706f5e4d3c2b1a0"),
            (
                "NEXT_PUBLIC_STORE_TOKEN",
                "9f8e7d6c5b4a39281706f5e4d3c2b1a0",
            ),
            ("REPUBLIC_NAME", "france"),
        ] {
            assert!(!kept(name, value), "{name}={value}");
        }
    }

    #[test]
    fn a_value_that_reads_as_a_secret_is_one() {
        let random = "9f8e7d6c5b4a39281706f5e4d3c2b1a0";
        for (name, value) in [
            ("DB_PASSWORD", "hunter22"),
            ("SMTP_PASS", "Tr0ub4dor"),
            ("SESSION_SECRET", "a-long-phrase-of-words-only"),
            ("SERVICE_TOKEN", "550e8400-e29b-41d4-a716-446655440000"),
            (
                "AWS_SECRET_ACCESS_KEY",
                "/Jq7Kx2Lm9Rb4Tn6Wd8VhZq7Kx2Lm9Rb4Tn6Wd8V",
            ),
            ("ENCRYPTION_KEY", "Zq7Kx2Lm9Rb4Tn6Wd8Vh"),
            ("WHATEVER", random),
            ("REPUBLIC_TOKEN", random),
            (
                "CACHE_URL",
                "redis://default:Zq7Kx2Lm9@eu1.cache.acme.com:6379",
            ),
        ] {
            assert!(kept(name, value), "{name}={value}");
        }
        // The vault gives no name, and its value is told from a plain one all the same.
        let pairs = [random, "production"].map(|value| (None, value.to_owned()));
        let known = Secrets::of(&pairs).known;
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].1, "a secret value of this project");
        // The password of an address is one by itself.
        let address = (
            Some("CACHE_URL".to_owned()),
            "redis://default:Zq7Kx2Lm9@eu1.cache.acme.com:6379".to_owned(),
        );
        let found = Secrets::of(&[address]).find("password: Zq7Kx2Lm9\n");
        assert_eq!(found, [(10..19, "the value of CACHE_URL".to_owned())]);
        // So is a line of a value of several.
        assert!(kept("BUNDLE", &format!("a bundle\n{random}\n")));
        assert!(!kept(
            "BUNDLE",
            "a bundle\nof three lines, all of them of words\n"
        ));
    }

    #[test]
    fn a_value_is_found_as_a_file_may_have_it_and_not_inside_a_word() {
        let of = |value: &str| Secrets::of(&[(Some("DB_PASSWORD".to_owned()), value.to_owned())]);
        let secrets = of("it's \"9\" long");
        for text in [
            "it's \"9\" long",
            "pass: 'it''s \"9\" long'",
            r#"{"pass": "it's \"9\" long"}"#,
        ] {
            assert_eq!(secrets.find(text).len(), 1, "{text}");
        }
        let secrets = of("blue42");
        assert_eq!(secrets.find("'blue42'").len(), 1);
        assert_eq!(secrets.find("skyblue42, blue420"), []);
    }

    #[test]
    fn a_key_has_a_known_format_and_one_typed_to_show_it_does_not() {
        let pem = |body: &str| {
            let edge = |word: &str| format!("-----{word} RSA PRIVATE KEY-----");
            format!("{}\n{body}\n{}", edge("BEGIN"), edge("END"))
        };
        for (text, label) in [
            (pem(&key("MIIE")), "private_key"),
            (pem(&key("MIIE")).replace('\n', "\\n"), "private_key"),
            (key("ghp_")[..40].to_owned(), "github_token"),
            (key("xoxb-"), "slack_token"),
            (key("xapp-1-"), "slack_token"),
            ("AKIAZQ7KX2LM9RB4TN6W".to_owned(), "aws_access_key"),
            (key("sk_live_"), "stripe_key"),
            (key("whsec_"), "stripe_webhook_secret"),
            (key("sk-ant-api03-"), "anthropic_key"),
            (format!("Authorization: Bearer {}", key("")), "bearer_token"),
            (
                format!("{}://app:Zq7Kx2Lm9@db.acme.com/app", "postgres"),
                ADDRESS,
            ),
        ] {
            let mut labels: Vec<&str> = formats(&text).into_iter().map(|(_, l)| l).collect();
            labels.dedup();
            assert_eq!(labels, [label], "{text}");
        }
        for text in [
            &pem("..."),
            &pem("<your key>"),
            "AKIAIOSFODNN7EXAMPLE",
            "ghp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            "ghp_000000000000000000000000000000000000",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "sk-ant-your-key-goes-here-1234",
            "Authorization: Bearer test-token-of-the-unit-tests-1",
            "postgres://user:password@db.acme.com/app",
            "postgres://app:dev12345@db:5432/app",
            "postgres://app:dev12345@localhost:5432/app",
            "https://ada:hunter22@git.example.com/x",
            "`postgres://${user}:${pass1}@${host}.acme.com/app`",
            "f\"postgres://{user}:{pass1}@{host}/app\"",
            "https://[redacted:url_credentials1]@db.acme.com",
            "const token = crypto.randomBytes(32).toString('hex')",
            "password: z.string().min(8)",
        ] {
            assert_eq!(formats(text), [], "{text}");
        }
    }

    #[test]
    fn a_patch_is_read_for_the_lines_it_adds() {
        let patch = "\0c1\nSubject\n\nBody\n\n\0\n\ndiff --git a b.ts a b.ts\n--- a b.ts\t\n+++ a b.ts\t\n\
            @@ -3 +3,2 @@ fn x() {\n-old\n+++ new\n+two\n@@ -9,2 +10,0 @@\n-x\n-y\n\
            diff --git gone gone\n--- gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-z\n\\ No newline at end of file\n\
            \0c2\nMerge\n\n\0\n\ndiff --cc both\n--- both\n+++ both\n@@@ -1,2 -1,2 +1,3 @@@\n- one\n -uno\n++ours\n +theirs\n++last\n";
        let read: Vec<(String, String)> = added(patch)
            .into_iter()
            .map(|piece| (piece.place(0), piece.text))
            .collect();
        let want = [
            ("line 1 of the message of commit c1", "Subject\n\nBody\n"),
            ("a b.ts:3 of commit c1", "++ new\ntwo"),
            ("line 1 of the message of commit c2", "Merge\n"),
            ("both:1 of commit c2", "ours"),
            ("both:3 of commit c2", "last"),
        ];
        let want: Vec<(String, String)> = want
            .iter()
            .map(|(place, text)| (place.to_string(), text.to_string()))
            .collect();
        assert_eq!(read, want);
    }

    #[test]
    fn a_file_that_is_there_to_hold_secrets_is_known_by_its_name() {
        for file in [
            ".env",
            ".env.production",
            "api/.ENV.local",
            "deploy/prod.env",
            "certs/server.pem",
            "certs/server.key",
            "store.p12",
            "deploy/id_rsa",
            "infra/terraform.tfstate",
            "infra/terraform.tfstate.backup",
            "infra/prod.tfvars",
            "ci/kubeconfig",
            ".netrc",
            ".pgpass",
            ".htpasswd",
            ".git-credentials",
            // By a folder on its way, too.
            "server.key/notes.md",
        ] {
            assert!(holds_secrets(Path::new(file)), "{file}");
        }
        for file in [
            "src/auth.ts",
            "src/env.ts",
            "src/keys.ts",
            "src/api-key.ts",
            "lib/secrets/index.ts",
            "config/app.json",
            "config/service-account.json",
            "data/seed.json",
            ".npmrc",
            ".env.example",
            ".env.production.sample",
            "deploy/example.env",
            "infra/prod.tfvars.example",
            "certs/id_rsa.pub",
        ] {
            assert!(!holds_secrets(Path::new(file)), "{file}");
        }
    }
}
