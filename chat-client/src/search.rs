//! Finding what was said and sent, in what this machine has.
//!
//! What was typed is read by [`crate::query`]; here its filters get their people, conversations and days, and all of it
//! becomes one question to the store. Newest first, a page at a time.

use std::collections::BTreeMap;

use iii_chat_protocol::Res;
use iii_chat_protocol::conversation::{Kind, direct_id};
use rusqlite::types::Value;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::personal::{REMIND, Reminder, SAVED, Saved};
use crate::query::{self, Is, Query, bare};
use crate::store::{MESSAGE, Message, Store, message, to_json};
use crate::view::{self, FileView, MessageView, PersonRef};
use crate::when::Clock;

/// More than this is not counted: "99+".
pub const COUNTED: u32 = 100;

/// Which messages somebody looks for.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub query: Query,
    /// Of any of these people. Empty: of everybody.
    pub people: Vec<String>,
    pub conversations: Vec<String>,
    /// Not before this moment.
    pub from: Option<i64>,
    /// Before this one.
    pub to: Option<i64>,
    pub link: bool,
    pub file: bool,
    pub pin: bool,
    /// A link or a file, whichever.
    pub either: bool,
    /// Only these, by id.
    pub among: Option<Vec<String>>,
}

/// Where a page ends: the time of its last message, and its number here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub at: i64,
    pub n: i64,
}

impl Place {
    pub fn read(text: &str) -> Option<Self> {
        let (at, n) = text.split_once('-')?;
        Some(Self {
            at: at.parse().ok()?,
            n: n.parse().ok()?,
        })
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{}", self.at, self.n)
    }
}

/// A condition, with the values that stand for its marks in order.
struct Sql {
    text: String,
    values: Vec<Value>,
}

impl Sql {
    fn and(&mut self, condition: &str, values: impl IntoIterator<Item = Value>) {
        self.text.push_str(" AND ");
        self.text.push_str(condition);
        self.values.extend(values);
    }
}

impl Wanted {
    /// What a message `m` in a conversation `c` has to be.
    fn conditions(&self, before: Option<Place>) -> Res<Sql> {
        let mut sql = Sql {
            text: "NOT m.deleted AND m.change IS NULL AND NOT c.gone".to_owned(),
            values: Vec::new(),
        };
        let (with, without) = self.query.matches();
        let words = "(SELECT rowid FROM words WHERE words MATCH ?)";
        if let Some(with) = with {
            sql.and(&format!("m.n IN {words}"), [with.into()]);
        }
        if let Some(without) = without {
            sql.and(&format!("m.n NOT IN {words}"), [without.into()]);
        }
        let any = "IN (SELECT value FROM json_each(?))";
        if !self.people.is_empty() {
            sql.and(&format!("m.person {any}"), [to_json(&self.people)?.into()]);
        }
        if !self.conversations.is_empty() {
            let of = to_json(&self.conversations)?;
            sql.and(&format!("m.conversation {any}"), [of.into()]);
        }
        if let Some(among) = &self.among {
            sql.and(&format!("m.id {any}"), [to_json(among)?.into()]);
        }
        if let Some(from) = self.from {
            sql.and("m.at >= ?", [from.into()]);
        }
        if let Some(to) = self.to {
            sql.and("m.at < ?", [to.into()]);
        }
        if self.file {
            sql.and("m.files <> '[]'", []);
        }
        if self.link {
            sql.and(LINKS, []);
        }
        if self.file || self.link || self.either {
            // The words of the index over them.
            sql.and("(m.files <> '[]' OR instr(m.text, 'http'))", []);
        }
        if self.pin {
            let pinned = "EXISTS (SELECT 1 FROM pinned p WHERE p.target = m.id AND NOT p.off)";
            sql.and(pinned, []);
        }
        if let Some(Place { at, n }) = before {
            let values = [at.into(), at.into(), n.into()];
            sql.and("m.at <= ? AND (m.at < ? OR m.n < ?)", values);
        }
        Ok(sql)
    }
}

/// Close enough: which of them are links is seen when they are read ([`links`]).
const LINKS: &str = "(instr(m.text, 'https://') OR instr(m.text, 'http://'))";

impl Store {
    /// The newest messages with every word.
    pub fn search(
        &self,
        query: &str,
        conversation: Option<&str>,
        person: Option<&str>,
        limit: u32,
    ) -> Res<Vec<Message>> {
        let wanted = Wanted {
            query: query::parse(query),
            conversations: conversation.map(str::to_owned).into_iter().collect(),
            people: person.map(str::to_owned).into_iter().collect(),
            ..Wanted::default()
        };
        if wanted.query.terms.is_empty() {
            return Ok(Vec::new());
        }
        let found = self.find(&wanted, None, limit)?;
        Ok(found.into_iter().map(|(_, m)| m).collect())
    }

    /// The newest messages somebody looks for, from `before` on back.
    pub fn find(
        &self,
        wanted: &Wanted,
        before: Option<Place>,
        limit: u32,
    ) -> Res<Vec<(Place, Message)>> {
        let mut sql = wanted.conditions(before)?;
        sql.values.push(limit.into());
        let columns: Vec<String> = MESSAGE.split(", ").map(|c| format!("m.{c}")).collect();
        let text = format!(
            "SELECT {}, m.n FROM messages m JOIN conversations c ON c.id = m.conversation
             WHERE {} ORDER BY m.at DESC, m.n DESC LIMIT ?",
            columns.join(", "),
            sql.text
        );
        self.rows(&text, rusqlite::params_from_iter(sql.values), |r| {
            let message = message(r)?;
            let place = Place {
                at: message.at,
                n: r.get(columns.len())?,
            };
            Ok((place, message))
        })
    }

    /// How many there are, up to [`COUNTED`].
    pub fn count(&self, wanted: &Wanted) -> Res<u32> {
        let mut sql = wanted.conditions(None)?;
        sql.values.push(COUNTED.into());
        let text = format!(
            "SELECT count(*) FROM (SELECT 1 FROM messages m JOIN conversations c ON c.id = m.conversation
             WHERE {} LIMIT ?)",
            sql.text
        );
        let count = self.row(&text, rusqlite::params_from_iter(sql.values), |r| r.get(0))?;
        Ok(count.unwrap_or_default())
    }

    /// Whether there are messages from before this machine could read them.
    fn misses_some(&self) -> Res<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM waiting w JOIN conversations c ON c.id = w.conversation WHERE NOT c.gone)";
        Ok(self.row(sql, [], |r| r.get(0))?.unwrap_or_default())
    }
}

/* what was typed, with its people and places */

/// A filter as it was understood.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FilterView {
    /// `from`, `in`, `has`, `before`, `after`, `on` or `is`.
    pub is: String,
    /// As it was typed, such as `from:@bia`.
    pub text: String,
    /// What it is about: "Bia", "#general", "file", "today".
    pub label: String,
    /// As in a sentence: "from Bia", "with a file".
    pub says: String,
    /// Where it stands in the query, in UTF-16; `end` is after its last letter.
    pub start: usize,
    pub end: usize,
    /// Why nothing is found by it: nobody is called so.
    pub problem: Option<String>,
}

/// A person as one says it: the first name, when nobody else on the team has it.
pub fn short_name(core: &Core, name: &str) -> String {
    let whole = core.display_name(name);
    let first = |name: &str| name.split_whitespace().next().map(bare);
    let own = first(&whole);
    let same = |m: &&iii_chat_protocol::api::Member| first(&core.display_name(&m.name)) == own;
    let alone = core.team.iter().filter(same).count() <= 1;
    match whole.split_whitespace().next() {
        Some(first) if alone => first.to_owned(),
        _ => whole,
    }
}

/// A person by how somebody writes them, without minding accents or a name's length when it is of one alone.
fn who(core: &Core, name: &str) -> Option<String> {
    let wanted = bare(name.trim_start_matches('@'));
    if wanted == "me" && !core.team.iter().any(|m| m.name == "me") {
        return Some(core.me.clone());
    }
    let one = |fits: &dyn Fn(&str, &str) -> bool| {
        let mut found = core
            .team
            .iter()
            .filter(|m| fits(&bare(&m.name), &bare(&core.display_name(&m.name))));
        let first = found.next()?;
        found.next().is_none().then(|| first.name.clone())
    };
    let first = |name: &str| name.split_whitespace().next().map(str::to_owned);
    one(&|name, _| name == wanted)
        .or_else(|| one(&|_, shown| shown == wanted))
        .or_else(|| one(&|_, shown| first(shown).as_deref() == Some(wanted.as_str())))
}

/// A conversation this person can read, by its id, `#channel` or `@person`: its id, and how it is called. A name alone
/// is a channel's, and a person's when no channel has it.
fn whereabouts(core: &Core, name: &str) -> Res<Option<(String, String)>> {
    let with = || {
        let person = who(core, name)?;
        let both = [core.me.as_str(), person.as_str()];
        Some(direct_id(both.into_iter().take(if both[0] == both[1] {
            1
        } else {
            2
        })))
    };
    let id = name.starts_with('@').then(with).flatten();
    let wanted = id.unwrap_or_else(|| name.to_owned());
    let named = bare(name.trim_start_matches('#'));
    let mut talks = core.store.talks()?;
    talks.retain(|t| !t.gone);
    let mut talks: Vec<_> = talks.into_iter().filter_map(|t| t.conversation).collect();
    let by_id = talks.iter().position(|c| c.id == wanted);
    let found = by_id.or_else(|| {
        let open = |c: &iii_chat_protocol::conversation::Conversation| {
            c.kind != Kind::Direct && bare(&c.name) == named
        };
        // One in use before one that was archived under the same name.
        talks.sort_by_key(|c| c.archived);
        talks.iter().position(open)
    });
    let found = found.or_else(|| {
        let direct = with().filter(|_| !name.starts_with('#'))?;
        talks.iter().position(|c| c.id == direct)
    });
    Ok(found.map(|at| {
        let c = &talks[at];
        let title = view::title(core, c);
        let title = if c.kind == Kind::Direct {
            title
        } else {
            format!("#{title}")
        };
        (c.id.clone(), title)
    }))
}

fn has(value: &str) -> Option<&'static str> {
    match value.to_lowercase().as_str() {
        "link" | "links" => Some("link"),
        "file" | "files" => Some("file"),
        "pin" | "pins" => Some("pin"),
        _ => None,
    }
}

/// The names of more than one word on the team, as somebody may type them.
pub fn full_names(core: &Core) -> Vec<Vec<String>> {
    let shown = core.team.iter().map(|m| bare(&core.display_name(&m.name)));
    let names = shown.map(|name| name.split_whitespace().map(str::to_owned).collect());
    names
        .filter(|words: &Vec<String>| words.len() > 1)
        .collect()
}

/// Reads what was typed and gives its filters their meaning. Nothing is found when one of them has none.
pub fn understand(
    core: &Core,
    typed: &str,
    clock: &Clock,
) -> Res<(Option<Wanted>, Vec<FilterView>)> {
    let query = query::parse_among(typed, &full_names(core));
    let mut wanted = Wanted::default();
    let mut views = Vec::new();
    for filter in &query.filters {
        let value = filter.value.as_str();
        // What it is about, how a sentence says it, or what is wrong with it.
        let (label, says, problem) = match filter.is {
            Is::From => match who(core, value) {
                Some(name) => {
                    let short = short_name(core, &name);
                    wanted.people.push(name);
                    (short.clone(), format!("from {short}"), None)
                }
                None => {
                    let problem = format!("Nobody on the team is called “{value}”.");
                    (value.to_owned(), format!("from {value}"), Some(problem))
                }
            },
            Is::In => match whereabouts(core, value)? {
                Some((id, title)) => {
                    wanted.conversations.push(id);
                    (title.clone(), format!("in {title}"), None)
                }
                None => {
                    let problem = format!("There is no conversation called “{value}”.");
                    (value.to_owned(), format!("in {value}"), Some(problem))
                }
            },
            Is::Has => match has(value) {
                Some(kind) => {
                    let says = match kind {
                        "link" => "with a link",
                        "file" => "with a file",
                        _ => "that is pinned",
                    };
                    wanted.link |= kind == "link";
                    wanted.file |= kind == "file";
                    wanted.pin |= kind == "pin";
                    (kind.to_owned(), says.to_owned(), None)
                }
                None => {
                    let problem = "“has:” takes link, file or pin.".to_owned();
                    (value.to_owned(), format!("with {value}"), Some(problem))
                }
            },
            Is::Is if matches!(value.to_lowercase().as_str(), "saved" | "later") => {
                let saved: BTreeMap<String, Saved> = core.store.personals_as(SAVED)?;
                let saved = saved.into_iter().filter(|(_, saved)| !saved.done);
                // A message to be reminded of stands among them in Later, too, under the message's id.
                let to_come: BTreeMap<String, Reminder> = core.store.personals_as(REMIND)?;
                let to_come = to_come.into_iter().filter(|(_, r)| !r.done);
                let among = saved.map(|(id, _)| id).chain(to_come.map(|(id, _)| id));
                wanted.among = Some(among.collect());
                ("saved".to_owned(), "that you saved".to_owned(), None)
            }
            Is::Is => {
                let problem = "“is:” takes saved.".to_owned();
                (value.to_owned(), format!("that is {value}"), Some(problem))
            }
            when => match query::day(value, clock.today()) {
                Some(day) => {
                    let start = |day: chrono::NaiveDate| clock.at(day.and_time(Default::default()));
                    let next = day.succ_opt().unwrap_or(day);
                    if when != Is::Before {
                        let from = start(if when == Is::After { next } else { day });
                        wanted.from = Some(wanted.from.map_or(from, |at| at.max(from)));
                    }
                    if when != Is::After {
                        let to = start(if when == Is::Before { day } else { next });
                        wanted.to = Some(wanted.to.map_or(to, |at| at.min(to)));
                    }
                    let words = clock.date(day);
                    let says = match (when, words.as_str()) {
                        (Is::On, "today" | "yesterday") => words.clone(),
                        _ => format!("{} {words}", when.name()),
                    };
                    (words, says, None)
                }
                None => {
                    let name = when.name();
                    let problem =
                        format!("“{name}:” takes a day such as 2026-12-01, today or yesterday.");
                    (value.to_owned(), format!("{name} {value}"), Some(problem))
                }
            },
        };
        views.push(FilterView {
            is: filter.is.name().to_owned(),
            text: filter.text.clone(),
            label,
            says,
            start: filter.start,
            end: filter.end,
            problem,
        });
    }
    wanted.query = query;
    let clear = views.iter().all(|view| view.problem.is_none());
    Ok((clear.then_some(wanted), views))
}

/* what the pages and an agent get */

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Hit {
    pub message: MessageView,
    /// The conversation it is in.
    pub title: String,
    pub kind: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Hits {
    /// Newest first, from this machine's copy.
    pub hits: Vec<Hit>,
    /// Pass it as `before` for the ones after these. Null: there are no more.
    pub next: Option<String>,
    /// How many there are in all, counted up to 100. Null with `before`.
    pub total: Option<u32>,
    /// The filters that were understood in `query`.
    pub filters: Vec<FilterView>,
    /// There are messages from before this machine joined, which are not looked through.
    pub incomplete: bool,
}

/// How a conversation is called, for who shows many messages of a few.
#[derive(Default)]
pub struct Titles(BTreeMap<String, Option<Titled>>);

#[derive(Debug, Clone)]
pub struct Titled {
    pub title: String,
    pub kind: String,
    pub muted: bool,
    pub member: bool,
    pub seen: u64,
}

impl Titles {
    /// None when this person can not read it.
    pub fn of(&mut self, core: &Core, id: &str) -> Res<Option<Titled>> {
        if let Some(known) = self.0.get(id) {
            return Ok(known.clone());
        }
        let talk = core.store.talk(id)?.filter(|t| !t.gone);
        let titled = talk.and_then(|talk| {
            let c = talk.conversation?;
            Some(Titled {
                title: view::title(core, &c),
                kind: view::kind(&c).to_owned(),
                muted: talk.muted,
                member: c.members.contains(&core.me),
                seen: talk.seen,
            })
        });
        self.0.insert(id.to_owned(), titled.clone());
        Ok(titled)
    }
}

/// Cuts what was read down to `limit`; it was one more when there are others after it.
pub fn page<T>(found: &mut Vec<(Place, T)>, limit: usize) -> Option<String> {
    let more = found.len() > limit;
    found.truncate(limit);
    let last = found.last().filter(|_| more);
    last.map(|(place, _)| place.to_string())
}

pub fn messages(
    core: &Core,
    (wanted, filters): (Option<Wanted>, Vec<FilterView>),
    before: Option<Place>,
    limit: u32,
) -> Res<Hits> {
    let mut answer = Hits {
        filters,
        incomplete: core.store.misses_some()?,
        ..Hits::default()
    };
    // Without words and filters nothing was asked for.
    let Some(wanted) =
        wanted.filter(|wanted| !answer.filters.is_empty() || !wanted.query.terms.is_empty())
    else {
        answer.total = before.is_none().then_some(0);
        return Ok(answer);
    };
    let mut found = core.store.find(&wanted, before, limit + 1)?;
    answer.next = page(&mut found, limit as usize);
    if before.is_none() {
        answer.total = Some(match answer.next {
            Some(_) => core.store.count(&wanted)?,
            None => found.len() as u32,
        });
    }
    answer.hits = hits(core, found.into_iter().map(|(_, message)| message))?;
    Ok(answer)
}

/// Messages of many conversations, each with where it is.
pub fn hits(core: &Core, found: impl IntoIterator<Item = Message>) -> Res<Vec<Hit>> {
    let mut titles = Titles::default();
    let mut hits = Vec::new();
    for message in found {
        let Some(titled) = titles.of(core, &message.conversation)? else {
            continue;
        };
        if let Some(message) = view::one(core, &message.conversation, &message.id)? {
            hits.push(Hit {
                message,
                title: titled.title,
                kind: titled.kind,
            });
        }
    }
    Ok(hits)
}

/* files */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Images,
    Documents,
    Links,
}

/// A file or a link that somebody sent.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SentView {
    pub kind: FileKind,
    /// The name of the file; of a link the title of its page, or its address.
    pub name: String,
    /// The message it came with, and where that is.
    pub message: String,
    pub conversation: String,
    pub thread: Option<String>,
    /// The conversation, as it is named, and its kind.
    pub title: String,
    pub conversation_kind: String,
    pub person: PersonRef,
    pub at: i64,
    /// Null for a link.
    pub file: Option<FileView>,
    pub url: Option<String>,
    /// Whose page a link leads to, such as `docs.example.com`.
    pub host: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Sent {
    /// Newest first.
    pub files: Vec<SentView>,
    /// Pass it as `before` for the ones after these. Null: there are no more.
    pub next: Option<String>,
    /// How many there are in all, counted up to 100. Null with `before`.
    pub total: Option<u32>,
}

const PICTURES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
];

/// The addresses of the web in a text, each once, without the marks that end the sentence.
pub fn links(text: &str) -> Vec<&str> {
    let mut found: Vec<&str> = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find("http").map(|i| at + i) {
        let rest = &text[start..];
        let begins = !text[..start].ends_with(char::is_alphanumeric);
        let Some(head) = ["https://", "http://"]
            .into_iter()
            .find(|head| begins && rest.starts_with(head))
        else {
            at = start + 4;
            continue;
        };
        let ends = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`');
        let mut url = &rest[..rest.find(ends).unwrap_or(rest.len())];
        at = start + url.len();
        // `(address)` and `[words](address)` end at the mark that closes them.
        loop {
            let cut = url.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*', '_', '~']);
            let open = cut.matches('(').count() < cut.matches(')').count();
            let cut = if open {
                cut.strip_suffix(')').unwrap_or(cut)
            } else {
                cut
            };
            if cut == url {
                break;
            }
            url = cut;
        }
        if url.len() > head.len() && !found.contains(&url) {
            found.push(url);
        }
    }
    found
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit('@').next().unwrap_or(host);
    host.strip_prefix("www.").unwrap_or(host)
}

/// What came with a message, of the kind that is wanted and with the words in its name.
fn sent(
    core: &Core,
    m: &Message,
    titled: &Titled,
    kind: Option<FileKind>,
    query: &Query,
) -> Vec<SentView> {
    let blank = |kind: FileKind, name: String| SentView {
        kind,
        name,
        message: m.id.clone(),
        conversation: m.conversation.clone(),
        thread: m.thread.clone(),
        title: titled.title.clone(),
        conversation_kind: titled.kind.clone(),
        person: view::person_ref(core, &m.person),
        at: m.at,
        file: None,
        url: None,
        host: None,
    };
    let mut found = Vec::new();
    for file in &m.files {
        let file = FileView::from(file);
        let picture = PICTURES.contains(&file.mime.to_lowercase().as_str());
        let is = if picture {
            FileKind::Images
        } else {
            FileKind::Documents
        };
        if kind.is_none_or(|kind| kind == is) && query.names(&file.name) {
            found.push(SentView {
                file: Some(file.clone()),
                ..blank(is, file.name)
            });
        }
    }
    if kind.is_none_or(|kind| kind == FileKind::Links) {
        for url in links(&m.text) {
            let preview = m.previews.iter().find(|p| p.url == url);
            let title = preview.map(|p| p.title.trim()).filter(|t| !t.is_empty());
            let address = url.split_once("://").map_or(url, |(_, rest)| rest);
            let name = title.unwrap_or(address.trim_end_matches('/'));
            if query.names(&format!("{name} {address}")) {
                found.push(SentView {
                    url: Some(url.to_owned()),
                    host: Some(host(url).to_owned()),
                    ..blank(FileKind::Links, name.to_owned())
                });
            }
        }
    }
    found
}

/// The files and links that were sent. The words are of their names, the filters of the messages they came with.
pub fn files(
    core: &Core,
    wanted: Option<Wanted>,
    kind: Option<FileKind>,
    before: Option<Place>,
    limit: u32,
) -> Res<Sent> {
    let mut answer = Sent {
        total: before.is_none().then_some(0),
        ..Sent::default()
    };
    let Some(mut wanted) = wanted else {
        return Ok(answer);
    };
    let query = std::mem::take(&mut wanted.query);
    let (mut place, mut titles, mut total) = (before, Titles::default(), 0);
    loop {
        let chunk = core.store.with_files(&wanted, kind, place)?;
        let Some((last, _)) = chunk.last() else {
            break;
        };
        place = Some(*last);
        for (here, message) in chunk {
            let Some(titled) = titles.of(core, &message.conversation)? else {
                continue;
            };
            let found = sent(core, &message, &titled, kind, &query);
            if found.is_empty() {
                continue;
            }
            total += found.len() as u32;
            // A page ends with a message, so that none of what came with it is lost between two.
            if answer.next.is_some() {
                continue;
            }
            if answer.files.len() as u32 >= limit {
                // The last one before this: what comes next begins here.
                answer.next = Some(
                    Place {
                        at: here.at,
                        n: here.n + 1,
                    }
                    .to_string(),
                );
                continue;
            }
            answer.files.extend(found);
        }
        let counted = answer.total.is_none() || total >= COUNTED;
        if answer.next.is_some() && counted {
            break;
        }
    }
    answer.total = answer.total.map(|_| total.min(COUNTED));
    Ok(answer)
}

impl Store {
    /// Messages that came with a file or a link, a few hundred at a time.
    fn with_files(
        &self,
        wanted: &Wanted,
        kind: Option<FileKind>,
        before: Option<Place>,
    ) -> Res<Vec<(Place, Message)>> {
        const AT_ONCE: u32 = 300;
        let mut wanted = wanted.clone();
        match kind {
            Some(FileKind::Links) => wanted.link = true,
            Some(_) => wanted.file = true,
            None => wanted.either = true,
        }
        self.find(&wanted, before, AT_ONCE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_without_what_ends_the_sentence() {
        for (text, wanted) in [
            ("see https://example.com/a.", vec!["https://example.com/a"]),
            (
                "(https://example.com/a_(b))",
                vec!["https://example.com/a_(b)"],
            ),
            (
                "[the plan](https://example.com/plan), then http://example.com",
                vec!["https://example.com/plan", "http://example.com"],
            ),
            (
                "https://example.com https://example.com",
                vec!["https://example.com"],
            ),
            ("xhttps://example.com https:// http ", vec![]),
            ("javascript:alert(1) ftp://example.com", vec![]),
            (
                "é https://exámple.com/ü?a=1#b!",
                vec!["https://exámple.com/ü?a=1#b"],
            ),
        ] {
            assert_eq!(links(text), wanted, "{text}");
        }
        assert_eq!(host("https://www.example.com:80/a?b"), "example.com:80");
        // Who is before the @ is not whose page it is.
        assert_eq!(host("https://example.com@evil.example/"), "evil.example");
    }

    #[test]
    fn a_place_is_read_as_it_was_written() {
        let place = Place { at: 1_700, n: 42 };
        assert_eq!(Place::read(&place.to_string()), Some(place));
        for wrong in ["", "12", "a-b", "1-"] {
            assert_eq!(Place::read(wrong), None);
        }
    }
}
