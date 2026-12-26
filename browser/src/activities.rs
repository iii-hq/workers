//! The activity provider `browser` (kind `browser.session`): every tab of
//! the interactive browser is an activity for the local control plane
//! (ARCHITECTURE §3.5). Scraping sessions (`browser::session-*`, the
//! scrapling registry) are not: they belong to one short call (§10, D20).
//!
//! What a record holds, and never more (C8): the page **title** as the name
//! (never the URL; a title that is only an address is replaced by a generic
//! name), the local **ports** the page's address targets when it is
//! `localhost` or `127.0.0.1` (the numbers, not the address), whether the
//! tab is awake, and the Execution Context of whoever opened it.
//!
//! `running` is an open tab (awake or asleep: `reason = "asleep"` while no
//! page is open), `stopped` a closed one. The one action is `close`
//! (`browser::sessions::stop`). Every change is published after the tab
//! itself changed; a change that alters no field of the record sends nothing.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, DesiredState, Handlers, Health, KindManifest,
    ObservedState, ProviderManifest, ProviderRuntime, SnapshotPage, now_ms,
};
use iii_sdk::IIIClient;
use url::Url;

use crate::session::{Sessions, Tab};

pub const PROVIDER: &str = "browser";
pub const KIND: &str = "browser.session";
pub const LABEL: &str = "Browser session";

/// Closed tabs kept for snapshots (a control plane that was away asks for
/// what ended since it last looked).
const CLOSED_KEPT: usize = 200;
/// Longest name: a title longer than this is cut.
const NAME_MAX: usize = 80;

/// The name a tab shows. The page's title when it says something; else a
/// generic name. Never the URL: a page without a title reports its address
/// as the title, and a private tab's title is not kept at all.
pub fn name_of(tab: &Tab) -> String {
    if tab.incognito {
        return "Private tab".into();
    }
    let title = tab.title();
    let title = title.trim();
    if title.is_empty() || looks_like_address(title, &tab.url()) {
        return "Browser tab".into();
    }
    truncate_name(title)
}

fn truncate_name(title: &str) -> String {
    let mut name: String = title.chars().take(NAME_MAX).collect();
    if name.len() < title.len() {
        name.push('…');
    }
    name
}

/// Whether `title` is just the page's address (or part of it): what
/// Chromium reports for a page with no `<title>`.
fn looks_like_address(title: &str, url: &str) -> bool {
    let title = title.to_ascii_lowercase();
    if title.contains("://") {
        return true;
    }
    let bare = |s: &str| {
        let s = s.to_ascii_lowercase();
        s.split_once("://")
            .map_or(s.clone(), |(_, rest)| rest.to_string())
    };
    let url = bare(url);
    !url.is_empty() && (url.starts_with(&title) || title.starts_with(&url))
}

/// The local port the page's address targets: only for `localhost` and
/// `127.0.0.1`, only the number (the scheme's default when the address has
/// none). Anything else, and anything that is not http(s), has none.
pub fn local_ports(url: &str) -> Vec<u16> {
    let Ok(url) = Url::parse(url) else {
        return Vec::new();
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Vec::new();
    }
    match url.host_str() {
        Some("localhost" | "127.0.0.1") => url.port_or_known_default().into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The record of an open tab. `awake`: a page is open.
pub fn record_of(namespace: &str, tab: &Tab, awake: bool) -> ActivityRecord {
    let mut record = ActivityRecord::new(namespace, PROVIDER, KIND, &tab.id, name_of(tab));
    record.label = LABEL.into();
    record.created_at = tab.created_ms;
    record.started_at = Some(tab.created_ms);
    record.last_seen_at = tab.last_used_ms().max(tab.created_ms);
    record.health = Health::Healthy;
    record.reason = (!awake).then(|| "asleep".to_string());
    record.capabilities = vec!["close".into()];
    record.local_port_targets = local_ports(&tab.url());
    if let Some(context) = &tab.activity_context {
        record.parent_id = context.activity_id.clone();
        record.root_id = context
            .root_activity_id
            .clone()
            .or_else(|| context.activity_id.clone());
        record.context = context.record_context();
    }
    record
}

/// The fields that make a new event worth sending.
fn same(a: &ActivityRecord, b: &ActivityRecord) -> bool {
    a.name == b.name
        && a.observed_state == b.observed_state
        && a.reason == b.reason
        && a.local_port_targets == b.local_port_targets
}

struct Published {
    /// The last record sent for each tab, by id (open and closed).
    records: BTreeMap<String, ActivityRecord>,
}

/// The provider: registered once, it follows the tabs of one `Sessions`.
pub struct Provider {
    runtime: ProviderRuntime,
    namespace: String,
    /// Weak: `Sessions` owns the provider.
    sessions: Weak<Sessions>,
    /// Held while a record is built and sent, so events leave in the order
    /// the tabs changed.
    published: tokio::sync::Mutex<Published>,
}

impl Provider {
    /// A tab changed (it opened, woke, slept, was retitled or navigated).
    pub async fn upsert(&self, tab: &Tab, awake: bool) {
        let mut published = self.published.lock().await;
        let mut record = record_of(&self.namespace, tab, awake);
        if let Some(previous) = published.records.get(&tab.id) {
            // A closed tab stays closed: a late event of its page changes nothing.
            if previous.observed_state.is_terminal() || same(previous, &record) {
                return;
            }
        }
        record.revision = self.runtime.emit_upsert(record.clone()).await;
        record.instance_id = self.runtime.instance_id().to_string();
        published.records.insert(tab.id.clone(), record);
    }

    /// The tab was closed (`reason`: `stopped`, `expired`, `idle`, `crashed`).
    pub async fn closed(&self, tab: &Tab, reason: &str) {
        let mut published = self.published.lock().await;
        let mut record = record_of(&self.namespace, tab, false);
        record.observed_state = ObservedState::Stopped;
        record.desired_state = DesiredState::Stopped;
        record.health = Health::Unknown;
        record.reason = Some(reason.to_string());
        record.capabilities.clear();
        record.finished_at = Some(now_ms());
        record.last_seen_at = now_ms();
        record.revision = self.runtime.emit_upsert(record.clone()).await;
        record.instance_id = self.runtime.instance_id().to_string();
        published.records.insert(tab.id.clone(), record);
        prune(&mut published.records);
    }

    async fn snapshot(&self, since_ms: Option<i64>) -> SnapshotPage {
        let published = self.published.lock().await;
        let mut activities = Vec::new();
        if let Some(sessions) = self.sessions.upgrade() {
            for tab in sessions.list_tabs() {
                let mut record = record_of(&self.namespace, &tab, sessions.get(&tab.id).is_some());
                record.instance_id = self.runtime.instance_id().to_string();
                record.revision = published
                    .records
                    .get(&tab.id)
                    .map_or(0, |known| known.revision);
                activities.push(record);
            }
        }
        let since = since_ms.unwrap_or(i64::MAX);
        activities.extend(
            published
                .records
                .values()
                .filter(|r| r.observed_state.is_terminal())
                .filter(|r| r.finished_at.is_some_and(|at| at > since))
                .cloned(),
        );
        SnapshotPage {
            activities,
            attention: Vec::new(),
            cursor: None,
        }
    }
}

/// Forgets the oldest closed tabs beyond [`CLOSED_KEPT`].
fn prune(records: &mut BTreeMap<String, ActivityRecord>) {
    let mut closed: Vec<(i64, String)> = records
        .values()
        .filter(|r| r.observed_state.is_terminal())
        .map(|r| (r.finished_at.unwrap_or_default(), r.external_id.clone()))
        .collect();
    let excess = closed.len().saturating_sub(CLOSED_KEPT);
    closed.sort();
    for (_, id) in closed.into_iter().take(excess) {
        records.remove(&id);
    }
}

/// The manifest: one kind, one action.
pub fn manifest() -> ProviderManifest {
    ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION"))
        .kind(KindManifest::new(KIND, LABEL).capabilities(["close"]))
}

/// Registers `browser::activities::*` and gives `sessions` the provider.
pub fn register(iii: &IIIClient, sessions: &Arc<Sessions>) -> Arc<Provider> {
    let namespace = iii.namespace().unwrap_or_else(|| "default".to_string());

    // The runtime's handlers need the provider (for the snapshot) and the
    // provider owns the runtime: the handlers read it through a cell set once
    // the provider exists.
    let cell: Arc<std::sync::OnceLock<Weak<Provider>>> = Arc::default();
    let snapshot_cell = cell.clone();
    let command_sessions = sessions.clone();
    let handlers = Handlers::new(move |request: iii_activity::SnapshotRequest| {
        let provider = snapshot_cell.get().and_then(Weak::upgrade);
        async move {
            Ok(match provider {
                Some(provider) => provider.snapshot(request.since_ms).await,
                None => SnapshotPage::default(),
            })
        }
    })
    .command(move |request: CommandRequest| {
        let sessions = command_sessions.clone();
        async move { Ok(command(&sessions, &request).await) }
    });
    let runtime = ProviderRuntime::register(iii, manifest(), handlers);
    let provider = Arc::new(Provider {
        runtime,
        namespace,
        sessions: Arc::downgrade(sessions),
        published: tokio::sync::Mutex::new(Published {
            records: BTreeMap::new(),
        }),
    });
    let _ = cell.set(Arc::downgrade(&provider));
    sessions.set_activities(provider.clone());
    provider
}

async fn command(sessions: &Arc<Sessions>, request: &CommandRequest) -> CommandResponse {
    if request.action != "close" {
        return CommandResponse::refused(
            "unsupported_action",
            "a browser session can only be closed",
        );
    }
    if sessions.stop(&request.external_id, "stopped").await {
        CommandResponse::completed()
    } else {
        CommandResponse::refused("not_found", "this browser session is already closed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerConfig;
    use crate::events::Emitter;
    use iii_activity::{ExecutionContext, ProviderEvent};
    use iii_sdk::{InitOptions, register_worker};

    const SENTINEL: &str = "SENTINEL-4f1c9a";

    fn tab(url: &str, title: &str) -> Tab {
        Tab::for_test("b3", url, title)
    }

    #[test]
    fn the_name_is_the_page_title_and_never_the_address() {
        assert_eq!(name_of(&tab("https://a.test/x", "Inbox (3)")), "Inbox (3)");
        assert_eq!(name_of(&tab("https://a.test/x", "")), "Browser tab");
        assert_eq!(name_of(&tab("about:blank", "")), "Browser tab");
        // A page without a <title> is titled with its address.
        let url = format!("http://localhost:3000/app?token={SENTINEL}#{SENTINEL}");
        for title in [
            format!("localhost:3000/app?token={SENTINEL}#{SENTINEL}"),
            format!("localhost:3000/app?token={SENTINEL}"),
            "localhost:3000/app?tok".to_string(),
            url.clone(),
        ] {
            let name = name_of(&tab(&url, &title));
            assert_eq!(name, "Browser tab", "{title}");
        }
        let long = "x".repeat(300);
        assert_eq!(
            name_of(&tab("https://a.test/", &long)).chars().count(),
            NAME_MAX + 1
        );
        let mut private = tab("https://a.test/", "Bank statement");
        private.incognito = true;
        assert_eq!(name_of(&private), "Private tab");
    }

    #[test]
    fn only_a_local_address_has_a_port_and_only_the_number_is_kept() {
        assert_eq!(local_ports("http://localhost:5173/a?b=1#c"), [5173]);
        assert_eq!(local_ports("https://127.0.0.1:8443/"), [8443]);
        assert_eq!(local_ports("http://localhost/"), [80]);
        assert!(local_ports("https://example.com:3000/").is_empty());
        assert!(local_ports("http://192.168.1.5:3000/").is_empty());
        assert!(local_ports("http://localhost.evil.test:3000/").is_empty());
        assert!(local_ports("about:blank").is_empty());
        assert!(local_ports("file:///etc/passwd").is_empty());
        assert!(local_ports("").is_empty());
    }

    #[test]
    fn a_url_with_a_sentinel_never_reaches_a_record_or_an_event() {
        let url = format!("http://localhost:3000/p/{SENTINEL}?q={SENTINEL}#{SENTINEL}");
        let mut tab = tab(&url, &format!("localhost:3000/p/{SENTINEL}?q={SENTINEL}"));
        tab.activity_context = Some(ExecutionContext {
            activity_id: Some("default:harness:agent.session:s_1".into()),
            session_id: Some("s_1".into()),
            ..ExecutionContext::default()
        });
        for awake in [true, false] {
            let record = record_of("default", &tab, awake);
            let event = ProviderEvent {
                instance_id: "i".into(),
                instance_started_at: 1,
                seq: 1,
                at: 1,
                op: iii_activity::EventOp::Upsert,
                activity: Some(record.clone()),
                activity_id: None,
                attention: None,
                attention_id: None,
            };
            let json = serde_json::to_string(&event).unwrap();
            assert!(!json.contains(SENTINEL), "{json}");
            assert!(!json.contains("localhost"), "{json}");
            assert_eq!(record.local_port_targets, [3000]);
        }
    }

    #[test]
    fn an_open_tab_is_a_running_activity_with_one_action() {
        let mut tab = tab("https://a.test/", "Docs");
        tab.created_ms = 1_700_000_000_000;
        tab.activity_context = Some(ExecutionContext {
            activity_id: Some("default:harness:agent.session:s_1".into()),
            root_activity_id: Some("default:harness:agent.session:s_0".into()),
            session_id: Some("s_1".into()),
            project_id: Some("prj_1".into()),
            ..ExecutionContext::default()
        });
        let record = record_of("default", &tab, true);
        assert_eq!(record.id, "default:browser:browser.session:b3");
        assert_eq!(record.kind, KIND);
        assert_eq!(record.label, LABEL);
        assert_eq!(record.observed_state, ObservedState::Running);
        assert_eq!(record.capabilities, ["close"]);
        assert_eq!(record.reason, None);
        assert_eq!(
            record.parent_id.as_deref(),
            Some("default:harness:agent.session:s_1")
        );
        assert_eq!(
            record.root_id.as_deref(),
            Some("default:harness:agent.session:s_0")
        );
        assert_eq!(record.context.session_id.as_deref(), Some("s_1"));
        assert_eq!(record.context.project_id.as_deref(), Some("prj_1"));
        assert!(record.attributes.is_empty() && record.process.is_none());
        let asleep = record_of("default", &tab, false);
        assert_eq!(asleep.reason.as_deref(), Some("asleep"));
        assert_eq!(asleep.observed_state, ObservedState::Running);
        // No context: no parent, and the control plane decides the owner.
        let alone = record_of("default", &self::tab("https://a.test/", "A"), true);
        assert!(alone.parent_id.is_none() && alone.root_id.is_none() && alone.owner.is_none());
    }

    #[test]
    fn the_manifest_has_one_kind_with_close() {
        let m = manifest();
        assert_eq!((m.provider.as_str(), m.kinds.len()), ("browser", 1));
        assert_eq!(m.kinds[0].kind, "browser.session");
        assert_eq!(m.kinds[0].capabilities, ["close"]);
        assert!(m.kinds[0].attributes.is_empty() && !m.kinds[0].process);
    }

    fn offline() -> Arc<IIIClient> {
        Arc::new(register_worker("ws://127.0.0.1:1", InitOptions::default()))
    }

    /// A browser registry over a data dir whose `tabs.json` holds two tabs.
    fn registry(dir: &std::path::Path) -> (Arc<IIIClient>, Arc<Sessions>) {
        let tabs = serde_json::json!({
            "next_slot": 2,
            "tabs": [
                { "id": "b1", "url": "http://localhost:4010/x?k=SENTINEL", "title": "Dev server",
                  "created_ms": 1,
                  "activity_context": { "activity_id": "default:harness:agent.session:s_9" } },
                { "id": "b2", "url": "https://example.com/", "title": "", "created_ms": 2 }
            ]
        });
        std::fs::write(dir.join("tabs.json"), tabs.to_string()).unwrap();
        let config = WorkerConfig {
            data_dir: dir.to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        let iii = offline();
        let sessions = Sessions::new(
            config.into_shared(),
            Arc::new(Emitter::for_iii(iii.clone())),
            iii.clone(),
        );
        (iii, sessions)
    }

    #[tokio::test]
    async fn the_snapshot_lists_the_restored_tabs_and_what_closed_since() {
        let dir = std::env::temp_dir().join(format!("browser-activities-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (iii, sessions) = registry(&dir);
        let provider = register(&iii, &sessions);

        let page = provider.snapshot(None).await;
        let ids: Vec<&str> = page
            .activities
            .iter()
            .map(|r| r.external_id.as_str())
            .collect();
        assert_eq!(ids, ["b1", "b2"]);
        assert_eq!(page.activities[0].name, "Dev server");
        assert_eq!(page.activities[0].local_port_targets, [4010]);
        assert_eq!(page.activities[0].reason.as_deref(), Some("asleep"));
        assert_eq!(
            page.activities[0].parent_id.as_deref(),
            Some("default:harness:agent.session:s_9")
        );
        assert_eq!(page.activities[1].name, "Browser tab");
        assert!(!serde_json::to_string(&page).unwrap().contains("SENTINEL"));

        // A change that alters no field sends nothing; a real one advances seq.
        let tab = sessions.tab("b1").unwrap();
        provider.upsert(&tab, false).await;
        let after_first = provider.runtime.seq();
        provider.upsert(&tab, false).await;
        assert_eq!(provider.runtime.seq(), after_first, "nothing changed");
        tab.retitle("Dev server (2)");
        provider.upsert(&tab, false).await;
        assert_eq!(provider.runtime.seq(), after_first + 1);

        // Closing: the tab leaves the registry and shows as stopped, once.
        provider.closed(&tab, "expired").await;
        let page = provider.snapshot(Some(0)).await;
        let closed = page
            .activities
            .iter()
            .find(|r| r.external_id == "b1" && r.observed_state == ObservedState::Stopped)
            .expect("the closed tab");
        assert_eq!(closed.reason.as_deref(), Some("expired"));
        assert!(closed.capabilities.is_empty() && closed.finished_at.is_some());
        let later = provider.snapshot(Some(i64::MAX - 1)).await;
        assert!(
            later
                .activities
                .iter()
                .all(|r| r.observed_state != ObservedState::Stopped)
        );
        // A late event of the closed page changes nothing.
        let seq = provider.runtime.seq();
        provider.upsert(&tab, true).await;
        assert_eq!(provider.runtime.seq(), seq);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn close_stops_the_tab_and_a_closed_one_is_refused() {
        let dir =
            std::env::temp_dir().join(format!("browser-activities-cmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (iii, sessions) = registry(&dir);
        let provider = register(&iii, &sessions);
        let request = |external_id: &str, action: &str| CommandRequest {
            command_id: "c1".into(),
            activity_id: format!("default:browser:browser.session:{external_id}"),
            external_id: external_id.into(),
            kind: KIND.into(),
            action: action.into(),
            args: serde_json::Value::Null,
            keep_external_ids: Vec::new(),
            lease_id: None,
            authority: iii_activity::Authority::local_user(),
        };
        let response = command(&sessions, &request("b2", "pause")).await;
        assert_eq!(response.reason.as_deref(), Some("unsupported_action"));
        assert!(sessions.tab("b2").is_some());
        let response = command(&sessions, &request("b2", "close")).await;
        assert_eq!(response, CommandResponse::completed());
        assert!(sessions.tab("b2").is_none());
        let page = provider.snapshot(Some(0)).await;
        assert!(page.activities.iter().any(|r| r.external_id == "b2"
            && r.observed_state == ObservedState::Stopped
            && r.reason.as_deref() == Some("stopped")));
        let response = command(&sessions, &request("b2", "close")).await;
        assert_eq!(response.reason.as_deref(), Some("not_found"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
