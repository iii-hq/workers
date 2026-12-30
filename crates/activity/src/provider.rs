//! The provider side of the contract (ARCHITECTURE §3): registers the five
//! functions, keeps the instance identity and the event sequence, and publishes
//! events.

use crate::caller::{CONTROL_PLANE_REFERENCE, CallerCheck};
use crate::types::{
    ActivityRecord, AttentionRecord, CommandRequest, CommandResponse, EventOp, InspectRequest,
    InspectResponse, MessageRequest, MessageResponse, ProviderEvent, ProviderManifest,
    RespondRequest, RespondResponse, SnapshotHeader, SnapshotPage, SnapshotRequest,
    SnapshotResponse, StartRequest, StartResponse, TranscriptRequest, TranscriptResponse,
};
use iii_sdk::{CallAction, CallRequest, Error, IIIClient, RegisterFunction};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

type HandlerFuture<T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send>>;
type Handler<Req, Resp> = Arc<dyn Fn(Req) -> HandlerFuture<Resp> + Send + Sync>;

fn handler<Req, Resp, F, Fut>(f: F) -> Handler<Req, Resp>
where
    F: Fn(Req) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send + 'static,
{
    Arc::new(move |req| Box::pin(f(req)))
}

/// What a provider implements. `snapshot` is required; the others are given
/// only when the provider has actions, attention items with actions, or extra
/// detail. The runtime puts the function names of the given handlers in the
/// manifest.
///
/// `command`, `respond` and `inspect` are only ever run for the control-plane
/// worker (see [`CallerCheck`]); any other caller gets `FORBIDDEN` before the
/// handler runs. Handlers return `iii_sdk::Error` for failures the caller
/// should see as errors; an action the provider declines is a
/// `CommandResponse::refused`, not an error.
pub struct Handlers {
    snapshot: Handler<SnapshotRequest, SnapshotPage>,
    command: Option<Handler<CommandRequest, CommandResponse>>,
    respond: Option<Handler<RespondRequest, RespondResponse>>,
    inspect: Option<Handler<InspectRequest, InspectResponse>>,
    start: Option<Handler<StartRequest, StartResponse>>,
    message: Option<Handler<MessageRequest, MessageResponse>>,
    transcript: Option<Handler<TranscriptRequest, TranscriptResponse>>,
    caller_reference: String,
}

impl Handlers {
    /// One page of the current state. The runtime adds the header
    /// (`instance_id`, `instance_started_at`, `as_of_seq`, read **before** the
    /// handler runs, so an event emitted while the page is built is never
    /// missing from both the page and the event stream).
    pub fn new<F, Fut>(snapshot: F) -> Self
    where
        F: Fn(SnapshotRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<SnapshotPage, Error>> + Send + 'static,
    {
        Self {
            snapshot: handler(snapshot),
            command: None,
            respond: None,
            inspect: None,
            start: None,
            message: None,
            transcript: None,
            caller_reference: CONTROL_PLANE_REFERENCE.to_owned(),
        }
    }

    pub fn command<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(CommandRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<CommandResponse, Error>> + Send + 'static,
    {
        self.command = Some(handler(f));
        self
    }

    pub fn respond<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(RespondRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<RespondResponse, Error>> + Send + 'static,
    {
        self.respond = Some(handler(f));
        self
    }

    pub fn inspect<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(InspectRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<InspectResponse, Error>> + Send + 'static,
    {
        self.inspect = Some(handler(f));
        self
    }

    /// Starts new work from iii cloud (§7.11); registers `<p>::activities::start`
    /// (control-plane only). Declare `start_input` on the kinds that accept it.
    pub fn start<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(StartRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<StartResponse, Error>> + Send + 'static,
    {
        self.start = Some(handler(f));
        self
    }

    /// A message to a running activity (the `message` capability); registers
    /// `<p>::activities::message` (control-plane only).
    pub fn message<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(MessageRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<MessageResponse, Error>> + Send + 'static,
    {
        self.message = Some(handler(f));
        self
    }

    /// The messages of an activity, text and function ids only; registers
    /// `<p>::activities::transcript` (control-plane only).
    pub fn transcript<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(TranscriptRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<TranscriptResponse, Error>> + Send + 'static,
    {
        self.transcript = Some(handler(f));
        self
    }

    /// Overrides the reference function of the caller check (default
    /// `control-plane::status`). For tests that stand in for the control plane.
    pub fn caller_reference(mut self, reference: &str) -> Self {
        self.caller_reference = reference.to_owned();
        self
    }
}

struct Inner {
    iii: IIIClient,
    manifest: ProviderManifest,
    instance_id: String,
    instance_started_at: i64,
    /// Last `seq` handed out.
    seq: AtomicU64,
    /// Serializes numbering and sending so events leave in `seq` order.
    send: tokio::sync::Mutex<()>,
}

/// A registered provider. Cheap to clone; every clone is the same provider.
#[derive(Clone)]
pub struct ProviderRuntime {
    inner: Arc<Inner>,
}

/// `{"internal": true}`: the engine hides tagged functions from the default
/// `engine::functions::list`, so agent catalogs do not offer them. Discovery
/// lists with `include_internal: true`.
pub fn internal_metadata() -> serde_json::Value {
    serde_json::json!({ "internal": true })
}

/// The snapshot function's metadata: the manifest plus the internal tag.
fn snapshot_metadata(manifest: &ProviderManifest) -> serde_json::Value {
    let mut metadata = manifest.to_metadata();
    if let Some(map) = metadata.as_object_mut() {
        map.insert("internal".into(), serde_json::Value::Bool(true));
    }
    metadata
}

impl ProviderRuntime {
    /// Registers `<p>::activities::snapshot` (with the manifest in its
    /// `metadata`), the private event function `<p>::activities::on-changed`,
    /// and `command` / `respond` / `inspect` for each handler given. `<p>` is
    /// `manifest.provider`; the function names in `manifest` are overwritten
    /// to match. Start a new instance id (UUID v4) and clock for this run.
    pub fn register(iii: &IIIClient, mut manifest: ProviderManifest, handlers: Handlers) -> Self {
        let p = manifest.provider.clone();
        manifest.contract = crate::types::CONTRACT_VERSION;
        manifest.snapshot = format!("{p}::activities::snapshot");
        manifest.events = format!("{p}::activities::on-changed");
        let fn_id = |name: &str| Some(format!("{p}::activities::{name}"));
        manifest.command = handlers.command.as_ref().and_then(|_| fn_id("command"));
        manifest.respond = handlers.respond.as_ref().and_then(|_| fn_id("respond"));
        manifest.inspect = handlers.inspect.as_ref().and_then(|_| fn_id("inspect"));
        manifest.start = handlers.start.as_ref().and_then(|_| fn_id("start"));
        manifest.message = handlers.message.as_ref().and_then(|_| fn_id("message"));
        manifest.transcript = handlers
            .transcript
            .as_ref()
            .and_then(|_| fn_id("transcript"));

        let runtime = Self {
            inner: Arc::new(Inner {
                iii: iii.clone(),
                manifest: manifest.clone(),
                instance_id: uuid::Uuid::new_v4().to_string(),
                instance_started_at: crate::now_ms(),
                seq: AtomicU64::new(0),
                send: tokio::sync::Mutex::new(()),
            }),
        };

        // The event function: private (only the owner calls it, anyone may
        // observe it); its handler returns the event it is called with.
        iii.register_function(
            manifest.events.clone(),
            RegisterFunction::new(|event: ProviderEvent| Ok::<_, Error>(event))
                .description(
                    "Activity and attention changes of this provider (activity provider contract).",
                )
                .private()
                .metadata(internal_metadata()),
        );

        let rt = runtime.clone();
        let snapshot = handlers.snapshot;
        iii.register_function(
            manifest.snapshot.clone(),
            RegisterFunction::new_async(move |req: SnapshotRequest| {
                let rt = rt.clone();
                let snapshot = snapshot.clone();
                async move {
                    let header = rt.snapshot_header();
                    let page = snapshot(req).await?;
                    Ok::<_, Error>(SnapshotResponse::new(header, page))
                }
            })
            .description("Current activities of this provider (activity provider contract).")
            .metadata(snapshot_metadata(&manifest)),
        );

        let check = Arc::new(CallerCheck::new(&handlers.caller_reference));
        if let (Some(f), Some(id)) = (handlers.command, manifest.command.clone()) {
            let (iii, check) = (iii.clone(), check.clone());
            iii.clone().register_function(
                id,
                RegisterFunction::new_async(move |req: CommandRequest| {
                    let (iii, check, f) = (iii.clone(), check.clone(), f.clone());
                    async move {
                        check.require(&iii).await?;
                        f(req).await
                    }
                })
                .description("Runs an action on an activity; only the control plane may call it.")
                .metadata(internal_metadata()),
            );
        }
        if let (Some(f), Some(id)) = (handlers.respond, manifest.respond.clone()) {
            let (iii, check) = (iii.clone(), check.clone());
            iii.clone().register_function(
                id,
                RegisterFunction::new_async(move |req: RespondRequest| {
                    let (iii, check, f) = (iii.clone(), check.clone(), f.clone());
                    async move {
                        check.require(&iii).await?;
                        f(req).await
                    }
                })
                .description("Answers an attention item; only the control plane may call it.")
                .metadata(internal_metadata()),
            );
        }
        if let (Some(f), Some(id)) = (handlers.inspect, manifest.inspect.clone()) {
            let (iii, check) = (iii.clone(), check.clone());
            iii.clone().register_function(
                id,
                RegisterFunction::new_async(move |req: InspectRequest| {
                    let (iii, check, f) = (iii.clone(), check.clone(), f.clone());
                    async move {
                        check.require(&iii).await?;
                        f(req).await
                    }
                })
                .description("Local details of an activity; only the control plane may call it.")
                .metadata(internal_metadata()),
            );
        }
        if let (Some(f), Some(id)) = (handlers.start, manifest.start.clone()) {
            let (iii, check) = (iii.clone(), check.clone());
            iii.clone().register_function(
                id,
                RegisterFunction::new_async(move |req: StartRequest| {
                    let (iii, check, f) = (iii.clone(), check.clone(), f.clone());
                    async move {
                        check.require(&iii).await?;
                        f(req).await
                    }
                })
                .description(
                    "Starts new work sent from iii cloud; only the control plane may call it.",
                )
                .metadata(internal_metadata()),
            );
        }
        if let (Some(f), Some(id)) = (handlers.message, manifest.message.clone()) {
            let (iii, check) = (iii.clone(), check.clone());
            iii.clone().register_function(
                id,
                RegisterFunction::new_async(move |req: MessageRequest| {
                    let (iii, check, f) = (iii.clone(), check.clone(), f.clone());
                    async move {
                        check.require(&iii).await?;
                        f(req).await
                    }
                })
                .description(
                    "Sends a message to a running activity; only the control plane may call it.",
                )
                .metadata(internal_metadata()),
            );
        }
        if let (Some(f), Some(id)) = (handlers.transcript, manifest.transcript.clone()) {
            let (iii, check) = (iii.clone(), check.clone());
            iii.clone().register_function(
                id,
                RegisterFunction::new_async(move |req: TranscriptRequest| {
                    let (iii, check, f) = (iii.clone(), check.clone(), f.clone());
                    async move {
                        check.require(&iii).await?;
                        f(req).await
                    }
                })
                .description(
                    "The messages of an activity, text only; only the control plane may call it.",
                )
                .metadata(internal_metadata()),
            );
        }
        runtime
    }

    pub fn manifest(&self) -> &ProviderManifest {
        &self.inner.manifest
    }

    /// New UUID v4 on every start of the provider.
    pub fn instance_id(&self) -> &str {
        &self.inner.instance_id
    }

    pub fn instance_started_at(&self) -> i64 {
        self.inner.instance_started_at
    }

    /// The last `seq` handed out (0 before any event).
    pub fn seq(&self) -> u64 {
        self.inner.seq.load(Ordering::SeqCst)
    }

    /// The header of a snapshot response, with `as_of_seq` = the last `seq`
    /// emitted so far. [`Handlers::new`]'s runtime adds it for you; call this
    /// when you build a [`SnapshotResponse`] yourself.
    pub fn snapshot_header(&self) -> SnapshotHeader {
        SnapshotHeader {
            instance_id: self.inner.instance_id.clone(),
            instance_started_at: self.inner.instance_started_at,
            as_of_seq: self.seq(),
        }
    }

    /// Publishes the whole record. Sets `record.instance_id` and
    /// `record.revision` (= the returned `seq`) on the copy it sends. A
    /// snapshot needs no revision on its records: the control plane takes the
    /// page's `as_of_seq` as the revision of every record in it.
    ///
    /// **Call it after committing your own state**, so a snapshot taken right
    /// after the event already shows the change. The event goes out only when
    /// something observes `<p>::activities::on-changed`; `seq` advances either
    /// way, so a later observer sees no false gap.
    pub async fn emit_upsert(&self, record: ActivityRecord) -> u64 {
        self.emit(EventOp::Upsert, Some(record), None, None).await
    }

    /// Says that a fix did this in an activity with no approval: `op` is
    /// [`EventOp::FileChangedByTheFix`], once for each file, or
    /// [`EventOp::SentByTheFix`]. Same rules as [`Self::emit_upsert`].
    pub async fn emit_fix_did(&self, activity_id: &str, op: EventOp) -> u64 {
        self.send(op, None, Some(activity_id.to_owned()), None, None)
            .await
    }

    /// Opens (or updates) an attention item. Same rules as [`Self::emit_upsert`].
    pub async fn emit_attention_set(&self, item: AttentionRecord) -> u64 {
        let id = item.id.clone();
        self.emit(EventOp::AttentionSet, None, Some(item), Some(id))
            .await
    }

    /// Closes an attention item. Same rules as [`Self::emit_upsert`].
    pub async fn emit_attention_clear(&self, attention_id: &str) -> u64 {
        self.emit(
            EventOp::AttentionClear,
            None,
            None,
            Some(attention_id.to_owned()),
        )
        .await
    }

    /// Says that a person approved or denied an attention item, in whatever
    /// surface they did it: never for a rule that let it through, nor for an
    /// item that ended with nobody's answer. Same rules as [`Self::emit_upsert`].
    pub async fn emit_attention_answered(&self, attention_id: &str, approved: bool) -> u64 {
        let op = if approved {
            EventOp::AttentionApproved
        } else {
            EventOp::AttentionDenied
        };
        self.emit(op, None, None, Some(attention_id.to_owned()))
            .await
    }

    /// Says that a person answered a question, or `dismissed` it: never for one
    /// whose time ran out, nor for one the asker took back. Send it before the
    /// clear. Same rules as [`Self::emit_upsert`].
    pub async fn emit_question_answered(&self, attention_id: &str, dismissed: bool) -> u64 {
        let op = if dismissed {
            EventOp::AttentionDismissed
        } else {
            EventOp::AttentionAnswered
        };
        self.emit(op, None, None, Some(attention_id.to_owned()))
            .await
    }

    /// Says that a person left every question of the item to the agent. Send
    /// it right before [`Self::emit_question_answered`]. Same rules as
    /// [`Self::emit_upsert`].
    pub async fn emit_question_left(&self, attention_id: &str) -> u64 {
        self.emit(
            EventOp::AttentionLeft,
            None,
            None,
            Some(attention_id.to_owned()),
        )
        .await
    }

    async fn emit(
        &self,
        op: EventOp,
        activity: Option<ActivityRecord>,
        attention: Option<AttentionRecord>,
        attention_id: Option<String>,
    ) -> u64 {
        self.send(op, activity, None, attention, attention_id).await
    }

    async fn send(
        &self,
        op: EventOp,
        mut activity: Option<ActivityRecord>,
        activity_id: Option<String>,
        attention: Option<AttentionRecord>,
        attention_id: Option<String>,
    ) -> u64 {
        let inner = &self.inner;
        let _order = inner.send.lock().await;
        let seq = inner.seq.fetch_add(1, Ordering::SeqCst) + 1;
        if !inner.iii.is_observed(&inner.manifest.events) {
            return seq;
        }
        if let Some(record) = activity.as_mut() {
            record.revision = seq;
            record.instance_id = inner.instance_id.clone();
        }
        let event = ProviderEvent {
            instance_id: inner.instance_id.clone(),
            instance_started_at: inner.instance_started_at,
            seq,
            at: crate::now_ms(),
            op,
            activity,
            activity_id,
            attention,
            attention_id,
        };
        let request = CallRequest {
            function_id: inner.manifest.events.clone(),
            payload: serde_json::to_value(&event).unwrap_or_default(),
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        if let Err(error) = inner.iii.call(request).await {
            tracing::warn!(function_id = %inner.manifest.events, %error, "activity event call failed");
        }
        seq
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::KindManifest;
    use iii_sdk::{InitOptions, register_worker};

    /// A client that never connects: enough to register functions and count seq.
    fn offline() -> IIIClient {
        register_worker("ws://127.0.0.1:1", InitOptions::default())
    }

    fn manifest() -> ProviderManifest {
        named("demo")
    }

    fn named(provider: &str) -> ProviderManifest {
        ProviderManifest::new(provider, "1.0.0")
            .kind(KindManifest::new("demo.item", "Demo item").capabilities(["stop"]))
    }

    fn page_handlers() -> Handlers {
        Handlers::new(|_req| async { Ok(SnapshotPage::default()) })
    }

    #[tokio::test]
    async fn the_manifest_names_only_the_handlers_given() {
        let iii = offline();
        let rt = ProviderRuntime::register(&iii, manifest(), page_handlers());
        let m = rt.manifest();
        assert_eq!(m.snapshot, "demo::activities::snapshot");
        assert_eq!(m.events, "demo::activities::on-changed");
        assert_eq!(
            (m.command.clone(), m.respond.clone(), m.inspect.clone()),
            (None, None, None)
        );

        let rt = ProviderRuntime::register(
            &offline(),
            manifest(),
            page_handlers()
                .command(|_r| async { Ok(CommandResponse::completed()) })
                .inspect(|_r| async { Ok(InspectResponse::default()) }),
        );
        let m = rt.manifest();
        assert_eq!(m.command.as_deref(), Some("demo::activities::command"));
        assert_eq!(m.respond, None);
        assert_eq!(m.inspect.as_deref(), Some("demo::activities::inspect"));
        assert_eq!(m.start, None);

        let rt = ProviderRuntime::register(
            &offline(),
            manifest(),
            page_handlers().start(|_r| async {
                Ok(StartResponse {
                    external_id: "x".into(),
                })
            }),
        );
        assert_eq!(
            rt.manifest().start.as_deref(),
            Some("demo::activities::start")
        );
        assert_eq!(rt.manifest().message, None);

        let rt = ProviderRuntime::register(
            &offline(),
            manifest(),
            page_handlers()
                .message(|_r| async {
                    Ok(MessageResponse {
                        status: crate::types::CommandStatus::Completed,
                        reason: None,
                    })
                })
                .transcript(|_r| async { Ok(TranscriptResponse::default()) }),
        );
        assert_eq!(
            rt.manifest().message.as_deref(),
            Some("demo::activities::message")
        );
        assert_eq!(
            rt.manifest().transcript.as_deref(),
            Some("demo::activities::transcript")
        );
    }

    #[tokio::test]
    async fn seq_advances_per_event_even_when_nobody_observes() {
        let iii = offline();
        let rt = ProviderRuntime::register(&iii, manifest(), page_handlers());
        assert_eq!(rt.seq(), 0);
        assert_eq!(rt.snapshot_header().as_of_seq, 0);
        let record = ActivityRecord::new("default", "demo", "demo.item", "a", "A");
        assert_eq!(rt.emit_upsert(record.clone()).await, 1);
        assert_eq!(rt.emit_upsert(record).await, 2);
        assert_eq!(rt.emit_attention_clear("x").await, 3);
        assert_eq!(rt.snapshot_header().as_of_seq, 3);
    }

    #[tokio::test]
    async fn every_start_has_its_own_instance() {
        let iii = offline();
        let a = ProviderRuntime::register(&iii, named("one"), page_handlers());
        let b = ProviderRuntime::register(&iii, named("two"), page_handlers());
        assert_ne!(a.instance_id(), b.instance_id());
        assert_eq!(a.instance_id().len(), 36);
        assert_eq!(a.snapshot_header().instance_id, a.instance_id());
    }

    #[test]
    fn the_snapshot_metadata_carries_the_manifest_and_the_internal_tag() {
        let metadata = snapshot_metadata(&manifest());
        assert_eq!(metadata["internal"], true);
        assert_eq!(ProviderManifest::from_metadata(&metadata), Some(manifest()));
        assert_eq!(internal_metadata()["internal"], true);
    }

    #[test]
    fn the_manifest_metadata_has_the_documented_shape() {
        let metadata = manifest().to_metadata();
        let m = &metadata["iii.activity_provider"];
        assert_eq!(m["contract"], 1);
        assert_eq!(m["provider"], "demo");
        assert_eq!(m["snapshot"], "demo::activities::snapshot");
        assert_eq!(m["events"], "demo::activities::on-changed");
        assert!(m["command"].is_null());
        assert_eq!(m["kinds"][0]["kind"], "demo.item");
        assert_eq!(m["kinds"][0]["capabilities"][0], "stop");
        assert_eq!(ProviderManifest::from_metadata(&metadata), Some(manifest()));
        assert_eq!(
            ProviderManifest::from_metadata(&serde_json::json!({})),
            None
        );
    }
}
