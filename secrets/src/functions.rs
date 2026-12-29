//! `secrets::*` registration and the bus-facing half of each handler.
//!
//! Payloads are parsed here rather than by the SDK so a malformed request is
//! answered with a fixed message: serde's own errors quote the offending
//! input, which for `value` (or a key pasted into `name`) is a credential.
use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, InvocationCtx, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::access::{CallerDirectory, sole_consumer};
use crate::api::{
    AccessRequest, BackendReferencesRequest, BackendReferencesResponse, CompareAndSetRequest,
    CompareAndSetResponse, DeleteResponse, DetectRequest, DetectResponse, EmptyRequest,
    ImportRequest, ListResponse, NameRequest, OnceForgetResponse, OnceHandedOutResponse,
    OnceRequest, OnceSetRequest, OnceSetResponse, OnceStatusResponse, ResolveRequest,
    ResolveResponse, SecretMeta, SetRequest, StatusResponse, StoreKind, ids,
};
use crate::detect::{Detector, SourceKind};
use crate::envwatch::EnvWatch;
use crate::error::{SecretsError, codes};
use crate::events::{self, ChangedEvent};
use crate::manager::ManagerToken;
use crate::names::{parse_reference, validate_name};
use crate::once::{Taken, is_once_id};
use crate::secret::SecretString;
use crate::store::{Store, validate_detect_names};
use crate::vault::SecretRecord;

/// Where the request types read the caller's connection id.
const CALLER_FIELD: &str = "_caller_worker_id";

/// Everything a handler needs.
pub struct Ctx {
    pub iii: Arc<IIIClient>,
    pub store: Arc<Store>,
    pub callers: CallerDirectory,
    /// What lets a call change any secret.
    pub manager: ManagerToken,
    pub detector: Detector,
    /// Follows the env file the store reads; replaced when the configuration
    /// points it elsewhere ([`crate::envwatch::follow`]).
    pub env_watch: std::sync::Mutex<Option<EnvWatch>>,
}

impl Ctx {
    /// The detector, reading the env file the configuration names now.
    async fn detector(&self) -> Detector {
        Detector {
            dotenv: self.store.dotenv_path().await,
            ..self.detector.clone()
        }
    }

    /// Creating, sharing, importing and writing a secret with `secrets::set`
    /// take the manager token. A worker writes its own secrets with
    /// `secrets::compare-and-set`; otherwise it could add itself to a
    /// secret's consumers and resolve it, or give a consumer a value of its
    /// choosing.
    async fn manager_only(
        &self,
        token: Option<&SecretString>,
        caller_worker_id: Option<&str>,
        what: &str,
    ) -> Result<(), SecretsError> {
        if self.manager.proves(token)? {
            return Ok(());
        }
        // The name only words the message, so a failed lookup is no reason
        // to answer anything but the refusal.
        let caller = self.callers.name_of(caller_worker_id).await.ok().flatten();
        Err(self.refused(caller.as_deref(), what))
    }

    fn refused(&self, caller: Option<&str>, what: &str) -> SecretsError {
        let who = caller.map_or_else(
            || "this caller".to_owned(),
            |name| format!("worker `{name}`"),
        );
        SecretsError::new(
            codes::SECRET_FORBIDDEN,
            format!(
                "{who} may not {what} without the manager token ({}). A worker writes its own secrets with secrets::compare-and-set",
                self.manager.hint()
            ),
        )
    }

    /// Log one change and call `secrets::on-changed` with it.
    pub fn changed(&self, event: &ChangedEvent) {
        tracing::info!(name = event.name, action = ?event.action, "secret changed");
        events::emit(&self.iii, event);
    }
}

/// Under the vault lock: nobody writes into, or shares, a secret a worker
/// created for its own use. That worker is its consumer, and could have taken
/// the name before the person stored a key under it.
fn not_worker_created(record: Option<&SecretRecord>) -> Result<(), SecretsError> {
    match record.and_then(|record| record.created_by.as_deref()) {
        Some(creator) => Err(SecretsError::new(
            codes::SECRET_FORBIDDEN,
            format!(
                "worker `{creator}` created this secret and is its consumer; delete it first, or use another name"
            ),
        )),
        None => Ok(()),
    }
}

/// Register `secrets::on-changed` and every function.
pub fn register(ctx: &Arc<Ctx>) {
    events::register(&ctx.iii);
    register_fn::<SetRequest, SecretMeta, _, _>(
        ctx,
        ids::SET,
        "Store a credential under NAME (create, or rotate an existing one) and return its metadata. store \"vault\" (default) encrypts it, referenced as secret://NAME; store \"env\" writes NAME=value to the project's .env, referenced as env://NAME. The value is never returned by this or any metadata function. Omitted consumers keep the current allowlist ([] for a new secret).",
        set,
    );
    register_fn::<CompareAndSetRequest, CompareAndSetResponse, _, _>(
        ctx,
        ids::COMPARE_AND_SET,
        "Atomically replace a vault secret if its value matches expected; null expects absence. Only an authorized consumer may update; creation requires the calling worker as the only consumer (others take the manager token). Existing consumers are preserved. Returns only swapped, never a value.",
        compare_and_set,
    );
    register_fn::<AccessRequest, SecretMeta, _, _>(
        ctx,
        ids::ACCESS,
        "Replace the list of worker names allowed to resolve a secret; [] revokes everyone. With store \"env\", shares the environment variable NAME (env://NAME), whether or not it is set yet.",
        access,
    );
    register_fn::<NameRequest, DeleteResponse, _, _>(
        ctx,
        ids::DELETE,
        "Delete a secret and revoke every consumer's access to it. With store \"env\", stops sharing the variable; its value stays in .env.",
        delete,
    );
    register_fn::<BackendReferencesRequest, BackendReferencesResponse, _, _>(
        ctx,
        ids::BACKEND_REFERENCES,
        "Only the configured backend worker may list the references this vault holds for it. No secret names, consumers or values.",
        backend_references,
    );
    register_fn::<NameRequest, Option<SecretMeta>, _, _>(
        ctx,
        ids::GET,
        "One secret's metadata (masked hint, fingerprint, consumers, timestamps; for store \"env\", where the variable is read from), or null. Never the value.",
        get,
    );
    register_fn::<EmptyRequest, ListResponse, _, _>(
        ctx,
        ids::LIST,
        "Every secret's metadata: vault secrets, then shared environment variables (masked hint, consumers, timestamps). Never a value.",
        list,
    );
    register_fn::<ResolveRequest, ResolveResponse, _, _>(
        ctx,
        ids::RESOLVE,
        "Return the value behind secret://NAME (the vault) or env://NAME (the project's .env, else this worker's environment) to a worker listed in its consumers; anyone else gets SECRET_FORBIDDEN. The caller is identified by the engine, not by the request. A one-use value (secret://once.<id>) goes to its reader once, and only with the `for` it was saved with; after that it is SECRET_USED.",
        resolve,
    );
    register_fn::<OnceSetRequest, OnceSetResponse, _, _>(
        ctx,
        ids::ONCE_SET,
        "Save 1 to 8 values that one worker may each resolve once, each for the purpose its `for` names, until they expire. A field takes a `value`, or `from`: the name of a saved secret, whose value the reader then gets without becoming a consumer. Returns a reference per field, never a value. A request_id is used once (ONCE_EXISTS). A typed value is kept apart from the vault: it is in no list and no other worker keeps it. Of a saved secret only the name is kept.",
        once_set,
    );
    register_fn::<OnceRequest, OnceStatusResponse, _, _>(
        ctx,
        ids::ONCE_STATUS,
        "What became of the one-use values saved under a request_id: unknown, saved, used, expired or forgotten, with their references. Never a value.",
        once_status,
    );
    register_fn::<EmptyRequest, OnceHandedOutResponse, _, _>(
        ctx,
        ids::ONCE_HANDED_OUT,
        "Which saved secrets went to a worker once because the person chose them: name, ref, worker and at, for each secret the last ten times, the newest first. Never a value or what it was for.",
        once_handed_out,
    );
    register_fn::<OnceRequest, OnceForgetResponse, _, _>(
        ctx,
        ids::ONCE_FORGET,
        "Remove the one-use values of a request_id that nobody has read yet. If none were saved so far, a save under that id is refused for a day (ONCE_EXISTS). Calling it again changes nothing.",
        once_forget,
    );
    register_fn::<DetectRequest, DetectResponse, _, _>(
        ctx,
        ids::DETECT,
        "Look for existing values of the given env var names in this worker's environment, the project's .env and the user's login shell. Reports masked hints and whether each equals the stored value; never a value.",
        detect,
    );
    register_fn::<ImportRequest, SecretMeta, _, _>(
        ctx,
        ids::IMPORT,
        "Store a value found by secrets::detect: the worker re-reads it from the named source itself, so it never passes through the caller. With store \"env\", a value found in .env or this worker's environment is shared as it is, and one from the login shell is copied into .env.",
        import,
    );
    register_fn::<EmptyRequest, StatusResponse, _, _>(
        ctx,
        ids::STATUS,
        "Where the vault lives, where the master key comes from (III_SECRETS_KEY or a key file outside the project), how many secrets are stored, and the .env the env store uses. `key` tells whether the master key can be used now: `{ok, reason?, key_file?, env_var, fix?}`, with `reason` one of inside_project, missing, no_master_key (nothing stored yet, not a fault), malformed or no_location, and `fix` one shell line for the engine's host when one line repairs it safely (it creates a key file outside the project, owner-only). Answers whatever state the key is in, without changing anything (file permissions included).",
        status,
    );
}

fn register_fn<Req, Resp, F, Fut>(
    ctx: &Arc<Ctx>,
    id: &'static str,
    description: &'static str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Ctx>, Req) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Resp, SecretsError>> + Send + 'static,
{
    let shared = ctx.clone();
    let handler = Arc::new(handler);
    let registration = RegisterFunction::new_async(move |payload: Value| {
        let ctx = shared.clone();
        let handler = handler.clone();
        async move {
            let payload = with_caller(payload, iii_sdk::current_invocation().as_ref());
            let request = parse_request::<Req>(payload)?;
            match handler(ctx, request).await {
                Ok(response) => Ok::<Resp, Error>(response),
                Err(error) => {
                    tracing::debug!(function = id, code = error.code, "request refused");
                    Err(error.into())
                }
            }
        }
    })
    .description(description)
    .request_format(schema::<Req>())
    .response_format(schema::<Resp>())
    // An observer gets a copy of the input and output: a value, or a key
    // pasted into any other field. Changes are announced by secrets::on-changed.
    .observable(false);
    let registration = match id {
        ids::BACKEND_REFERENCES => registration.metadata(serde_json::json!({"internal": true})),
        // Kept off the traces page. The engine still tells whoever asks it.
        ids::ONCE_HANDED_OUT => registration.metadata(serde_json::json!({"trace_hidden": true})),
        _ => registration,
    };
    ctx.iii.register_function(id, registration);
}

pub fn schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("schema serializes")
}

/// `payload` with `_caller_worker_id` set to the connection the engine says
/// made the call, which travels outside the payload, or without the field when
/// the engine names none: an id in the payload is never believed.
///
/// An activation names no caller. An observer chose this function as its
/// target, and on a call through one the engine reports the host's connection:
/// taking that would lend the host's rights to whoever placed the observer.
fn with_caller(mut payload: Value, invocation: Option<&InvocationCtx>) -> Value {
    if let Value::Object(fields) = &mut payload {
        fields.remove(CALLER_FIELD);
        let id = invocation
            .filter(|invocation| invocation.activation.is_none())
            .and_then(|invocation| invocation.caller.as_ref()?.worker_id.clone());
        if let Some(id) = id {
            fields.insert(CALLER_FIELD.to_owned(), Value::String(id));
        }
    }
    payload
}

/// Deserialize without quoting the input back: only a missing field is
/// named, every other mismatch gets the same fixed message.
///
/// Only an object is a request, or nothing at all. serde also reads a struct
/// from an array, where [`with_caller`] has no field to set.
pub fn parse_request<T: DeserializeOwned>(payload: Value) -> Result<T, SecretsError> {
    let payload = match payload {
        Value::Null => Value::Object(Default::default()),
        payload @ Value::Object(_) => payload,
        _ => return Err(SecretsError::invalid_request("request must be an object")),
    };
    serde_json::from_value(payload).map_err(|error| {
        let text = error.to_string();
        let missing = text
            .strip_prefix("missing field `")
            .and_then(|rest| rest.split('`').next())
            .filter(|field| field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        SecretsError::invalid_request(match missing {
            Some(field) => format!("missing field `{field}`"),
            None => "request does not match the function's request schema".to_owned(),
        })
    })
}

async fn set(ctx: Arc<Ctx>, request: SetRequest) -> Result<SecretMeta, SecretsError> {
    ctx.manager_only(
        request.manager_token.as_ref(),
        request.caller_worker_id.as_deref(),
        "set a secret",
    )
    .await?;
    let (meta, event) = match request.store {
        StoreKind::Vault => {
            ctx.store
                .set_checked(
                    &request.name,
                    &request.value,
                    request.consumers,
                    request.description,
                    &not_worker_created,
                )
                .await?
        }
        StoreKind::Env => {
            ctx.store
                .set_env(
                    &request.name,
                    Some(&request.value),
                    request.consumers,
                    request.description,
                )
                .await?
        }
    };
    ctx.changed(&event);
    Ok(meta)
}

async fn compare_and_set(
    ctx: Arc<Ctx>,
    request: CompareAndSetRequest,
) -> Result<CompareAndSetResponse, SecretsError> {
    // A worker-backed swap's budget counts from here, the caller lookup
    // included.
    let started = std::time::Instant::now();
    let manager = ctx.manager.proves(request.manager_token.as_ref())?;
    let caller = ctx
        .callers
        .name_of(request.caller_worker_id.as_deref())
        .await?;
    let event = ctx
        .store
        .compare_and_set_checked(
            &request.name,
            request.expected.as_ref(),
            &request.value,
            request.consumers,
            caller.as_deref(),
            !manager,
            started,
        )
        .await?;
    if let Some(event) = &event {
        ctx.changed(event);
    }
    Ok(CompareAndSetResponse {
        swapped: event.is_some(),
    })
}

async fn access(ctx: Arc<Ctx>, request: AccessRequest) -> Result<SecretMeta, SecretsError> {
    ctx.manager_only(
        request.manager_token.as_ref(),
        request.caller_worker_id.as_deref(),
        "share a secret",
    )
    .await?;
    // Taking consumers away is always the person's to do, even from a secret
    // a worker created; adding any is not.
    let narrows = |record: Option<&SecretRecord>| {
        record.is_some_and(|record| {
            request.consumers.iter().all(|name| {
                record.consumers.iter().any(|c| c == name.trim()) || name.trim().is_empty()
            })
        })
    };
    let (meta, event) = match request.store {
        StoreKind::Vault => {
            ctx.store
                .access_checked(&request.name, request.consumers.clone(), |record| {
                    if narrows(record) {
                        Ok(())
                    } else {
                        not_worker_created(record)
                    }
                })
                .await?
        }
        StoreKind::Env => {
            ctx.store
                .set_env(&request.name, None, Some(request.consumers), None)
                .await?
        }
    };
    ctx.changed(&event);
    Ok(meta)
}

async fn delete(ctx: Arc<Ctx>, request: NameRequest) -> Result<DeleteResponse, SecretsError> {
    let manager = ctx.manager.proves(request.manager_token.as_ref())?;
    // Without the token, a worker may delete a vault secret it is the only
    // consumer of, as it is under the vault lock.
    let caller = if manager {
        None
    } else {
        ctx.callers
            .name_of(request.caller_worker_id.as_deref())
            .await?
    };
    let event = match request.store {
        StoreKind::Vault if manager => ctx.store.delete(&request.name).await?,
        StoreKind::Vault => {
            ctx.store
                .delete_checked(&request.name, |record| match record {
                    Some(record) if sole_consumer(&record.consumers, caller.as_deref()) => Ok(()),
                    _ => Err(ctx.refused(
                        caller.as_deref(),
                        "delete a secret it is not the only consumer of",
                    )),
                })
                .await?
        }
        StoreKind::Env if manager => ctx.store.delete_env(&request.name).await?,
        StoreKind::Env => return Err(ctx.refused(caller.as_deref(), "stop sharing a variable")),
    };
    if let Some(event) = &event {
        ctx.changed(event);
    }
    Ok(DeleteResponse {
        deleted: event.is_some(),
    })
}

async fn get(ctx: Arc<Ctx>, request: NameRequest) -> Result<Option<SecretMeta>, SecretsError> {
    match request.store {
        StoreKind::Vault => ctx.store.get(&request.name).await,
        StoreKind::Env => ctx.store.get_env(&request.name).await,
    }
}

async fn backend_references(
    ctx: Arc<Ctx>,
    request: BackendReferencesRequest,
) -> Result<BackendReferencesResponse, SecretsError> {
    let caller = ctx
        .callers
        .name_of(request.caller_worker_id.as_deref())
        .await?;
    let references = ctx.store.backend_references(caller.as_deref()).await?;
    Ok(BackendReferencesResponse { references })
}

async fn list(ctx: Arc<Ctx>, _: EmptyRequest) -> Result<ListResponse, SecretsError> {
    Ok(ListResponse {
        secrets: ctx.store.list_all().await?,
        once_from: true,
    })
}

async fn resolve(ctx: Arc<Ctx>, request: ResolveRequest) -> Result<ResolveResponse, SecretsError> {
    let (store, name) = parse_reference(&request.reference)?;
    // A bare NAME may be a raw credential a caller forgot to wrap: name it in
    // errors only once it is known to be a stored secret's name.
    let consumers = match store {
        StoreKind::Vault => match ctx.store.consumers_of(name).await? {
            Some(consumers) => consumers,
            None if is_once_id(name) => return resolve_once(&ctx, name, &request).await,
            None => {
                return Err(SecretsError::new(
                    codes::SECRET_NOT_FOUND,
                    "no secret is stored under that reference",
                ));
            }
        },
        StoreKind::Env => ctx.store.env_consumers_of(name).await?.unwrap_or_default(),
    };
    let caller = if consumers.is_empty() {
        None
    } else {
        ctx.callers
            .name_of(request.caller_worker_id.as_deref())
            .await?
    };
    let value = match store {
        StoreKind::Vault => ctx.store.resolve(name, caller.as_deref()).await?,
        StoreKind::Env => ctx.store.resolve_env(name, caller.as_deref()).await?,
    };
    tracing::info!(
        name,
        store = ?store,
        caller = caller.as_deref().unwrap_or_default(),
        "secret resolved"
    );
    Ok(ResolveResponse {
        name: name.to_owned(),
        value,
        once: false,
        open: false,
    })
}

async fn resolve_once(
    ctx: &Ctx,
    id: &str,
    request: &ResolveRequest,
) -> Result<ResolveResponse, SecretsError> {
    let caller = ctx
        .callers
        .name_of(request.caller_worker_id.as_deref())
        .await?;
    let taken = ctx
        .store
        .once_take(id, caller.as_deref(), request.bound_to.as_ref())
        .await?;
    tracing::info!(
        id,
        caller = caller.as_deref().unwrap_or_default(),
        "one-use value handed out"
    );
    if let Some(event) = &taken.handed_out {
        tracing::info!(
            name = event.name,
            reference = event.reference,
            worker = event.worker,
            "saved secret handed out once"
        );
        events::emit_handed_out(&ctx.iii, event);
    }
    Ok(one_use(id, taken))
}

fn one_use(id: &str, taken: Taken) -> ResolveResponse {
    ResolveResponse {
        name: id.to_owned(),
        value: taken.value,
        once: true,
        open: taken.open,
    }
}

async fn once_set(ctx: Arc<Ctx>, request: OnceSetRequest) -> Result<OnceSetResponse, SecretsError> {
    ctx.manager_only(
        request.manager_token.as_ref(),
        request.caller_worker_id.as_deref(),
        "save a one-use value",
    )
    .await?;
    ctx.store.once_set(request).await
}

async fn once_status(
    ctx: Arc<Ctx>,
    request: OnceRequest,
) -> Result<OnceStatusResponse, SecretsError> {
    ctx.store.once_status(&request.request_id).await
}

async fn once_forget(
    ctx: Arc<Ctx>,
    request: OnceRequest,
) -> Result<OnceForgetResponse, SecretsError> {
    let forgotten = ctx.store.once_forget(&request.request_id).await?;
    Ok(OnceForgetResponse { forgotten })
}

async fn once_handed_out(
    ctx: Arc<Ctx>,
    _: EmptyRequest,
) -> Result<OnceHandedOutResponse, SecretsError> {
    Ok(OnceHandedOutResponse {
        handed_out: ctx.store.handed_out().await?,
    })
}

async fn detect(ctx: Arc<Ctx>, request: DetectRequest) -> Result<DetectResponse, SecretsError> {
    let names = validate_detect_names(request.names)?;
    let found = ctx.detector().await.scan(&names).await;
    ctx.store.compare(&names, &found).await
}

async fn import(ctx: Arc<Ctx>, request: ImportRequest) -> Result<SecretMeta, SecretsError> {
    ctx.manager_only(
        request.manager_token.as_ref(),
        request.caller_worker_id.as_deref(),
        "import a secret",
    )
    .await?;
    validate_name(&request.name)?;
    let names = [request.name.clone()];
    let found = ctx
        .detector()
        .await
        .read(request.source, &names)
        .await
        .into_iter()
        .find(|found| found.name == request.name)
        .ok_or_else(|| {
            SecretsError::new(
                codes::SOURCE_NOT_FOUND,
                format!(
                    "`{}` has no value in {}",
                    request.name,
                    serde_json::to_value(request.source)
                        .ok()
                        .and_then(|kind| kind.as_str().map(str::to_owned))
                        .unwrap_or_default()
                ),
            )
        })?;
    let (meta, event) = match request.store {
        StoreKind::Vault => {
            ctx.store
                .set_checked(
                    &request.name,
                    &found.value,
                    request.consumers,
                    request.description,
                    &not_worker_created,
                )
                .await?
        }
        // Already in `.env` or this worker's environment: share it as it is.
        StoreKind::Env if request.source != SourceKind::LoginShell => {
            ctx.store
                .set_env(&request.name, None, request.consumers, request.description)
                .await?
        }
        StoreKind::Env => {
            ctx.store
                .set_env(
                    &request.name,
                    Some(&found.value),
                    request.consumers,
                    request.description,
                )
                .await?
        }
    };
    ctx.changed(&event);
    Ok(meta)
}

async fn status(ctx: Arc<Ctx>, _: EmptyRequest) -> Result<StatusResponse, SecretsError> {
    // The answer names the token's file, so the file must be there: it may
    // have been deleted to replace the token. A failure is reported by the
    // call that needs it.
    let _ = ctx.manager.current();
    ctx.store.status(ctx.manager.info()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_sdk::{Activation, Caller};
    use serde_json::json;

    #[test]
    fn parse_errors_never_quote_the_payload() {
        let error =
            parse_request::<SetRequest>(json!({"name":"A","value": 1234567890123u64})).unwrap_err();
        assert_eq!(error.code, codes::INVALID_REQUEST);
        assert!(!error.message.contains("1234567890123"), "{error}");
        let error = parse_request::<SetRequest>(json!({"name":"A"})).unwrap_err();
        assert_eq!(error.message, "missing field `value`");
        let error = parse_request::<ImportRequest>(json!({"name":"A","source":"sk-live-pasted"}))
            .unwrap_err();
        assert!(!error.message.contains("sk-live-pasted"), "{error}");
        // Neither a value of the wrong shape nor an unknown field.
        for once in [
            json!({"request_id":"r","reader":"ide","fields":[{"name":"a","value":["sk-live-pasted"]}]}),
            json!({"request_id":"r","reader":"ide","fields":[],"sk-live-pasted":1}),
            json!({"request_id":"r","reader":"ide","fields":"sk-live-pasted"}),
            // `for` belongs to a field; beside them it would bind nothing.
            json!({"request_id":"r","reader":"ide","fields":[],"for":"sk-live-pasted"}),
        ] {
            let error = parse_request::<OnceSetRequest>(once).unwrap_err();
            assert_eq!(error.code, codes::INVALID_REQUEST);
            assert!(!error.message.contains("sk-live-pasted"), "{error}");
        }
        parse_request::<EmptyRequest>(Value::Null).unwrap();
    }

    #[test]
    fn a_one_use_value_is_answered_as_one() {
        for open in [false, true] {
            let taken = Taken {
                value: "made-up".into(),
                open,
                handed_out: None,
            };
            let answer = one_use("once.00112233445566778899aabbccddeeff", taken);
            assert!(answer.once);
            assert_eq!(answer.open, open);
        }
    }

    #[test]
    fn only_an_object_is_a_request() {
        fn refused<T: DeserializeOwned>() {
            for payload in [json!([]), json!(["A"]), json!("A"), json!(1), json!(true)] {
                let error = parse_request::<T>(payload).err().unwrap();
                assert_eq!(error.code, codes::INVALID_REQUEST);
                assert_eq!(error.message, "request must be an object");
            }
        }
        refused::<ResolveRequest>();
        refused::<CompareAndSetRequest>();
        refused::<SetRequest>();
        refused::<AccessRequest>();
        refused::<NameRequest>();
        refused::<ImportRequest>();
        refused::<DetectRequest>();
        refused::<OnceSetRequest>();
        refused::<OnceRequest>();
        refused::<EmptyRequest>();
    }

    #[test]
    fn the_caller_is_the_one_the_engine_names_outside_the_payload() {
        let invocation = |worker_id: Option<&str>, activation| InvocationCtx {
            function_id: ids::RESOLVE.into(),
            invocation_id: "i-1".into(),
            caller: Some(Caller {
                worker_id: worker_id.map(str::to_owned),
                ..Caller::default()
            }),
            activation,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        };
        let caller = |invocation: Option<InvocationCtx>| {
            let sent = json!({"ref":"secret://A","_caller_worker_id":"sent"});
            let payload = with_caller(sent, invocation.as_ref());
            parse_request::<ResolveRequest>(payload)
                .unwrap()
                .caller_worker_id
        };
        assert_eq!(
            caller(Some(invocation(Some("w-1"), None))).as_deref(),
            Some("w-1")
        );
        assert_eq!(caller(Some(invocation(None, None))), None);
        assert_eq!(caller(None), None);
        let activation = Activation {
            observer_id: "o-1".into(),
            activation_id: None,
        };
        assert_eq!(
            caller(Some(invocation(Some("host"), Some(activation)))),
            None
        );
    }
}
