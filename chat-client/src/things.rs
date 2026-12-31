//! What of other workers can stand in a message as a card: a ticket of Kanban, a pull request of GitHub, rows of a
//! database. An object of Storage becomes a file of the conversation.
//!
//! A card is a picture of the moment it was sent: whoever reads it may not have that worker, or may not see what it
//! shows. So everything it needs is written down here, and nothing is asked for again when it is shown.
//!
//! Here is what is asked of each worker and what its answers become. The shapes are those of their functions.

use std::cmp::Reverse;

use iii_chat_protocol::conversation::Kind as Talk;
use iii_chat_protocol::entry::{MAX_PREVIEW_TEXT, MAX_TEXT, MAX_TITLE, line};
use iii_chat_protocol::parts::{
    MAX_KEY, MAX_LANES, MAX_MARK, MAX_MARKS, MAX_ROW, MAX_ROWS, MAX_SHOWN, MAX_STATE, Mark, Row,
    Thing, Tone,
};
use iii_chat_protocol::{ChatError, Res};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::chat::Chat;
use crate::others::Others;
use crate::pictures;
use crate::session::Session;
use crate::store::Message;
use crate::view::{self, FileView, ThingView};

/// A worker of this machine answers from its own memory or file.
const HERE_MS: u64 = 10_000;
/// Those that ask somebody on the internet, or a database.
const AWAY_MS: u64 = 20_000;
/// A look at whether there is anything to choose from holds up a menu.
const READY_MS: u64 = 2_500;
/// A part of a file.
const PART_MS: u64 = 60_000;
/// Storage gives 10 MiB at a time at most.
const PART: u64 = 8 * 1024 * 1024;
/// So many are listed.
const LISTED: usize = 30;
/// Without a repository, pull requests are looked for in so many of those the person works in.
const REPOS: usize = 5;

/// Something a card can be of.
struct Kind {
    kind: &'static str,
    name: &'static str,
    worker: &'static str,
    prefix: &'static str,
    /// What is asked of the worker. One without them is too old.
    needs: &'static [&'static str],
}

const KINDS: [Kind; 4] = [
    Kind {
        kind: "ticket",
        name: "Ticket",
        worker: "Kanban",
        prefix: "kanban::",
        needs: &[
            "kanban::mention::search",
            "kanban::ticket::get",
            "kanban::board::get",
        ],
    },
    Kind {
        kind: "pull",
        name: "Pull request",
        worker: "GitHub",
        prefix: "github::",
        needs: &[
            "github::repo::recent",
            "github::pr::list",
            "github::pr::view",
        ],
    },
    Kind {
        kind: "file",
        name: "File",
        worker: "Storage",
        prefix: "storage::",
        needs: &[
            "storage::listBuckets",
            "storage::listObjects",
            "storage::getObject",
        ],
    },
    Kind {
        kind: "rows",
        name: "Rows",
        worker: "Database",
        prefix: "database::",
        needs: &[
            "database::listDatabases",
            "database::listTables",
            "database::query",
            "database::browseTable",
        ],
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct KindView {
    /// `ticket`, `pull`, `file` or `rows`.
    pub kind: String,
    /// Such as `Ticket`.
    pub name: String,
    /// Such as `Kanban`.
    pub worker: String,
    /// There is something to choose from.
    pub ready: bool,
    /// Why not. Empty when it is ready.
    pub why: String,
}

/// Something to choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub text: String,
    /// Short, such as `WEB-31` or `#212`.
    pub hint: String,
    /// A folder, a bucket, a repository or a connection: search `inside` it.
    pub opens: bool,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Found {
    pub items: Vec<Item>,
    pub more: bool,
}

/// A ticket that was made of a message.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Made {
    /// Such as `WEB-32`.
    pub key: String,
    pub title: String,
    pub url: String,
    /// The same as a card, to send it.
    pub thing: ThingView,
}

/// Whether any of them can be added on this engine.
pub fn any(others: &Others) -> bool {
    KINDS.iter().any(|kind| others.has_all(kind.needs))
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}

fn list<'a>(value: &'a Value, field: &str) -> &'a [Value] {
    value[field].as_array().map_or(&[], Vec::as_slice)
}

/// One line of at most so many characters, which says when there was more.
fn short(words: &str, most: usize) -> String {
    let whole = line(words, usize::MAX);
    if whole.chars().count() <= most {
        return whole;
    }
    let cut: String = whole.chars().take(most - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The first line that says something. That code begins says nothing.
fn first_line(words: &str) -> String {
    let mut lines = words.lines().map(str::trim);
    let line = lines.find(|line| !line.is_empty() && !line.starts_with("```"));
    line.unwrap_or_default().to_owned()
}

/// A card that can be sent. What another worker wrote may be anything.
fn made(mut thing: Thing) -> Res<Thing> {
    if thing.title.is_empty() {
        thing.title = if thing.key.is_empty() {
            "Untitled".into()
        } else {
            thing.key.clone()
        };
    }
    if thing.check().is_err() {
        // An address that is none is left out; the rest was cut to its size.
        thing.url = String::new();
    }
    thing.check()?;
    Ok(thing)
}

fn matches(item: &Item, words: &str) -> bool {
    let words = words.trim().to_lowercase();
    words.is_empty()
        || [&item.title, &item.text, &item.hint]
            .iter()
            .any(|field| field.to_lowercase().contains(&words))
}

fn first(items: impl IntoIterator<Item = Item>, more: bool) -> Found {
    let mut items: Vec<Item> = items.into_iter().collect();
    let more = more || items.len() > LISTED;
    items.truncate(LISTED);
    Found { items, more }
}

// Tickets.

/// The page of a ticket on the machine of whoever opens it.
fn ticket_link(key: &str) -> String {
    let context = json!({ "id": key }).to_string();
    let context = utf8_percent_encode(&context, NON_ALPHANUMERIC);
    format!("http://localhost:3113/#/worker/kanban/kanban-ticket?context={context}")
}

fn ticket_item(row: &Value) -> Item {
    Item {
        id: text(row, "id").to_owned(),
        title: short(text(row, "label"), MAX_TITLE),
        text: short(text(row, "description"), MAX_TITLE),
        hint: short(text(row, "hint"), MAX_KEY),
        opens: false,
    }
}

/// `columns` are those of the board the ticket is on, in their order.
fn ticket(answer: &Value, columns: &[Value]) -> Res<Thing> {
    let status = text(answer, "status");
    let label = |column: &Value| short(text(column, "label"), MAX_STATE);
    let at = columns.iter().position(|c| text(c, "id") == status);
    let here = at.map(|at| &columns[at]);
    // A ticket goes through all of them but where it ends when nobody wants it any more.
    let mut lanes: Vec<(bool, String)> = columns
        .iter()
        .map(|column| (text(column, "id") == status, column))
        .filter(|(here, column)| *here || text(column, "stage") != "canceled")
        .map(|(here, column)| (here, label(column)))
        .filter(|(_, label)| !label.is_empty())
        .collect();
    // Of a long board, the ones around it.
    let stands = lanes.iter().position(|(here, _)| *here).unwrap_or(0);
    let from = (stands + 1).saturating_sub(MAX_LANES / 2 + 1);
    let from = from.min(lanes.len().saturating_sub(MAX_LANES));
    lanes = lanes.into_iter().skip(from).take(MAX_LANES).collect();
    let key = text(answer, "key");
    let assignee = short(text(answer, "assignee"), MAX_STATE);
    made(Thing {
        kind: "ticket".into(),
        id: text(answer, "id").to_owned(),
        key: short(key, MAX_KEY),
        title: short(text(answer, "title"), MAX_TITLE),
        text: match assignee.as_str() {
            "" => String::new(),
            assignee => format!("Assigned to {assignee}"),
        },
        state: here.map_or_else(|| short(status, MAX_STATE), label),
        tone: match here.map(|column| text(column, "stage")) {
            Some("doing") => Tone::Info,
            Some("review") => Tone::Warning,
            Some("done") => Tone::Success,
            _ => Tone::Neutral,
        },
        url: ticket_link(key),
        lanes: lanes.into_iter().map(|(_, label)| label).collect(),
        ..Thing::default()
    })
}

// Pull requests.

/// A pull request by the name of its repository and its number.
#[derive(Debug, PartialEq, Eq)]
struct Pull {
    repo: String,
    number: u64,
}

impl Pull {
    /// `owner/name#212`, or its address on GitHub.
    fn read(words: &str) -> Option<Self> {
        let words = words.trim();
        let (repo, number) = match words.split_once('#') {
            Some(parts) if !words.contains("://") => parts,
            _ => {
                let path = words.split_once("://")?.1.split_once('/')?.1;
                let (repo, rest) = path.split_once("/pull/")?;
                (repo, rest.split(['/', '?', '#']).next()?)
            }
        };
        Some(Self {
            repo: is_repo(repo).then(|| repo.to_owned())?,
            number: number.parse().ok()?,
        })
    }
}

fn is_repo(name: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    name.split_once('/')
        .is_some_and(|(owner, name)| plain(owner) && plain(name))
}

fn author(pull: &Value) -> String {
    let author = &pull["author"];
    let name = text(author, "name");
    let name = if name.is_empty() {
        text(author, "login")
    } else {
        name
    };
    short(name, MAX_MARK)
}

fn pull_state(pull: &Value) -> (&'static str, Tone) {
    match text(pull, "state") {
        "MERGED" => ("Merged", Tone::Success),
        "CLOSED" => ("Closed", Tone::Danger),
        _ if pull["isDraft"] == true => ("Draft", Tone::Neutral),
        _ => ("Open", Tone::Info),
    }
}

fn pull_item(repo: &str, pull: &Value) -> Item {
    let number = pull["number"].as_u64().unwrap_or_default();
    let (state, _) = pull_state(pull);
    let words = [author(pull), state.to_owned(), repo.to_owned()];
    let words: Vec<String> = words.into_iter().filter(|w| !w.is_empty()).collect();
    Item {
        id: format!("{repo}#{number}"),
        title: short(text(pull, "title"), MAX_TITLE),
        text: words.join(" · "),
        hint: format!("#{number}"),
        opens: false,
    }
}

fn repo_item(row: &Value) -> Item {
    let repo = text(row, "repo");
    Item {
        id: repo.to_owned(),
        title: repo.to_owned(),
        text: match row["open_prs"].as_u64().unwrap_or_default() {
            1 => "1 open pull request".into(),
            n => format!("{n} open pull requests"),
        },
        hint: String::new(),
        opens: true,
    }
}

/// What failed comes first, then what is not done: there is room for the first ones only.
fn marks(checks: &Value) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::new();
    for check in list(checks, "value") {
        let name = short(text(check, "name"), MAX_MARK);
        let tone = match text(check, "bucket") {
            "pass" => Tone::Success,
            "fail" => Tone::Danger,
            "pending" => Tone::Warning,
            _ => Tone::Neutral,
        };
        if !name.is_empty() && marks.iter().all(|mark| mark.name != name) {
            marks.push(Mark { name, tone });
        }
    }
    marks.sort_by_key(|mark| match mark.tone {
        Tone::Danger => 0,
        Tone::Warning => 1,
        _ => 2,
    });
    marks.truncate(MAX_MARKS);
    marks
}

fn pull(of: &Pull, value: &Value, checks: &Value) -> Res<Thing> {
    let (state, tone) = pull_state(value);
    let count = |field: &str| value[field].as_u64();
    let lines = match (count("additions"), count("deletions")) {
        (Some(more), Some(less)) => format!("{more} lines more, {less} less"),
        _ => String::new(),
    };
    let wrote = match author(value).as_str() {
        "" => String::new(),
        author => format!("{author} wrote it"),
    };
    let words: Vec<String> = [wrote, lines]
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect();
    made(Thing {
        kind: "pull".into(),
        id: format!("{}#{}", of.repo, of.number),
        key: format!("#{}", of.number),
        title: short(text(value, "title"), MAX_TITLE),
        text: words.join(". "),
        state: state.into(),
        tone,
        url: text(value, "url").to_owned(),
        marks: marks(checks),
        ..Thing::default()
    })
}

// Files.

fn size(bytes: u64) -> String {
    let bytes = bytes as f64;
    match bytes {
        b if b < 1024.0 => format!("{b} bytes"),
        b if b < 1024.0 * 1024.0 => format!("{:.0} KB", b / 1024.0),
        b if b < 1024.0 * 1024.0 * 1024.0 => format!("{:.1} MB", b / (1024.0 * 1024.0)),
        b => format!("{:.1} GB", b / (1024.0 * 1024.0 * 1024.0)),
    }
}

fn last_name(key: &str) -> &str {
    let key = key.trim_end_matches('/');
    key.rsplit('/').next().unwrap_or(key)
}

fn object_items(bucket: &str, inside: &str, answer: &Value) -> Vec<Item> {
    let folders = list(answer, "common_prefixes")
        .iter()
        .filter_map(Value::as_str);
    let folders = folders.map(|prefix| Item {
        id: format!("{bucket}/{prefix}"),
        title: short(last_name(prefix), MAX_TITLE),
        text: "Folder".into(),
        hint: String::new(),
        opens: true,
    });
    let objects = list(answer, "objects")
        .iter()
        // What some programs put there so that an empty folder shows.
        .filter(|object| text(object, "key") != inside && !text(object, "key").ends_with('/'));
    let objects = objects.map(|object| Item {
        id: format!("{bucket}/{}", text(object, "key")),
        title: short(last_name(text(object, "key")), MAX_TITLE),
        text: size(object["size"].as_u64().unwrap_or_default()),
        hint: String::new(),
        opens: false,
    });
    folders.chain(objects).collect()
}

// Rows.

/// A saved query or a table of a connection.
#[derive(Debug, PartialEq, Eq)]
enum Rows {
    Query {
        db: String,
        id: String,
    },
    Table {
        db: String,
        schema: String,
        name: String,
    },
}

impl Rows {
    fn read(id: &str) -> Option<Self> {
        let parts: Vec<String> = id
            .split('/')
            .map(|part| percent_decode_str(part).decode_utf8_lossy().into_owned())
            .collect();
        Some(match parts.as_slice() {
            [db, what, id] if what == "query" => Self::Query {
                db: db.clone(),
                id: id.clone(),
            },
            [db, what, schema, name] if what == "table" => Self::Table {
                db: db.clone(),
                schema: schema.clone(),
                name: name.clone(),
            },
            _ => return None,
        })
    }

    fn id(&self) -> String {
        const KEPT: &percent_encoding::AsciiSet =
            &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.');
        let part = |text: &str| utf8_percent_encode(text, KEPT).to_string();
        match self {
            Self::Query { db, id } => format!("{}/query/{}", part(db), part(id)),
            Self::Table { db, schema, name } => {
                format!("{}/table/{}/{}", part(db), part(schema), part(name))
            }
        }
    }
}

fn number(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(n) => n.as_f64(),
        // Exact numbers come as words. A code such as `007` is none.
        Value::String(s) => {
            let digits = s.strip_prefix('-').unwrap_or(s);
            let plain = digits.bytes().all(|b| b.is_ascii_digit() || b == b'.');
            let code = digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.");
            (plain && !code).then(|| s.parse().ok()).flatten()
        }
        _ => None,
    };
    number.filter(|n: &f64| n.is_finite())
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => short(s, MAX_SHOWN),
        other => short(&other.to_string(), MAX_SHOWN),
    }
}

/// The rows of an answer as names with a number each, which the pages draw as bars. Where no column is a number, the
/// other values stand as words.
fn bars(answer: &Value) -> Vec<Row> {
    let columns: Vec<&str> = list(answer, "columns")
        .iter()
        .map(|column| text(column, "name"))
        .collect();
    let rows: Vec<&Map<String, Value>> = list(answer, "rows")
        .iter()
        .filter_map(Value::as_object)
        .take(MAX_ROWS)
        .collect();
    let of = |row: &Map<String, Value>, column: &str| row.get(column).cloned().unwrap_or_default();
    let is_number = |column: &&&str| {
        let mut values = rows
            .iter()
            .map(|row| of(row, column))
            .filter(|v| !v.is_null());
        let first = values.next();
        first.is_some_and(|v| number(&v).is_some()) && values.all(|v| number(&v).is_some())
    };
    // It says which row it is and nothing about it.
    let is_id = |column: &&&str| {
        let name = column.to_lowercase();
        name == "id" || name == "uuid" || name.ends_with("_id")
    };
    let words = || columns.iter().filter(|c| !is_number(c));
    let name = words()
        .find(|c| !is_id(c))
        .or_else(|| words().next())
        .or_else(|| columns.first());
    let Some(name) = name else {
        return Vec::new();
    };
    let value = columns
        .iter()
        .filter(|column| *column != name && is_number(column))
        .find(|column| !is_id(column));
    rows.iter()
        .map(|row| {
            let label = match short(&shown(&of(row, name)), MAX_ROW) {
                empty if empty.is_empty() => "–".into(),
                label => label,
            };
            let Some(value) = value else {
                let rest = columns.iter().filter(|c| *c != name && !is_id(c));
                let rest: Vec<String> = rest.map(|c| shown(&of(row, c))).collect();
                let rest: Vec<String> = rest.into_iter().filter(|v| !v.is_empty()).collect();
                return Row {
                    name: label,
                    value: 0.0,
                    shown: short(&rest.join(" · "), MAX_SHOWN),
                };
            };
            let value = of(row, value);
            Row {
                name: label,
                value: number(&value).unwrap_or_default(),
                shown: shown(&value),
            }
        })
        .collect()
}

fn rows_thing(id: String, title: &str, about: &str, answer: &Value) -> Res<Thing> {
    let rows = bars(answer);
    let more = answer["truncated"] == true || answer["has_more"] == true;
    let mut words = short(about, MAX_PREVIEW_TEXT - 40);
    if more {
        let first = format!("The first {} rows.", rows.len());
        words = match words.as_str() {
            "" => first,
            about => format!("{about} {first}"),
        };
    }
    made(Thing {
        kind: "rows".into(),
        id,
        title: short(title, MAX_TITLE),
        text: words,
        rows,
        ..Thing::default()
    })
}

fn no_such(what: &str) -> ChatError {
    ChatError::new("NOT_FOUND", format!("There is no such {what} here."))
}

impl Chat {
    /// What can be added, of the workers on this engine.
    pub async fn thing_kinds(&self) -> Vec<KindView> {
        self.look_around().await;
        let there = KINDS
            .iter()
            .filter(|kind| self.others.has_any(kind.prefix))
            .map(async |kind| {
                let why = self.not_ready(kind).await;
                KindView {
                    kind: kind.kind.into(),
                    name: kind.name.into(),
                    worker: kind.worker.into(),
                    ready: why.is_none(),
                    why: why.unwrap_or_default(),
                }
            });
        futures_util::future::join_all(there).await
    }

    async fn not_ready(&self, kind: &Kind) -> Option<String> {
        if !self.others.has_all(kind.needs) {
            return Some(format!(
                "Update the {} worker of this machine.",
                kind.worker
            ));
        }
        let (function, field, none) = match kind.kind {
            "file" => (
                "storage::listBuckets",
                "buckets",
                "Storage has no bucket yet.",
            ),
            "rows" => (
                "database::listDatabases",
                "databases",
                "No database is connected yet.",
            ),
            // Whether somebody is signed in to GitHub is known only once it is asked.
            _ => return None,
        };
        match self.other(kind.worker, function, json!({}), READY_MS).await {
            Ok(answer) if list(&answer, field).is_empty() => Some(none.into()),
            Ok(_) => None,
            Err(error) => Some(error.message),
        }
    }

    pub async fn thing_search(&self, kind: &str, words: &str, inside: &str) -> Res<Found> {
        match kind {
            "ticket" => {
                let ask = json!({ "query": words.trim(), "limit": LISTED + 1 });
                let answer = self.other("Kanban", "kanban::mention::search", ask, HERE_MS);
                let answer = answer.await?;
                Ok(first(list(&answer, "items").iter().map(ticket_item), false))
            }
            "pull" => self.search_pulls(words.trim(), inside).await,
            "file" => self.search_files(words, inside).await,
            "rows" => self.search_rows(words, inside).await,
            _ => Err(no_such("kind of card")),
        }
    }

    pub async fn thing_get(&self, kind: &str, id: &str) -> Res<Thing> {
        match kind {
            "ticket" => {
                let ask = json!({ "id": id.trim() });
                let answer = self.other("Kanban", "kanban::ticket::get", ask, HERE_MS);
                self.ticket_card(&answer.await?).await
            }
            "pull" => {
                let of = Pull::read(id).ok_or_else(|| no_such("pull request"))?;
                self.pull_card(&of).await
            }
            "rows" => self.rows_card(id).await,
            "file" => Err(ChatError::invalid(
                "A file of Storage is added with chat-client::thing::file.",
            )),
            _ => Err(no_such("kind of card")),
        }
    }

    /// The ticket as a card, with the columns of its board. Without them it is a card all the same.
    async fn ticket_card(&self, answer: &Value) -> Res<Thing> {
        let mut ask = json!({ "limit": 1, "compact": true });
        if let Some(board) = answer["board"].as_str() {
            ask["board"] = json!(board);
        }
        let board = self.other("Kanban", "kanban::board::get", ask, HERE_MS);
        let board = board.await.unwrap_or_default();
        ticket(answer, list(&board, "columns"))
    }

    async fn github(&self, function: &str, payload: Value) -> Res<Value> {
        self.other("GitHub", function, payload, AWAY_MS).await
    }

    async fn pull_card(&self, of: &Pull) -> Res<Thing> {
        let ask = json!({ "repo": of.repo, "number": of.number });
        let (view, checks) = tokio::join!(
            self.github("github::pr::view", ask.clone()),
            self.github("github::pr::checks", ask),
        );
        // One without checks answers with an error.
        pull(of, &view?["value"], &checks.unwrap_or_default())
    }

    async fn search_pulls(&self, words: &str, inside: &str) -> Res<Found> {
        if let Some(of) = Pull::read(words) {
            let ask = json!({ "repo": of.repo, "number": of.number });
            let found = self.github("github::pr::view", ask).await?;
            return Ok(first([pull_item(&of.repo, &found["value"])], false));
        }
        let (repos, folders) = if inside.is_empty() {
            let recent = self.github("github::repo::recent", json!({ "limit": LISTED }));
            let recent = recent.await?;
            let rows = list(&recent, "repos").iter();
            let folders: Vec<Item> = rows.map(repo_item).filter(|i| matches(i, words)).collect();
            let rows = list(&recent, "repos").iter().take(REPOS);
            let names: Vec<String> = rows.map(|row| text(row, "repo").to_owned()).collect();
            (names, folders)
        } else if is_repo(inside) {
            (vec![inside.to_owned()], Vec::new())
        } else {
            return Err(no_such("repository"));
        };
        let number: Option<u64> = words.trim_start_matches('#').parse().ok();
        let asked = repos.iter().map(async |repo| {
            let found = if let Some(number) = number {
                let ask = json!({ "repo": repo, "number": number });
                let found = self.github("github::pr::view", ask).await;
                found.map(|found| vec![found["value"].clone()])
            } else {
                let mut ask = json!({ "repo": repo, "limit": LISTED, "state": "open" });
                if !words.is_empty() {
                    ask["search"] = json!(words);
                    ask["state"] = json!("all");
                }
                let found = self.github("github::pr::list", ask).await;
                found.map(|found| list(&found, "value").to_vec())
            };
            found.map(|pulls| {
                let pulls = pulls.into_iter();
                pulls
                    .map(|pull| (text(&pull, "updatedAt").to_owned(), pull_item(repo, &pull)))
                    .collect::<Vec<_>>()
            })
        });
        let mut pulls = Vec::new();
        let mut failed = None;
        for answer in futures_util::future::join_all(asked).await {
            match answer {
                Ok(found) => pulls.extend(found),
                Err(error) => failed = Some(error),
            }
        }
        // A number that one repository does not have is no problem; one that is alone is asked about.
        if let Some(error) = failed.filter(|_| pulls.is_empty() && folders.is_empty()) {
            return Err(error);
        }
        pulls.sort_by_key(|(at, _)| Reverse(at.clone()));
        let pulls = pulls.into_iter().map(|(_, item)| item);
        // The repositories stand after what was changed last, and never go missing behind it.
        let folders: Vec<Item> = folders.into_iter().take(LISTED / 2).collect();
        let pulls: Vec<Item> = pulls.take(LISTED - folders.len()).collect();
        Ok(first(pulls.into_iter().chain(folders), false))
    }

    async fn search_files(&self, words: &str, inside: &str) -> Res<Found> {
        let Some((bucket, folder)) = (match inside {
            "" => None,
            inside => Some(inside.split_once('/').unwrap_or((inside, ""))),
        }) else {
            let answer = self.other("Storage", "storage::listBuckets", json!({}), HERE_MS);
            let answer = answer.await?;
            let buckets = list(&answer, "buckets").iter().map(|bucket| Item {
                id: text(bucket, "name").to_owned(),
                title: short(text(bucket, "name"), MAX_TITLE),
                text: short(text(bucket, "provider"), MAX_TITLE),
                hint: String::new(),
                opens: true,
            });
            return Ok(first(buckets.filter(|item| matches(item, words)), false));
        };
        let ask = json!({ "bucket": bucket, "prefix": folder, "delimiter": "/", "limit": 1000 });
        let answer = self.other("Storage", "storage::listObjects", ask, AWAY_MS);
        let answer = answer.await?;
        let items = object_items(bucket, folder, &answer).into_iter();
        let more = answer["next_cursor"].is_string();
        Ok(first(items.filter(|item| matches(item, words)), more))
    }

    async fn database(&self, function: &str, payload: Value) -> Res<Value> {
        self.other("Database", function, payload, AWAY_MS).await
    }

    async fn search_rows(&self, words: &str, inside: &str) -> Res<Found> {
        if inside.is_empty() {
            let answer = self.database("database::listDatabases", json!({})).await?;
            let connections = list(&answer, "databases").iter().map(|db| {
                let shown = db["display"].as_str().unwrap_or_else(|| text(db, "name"));
                Item {
                    id: text(db, "name").to_owned(),
                    title: short(shown, MAX_TITLE),
                    text: short(text(db, "driver"), MAX_TITLE),
                    hint: String::new(),
                    opens: true,
                }
            });
            return Ok(first(connections.filter(|i| matches(i, words)), false));
        }
        let ask = json!({ "db": inside });
        let (queries, tables) = tokio::join!(
            // An older worker, or an engine without `state`, has none.
            self.database("database::listSavedQueries", ask.clone()),
            self.database("database::listTables", ask),
        );
        let queries = queries.unwrap_or_default();
        let queries = list(&queries, "queries").iter().map(|query| {
            let about = short(text(query, "description"), MAX_TITLE);
            Item {
                id: Rows::Query {
                    db: inside.to_owned(),
                    id: text(query, "id").to_owned(),
                }
                .id(),
                title: short(text(query, "name"), MAX_TITLE),
                text: if about.is_empty() {
                    "Saved query".into()
                } else {
                    about
                },
                hint: String::new(),
                opens: false,
            }
        });
        let tables = tables?;
        let tables = list(&tables, "tables").iter().map(|table| Item {
            id: Rows::Table {
                db: inside.to_owned(),
                schema: text(table, "schema").to_owned(),
                name: text(table, "name").to_owned(),
            }
            .id(),
            title: short(text(table, "name"), MAX_TITLE),
            text: match text(table, "kind") {
                "view" => "View".into(),
                _ => "Table".into(),
            },
            hint: short(text(table, "schema"), MAX_KEY),
            opens: false,
        });
        let all = queries.chain(tables);
        Ok(first(all.filter(|item| matches(item, words)), false))
    }

    async fn rows_card(&self, id: &str) -> Res<Thing> {
        let limit = MAX_ROWS;
        match Rows::read(id).ok_or_else(|| no_such("query or table"))? {
            Rows::Table { db, schema, name } => {
                let mut ask = json!({
                    "db": db, "table": name, "page_size": limit, "include_total": false, "timeout_ms": HERE_MS,
                });
                if !schema.is_empty() {
                    ask["schema"] = json!(schema);
                }
                let answer = self.database("database::browseTable", ask).await?;
                rows_thing(id.to_owned(), &name, "", &answer)
            }
            Rows::Query { db, id: query } => {
                let saved = self.database("database::listSavedQueries", json!({ "db": db }));
                let saved = saved.await?;
                let mut saved = list(&saved, "queries").iter();
                let saved = saved.find(|one| text(one, "id") == query);
                let saved = saved.ok_or_else(|| no_such("saved query"))?;
                let ask = json!({ "db": db, "sql": saved["sql"], "timeout_ms": HERE_MS, "max_rows": limit });
                let answer = self.database("database::query", ask).await?;
                let (name, about) = (text(saved, "name"), text(saved, "description"));
                rows_thing(id.to_owned(), name, about, &answer)
            }
        }
    }

    /// An object of Storage as a file of a conversation.
    pub async fn thing_file(
        &self,
        session: &Session,
        conversation: &str,
        id: &str,
    ) -> Res<FileView> {
        session.may_write(conversation)?;
        let (bucket, key) = id.split_once('/').ok_or_else(|| no_such("file"))?;
        let max = self.max_file_bytes();
        let mut data: Vec<u8> = Vec::new();
        let mut etag = None;
        loop {
            let ask = json!({ "bucket": bucket, "key": key, "offset": data.len(), "length": PART });
            let part = self.other("Storage", "storage::getObject", ask, PART_MS);
            let part = part.await?;
            let whole = part["size"].as_u64().unwrap_or_default();
            if whole > max {
                let most = max / (1024 * 1024);
                return Err(ChatError::new(
                    "FILE_TOO_LARGE",
                    format!("A file has at most {most} MB."),
                ));
            }
            let mark = part["etag"].clone();
            let bytes = decode(text(&part, "body_base64"))?;
            let changed = etag.replace(mark.clone()).is_some_and(|was| was != mark);
            if changed || bytes.is_empty() && (data.len() as u64) < whole {
                return Err(ChatError::new(
                    "FILE_CHANGED",
                    "This file changed while it was read. Try again.",
                ));
            }
            data.extend(bytes);
            if data.len() as u64 >= whole {
                let looks = pictures::look(&data);
                let mime = match text(&part, "content_type") {
                    "" => looks.map_or("application/octet-stream", |(mime, ..)| mime),
                    mime => mime,
                };
                let sides = looks.map(|(_, width, height)| (width, height));
                let name = last_name(key);
                let file = session.put_file(conversation, name, mime, sides, &data, max);
                return Ok((&file.await?).into());
            }
        }
    }

    /// A ticket with the words of a message and its link. One of an open channel goes to the board of the team, where
    /// this machine is on one; one of a private conversation stays on this machine's own board.
    pub async fn ticket_of(
        &self,
        session: &Session,
        message: &Message,
        title: Option<&str>,
    ) -> Res<Made> {
        let (words, opening, link, open) = {
            let core = session.core();
            let link = core.link_to_message(&message.id)?;
            let open = core
                .store
                .talk(&message.conversation)?
                .and_then(|talk| talk.conversation)
                .is_some_and(|c| c.kind == Talk::Open);
            let words = view::words(&core, message)?;
            (core.text_of(message)?, first_line(&words), link, open)
        };
        let title = short(title.unwrap_or_default(), MAX_TITLE);
        let title = if title.is_empty() {
            short(&opening, 80)
        } else {
            title
        };
        if title.is_empty() {
            return Err(ChatError::invalid("Say what the ticket is called."));
        }
        let person = link.person.as_ref().map(|p| p.display_name.as_str());
        let place = match link.kind.as_str() {
            "direct" => "a direct message".to_owned(),
            _ => link.title.clone(),
        };
        let words: String = words.chars().take(MAX_TEXT).collect();
        let about = format!(
            "{words}\n\n{} in {place}: {}",
            person.unwrap_or("Somebody"),
            link.link
        );
        let ask = json!({ "title": title, "description": about.trim_start() });
        let create = async |ask: Value| {
            let id = "kanban::ticket::create";
            self.other("Kanban", id, ask, AWAY_MS).await
        };
        let mut answer = None;
        if open {
            let mut there = ask.clone();
            there["board"] = json!("team");
            answer = match create(there).await {
                Err(error) if error.code == "NO_TEAM_BOARD" => None,
                other => Some(other?),
            };
        }
        let answer = match answer {
            Some(answer) => answer,
            None => create(ask).await?,
        };
        // It is made: without its card it is told all the same.
        let thing = self.ticket_card(&answer).await?;
        Ok(Made {
            key: thing.key.clone(),
            title: thing.title.clone(),
            url: thing.url.clone(),
            thing: (&thing).into(),
        })
    }
}

fn decode(data: &str) -> Res<Vec<u8>> {
    use base64::Engine;
    let read = base64::engine::general_purpose::STANDARD.decode(data);
    read.map_err(|_| ChatError::new("NO_ANSWER", "Storage gave something that is no file."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(of: &[(&str, &str, &str)]) -> Vec<Value> {
        let column = |(id, label, stage): &(&str, &str, &str)| json!({ "id": id, "label": label, "stage": stage, "tickets": [], "total": 0 });
        of.iter().map(column).collect()
    }

    #[test]
    fn a_ticket_shows_its_column_among_those_of_its_board() {
        let board = columns(&[
            ("todo", "To do", "todo"),
            ("doing", "In progress", "doing"),
            ("review", "Review", "review"),
            ("done", "Done", "done"),
            ("canceled", "Canceled", "canceled"),
        ]);
        let mut answer = json!({ "id": "u-1", "key": "WEB-31", "title": "Pictures\nfor the page", "status": "doing",
            "assignee": "bia", "description": "secret plans" });
        let card = ticket(&answer, &board).unwrap();
        assert_eq!(card.title, "Pictures for the page");
        assert_eq!(
            (card.state.as_str(), card.tone),
            ("In progress", Tone::Info)
        );
        assert_eq!(card.lanes, ["To do", "In progress", "Review", "Done"]);
        assert_eq!(card.text, "Assigned to bia");
        assert_eq!(
            card.url,
            "http://localhost:3113/#/worker/kanban/kanban-ticket?context=%7B%22id%22%3A%22WEB%2D31%22%7D"
        );
        answer["status"] = json!("canceled");
        answer["assignee"] = Value::Null;
        let card = ticket(&answer, &board).unwrap();
        assert_eq!((card.state.as_str(), card.lanes.len()), ("Canceled", 5));
        assert_eq!(card.text, "");
        // The board did not answer.
        let card = ticket(&answer, &[]).unwrap();
        assert_eq!((card.state.as_str(), card.lanes.len()), ("canceled", 0));
    }

    #[test]
    fn of_a_long_board_the_columns_around_the_ticket_show() {
        let names: Vec<String> = (0..9).map(|n| format!("c{n}")).collect();
        let board: Vec<Value> = names
            .iter()
            .map(|n| json!({ "id": n, "label": n, "stage": "doing" }))
            .collect();
        for name in &names {
            let answer = json!({ "id": "u", "key": "A-1", "title": "t", "status": name });
            let card = ticket(&answer, &board).unwrap();
            assert_eq!(card.lanes.len(), MAX_LANES);
            assert!(card.lanes.contains(&card.state), "{name}: {:?}", card.lanes);
        }
    }

    #[test]
    fn a_pull_request_is_known_by_its_name_or_its_address() {
        let of = Pull {
            repo: "acme/web".into(),
            number: 212,
        };
        for words in [
            "acme/web#212",
            " https://github.com/acme/web/pull/212 ",
            "https://github.com/acme/web/pull/212/files?w=1#diff",
        ] {
            assert_eq!(Pull::read(words).as_ref(), Some(&of), "{words}");
        }
        for words in [
            "#212",
            "212",
            "web#212",
            "acme/web",
            "acme/web#x",
            "a b/c#1",
            "https://x.y/z",
        ] {
            assert_eq!(Pull::read(words), None, "{words}");
        }
    }

    #[test]
    fn a_pull_request_shows_its_checks_and_the_failed_ones_first() {
        let of = Pull {
            repo: "acme/web".into(),
            number: 212,
        };
        let value = json!({ "number": 212, "title": "The launch page", "state": "OPEN", "isDraft": false,
            "url": "https://github.com/acme/web/pull/212", "author": { "login": "caio", "name": "Caio" },
            "additions": 64, "deletions": 9 });
        let mut checks: Vec<Value> = (0..13)
            .map(|n| json!({ "name": format!("Unit {n}"), "bucket": "pass" }))
            .collect();
        checks.push(json!({ "name": "Build", "bucket": "pending" }));
        checks.push(json!({ "name": "Lint", "bucket": "fail" }));
        checks.push(json!({ "name": "Lint", "bucket": "pass" }));
        let card = pull(&of, &value, &json!({ "value": checks })).unwrap();
        assert_eq!((card.key.as_str(), card.state.as_str()), ("#212", "Open"));
        assert_eq!(card.text, "Caio wrote it. 64 lines more, 9 less");
        assert_eq!(card.marks.len(), MAX_MARKS);
        let first: Vec<(&str, Tone)> = card
            .marks
            .iter()
            .map(|m| (m.name.as_str(), m.tone))
            .collect();
        assert_eq!(
            first[..2],
            [("Lint", Tone::Danger), ("Build", Tone::Warning)]
        );
        // One that says little, with an address that opens something else.
        let bare = json!({ "state": "MERGED", "url": "javascript:alert(1)" });
        let card = pull(&of, &bare, &Value::Null).unwrap();
        assert_eq!((card.title.as_str(), card.url.as_str()), ("#212", ""));
    }

    #[test]
    fn a_name_and_a_number_become_bars() {
        let answer = json!({ "columns": [{ "name": "id" }, { "name": "week" }, { "name": "people" }], "rows": [
            { "id": 7, "week": "Week 49", "people": 41 }, { "id": 8, "week": "Week 50", "people": "96.50" },
            { "id": 9, "week": null, "people": null },
        ], "truncated": true });
        let card = rows_thing("main/query/1".into(), "Who signed up", "", &answer).unwrap();
        let rows: Vec<(&str, f64, &str)> = card
            .rows
            .iter()
            .map(|r| (r.name.as_str(), r.value, r.shown.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Week 49", 41.0, "41"),
                ("Week 50", 96.5, "96.50"),
                ("–", 0.0, "")
            ]
        );
        assert_eq!(card.text, "The first 3 rows.");
    }

    #[test]
    fn a_ticket_is_called_as_the_message_begins() {
        assert_eq!(
            first_line("\n The header is cut\nSee page 2."),
            "The header is cut"
        );
        assert_eq!(first_line("```ts\nretry()\n```"), "retry()");
        assert_eq!(first_line(" \n"), "");
    }

    #[test]
    fn other_values_stay_as_words() {
        let answer = json!({ "columns": [{ "name": "id" }, { "name": "name" }, { "name": "plan" }, { "name": "code" }],
            "rows": [{ "id": 1, "name": "Ana", "plan": "Team", "code": "007" }], "has_more": false });
        let card = rows_thing("x".into(), "people", "", &answer).unwrap();
        assert_eq!(
            (card.rows[0].name.as_str(), card.rows[0].shown.as_str()),
            ("Ana", "Team · 007")
        );
        // Numbers alone: the first says which row it is.
        let years = json!({ "columns": [{ "name": "year" }, { "name": "n" }], "rows": [{ "year": 2026, "n": 5 }] });
        let row = &bars(&years)[0];
        assert_eq!((row.name.as_str(), row.value), ("2026", 5.0));
        assert!(bars(&json!({ "columns": [], "rows": [] })).is_empty());
        let long = json!({ "columns": [{ "name": "a" }], "rows": [{ "a": "x".repeat(500) }] });
        assert!(rows_thing("x".into(), &"t".repeat(900), &"d".repeat(900), &long).is_ok());
    }

    #[test]
    fn what_is_of_a_database_is_named_so_that_it_is_found_again() {
        let table = Rows::Table {
            db: "my/db".into(),
            schema: String::new(),
            name: "a b/ç%".into(),
        };
        assert_eq!(Rows::read(&table.id()), Some(table));
        let query = Rows::Query {
            db: "main".into(),
            id: "q-1".into(),
        };
        assert_eq!(query.id(), "main/query/q-1");
        assert_eq!(Rows::read("main/query/q-1"), Some(query));
        assert_eq!(Rows::read("main"), None);
    }

    #[test]
    fn a_folder_opens_and_a_file_says_its_size() {
        let answer = json!({ "common_prefixes": ["docs/old/"], "objects": [
            { "key": "docs/", "size": 0 }, { "key": "docs/prices.pdf", "size": 245_760 }] });
        let items = object_items("files", "docs/", &answer);
        assert_eq!(items.len(), 2);
        assert_eq!(
            (items[0].id.as_str(), items[0].opens),
            ("files/docs/old/", true)
        );
        assert_eq!(items[0].title, "old");
        assert_eq!(items[1].id, "files/docs/prices.pdf");
        assert_eq!(
            (items[1].title.as_str(), items[1].text.as_str()),
            ("prices.pdf", "240 KB")
        );
    }
}
