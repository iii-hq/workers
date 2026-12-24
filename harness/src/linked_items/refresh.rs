//! How a chat's linked items stand now, asked of the worker each belongs to:
//! `<provider>::linked-items::read { items: [{ id, kind, host, scope, key }] }`,
//! 50 at most, answers `{ items: [{ id, title, state, checks?, stack? }] }`.
//! Any worker may offer it. What it leaves out it could not read.
//!
//! Read in the background after items were linked, after a turn of the chat's
//! tree ended, and when somebody looks at the chat: never by a timer. Only
//! what changed is stored, and the chat's metadata event tells it on.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_sdk::protocol::CallRequest;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::item::{self, ItemChecks, ItemStack, ItemState, LinkedItem, StateCategory};
use super::{Links, MAX_PER_CALL, change, holder};
use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;

/// What a worker's reader is called, after the worker's own name.
const READER: &str = "::linked-items::read";
/// For somebody who looks at the chat, a reading is good this long: a little
/// less than the two minutes after which the Context panel asks again.
pub(super) const FRESH: Duration = Duration::from_secs(110);
/// A merged or closed item is read again after this long.
const FINISHED_FOR: Duration = Duration::from_secs(3_600);
pub(super) const READ_TIMEOUT_MS: u64 = 25_000;

// ── when ──

/// When each worker was asked last about each chat, by [`key`]. In memory:
/// after a restart the first reason to read a chat reads all of it.
#[derive(Clone, Default)]
pub struct Readings {
    last: Arc<Mutex<HashMap<String, Reading>>>,
}

/// One reading: a chat's items of one worker.
fn key(chat: &str, reader: &str) -> String {
    format!("linked-items-read:{reader}:{chat}")
}

struct Reading {
    begun: Instant,
    /// The items a worker said are merged or closed, by id, and when.
    finished: HashMap<String, Instant>,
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
        });
        one.begun = begun;
        one.finished
            .retain(|_, at| asked.saturating_duration_since(*at) < FINISHED_FOR);
        true
    }

    /// Whether `item` is merged or closed and was read as that lately. One
    /// that only a caller called so is read once more.
    fn rests(&self, key: &str, item: &LinkedItem) -> bool {
        is_finished(item)
            && self
                .lock()
                .get(key)
                .is_some_and(|one| one.finished.contains_key(&item.id))
    }

    /// `item` is what a worker's answer at `asked` made of it.
    fn note(&self, key: &str, item: &LinkedItem, asked: Instant) {
        if let Some(one) = self.lock().get_mut(key) {
            if is_finished(item) {
                one.finished.insert(item.id.clone(), asked);
            } else {
                one.finished.remove(&item.id);
            }
        }
    }
}

pub(super) fn is_finished(item: &LinkedItem) -> bool {
    item.state.as_ref().is_some_and(|state| {
        matches!(
            state.category,
            StateCategory::Merged | StateCategory::Closed
        )
    })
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
fn reader_of(provider: &str) -> Option<String> {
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

/// Ask one worker for its items of a chat and store what changed, with one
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
    // Read after it began: a later link asks for a reading of its own.
    let Some(metadata) = deps.session().await.metadata_of(chat).await? else {
        return Ok(());
    };
    let items: Vec<LinkedItem> = Links::read(&metadata)
        .items
        .into_iter()
        .filter(|item| {
            reader_of(&item.provider).as_deref() == Some(reader)
                && !deps.linked_readings.rests(&key, item)
        })
        .collect();
    let mut news = Vec::new();
    for part in items.chunks(MAX_PER_CALL) {
        let answers = match ask(deps, reader, part).await {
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
            let now = answer.on(before);
            deps.linked_readings.note(&key, &now, asked);
            if now != *before {
                news.push((before.clone(), now));
            }
        }
    }
    if news.is_empty() {
        return Ok(());
    }
    change(deps, chat, |links| {
        links.renew(news);
        Ok(())
    })
    .await?;
    Ok(())
}

/// One item of a reader's answer: outside text.
#[derive(Deserialize)]
struct Answer {
    id: String,
    title: String,
    state: ItemState,
    #[serde(default)]
    checks: Value,
    /// Not there: the worker knows nothing of stacks. `null`: it is in none.
    #[serde(default, deserialize_with = "said")]
    stack: Option<Value>,
}

/// A field that is there, `null` too.
fn said<'de, D: Deserializer<'de>>(field: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(field).map(Some)
}

impl Answer {
    /// `item` as this answer has it.
    fn on(&self, item: &LinkedItem) -> LinkedItem {
        let mut item = item.clone();
        item.title = item::title_line(Some(self.title.as_str())).or(item.title);
        item.state = Some(self.state.trimmed());
        // Checks belong to a commit. Without an answer for the newest one the
        // stored count is of an older: no count is better than a wrong green.
        item.checks = ItemChecks::deserialize(&self.checks)
            .ok()
            .filter(ItemChecks::adds_up);
        item.stack = match &self.stack {
            Some(Value::Null) => None,
            // One nobody can read says nothing, like none at all.
            stack => stack
                .as_ref()
                .and_then(|stack| ItemStack::deserialize(stack).ok())
                .and_then(|stack| stack.checked().ok())
                .or(item.stack),
        };
        item
    }
}

async fn ask(deps: &Deps, reader: &str, items: &[LinkedItem]) -> Result<Vec<Answer>, String> {
    let items: Vec<Value> = items
        .iter()
        .map(|item| {
            json!({ "id": item.id, "kind": item.kind, "host": item.host,
                    "scope": item.scope, "key": item.key })
        })
        .collect();
    let request = CallRequest {
        function_id: reader.to_string(),
        payload: json!({ "items": items }),
        action: None,
        timeout_ms: Some(READ_TIMEOUT_MS),
    };
    let response = deps
        .iii
        .call(request)
        .await
        .map_err(|error| error.to_string())?;
    let answers = response["items"]
        .as_array()
        .ok_or("the answer has no `items`")?;
    // One that is not as agreed counts as left out.
    Ok(answers
        .iter()
        .filter_map(|answer| Answer::deserialize(answer).ok())
        .collect())
}

impl Links {
    /// Put in what was read: each item as it was before the reading, and as
    /// it is now. One that is not as it was any more stays: it was unlinked,
    /// or a caller said something newer, which asked for a reading of its own.
    fn renew(&mut self, news: Vec<(LinkedItem, LinkedItem)>) {
        for (before, now) in news {
            let Some(at) = self.items.iter().position(|known| *known == before) else {
                continue;
            };
            self.items[at] = now;
            if !self.fits() {
                self.items[at] = before;
            }
        }
    }
}
