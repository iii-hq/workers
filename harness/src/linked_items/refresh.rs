//! How a chat's linked items stand now, asked of the worker each belongs to:
//! `<provider>::linked-items::read { items: [{ id, kind, host, scope, key }] }`,
//! 50 at most, answers `{ items: [{ id, title, state, checks?, stack?, branch? }] }`.
//! Any worker may offer it. What it leaves out it could not read, and it may
//! say why in `withheld: [{ id, reason, message }]`. The cases in
//! `tests/golden/linked-items-read.json` are what both sides agree on.
//!
//! Read in the background after items were linked, after a turn of the chat's
//! tree ended, and when somebody looks at the chat: never by a timer. The
//! answers go into the harness's own record ([`super::standing`]), whose event
//! says what changed.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_sdk::protocol::CallRequest;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::item::{self, ItemChecks, ItemStack, ItemState, LinkedItem, StateCategory};
use super::{Links, MAX_PER_CALL, change, holder, standing};
use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;
use crate::text::one_line;
use crate::types::message::AgentMessage;

/// What a worker's reader is called, after the worker's own name.
const READER: &str = "::linked-items::read";
/// For somebody who looks at the chat, a reading is good this long: a little
/// less than the two minutes after which the Context panel asks again.
pub(super) const FRESH: Duration = Duration::from_secs(110);
/// A merged or closed item is read again after this long.
const FINISHED_FOR: Duration = Duration::from_secs(3_600);
pub(super) const READ_TIMEOUT_MS: u64 = 25_000;
/// The log says once in this long that a worker's answers about a chat are not
/// as agreed: a chat is read after each turn.
const TOLD_FOR: Duration = Duration::from_secs(3_600);
pub(super) const NOT_AS_AGREED: &str =
    "what a worker says about linked items is not as agreed, and that part is not taken";
const WITHHELD: &str = "a worker's login may not see all of the linked items";

// ── when ──

/// When each worker was asked last about each chat, by [`key`]. In memory:
/// after a restart the first reason to read a chat reads all of it.
#[derive(Clone, Default)]
pub struct Readings {
    last: Arc<Mutex<HashMap<String, Reading>>>,
    /// When somebody last linked an item to a chat, by both: what was asked for
    /// before says nothing newer.
    linked: Arc<Mutex<HashMap<(String, String), Instant>>>,
}

/// One reading: a chat's items of one worker.
pub(super) fn key(chat: &str, reader: &str) -> String {
    format!("linked-items-read:{reader}:{chat}")
}

struct Reading {
    begun: Instant,
    /// The items a worker said are merged or closed, by id: which of the two,
    /// and when.
    finished: HashMap<String, (StateCategory, Instant)>,
    /// When the log last said that an answer was not as agreed, or that the
    /// worker's login may not see an item.
    told: Option<Instant>,
}

impl Readings {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Reading>> {
        self.last.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Begin the reading `key` that was asked for at `asked`. False when one
    /// that began after that has it already, or one began less than `fresh`
    /// before.
    pub(super) fn begin(&self, key: &str, asked: Instant, fresh: Duration) -> bool {
        let mut last = self.lock();
        // Older ones say nothing any more: the map holds the last hour's.
        last.retain(|_, one| asked.saturating_duration_since(one.begun) < FINISHED_FOR);
        if last.get(key).is_some_and(|one| {
            one.begun > asked || asked.saturating_duration_since(one.begun) < fresh
        }) {
            return false;
        }
        let begun = asked.max(Instant::now());
        let one = last.entry(key.to_string()).or_insert_with(|| Reading {
            begun,
            finished: HashMap::new(),
            told: None,
        });
        one.begun = begun;
        one.finished
            .retain(|_, (_, at)| asked.saturating_duration_since(*at) < FINISHED_FOR);
        true
    }

    /// Whether `item` is merged or closed and was read as that lately. One
    /// that only a caller called so is read once more.
    fn rests(&self, key: &str, item: &LinkedItem) -> bool {
        let read = |one: &Reading| one.finished.get(&item.id).map(|(state, _)| *state);
        let end = ended(item);
        end.is_some() && self.lock().get(key).and_then(read) == end
    }

    /// `item` is what a worker's answer at `asked` made of it, and what the chat
    /// has now.
    fn note(&self, key: &str, item: &LinkedItem, asked: Instant) {
        if let Some(one) = self.lock().get_mut(key) {
            match ended(item) {
                Some(state) => one.finished.insert(item.id.clone(), (state, asked)),
                None => one.finished.remove(&item.id),
            };
        }
    }

    /// Somebody links the items `ids` to `chat`: a reading that began before
    /// must not put an older answer in their place.
    pub(super) fn outdate<'a>(&self, chat: &str, ids: impl Iterator<Item = &'a str>) {
        let now = Instant::now();
        let mut linked = self.linked.lock().unwrap_or_else(|p| p.into_inner());
        // No reading takes that long.
        linked.retain(|_, at| now.saturating_duration_since(*at) < FINISHED_FOR);
        linked.extend(ids.map(|id| ((chat.to_string(), id.to_string()), now)));
    }

    /// Whether nobody linked `item` to `chat` since `begun`.
    pub(super) fn is_current(&self, chat: &str, item: &LinkedItem, begun: Instant) -> bool {
        let linked = self.linked.lock().unwrap_or_else(|p| p.into_inner());
        let at = linked.get(&(chat.to_string(), item.id.clone()));
        at.is_none_or(|at| *at < begun)
    }

    /// Whether the log says now what was wrong in the reading `key` of
    /// `asked`: not when it did within [`TOLD_FOR`].
    pub(super) fn tells(&self, key: &str, asked: Instant) -> bool {
        let mut last = self.lock();
        let Some(one) = last.get_mut(key) else {
            return false;
        };
        let tells = one
            .told
            .is_none_or(|at| asked.saturating_duration_since(at) >= TOLD_FOR);
        if tells {
            one.told = Some(asked);
        }
        tells
    }
}

/// How `item` ended, when it did.
fn ended(item: &LinkedItem) -> Option<StateCategory> {
    let state = item.state.as_ref().filter(|state| state.is_finished())?;
    Some(state.category)
}

/// Read what the chat of `session_id` links to, in the background: items were
/// linked to it, or a turn of its tree ended.
pub fn soon(deps: &Deps, session_id: &str) {
    start(deps, session_id, Duration::ZERO);
}

/// The same for somebody who looks at the chat: not when it was read within
/// [`FRESH`].
pub fn if_old(deps: &Deps, session_id: &str) {
    start(deps, session_id, FRESH);
}

fn start(deps: &Deps, session_id: &str, fresh: Duration) {
    let asked = Instant::now();
    let deps = deps.clone();
    let session_id = session_id.to_string();
    tokio::spawn(async move {
        if let Err(error) = read(&deps, &session_id, asked, fresh).await {
            tracing::debug!(%session_id, %error, "could not read what the chat is linked to");
        }
    });
}

// ── one reading ──

/// The reader of `provider`. A stored item can say anything there: what is no
/// worker's name has none.
pub(super) fn reader_of(provider: &str) -> Option<String> {
    let slug = item::slug("provider", Some(provider)).ok().flatten()?;
    (slug == provider).then(|| format!("{provider}{READER}"))
}

/// The workers that have a function of the name `suffix`.
pub(super) fn offering<'a>(
    functions: &'a FunctionsSnapshot,
    suffix: &'a str,
) -> impl Iterator<Item = &'a str> {
    let listed = functions.functions.iter().map(|f| &f.function_id);
    let ids = functions.internal_ids.iter().chain(listed);
    ids.filter_map(move |id| id.strip_suffix(suffix))
}

/// Read the chat of `named` as asked for at `asked`.
pub(super) async fn read(
    deps: &Deps,
    named: &str,
    asked: Instant,
    fresh: Duration,
) -> Result<(), HarnessError> {
    // Most installations have no reader, and most chats no links.
    if offering(&*deps.functions().await, READER).next().is_none() {
        return Ok(());
    }
    let (chat, metadata) = holder(deps, named).await?;
    let readers: BTreeSet<String> = Links::read(&metadata)
        .items
        .iter()
        .filter_map(|item| reader_of(&item.provider))
        .collect();
    let chat = chat.as_str();
    // Each worker by itself: a slow one holds up nobody else's items, neither
    // now nor in the next reading.
    futures_util::future::join_all(readers.into_iter().map(|reader| async move {
        if deps.function_known_absent(&reader).await {
            return;
        }
        if let Err(error) = read_with(deps, chat, &reader, asked, fresh).await {
            tracing::debug!(session_id = %chat, %reader, %error, "could not read linked items");
        }
    }))
    .await;
    Ok(())
}

/// Ask one worker for its items of a chat and store the answers, with one
/// write: one such reading at a time, and one for all who asked before it
/// began.
async fn read_with(
    deps: &Deps,
    chat: &str,
    reader: &str,
    asked: Instant,
    fresh: Duration,
) -> Result<(), HarnessError> {
    let key = key(chat, reader);
    let _one = deps.locks.guard(&key).await;
    if !deps.linked_readings.begin(&key, asked, fresh) {
        return Ok(());
    }
    let begun = Instant::now();
    // Read after it began: a later link asks for a reading of its own.
    let Some(metadata) = deps.session().await.metadata_of(chat).await? else {
        return Ok(());
    };
    let links = standing::load(deps, chat, &metadata).await?;
    let items: Vec<LinkedItem> = links
        .whole()
        .into_iter()
        .filter(|item| {
            reader_of(&item.provider).as_deref() == Some(reader)
                && !deps.linked_readings.rests(&key, item)
        })
        .collect();
    let mut news = Vec::new();
    let mut faults = Vec::new();
    let mut unseen = Vec::new();
    for part in items.chunks(MAX_PER_CALL) {
        let answers = match ask(deps, reader, part, &mut faults, &mut unseen).await {
            Ok(answers) => answers,
            Err(error) => {
                tracing::debug!(session_id = %chat, %reader, %error, "could not read linked items");
                continue;
            }
        };
        for before in part {
            // One that was left out keeps what it had.
            let Some(answer) = answers.iter().find(|answer| answer.id == before.id) else {
                continue;
            };
            news.push((before.clone(), answer.on(before, &mut faults)));
        }
    }
    // The log tells what is not taken, and what the login may not see; nothing
    // else would.
    let tells =
        !(faults.is_empty() && unseen.is_empty()) && deps.linked_readings.tells(&key, asked);
    for (said, what) in [(&faults, NOT_AS_AGREED), (&unseen, WITHHELD)] {
        let Some(first) = said.first() else { continue };
        let (count, first) = (said.len(), one_line(first, 300));
        if tells {
            tracing::warn!(session_id = %chat, %reader, count, %first, "{what}");
        } else {
            tracing::debug!(session_id = %chat, %reader, count, %first, "{what}");
        }
    }
    if news.is_empty() {
        return Ok(());
    }
    let (_, _, taken) = change(deps, chat, |chat, links| {
        news.retain(|(before, _)| deps.linked_readings.is_current(chat, before, begun));
        Ok(links.renew(news, AgentMessage::now_ms()))
    })
    .await?;
    // Only what is stored rests: anything else is asked for again.
    for item in &taken {
        deps.linked_readings.note(&key, item, asked);
    }
    Ok(())
}

/// One item of a reader's answer: outside text.
#[derive(Deserialize)]
pub(super) struct Answer {
    id: String,
    title: String,
    state: ItemState,
    #[serde(default)]
    checks: Value,
    /// Not there: the worker knows nothing of stacks. `null`: it is in none.
    #[serde(default, deserialize_with = "said")]
    stack: Option<Value>,
    #[serde(default)]
    branch: Value,
}

/// A field that is there, `null` too.
fn said<'de, D: Deserializer<'de>>(field: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(field).map(Some)
}

impl Answer {
    /// `item` as this answer has it. What is not as agreed goes to `faults`.
    pub(super) fn on(&self, item: &LinkedItem, faults: &mut Vec<String>) -> LinkedItem {
        let mut item = item.clone();
        item.title = item::title_line(Some(self.title.as_str())).or(item.title);
        item.state = Some(self.state.trimmed());
        // Checks belong to a commit. Without an answer for the newest one the
        // stored count is of an older: no count is better than a wrong green.
        item.checks = match &self.checks {
            Value::Null => None,
            said => agreed(&item, "checks", checks(said), faults),
        };
        item.stack = match &self.stack {
            Some(Value::Null) => None,
            // One nobody can read says nothing, like none at all.
            said => said
                .as_ref()
                .and_then(|said| agreed(&item, "stack", stack(said), faults))
                .or(item.stack),
        };
        // Without one it keeps what it had: the branch a pull request was
        // opened from stays the same, also when a worker no longer says it.
        item.branch = match &self.branch {
            Value::Null => None,
            said => agreed(&item, "branch", branch(said), faults).flatten(),
        }
        .or(item.branch);
        item
    }
}

/// Why something is not as agreed, without what it was: an address in it can
/// hold a sign-in, and this goes to the log.
pub(super) fn why(error: serde_json::Error) -> String {
    let error = error.to_string();
    match error.rsplit_once(", expected ") {
        Some((_, wanted)) => format!("expected {wanted}"),
        None => error,
    }
}

pub(super) fn checks(said: &Value) -> Result<ItemChecks, String> {
    let checks = ItemChecks::deserialize(said).map_err(why)?;
    if !checks.adds_up() {
        return Err("`total` is not the sum of the other three".into());
    }
    Ok(checks)
}

pub(super) fn stack(said: &Value) -> Result<ItemStack, String> {
    let stack = ItemStack::deserialize(said).map_err(why)?;
    stack.checked().map_err(|error| error.to_string())
}

fn branch(said: &Value) -> Result<Option<String>, String> {
    let name = String::deserialize(said).map_err(why)?;
    item::branch_name(&name).map_err(|error| error.to_string())
}

/// What was said of one field, when it is as agreed.
fn agreed<T>(
    item: &LinkedItem,
    field: &str,
    said: Result<T, String>,
    faults: &mut Vec<String>,
) -> Option<T> {
    said.inspect_err(|error| {
        faults.push(format!("{}, `{field}`: {error}", one_line(&item.id, 100)));
    })
    .ok()
}

/// What a reader is asked for `items`.
pub(super) fn request<'a>(items: impl IntoIterator<Item = &'a LinkedItem>) -> Value {
    let items = items.into_iter().map(|item| {
        json!({ "id": item.id, "kind": item.kind, "host": item.host,
                "scope": item.scope, "key": item.key })
    });
    json!({ "items": items.collect::<Vec<_>>() })
}

async fn ask(
    deps: &Deps,
    reader: &str,
    items: &[LinkedItem],
    faults: &mut Vec<String>,
    unseen: &mut Vec<String>,
) -> Result<Vec<Answer>, String> {
    let asked = request(items);
    let request = CallRequest {
        function_id: reader.to_string(),
        payload: asked.clone(),
        action: None,
        timeout_ms: Some(READ_TIMEOUT_MS),
    };
    let response = deps
        .iii
        .call(request)
        .await
        .map_err(|error| error.to_string())?;
    let asked = asked["items"].as_array().map_or(&[][..], Vec::as_slice);
    unseen.extend(withheld(&response, asked));
    Ok(taken(&response, asked, faults))
}

/// Which of the items `asked` for the worker's login may not see, or not
/// wholly, each with the reason: the worker's own sentence stays out of the
/// log. An older worker says nothing of it.
pub(super) fn withheld(response: &Value, asked: &[Value]) -> Vec<String> {
    let said = response["withheld"].as_array().into_iter().flatten();
    said.filter(|one| asked.iter().any(|item| item["id"] == one["id"]))
        .map(|one| {
            let of = |field: &str, max| one_line(one[field].as_str().unwrap_or_default(), max);
            format!("{}: {}", of("id", 100), of("reason", 40))
        })
        .collect()
}

/// The answers in `response` that are as agreed; any other counts as left out
/// and goes to `faults`. `asked` is what the worker was asked for.
pub(super) fn taken(response: &Value, asked: &[Value], faults: &mut Vec<String>) -> Vec<Answer> {
    let Some(answers) = response["items"].as_array() else {
        faults.push("the answer has no `items`".into());
        return Vec::new();
    };
    let mut taken = Vec::new();
    for answer in answers {
        if !answer.is_object() {
            faults.push("one of `items` is no object".into());
            continue;
        }
        match Answer::deserialize(answer) {
            Ok(answer) => taken.push(answer),
            Err(error) => {
                let known = asked.iter().any(|item| item["id"] == answer["id"]);
                let id = answer["id"].as_str().filter(|_| known);
                let id = one_line(id.unwrap_or("one nobody asked for"), 100);
                faults.push(format!("{id}: {}", why(error)));
            }
        }
    }
    taken
}

impl Links {
    /// Put in what was read at `read_at_ms`: each item as it was before the
    /// reading, and as it is now. One that is not as it was any more stays: it
    /// was unlinked, or a caller said something newer, which asked for a
    /// reading of its own. Answers with those that were taken.
    fn renew(&mut self, news: Vec<(LinkedItem, LinkedItem)>, read_at_ms: i64) -> Vec<LinkedItem> {
        let whole = self.whole();
        let mut taken = Vec::new();
        for (before, now) in news {
            if !whole.contains(&before) {
                continue;
            }
            let read = now.clone().take_standing(true, read_at_ms);
            self.standings.extend(read.map(|it| (now.id.clone(), it)));
            taken.push(now);
        }
        taken
    }
}
