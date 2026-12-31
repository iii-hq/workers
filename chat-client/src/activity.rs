//! What happened around a person in the last thirty days: who named them, answered in their threads, reacted to what
//! they wrote or wrote one of their words.
//!
//! It is read from the messages when somebody looks, and never from all of them: from now back in time, and for the
//! count only from where the person looked last.

use std::collections::BTreeMap;

use iii_chat_protocol::Res;
use rusqlite::params;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::personal::{ACTIVITY_SEEN, PREFS, Prefs};
use crate::search::{COUNTED, Place, Titled, Titles};
use crate::session::{READY, Session};
use crate::store::{MESSAGE, Message, Store, message};
use crate::view::{self, MessageView, PersonRef};
use crate::{keywords, query};

const DAYS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Since when it counts on a machine that was there before there was an Activity.
const FROM: &str = "activity_from";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Happening {
    /// Somebody named this person.
    Mention,
    /// Somebody named everyone in the conversation.
    Everyone,
    /// An answer in a thread they began or answered in.
    Answer,
    /// Somebody wrote one of their words.
    Keyword,
    /// Somebody reacted to what they wrote.
    Reaction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Which {
    All,
    /// Whatever calls them by a name or a word.
    Mentions,
    Reactions,
}

impl Which {
    fn takes(self, kind: Happening) -> bool {
        match self {
            Self::All => true,
            Self::Reactions => kind == Happening::Reaction,
            Self::Mentions => !matches!(kind, Happening::Reaction | Happening::Answer),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ActivityView {
    pub kind: Happening,
    /// What was written; of a reaction, the message it is on.
    pub message: MessageView,
    /// The conversation, as it is named, and its kind.
    pub title: String,
    pub conversation_kind: String,
    pub at: i64,
    /// It came since the person looked last, and they did not read it elsewhere.
    pub new: bool,
    /// Who wrote it, or who reacted, the last one first.
    pub people: Vec<PersonRef>,
    /// Their reactions, the last one first, each once.
    pub emoji: Vec<String>,
    /// The word of this person that is in it.
    pub word: Option<String>,
    /// This person began the thread.
    pub own_thread: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Activity {
    /// Newest first.
    pub items: Vec<ActivityView>,
    /// Pass it as `before` for the ones after these. Null: that is all of the last 30 days.
    pub next: Option<i64>,
    /// How many are new, counted up to 100.
    pub new: u32,
}

/// Something that happened, before it is shown.
struct Found {
    kind: Happening,
    at: i64,
    message: Message,
    titled: Titled,
    new: bool,
    people: Vec<String>,
    emoji: Vec<String>,
    word: Option<String>,
    own_thread: bool,
}

/// A message that may be about the person, and why.
struct Row {
    place: Place,
    message: Message,
    named: bool,
    everyone: bool,
    /// They began its thread, or answered in it before.
    began: bool,
    answered: bool,
}

impl Store {
    /// Messages of others within a time that name `me`, answer them or have one of the `words` of the index.
    fn around(
        &self,
        me: &str,
        (from, to): (i64, Place),
        words: Option<&str>,
        limit: usize,
    ) -> Res<Vec<Row>> {
        let columns: Vec<String> = MESSAGE.split(", ").map(|c| format!("m.{c}")).collect();
        let wrote = match words {
            None => "0",
            // A word without a letter is in no index: then each text is looked at.
            Some("") => "1",
            Some(_) => "m.n IN (SELECT rowid FROM words WHERE words MATCH ?6)",
        };
        let names = |who: &str| {
            format!(
                "m.mentions <> '[]' AND EXISTS (SELECT 1 FROM json_each(m.mentions) WHERE value = {who})"
            )
        };
        let sql = format!(
            "SELECT {}, m.n, {} AS named, {} AS everyone,
               m.thread IS NOT NULL AND EXISTS (SELECT 1 FROM messages t
                 WHERE t.id = m.thread AND t.conversation = m.conversation AND t.person = ?1) AS began,
               m.thread IS NOT NULL AND EXISTS (SELECT 1 FROM messages r
                 WHERE r.thread = m.thread AND r.conversation = m.conversation AND r.person = ?1 AND r.seq < m.seq) AS answered
             FROM messages m JOIN conversations c ON c.id = m.conversation
             WHERE m.at > ?2 AND m.at <= ?3 AND (m.at < ?3 OR m.n < ?4) AND m.person <> ?1 AND m.change IS NULL
               AND NOT m.deleted AND NOT c.gone AND (named OR everyone OR began OR answered OR {wrote})
             ORDER BY m.at DESC, m.n DESC LIMIT ?5",
            columns.join(", "),
            names("?1"),
            names("'*'"),
        );
        let row = |r: &rusqlite::Row<'_>| {
            let message = message(r)?;
            let next = columns.len();
            Ok(Row {
                place: Place {
                    at: message.at,
                    n: r.get(next)?,
                },
                message,
                named: r.get(next + 1)?,
                everyone: r.get(next + 2)?,
                began: r.get(next + 3)?,
                answered: r.get(next + 4)?,
            })
        };
        match words.filter(|words| !words.is_empty()) {
            Some(words) => self.rows(&sql, params![me, from, to.at, to.n, limit, words], row),
            None => self.rows(&sql, params![me, from, to.at, to.n, limit], row),
        }
    }

    /// Reactions of others to what `me` wrote since `from`, the last one first: on which message, whose, which and when.
    fn reactions_to(&self, me: &str, from: i64) -> Res<Vec<(String, String, String, i64)>> {
        self.rows(
            "SELECT r.target, r.person, r.emoji, t.at FROM reaction_times t
             JOIN reactions r ON r.target = t.target AND r.emoji = t.emoji AND r.person = t.person
             JOIN messages m ON m.id = r.target JOIN conversations c ON c.id = m.conversation
             WHERE t.at > ?2 AND r.person <> ?1 AND m.person = ?1 AND NOT m.deleted AND NOT c.gone
             ORDER BY t.at DESC, r.seq DESC",
            params![me, from],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
    }
}

/// The words of this person as the index has them. `""` when one of them has no letter to look for.
fn index(words: &[String]) -> Option<String> {
    if words.is_empty() {
        return None;
    }
    let one = |word: &String| query::parse(&format!("\"{word}\"")).matches().0;
    let all: Option<Vec<String>> = words.iter().map(one).collect();
    Some(all.map_or(String::new(), |all| all.join(" OR ")))
}

struct Look<'a> {
    core: &'a Core,
    titles: Titles,
    /// What is after this is new.
    seen: i64,
    keywords: Vec<String>,
}

impl<'a> Look<'a> {
    fn new(core: &'a Core) -> Res<Self> {
        let prefs: Option<Prefs> = core.store.personal_as(PREFS)?;
        let mut keywords = prefs.unwrap_or_default().keywords;
        keywords.retain(|word| !word.trim().is_empty());
        Ok(Self {
            core,
            titles: Titles::default(),
            seen: seen(core)?,
            keywords,
        })
    }

    /// The person read it where it stands.
    fn was_read(&self, m: &Message, titled: &Titled) -> Res<bool> {
        Ok(match &m.thread {
            None => m.seq <= titled.seen,
            Some(root) => {
                let replies = self.core.store.replies(root, &self.core.me)?;
                replies.is_some_and(|r| m.seq <= r.seen)
            }
        })
    }

    fn written(&mut self, row: Row) -> Res<Option<Found>> {
        let titled = self.titles.of(self.core, &row.message.conversation)?;
        let Some(titled) = titled.filter(|t| t.member) else {
            return Ok(None);
        };
        let text = row.message.text.as_str();
        let has = |word: &&String| keywords::found(text, std::slice::from_ref(*word));
        let (kind, word) = if row.named {
            (Happening::Mention, None)
        } else if row.began || row.answered {
            (Happening::Answer, None)
        } else if row.everyone {
            (Happening::Everyone, None)
        } else if let Some(word) = self.keywords.iter().find(has) {
            (Happening::Keyword, Some(word.clone()))
        } else {
            // The index has the words in code and in the names of files, too.
            return Ok(None);
        };
        // A muted conversation calls nobody but who is named.
        let quiet = titled.muted && kind != Happening::Mention;
        let new = row.message.at > self.seen && !quiet && !self.was_read(&row.message, &titled)?;
        Ok(Some(Found {
            kind,
            at: row.message.at,
            people: vec![row.message.person.clone()],
            message: row.message,
            titled,
            new,
            emoji: Vec::new(),
            word,
            own_thread: row.began,
        }))
    }

    /// What was written before `before` and after `from`, at least `limit` if there is as much, and all of the last
    /// moment.
    fn writings(&mut self, from: i64, before: i64, limit: usize, which: Which) -> Res<Vec<Found>> {
        let mut found: Vec<Found> = Vec::new();
        if which == Which::Reactions {
            return Ok(found);
        }
        let words = index(&self.keywords);
        let mut to = Place { at: before, n: 0 };
        loop {
            let rows =
                self.core
                    .store
                    .around(&self.core.me, (from, to), words.as_deref(), limit + 1)?;
            let Some(last) = rows.last() else {
                break;
            };
            to = last.place;
            for row in rows {
                found.extend(self.written(row)?.filter(|it| which.takes(it.kind)));
            }
            if found.len() > limit && found.last().map(|it| it.at) < Some(found[limit - 1].at) {
                break;
            }
        }
        Ok(found)
    }

    /// The reactions of a time, joined by the message they are on.
    fn reactions(&mut self, from: i64) -> Res<Vec<Found>> {
        let mut found: Vec<Found> = Vec::new();
        let mut places: BTreeMap<String, usize> = BTreeMap::new();
        for (target, person, emoji, at) in self.core.store.reactions_to(&self.core.me, from)? {
            if let Some(place) = places.get(&target) {
                let it = &mut found[*place];
                if !it.people.contains(&person) {
                    it.people.push(person);
                }
                if !it.emoji.contains(&emoji) {
                    it.emoji.push(emoji);
                }
                continue;
            }
            let Some(message) = self.core.store.message(&target)? else {
                continue;
            };
            let Some(titled) = self.titles.of(self.core, &message.conversation)? else {
                continue;
            };
            places.insert(target, found.len());
            found.push(Found {
                kind: Happening::Reaction,
                at,
                new: at > self.seen && !titled.muted,
                message,
                titled,
                people: vec![person],
                emoji: vec![emoji],
                word: None,
                own_thread: false,
            });
        }
        Ok(found)
    }

    fn count(&mut self, now: i64) -> Res<u32> {
        let from = self.seen.max(now - DAYS);
        let new = |all: Vec<Found>| all.into_iter().filter(|it| it.new).count();
        let reactions = new(self.reactions(from)?);
        let writings = self.writings(from, i64::MAX, COUNTED as usize, Which::All)?;
        Ok((reactions + new(writings)).min(COUNTED as usize) as u32)
    }

    fn view(&self, it: Found) -> Res<Option<ActivityView>> {
        let core = self.core;
        let shown = view::one(core, &it.message.conversation, &it.message.id)?;
        Ok(shown.map(|message| ActivityView {
            kind: it.kind,
            message,
            title: it.titled.title,
            conversation_kind: it.titled.kind,
            at: it.at,
            new: it.new,
            people: it
                .people
                .iter()
                .map(|p| view::person_ref(core, p))
                .collect(),
            emoji: it.emoji,
            word: it.word,
            own_thread: it.own_thread,
        }))
    }
}

/// Up to when the person saw it, on any machine. Before they ever looked: since this one was in, or had an Activity.
fn seen(core: &Core) -> Res<i64> {
    if let Some(at) = core.store.personal_as(ACTIVITY_SEEN)? {
        return Ok(at);
    }
    let from = core.store.get(FROM)?.or(core.store.get(READY)?);
    Ok(from.and_then(|at| at.parse().ok()).unwrap_or(i64::MAX))
}

/// How many are new, up to 100.
pub fn count(core: &Core, now: i64) -> Res<u32> {
    Look::new(core)?.count(now)
}

/// `before`: the `next` of the page before.
pub fn list(
    core: &Core,
    now: i64,
    which: Which,
    before: Option<i64>,
    limit: usize,
) -> Res<Activity> {
    let mut look = Look::new(core)?;
    let to = before.unwrap_or(i64::MAX);
    let mut found = look.writings(now - DAYS, to, limit, which)?;
    if which != Which::Mentions {
        let mut reactions = look.reactions(now - DAYS)?;
        reactions.retain(|it| it.at < to);
        found.append(&mut reactions);
    }
    found.sort_by_key(|it| std::cmp::Reverse(it.at));
    let mut end = limit.min(found.len());
    // What happened in one moment is not cut in two.
    while end > 0 && end < found.len() && found[end].at == found[end - 1].at {
        end += 1;
    }
    let next = (end < found.len()).then(|| found[end - 1].at);
    found.truncate(end);
    let mut items = Vec::new();
    for it in found {
        items.extend(look.view(it)?);
    }
    Ok(Activity {
        items,
        next,
        new: look.count(now)?,
    })
}

impl Session {
    /// The person saw what happened up to `at`. It does not go back.
    pub fn saw_activity(&self, at: i64) -> Res<()> {
        let before: Option<i64> = self.core().store.personal_as(ACTIVITY_SEEN)?;
        if before.is_some_and(|before| before >= at) {
            return Ok(());
        }
        self.personal().put(ACTIVITY_SEEN, &at)
    }
}
