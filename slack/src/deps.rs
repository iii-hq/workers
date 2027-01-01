use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use dashmap::{DashMap, DashSet};
use iii_sdk::IIIClient;
use reqwest::Client;
use serde::Serialize;
use tokio::sync::{Mutex, RwLock};

use crate::configuration::ConfigCell;
use crate::kv::Target;
use crate::secrets::{Fetch, SecretCache, bus_fetch};
use crate::usage::Asked;

pub const STATE_SCOPE: &str = "slack";

/// Cached Slack identity, discovered via `auth.test` at boot.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Identity {
    pub team: Option<String>,
    pub team_id: Option<String>,
    pub user_id: Option<String>,
    pub bot_id: Option<String>,
    pub url: Option<String>,
    pub enterprise_id: Option<String>,
}

/// One harness turn's replies in Slack: a message per transcript entry, the
/// current one streaming.
#[derive(Debug, Clone, Default)]
pub struct StreamState {
    pub channel: String,
    pub thread_ts: String,
    /// Recipient user — required (with `recipient_team_id`) when streaming into a
    /// channel; omitted for DMs.
    pub recipient_user_id: Option<String>,
    /// Recipient team — required alongside `recipient_user_id` for channel streams.
    pub recipient_team_id: Option<String>,
    /// Whether the target is a DM (no recipients sent).
    pub is_dm: bool,
    /// The transcript entry `ts`, `last_text` and `last_revision` are of: a turn
    /// can write several pieces of prose, each an entry of its own.
    pub entry_id: String,
    /// The turn's other entries, by id: their streams are closed.
    pub earlier: HashMap<String, SentEntry>,
    /// ts of the streaming message once `chat.startStream` has run.
    pub ts: Option<String>,
    /// Where in the entry's text the message `ts` begins (bytes): a long reply
    /// goes on in another message.
    pub start: usize,
    /// Full assistant text already sent, to compute the next append delta.
    pub last_text: String,
    /// Highest `message-updated` revision applied (drop older/stale revisions).
    pub last_revision: u64,
}

/// What a running turn is at, as its thread shows it.
#[derive(Debug, Clone)]
pub struct Step {
    /// The transcript entry that said so, and when it was written (epoch ms).
    pub entry_id: String,
    pub at: i64,
    pub words: String,
    pub since: Instant,
    /// Not shown: the turn waits for a person, or speaks.
    pub paused: bool,
    pub target: Target,
}

/// What reached Slack of an entry that is not the current one; `ts` only for a
/// message that can still be edited.
#[derive(Debug, Clone, Default)]
pub struct SentEntry {
    pub ts: Option<String>,
    pub start: usize,
    pub text: String,
    pub revision: u64,
}

/// A session's running turn.
#[derive(Debug, Clone, Default)]
pub struct RunningTurn {
    pub turn_id: String,
    /// Epoch ms.
    pub started_at: i64,
}

#[derive(Default)]
pub struct RuntimeState {
    /// session_id -> its running turn, as the harness announced it.
    pub turns: DashMap<String, RunningTurn>,
    /// session_id -> active stream.
    pub streams: DashMap<String, StreamState>,
    /// Per-session lock serializing the stream read-modify-write across awaits.
    pub stream_locks: DashMap<String, Arc<Mutex<()>>>,
    /// session_id -> the step its running turn is at.
    pub steps: DashMap<String, Step>,
    /// Held calls a click is deciding right now.
    pub deciding: DashSet<String>,
    /// turn_id -> the message that started it.
    pub asked: DashMap<String, Asked>,
    /// Held while the usage of a turn is added to its day.
    pub counting: Mutex<()>,
    /// Sessions asked for the reply their last turn ended without.
    pub asked_for_reply: DashSet<String>,
    /// Seen Slack `event_id`s -> first-seen time (retry dedupe, time-windowed).
    pub seen_events: DashMap<String, Instant>,
}

impl RuntimeState {
    /// Per-session mutex so concurrent `message-*`/finalize handlers cannot
    /// interleave the stream state (mirrors telegram-bot's entry locks).
    pub fn stream_lock(&self, session_id: &str) -> Arc<Mutex<()>> {
        self.stream_locks
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Drop a session's lock entry once nothing else can use it: only when the
    /// map still holds `lock` and the caller's `lock` is its only other handle.
    /// A revision that already took the lock, or waits for it, holds another
    /// handle, so the entry stays and every later revision still serializes on
    /// the same mutex. The check and the removal happen under the map's shard
    /// lock, which `stream_lock` also takes, so no new handle appears between.
    pub fn release_stream_lock(&self, session_id: &str, lock: &Arc<Mutex<()>>) {
        self.stream_locks.remove_if(session_id, |_, held| {
            Arc::ptr_eq(held, lock) && Arc::strong_count(held) == 2
        });
    }
}

#[derive(Clone)]
pub struct Deps {
    pub iii: Arc<IIIClient>,
    pub config: ConfigCell,
    pub http: Client,
    /// Follows no redirect, so a file download can check each hop's host before
    /// sending a token there.
    pub downloads: Client,
    pub identity: Arc<RwLock<Option<Identity>>>,
    /// Which bot `identity` belongs to (`ingress::BotKey`): a cached identity is
    /// kept through a failed `auth.test` only while it is still that bot's.
    pub identity_bot: Arc<Mutex<Option<[u8; 32]>>>,
    pub runtime: Arc<RuntimeState>,
    /// `http::on-request` observers that serve the bridge ingress routes
    /// (non-empty while the HTTP bridge is enabled). Held so they can be
    /// disposed on a config change.
    pub bridge_routes: Arc<Mutex<Vec<iii_sdk::ObserverHandle>>>,
    /// The Socket Mode loop and what it is connected for (Some while it runs).
    pub socket: Arc<Mutex<Option<crate::ingress::RunningSocket>>>,
    /// Serializes `ingress::apply`'s reconciliation, so an older apply cannot
    /// undo a newer one.
    pub ingress_apply: Arc<Mutex<()>>,
    /// Resolved `secret://` token fields, re-read on `secrets::on-changed`.
    pub secrets: Arc<SecretCache>,
    /// What `slack::on-message` has announced and which conversations it reads.
    pub messages: Arc<crate::messages::Messages>,
    /// The channels, threads and people chats follow.
    pub watches: Arc<crate::watches::Watches>,
}

impl Deps {
    /// Secret references resolve through `secrets::resolve` on the bus.
    pub fn new(iii: Arc<IIIClient>, config: ConfigCell) -> Self {
        let fetch = bus_fetch((*iii).clone());
        Self::with_secret_fetch(iii, config, fetch)
    }

    /// Secret references resolve through `fetch` (a stand-in in tests).
    pub fn with_secret_fetch(iii: Arc<IIIClient>, config: ConfigCell, fetch: Fetch) -> Self {
        Self {
            iii,
            config,
            http: Client::new(),
            downloads: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("a reqwest client with default TLS settings builds"),
            identity: Arc::new(RwLock::new(None)),
            identity_bot: Arc::new(Mutex::new(None)),
            runtime: Arc::new(RuntimeState::default()),
            bridge_routes: Arc::new(Mutex::new(Vec::new())),
            socket: Arc::new(Mutex::new(None)),
            ingress_apply: Arc::new(Mutex::new(())),
            secrets: Arc::new(SecretCache::new(fetch)),
            messages: Arc::default(),
            watches: Arc::default(),
        }
    }

    pub async fn cfg(&self) -> Arc<crate::config::WorkerConfig> {
        self.config.read().await.clone()
    }

    /// The value an optional token field stands for: `Ok(None)` when unset or
    /// blank, the literal, or the resolved `secret://` reference. `Err` names the
    /// field and the reason, never a value.
    pub async fn secret(
        &self,
        field: &str,
        configured: Option<&str>,
    ) -> Result<Option<String>, String> {
        match configured.filter(|v| !v.trim().is_empty()) {
            None => Ok(None),
            Some(value) => self.secrets.value(field, value).await.map(Some),
        }
    }

    /// The bot's own user id (to detect self-authored messages / mentions).
    pub async fn bot_user_id(&self) -> Option<String> {
        self.identity
            .read()
            .await
            .as_ref()
            .and_then(|i| i.user_id.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_lock_is_per_session() {
        let rt = RuntimeState::default();
        let a1 = rt.stream_lock("s1");
        let a2 = rt.stream_lock("s1");
        let b = rt.stream_lock("s2");
        // Same session -> same underlying mutex; different session -> different.
        assert!(Arc::ptr_eq(&a1, &a2));
        assert!(!Arc::ptr_eq(&a1, &b));
    }

    #[tokio::test]
    async fn a_lock_entry_is_released_only_when_no_one_else_holds_it() {
        let rt = RuntimeState::default();
        let mine = rt.stream_lock("s1");
        // Another revision has taken the same lock (it may be waiting on it).
        let theirs = rt.stream_lock("s1");
        rt.release_stream_lock("s1", &mine);
        assert!(
            Arc::ptr_eq(&rt.stream_lock("s1"), &theirs),
            "the entry stays while another revision holds it"
        );
        drop(theirs);
        rt.release_stream_lock("s1", &mine);
        assert!(rt.stream_locks.get("s1").is_none());
        // A stale handle does not remove a newer entry.
        let newer = rt.stream_lock("s1");
        rt.release_stream_lock("s1", &mine);
        assert!(Arc::ptr_eq(&rt.stream_lock("s1"), &newer));
    }

    #[tokio::test]
    async fn stream_lock_serializes_same_session() {
        let rt = RuntimeState::default();
        let lock = rt.stream_lock("s1");
        let held = lock.lock().await;
        // A second acquisition of the same session lock cannot proceed while held.
        assert!(rt.stream_lock("s1").try_lock().is_err());
        drop(held);
        // A different session is independent.
        assert!(rt.stream_lock("s2").try_lock().is_ok());
    }
}
