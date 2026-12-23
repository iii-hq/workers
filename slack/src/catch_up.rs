//! What was said in Slack while this worker was not connected (D-83). Slack
//! does not send those events again, so on each connection the worker reads the
//! history since the last message it handled, in the conversations it hears,
//! and handles what it finds as if it had just arrived.
//!
//! The state keeps that last message once a control plane takes something from
//! this worker. Without one there is no such mark, and no history is read.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::CallRequest;
use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::clients::{slack, state};
use crate::deps::{Deps, STATE_SCOPE};
use crate::dispatch;
use crate::inbound::{Event, THREAD_KEY, parse_ref, ts_ms};
use crate::types::MessageEvent;

const MARK_KEY: &str = "inbound:read";
/// Past this the agent does not start on a message, as with Telegram, which
/// forgets it by then.
const STALE_MS: i64 = 24 * 60 * 60 * 1000;
/// Slack asks for a pause of up to this long when it is read too fast.
const RATE_PAUSE: Duration = Duration::from_secs(30);
/// Above this many conversations the reading slows down to Slack's limit (50 a
/// minute for each method), so that others can still ask.
const FAST_READS: usize = 40;
const SLOW_READ: Duration = Duration::from_millis(1_300);
/// For how long a thread nobody writes in is still read.
const THREAD_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Before the thread of an open item, and of a session of the agent, in the state.
const ITEM_KEY: &str = "channel:ts:";
const SESSION_KEY: &str = "thread:";
/// The longest wait before something that failed is tried again.
const MAX_WAIT: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Reading {
    /// The last message handled, while a control plane is there.
    mark: Option<String>,
    /// There may be messages after the mark that nobody handled: it stays.
    behind: bool,
    /// Asked for while the history was being read: read it again.
    again: bool,
    /// Something could not be read, or was too old for the agent.
    incomplete: bool,
    /// Since when nothing is missing (Unix ms).
    since: Option<i64>,
}

impl Reading {
    fn ask(&mut self) {
        self.behind = true;
        self.again = true;
    }
}

#[derive(Default)]
pub struct CatchUp {
    reading: Mutex<Reading>,
    look: Notify,
    started: AtomicBool,
}

impl CatchUp {
    fn reading(&self) -> std::sync::MutexGuard<'_, Reading> {
        self.reading.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A time as Slack writes a message's `ts`.
fn ts_of(ms: i64) -> String {
    format!("{}.{:03}000", ms / 1000, ms % 1000)
}

/// The `ts` right before this one: reading after it brings the message back.
fn before(ts: &str) -> String {
    let (seconds, fraction) = ts.split_once('.').unwrap_or((ts, "0"));
    match (seconds.parse::<i64>(), fraction.parse::<i64>()) {
        (Ok(seconds), Ok(0)) => format!("{}.999999", seconds - 1),
        (Ok(seconds), Ok(fraction)) => format!("{seconds}.{:06}", fraction - 1),
        _ => ts.to_string(),
    }
}

/// `ts` is fixed-width for the times Slack gives, so it compares as text.
fn is_after(a: &str, b: &str) -> bool {
    (a.len(), a) > (b.len(), b)
}

pub(crate) fn is_stale(ts: &str) -> bool {
    ts_ms(ts).is_some_and(|at| at < now_ms() - STALE_MS)
}

/// Since when nothing is missing; `None` while that is not known.
pub fn read_since(deps: &Deps) -> Option<i64> {
    let reading = deps.runtime.catch_up.reading();
    (!reading.behind).then_some(reading.since).flatten()
}

/// Reads the history now, and again on each later call (a new connection).
pub fn look(deps: &Arc<Deps>) {
    let deps = deps.clone();
    let catch_up = deps.runtime.catch_up.clone();
    catch_up.reading().ask();
    catch_up.look.notify_one();
    if !catch_up.started.swap(true, Ordering::SeqCst) {
        tokio::spawn(run(deps));
    }
}

async fn run(deps: Arc<Deps>) {
    loop {
        deps.runtime.catch_up.look.notified().await;
        let mut wait = Duration::from_secs(1);
        while let Err(error) = read(&deps).await {
            tracing::warn!(%error, "Slack's history is not all read yet");
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(MAX_WAIT);
        }
    }
}

/// A control plane took something: from here on the last message is kept.
pub async fn begin(deps: &Deps) {
    if deps.runtime.catch_up.reading().mark.is_some() {
        return;
    }
    if let Ok(None) = kept_mark(deps).await {
        let now = now_ms();
        keep_mark(deps, &ts_of(now)).await;
        let mut reading = deps.runtime.catch_up.reading();
        reading.mark = Some(ts_of(now));
        reading.since = Some(now);
    }
}

/// A message Slack sent was handled: the mark goes past it, unless something
/// before it is still to be read.
pub(crate) async fn handled(deps: &Deps, ts: &str) {
    {
        let mut reading = deps.runtime.catch_up.reading();
        let ahead = |mark: &String| is_after(ts, mark);
        if reading.behind || !reading.mark.as_ref().is_some_and(ahead) {
            return;
        }
        reading.mark = Some(ts.to_string());
    }
    keep_mark(deps, ts).await;
}

/// Nobody took the message at `ts`: the history gives it again.
pub(crate) async fn missed(deps: &Deps, ts: &str) {
    let catch_up = &deps.runtime.catch_up;
    let back = {
        let mut reading = catch_up.reading();
        reading.ask();
        match &mut reading.mark {
            Some(mark) if !is_after(ts, mark) => {
                *mark = before(ts);
                Some(mark.clone())
            }
            _ => None,
        }
    };
    if let Some(mark) = back {
        keep_mark(deps, &mark).await;
    }
    catch_up.look.notify_one();
}

/// Something of what came is not going to be handled.
pub(crate) fn skipped(deps: &Deps) {
    deps.runtime.catch_up.reading().incomplete = true;
}

async fn kept_mark(deps: &Deps) -> Result<Option<String>, Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let value = state::get(&deps.iii, STATE_SCOPE, MARK_KEY, timeout).await?;
    Ok(value.as_str().map(str::to_string))
}

async fn keep_mark(deps: &Deps, ts: &str) {
    let timeout = deps.cfg().await.timeout_ms;
    let saved = state::set(&deps.iii, STATE_SCOPE, MARK_KEY, json!(ts), timeout).await;
    if let Err(error) = saved {
        tracing::warn!(%error, "the last message handled was not saved");
    }
}

/// A conversation the worker hears, and which token reads it.
struct Place {
    channel: String,
    kind: &'static str,
    token: slack::TokenKind,
    /// The threads already known: the history of a channel does not show what
    /// was said in a thread that began before the mark.
    threads: BTreeSet<String>,
}

/// Reads and handles everything after the mark. `Err` when it is to be tried
/// again; what was handled is not handled twice.
async fn read(deps: &Deps) -> Result<(), Error> {
    let catch_up = &deps.runtime.catch_up;
    let known = {
        let mut reading = catch_up.reading();
        reading.again = false;
        reading.incomplete = false;
        reading.mark.clone()
    };
    let mark = match known {
        Some(mark) => mark,
        None => match kept_mark(deps).await? {
            Some(mark) => mark,
            // No control plane ever took anything from this worker.
            None => {
                let mut reading = catch_up.reading();
                reading.behind = reading.again;
                return Ok(());
            }
        },
    };
    let started = ts_of(now_ms());
    let places = places(deps).await?;
    tracing::info!(
        conversations = places.len(),
        "reading what Slack has since the last message"
    );
    let team = deps
        .identity
        .read()
        .await
        .as_ref()
        .and_then(|i| i.team_id.clone());
    let team = match team {
        Some(team) => Some(team),
        None => slack::auth_test_with(deps, None, slack::TokenKind::User)
            .await
            .ok()
            .and_then(|identity| identity.team_id),
    };
    for (nth, place) in places.iter().enumerate() {
        if nth >= FAST_READS {
            tokio::time::sleep(SLOW_READ).await;
        }
        for (event, message) in since(deps, place, &mark).await? {
            // What comes after waits too: nobody is there to take it.
            let mut wait = Duration::from_secs(1);
            while let Err(error) =
                dispatch::take(deps, team.as_deref(), event, message.clone(), true).await
            {
                tracing::warn!(%error, "nobody took a message of the history");
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(MAX_WAIT);
            }
        }
    }
    let next = {
        let mut reading = catch_up.reading();
        if reading.again {
            // Asked for meanwhile: the next reading starts from the same mark.
            return Ok(());
        }
        reading.behind = false;
        reading.since = (!reading.incomplete).then(|| ts_ms(&mark)).flatten();
        let next = match &reading.mark {
            Some(mark) if is_after(mark, &started) => mark.clone(),
            _ => started,
        };
        reading.mark = Some(next.clone());
        next
    };
    keep_mark(deps, &next).await;
    Ok(())
}

/// The conversations the bot is in and the ones only the person is in, direct
/// messages first.
async fn places(deps: &Deps) -> Result<Vec<Place>, Error> {
    let cfg = deps.cfg().await;
    let mut places: Vec<Place> = Vec::new();
    let mut listed = true;
    for (types, kind) in [
        ("im", "im"),
        ("mpim", "mpim"),
        ("private_channel", "group"),
        ("public_channel", "channel"),
    ] {
        let mut bots = None;
        for (token, has) in [
            (slack::TokenKind::Bot, cfg.has_bot()),
            (slack::TokenKind::User, cfg.has_user()),
        ] {
            if !has {
                continue;
            }
            let params = json!({ "types": types, "exclude_archived": true, "limit": 200 });
            let found = pages(deps, token, "users.conversations", params, "channels").await?;
            let Some(found) = found else {
                listed = false;
                continue;
            };
            let ids: BTreeSet<String> = found
                .iter()
                .filter_map(|c| c["id"].as_str().map(str::to_string))
                .collect();
            if token == slack::TokenKind::Bot {
                bots = Some(ids.clone());
            }
            for channel in ids {
                if let Some(bots) = &bots {
                    let member = bots.contains(&channel);
                    deps.runtime.inbound.bot_is_in(&channel, member);
                    if member && token == slack::TokenKind::User {
                        continue;
                    }
                }
                places.push(Place {
                    channel,
                    kind,
                    token,
                    threads: BTreeSet::new(),
                });
            }
        }
    }
    for (channel, thread_ts) in threads(deps).await {
        match places.iter_mut().find(|place| place.channel == channel) {
            Some(place) => {
                place.threads.insert(thread_ts);
            }
            // An app that may not list them still knows where it was spoken to.
            None if !listed => places.push(Place {
                kind: if channel.starts_with('D') {
                    "im"
                } else {
                    "channel"
                },
                token: if cfg.has_user() {
                    slack::TokenKind::User
                } else {
                    slack::TokenKind::Bot
                },
                threads: BTreeSet::from([thread_ts]),
                channel,
            }),
            None => {}
        }
    }
    Ok(places)
}

/// The threads (channel, `thread_ts`) something may still be said in: the ones
/// reported, the ones of an open item and the ones of a session of the agent.
async fn threads(deps: &Deps) -> Vec<(String, String)> {
    let recent = now_ms() - THREAD_MS;
    let mut threads = Vec::new();
    for (key, value) in entries(deps, THREAD_KEY).await {
        if let Some((channel, Some(ts))) = key.strip_prefix(THREAD_KEY).and_then(parse_ref)
            && value.as_i64().is_none_or(|at| at > recent)
        {
            threads.push((channel.to_string(), ts.to_string()));
        }
    }
    let mut of = |place: Option<&str>| {
        if let Some((channel, ts)) = place.and_then(|place| place.rsplit_once(':'))
            && ts_ms(ts).is_some_and(|at| at > recent)
        {
            threads.push((channel.to_string(), ts.to_string()));
        }
    };
    for (key, _) in entries(deps, ITEM_KEY).await {
        of(key.strip_prefix(ITEM_KEY));
    }
    for (key, _) in entries(deps, SESSION_KEY).await {
        // `thread:<team>:<channel>:<ts>:session`
        let thread = key
            .strip_prefix(SESSION_KEY)
            .and_then(|key| key.strip_suffix(":session"));
        of(thread
            .and_then(|key| key.split_once(':'))
            .map(|(_team, place)| place));
    }
    threads
}

/// The worker's keys that start with `prefix`. Without them only what is new
/// in the conversations themselves is read.
pub(crate) async fn entries(deps: &Deps, prefix: &str) -> Vec<(String, Value)> {
    let mut all = Vec::new();
    let mut payload = json!({ "scope": STATE_SCOPE, "prefix": prefix, "limit": 500 });
    loop {
        let page = deps
            .iii
            .call(CallRequest {
                function_id: "state::entries".into(),
                payload: payload.clone(),
                action: None,
                timeout_ms: Some(deps.cfg().await.timeout_ms),
            })
            .await;
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                tracing::warn!(%error, "the threads this worker knows cannot be listed");
                skipped(deps);
                return all;
            }
        };
        for entry in page["entries"].as_array().into_iter().flatten() {
            if let Some(key) = entry["key"].as_str() {
                all.push((key.to_string(), entry["value"].clone()));
            }
        }
        match page["next_cursor"].as_str() {
            Some(cursor) => payload["cursor"] = json!(cursor),
            None => return all,
        }
    }
}

/// What was said in a conversation after `mark`, oldest first, each as the
/// event Slack would have sent.
async fn since(
    deps: &Deps,
    place: &Place,
    mark: &str,
) -> Result<Vec<(Event, MessageEvent)>, Error> {
    let channel = place.channel.as_str();
    let params = json!({ "channel": channel, "oldest": mark, "limit": 200 });
    let mut said = pages(
        deps,
        place.token,
        "conversations.history",
        params,
        "messages",
    )
    .await?
    .unwrap_or_default();
    let mut threads = place.threads.clone();
    threads.extend(
        said.iter()
            .filter(|m| m["reply_count"].as_u64().unwrap_or(0) > 0)
            .filter_map(|m| m["ts"].as_str().map(str::to_string)),
    );
    for thread_ts in threads {
        let params = json!({ "channel": channel, "ts": thread_ts, "oldest": mark, "limit": 200 });
        let replies = pages(
            deps,
            place.token,
            "conversations.replies",
            params,
            "messages",
        )
        .await?;
        said.extend(replies.unwrap_or_default());
    }
    let bot = deps.bot_user_id().await;
    let mut messages: BTreeMap<String, (Event, MessageEvent)> = BTreeMap::new();
    for value in said {
        let Ok(mut message) = serde_json::from_value::<MessageEvent>(value) else {
            continue;
        };
        // The first message of a thread comes with its replies, whatever its age.
        let Some(ts) = message.ts.clone().filter(|ts| is_after(ts, mark)) else {
            continue;
        };
        message.channel = Some(channel.to_string());
        message.channel_type = Some(place.kind.to_string());
        let text = message.text.as_deref().unwrap_or_default();
        let names_bot = bot
            .as_ref()
            .is_some_and(|bot| text.contains(&format!("<@{bot}>")));
        let event = if names_bot && !matches!(place.kind, "im" | "mpim") {
            Event::Mention
        } else {
            Event::Message
        };
        messages.insert(ts, (event, message));
    }
    Ok(messages.into_values().collect())
}

/// Every page of a list. `None` when this token may not read it, which leaves
/// the reading incomplete.
async fn pages(
    deps: &Deps,
    token: slack::TokenKind,
    method: &str,
    mut params: Value,
    list: &str,
) -> Result<Option<Vec<Value>>, Error> {
    let mut all = Vec::new();
    loop {
        let answer = match token {
            slack::TokenKind::Bot => slack::call(deps, method, params.clone()).await,
            slack::TokenKind::User => slack::call_user(deps, None, method, params.clone()).await,
        };
        let page = match answer {
            Ok(page) => page,
            Err(error) => {
                let text = error.to_string();
                if text.contains("ratelimited") || text.contains("HTTP 429") {
                    tokio::time::sleep(RATE_PAUSE).await;
                    continue;
                }
                // Slack refused: asking again changes nothing. No answer is another matter.
                let refused = text.contains(&format!("slack {method} failed: "));
                if !refused || text.contains(": HTTP 5") || text.contains("internal_error") {
                    return Err(error);
                }
                // The thread is gone: there is nothing to read in it.
                if !text.contains("thread_not_found") {
                    tracing::warn!(%error, "part of Slack's history cannot be read");
                    skipped(deps);
                }
                return Ok(None);
            }
        };
        all.extend(page[list].as_array().cloned().unwrap_or_default());
        match page["response_metadata"]["next_cursor"].as_str() {
            Some(cursor) if !cursor.is_empty() => params["cursor"] = json!(cursor),
            _ => return Ok(Some(all)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_written_and_compared_as_slack_does() {
        assert_eq!(ts_of(1_700_000_000_123), "1700000000.123000");
        assert_eq!(before("1700000000.000100"), "1700000000.000099");
        assert_eq!(before("1700000000.000000"), "1699999999.999999");
        assert!(is_after("1700000000.000100", &before("1700000000.000100")));
        assert!(is_after("1000000000.000000", "999999999.999999"));
        assert!(is_stale("1700000000.000100") && !is_stale(&ts_of(now_ms())));
    }
}
