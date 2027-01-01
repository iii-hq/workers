//! `secrets::form::*` registration, and who may call what.
//!
//! An agent calls none of these: the harness refuses them whatever its
//! policy says, and here `fill`, `add`, `not-now` and `remove` take the
//! manager token, as every change made for the person does. `ask`, `scrub`
//! and `forget` are the harness's: it knows which conversation it is in,
//! and an answer to "is this text private?" would let anybody else guess.
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use serde_json::{Value, json};

use super::forms::{Added, Notice};
use super::readers::ReadersResponse;
use super::{
    AddRequest, AskRequest, AskResponse, FillRequest, FillResponse, ForgetRequest, ForgetResponse,
    FormChanged, FormRequest, FormView, HARNESS, ListRequest, ListResponse, NotNowRequest,
    RemoveResponse, ScrubRequest, ScrubResponse, form_codes, ids,
};
use crate::access::own_namespace;
use crate::api::{EmptyRequest, ResolveResponse};
use crate::error::{SecretsError, codes};
use crate::functions::{Ctx, register_fn};

pub const ON_CHANGED_DESCRIPTION: &str = "Called after a private form is asked, filled, put off, taken back, used or erased; returns the event: form_id, session_id, name, state and kept, never what was typed. Observe it with filters on input.form_id or input.session_id. Only the secrets worker calls it.";

/// How long the functions of this worker wait for who observes its forms.
const HEARD_WITHIN: Duration = Duration::from_secs(2);
const LOOK_AGAIN: Duration = Duration::from_millis(20);

/// Register `secrets::form::on-changed`, and go on when the engine has each of
/// its observers `active`. The harness has one. By that it hears that this worker
/// came, on the connection that the answers of the other workers come to it by:
/// what is registered after this cannot give out a value that it does not look for.
///
/// The SDK takes an observer in on a task of its own, so nothing else says when.
/// A worker that does not start is worse than one that is heard late: after
/// [`HEARD_WITHIN`] this goes on all the same.
pub async fn announce(ctx: &Ctx) {
    ctx.iii.register_function(
        ids::ON_CHANGED,
        RegisterFunction::new(|event: FormChanged| Ok::<_, Error>(event))
            .description(ON_CHANGED_DESCRIPTION)
            .private(),
    );
    let heard = async {
        while !all_taken_in(&ctx.iii).await {
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    };
    if tokio::time::timeout(HEARD_WITHIN, heard).await.is_err() {
        tracing::warn!(
            "secrets::form::on-changed is not observed yet by all who wait for it: the harness may hear late that this worker is there"
        );
    }
}

/// Whether the engine says that no observer waits for this worker to take it in.
/// One that does is `pending` without a reason, or with `OWNER_UNAVAILABLE` while
/// the engine does not have the function yet. Any other reason, and any other
/// state, is not for this worker to end.
async fn all_taken_in(iii: &IIIClient) -> bool {
    let observers = iii
        .call(CallRequest {
            function_id: "engine::observers::list".into(),
            payload: json!({ "function_id": ids::ON_CHANGED, "namespace": own_namespace(iii) }),
            action: None,
            timeout_ms: Some(HEARD_WITHIN.as_millis() as u64),
        })
        .await;
    let waits = |observer: &Value| {
        let reason = observer["reason"]["code"].as_str();
        observer["state"] == "pending" && matches!(reason, None | Some("OWNER_UNAVAILABLE"))
    };
    observers.is_ok_and(|list| {
        let observers = list["observers"].as_array();
        observers.is_some_and(|observers| !observers.iter().any(waits))
    })
}

/// Everything but the event, which [`announce`] registers.
pub fn register(ctx: &Arc<Ctx>) {
    register_fn::<AskRequest, AskResponse, _, _>(
        ctx,
        ids::ASK,
        "Ask the person for a key, a password or an address in a private form. What they type goes to this worker and to the worker named in `for`, and stays out of the conversation; you get { state: filled | refused | not_now | lapsed, ref: \"secret://NAME\", fields, checked } and write the ref wherever that worker takes the value. `title` is what it is about (\"Connect Quay\"); `why` is shown as your words, in quotation marks, after \"The agent asks for it\" (\"to take payments\"); `fields` can be left out for a worker that declares its own, or carry `id` and `suggested` for what you know; `check` a function that worker tries values with; `keep` until-removed, conversation or once. Your turn ends on the form.",
        ask,
    );
    register_fn::<AddRequest, FormView, _, _>(
        ctx,
        ids::ADD,
        "The person starts a private form in Settings, for one of secrets::form::readers. Takes the manager token.",
        add,
    );
    register_fn::<FormRequest, Option<FormView>, _, _>(
        ctx,
        ids::GET,
        "One private form as it is drawn: words, fields, state, whether its values are kept, until when and when they were last used; or null. Never a value.",
        get,
    );
    register_fn::<ListRequest, ListResponse, _, _>(
        ctx,
        ids::LIST,
        "What people gave in private forms and is still stored: who reads it, until when, last use. Never a value.",
        list,
    );
    register_fn::<EmptyRequest, ReadersResponse, _, _>(
        ctx,
        ids::READERS,
        "The connected workers that declare they read private values: what a form's `for` takes.",
        readers,
    );
    register_fn::<FillRequest, FillResponse, _, _>(
        ctx,
        ids::FILL,
        "The person's answer to a private form, on the app's own connection, with the manager token. The values are tried by the form's worker, then sealed; `refused` says why nothing was stored. On a form whose values are stored, replaces them.",
        fill,
    );
    register_fn::<NotNowRequest, FormView, _, _>(
        ctx,
        ids::NOT_NOW,
        "The person puts a private form off: from an app with the manager token, or through the harness, which may also take it back.",
        not_now,
    );
    register_fn::<FormRequest, RemoveResponse, _, _>(
        ctx,
        ids::REMOVE,
        "Erase what was typed in a private form. Takes the manager token.",
        remove,
    );
    register_fn::<ScrubRequest, ScrubResponse, _, _>(
        ctx,
        ids::SCRUB,
        "Only the harness: a worker's answer with every private value cut out, before it enters a conversation.",
        scrub,
    );
    register_fn::<ForgetRequest, ForgetResponse, _, _>(
        ctx,
        ids::FORGET,
        "Only the harness: conversations were deleted. Erases what was to stay as long as they did.",
        forget,
    );
}

impl Ctx {
    /// The harness, as the engine names the caller.
    async fn harness_only(
        &self,
        caller_worker_id: Option<&str>,
        refused: impl FnOnce() -> SecretsError,
    ) -> Result<(), SecretsError> {
        match self.callers.name_of(caller_worker_id).await?.as_deref() {
            Some(HARNESS) => Ok(()),
            _ => Err(refused()),
        }
    }

    fn noticed(&self, notices: Vec<Notice>) {
        for notice in notices {
            tracing::info!(
                name = notice.form.name,
                state = ?notice.form.state,
                kept = notice.form.kept,
                "private form changed"
            );
            emit(&self.iii, &notice.form);
            if let Some(event) = &notice.secret {
                self.changed(event);
            }
        }
    }
}

/// Calls `secrets::form::on-changed` with `event`, fire-and-forget, when
/// anything observes it.
fn emit(iii: &Arc<IIIClient>, event: &FormChanged) {
    if !iii.is_observed(ids::ON_CHANGED) {
        return;
    }
    let Ok(payload) = serde_json::to_value(event) else {
        return;
    };
    let iii = iii.clone();
    tokio::spawn(async move {
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(ids::ON_CHANGED, payload)
        };
        if let Err(error) = iii.call(request).await {
            tracing::warn!(error = %error, "secrets::form::on-changed call failed");
        }
    });
}

fn harness_task() -> SecretsError {
    SecretsError::new(codes::SECRET_FORBIDDEN, "only the harness calls this")
}

async fn ask(ctx: Arc<Ctx>, request: AskRequest) -> Result<AskResponse, SecretsError> {
    ctx.harness_only(request.caller_worker_id.as_deref(), || {
        SecretsError::new(form_codes::NOT_HERE, super::NOT_HERE_WORDS)
    })
    .await?;
    let (form, notices) = ctx.forms.ask(request).await?;
    ctx.noticed(notices);
    Ok(AskResponse {
        form_id: form.form_id,
        state: form.state,
    })
}

async fn add(ctx: Arc<Ctx>, request: AddRequest) -> Result<FormView, SecretsError> {
    ctx.manager_only(
        request.manager_token.as_ref(),
        request.caller_worker_id.as_deref(),
        "add a private value",
    )
    .await?;
    let (form, notices) = ctx
        .forms
        .add(Added {
            reader: request.reader,
            name: request.name,
            title: request.title,
            fields: request.fields,
        })
        .await?;
    ctx.noticed(notices);
    Ok(form)
}

async fn get(ctx: Arc<Ctx>, request: FormRequest) -> Result<Option<FormView>, SecretsError> {
    let (form, notices) = ctx.forms.get(&request.form_id).await?;
    ctx.noticed(notices);
    Ok(form)
}

async fn list(ctx: Arc<Ctx>, request: ListRequest) -> Result<ListResponse, SecretsError> {
    Ok(ListResponse {
        forms: ctx.forms.list(request.all).await?,
    })
}

async fn readers(ctx: Arc<Ctx>, _: EmptyRequest) -> Result<ReadersResponse, SecretsError> {
    Ok(ReadersResponse {
        readers: ctx.forms.readers().await?,
    })
}

async fn fill(ctx: Arc<Ctx>, request: FillRequest) -> Result<FillResponse, SecretsError> {
    ctx.manager_only(
        request.manager_token.as_ref(),
        request.caller_worker_id.as_deref(),
        "fill a private form",
    )
    .await?;
    let (response, notices) = ctx
        .forms
        .fill(&request.form_id, request.values, request.keep)
        .await?;
    ctx.noticed(notices);
    Ok(response)
}

async fn not_now(ctx: Arc<Ctx>, request: NotNowRequest) -> Result<FormView, SecretsError> {
    let person = ctx.manager.proves(request.manager_token.as_ref())?;
    if !person {
        ctx.harness_only(request.caller_worker_id.as_deref(), || {
            SecretsError::new(
                codes::SECRET_FORBIDDEN,
                "putting a private form off takes the manager token",
            )
        })
        .await?;
    }
    let withdrawn = request.withdrawn && !person;
    let (form, notices) = ctx.forms.close(&request.form_id, withdrawn).await?;
    ctx.noticed(notices);
    Ok(form)
}

async fn remove(ctx: Arc<Ctx>, request: FormRequest) -> Result<RemoveResponse, SecretsError> {
    ctx.manager_only(
        request.manager_token.as_ref(),
        request.caller_worker_id.as_deref(),
        "remove a private value",
    )
    .await?;
    let notices = ctx.forms.remove(&request.form_id).await?;
    let removed = !notices.is_empty();
    ctx.noticed(notices);
    Ok(RemoveResponse { removed })
}

async fn scrub(ctx: Arc<Ctx>, request: ScrubRequest) -> Result<ScrubResponse, SecretsError> {
    ctx.harness_only(request.caller_worker_id.as_deref(), harness_task)
        .await?;
    let (value, found, any) = ctx.forms.scrub(request.value).await?;
    if found.cut > 0 {
        tracing::info!(
            cut = found.cut,
            many = found.many,
            "private values cut out of a worker's answer"
        );
    }
    Ok(ScrubResponse {
        value,
        cut: found.cut,
        secrets: found.secrets,
        many: found.many,
        list: found.list,
        any,
    })
}

async fn forget(ctx: Arc<Ctx>, request: ForgetRequest) -> Result<ForgetResponse, SecretsError> {
    ctx.harness_only(request.caller_worker_id.as_deref(), harness_task)
        .await?;
    let (erased, notices) = ctx.forms.forget(&request.session_ids).await?;
    ctx.noticed(notices);
    Ok(ForgetResponse { erased })
}

/// `secrets::resolve` for a name a person's form holds.
pub(crate) async fn resolve(
    ctx: &Ctx,
    name: &str,
    caller_worker_id: Option<&str>,
) -> Result<ResolveResponse, SecretsError> {
    let caller = ctx.callers.name_of(caller_worker_id).await?;
    let resolved = ctx.forms.resolve(name, caller.as_deref()).await?;
    tracing::info!(
        name,
        caller = caller.as_deref().unwrap_or_default(),
        "private value resolved"
    );
    ctx.noticed(resolved.notice.into_iter().collect());
    Ok(ResolveResponse {
        name: name.to_owned(),
        value: resolved.value,
        fields: Some(resolved.fields),
    })
}
