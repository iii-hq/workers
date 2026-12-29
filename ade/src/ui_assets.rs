//! Injectable console UI — the `ade::ui::*` functions and asset registry.
//!
//! Implements the injection protocol from
//! `iii/tech-specs/2026-07-17-injectable-ui/injection-protocol.md` with two
//! private functions this worker hosts:
//!
//! - **`ade::ui::asset`**: a worker ships one asset by observing it with
//!   args `{ kind: "script" | "style" | "module", path }` and its *content
//!   function* as the target. Once the observer is active, the ADE worker calls
//!   the function with `{ path }` for that observer alone (metadata
//!   `for_observer`); the function's deliver hook calls the content function
//!   through the observer and answers with what it returns, which the ADE worker
//!   stores. Modules are served like scripts but the SPA loader never imports
//!   them at mount — pages pull them on demand via `host.importModule`.
//! - **`ade::ui::on-assets-changed`**: console tabs observe it. Each new
//!   observer gets one call of its own once it is active,
//!   `{ op: "sync", assets }` (metadata `for_observer`), and every later
//!   change is one call of the function with `{ op: "set", asset }` or
//!   `{ op: "delete", path }`. iii delivers each to the tabs it is for like
//!   every call, so a tab receives every event in one shape.
//!
//! "Same path ⇒ override" is console-worker policy: a path-keyed
//! last-writer-wins registry. A later observer of a path supersedes the
//! earlier one, which is late-rejected with `UI_ASSET_SUPERSEDED`, so at most
//! one asset observer per path stays active in steady state.
//!
//! The SDK runs observer hooks one at a time per function, and these are two
//! functions, so every added and removed observer of both — and the
//! per-worker toggles — drains through one single-consumer queue in the
//! order the hooks saw them: an asset commit and a tab's `sync` are
//! mutually ordered. The hooks return at once; the queue waits for each
//! observer to be accepted before it makes the call for it.
//!
//! An observer whose worker disconnects is withdrawn (its removed hook runs:
//! the asset is deleted) and announced again when the worker reattaches (its
//! added hook runs: the content is fetched again, or the tab gets a new
//! `sync`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{Call, CallRequest, IIIClient, ObserveRejection, Observer, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};

use crate::allowed_workers::{AllowedWorkers, Registrant};
use crate::for_observer;

/// The asset function: one observer per asset; the console calls it once per
/// observer to fetch the asset's content.
pub const ASSET_FN: &str = "ade::ui::asset";
/// The tabs' live feed of asset changes.
pub const ON_ASSETS_CHANGED_FN: &str = "ade::ui::on-assets-changed";

/// Late rejection of an asset observer a later observer of its path replaced.
pub const CODE_SUPERSEDED: &str = "UI_ASSET_SUPERSEDED";
/// Late rejection of an asset observer whose content could not be fetched.
pub const CODE_FETCH_FAILED: &str = "UI_ASSET_FETCH_FAILED";
/// Late rejection of an asset observer whose content is over the size cap.
pub const CODE_TOO_LARGE: &str = "UI_ASSET_TOO_LARGE";
/// Late rejection of an asset observer whose worker is not on the list of
/// allowed workers. It never reaches the registry, so it replaces nothing.
pub const CODE_NOT_ALLOWED: &str = "UI_ASSET_NOT_ALLOWED";
/// Rejection of an asset observer whose args name an invalid path.
const CODE_INVALID_ARGS: &str = "INVALID_ARGS";

/// The connection id the engine gives for an observer of its own.
const ENGINE_OWNED: &str = "00000000-0000-0000-0000-000000000000";

/// Max bytes per fetched asset. Multi-MiB assets are a bundling smell; the
/// cap keeps a misbehaving worker from ballooning ADE worker memory.
const MAX_ASSET_BYTES: usize = 8 * 1024 * 1024;

/// Content-fetch budget per asset: 2 attempts × 3s + 250ms backoff ≈ 6.5s
/// worst case. The fetch runs inside the serialized queue, so the budget
/// bounds how long one slow worker holds up every later asset.
const FETCH_ATTEMPTS: u32 = 2;
const FETCH_TIMEOUT_MS: u64 = 3_000;
const FETCH_BACKOFF_MS: u64 = 250;
/// What the console's call of `ade::ui::asset` allows its deliver hook
/// beyond the content function's own budget, so the content function's
/// timeout is the one that answers.
const FETCH_HOOK_MARGIN_MS: u64 = 500;
/// Budget of a tab's `sync` call: it runs in the queue too.
const SYNC_TIMEOUT_MS: u64 = 5_000;

/// Args of a `ade::ui::asset` observer (`additionalProperties` refused).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetArgs {
    /// `script` (imported at mount), `style` (mounted as a `<link>`) or
    /// `module` (served, imported on demand with `host.importModule`).
    pub kind: AssetKind,
    /// Asset identity. Convention: `<worker>/<name>.<ext>`. A later observer
    /// of the same path supersedes this one.
    pub path: String,
}

/// Asset kind, as it travels in the observer's args, the events and the
/// manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    Script,
    Style,
    Module,
}

impl AssetKind {
    pub fn content_type(self) -> &'static str {
        match self {
            AssetKind::Script | AssetKind::Module => "text/javascript; charset=utf-8",
            AssetKind::Style => "text/css; charset=utf-8",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            AssetKind::Script | AssetKind::Module => ".js",
            AssetKind::Style => ".css",
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            AssetKind::Script => "script",
            AssetKind::Style => "style",
            AssetKind::Module => "module",
        }
    }
}

/// One served asset, as the events name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetRef {
    pub path: String,
    pub kind: AssetKind,
    /// First 16 hex chars of sha256(content).
    pub hash: String,
}

/// The event `ade::ui::on-assets-changed` is called with, and what its
/// observers receive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum UiAssetsEvent {
    /// The whole served set, in a call for one new observer.
    Sync { assets: Vec<AssetRef> },
    /// An asset was added, or its content changed.
    Set { asset: AssetRef },
    /// An asset is no longer served.
    Delete { path: String },
}

#[derive(Debug, Clone)]
pub struct Asset {
    /// The `ade::ui::asset` observer that ships it.
    pub observer_id: String,
    pub kind: AssetKind,
    /// First 16 hex chars of sha256(content) — the version that travels in
    /// events, the manifest, and `?v=` cache busting.
    pub hash: String,
    pub content: String,
    pub content_type: String,
    /// Style-lint findings (warn-only). Empty for scripts, modules, and clean
    /// styles.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ManifestAsset {
    pub path: String,
    pub kind: AssetKind,
    pub hash: String,
    /// Best-effort registrant attribution. Not resolved in this build —
    /// always `null` (the `<worker>/` path prefix is the human-readable
    /// attribution).
    pub worker: Option<String>,
    pub warnings: Vec<String>,
}

/// Per-worker summary in the manifest: every worker with at least one
/// *registered* asset — including workers currently toggled off, whose
/// assets are held but not served/announced.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ManifestWorker {
    /// Worker name — the first segment of its asset paths.
    pub worker: String,
    /// `false` while the worker is in the console configuration's
    /// `injectableUi.disabledWorkers` list.
    pub enabled: bool,
    /// Number of registered assets (served only while enabled).
    pub assets: usize,
    /// Why this console doesn't load the worker's assets: it is not on the
    /// list the console was started with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// The scope a path belongs to — its first segment, by the authoring
/// convention the registering worker's name.
fn worker_of(path: &str) -> &str {
    path.split('/').next().unwrap_or(path)
}

/// The ADE worker's own injected UI ships the form that flips these toggles —
/// letting it disable itself would lock the operator out of the UI that
/// re-enables workers. Guarded here (the enforcement point), not just in
/// the form.
const UNDISABLEABLE_WORKER: &str = "console";

#[derive(Default)]
struct RegistryInner {
    /// path → asset (content pinned to the advertised hash).
    by_path: HashMap<String, Asset>,
    /// asset observer id → path. A removed observer carries only its id
    /// here, hence the second key.
    by_id: HashMap<String, String>,
    /// Workers whose assets are held but not served, announced, or listed
    /// (the per-worker injectable-UI toggle, from the console configuration
    /// entry). Observers are still accepted while disabled so a toggle back
    /// on restores the UI without worker restarts.
    disabled_workers: HashSet<String>,
    /// Workers the list of allowed workers kept out, and why, by the name the
    /// engine has for them. For the settings page only.
    refused: HashMap<String, String>,
    /// The list itself, as it was written.
    allowed: Option<Vec<String>>,
}

impl RegistryInner {
    fn is_enabled(&self, path: &str) -> bool {
        !self.disabled_workers.contains(worker_of(path))
    }

    /// The served set, as a `sync` names it.
    fn served(&self) -> Vec<AssetRef> {
        let mut assets: Vec<AssetRef> = self
            .by_path
            .iter()
            .filter(|(path, _)| self.is_enabled(path))
            .map(|(path, a)| AssetRef {
                path: path.clone(),
                kind: a.kind,
                hash: a.hash.clone(),
            })
            .collect();
        assets.sort_by(|a, b| a.path.cmp(&b.path));
        assets
    }
}

/// In-memory asset registry. Rebuilt from the observers the engine announces
/// again on ADE worker restart; deliberately not persisted.
#[derive(Default)]
pub struct UiRegistry {
    inner: Mutex<RegistryInner>,
}

impl UiRegistry {
    /// Bytes + headers for `GET /ui/<path>`. Disabled workers' assets are
    /// held but not served.
    pub fn serve(&self, path: &str) -> Option<(String, String, String)> {
        let inner = self.lock();
        if !inner.is_enabled(path) {
            return None;
        }
        let asset = inner.by_path.get(path)?;
        Some((
            asset.content.clone(),
            asset.content_type.clone(),
            asset.hash.clone(),
        ))
    }

    /// The loadable set — disabled workers' assets are excluded, exactly
    /// like the `sync` sent to observing tabs.
    pub fn manifest(&self) -> Vec<ManifestAsset> {
        let inner = self.lock();
        let mut assets: Vec<ManifestAsset> = inner
            .by_path
            .iter()
            .filter(|(path, _)| inner.is_enabled(path))
            .map(|(path, a)| ManifestAsset {
                path: path.clone(),
                kind: a.kind,
                hash: a.hash.clone(),
                worker: None,
                warnings: a.warnings.clone(),
            })
            .collect();
        assets.sort_by(|a, b| a.path.cmp(&b.path));
        assets
    }

    /// Per-worker view for the manifest and the injectable-UI toggle form:
    /// every worker with a registered asset (enabled or not), plus disabled
    /// workers with nothing registered right now (their toggle must stay
    /// visible so they can be re-enabled).
    pub fn workers(&self) -> Vec<ManifestWorker> {
        let inner = self.lock();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for path in inner.by_path.keys() {
            *counts.entry(worker_of(path)).or_default() += 1;
        }
        let mut workers: Vec<ManifestWorker> = counts
            .iter()
            .map(|(worker, count)| ManifestWorker {
                worker: (*worker).to_string(),
                enabled: !inner.disabled_workers.contains(*worker),
                assets: *count,
                refused: inner.refused.get(*worker).cloned(),
            })
            .collect();
        for disabled in &inner.disabled_workers {
            if !counts.contains_key(disabled.as_str()) {
                workers.push(ManifestWorker {
                    worker: disabled.clone(),
                    enabled: false,
                    assets: 0,
                    refused: inner.refused.get(disabled).cloned(),
                });
            }
        }
        for (worker, reason) in &inner.refused {
            if !workers.iter().any(|row| row.worker == *worker) {
                workers.push(ManifestWorker {
                    worker: worker.clone(),
                    enabled: true,
                    assets: 0,
                    refused: Some(reason.clone()),
                });
            }
        }
        workers.sort_by(|a, b| a.worker.cmp(&b.worker));
        workers
    }

    /// The workers whose assets are loaded, when only some are.
    pub fn allowed_workers(&self) -> Option<Vec<String>> {
        self.lock().allowed.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RegistryInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// What the queue consumer needs from the bus, abstracted so the override
/// algorithm is unit-testable without an engine (the state worker's
/// `Invoker` precedent). Observers are named by id: the bus holds them.
#[async_trait]
pub trait UiBus: Send + Sync + 'static {
    /// Resolves `true` once the observer is accepted (active), `false` when
    /// it was rejected or removed first.
    async fn accepted(&self, observer_id: &str) -> bool;
    /// The worker that made the observer, asked of the engine right now.
    async fn registrant(&self, observer_id: &str) -> Result<Registrant, String>;
    /// Call `ade::ui::asset` with `{path}` for one asset observer; its
    /// deliver hook calls the observer's target (the worker's content
    /// function) and answers `{content, content_type?}`.
    async fn fetch_content(&self, observer_id: &str, path: &str) -> Result<FetchedContent, String>;
    /// Call `ade::ui::on-assets-changed` with an event for one tab's
    /// observer alone (metadata `for_observer`).
    async fn publish_for(&self, observer_id: &str, event: UiAssetsEvent);
    /// Call `ade::ui::on-assets-changed` with an event, which iii
    /// delivers to every tab observing it.
    async fn publish(&self, event: UiAssetsEvent);
    /// Late-reject an asset observer: it stops being active, and its
    /// removed hook runs.
    fn reject(&self, observer_id: &str, code: &str, message: &str);
}

#[derive(Debug, Clone)]
pub struct FetchedContent {
    pub content: String,
    pub content_type: Option<String>,
}

/// The observers of both functions the hooks handed over, by id.
#[derive(Default)]
struct Observers(Mutex<HashMap<String, Observer>>);

impl Observers {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Observer>> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn get(&self, id: &str) -> Option<Observer> {
        self.lock().get(id).cloned()
    }
}

struct SdkBus {
    iii: Arc<IIIClient>,
    observers: Arc<Observers>,
}

impl SdkBus {
    /// Asks the engine about an observer or the worker behind it.
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(FETCH_TIMEOUT_MS),
        };
        let answer = self.iii.call(request).await;
        answer.map_err(|error| format!("the engine did not say whose it is: {error}"))
    }
}

#[async_trait]
impl UiBus for SdkBus {
    async fn accepted(&self, observer_id: &str) -> bool {
        match self.observers.get(observer_id) {
            Some(obs) => obs.accepted().await.is_ok(),
            None => false,
        }
    }

    async fn registrant(&self, observer_id: &str) -> Result<Registrant, String> {
        let observer = self
            .ask("engine::observers::get", json!({ "id": observer_id }))
            .await?;
        let connection = observer["worker"]["worker_id"].as_str().unwrap_or_default();
        let listed = self.ask("engine::workers::list", json!({})).await?;
        // By connection: a name can stand there more than once.
        let worker = listed["workers"]
            .as_array()
            .and_then(|workers| workers.iter().find(|worker| worker["id"] == connection));
        let text = |value: &Value| value.as_str().map(str::to_string);
        let own_namespace = self.iii.namespace();
        let own_namespace = own_namespace.as_deref().unwrap_or("default");
        match worker {
            Some(worker) => Ok(Registrant {
                name: text(&worker["name"]).ok_or("its worker has no name")?,
                version: text(&worker["version"]),
                same_namespace: worker["namespace"] == own_namespace,
            }),
            // One the engine made itself, for a page of its own.
            None if connection == ENGINE_OWNED => Ok(Registrant {
                name: text(&observer["worker"]["worker_name"]).ok_or("its worker has no name")?,
                version: None,
                same_namespace: false,
            }),
            None => Err("its worker is gone".to_string()),
        }
    }

    async fn fetch_content(&self, observer_id: &str, path: &str) -> Result<FetchedContent, String> {
        let target = self
            .observers
            .get(observer_id)
            .map(|obs| obs.target().to_string())
            .ok_or_else(|| format!("observer {observer_id} was removed"))?;
        let mut last_err = String::new();
        for attempt in 1..=FETCH_ATTEMPTS {
            let request = for_observer::call(ASSET_FN, json!({ "path": path }), observer_id)
                .timeout(Duration::from_millis(
                    FETCH_TIMEOUT_MS + FETCH_HOOK_MARGIN_MS,
                ));
            match self.iii.call(request).await {
                Ok(resp) => {
                    let content = resp
                        .get("content")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .ok_or_else(|| {
                            format!(
                                "content function '{target}' returned no string `content` field \
                                 for path '{path}'"
                            )
                        })?;
                    let content_type = resp
                        .get("content_type")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    return Ok(FetchedContent {
                        content,
                        content_type,
                    });
                }
                Err(e) => {
                    last_err = e.to_string();
                    if attempt < FETCH_ATTEMPTS {
                        tokio::time::sleep(Duration::from_millis(FETCH_BACKOFF_MS)).await;
                    }
                }
            }
        }
        Err(format!(
            "content fetch via '{target}' failed after {FETCH_ATTEMPTS} attempt(s): {last_err}"
        ))
    }

    async fn publish_for(&self, observer_id: &str, event: UiAssetsEvent) {
        let payload = serde_json::to_value(event).expect("UiAssetsEvent serializes");
        // Awaited, so the `set` and `delete` calls the queue makes after this
        // one follow it.
        let request = for_observer::call(ON_ASSETS_CHANGED_FN, payload, observer_id)
            .timeout(Duration::from_millis(SYNC_TIMEOUT_MS));
        if let Err(e) = self.iii.call(request).await {
            // A closed tab's observer is removed by the engine moments later.
            tracing::debug!(observer_id, error = %e, "ui-assets sync failed");
        }
    }

    async fn publish(&self, event: UiAssetsEvent) {
        if !self.iii.is_observed(ON_ASSETS_CHANGED_FN) {
            return;
        }
        let payload = serde_json::to_value(event).expect("UiAssetsEvent serializes");
        // Awaited with no action, so the queue's calls reach iii's delivery
        // in the order it makes them (a `Void` call runs as a task of its own).
        let request = CallRequest::new(ON_ASSETS_CHANGED_FN, payload);
        if let Err(e) = self.iii.call(request).await {
            tracing::debug!(error = %e, "ui-assets publish failed");
        }
    }

    fn reject(&self, observer_id: &str, code: &str, message: &str) {
        if let Some(obs) = self.observers.get(observer_id) {
            obs.reject(code, message);
        }
    }
}

enum QueueEvent {
    /// A `ade::ui::asset` observer was added: once accepted, fetch its
    /// content and publish it.
    AssetAdded {
        observer_id: String,
        args: AssetArgs,
    },
    /// A `ade::ui::asset` observer was removed.
    AssetRemoved {
        observer_id: String,
        ack: oneshot::Sender<()>,
    },
    /// A `ade::ui::on-assets-changed` observer was added: once accepted,
    /// send it the served set.
    TabAdded { observer_id: String },
    /// Replace the per-worker disable set (from the console configuration
    /// entry). Queued so the resulting delete/set events are mutually
    /// ordered with asset commits and tab syncs.
    SetDisabledWorkers {
        workers: HashSet<String>,
        ack: oneshot::Sender<()>,
    },
}

/// Runtime control over the registry, safe to hold outside the queue —
/// currently just the per-worker injectable-UI toggle.
#[derive(Clone)]
pub struct UiControl {
    tx: mpsc::UnboundedSender<QueueEvent>,
}

impl UiControl {
    /// Replace the disabled-worker set. Resolves after the change and its
    /// catch-up events (deletes for newly disabled workers' assets, sets
    /// for newly enabled ones) are applied.
    pub async fn set_disabled_workers(&self, workers: HashSet<String>) {
        let (ack_tx, ack_rx) = oneshot::channel();
        if self
            .tx
            .send(QueueEvent::SetDisabledWorkers {
                workers,
                ack: ack_tx,
            })
            .is_err()
        {
            tracing::warn!("ui asset queue is gone; disabled-workers change dropped");
            return;
        }
        let _ = ack_rx.await;
    }
}

/// Validate a `ade::ui::asset` observer's args: the path rules and an
/// extension that fits the kind.
fn validate_args(args: &AssetArgs) -> Result<(), String> {
    validate_path(&args.path)?;
    if !args.path.ends_with(args.kind.extension()) {
        return Err(format!(
            "path '{}' must end in '{}' for a {} asset",
            args.path,
            args.kind.extension(),
            args.kind.as_str(),
        ));
    }
    Ok(())
}

pub struct Processor {
    registry: Arc<UiRegistry>,
    bus: Arc<dyn UiBus>,
    /// Absent: every worker's assets are loaded.
    allowed: Option<AllowedWorkers>,
}

impl Processor {
    pub fn new(
        registry: Arc<UiRegistry>,
        bus: Arc<dyn UiBus>,
        allowed: Option<AllowedWorkers>,
    ) -> Self {
        registry.lock().allowed = allowed.as_ref().map(AllowedWorkers::entries);
        Self {
            registry,
            bus,
            allowed,
        }
    }

    /// Whether the asset may be loaded. Asked for every registration, before
    /// its content is fetched and before it can take another one's path. No
    /// answer from the engine is a no.
    async fn admit(&self, observer_id: &str, path: &str) -> bool {
        let Some(allowed) = &self.allowed else {
            return true;
        };
        let (worker, reason) = match self.bus.registrant(observer_id).await {
            Ok(worker) => match allowed.admit(&worker, path) {
                Ok(()) => {
                    self.registry.lock().refused.remove(&worker.name);
                    return true;
                }
                Err(reason) => (Some(worker.name), reason),
            },
            Err(reason) => (None, reason),
        };
        tracing::warn!(path = %path, worker = ?worker, %reason, "ui asset not loaded");
        if let Some(worker) = worker {
            self.registry.lock().refused.insert(worker, reason.clone());
        }
        self.bus.reject(observer_id, CODE_NOT_ALLOWED, &reason);
        false
    }

    async fn run(self, mut rx: mpsc::UnboundedReceiver<QueueEvent>) {
        while let Some(event) = rx.recv().await {
            match event {
                QueueEvent::AssetAdded { observer_id, args } => {
                    if self.bus.accepted(&observer_id).await
                        && self.admit(&observer_id, &args.path).await
                    {
                        self.commit_asset(&observer_id, args).await;
                    }
                }
                QueueEvent::AssetRemoved { observer_id, ack } => {
                    self.remove_asset(&observer_id).await;
                    let _ = ack.send(());
                }
                QueueEvent::TabAdded { observer_id } => {
                    if self.bus.accepted(&observer_id).await {
                        self.sync_tab(&observer_id).await;
                    }
                }
                QueueEvent::SetDisabledWorkers { workers, ack } => {
                    self.apply_disabled_workers(workers).await;
                    let _ = ack.send(());
                }
            }
        }
    }

    /// Apply the per-worker toggle set: newly disabled workers' assets get a
    /// `delete` (they vanish live), newly enabled ones a `set` (tabs load
    /// them without a worker restart). Serving and the manifest follow the
    /// same set via [`RegistryInner::is_enabled`].
    async fn apply_disabled_workers(&self, mut next: HashSet<String>) {
        if next.remove(UNDISABLEABLE_WORKER) {
            tracing::warn!(
                "'{UNDISABLEABLE_WORKER}' cannot have its injected UI disabled \
                 (it ships the toggle form) — ignoring that entry"
            );
        }
        let mut deletes: Vec<String> = Vec::new();
        let mut sets: Vec<AssetRef> = Vec::new();
        {
            let mut inner = self.registry.lock();
            let prev = std::mem::replace(&mut inner.disabled_workers, next);
            for (path, asset) in &inner.by_path {
                let worker = worker_of(path);
                let was_disabled = prev.contains(worker);
                let is_disabled = inner.disabled_workers.contains(worker);
                if is_disabled && !was_disabled {
                    deletes.push(path.clone());
                } else if was_disabled && !is_disabled {
                    sets.push(AssetRef {
                        path: path.clone(),
                        kind: asset.kind,
                        hash: asset.hash.clone(),
                    });
                }
            }
            tracing::info!(
                disabled = ?inner.disabled_workers,
                "injectable-ui per-worker toggles applied"
            );
        }
        deletes.sort();
        sets.sort_by(|a, b| a.path.cmp(&b.path));
        for path in deletes {
            self.bus.publish(UiAssetsEvent::Delete { path }).await;
        }
        for asset in sets {
            self.bus.publish(UiAssetsEvent::Set { asset }).await;
        }
    }

    /// Send a newly active tab the served set, in a call for it alone.
    /// Whatever committed before it is in the sync; whatever commits after
    /// reaches the tab as a later call of the function (same queue), so
    /// there is no seed/event race to speak of.
    async fn sync_tab(&self, observer_id: &str) {
        let assets = self.registry.lock().served();
        tracing::info!(
            observer_id,
            assets = assets.len(),
            "{ON_ASSETS_CHANGED_FN} observer synced"
        );
        self.bus
            .publish_for(observer_id, UiAssetsEvent::Sync { assets })
            .await;
    }

    /// The override algorithm — idempotent, as an observer accepted again
    /// with unchanged content publishes nothing.
    async fn commit_asset(&self, observer_id: &str, args: AssetArgs) {
        let AssetArgs { kind, path } = args;
        let fetched = match self.bus.fetch_content(observer_id, &path).await {
            Ok(fetched) => fetched,
            Err(error) => {
                tracing::warn!(path = %path, observer_id, %error, "ui asset fetch failed");
                self.bus.reject(observer_id, CODE_FETCH_FAILED, &error);
                return;
            }
        };
        if fetched.content.len() > MAX_ASSET_BYTES {
            let message = format!(
                "asset '{path}' is {} bytes — over the {MAX_ASSET_BYTES}-byte cap; \
                 check the worker's bundling",
                fetched.content.len()
            );
            tracing::warn!(path = %path, observer_id, "{message}");
            self.bus.reject(observer_id, CODE_TOO_LARGE, &message);
            return;
        }
        let hash = content_hash(&fetched.content);
        let warnings = match kind {
            AssetKind::Style => lint_style(&fetched.content),
            AssetKind::Script | AssetKind::Module => Vec::new(),
        };
        for w in &warnings {
            tracing::warn!(path = %path, "style lint: {w}");
        }
        let asset = Asset {
            observer_id: observer_id.to_string(),
            kind,
            hash: hash.clone(),
            content: fetched.content,
            content_type: fetched
                .content_type
                .unwrap_or_else(|| kind.content_type().to_string()),
            warnings,
        };

        // Commit under one lock; bus calls (rejection + publish) happen
        // after, still inside the serialized queue section.
        let mut superseded: Option<String> = None;
        let enabled: bool;
        {
            let mut inner = self.registry.lock();
            enabled = inner.is_enabled(&path);

            if let Some(existing) = inner.by_path.get(&path) {
                if existing.observer_id == observer_id && existing.hash == hash {
                    // Accepted again, nothing changed: publish nothing.
                    return;
                }
                if existing.observer_id != observer_id {
                    // Supersede: last writer wins, including across workers.
                    tracing::warn!(
                        path = %path,
                        old_observer = %existing.observer_id,
                        new_observer = %observer_id,
                        "ui asset path observed again; superseding the previous observer"
                    );
                    let old_id = existing.observer_id.clone();
                    inner.by_id.remove(&old_id);
                    superseded = Some(old_id);
                }
            }

            inner.by_id.insert(observer_id.to_string(), path.clone());
            inner.by_path.insert(path.clone(), asset);
        }

        if let Some(old_id) = superseded {
            self.bus.reject(
                &old_id,
                CODE_SUPERSEDED,
                &format!("a later observer of '{path}' replaced this asset"),
            );
        }
        if !enabled {
            // Held, not published: no event, no serve, no manifest row —
            // toggling the worker back on publishes `set` for everything held.
            tracing::info!(
                path = %path, hash = %hash, kind = kind.as_str(),
                "ui asset stored (worker's injectable ui is disabled)"
            );
            return;
        }
        tracing::info!(path = %path, hash = %hash, kind = kind.as_str(), "ui asset published");
        self.bus
            .publish(UiAssetsEvent::Set {
                asset: AssetRef { path, kind, hash },
            })
            .await;
    }

    /// Unknown ids are no-ops — that is exactly what a superseded observer's
    /// own removal looks like.
    async fn remove_asset(&self, observer_id: &str) {
        let mut removed: Option<String> = None;
        {
            let mut inner = self.registry.lock();
            if let Some(path) = inner.by_id.remove(observer_id) {
                let matches = inner
                    .by_path
                    .get(&path)
                    .is_some_and(|a| a.observer_id == observer_id);
                if matches && inner.is_enabled(&path) {
                    inner.by_path.remove(&path);
                    removed = Some(path);
                } else if matches {
                    // Disabled worker: tabs never saw the asset, so no
                    // delete — just drop the held bytes.
                    inner.by_path.remove(&path);
                    tracing::info!(path = %path, "held ui asset removed (worker disabled)");
                }
            }
        }
        if let Some(path) = removed {
            tracing::info!(path = %path, "ui asset removed");
            self.bus.publish(UiAssetsEvent::Delete { path }).await;
        }
    }
}

/// Register `ade::ui::asset` and `ade::ui::on-assets-changed` with
/// their observer hooks, and spawn the queue consumer. Returns the registry
/// the HTTP routes and `ade::ui-manifest` read from, plus the control
/// handle the configuration module feeds the per-worker toggles through.
pub fn start(
    iii: &Arc<IIIClient>,
    allowed: Option<AllowedWorkers>,
) -> (Arc<UiRegistry>, UiControl) {
    let registry = Arc::new(UiRegistry::default());
    let observers = Arc::new(Observers::default());
    let bus = Arc::new(SdkBus {
        iii: iii.clone(),
        observers: observers.clone(),
    });
    let (tx, rx) = mpsc::unbounded_channel();
    let control = UiControl { tx: tx.clone() };
    tokio::spawn(Processor::new(registry.clone(), bus, allowed).run(rx));

    // Hooks by id before registering, so they see every observer.
    {
        let observers = observers.clone();
        let tx = tx.clone();
        iii.on_observer_added_for(ASSET_FN, move |obs: Observer| {
            let observers = observers.clone();
            let tx = tx.clone();
            async move {
                let args: AssetArgs = obs.args()?;
                validate_args(&args).map_err(|e| ObserveRejection::new(CODE_INVALID_ARGS, e))?;
                let observer_id = obs.id().to_string();
                observers.lock().insert(observer_id.clone(), obs);
                tx.send(QueueEvent::AssetAdded { observer_id, args })
                    .map_err(|_| ObserveRejection::from("ui asset queue is gone".to_string()))
            }
        });
    }
    {
        let observers = observers.clone();
        let tx = tx.clone();
        iii.on_observer_removed_for(ASSET_FN, move |obs: Observer| {
            let observers = observers.clone();
            let tx = tx.clone();
            async move {
                let (ack, done) = oneshot::channel();
                let observer_id = obs.id().to_string();
                if tx
                    .send(QueueEvent::AssetRemoved {
                        observer_id: observer_id.clone(),
                        ack,
                    })
                    .is_ok()
                {
                    let _ = done.await;
                }
                observers.lock().remove(&observer_id);
            }
        });
    }
    {
        let observers = observers.clone();
        let tx = tx.clone();
        iii.on_observer_added_for(ON_ASSETS_CHANGED_FN, move |obs: Observer| {
            let observers = observers.clone();
            let tx = tx.clone();
            async move {
                let observer_id = obs.id().to_string();
                observers.lock().insert(observer_id.clone(), obs);
                tx.send(QueueEvent::TabAdded { observer_id })
                    .map_err(|_| ObserveRejection::from("ui asset queue is gone".to_string()))
            }
        });
    }
    {
        let observers = observers.clone();
        iii.on_observer_removed_for(ON_ASSETS_CHANGED_FN, move |obs: Observer| {
            let observers = observers.clone();
            async move {
                observers.lock().remove(obs.id());
            }
        });
    }

    // A content fetch is a call for one asset observer; nothing else calls
    // the function.
    iii.on_observation_match_for(ASSET_FN, for_observer::own_calls_only());
    {
        let iii_for_hook = iii.clone();
        iii.on_observation_deliver_for(ASSET_FN, move |call: Call, observers: Vec<Observer>| {
            let iii = iii_for_hook.clone();
            async move { deliver_content(&iii, call, observers).await }
        });
    }
    iii.on_observation_match_for(ON_ASSETS_CHANGED_FN, for_observer::every_call());

    iii.register_function(
        ASSET_FN,
        RegisterFunction::new(|request: ContentRequest| Ok::<_, Error>(request))
            .description(
                "A worker's injected console UI asset. Observe it once per asset with args \
                 { kind: 'script' | 'style' | 'module', path } and the worker's content \
                 function as the target. Once the observer is active, the ADE worker calls this \
                 function with { path } for that observer alone, and the target receives \
                 { path } and answers { content, content_type? }, which the ADE worker serves. \
                 A later observer of the same path supersedes the earlier one \
                 (UI_ASSET_SUPERSEDED); a failed fetch rejects the observer \
                 (UI_ASSET_FETCH_FAILED), and so does a worker this console was not \
                 started to load (UI_ASSET_NOT_ALLOWED). An observer announced again after its worker \
                 reattached is fetched again.",
            )
            .args_format::<AssetArgs>()
            .private(),
    );
    iii.register_function(
        ON_ASSETS_CHANGED_FN,
        RegisterFunction::new(|event: UiAssetsEvent| Ok::<_, Error>(event))
            .description(
                "Called on every change to the console's injected UI assets: \
                 { op: 'set', asset: { path, kind, hash } } or { op: 'delete', path }. \
                 Each new observer also gets one call of its own once it is active \
                 (metadata for_observer): { op: 'sync', assets }, the whole served set.",
            )
            .private(),
    );
    tracing::info!(
        functions = ?[ASSET_FN, ON_ASSETS_CHANGED_FN],
        "registered injectable-ui functions"
    );
    (registry, control)
}

/// What the console calls `ade::ui::asset` with, and what its deliver
/// hook sends the asset observer's target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContentRequest {
    /// The asset's path, as the observer's args name it.
    pub path: String,
}

/// `ade::ui::asset`'s deliver hook. A content fetch is a call for one
/// asset observer (its match hook gives the call to that observer alone):
/// the hook calls the observer's target, the worker's content function,
/// through the observer with `{ path }`, and the call answers with what the
/// content function returns.
async fn deliver_content(
    iii: &IIIClient,
    call: Call,
    observers: Vec<Observer>,
) -> Result<Value, Error> {
    let path = call
        .input
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Handler("the content fetch names no `path`".to_string()))?;
    let Some(obs) = observers.into_iter().find(|obs| obs.matches(&call)) else {
        return Err(Error::Handler(format!(
            "no active {ASSET_FN} observer for the fetch of '{path}' (observer {})",
            for_observer::of(&call).unwrap_or("unnamed"),
        )));
    };
    let request = CallRequest::observer(&obs, json!({ "path": path }))
        .timeout(Duration::from_millis(FETCH_TIMEOUT_MS));
    iii.call(request).await
}

pub fn content_hash(content: &str) -> String {
    let digest = Sha256::digest(content.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    hex[..16].to_string()
}

/// Path rules from the injection protocol:
/// `^[a-z0-9][a-z0-9._-]*(/[a-z0-9][a-z0-9._-]*)*$`, no `.`/`..` segments —
/// the path becomes a URL segment under `/ui/`.
pub fn validate_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("path must not be empty".to_string());
    }
    if path.len() > 512 {
        return Err("path is over 512 characters".to_string());
    }
    if path.contains('\\') {
        return Err(format!("path '{path}' must not contain backslashes"));
    }
    if path.starts_with('/') {
        return Err(format!("path '{path}' must not start with a slash"));
    }
    for segment in path.split('/') {
        if segment.is_empty() {
            return Err(format!("path '{path}' has an empty segment"));
        }
        if segment.chars().all(|c| c == '.') {
            return Err(format!("path '{path}' has a dot-only segment"));
        }
        let first = segment.as_bytes()[0];
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err(format!(
                "path segment '{segment}' must start with a lowercase letter or digit"
            ));
        }
        if !segment
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        {
            return Err(format!(
                "path segment '{segment}' has characters outside [a-z0-9._-]"
            ));
        }
    }
    Ok(())
}

/// Warn-only scan for selectors that escape the asset's `[data-iii-ui]`
/// scope. Catches the *accidental* console-wide restyle — an unlayered
/// injected rule beats the console's fully-layered CSS at equal
/// specificity. Deliberately cheap: top-level selectors only, plus
/// `@font-face` anywhere (inherently unscopable).
pub fn lint_style(content: &str) -> Vec<String> {
    let mut warnings = Vec::new();
    let stripped = strip_css_comments(content);

    if stripped.contains("@font-face") {
        warnings.push(
            "@font-face cannot be scoped under [data-iii-ui] — it applies document-wide"
                .to_string(),
        );
    }

    let mut depth: i32 = 0;
    let mut selector = String::new();
    for ch in stripped.chars() {
        match ch {
            '{' => {
                if depth == 0 {
                    let sel = selector.trim();
                    if !sel.is_empty() && !sel.starts_with('@') {
                        for part in selector_list_members(sel) {
                            if let Some(w) = lint_selector(part.trim()) {
                                warnings.push(w);
                            }
                        }
                    }
                }
                depth += 1;
                selector.clear();
            }
            '}' => {
                depth = (depth - 1).max(0);
                selector.clear();
            }
            _ => {
                if depth == 0 {
                    selector.push(ch);
                }
            }
        }
    }
    warnings
}

/// A comma separates selectors only outside functions, attributes and strings.
fn selector_list_members(list: &str) -> impl Iterator<Item = &str> {
    let mut depth: usize = 0;
    let mut quote = None;
    let mut escaped = false;
    list.split(move |ch| {
        match ch {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if quote == Some(ch) => quote = None,
            _ if quote.is_some() => {}
            '\'' | '"' => quote = Some(ch),
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' => return depth == 0,
            _ => {}
        }
        false
    })
}

fn lint_selector(sel: &str) -> Option<String> {
    if sel.is_empty() || sel.starts_with("[data-iii-ui") {
        return None;
    }
    let unscoped_root = sel == "*"
        || sel.starts_with(":root")
        || starts_with_element(sel, "html")
        || starts_with_element(sel, "body");
    let bare_element = sel.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && sel
            .split(|c: char| {
                c == ' '
                    || c == '>'
                    || c == '+'
                    || c == '~'
                    || c == ':'
                    || c == '.'
                    || c == '['
                    || c == '#'
            })
            .next()
            .is_some_and(|head| {
                !head.is_empty()
                    && head
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            });
    if unscoped_root || bare_element {
        Some(format!(
            "selector '{sel}' is not scoped under [data-iii-ui=\"…\"] and will style the \
             whole console document"
        ))
    } else {
        None
    }
}

fn starts_with_element(sel: &str, element: &str) -> bool {
    sel.strip_prefix(element).is_some_and(|rest| {
        rest.is_empty()
            || rest.starts_with(' ')
            || rest.starts_with('.')
            || rest.starts_with(':')
            || rest.starts_with('[')
            || rest.starts_with('>')
    })
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(c2) = chars.next() {
                if c2 == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// Seed a registry directly (no bus round-trip) for route tests.
    pub(crate) fn insert_script(
        registry: &Arc<UiRegistry>,
        path: &str,
        content: &str,
        observer_id: &str,
    ) {
        let mut inner = registry.lock();
        inner
            .by_id
            .insert(observer_id.to_string(), path.to_string());
        inner.by_path.insert(
            path.to_string(),
            Asset {
                observer_id: observer_id.to_string(),
                kind: AssetKind::Script,
                hash: content_hash(content),
                content: content.to_string(),
                content_type: AssetKind::Script.content_type().to_string(),
                warnings: Vec::new(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    /// Scripted bus: canned content per path; records what it sends,
    /// publishes and rejects. Every observer is accepted unless refused.
    struct MockBus {
        content: StdMutex<HashMap<String, Result<String, String>>>,
        refused: StdMutex<HashSet<String>>,
        /// Whose each observer is, by its id: `state@1.0.0`.
        registrants: StdMutex<HashMap<String, String>>,
        sent: StdMutex<Vec<(String, UiAssetsEvent)>>,
        published: StdMutex<Vec<UiAssetsEvent>>,
        rejected: StdMutex<Vec<(String, String)>>,
    }

    impl MockBus {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                content: StdMutex::new(HashMap::new()),
                refused: StdMutex::new(HashSet::new()),
                registrants: StdMutex::new(HashMap::new()),
                sent: StdMutex::new(Vec::new()),
                published: StdMutex::new(Vec::new()),
                rejected: StdMutex::new(Vec::new()),
            })
        }

        fn set_content(&self, path: &str, content: &str) {
            self.content
                .lock()
                .unwrap()
                .insert(path.to_string(), Ok(content.to_string()));
        }

        fn set_error(&self, path: &str, err: &str) {
            self.content
                .lock()
                .unwrap()
                .insert(path.to_string(), Err(err.to_string()));
        }

        fn refuse(&self, observer_id: &str) {
            self.refused.lock().unwrap().insert(observer_id.to_string());
        }

        fn sent(&self) -> Vec<(String, UiAssetsEvent)> {
            self.sent.lock().unwrap().clone()
        }

        fn published(&self) -> Vec<UiAssetsEvent> {
            self.published.lock().unwrap().clone()
        }

        fn rejected(&self) -> Vec<(String, String)> {
            self.rejected.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl UiBus for MockBus {
        async fn accepted(&self, observer_id: &str) -> bool {
            !self.refused.lock().unwrap().contains(observer_id)
        }

        async fn registrant(&self, observer_id: &str) -> Result<Registrant, String> {
            let registrants = self.registrants.lock().unwrap();
            let (name, version) = registrants
                .get(observer_id)
                .and_then(|worker| worker.split_once('@'))
                .ok_or("the engine did not say whose it is")?;
            Ok(Registrant {
                name: name.to_string(),
                version: Some(version.to_string()),
                same_namespace: true,
            })
        }

        async fn fetch_content(
            &self,
            _observer_id: &str,
            path: &str,
        ) -> Result<FetchedContent, String> {
            match self.content.lock().unwrap().get(path) {
                Some(Ok(c)) => Ok(FetchedContent {
                    content: c.clone(),
                    content_type: None,
                }),
                Some(Err(e)) => Err(e.clone()),
                None => Err(format!("no canned content for '{path}'")),
            }
        }

        async fn publish_for(&self, observer_id: &str, event: UiAssetsEvent) {
            self.sent
                .lock()
                .unwrap()
                .push((observer_id.to_string(), event));
        }

        async fn publish(&self, event: UiAssetsEvent) {
            self.published.lock().unwrap().push(event);
        }

        fn reject(&self, observer_id: &str, code: &str, _message: &str) {
            self.rejected
                .lock()
                .unwrap()
                .push((observer_id.to_string(), code.to_string()));
        }
    }

    fn script(path: &str) -> AssetArgs {
        AssetArgs {
            kind: AssetKind::Script,
            path: path.to_string(),
        }
    }

    fn processor(bus: Arc<MockBus>) -> (Processor, Arc<UiRegistry>) {
        let registry = Arc::new(UiRegistry::default());
        (Processor::new(registry.clone(), bus, None), registry)
    }

    /// Runs `added` (observer, worker, path) under the list `allowed`.
    async fn run_allowed(
        bus: &Arc<MockBus>,
        allowed: &str,
        added: &[(&str, &str, AssetArgs)],
    ) -> Arc<UiRegistry> {
        let registry = Arc::new(UiRegistry::default());
        let list = Some(allowed.parse().unwrap());
        let processor = Processor::new(registry.clone(), bus.clone(), list);
        let mut events = Vec::new();
        for (observer_id, worker, args) in added {
            bus.registrants
                .lock()
                .unwrap()
                .insert(observer_id.to_string(), worker.to_string());
            events.push(QueueEvent::AssetAdded {
                observer_id: observer_id.to_string(),
                args: args.clone(),
            });
        }
        run_events(processor, events).await;
        registry
    }

    fn served(registry: &UiRegistry) -> Vec<String> {
        registry.manifest().into_iter().map(|a| a.path).collect()
    }

    #[tokio::test]
    async fn a_list_covers_scripts_styles_and_modules() {
        let bus = MockBus::new();
        let mut added = Vec::new();
        for (kind, file) in [
            (AssetKind::Script, "page.js"),
            (AssetKind::Style, "page.css"),
            (AssetKind::Module, "part.js"),
        ] {
            for worker in ["state", "shell"] {
                let path = format!("{worker}/{file}");
                bus.set_content(&path, "x");
                added.push((
                    path.clone(),
                    format!("{worker}@1.0.0"),
                    AssetArgs { kind, path },
                ));
            }
        }
        let added: Vec<_> = added
            .iter()
            .map(|(id, worker, args)| (id.as_str(), worker.as_str(), args.clone()))
            .collect();
        let registry = run_allowed(&bus, "state", &added).await;
        assert_eq!(
            served(&registry),
            ["state/page.css", "state/page.js", "state/part.js"]
        );
        let rejected = bus.rejected();
        assert_eq!(rejected.len(), 3);
        assert!(
            rejected
                .iter()
                .all(|(id, code)| id.starts_with("shell/") && code == CODE_NOT_ALLOWED)
        );

        let workers = registry.workers();
        let shell = workers.iter().find(|w| w.worker == "shell").unwrap();
        assert!(shell.refused.is_some() && shell.assets == 0);
        let state = workers.iter().find(|w| w.worker == "state").unwrap();
        assert!(state.refused.is_none() && state.assets == 3);
    }

    #[tokio::test]
    async fn one_that_is_not_allowed_replaces_nothing() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "x");
        let registry = run_allowed(
            &bus,
            "state",
            &[
                ("first", "state@1.0.0", script("state/page.js")),
                ("second", "shell@1.0.0", script("state/page.js")),
            ],
        )
        .await;
        assert_eq!(served(&registry), ["state/page.js"]);
        assert_eq!(
            bus.rejected(),
            [("second".to_string(), CODE_NOT_ALLOWED.to_string())]
        );
        assert_eq!(bus.published().len(), 1);
    }

    #[tokio::test]
    async fn each_registration_is_looked_at_again() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "x");
        let old = ("old", "state@1.0.0", script("state/page.js"));
        let new = ("new", "state@2.0.0", script("state/page.js"));
        let registry = run_allowed(&bus, "state@1.0.0", &[old.clone(), new.clone()]).await;
        assert_eq!(served(&registry), ["state/page.js"]);
        assert_eq!(
            registry.workers()[0].refused.as_deref(),
            Some("runs 2.0.0, and this console allows 1.0.0")
        );
        // Back in the allowed one, nothing is left of the refusal.
        let registry = run_allowed(&bus, "state@1.0.0", &[new, old]).await;
        assert_eq!(served(&registry), ["state/page.js"]);
        assert_eq!(registry.workers()[0].refused, None);
    }

    #[tokio::test]
    async fn without_an_answer_from_the_engine_nothing_is_loaded() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "x");
        let registry = Arc::new(UiRegistry::default());
        let list = Some("state".parse().unwrap());
        let processor = Processor::new(registry.clone(), bus.clone(), list);
        let event = QueueEvent::AssetAdded {
            observer_id: "nobody".to_string(),
            args: script("state/page.js"),
        };
        run_events(processor, vec![event]).await;
        assert!(served(&registry).is_empty());
        assert_eq!(bus.rejected()[0].1, CODE_NOT_ALLOWED);
    }

    fn set_of(path: &str, kind: AssetKind, content: &str) -> UiAssetsEvent {
        UiAssetsEvent::Set {
            asset: AssetRef {
                path: path.to_string(),
                kind,
                hash: content_hash(content),
            },
        }
    }

    fn delete_of(path: &str) -> UiAssetsEvent {
        UiAssetsEvent::Delete {
            path: path.to_string(),
        }
    }

    /// Drive the queue consumer the way the hooks do.
    async fn run_events(p: Processor, events: Vec<QueueEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        for event in events {
            tx.send(event).unwrap();
        }
        drop(tx);
        p.run(rx).await;
    }

    #[test]
    fn path_validation_matrix() {
        assert!(validate_path("state/page.js").is_ok());
        assert!(validate_path("state/theme.css").is_ok());
        assert!(validate_path("a/b/c-d_e.f.js").is_ok());
        assert!(validate_path("").is_err());
        assert!(validate_path("/state/page.js").is_err());
        assert!(validate_path("state//page.js").is_err());
        assert!(validate_path("state/../page.js").is_err());
        assert!(validate_path("state/./page.js").is_err());
        assert!(validate_path("State/Page.js").is_err());
        assert!(validate_path("state\\page.js").is_err());
        assert!(validate_path("-state/page.js").is_err());
        assert!(validate_path("state/pa ge.js").is_err());
        assert!(validate_path(&format!("state/{}.js", "a".repeat(512))).is_err());
    }

    #[test]
    fn args_extension_must_match_kind() {
        assert!(validate_args(&script("state/page.js")).is_ok());
        let err = validate_args(&AssetArgs {
            kind: AssetKind::Style,
            path: "state/page.js".to_string(),
        })
        .unwrap_err();
        assert!(err.contains(".css"), "unexpected error: {err}");
        let err = validate_args(&AssetArgs {
            kind: AssetKind::Module,
            path: "ide/xterm.css".to_string(),
        })
        .unwrap_err();
        assert!(
            err.contains(".js") && err.contains("module"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn args_are_kind_and_path_and_nothing_else() {
        let args: AssetArgs =
            serde_json::from_value(json!({ "kind": "module", "path": "ide/xterm.js" })).unwrap();
        assert_eq!(args.kind, AssetKind::Module);
        assert!(
            serde_json::from_value::<AssetArgs>(
                json!({ "kind": "script", "path": "a/b.js", "extra": 1 })
            )
            .is_err()
        );
        assert!(serde_json::from_value::<AssetArgs>(json!({ "path": "a/b.js" })).is_err());
    }

    #[test]
    fn events_carry_the_op_tag() {
        assert_eq!(
            serde_json::to_value(UiAssetsEvent::Sync { assets: Vec::new() }).unwrap(),
            json!({ "op": "sync", "assets": [] })
        );
        assert_eq!(
            serde_json::to_value(set_of("state/page.js", AssetKind::Script, "x")).unwrap(),
            json!({
                "op": "set",
                "asset": { "path": "state/page.js", "kind": "script", "hash": content_hash("x") }
            })
        );
        assert_eq!(
            serde_json::to_value(delete_of("state/page.js")).unwrap(),
            json!({ "op": "delete", "path": "state/page.js" })
        );
    }

    #[tokio::test]
    async fn an_accepted_asset_is_fetched_published_and_served() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "export default () => {}");
        let (p, registry) = processor(bus.clone());

        p.commit_asset("o1", script("state/page.js")).await;

        let (content, ctype, hash) = registry.serve("state/page.js").unwrap();
        assert_eq!(content, "export default () => {}");
        assert!(ctype.starts_with("text/javascript"));
        assert_eq!(hash.len(), 16);
        assert_eq!(registry.manifest().len(), 1);
        assert_eq!(
            bus.published(),
            vec![set_of(
                "state/page.js",
                AssetKind::Script,
                "export default () => {}"
            )]
        );
    }

    #[tokio::test]
    async fn module_is_listed_synced_and_served_as_javascript() {
        let bus = MockBus::new();
        bus.set_content("ide/xterm.js", "export const x = 1");
        let (p, registry) = processor(bus.clone());
        p.commit_asset(
            "o1",
            AssetArgs {
                kind: AssetKind::Module,
                path: "ide/xterm.js".to_string(),
            },
        )
        .await;
        p.sync_tab("tab1").await;

        let manifest = serde_json::to_value(registry.manifest()).unwrap();
        assert_eq!(manifest[0]["kind"], "module");
        let UiAssetsEvent::Sync { assets } = &bus.sent()[0].1 else {
            panic!("expected a sync");
        };
        assert_eq!(assets[0].kind, AssetKind::Module);
        let (_, ctype, _) = registry.serve("ide/xterm.js").unwrap();
        assert!(ctype.starts_with("text/javascript"));
    }

    #[tokio::test]
    async fn a_failed_fetch_rejects_the_observer() {
        let bus = MockBus::new();
        bus.set_error("state/page.js", "worker exploded");
        let (p, registry) = processor(bus.clone());
        p.commit_asset("o1", script("state/page.js")).await;
        assert_eq!(
            bus.rejected(),
            vec![("o1".to_string(), CODE_FETCH_FAILED.to_string())]
        );
        assert!(registry.serve("state/page.js").is_none());
        assert!(bus.published().is_empty());
    }

    #[tokio::test]
    async fn an_oversized_asset_rejects_the_observer() {
        let bus = MockBus::new();
        let big = "x".repeat(MAX_ASSET_BYTES + 1);
        bus.set_content("state/page.js", &big);
        let (p, registry) = processor(bus.clone());
        p.commit_asset("o1", script("state/page.js")).await;
        assert_eq!(
            bus.rejected(),
            vec![("o1".to_string(), CODE_TOO_LARGE.to_string())]
        );
        assert!(registry.serve("state/page.js").is_none());
    }

    #[tokio::test]
    async fn a_later_observer_supersedes_and_the_old_ones_removal_is_a_noop() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "v1");
        let (p, registry) = processor(bus.clone());
        p.commit_asset("o1", script("state/page.js")).await;

        bus.set_content("state/page.js", "v2");
        p.commit_asset("o2", script("state/page.js")).await;

        assert_eq!(
            bus.rejected(),
            vec![("o1".to_string(), CODE_SUPERSEDED.to_string())]
        );
        let (content, _, _) = registry.serve("state/page.js").unwrap();
        assert_eq!(content, "v2");
        assert_eq!(
            bus.published(),
            vec![
                set_of("state/page.js", AssetKind::Script, "v1"),
                set_of("state/page.js", AssetKind::Script, "v2"),
            ]
        );

        // The superseded observer's removal arrives as an unknown id —
        // nothing removed, no delete.
        p.remove_asset("o1").await;
        assert!(registry.serve("state/page.js").is_some());
        assert_eq!(bus.published().len(), 2);
    }

    #[tokio::test]
    async fn the_same_observer_with_the_same_content_publishes_nothing() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "v1");
        let (p, _) = processor(bus.clone());
        p.commit_asset("o1", script("state/page.js")).await;
        let before = bus.published().len();
        p.commit_asset("o1", script("state/page.js")).await;
        assert_eq!(bus.published().len(), before, "nothing changed");
        assert!(bus.rejected().is_empty());
    }

    #[tokio::test]
    async fn removal_drops_the_asset_and_publishes_delete() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "v1");
        let (p, registry) = processor(bus.clone());
        p.commit_asset("o1", script("state/page.js")).await;
        p.remove_asset("o1").await;
        assert!(registry.serve("state/page.js").is_none());
        assert_eq!(bus.published().pop().unwrap(), delete_of("state/page.js"));
    }

    #[tokio::test]
    async fn the_queue_commits_in_arrival_order_and_skips_refused_observers() {
        let bus = MockBus::new();
        bus.set_content("ide/xterm.js", "m");
        bus.set_content("ide/page.js", "s");
        bus.set_content("ide/late.js", "l");
        bus.refuse("o3");
        let (p, registry) = processor(bus.clone());
        let (ack, _done) = oneshot::channel();
        run_events(
            p,
            vec![
                QueueEvent::AssetAdded {
                    observer_id: "o1".to_string(),
                    args: AssetArgs {
                        kind: AssetKind::Module,
                        path: "ide/xterm.js".to_string(),
                    },
                },
                QueueEvent::AssetAdded {
                    observer_id: "o2".to_string(),
                    args: script("ide/page.js"),
                },
                QueueEvent::TabAdded {
                    observer_id: "tab1".to_string(),
                },
                QueueEvent::AssetAdded {
                    observer_id: "o3".to_string(),
                    args: script("ide/late.js"),
                },
                QueueEvent::AssetRemoved {
                    observer_id: "o2".to_string(),
                    ack,
                },
            ],
        )
        .await;

        assert_eq!(
            bus.published(),
            vec![
                set_of("ide/xterm.js", AssetKind::Module, "m"),
                set_of("ide/page.js", AssetKind::Script, "s"),
                delete_of("ide/page.js"),
            ]
        );
        let sent = bus.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "tab1");
        let UiAssetsEvent::Sync { assets } = &sent[0].1 else {
            panic!("expected a sync");
        };
        let paths: Vec<&str> = assets.iter().map(|a| a.path.as_str()).collect();
        assert_eq!(paths, vec!["ide/page.js", "ide/xterm.js"]);
        assert!(registry.serve("ide/late.js").is_none(), "o3 was refused");
    }

    #[test]
    fn style_lint_flags_unscoped_rules_and_font_face() {
        let dirty = "body { margin: 0 } .card { color: red } @font-face { font-family: x }";
        let warnings = lint_style(dirty);
        assert_eq!(warnings.len(), 2, "warnings: {warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("@font-face")));
        assert!(warnings.iter().any(|w| w.contains("'body'")));

        let clean = "[data-iii-ui=\"state\"] .flex { display: flex }\n\
                     [data-iii-ui=\"state\"] { --spacing: 0.25rem }";
        assert!(lint_style(clean).is_empty());

        // Class selectors and comments don't trip it.
        assert!(lint_style("/* body { } */ .a { color: red }").is_empty());
    }

    #[test]
    fn selector_list_keeps_nested_and_escaped_commas() {
        let scoped =
            r#"[data-iii-ui="test"] :where(:not(pre, pre *), [title="), button"]), .a\,input"#;
        let css = format!("{scoped}, h1, body {{ color: red }}");
        assert_eq!(lint_style(&css), lint_style("h1, body { color: red }"));
    }

    #[test]
    fn content_hash_is_16_hex_chars_and_stable() {
        let h = content_hash("hello");
        assert_eq!(h.len(), 16);
        assert_eq!(h, content_hash("hello"));
        assert_ne!(h, content_hash("hello2"));
    }

    fn disabled(workers: &[&str]) -> HashSet<String> {
        workers.iter().map(|w| w.to_string()).collect()
    }

    #[tokio::test]
    async fn disabling_a_worker_hides_and_deletes_its_assets() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "v1");
        bus.set_content("other/page.js", "v1");
        let (p, registry) = processor(bus.clone());
        p.commit_asset("o1", script("state/page.js")).await;
        p.commit_asset("o2", script("other/page.js")).await;

        p.apply_disabled_workers(disabled(&["state"])).await;

        // Held, not served or listed; the other worker is untouched.
        assert!(registry.serve("state/page.js").is_none());
        assert!(registry.serve("other/page.js").is_some());
        assert_eq!(registry.manifest().len(), 1);
        let workers = registry.workers();
        assert_eq!(workers.len(), 2);
        let state = workers.iter().find(|w| w.worker == "state").unwrap();
        assert!(!state.enabled);
        assert_eq!(state.assets, 1);

        // Tabs got a delete for exactly the disabled worker's asset.
        assert_eq!(bus.published().pop().unwrap(), delete_of("state/page.js"));
    }

    #[tokio::test]
    async fn reenabling_publishes_set_and_serves_again() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "v1");
        let (p, registry) = processor(bus.clone());
        p.commit_asset("o1", script("state/page.js")).await;
        p.apply_disabled_workers(disabled(&["state"])).await;
        p.apply_disabled_workers(disabled(&[])).await;

        assert!(registry.serve("state/page.js").is_some());
        assert_eq!(
            bus.published().pop().unwrap(),
            set_of("state/page.js", AssetKind::Script, "v1")
        );
    }

    #[tokio::test]
    async fn an_asset_observed_while_disabled_is_held_then_published_on_enable() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "v1");
        let (p, registry) = processor(bus.clone());
        p.apply_disabled_workers(disabled(&["state"])).await;
        p.sync_tab("tab1").await;

        // Accepted (the worker's observer must not fail) but invisible.
        p.commit_asset("o1", script("state/page.js")).await;
        assert!(bus.rejected().is_empty());
        assert!(registry.serve("state/page.js").is_none());
        assert!(registry.manifest().is_empty());
        assert!(bus.published().is_empty());
        assert_eq!(
            bus.sent(),
            vec![(
                "tab1".to_string(),
                UiAssetsEvent::Sync { assets: Vec::new() }
            )]
        );

        p.apply_disabled_workers(disabled(&[])).await;
        assert!(registry.serve("state/page.js").is_some());
        assert_eq!(
            bus.published().pop().unwrap(),
            set_of("state/page.js", AssetKind::Script, "v1")
        );
    }

    #[tokio::test]
    async fn removal_while_disabled_drops_silently() {
        let bus = MockBus::new();
        bus.set_content("state/page.js", "v1");
        let (p, registry) = processor(bus.clone());
        p.commit_asset("o1", script("state/page.js")).await;
        p.apply_disabled_workers(disabled(&["state"])).await;
        let before = bus.published().len();

        p.remove_asset("o1").await;

        // No delete (tabs already dropped it at disable time), and nothing
        // comes back on re-enable.
        assert_eq!(bus.published().len(), before);
        p.apply_disabled_workers(disabled(&[])).await;
        assert!(registry.serve("state/page.js").is_none());
        assert_eq!(bus.published().len(), before);
    }

    #[tokio::test]
    async fn the_console_itself_cannot_be_disabled() {
        let bus = MockBus::new();
        bus.set_content("console/config-form.js", "v1");
        let (p, registry) = processor(bus.clone());
        p.commit_asset("o1", script("console/config-form.js")).await;

        p.apply_disabled_workers(disabled(&["console", "state"]))
            .await;

        assert!(registry.serve("console/config-form.js").is_some());
        let workers = registry.workers();
        let console = workers.iter().find(|w| w.worker == "console").unwrap();
        assert!(console.enabled);
    }

    #[tokio::test]
    async fn disabled_worker_with_no_assets_stays_listed() {
        let bus = MockBus::new();
        let (p, registry) = processor(bus.clone());
        p.apply_disabled_workers(disabled(&["ghost"])).await;
        let workers = registry.workers();
        assert_eq!(workers.len(), 1);
        assert_eq!(workers[0].worker, "ghost");
        assert!(!workers[0].enabled);
        assert_eq!(workers[0].assets, 0);
    }
}
