//! The names of the work, sealed for each of the person's browsers (§5.1):
//! what each shared activity is called, who wrote a message that waits, the
//! step that failed, the kind of risk of a message, what an approval asks
//! for (the line the gate writes, with the command, path or address it is about,
//! and whether the call has more to it) and what the call would delete; that work
//! was left undone when its source says so; and, of the repositories of each project
//! (§6.1.5), the branch, what is not live yet and which work made a commit. iii cloud
//! stores and hands over ciphertext; it sees how big a set is and when it changed.
//!
//! What was said in a conversation goes only with the chat on: the last sentence of an
//! agent that ended, why one asks, a question with its options, and the agent's words
//! on what its fix changed.
//!
//! Never in a set: the title of an item, the arguments of a call, or the text of
//! a message. Those stay in the chat's `item`. New work is an
//! exception: until it has a title, it is called by the start of what was asked.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iii_activity::now_ms;
use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{SharedProject, chat, cloud, decided, fixes, seal};
use crate::attention::asked::{self, Asked};
use crate::channels::told::Told;
use crate::ctx::Ctx;
use crate::started;
use crate::store::UNFINISHED;

const HOUR_MS: i64 = 3_600_000;
/// How far back a change still brings a name: today and yesterday in any time zone.
const WINDOW_MS: i64 = 48 * HOUR_MS;
/// The most characters of a name.
const NAME_MAX: usize = 120;
/// The most a part weighs before it is sealed, and the most parts of a set.
const PART_BYTES: usize = 60 * 1024;
const PARTS_MAX: usize = 16;
/// What a part spends around its names and items (ids, numbers, field names).
const PART_FRAME: usize = 512;
/// A set of more than one part is made again at most this often.
const BIG_SET_EVERY_MS: i64 = 30_000;
/// What the whole answer of `federation::view` may weigh: iii cloud takes 8 MiB, and the
/// worker wraps the answer.
const ANSWER_BYTES: usize = (8 << 20) - (64 << 10);
/// How long after the worker last said iii cloud keeps a set of names it is known to take them.
const TAKEN_MS: i64 = 10 * 60_000;
/// The kinds of risk a message's brief may say (§5.6).
pub const RISKS: [&str; 3] = ["prompt_injection", "asks_for_secrets", "destructive"];

// --- what the iii-cloud worker sees -------------------------------------------------------

/// `control-plane::federation::view`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ViewRequest {
    /// The sets of names iii cloud has: the answer brings the ones that differ.
    /// Without it, the answer brings none.
    #[serde(default)]
    pub names_have: Option<Vec<NamesHave>>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct NamesHave {
    pub key_id: String,
    pub rev: i64,
}

/// The names sealed for one browser: ciphertext only.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct NamesSet {
    pub key_id: String,
    /// When the set last changed, in Unix milliseconds.
    pub rev: i64,
    /// Empty: the person blocked this browser on this machine.
    pub parts: Vec<SealedPart>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SealedPart {
    pub enc: String,
    pub ct: String,
}

// --- the set --------------------------------------------------------------------------------

/// What an open item says besides its kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(super) struct Item {
    #[serde(skip_serializing_if = "Option::is_none")]
    who: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    risk: Option<String>,
    /// What an approval does, and to what, in one line: the only thing the person has to decide on
    /// away from the machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    words: Option<String>,
    /// It does something `words` does not say, or says shortened: the browser offers the chat, which
    /// has all of it. Absent is `false`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    cut: bool,
    /// What the call deletes and, with the chat on, why the agent asks and the question.
    #[serde(flatten)]
    asked: Asked,
}

impl Item {
    pub(super) fn line(words: String) -> Self {
        Self {
            words: Some(words),
            ..Self::default()
        }
    }
}

/// What was said in the conversations, which goes only with the chat from iii cloud on.
#[derive(Clone, Copy)]
pub(super) struct Said<'a> {
    pub ended: &'a started::State,
    pub answers: &'a decided::State,
}

/// What goes in the set besides the work.
pub(super) struct Around<'a> {
    pub places: &'a BTreeMap<String, Vec<cloud::Place>>,
    /// `None` until they were read.
    pub channels: Option<Vec<Told>>,
}

/// How a work that ended did, when there is something to say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
struct End {
    /// The last sentence of its agent, while the chat from iii cloud is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<String>,
    /// Its source says the work was left undone. Absent is `false`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unfinished: bool,
}

/// One part of the set, before it is sealed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    names: BTreeMap<String, String>,
    /// By activity.
    ends: BTreeMap<String, End>,
    items: BTreeMap<String, Item>,
    /// By project of the machine.
    places: BTreeMap<String, Vec<cloud::Place>>,
    /// The activity that made each commit.
    made: BTreeMap<String, String>,
    /// What each activity fixes in iii cloud.
    fixes: BTreeMap<String, Vec<fixes::Entry>>,
    /// By the item that was answered.
    decided: BTreeMap<String, decided::Decision>,
    /// In the first part, once they were read.
    channels: Option<Vec<Told>>,
}

struct Current {
    parts: Vec<Part>,
    rev: i64,
    /// The next change replaces it, however recent it is.
    stale: bool,
}

/// The set as it is now, in memory only: a restart makes it again.
#[derive(Default)]
pub struct State {
    current: Mutex<Option<Current>>,
    /// When the worker last said iii cloud has a set of names.
    kept_at: Mutex<i64>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether two sets say the same, however they are cut into parts.
fn same(one: &[Part], other: &[Part]) -> bool {
    let names = |parts: &[Part]| -> BTreeMap<String, String> {
        parts.iter().flat_map(|p| p.names.clone()).collect()
    };
    let items = |parts: &[Part]| -> BTreeMap<String, Item> {
        parts.iter().flat_map(|p| p.items.clone()).collect()
    };
    let places = |parts: &[Part]| -> BTreeMap<String, Vec<cloud::Place>> {
        parts.iter().flat_map(|p| p.places.clone()).collect()
    };
    let made = |parts: &[Part]| -> BTreeMap<String, String> {
        parts.iter().flat_map(|p| p.made.clone()).collect()
    };
    let fixes = |parts: &[Part]| -> BTreeMap<String, Vec<fixes::Entry>> {
        parts.iter().flat_map(|p| p.fixes.clone()).collect()
    };
    let ends = |parts: &[Part]| -> BTreeMap<String, End> {
        parts.iter().flat_map(|p| p.ends.clone()).collect()
    };
    let decided = |parts: &[Part]| -> BTreeMap<String, decided::Decision> {
        parts.iter().flat_map(|p| p.decided.clone()).collect()
    };
    let channels = |parts: &[Part]| parts.first().and_then(|p| p.channels.clone());
    names(one) == names(other)
        && ends(one) == ends(other)
        && items(one) == items(other)
        && places(one) == places(other)
        && made(one) == made(other)
        && fixes(one) == fixes(other)
        && decided(one) == decided(other)
        && channels(one) == channels(other)
}

impl State {
    /// The next change of the set does not wait, even for a big one made a moment ago: the
    /// person changed what is shared, or is asked to decide.
    pub(crate) fn renew(&self) {
        if let Some(current) = lock(&self.current).as_mut() {
            current.stale = true;
        }
    }

    /// Whether iii cloud keeps names of this machine: one that does also has the pages of
    /// My work (§5.2.1).
    pub fn taken(&self, now: i64) -> bool {
        now - *lock(&self.kept_at) < TAKEN_MS
    }

    /// Keeps `fresh` when it says something else. Gives the set's `rev`, and how long until a
    /// big set that changed too soon may be made again.
    pub(super) fn refresh(&self, fresh: Vec<Part>, now: i64) -> (i64, Option<Duration>) {
        let mut slot = lock(&self.current);
        if let Some(current) = slot.as_mut() {
            if same(&current.parts, &fresh) {
                return (current.rev, None);
            }
            let wait = current.rev + BIG_SET_EVERY_MS - now;
            let big = current.parts.len() > 1 || fresh.len() > 1;
            if big && !current.stale && (1..=BIG_SET_EVERY_MS).contains(&wait) {
                return (current.rev, Some(Duration::from_millis(wait as u64)));
            }
        }
        // Never the same `rev` for two sets, even within a millisecond or with the clock set back.
        let rev = slot.as_ref().map_or(now, |c| now.max(c.rev + 1));
        *slot = Some(Current {
            parts: fresh,
            rev,
            stale: false,
        });
        (rev, None)
    }
}

pub(crate) fn clip(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MAX)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Where else they were asked for is the first thing to go when there is no room.
fn not_asked_in(fixes: &mut [fixes::Entry]) {
    fixes.iter_mut().for_each(|fix| fix.asked_in.clear());
}

/// Puts names and items into parts in the order they are given, until the last part is full.
struct Packer {
    parts: Vec<Part>,
    used: usize,
    /// Something did not fit: what comes after matters less, and is not read.
    full: bool,
    /// A fix says where else it was asked for, whether it fitted or not.
    asked_in: bool,
}

impl Packer {
    fn new() -> Self {
        // There is always a part: an empty set of names is not the set of a blocked browser.
        Self {
            parts: vec![Part::default()],
            used: PART_FRAME,
            full: false,
            asked_in: false,
        }
    }

    /// The part where an entry of this size goes; `None` when the set is full.
    fn part(&mut self, bytes: usize) -> Option<&mut Part> {
        if self.used + bytes > PART_BYTES {
            if PART_FRAME + bytes > PART_BYTES {
                return None;
            }
            if self.parts.len() == PARTS_MAX {
                self.full = true;
                return None;
            }
            self.parts.push(Part::default());
            self.used = PART_FRAME;
        }
        self.used += bytes;
        self.parts.last_mut()
    }

    fn name(&mut self, id: &str, name: &str) {
        let bytes = json!([id, name]).to_string().len();
        if let Some(part) = self.part(bytes) {
            part.names.insert(id.to_owned(), name.to_owned());
        }
    }

    fn end(&mut self, id: &str, end: End) {
        let bytes = json!([id, end]).to_string().len();
        if let Some(part) = self.part(bytes) {
            part.ends.insert(id.to_owned(), end);
        }
    }

    fn item(&mut self, id: &str, item: Item) {
        let bytes = json!([id, item]).to_string().len();
        if let Some(part) = self.part(bytes) {
            part.items.insert(id.to_owned(), item);
        }
    }

    fn places(&mut self, project: &str, places: &[cloud::Place]) {
        let bytes = json!([project, places]).to_string().len();
        if let Some(part) = self.part(bytes) {
            part.places.insert(project.to_owned(), places.to_vec());
        }
    }

    fn fixes(&mut self, activity: &str, mut fixes: Vec<fixes::Entry>) {
        self.asked_in |= fixes.iter().any(|fix| !fix.asked_in.is_empty());
        let mut bytes = json!([activity, fixes]).to_string().len();
        if PART_FRAME + bytes > PART_BYTES {
            not_asked_in(&mut fixes);
            bytes = json!([activity, fixes]).to_string().len();
        }
        if let Some(part) = self.part(bytes) {
            part.fixes.insert(activity.to_owned(), fixes);
        }
    }

    fn decided(&mut self, item: &str, decision: decided::Decision) {
        let bytes = json!([item, decision]).to_string().len();
        if let Some(part) = self.part(bytes) {
            part.decided.insert(item.to_owned(), decision);
        }
    }

    fn channels(&mut self, channels: Vec<Told>) {
        let bytes = json!(channels).to_string().len();
        if let Some(part) = self.part(bytes) {
            part.channels = Some(channels);
        }
    }

    fn made(&mut self, sha: &str, activity: &str) {
        let bytes = json!([sha, activity]).to_string().len();
        if let Some(part) = self.part(bytes) {
            part.made.insert(sha.to_owned(), activity.to_owned());
        }
    }
}

/// The name, parent and root of an activity of a shared project.
struct Named {
    /// Only what came after this is told of the project's past.
    since_seq: i64,
    name: Option<String>,
    around: [Option<String>; 2],
}

fn named(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    id: &str,
) -> rusqlite::Result<Option<Named>> {
    let row = conn
        .prepare_cached(
            "SELECT project_id, name, parent_id, root_id FROM activities WHERE id = ?1",
        )?
        .query_row([id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .optional()?;
    Ok(row.and_then(|(project, name, parent, root)| {
        Some(Named {
            since_seq: projects.get(&project?)?.since_seq,
            name: name.as_deref().and_then(clip),
            around: [parent, root],
        })
    }))
}

/// How an activity ended: `None` while it goes on, and when there is nothing to say of it.
fn end_of(conn: &Connection, said: Option<Said<'_>>, id: &str) -> rusqlite::Result<Option<End>> {
    let (finished_at, unfinished) = conn
        .prepare_cached(&format!(
            "SELECT finished_at, {UNFINISHED} FROM activities WHERE id = ?1"
        ))?
        .query_row([id], |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?,
                r.get::<_, Option<i64>>(1)?.is_some(),
            ))
        })?;
    let end = End {
        line: said.and_then(|said| said.ended.said(id, finished_at)),
        unfinished,
    };
    Ok(Some(end).filter(|end| *end != End::default()))
}

/// The activities whose state changed, or that a command touched, in the last 48 hours, newest
/// first, each with its newest entry. One read back from the end, which stops at the cut.
fn changed(conn: &Connection, now: i64) -> rusqlite::Result<Vec<(String, i64)>> {
    // By the hour, so the set does not change on its own at every look.
    let from = (now - WINDOW_MS).div_euclid(HOUR_MS) * HOUR_MS;
    let mut statement =
        conn.prepare_cached("SELECT activity_id, seq, at, type FROM history ORDER BY seq DESC")?;
    let mut rows = statement.query([])?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        if row.get::<_, Option<i64>>(2)?.is_some_and(|at| at < from) {
            break;
        }
        let kind = row.get_ref(3)?.as_str_or_null()?;
        let Some(id) = row.get_ref(0)?.as_str_or_null()? else {
            continue;
        };
        if matches!(kind, Some("state" | "command")) && !seen.contains(id) {
            seen.insert(id.to_owned());
            found.push((id.to_owned(), row.get(1)?));
        }
    }
    Ok(found)
}

/// What an open item says of its own: who wrote, the step that failed, the kind of risk, what an
/// approval does and, with the `chat` on, what a question asks.
pub(super) fn item_of(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    id: &str,
    kind: &str,
    activity: &str,
    chat: bool,
) -> rusqlite::Result<Option<Item>> {
    let item = match kind {
        crate::messages::ITEM_KIND => conn
            .query_row(
                "SELECT sender_label, brief FROM message_threads WHERE id = ?1",
                [activity],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .map(|(sender, brief)| Item {
                who: clip(&sender),
                risk: brief
                    .and_then(|b| serde_json::from_str::<Value>(&b).ok())
                    .and_then(|b| b["risk"]["kind"].as_str().map(str::to_owned))
                    .filter(|kind| RISKS.contains(&kind.as_str())),
                ..Item::default()
            }),
        "failure" => conn
            .query_row(
                "SELECT id FROM activities WHERE parent_id = ?1 AND observed_state = 'failed'
                 ORDER BY COALESCE(finished_at, updated_at, 0) DESC, id DESC LIMIT 1",
                params![activity],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .map(|child| named(conn, projects, &child))
            .transpose()?
            .flatten()
            .map(|child| Item {
                step: child.name,
                ..Item::default()
            }),
        "approval" | "question" => {
            let said = conn
                .query_row(
                    "SELECT COALESCE(subject, 'null'), COALESCE(title, ''), COALESCE(description, ''),
                            COALESCE(actions, 'null')
                     FROM attention WHERE id = ?1",
                    params![id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?;
            let Some((subject, title, description, actions)) = said else {
                return Ok(None);
            };
            let parse = |text: &str| serde_json::from_str(text).unwrap_or_default();
            let words = (kind == "approval")
                .then(|| crate::attention::words_of(&parse(&subject), &title, &description))
                .flatten();
            let (words, cut) = words.unzip();
            let asked = asked::of(conn, id, kind, &description, &parse(&actions))?;
            Some(Item {
                words,
                cut: cut.unwrap_or_default(),
                asked: if chat { asked } else { asked.unsaid() },
                ..Item::default()
            })
        }
        _ => None,
    };
    Ok(item.filter(|i| *i != Item::default()))
}

/// Reads the set: the channels, the open items, then the work in the view that is active, each with
/// its parent and root, then what is being fixed, the repositories of the projects and who made their
/// commits, then what was decided and the work that asked for it, then the work that finished and what
/// changed in the last 48 hours, as the synced history: nothing from before the project was shared.
/// `said` is `None` with the chat off. What does not fit in the parts stays with its kind and state on
/// the screen.
pub(super) fn read(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    activities: &[Value],
    items: &[Value],
    around: Around<'_>,
    said: Option<Said<'_>>,
    now: i64,
) -> rusqlite::Result<Vec<Part>> {
    let work = (activities, items);
    let set = pack(conn, projects, work, &around, said, now, true)?;
    Ok(match set.full && set.asked_in {
        true => pack(conn, projects, work, &around, said, now, false)?.parts,
        false => set.parts,
    })
}

/// The set, with or without where else each fix was asked for.
fn pack(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    (activities, items): (&[Value], &[Value]),
    around: &Around<'_>,
    said: Option<Said<'_>>,
    now: i64,
    asked_in: bool,
) -> rusqlite::Result<Packer> {
    let mut packer = Packer::new();
    if let Some(channels) = &around.channels {
        packer.channels(channels.clone());
    }
    if projects.is_empty() {
        return Ok(packer);
    }
    // Each with the entry that brings it, when it is only its past that does.
    let mut order: Vec<(String, Option<i64>)> = Vec::new();
    for item in items {
        let (Some(id), Some(kind), Some(activity)) = (
            item["id"].as_str(),
            item["kind"].as_str(),
            item["activity_id"].as_str(),
        ) else {
            continue;
        };
        if let Some(said) = item_of(conn, projects, id, kind, activity, said.is_some())? {
            packer.item(id, said);
        }
        order.push((activity.to_owned(), None));
    }
    let (mut active, mut finished): (Vec<&Value>, Vec<&Value>) =
        activities.iter().partition(|a| !super::view::is_final(a));
    active.sort_by_key(|a| std::cmp::Reverse(a["started_at"].as_i64()));
    finished.sort_by_key(|a| std::cmp::Reverse(a["finished_at"].as_i64()));
    let entries = |work: Vec<&Value>| {
        work.into_iter()
            .filter_map(|a| Some((a["id"].as_str()?.to_owned(), None)))
            .collect::<Vec<_>>()
    };
    order.extend(entries(active));
    let mut seen: HashSet<String> = HashSet::new();
    names_of(conn, projects, said, order, &mut seen, &mut packer)?;
    for (activity, mut fixes) in fixes::shown(conn, projects, said.map(|said| said.ended), now)? {
        if !asked_in {
            not_asked_in(&mut fixes);
        }
        packer.fixes(&activity, fixes);
    }
    for (project, places) in around.places {
        packer.places(project, places);
    }
    for (sha, activity) in cloud::made_by(conn, projects, now)? {
        if packer.full {
            break;
        }
        packer.made(&sha, &activity);
    }
    let mut past = Vec::new();
    for (item, decision) in decided::read(conn, projects, said.map(|said| said.answers))? {
        past.push((decision.activity().to_owned(), None));
        packer.decided(&item, decision);
    }
    past.extend(entries(finished));
    past.extend(
        changed(conn, now)?
            .into_iter()
            .map(|(id, seq)| (id, Some(seq))),
    );
    names_of(conn, projects, said, past, &mut seen, &mut packer)?;
    Ok(packer)
}

/// Puts the names of `order` in the set, each with how it ended, and its parent's and its root's.
fn names_of(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    said: Option<Said<'_>>,
    order: Vec<(String, Option<i64>)>,
    seen: &mut HashSet<String>,
    packer: &mut Packer,
) -> rusqlite::Result<()> {
    for (id, seq) in order {
        if packer.full {
            break;
        }
        if seen.contains(&id) {
            continue;
        }
        let Some(activity) =
            named(conn, projects, &id)?.filter(|a| seq.is_none_or(|seq| seq > a.since_seq))
        else {
            continue;
        };
        let mut told = vec![(id, activity.name)];
        for near in activity.around.into_iter().flatten() {
            if !seen.contains(&near)
                && let Some(around) = named(conn, projects, &near)?
            {
                told.push((near, around.name));
            }
        }
        for (id, name) in told {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(name) = name {
                packer.name(&id, &name);
            }
            if let Some(end) = end_of(conn, said, &id)? {
                packer.end(&id, end);
            }
        }
    }
    Ok(())
}

// --- sealing --------------------------------------------------------------------------------

/// Seals the set for one browser. `None` when its key cannot be sealed for.
fn seal_for(ctx: &Ctx, local_id: &str, key: &chat::Key, set: &Current) -> Option<NamesSet> {
    let of = set.parts.len();
    let mut parts = Vec::with_capacity(of);
    for (index, part) in set.parts.iter().enumerate() {
        let mut body = json!({
            "v": 1, "local_id": local_id, "key_id": key.id, "rev": set.rev, "part": index, "of": of,
            "at": set.rev, "names": part.names, "items": part.items,
        });
        if !part.ends.is_empty() {
            body["ends"] = json!(part.ends);
        }
        if !part.places.is_empty() {
            body["places"] = json!(part.places);
        }
        if !part.made.is_empty() {
            body["made"] = json!(part.made);
        }
        if !part.fixes.is_empty() {
            body["fixes"] = json!(part.fixes);
        }
        if !part.decided.is_empty() {
            body["decided"] = json!(part.decided);
        }
        if let Some(channels) = &part.channels {
            body["channels"] = json!(channels);
        }
        let aad = seal::names_aad(local_id, &key.id, set.rev, index, of);
        let (enc, ct) = seal::seal_names(
            &ctx.store,
            &key.public_key,
            &aad,
            body.to_string().as_bytes(),
        )
        .ok()?;
        parts.push(SealedPart { enc, ct });
    }
    Some(NamesSet {
        key_id: key.id.clone(),
        rev: set.rev,
        parts,
    })
}

/// The sets iii cloud lacks, given the ones it has: one per live key whose `rev` differs, empty
/// for a blocked one. `used` is what the answer already weighs; a set that does not fit waits
/// for the next call, and the ones that are oldest there go first.
pub(super) fn missing(
    ctx: &Ctx,
    have: &[NamesHave],
    used: usize,
) -> Result<Vec<NamesSet>, crate::store::StoreError> {
    if !have.is_empty() {
        *lock(&ctx.federation.names.kept_at) = now_ms();
    }
    let have: BTreeMap<&str, i64> = have.iter().map(|h| (h.key_id.as_str(), h.rev)).collect();
    let local_id = ctx.store.machine_id()?;
    let mut keys = chat::live_keys(&ctx.store)?;
    keys.sort_by_key(|key| have.get(key.id.as_str()).copied());
    let current = lock(&ctx.federation.names.current);
    let mut room = ANSWER_BYTES.saturating_sub(used);
    let mut sets = Vec::new();
    for key in keys {
        let (rev, blocked) = match (key.blocked_at, current.as_ref()) {
            (Some(at), _) => (at, true),
            (None, Some(set)) => (set.rev, false),
            (None, None) => continue,
        };
        if have.get(key.id.as_str()) == Some(&rev) {
            continue;
        }
        let set = match current.as_ref().filter(|_| !blocked) {
            None => NamesSet {
                key_id: key.id,
                rev,
                parts: vec![],
            },
            Some(set) => match seal_for(ctx, &local_id, &key, set) {
                Some(sealed) => sealed,
                None => continue,
            },
        };
        let bytes = json!(set).to_string().len();
        if bytes <= room {
            room -= bytes;
            sets.push(set);
        }
    }
    Ok(sets)
}

/// The names of up to 200 activities, for the chat's `names` (§5.1.6): one that may not be
/// told, or that does not exist, is left out without a reason.
pub(super) fn of_activities(
    ctx: &Ctx,
    projects: &BTreeMap<String, SharedProject>,
    ids: &BTreeSet<String>,
) -> Result<BTreeMap<String, String>, crate::store::StoreError> {
    ctx.store.with_conn(|conn| {
        let mut names = BTreeMap::new();
        for id in ids {
            if let Some(name) = named(conn, projects, id)?.and_then(|n| n.name) {
                names.insert(id.clone(), name);
            }
        }
        Ok(names)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The work with nothing around it.
    fn alone() -> Around<'static> {
        static NO_PLACES: BTreeMap<String, Vec<cloud::Place>> = BTreeMap::new();
        Around {
            places: &NO_PLACES,
            channels: None,
        }
    }

    fn part(names: &[(&str, &str)]) -> Part {
        Part {
            names: names
                .iter()
                .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
                .collect(),
            ..Part::default()
        }
    }

    #[test]
    fn the_rev_follows_what_the_set_says_and_a_big_one_waits() {
        let state = State::default();
        let one = || vec![part(&[("a", "A")])];
        assert_eq!(state.refresh(one(), 1_000), (1_000, None));
        assert_eq!(state.refresh(one(), 2_000), (1_000, None), "the same set");
        assert_eq!(
            state.refresh(vec![part(&[("a", "B")])], 2_000),
            (2_000, None)
        );
        assert_eq!(
            state.refresh(one(), 1_500),
            (2_001, None),
            "never the same rev twice, whatever the clock says"
        );
        // The same names cut in other parts are the same set.
        let whole = || vec![part(&[("a", "A"), ("b", "B")])];
        let cut = || vec![part(&[("b", "B")]), part(&[("a", "A")])];
        assert_eq!(state.refresh(whole(), 3_000), (3_000, None));
        assert_eq!(state.refresh(cut(), 4_000), (3_000, None));
        // A set of more than one part is made again only 30 s after the last one.
        let big = || vec![part(&[("a", "A")]), part(&[("c", "C")])];
        assert_eq!(
            state.refresh(big(), 4_000),
            (3_000, Some(Duration::from_millis(29_000)))
        );
        state.renew();
        assert_eq!(state.refresh(big(), 4_000), (4_000, None), "unless renewed");
        assert_eq!(state.refresh(one(), 34_000), (34_000, None));
    }

    #[test]
    fn a_set_is_cut_in_parts_that_fit_and_ends_at_the_last() {
        let mut packer = Packer::new();
        let name = "\u{1F680}".repeat(NAME_MAX);
        let id = |i: usize| format!("default:harness:agent.session:{i:06}");
        for i in 0..3_000 {
            packer.name(&id(i), &name);
        }
        assert_eq!(packer.parts.len(), PARTS_MAX);
        let mut told = 0;
        for (index, part) in packer.parts.iter().enumerate() {
            let body = json!({
                "v": 1, "local_id": "m".repeat(36), "key_id": "k".repeat(128), "rev": i64::MAX,
                "part": index, "of": PARTS_MAX, "at": i64::MAX, "names": part.names, "items": part.items,
            })
            .to_string();
            assert!(body.len() <= PART_BYTES, "{index}: {}", body.len());
            // The order is kept: a part never has a name that comes before the last part's.
            assert_eq!(part.names.keys().next(), Some(&id(told)));
            told += part.names.len();
        }
        assert!(told < 3_000, "the rest is left out");
        // One entry that fits nowhere does not open a part.
        let mut packer = Packer::new();
        packer.name(&"x".repeat(PART_BYTES), "n");
        packer.name("a", "A");
        assert_eq!(packer.parts, vec![part(&[("a", "A")])]);
    }

    /// A store with what `read` looks at: `(id, project, name, parent, root, state, finished_at)`.
    #[allow(clippy::type_complexity)]
    fn store(
        rows: &[(
            &str,
            Option<&str>,
            &str,
            Option<&str>,
            Option<&str>,
            &str,
            Option<i64>,
        )],
    ) -> crate::store::Store {
        let store = crate::store::Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, project, name, parent, root, state, finished) in rows {
                    c.execute(
                        "INSERT INTO activities (id, kind, project_id, name, parent_id, root_id, observed_state, finished_at)
                         VALUES (?1, 'k', ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![id, project, name, parent, root, state, finished],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        store
    }

    fn shared(since_seq: i64) -> BTreeMap<String, SharedProject> {
        BTreeMap::from([(
            "p".to_owned(),
            SharedProject {
                name: "app".into(),
                since_seq,
                since_at: None,
            },
        )])
    }

    fn joined(parts: Vec<Part>) -> Part {
        assert_eq!(parts.len(), 1);
        parts.into_iter().next().unwrap()
    }

    #[test]
    fn a_set_names_the_work_its_parents_and_roots_and_what_changed_in_two_days() {
        const NOW: i64 = 1_766_390_000_000;
        let ago = |hours: i64| NOW - hours * HOUR_MS;
        let p = Some("p");
        let store = store(&[
            ("root", p, "Root", None, None, "running", None),
            (
                "parent",
                p,
                "Parent",
                Some("root"),
                Some("root"),
                "running",
                None,
            ),
            (
                "leaf",
                p,
                "Leaf",
                Some("parent"),
                Some("root"),
                "running",
                None,
            ),
            // Changed yesterday, long out of the view; three days ago; before it was shared.
            (
                "yesterday",
                p,
                "Yesterday",
                None,
                None,
                "completed",
                Some(ago(30)),
            ),
            ("old", p, "Old", None, None, "completed", Some(ago(72))),
            ("early", p, "Early", None, None, "completed", Some(ago(40))),
            // Another project's, and one of no project, even as somebody's parent.
            ("other", Some("q"), "SENTINEL", None, None, "running", None),
            ("loose", None, "SENTINEL", None, None, "running", None),
            (
                "child",
                p,
                "Child",
                Some("other"),
                Some("loose"),
                "running",
                None,
            ),
        ]);
        let read = |since: i64| {
            store
                .with_conn(|c| {
                    c.execute("DELETE FROM history", [])?;
                    for (seq, id, at, kind) in [
                        (1, "old", ago(72), "state"),
                        (2, "early", ago(40), "state"),
                        (3, "other", ago(31), "state"),
                        (4, "yesterday", ago(30), "state"),
                        (5, "old", ago(1), "health"),
                    ] {
                        c.execute(
                            "INSERT INTO history (seq, activity_id, at, type) VALUES (?1, ?2, ?3, ?4)",
                            params![seq, id, at, kind],
                        )?;
                    }
                    super::read(
                        c,
                        &shared(since),
                        &[json!({ "id": "leaf" }), json!({ "id": "child" })],
                        &[],
                        alone(),
                        None,
                        NOW,
                    )
                })
                .unwrap()
        };
        let names = |part: Part| -> Vec<String> { part.names.into_values().collect() };
        assert_eq!(
            names(joined(read(0))),
            ["Child", "Early", "Leaf", "Parent", "Root", "Yesterday"]
        );
        assert_eq!(
            names(joined(read(2))),
            ["Child", "Leaf", "Parent", "Root", "Yesterday"],
            "nothing from before the project was shared"
        );
        let nothing = store
            .with_conn(|c| super::read(c, &BTreeMap::new(), &[], &[], alone(), None, NOW))
            .unwrap();
        assert_eq!(nothing, vec![Part::default()], "an empty set is one part");
        // The channels are the machine's, with no project too, and one more is another set.
        let around = Around {
            channels: Some(Vec::new()),
            ..alone()
        };
        let read =
            store.with_conn(|c| super::read(c, &BTreeMap::new(), &[], &[], around, None, NOW));
        assert!(!same(&nothing, &read.unwrap()));
    }

    #[test]
    fn an_item_says_who_wrote_the_step_that_failed_and_the_kind_of_risk() {
        let p = Some("p");
        let store = store(&[
            ("run", p, "Release", None, None, "failed", Some(9)),
            (
                "s1",
                p,
                "Build",
                Some("run"),
                Some("run"),
                "failed",
                Some(5),
            ),
            (
                "s2",
                p,
                "Publish",
                Some("run"),
                Some("run"),
                "failed",
                Some(8),
            ),
            (
                "s3",
                p,
                "Notify",
                Some("run"),
                Some("run"),
                "completed",
                Some(9),
            ),
            ("job", p, "Job (npm)", None, None, "failed", Some(3)),
            ("flow", p, "Flow", None, None, "failed", Some(3)),
            (
                "away",
                Some("q"),
                "SENTINEL",
                Some("flow"),
                Some("flow"),
                "failed",
                Some(3),
            ),
            ("t1", p, "Alex · Slack DM", None, None, "waiting", None),
            ("t2", p, "Sam · Slack DM", None, None, "waiting", None),
            ("t3", p, "Someone · Slack DM", None, None, "waiting", None),
        ]);
        let threads = [
            (
                "t1",
                "Alex",
                Some(
                    json!({ "wants": "SENTINEL", "risk": { "kind": "destructive", "reason": "SENTINEL", "quotes": ["SENTINEL"] } }),
                ),
            ),
            (
                "t2",
                "Sam",
                Some(json!({ "text": "SENTINEL", "facts": [], "risk": { "kind": "SENTINEL" } })),
            ),
            ("t3", "", None),
        ];
        let item = |id: &str, kind: &str, activity: &str| json!({ "id": id, "kind": kind, "activity_id": activity, "title": "SENTINEL" });
        let part = joined(
            store
                .with_conn(|c| {
                    for (id, sender, brief) in &threads {
                        c.execute(
                            "INSERT INTO message_threads (id, channel, channel_label, thread_ref, sender_label, brief, opened_at, last_at)
                             VALUES (?1, 'slack', 'Slack', ?1, ?2, ?3, 1, 1)",
                            params![id, sender, brief.as_ref().map(Value::to_string)],
                        )?;
                    }
                    super::read(
                        c,
                        &shared(0),
                        &[],
                        &[
                            item("i-run", "failure", "run"),
                            item("i-job", "failure", "job"),
                            item("i-flow", "failure", "flow"),
                            item("i-ask", "question", "run"),
                            item("i-t1", "message", "t1"),
                            item("i-t2", "message", "t2"),
                            item("i-t3", "message", "t3"),
                        ],
                        alone(),
                        None,
                        1_000,
                    )
                })
                .unwrap(),
        );
        // An item with nothing to say of its own is not there: its name is its activity's.
        assert_eq!(
            json!(part.items),
            json!({
                "i-run": { "step": "Publish" },
                "i-t1": { "who": "Alex", "risk": "destructive" },
                "i-t2": { "who": "Sam" },
            })
        );
        assert_eq!(part.names.len(), 6, "{:?}", part.names);
        assert!(
            !json!([part.names, part.items])
                .to_string()
                .contains("SENTINEL")
        );
    }

    /// D-332: what each channel receives counts in the size of its part, and the only thing that leaves
    /// a full set for it is the work that ended first.
    #[test]
    fn what_a_channel_receives_takes_the_room_of_the_oldest_work_alone() {
        let store = crate::store::Store::open_in_memory().unwrap();
        let name = "\u{1F680}".repeat(NAME_MAX);
        let work = |i: usize| json!({ "id": format!("w{i:05}"), "observed_state": if i < 200 { "running" } else { "completed" }, "started_at": 1, "finished_at": 9_000 - i });
        let work: Vec<Value> = (0..2_500).map(work).collect();
        let read = |kinds: &[&'static str]| {
            let channels = ["email", "slack", "telegram", "whatsapp"];
            let around = Around {
                channels: Some(channels.map(|c| Told::sample(c, kinds)).into()),
                ..alone()
            };
            let read = store.with_tx(|c| {
                for id in work.iter().filter_map(|a| a["id"].as_str()) {
                    c.execute(
                        "INSERT OR IGNORE INTO activities (id, kind, external_id, project_id, name, observed_state)
                         VALUES (?1, 'agent.session', ?1, 'p', ?2, 'completed')",
                        params![id, name],
                    )?;
                }
                super::read(c, &shared(0), &work, &[], around, None, 1_000)
            });
            read.unwrap()
        };
        let names = |parts: &[Part]| -> Vec<String> {
            parts.iter().flat_map(|p| p.names.keys().cloned()).collect()
        };
        let (none, all) = (read(&[]), read(&crate::channels::KINDS));
        assert!(!same(&none, &all), "another set of kinds is another set");
        for part in &all {
            let body = json!({ "names": part.names, "channels": part.channels });
            assert!(body.to_string().len() <= PART_BYTES);
        }
        let (none, all) = (names(&none), names(&all));
        assert!(all.len() < none.len() && none.len() - all.len() <= PARTS_MAX);
        assert_eq!(all[..], none[..all.len()], "only the last ones left");
    }

    /// D-301: where else a work was asked for goes first when the set has no room, and nothing goes for it.
    #[test]
    fn where_a_work_was_asked_for_takes_the_room_of_nothing_else() {
        const NOW: i64 = 1_766_390_000_000;
        let read = |finished: usize, talk: &str, asked: bool| {
            let store = crate::store::Store::open_in_memory().unwrap();
            let name = "\u{1F680}".repeat(NAME_MAX);
            let past: Vec<Value> = (0..finished)
                .map(|i| json!({ "id": format!("past-{i:05}"), "observed_state": "completed", "finished_at": i }))
                .collect();
            let read = store.with_tx(|c| {
                let ids = past.iter().filter_map(|a| a["id"].as_str());
                for id in ids.chain(["work", talk]) {
                    c.execute(
                        "INSERT INTO activities (id, kind, external_id, project_id, name, observed_state)
                         VALUES (?1, 'agent.session', ?1, 'p', ?2, 'completed')",
                        params![id, name],
                    )?;
                }
                let asked_in = if asked { vec![talk] } else { vec![] };
                let last = json!({ "handoff_id": "h1", "state": "ready", "asked_in": asked_in });
                c.execute(
                    "INSERT INTO fixes (activity_id, environment_id, about, at, last)
                     VALUES ('work', 'e', 'unpublished', ?1, ?2)",
                    params![NOW, last.to_string()],
                )?;
                super::read(c, &shared(0), &past, &[], alone(), None, NOW)
            });
            read.unwrap()
        };
        let fix = |parts: &[Part]| {
            let mut fixes = parts.iter().flat_map(|part| part.fixes.values().flatten());
            json!(fixes.next().expect("the fix is told"))
        };
        assert_eq!(fix(&read(1, "talk", true))["asked_in"], json!(["talk"]));
        // More than the set takes: it is the one that it would be without it.
        let full = read(2_500, "talk", true);
        assert_eq!(full.len(), PARTS_MAX);
        assert!(full == read(2_500, "talk", false));
        // More than a part takes.
        let long = read(1, &"x".repeat(PART_BYTES), true);
        assert_eq!(fix(&long).get("asked_in"), None);
    }

    #[test]
    fn a_name_is_one_line_of_120_characters() {
        assert_eq!(clip(" a\nb\u{7}\t ").as_deref(), Some("ab"));
        assert_eq!(clip(&"é".repeat(200)).map(|n| n.chars().count()), Some(120));
        assert_eq!(clip(" \n"), None);
    }

    #[test]
    fn iii_cloud_takes_names_while_the_worker_says_it_keeps_some() {
        let state = State::default();
        assert!(!state.taken(now_ms()));
        *lock(&state.kept_at) = 1_000_000;
        assert!(state.taken(1_000_000 + TAKEN_MS - 1));
        assert!(!state.taken(1_000_000 + TAKEN_MS));
    }
}
