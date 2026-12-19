//! Registration of every `control-plane::*` function and event (ARCHITECTURE
//! §4.2). Request and response schemas come from the types in
//! [`crate::types`]. In this release the read functions answer from the
//! database (empty until providers are ingested); what a later phase builds
//! answers a correct empty shape, and the command and remote paths refuse with
//! the code `not_ready` until their phase lands.

use std::sync::Arc;

use iii_sdk::{Error, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::config;
use crate::ctx::Ctx;
use crate::store::StoreError;
use crate::types::*;

/// `status` is the reference function of the "only the control plane may call
/// this" checks (§5.3): providers and `system::processes::stop` look for the
/// worker that registers it.
pub const STATUS_FN: &str = "control-plane::status";

fn remote(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.into(),
        message: message.into(),
        stacktrace: None,
    }
}

fn db(error: StoreError) -> Error {
    remote("database_error", error.to_string())
}

fn not_ready(what: &str) -> Error {
    remote(
        "not_ready",
        format!("{what} is not available yet in this version of the control plane"),
    )
}

fn not_found(what: &str) -> Error {
    remote("not_found", format!("no such {what}"))
}

fn register<Req, Res, F>(iii: &IIIClient, ctx: &Arc<Ctx>, id: &str, description: &str, handler: F)
where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Res: Serialize + JsonSchema + Send + 'static,
    F: Fn(&Ctx, Req) -> Result<Res, Error> + Send + Sync + 'static,
{
    let ctx = ctx.clone();
    iii.register_function(
        format!("control-plane::{id}"),
        RegisterFunction::new(move |request: Req| handler(&ctx, request)).description(description),
    );
}

/// A private event function: its handler returns the event it is called with.
fn event<T>(iii: &IIIClient, id: &str, description: &str)
where
    T: Serialize + DeserializeOwned + JsonSchema + Send + 'static,
{
    iii.register_function(
        format!("control-plane::{id}"),
        RegisterFunction::new(|payload: T| Ok::<_, Error>(payload))
            .description(description)
            .private(),
    );
}

fn capabilities() -> ResourceCapabilities {
    ResourceCapabilities {
        hard_limits: false,
        admission: false,
        pressure: false,
    }
}

pub fn register_all(iii: &IIIClient, ctx: &Arc<Ctx>) {
    inventory(iii, ctx);
    control(iii, ctx);
    resources(iii, ctx);
    attention(iii, ctx);
    state(iii, ctx);
    federation(iii, ctx);
    events(iii);
}

fn inventory(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register(
        iii,
        ctx,
        "activities::list",
        "Lists what runs, or ran, on this machine.",
        |ctx, req: ListActivitiesRequest| {
            let (activities, cursor) = ctx
                .store
                .list_activities(&req.filter, req.order, req.cursor.as_deref(), req.limit)
                .map_err(db)?;
            Ok(ListActivitiesResponse {
                activities,
                cursor,
                cp_rev: ctx.store.cp_rev().map_err(db)?,
                status: ctx.state(),
            })
        },
    );
    register(
        iii,
        ctx,
        "activities::get",
        "One activity with its relations, usage and attention items.",
        |_, _: ActivityIdRequest| -> Result<Value, Error> { Err(not_found("activity")) },
    );
    register(
        iii,
        ctx,
        "activities::graph",
        "The activities around one, as nodes and relations.",
        |_, _: GraphRequest| {
            Ok(GraphResponse {
                nodes: vec![],
                edges: vec![],
            })
        },
    );
    register(
        iii,
        ctx,
        "activities::history",
        "Transitions of activities over time.",
        |_, _: HistoryRequest| {
            Ok(HistoryResponse {
                entries: vec![],
                cursor: None,
            })
        },
    );
    register(
        iii,
        ctx,
        "activities::explain",
        "Why an activity exists and what stopping it would affect.",
        |_, _: ActivityIdRequest| -> Result<Value, Error> { Err(not_found("activity")) },
    );
    register(
        iii,
        ctx,
        "relations::add",
        "Declares that one activity uses or depends on another.",
        |_, _: RelationRequest| -> Result<RelationResponse, Error> {
            Err(not_ready("Declaring relations"))
        },
    );
    register(
        iii,
        ctx,
        "relations::remove",
        "Removes a declared relation.",
        |_, _: RelationRequest| Ok(RemovedResponse { removed: false }),
    );
    register(
        iii,
        ctx,
        "projects::list",
        "Projects with their active and attention counts.",
        |_, _: Empty| Ok(ProjectsResponse { projects: vec![] }),
    );
}

fn control(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register(
        iii,
        ctx,
        "commands::preview",
        "Shows what an action would do before it runs.",
        |_, _: PreviewRequest| -> Result<Value, Error> { Err(not_ready("Commands")) },
    );
    register(
        iii,
        ctx,
        "commands::execute",
        "Runs a previewed action.",
        |_, _: ExecuteRequest| -> Result<Value, Error> { Err(not_ready("Commands")) },
    );
    register(
        iii,
        ctx,
        "commands::get",
        "One command and its result per activity.",
        |_, _: CommandIdRequest| -> Result<Value, Error> { Err(not_found("command")) },
    );
    register(
        iii,
        ctx,
        "commands::list",
        "The audit of commands, newest first.",
        |_, _: CommandsListRequest| {
            Ok(CommandsListResponse {
                commands: vec![],
                cursor: None,
            })
        },
    );
}

fn resources(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register(
        iii,
        ctx,
        "resources::summary",
        "Machine pressure, usage per project and the top consumers.",
        |_, _: Empty| {
            Ok(ResourcesSummary {
                machine: None,
                by_project: vec![],
                top: vec![],
                ports: vec![],
                cost_today: None,
                capabilities: capabilities(),
                system_worker: "missing".into(),
            })
        },
    );
    register(
        iii,
        ctx,
        "resources::usage",
        "CPU and memory over a window.",
        |_, req: UsageRequest| {
            let resolution = match req.window.as_str() {
                "30m" => "raw",
                "24h" => "minute",
                _ => "hour",
            };
            Ok(UsageResponse {
                series: vec![],
                resolution: resolution.into(),
            })
        },
    );
    register(
        iii,
        ctx,
        "resources::reservations",
        "Leases granted and waiting.",
        |_, _: Empty| Ok(ReservationsResponse { leases: vec![] }),
    );
    // An error makes the provider's admission client answer `unavailable`
    // (contract C9, decision D14): the provider goes on and records it.
    register(
        iii,
        ctx,
        "resources::request",
        "Asks to start work that may need to wait.",
        |_, _: ResourceRequest| -> Result<ResourceDecision, Error> {
            Err(not_ready("Admission control"))
        },
    );
    register(
        iii,
        ctx,
        "resources::release",
        "Gives a lease back.",
        |_, _: ReleaseRequest| Ok(ReleaseResponse { released: false }),
    );
}

fn attention(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register(
        iii,
        ctx,
        "attention::list",
        "Items that need a person.",
        |_, _: AttentionListRequest| {
            Ok(AttentionListResponse {
                items: vec![],
                open_count: 0,
                cursor: None,
            })
        },
    );
    register(
        iii,
        ctx,
        "attention::get",
        "One attention item.",
        |_, _: AttentionGetRequest| -> Result<Value, Error> { Err(not_found("attention item")) },
    );
    register(
        iii,
        ctx,
        "attention::respond",
        "Answers an attention item. People only.",
        |_, _: AttentionRespondRequest| -> Result<Value, Error> {
            Err(not_ready("Answering attention items"))
        },
    );
}

fn state(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register(
        iii,
        ctx,
        "providers::list",
        "The workers that publish activities.",
        |ctx, _: Empty| {
            Ok(ProvidersResponse {
                providers: ctx.store.providers().map_err(db)?,
            })
        },
    );
    register(
        iii,
        ctx,
        "providers::snapshot",
        "Forces a snapshot of one provider.",
        |_, _: ProviderSnapshotRequest| Ok(AppliedResponse { applied: 0 }),
    );
    register(
        iii,
        ctx,
        "policies::get",
        "The policies in force and what the machine can enforce.",
        |ctx, _: Empty| {
            Ok(PoliciesResponse {
                effective: config::current(&ctx.policy),
                enforceable: capabilities(),
                warnings: vec![],
            })
        },
    );
    register(
        iii,
        ctx,
        "status",
        "The state of the control plane.",
        |ctx, _: Empty| {
            let last = ctx.last_reconcile();
            Ok(StatusResponse {
                state: ctx.state(),
                machine_id: ctx.store.machine_id().map_err(db)?,
                providers: ctx.store.provider_count().map_err(db)? as u32,
                activities_active: ctx.store.active_count().map_err(db)? as u32,
                last_reconcile_at: last.map(|(at, _)| at),
                last_reconcile_ms: last.map(|(_, ms)| ms),
                schema_version: ctx.store.schema_version().map_err(db)?,
            })
        },
    );
}

fn federation(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register(
        iii,
        ctx,
        "federation::get",
        "What this machine shares with iii cloud, and what it allows.",
        |ctx, _: Empty| {
            let policy = config::current(&ctx.policy).federation;
            let machine_name = ctx
                .store
                .setting("machine_name")
                .map_err(db)?
                .unwrap_or_else(|| "This machine".into());
            Ok(FederationResponse {
                sharing: policy.sharing,
                machine_id: ctx.store.machine_id().map_err(db)?,
                machine_name,
                public_key: None,
                projects: vec![],
                remote_commands: policy.remote_commands,
                accept_work: AcceptWork {
                    enabled: policy.accept_work.enabled,
                    kinds: policy.accept_work.kinds,
                },
                fleet_budgets: policy.fleet_budgets,
                history_sync: policy.history_sync,
                fleet_allowance: None,
                link: CloudLink {
                    state: "signed_out".into(),
                },
            })
        },
    );
    register(
        iii,
        ctx,
        "federation::set",
        "Changes what is shared with iii cloud. People only.",
        |_, _: FederationSetRequest| -> Result<FederationResponse, Error> {
            Err(not_ready("Sharing with iii cloud"))
        },
    );
    register(
        iii,
        ctx,
        "federation::view",
        "What would leave this machine, as iii cloud sees it.",
        |ctx, _: Empty| {
            Ok(SharedViewResponse {
                revision: 0,
                machine_id: ctx.store.machine_id().map_err(db)?,
                activities: vec![],
            })
        },
    );
    register(
        iii,
        ctx,
        "federation::history",
        "Redacted history for sync.",
        |_, req: FederationHistoryRequest| {
            Ok(FederationHistoryResponse {
                entries: vec![],
                last_seq: req.after_seq,
            })
        },
    );
    register(
        iii,
        ctx,
        "federation::budgets",
        "Limits across machines, from iii cloud.",
        |_, _: FederationBudgetsRequest| Ok(AppliedFlag { applied: false }),
    );
    register(
        iii,
        ctx,
        "remote::execute",
        "Runs a command that iii cloud sent. Only the iii-cloud worker.",
        |_, _: RemoteExecuteRequest| -> Result<Value, Error> { Err(not_ready("Remote commands")) },
    );
}

fn events(iii: &IIIClient) {
    event::<ActivityEvent>(iii, "on-activity-created", "An activity appeared.");
    event::<ActivityEvent>(iii, "on-activity-changed", "An activity changed.");
    event::<ActivityEvent>(
        iii,
        "on-activity-finished",
        "An activity reached a final state.",
    );
    event::<HealthEvent>(iii, "on-health-changed", "An activity's health changed.");
    event::<PressureEvent>(
        iii,
        "on-resource-pressure",
        "Machine pressure changed level.",
    );
    event::<SampledEvent>(
        iii,
        "on-resources-sampled",
        "Resources were sampled (only while observed).",
    );
    event::<AttentionEvent>(
        iii,
        "on-attention-required",
        "An attention item was set or cleared.",
    );
    event::<CommandCompletedEvent>(iii, "on-command-completed", "A command settled.");
    event::<FederationChangedEvent>(
        iii,
        "on-federation-changed",
        "The shared view or the sharing settings changed.",
    );
}
