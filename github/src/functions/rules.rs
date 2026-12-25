//! `--repository-rules`: `github::pr::create` for an approval policy that
//! sees the name of a function and never the repository in the call.
//!
//! Such a policy can let `github::pr::create` run everywhere or nowhere. With
//! the flag the worker splits it by the lists in `repository_rules` of the
//! configuration, so that a name alone says whether a person is asked:
//!
//! | The repository | `github::pr::create` | `github::pr::create-any` |
//! |---|---|---|
//! | on no list | opens it | opens it |
//! | on `ask`, or nobody can tell | refuses, `ask_first` | opens it |
//! | on `refuse` | refuses, `takes_none` | refuses, `takes_none` |
//! | an entry of `refuse` may be it | refuses, `rules_unreadable` | the same |
//!
//! GitHub says which repository a name means, and its ids are compared:
//! capitals and a name from before a move change nothing. A list that is
//! missing or can't be read, or an entry that has another name by now or, on
//! `ask`, is not known, means `ask` for every repository. While the lists can't
//! be read, `github::pr::create-any` opens nothing either, nor while an entry of
//! `refuse` can't be read or GitHub shows none of that name: it may be the one of
//! the call. They are read anew for every call, so that no list from before a
//! change goes on. A flag and not a setting, for the same reason.
//!
//! Neither function lets the project's maintainers push to the head branch, as
//! gh does by default: that is a right of its own, and nobody was asked.

use std::collections::HashSet;

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::pr::{CREATE_DESC, CreateRequest, create_args};
use super::{OK, TextResponse, expect_ok};
use crate::config::{Config, RepositoryRules};
use crate::configuration::fetch_config;
use crate::gh;
use crate::reads::gh::{failure, graphql};
use crate::repo;

pub const CREATE_ID: &str = super::pr::CREATE_ID;
pub const CREATE_ANY_ID: &str = "github::pr::create-any";
pub const CREATE_ANY_DESC: &str = "Open a pull request in a repository where a person has to be asked first: github::pr::create refuses with ask_first there and names this function. Takes the same. Some projects take no work by AI and answer takes_none here too: give the change to your person instead.";
const DESCRIBE_ID: &str = "github::pr::create-any::describe";

/// What an agent reads of `github::pr::create` while the rules are on.
pub(crate) fn create_desc() -> String {
    format!(
        "{CREATE_DESC} Where a person has to be asked first it refuses with ask_first and names github::pr::create-any. In somebody else's project read CONTRIBUTING.md first: where work by AI is forbidden, open nothing and give the change to your person."
    )
}

/// One entry of a list: a repository, or everything of an owner (`owner/*`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Repo(String, String),
    Owner(String),
    /// Neither: it can't be told what it means.
    Unknown(String),
}

impl Entry {
    fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown(_))
    }
}

impl From<&String> for Entry {
    fn from(text: &String) -> Self {
        match text.trim().split('/').collect::<Vec<_>>()[..] {
            [owner, "*"] if repo::is_name(owner) => Self::Owner(owner.into()),
            [owner, name] if repo::is_name(owner) && repo::is_name(name) => {
                Self::Repo(owner.into(), name.into())
            }
            _ => Self::Unknown(text.clone()),
        }
    }
}

/// What the lists say of one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    /// Go ahead there, under the name GitHub gives it.
    Open(String),
    /// A person decides: why, and the name GitHub gives it, if it does.
    Ask(String, Option<String>),
    /// Nothing is opened there.
    Closed(String),
    /// Nor here, while an entry of `refuse` says nothing: it may mean this one.
    Unsure(String),
}

/// One question for the repository of the call (`r0`) and for each entry (`r1`…).
fn question(owner: &str, name: &str, entries: &[Entry]) -> (String, Value) {
    let mut takes = vec!["$o0: String!, $n0: String!".to_string()];
    let mut asks =
        vec!["r0: repository(owner: $o0, name: $n0) { id nameWithOwner owner { id } }".to_string()];
    let mut vars = Map::from_iter([("o0".into(), json!(owner)), ("n0".into(), json!(name))]);
    for (n, entry) in (1..).zip(entries) {
        let (owner, name) = match entry {
            Entry::Repo(owner, name) => (owner, Some(name)),
            Entry::Owner(owner) => (owner, None),
            Entry::Unknown(_) => continue,
        };
        vars.insert(format!("o{n}"), json!(owner));
        takes.push(format!("$o{n}: String!"));
        if let Some(name) = name {
            vars.insert(format!("n{n}"), json!(name));
            takes.push(format!("$n{n}: String!"));
            asks.push(format!(
                "r{n}: repository(owner: $o{n}, name: $n{n}) {{ id nameWithOwner }}"
            ));
        } else {
            asks.push(format!(
                "r{n}: repositoryOwner(login: $o{n}) {{ id login }}"
            ));
        }
    }
    let query = format!(
        "query({}) {{\n  {}\n}}",
        takes.join(", "),
        asks.join("\n  ")
    );
    (query, Value::Object(vars))
}

/// `refuse` first, then whatever can't be told, then `ask`. `written` is the
/// name in the call.
fn judge(data: &Value, written: &str, refuse: &[Entry], ask: &[Entry], complete: bool) -> Place {
    let there = &data["r0"];
    // What is refused is so by its name too, while GitHub says nothing of it.
    let is_named = |full: &str, entry: &Entry| match entry {
        Entry::Repo(owner, name) => full.eq_ignore_ascii_case(&format!("{owner}/{name}")),
        Entry::Owner(owner) => {
            let now = full.split('/').next().unwrap_or_default();
            now.eq_ignore_ascii_case(owner)
        }
        Entry::Unknown(_) => false,
    };
    if refuse.iter().any(|entry| is_named(written, entry)) {
        return Place::Closed(written.into());
    }
    let id_of = |n: usize| data[format!("r{n}")]["id"].as_str();
    let is_it = |n: usize, entry: &Entry, id: &str, owner: &str| match entry {
        Entry::Repo(..) => id_of(n) == Some(id),
        Entry::Owner(_) => id_of(n) == Some(owner),
        Entry::Unknown(_) => false,
    };
    let of_call = (
        there["id"].as_str(),
        there["owner"]["id"].as_str(),
        there["nameWithOwner"].as_str(),
    );
    if let (Some(id), Some(owner), Some(full)) = of_call {
        let mut refused = (1..).zip(refuse);
        if refused.any(|(n, entry)| is_it(n, entry, id, owner) || is_named(full, entry)) {
            return Place::Closed(full.into());
        }
    }
    // It may be the one of the call: before anything that a yes would open. What
    // can't be read comes first, since that holds for every host.
    let mut lost = (1..).zip(refuse).filter(|(n, _)| id_of(*n).is_none());
    let first = lost.clone().find(|(_, entry)| entry.is_unknown());
    if let Some((_, entry)) = first.or_else(|| lost.next()) {
        return Place::Unsure(wrong(entry, &Value::Null, "refuse"));
    }
    let (Some(id), Some(owner), Some(full)) = of_call else {
        let why = "GitHub does not say which repository that is";
        return Place::Ask(why.into(), None);
    };
    let ask_for = |why: &str| Place::Ask(why.into(), Some(full.into()));
    if !complete {
        return ask_for("a list of repository_rules is missing or can't be read");
    }
    // One that was renamed leaves its name to the next one that takes it.
    let is_known = |n: usize, entry: &Entry| {
        let now = &data[format!("r{n}")];
        let (now, then) = match entry {
            Entry::Repo(owner, name) => (&now["nameWithOwner"], format!("{owner}/{name}")),
            Entry::Owner(owner) => (&now["login"], owner.clone()),
            Entry::Unknown(_) => return false,
        };
        id_of(n).is_some()
            && now
                .as_str()
                .is_some_and(|now| now.eq_ignore_ascii_case(&then))
    };
    for (first, list, entries) in [(1, "refuse", refuse), (1 + refuse.len(), "ask", ask)] {
        let mut all = (first..).zip(entries);
        if let Some((n, entry)) = all.find(|(n, entry)| !is_known(*n, entry)) {
            return ask_for(&wrong(entry, &data[format!("r{n}")], list));
        }
    }
    let mut asked = (1 + refuse.len()..).zip(ask);
    if asked.any(|(n, entry)| is_it(n, entry, id, owner)) {
        return ask_for("it is on the list");
    }
    Place::Open(full.into())
}

/// What is wrong with an entry, for whoever corrects the list. `now`: what GitHub
/// says of it.
fn wrong(entry: &Entry, now: &Value, list: &str) -> String {
    let (name, now) = match entry {
        Entry::Repo(owner, name) => (format!("{owner}/{name}"), now["nameWithOwner"].as_str()),
        Entry::Owner(owner) => (format!("{owner}/*"), now["login"].as_str()),
        Entry::Unknown(text) => {
            return format!(
                "{} in repository_rules.{list} is neither owner/name nor owner/*",
                quoted(text, 80)
            );
        }
    };
    match now {
        Some(now) => format!("{name} in repository_rules.{list} is {now} at GitHub now"),
        None => format!("GitHub shows this worker no {name}, which is in repository_rules.{list}"),
    }
}

async fn look(cfg: &Config, rules: &RepositoryRules, to: &repo::Repo) -> Result<Place, Error> {
    let RepositoryRules { ask, refuse } = rules;
    let complete = ask.is_some() && refuse.is_some();
    let entries = |list: &Option<Vec<String>>| -> Vec<Entry> {
        list.iter().flatten().map(Entry::from).collect()
    };
    let (refuse, ask) = (entries(refuse), entries(ask));
    let (host, owner, name) = to.parts();
    let all: Vec<Entry> = refuse.iter().chain(&ask).cloned().collect();
    let (query, vars) = question(owner, name, &all);
    let found = graphql(cfg, host, &query, vars).await?;
    let written = format!("{owner}/{name}");
    Ok(
        match judge(&found.data, &written, &refuse, &ask, complete) {
            // The lists name repositories on the host gh itself uses.
            Place::Open(full) if host.is_some() => {
                Place::Ask("it is on a host of its own".into(), Some(full))
            }
            // It need not know the entries, but has to be able to read them.
            Place::Unsure(_) if host.is_some() && !refuse.iter().any(Entry::is_unknown) => {
                let full = found.data["r0"]["nameWithOwner"].as_str();
                Place::Ask("it is on a host of its own".into(), full.map(Into::into))
            }
            place => place,
        },
    )
}

/// `asked`: a person was, since only `github::pr::create-any` gets here so.
pub(crate) async fn create(
    iii: &IIIClient,
    cfg: &Config,
    mut r: CreateRequest,
    asked: bool,
) -> Result<TextResponse, Error> {
    let written = r.repo.as_str().to_string();
    if asked && line(&call_of(&r)).is_none() {
        return Err(failure(
            "too_long",
            format!("Nothing was opened. {TOO_LONG}"),
        ));
    }
    let rules = match fetch_config(iii).await {
        Ok(now) => now.repository_rules,
        // The person who said yes was not told that nobody knows.
        Err(error) if asked => {
            tracing::warn!(%error, "repository_rules can't be read: nothing is opened");
            return Err(failure(
                "rules_unreadable",
                format!(
                    "Nothing was opened. repository_rules can't be read, so nobody can tell whether {written} is on refuse. Try again later, or give the change to your person."
                ),
            ));
        }
        Err(error) => {
            tracing::warn!(%error, "repository_rules can't be read: a person is asked");
            RepositoryRules::default()
        }
    };
    let name = match look(cfg, &rules, &r.repo).await? {
        Place::Closed(full) => {
            return Err(failure(
                "takes_none",
                format!(
                    "Nothing was opened. {full} is on the list of projects this worker opens no pull request in, such as those that take no work by AI. Give the change to your person instead."
                ),
            ));
        }
        Place::Unsure(why) => {
            tracing::warn!(%why, "an entry of repository_rules is not known: nothing is opened");
            return Err(failure(
                "rules_unreadable",
                format!(
                    "Nothing was opened. {why}, so nobody can tell whether {written} is meant. Whoever runs this worker has to correct the entry, or give the worker access to it. Until then give the change to your person."
                ),
            ));
        }
        Place::Ask(why, _) if !asked => {
            return Err(failure(
                "ask_first",
                format!(
                    "Nothing was opened. A person has to be asked first about {written}: {why}. {CREATE_ANY_ID} takes the same and asks."
                ),
            ));
        }
        Place::Ask(_, name) => name,
        Place::Open(name) => Some(name),
    };
    if let Some(name) = name {
        let (host, owner, repo) = r.repo.parts();
        let is_same = name.eq_ignore_ascii_case(&format!("{owner}/{repo}"));
        if asked && !is_same {
            // The person read the other name.
            let name = host.map_or(name.clone(), |host| format!("{host}/{name}"));
            return Err(failure(
                "moved",
                format!(
                    "Nothing was opened. {written} is {name} now. Call {CREATE_ANY_ID} again with that name, so that the person reads which one it is."
                ),
            ));
        }
        if host.is_none() {
            r.repo = name
                .parse()
                .map_err(|why: &str| failure("github_error", why))?;
        }
    }
    let id = if asked { CREATE_ANY_ID } else { CREATE_ID };
    let mut args = create_args(&r);
    args.push("--no-maintainer-edit".into());
    let out = gh::run(cfg, &args, None, None).await.map_err(Error::from)?;
    crate::reads::forget();
    expect_ok(id, out, OK).map(|out| TextResponse::of(&out))
}

/// A held call, as an approval gate hands it over.
#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Held {
    arguments: Value,
}

/// The arguments as the gate holds them.
fn call_of(r: &CreateRequest) -> Value {
    json!({
        "repo": r.repo.as_str(), "title": r.title, "body": r.body,
        "head": r.head.as_str(), "base": r.base, "draft": r.draft,
    })
}

/// As much as `approval-gate` shows of a line.
const LINE: usize = 256;
/// What is left of it for the title and the text.
const TEXTS: usize = 60;
const TOO_LONG: &str = "The repository and the branches have to fit into the line a person reads, and here they don't.";

/// The line a person reads before they allow a `github::pr::create-any`.
pub(crate) fn describe(held: &Held) -> String {
    line(&held.arguments).unwrap_or_else(|| {
        format!("GitHub: open a pull request. {TOO_LONG} It is refused, whatever you answer.")
    })
}

/// Where it goes, whole or not at all; whom it tells, as many as fit and how
/// many more; then the title and the text as far as they fit. Nothing in it passes for something else: what
/// a caller wrote is quoted, with everything that doesn't print spelled out.
fn line(call: &Value) -> Option<String> {
    let given = |field: &str| call[field].as_str();
    // A letter of another alphabet can look like one of ours.
    let whole = |field: &str| {
        let text = given(field).unwrap_or("?");
        let plain = |c: char| match c {
            '"' | '\\' => c.escape_default().to_string(),
            c if c.is_ascii() && !c.is_ascii_control() => c.to_string(),
            c => c.escape_unicode().to_string(),
        };
        format!("\"{}\"", text.chars().map(plain).collect::<String>())
    };
    let into = match given("base") {
        Some(_) => whole("base"),
        None => "its default branch".into(),
    };
    let draft = match call["draft"].as_bool() {
        Some(true) => " as a draft",
        _ => "",
    };
    let mut line = format!(
        "GitHub: open a pull request{draft} in {} into {into} from {}",
        whole("repo"),
        whole("head"),
    );
    let room = LINE.checked_sub(line.chars().count() + ": ".len() + TEXTS)?;
    line.push_str(&naming(&named(&[given("title"), given("body")]), room));
    line.push_str(": ");
    let left = LINE - line.chars().count();
    // The text gets a part of it too, however long the title is.
    let title = quoted(given("title").unwrap_or("?"), (left - TEXTS / 2).min(100));
    let left = left - title.chars().count() - 2;
    let body = quoted(given("body").unwrap_or("?"), left);
    line.push_str(&format!("{title}, {body}"));
    Some(line)
}

/// Whom it tells, in at most so many characters: each name that still fits, and
/// how many more there are. Where none fits their number stands, in the room
/// that is kept for the texts: names alone refuse nothing.
fn naming(names: &[String], most: usize) -> String {
    let said = |shown: &[&str]| match (shown.len(), names.len() - shown.len()) {
        (0, 0) => String::new(),
        (0, more) => format!(", naming {more}"),
        (_, 0) => format!(", naming {}", shown.join(", ")),
        (_, more) => format!(", naming {} and {more} more", shown.join(", ")),
    };
    // All of them first: without the count of the rest they may just fit.
    let all: Vec<&str> = names.iter().map(String::as_str).collect();
    if said(&all).len() <= most {
        return said(&all);
    }
    let mut shown: Vec<&str> = Vec::new();
    for name in names.iter().filter(|name| name.len() < most) {
        shown.push(name);
        if said(&shown).len() > most {
            shown.pop();
        }
    }
    said(&shown)
}

/// In quotes, in at most so many characters: a longer one ends in `…`.
fn quoted(text: &str, most: usize) -> String {
    let mut out = String::from("\"");
    let mut count = 1;
    for c in text.chars() {
        let shown = format!("{:?}", c.to_string());
        let shown = &shown[1..shown.len() - 1];
        count += shown.chars().count();
        if count + 2 > most {
            out.push_str("\"…");
            return out;
        }
        out.push_str(shown);
    }
    out.push('"');
    out
}

/// Everybody a text may tell: `@login` and `@org/team`, each once.
fn named(texts: &[Option<&str>]) -> Vec<String> {
    let is_name = |c: &char| c.is_ascii_alphanumeric() || "-_/".contains(*c);
    let mut found: Vec<String> = Vec::new();
    let mut known = HashSet::new();
    for text in texts.iter().flatten() {
        for (at, _) in text.match_indices(['@', '&']) {
            // An address has a name before it.
            if text[..at].ends_with(|c: char| c.is_ascii_alphanumeric()) {
                continue;
            }
            let Some(('@', long)) = rendered(&text[at..]) else {
                continue;
            };
            let mut rest = &text[at + long..];
            let written: String = rest.chars().take_while(is_name).collect();
            let mut read = String::new();
            while let Some((c, long)) = rendered(rest).filter(|(c, _)| is_name(c)) {
                read.push(c);
                rest = &rest[long..];
            }
            // Where Markdown is not read, such as in HTML, the first one holds.
            for name in [written, read] {
                let name = format!("@{}", name.trim_end_matches('/'));
                if name.len() > 1 && known.insert(name.to_ascii_lowercase()) {
                    found.push(name);
                }
            }
        }
    }
    found
}

/// The first letter a text shows once Markdown is rendered, and how much of
/// the text it takes: `\/`, `&#64;`, `&#x40;` and `&commat;` are one letter.
fn rendered(text: &str) -> Option<(char, usize)> {
    let first = text.chars().next()?;
    let rest = &text[first.len_utf8()..];
    let other = match first {
        '\\' => rest
            .chars()
            .next()
            .filter(char::is_ascii_punctuation)
            .map(|c| (c, 2)),
        '&' => {
            let is_in = |c: char| c.is_ascii_alphanumeric() || c == '#';
            let name = &rest[..rest.find(|c: char| !is_in(c)).unwrap_or(rest.len())];
            entity(name)
                .filter(|_| rest[name.len()..].starts_with(';'))
                .map(|c| (c, name.len() + 2))
        }
        _ => None,
    };
    Some(other.unwrap_or((first, first.len_utf8())))
}

/// Those a name can be written with: every number, and the signs in it.
fn entity(name: &str) -> Option<char> {
    let number = match name {
        "commat" => return Some('@'),
        "sol" => return Some('/'),
        "lowbar" | "UnderBar" => return Some('_'),
        _ => name.strip_prefix('#')?,
    };
    let number = match number.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => number.parse(),
    };
    char::from_u32(number.ok()?)
}

/// What the worker offers beside [`super::catalog`] while the rules are on.
pub fn catalog() -> Vec<super::FunctionSpec> {
    vec![super::spec::<CreateRequest, TextResponse>(
        CREATE_ANY_ID,
        CREATE_ANY_DESC,
    )]
}

pub(crate) fn metadata() -> Value {
    let mut metadata = crate::titles::metadata(CREATE_ANY_ID);
    metadata["approval_describe"] = json!(DESCRIBE_ID);
    metadata
}

pub(crate) fn register_describe(iii: &IIIClient) {
    iii.register_function(
        DESCRIBE_ID,
        iii_sdk::RegisterFunction::new(|held: Held| {
            Ok::<_, Error>(json!({ "summary": describe(&held) }))
        })
        .description(
            "Describes a call of github::pr::create-any in one line, for the person who approves it. Runs no gh.",
        )
        .metadata(json!({ "internal": true, "read_only": true })),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(texts: &[&str]) -> Vec<Entry> {
        texts.iter().map(|t| Entry::from(&t.to_string())).collect()
    }

    #[test]
    fn an_entry_is_a_repository_or_an_owner() {
        let repo = |owner: &str, name: &str| Entry::Repo(owner.into(), name.into());
        assert_eq!(
            entries(&["acme/shop", " acme/.github ", "acme/*"]),
            [
                repo("acme", "shop"),
                repo("acme", ".github"),
                Entry::Owner("acme".into())
            ]
        );
        for odd in [
            "",
            "acme",
            "*",
            "*/*",
            "*/shop",
            "acme/sh*p",
            "https://github.com/acme/shop",
            "a/b/c",
            "acme/",
        ] {
            assert_eq!(entries(&[odd]), [Entry::Unknown(odd.into())], "{odd}");
        }
    }

    #[test]
    fn names_go_out_as_variables() {
        let (query, vars) = question("o", "n\"", &entries(&["a/b", "nonsense", "c/*"]));
        assert_eq!(
            query,
            "query($o0: String!, $n0: String!, $o1: String!, $n1: String!, $o3: String!) {\n  \
             r0: repository(owner: $o0, name: $n0) { id nameWithOwner owner { id } }\n  \
             r1: repository(owner: $o1, name: $n1) { id nameWithOwner }\n  \
             r3: repositoryOwner(login: $o3) { id login }\n}"
        );
        assert_eq!(
            vars,
            json!({ "o0": "o", "n0": "n\"", "o1": "a", "n1": "b", "o3": "c" })
        );
    }

    /// `r1` and `r2` are refused, `r3` and `r4` ask.
    fn judged(change: impl FnOnce(&mut Value), complete: bool) -> Place {
        let mut data = json!({
            "r0": { "id": "R", "nameWithOwner": "Acme/Shop", "owner": { "id": "O" } },
            "r1": { "id": "R1", "nameWithOwner": "A/a" }, "r2": { "id": "O2", "login": "b" },
            "r3": { "id": "R3", "nameWithOwner": "c/c" }, "r4": { "id": "O4", "login": "D" }
        });
        change(&mut data);
        let (refuse, ask) = (entries(&["a/a", "b/*"]), entries(&["c/c", "d/*"]));
        judge(&data, "acme/shop", &refuse, &ask, complete)
    }

    #[test]
    fn what_is_on_no_list_is_open() {
        assert_eq!(judged(|_| {}, true), Place::Open("Acme/Shop".into()));
    }

    #[test]
    fn a_list_is_met_by_id() {
        let closed = Place::Closed("Acme/Shop".into());
        assert_eq!(judged(|d| d["r1"]["id"] = json!("R"), true), closed);
        assert_eq!(judged(|d| d["r2"]["id"] = json!("O"), true), closed);
        // Refused wins, also while something else is not known.
        assert_eq!(
            judged(
                |d| {
                    d["r2"]["id"] = json!("O");
                    d["r3"] = Value::Null;
                    d["r4"]["id"] = json!("O");
                },
                false
            ),
            closed
        );
        for place in ["r3", "r4"] {
            let id = if place == "r3" { "R" } else { "O" };
            let got = judged(|d| d[place]["id"] = json!(id), true);
            assert!(matches!(got, Place::Ask(..)), "{place}: {got:?}");
        }
        // By its name, while GitHub says nothing of the entry.
        let gone = |place: &str, name: &str| {
            let mut data = json!({
                "r0": { "id": "R", "nameWithOwner": name, "owner": { "id": "O" } },
                "r1": { "id": "R1", "nameWithOwner": "a/a" }, "r2": { "id": "O2", "login": "b" }
            });
            data[place] = Value::Null;
            judge(&data, "old/name", &entries(&["a/a", "b/*"]), &[], true)
        };
        assert_eq!(gone("r1", "A/a"), Place::Closed("A/a".into()));
        assert_eq!(gone("r2", "B/x"), Place::Closed("B/x".into()));
        assert!(matches!(gone("r1", "a/b"), Place::Unsure(..)));
        // And while it says nothing of the repository, by the name in the call.
        for (written, is_refused) in [("A/a", true), ("B/x", true), ("a/b", false)] {
            let got = judge(&json!({}), written, &entries(&["a/a", "b/*"]), &[], true);
            assert_eq!(got == Place::Closed(written.into()), is_refused, "{got:?}");
        }
        // An owner's id is no repository's.
        assert_eq!(
            judged(|d| d["r3"]["id"] = json!("O"), true),
            Place::Open("Acme/Shop".into())
        );
    }

    #[test]
    fn whatever_cannot_be_told_asks() {
        assert!(matches!(judged(|_| {}, false), Place::Ask(..)));
        for gone in ["r0", "r3", "r4"] {
            let got = judged(|d| d[gone] = Value::Null, true);
            assert!(matches!(got, Place::Ask(..)), "{gone}: {got:?}");
        }
        for gone in ["r1", "r2"] {
            let got = judged(|d| d[gone] = Value::Null, true);
            assert!(matches!(got, Place::Unsure(..)), "{gone}: {got:?}");
        }
        for (entry, field, name) in [
            ("r1", "nameWithOwner", "a/renamed"),
            ("r2", "login", "renamed"),
            ("r3", "nameWithOwner", "other/c"),
            ("r4", "login", "renamed"),
        ] {
            for now in [json!(name), Value::Null] {
                let got = judged(|d| d[entry][field] = now.clone(), true);
                let Place::Ask(why, _) = got else {
                    panic!("{entry}: {got:?}")
                };
                let list = if matches!(entry, "r1" | "r2") {
                    "refuse"
                } else {
                    "ask"
                };
                assert!(why.contains(&format!("repository_rules.{list}")), "{why}");
                assert!(!now.is_string() || why.contains(name), "{why}");
            }
        }
        for part in ["id", "nameWithOwner", "owner"] {
            let got = judged(|d| d["r0"][part] = Value::Null, true);
            assert!(matches!(got, Place::Ask(..)), "{part}: {got:?}");
        }
        let data = json!({ "r0": { "id": "R", "nameWithOwner": "a/b", "owner": { "id": "O" } } });
        let got = judge(&data, "a/b", &[], &entries(&["nonsense"]), true);
        assert!(matches!(got, Place::Ask(..)), "{got:?}");
    }

    /// It may be the one of the call, and a yes would open it there: before all
    /// that a yes opens.
    #[test]
    fn an_entry_of_refuse_that_says_nothing_comes_first() {
        let unsure = |got: Place, says: &str| {
            assert!(
                matches!(&got, Place::Unsure(why) if why.contains(says)),
                "{got:?}"
            );
        };
        unsure(judged(|d| d["r1"] = Value::Null, false), "a/a");
        unsure(judged(|d| d["r2"] = Value::Null, true), "b/*");
        let both = |d: &mut Value| {
            d["r0"] = Value::Null;
            d["r1"] = Value::Null;
            d["r3"] = Value::Null;
        };
        unsure(judged(both, true), "a/a");
        // What can't be read is said first: it holds for every host.
        let refuse = entries(&["acme/gone", "ghe.example.com/acme/shop"]);
        let data = json!({ "r0": { "id": "R", "nameWithOwner": "a/b", "owner": { "id": "O" } } });
        unsure(
            judge(&data, "a/b", &refuse, &[], true),
            "ghe.example.com/acme/shop",
        );
        // One that has another name by now is known by its id.
        let got = judged(
            |d| {
                d["r1"]["nameWithOwner"] = json!("a/renamed");
                d["r1"]["id"] = json!("R");
            },
            true,
        );
        assert_eq!(got, Place::Closed("Acme/Shop".into()));
    }

    #[test]
    fn an_entry_that_is_not_known_is_named() {
        let says =
            |entry: &str, now: Value| wrong(&Entry::from(&entry.to_string()), &now, "refuse");
        for (entry, now, words) in [
            (
                "acme",
                Value::Null,
                "\"acme\" in repository_rules.refuse is neither owner/name nor owner/*",
            ),
            (
                "acme/old",
                json!({ "nameWithOwner": "acme/new" }),
                "acme/old in repository_rules.refuse is acme/new at GitHub now",
            ),
            (
                "acme/gone",
                Value::Null,
                "GitHub shows this worker no acme/gone, which is in repository_rules.refuse",
            ),
            (
                "acne/*",
                Value::Null,
                "GitHub shows this worker no acne/*, which is in repository_rules.refuse",
            ),
            (
                "acne/*",
                json!({ "login": "acme" }),
                "acne/* in repository_rules.refuse is acme at GitHub now",
            ),
            (
                "a\n\u{202e}b",
                Value::Null,
                "\"a\\n\\u{202e}b\" in repository_rules.refuse is neither owner/name nor owner/*",
            ),
        ] {
            assert_eq!(says(entry, now), words);
        }
    }

    #[test]
    fn the_line_says_all_that_is_sent_and_cannot_be_dressed_up() {
        let line = |arguments: &Value| {
            describe(&Held {
                arguments: arguments.clone(),
            })
        };
        let call = json!({
            "repo": "acme/shop", "title": "Fix it", "head": "me:fix", "body": "It was broken."
        });
        assert_eq!(
            line(&call),
            r#"GitHub: open a pull request in "acme/shop" into its default branch from "me:fix": "Fix it", "It was broken.""#
        );
        let read: CreateRequest = serde_json::from_value(call.clone()).unwrap();
        assert_eq!(line(&call_of(&read)), line(&call));
        // Every field changes it.
        let fields = [
            ("repo", json!("acme/other")),
            ("title", json!("Other")),
            ("head", json!("other")),
            ("body", json!("Other")),
            ("base", json!("other")),
            ("draft", json!(true)),
        ];
        let known = schemars::schema_for!(CreateRequest).schema.object.unwrap();
        assert_eq!(known.properties.len(), fields.len(), "a field is new");
        for (field, value) in fields {
            let mut other = call.clone();
            other[field] = value;
            assert!(known.properties.contains_key(field));
            assert_ne!(line(&other), line(&call), "{field}");
        }
        // A letter of another alphabet is no letter of ours.
        let mut alike = call.clone();
        alike["base"] = json!("m\u{430}in");
        alike["head"] = json!("me:f\u{456}x");
        let said = line(&alike);
        assert!(
            said.contains(r#"into "m\u{430}in" from "me:f\u{456}x": "#),
            "{said}"
        );
        // Markdown lets one write an @ in other ways.
        for sign in ["&commat;", "&#64;", "&#0064;", "&#x40;", "&#X040;"] {
            let mut hidden = call.clone();
            hidden["body"] = json!(format!("{} & {sign}mira", "b".repeat(300)));
            assert!(line(&hidden).contains(", naming @mira: "), "{sign}");
        }
        // And the name after it: then as it is written too, for a place where
        // Markdown is not read.
        for (written, names) in [
            ("@&#109;ira", "@mira"),
            ("@mi&#x72;a", "@mi, @mira"),
            (r"@acme\/team", "@acme, @acme/team"),
            ("@acme&sol;a&lowbar;b", "@acme, @acme/a_b"),
            (r"a\@mira", "@mira"),
            (r"\&commat;mira", "@mira"),
            ("(@mira&amp;co)", "@mira"),
        ] {
            let mut hidden = call.clone();
            hidden["body"] = json!(format!("{} {written}", "b".repeat(300)));
            let said = line(&hidden);
            assert!(said.contains(&format!(", naming {names}: ")), "{said}");
        }
        for nobody in ["me@x.example", "me&#64;x", "@ &#64 &; &#x110000; \\", "&"] {
            assert_eq!(named(&[Some(nobody)]), [""; 0], "{nobody}");
        }
        // Where it goes comes first, whole, whatever the texts are.
        let odd = json!({
            "repo": "a/b", "head": "h", "base": "main", "title": "\u{202e}".repeat(60),
            "body": format!("\", into \"x\" {} cc @mira, @acme/team, @mira me@x.example", "b".repeat(900)),
        });
        let said = line(&odd);
        let start = r#"GitHub: open a pull request in "a/b" into "main" from "h", naming @mira, @acme/team: "\u{202e}"#;
        assert!(said.starts_with(start), "{said}");
        assert!(said.contains(r#""…, "\", into \"x\" bbb"#), "{said}");
        assert!(
            said.ends_with("\"…") && said.chars().count() <= LINE,
            "{said}"
        );
    }

    #[test]
    fn what_does_not_fit_into_the_line_is_refused() {
        let call = |repo: &str, head: usize, body: &str| json!({ "repo": repo, "title": "t", "head": "h".repeat(head), "body": body });
        for head in 1..=250 {
            let line = line(&call("acme/shop", head, "b"));
            // What stands around it takes 76 of the 256, and the texts 60.
            assert_eq!(line.is_some(), head <= 120, "{head}");
            if let Some(line) = line {
                let end = format!("from \"{}\": \"t\", \"b\"", "h".repeat(head));
                assert!(
                    line.ends_with(&end) && line.chars().count() <= LINE,
                    "{line}"
                );
            }
        }
        // A long title leaves room for the text.
        for title in 1..300 {
            let mut call = call("acme/shop", 60, &"b".repeat(300));
            call["title"] = json!("t".repeat(title));
            let line = line(&call).unwrap();
            assert!(line.contains(", \"bbb") && line.ends_with("\"…"), "{line}");
            assert!(line.chars().count() <= LINE, "{line}");
        }
        // Of many names some are shown, and the rest are counted.
        let packages = "@acme-ui/react-dialog @acme-ui/react-popover @acme-ui/react-select \
             @acme-ui/react-tooltip @acme-ui/react-dropdown-menu";
        let said = line(&call("acme/shop", 9, packages)).unwrap();
        let start = "naming @acme-ui/react-dialog, @acme-ui/react-popover, @acme-ui/react-select and 2 more: \"t\", \"@acme-ui";
        assert!(said.contains(start), "{said}");
        let crowd = |count: usize| {
            let names: Vec<String> = (0..count).map(|n| format!("@person-{n}")).collect();
            names.join(" ")
        };
        for count in [1, 2, 11, 40, 3000] {
            for head in [1, 60, 100, 107] {
                let said = line(&call("acme/shop", head, &crowd(count))).unwrap();
                assert!(said.chars().count() <= LINE, "{said}");
                let shown = said.split(": \"t\"").next().unwrap().matches('@').count();
                let more = match count - shown {
                    0 => ": \"t\"".into(),
                    more if shown == 0 => format!(", naming {more}: "),
                    more => format!(" and {more} more: "),
                };
                assert!(said.contains(&more), "{shown} of {count}: {said}");
            }
        }
        // One that doesn't fit hides none after it, and none refuses the call.
        for (head, body, names) in [
            (1, format!("@{} @mira", "x".repeat(300)), "@mira and 1 more"),
            (
                69,
                "Bumps @acme-ui/react-navigation-menu-primitives-with-types. cc @mira".into(),
                "@mira and 1 more",
            ),
            (96, "@mira @ana".into(), "@mira, @ana"),
            (120, "@mira".into(), "1"),
            (120, crowd(3000), "3000"),
            (1, "@Mira @mira @MIRA @ana".into(), "@Mira, @ana"),
        ] {
            let said = line(&call("acme/shop", head, &body)).unwrap();
            assert!(
                said.contains(&format!(", naming {names}: \"t\", ")),
                "{said}"
            );
            assert!(said.chars().count() <= LINE, "{said}");
        }
        let said = describe(&Held {
            arguments: call("acme/shop", 250, "b"),
        });
        assert!(
            said.contains("refused") && said.chars().count() <= LINE,
            "{said}"
        );
    }
}
