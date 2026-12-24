//! `iii-cloud::secret` and `iii-cloud::secret::provide` (spec §5). The value
//! reaches iii cloud and the worktree's `.env` from the page only. It is never
//! logged, recorded, emitted or returned: this module has no `Debug` on it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;

use crate::check::{Selected, selected};
use crate::cloud::Req;
use crate::ctx::{Ctx, new_id, now};
use crate::error::{CloudError, Res, WorkerError};
use crate::place::{self, Chosen, Used};
use crate::tool;
use crate::types::*;

/// The longest name iii cloud stores.
const MAX_NAME: usize = 128;

/// Why a name the person typed on the page can't be a secret, in the person's words.
pub fn name_refusal(name: &str) -> Option<String> {
    if name.starts_with("III_") || name.starts_with("IIICLOUD_") {
        Some("Names that start with III_ or IIICLOUD_ are iii cloud's own.".into())
    } else if name.len() > MAX_NAME {
        Some(format!("A name can have at most {MAX_NAME} characters."))
    } else if !valid_name(name) {
        Some("iii cloud takes names of capital letters, digits and underscores that don't start with a digit.".into())
    } else {
        None
    }
}

pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= MAX_NAME
        && !name.starts_with("III_")
        && !name.starts_with("IIICLOUD_")
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Ask the person for a value (or annotate the row). Asking the same name
/// twice returns the open request.
pub async fn ask(ctx: &Arc<Ctx>, request: SecretAsk) -> Res<SecretRequest> {
    if !valid_name(&request.name) {
        return Err(CloudError::new(
            "NOT_A_SECRET",
            "`iii-cloud::secret` asks the person for the value of one secret the compose file reads. `name` is not a variable name. A decision goes to the person with `harness::ask`.",
        ));
    }
    // A database URL is never the person's to give: iii cloud makes the database.
    let external = request.external.unwrap_or(false);
    if crate::local::database_shaped(&request.name) && !external {
        return Err(CloudError::new(
            "DATABASE_FROM_CLOUD",
            format!(
                "Do not ask for {}: iii cloud creates the database. Add the `database` worker (package://database, `version: latest`) to the compose file and set `{}: ${{DATABASE_PRIMARY_URL}}` on the container that reads it. iii cloud creates a managed Postgres (pgvector included) when the deploy is confirmed; the run here starts a local one. Pass `external: true` only when the person chose a database outside iii cloud.",
                request.name, request.name
            ),
        ));
    }
    let sel = crate::check::selected_for(ctx, request.handoff_id.as_deref()).await?;
    let mode = request.mode.unwrap_or_default();
    // Asking for a value is for a name the compose file reads. A note (not needed) may name
    // one the file no longer reads, so only an ask is checked. No readable file: nothing to check.
    if mode == SecretMode::Ask
        && let Ok(manifest) = crate::values::manifest_of(ctx, &sel, None)
        && let Some(m) = crate::local::Manifest::load(&sel.workspace, Some(&manifest))
    {
        if !m.reads().iter().any(|u| u.name == request.name) {
            return Err(CloudError::new(
                "NOT_READ_BY_FILE",
                format!(
                    "`{}` is not read by {manifest}. Add `${{{}}}` where it is used first (or `secret://{}` where the project's `secrets` worker resolves it), or ask the person with `harness::ask`.",
                    request.name, request.name, request.name
                ),
            ));
        }
        // A managed state, queue or storage of the file: the deploy sets its names.
        if m.binds(&request.name) {
            return Err(CloudError::new(
                "BOUND_BY_CLOUD",
                format!(
                    "Do not ask for {}: iii cloud sets it at each deploy for the managed state, queue or storage worker {manifest} declares. The run here leaves it empty.",
                    request.name
                ),
            ));
        }
    }
    let existing = ctx.store.read(|s| {
        s.secrets
            .iter()
            .find(|r| {
                r.environment_id == sel.env.id
                    && r.name == request.name
                    && r.state == SecretState::Waiting
            })
            .cloned()
    });
    if let (Some(open), SecretMode::Ask) = (existing, mode) {
        return Ok(open);
    }
    let record = SecretRequest {
        id: new_id(),
        environment_id: sel.env.id.clone(),
        name: request.name.clone(),
        description: request.description,
        mode,
        state: if mode == SecretMode::Ask {
            SecretState::Waiting
        } else {
            SecretState::Noted
        },
        cloud: None,
        local: None,
        local_skipped: None,
        asked_at: now(),
        resolved_at: None,
        error: None,
        external,
        target: Some(sel),
    };
    ctx.store.update(|s| {
        // A new note for a name replaces the older rows of that name.
        s.secrets.retain(|r| {
            !(r.environment_id == record.environment_id
                && r.name == record.name
                && r.state != SecretState::Set)
        });
        s.secrets.insert(0, record.clone());
    });
    emit(ctx, &record);
    Ok(record)
}

pub fn emit(ctx: &Ctx, r: &SecretRequest) {
    let summary = match r.state {
        SecretState::Waiting => format!("{} is waiting for a value", r.name),
        SecretState::Set => format!("{} is set", r.name),
        SecretState::LeftEmpty => format!("{} was left empty", r.name),
        SecretState::Noted => format!("{} noted as {:?}", r.name, r.mode),
        SecretState::Failed => format!("{} could not be saved", r.name),
    };
    ctx.emit(
        EventKind::Secret,
        &r.id,
        r.state != SecretState::Waiting,
        summary,
        r,
    );
}

/// The request for a name the person adds on the page: no compose-file check (the person
/// may set any secret), refusals in the person's words. A database-shaped name that the
/// compose file does not bind is the person's own database, so it is `external` unless the page says otherwise.
async fn page_request(
    ctx: &Arc<Ctx>,
    request: &ProvideRequest,
    name: &str,
    chosen: &Chosen,
) -> Res<SecretRequest> {
    let sel = &chosen.sel;
    let bound = crate::values::manifest_of(ctx, sel, None)
        .ok()
        .and_then(|manifest| crate::local::Manifest::load(chosen.compose_dir()?, Some(&manifest)))
        .is_some_and(|m| m.binds(name));
    if bound {
        return Err(CloudError::new(
            "BOUND_BY_CLOUD",
            format!("iii cloud sets {name} itself at each deploy, so there is nothing to type."),
        ));
    }
    let open = ctx.store.read(|s| {
        s.secrets
            .iter()
            .find(|r| {
                r.environment_id == sel.env.id
                    && r.name == name
                    && matches!(r.state, SecretState::Waiting | SecretState::Failed)
            })
            .cloned()
    });
    if let Some(open) = open {
        return Ok(open);
    }
    let record = SecretRequest {
        id: new_id(),
        environment_id: sel.env.id.clone(),
        name: name.to_string(),
        description: request
            .description
            .clone()
            .unwrap_or_else(|| "Added on the Secrets & variables page.".into()),
        mode: SecretMode::Ask,
        state: SecretState::Waiting,
        cloud: None,
        local: None,
        local_skipped: None,
        asked_at: now(),
        resolved_at: None,
        error: None,
        external: request
            .external
            .unwrap_or_else(|| crate::local::database_shaped(name)),
        target: Some(sel.clone()),
    };
    ctx.store.update(|s| s.secrets.insert(0, record.clone()));
    emit(ctx, &record);
    Ok(record)
}

/// The page's call: the value goes to the cloud and to `.env`.
pub async fn provide(ctx: &Arc<Ctx>, mut request: ProvideRequest) -> Res<SecretRequest> {
    // Before the by-name request: a call with no value leaves no stray waiting request.
    let leave_empty = request.leave_empty.unwrap_or(false);
    if leave_empty == request.value.is_some() {
        return Err(CloudError::invalid("send either value or leave_empty"));
    }
    let asked = |ctx: &Ctx, id: &str| {
        ctx.store
            .read(|s| s.secrets.iter().find(|r| r.id == id).cloned())
            .ok_or_else(|| CloudError::invalid("no such request"))
    };
    // The environment the call names, or that of a request made when nothing here ran it.
    let mut chosen = None;
    let _one;
    if request.request_id.is_empty() {
        let name = request
            .name
            .clone()
            .ok_or_else(|| CloudError::invalid("send request_id or name"))?;
        if let Some(why) = name_refusal(&name) {
            return Err(CloudError::new("NAME_NOT_ALLOWED", why));
        }
        let at = place::chosen_to_write(ctx, request.environment_id.as_deref()).await?;
        // Two at once for a name: one request, and the value written last is the one that stays.
        _one = name_lock(&at.sel.env.id, &name).lock_owned().await;
        request.request_id = page_request(ctx, &request, &name, &at).await?.id;
        chosen = Some(at);
    } else {
        let current = asked(ctx, &request.request_id)?;
        let env = current.environment_id.as_str();
        if request.environment_id.as_deref().is_some_and(|e| e != env) {
            return Err(CloudError::invalid(
                "this request is of another environment: ask for the value again",
            ));
        }
        let elsewhere = |t: &Selected| t.workspace.as_os_str().is_empty();
        if request.environment_id.is_some() || current.target.as_ref().is_some_and(elsewhere) {
            chosen = Some(place::chosen_to_write(ctx, Some(env)).await?);
        } else {
            // One that was asked for before another environment was taken into use.
            place::may_write(&Chosen::here(ctx), env)?;
        }
        _one = name_lock(env, &current.name).lock_owned().await;
    }
    // Read under the lock: whoever answered it meanwhile, answered it.
    let current = asked(ctx, &request.request_id)?;
    if !matches!(current.state, SecretState::Waiting | SecretState::Failed) {
        return Err(CloudError::invalid("the request is already resolved"));
    }
    let mut next = current.clone();
    next.error = None;
    if let Some(value) = request.value.as_deref() {
        if value.len() >= 3 {
            ctx.known_secrets.lock().unwrap().push(value.to_string());
        }
        // The request's own environment, not the one selected now. A request
        // stored before it kept its target: only while that one is still selected.
        let mut sel = match (current.target.clone(), &chosen) {
            // The worktree it was asked for in, when it was.
            (Some(target), None) => target,
            (Some(target), Some(at)) if !target.workspace.as_os_str().is_empty() => {
                crate::check::Selected {
                    workspace: target.workspace,
                    ..at.sel.clone()
                }
            }
            (_, Some(at)) => at.sel.clone(),
            (None, None) => selected(ctx)?,
        };
        if sel.env.id != current.environment_id {
            return Err(CloudError::invalid(
                "this request is of another environment: ask for the value again",
            ));
        }
        // The manifest dir may have changed in the cloud since the environment was
        // selected: write the `.env` where it is now.
        if let Some(fresh) = crate::status::refresh_environment(ctx, &sel).await {
            sel.env = fresh;
        }
        let mut written = write_value(
            ctx,
            &sel,
            &current.name,
            "secret",
            value,
            sel.env.manifest.as_deref(),
            true,
        )
        .await;
        if let Some(at) = &chosen {
            written = at.told(written);
        }
        written.cloud_error = written.cloud_error.map(place::owner);
        // A key whose permission does not cover variables: the value is not in the cloud.
        let mut key_refused = false;
        next.error = match &written.cloud_error {
            Some(e) if e.code == place::ASK_AN_OWNER => Some(e.to_worker_error()),
            Some(e) if e.code == "NEEDS_BROWSER_SIGN_IN" || e.status == Some(403) => {
                key_refused = true;
                // A 403 of a browser session is the role, not the key.
                let by_key = ctx.conn().await.method == Some(Method::ApiKey)
                    || e.code == "NEEDS_BROWSER_SIGN_IN";
                Some(WorkerError {
                    code: if by_key {
                        "NEEDS_BROWSER_SIGN_IN"
                    } else {
                        "ROLE_REQUIRED"
                    }
                    .into(),
                    message: if by_key {
                        "This API key cannot write variables. Sign in to iii cloud in the browser, or set the value on iii cloud's website.".into()
                    } else {
                        crate::values::refusal_text(ctx, e)
                    },
                    status: e.status,
                    fix: None,
                })
            }
            // The cloud's own sentence (it never quotes a value), or "didn't answer".
            Some(e) => Some(WorkerError {
                code: e.code.clone(),
                message: crate::values::refusal_text(ctx, e),
                status: e.status,
                fix: None,
            }),
            None => None,
        };
        next.cloud = Some(match (&written.cloud_error, key_refused) {
            (None, _) => CloudOutcome::Set,
            (Some(_), true) => CloudOutcome::Skipped,
            (Some(_), false) => CloudOutcome::Failed,
        });
        next.local = Some(written.local);
        next.local_skipped = written.skipped;
        if let Some(e) = written.local_error {
            next.error.get_or_insert(e);
        }
        let failed = next.cloud == Some(CloudOutcome::Failed) || next.error.is_some();
        next.state = if key_refused {
            // Never "set" when the cloud did not take it: the request stays open.
            SecretState::Waiting
        } else if failed {
            SecretState::Failed
        } else {
            SecretState::Set
        };
    } else {
        next.state = SecretState::LeftEmpty;
        // iii cloud keeps the value it has: only the run here goes without one.
        let there = current.cloud.filter(|c| *c == CloudOutcome::Set);
        next.cloud = there.or(Some(CloudOutcome::Skipped));
        next.local = Some(LocalOutcome::Skipped);
        next.local_skipped = None;
    }
    next.resolved_at =
        (!matches!(next.state, SecretState::Failed | SecretState::Waiting)).then(now);
    ctx.store.update(|s| {
        // The person's own value replaces what the agent had filled.
        if next.state == SecretState::Set
            && let Some(marks) = s.auto_filled.get_mut(&next.environment_id)
        {
            marks.remove(&next.name);
        }
        if let Some(slot) = s.secrets.iter_mut().find(|r| r.id == next.id) {
            *slot = next.clone();
        }
    });
    emit(ctx, &next);
    Ok(next)
}

/// Whether the run takes `value` for `name` from its `.env`.
pub(crate) fn run_takes(m: &crate::local::Manifest, name: &str, value: &str) -> bool {
    // An empty value is what the run takes anyway for a name whose default is empty.
    let mut optional = match value.is_empty() {
        true => vec![],
        false => crate::local::empty_default_variables(m),
    };
    optional.extend(crate::local::required_variables(m));
    optional.iter().any(|n| n == name)
}

/// What [`write_value`] did. Holds no value.
pub struct Written {
    /// The cloud's refusal: its code and status (its text is never shown).
    pub cloud_error: Option<CloudError>,
    pub local: LocalOutcome,
    /// Why `local` is `Skipped`.
    pub skipped: Option<LocalSkip>,
    /// The run's `.env` could not be written.
    pub local_error: Option<WorkerError>,
}

/// Write `value` for `name` (`secret` or `variable`) in `sel`'s environment:
/// one PUT to iii cloud, then the run's `.env` in `manifest`'s folder of the
/// workspace when the compose file reads `${NAME}` (with `local_fallback`,
/// also when the cloud did not take it). Never into a tracked `.env`, never a value of several lines. The value is not logged,
/// kept or returned.
/// Whether a write iii cloud did not acknowledge may still have reached it: the connection broke
/// (`CLOUD_UNREACHABLE`), the cloud failed (5xx) or its 2xx could not be read. A definite refusal
/// (4xx) did not land.
pub fn write_may_have_landed(e: &CloudError) -> bool {
    e.code == "CLOUD_UNREACHABLE"
        || e.status
            .is_some_and(|s| s >= 500 || (200..300).contains(&s))
}

pub async fn write_value(
    ctx: &Ctx,
    sel: &Selected,
    name: &str,
    kind: &str,
    value: &str,
    manifest: Option<&str>,
    local_fallback: bool,
) -> Written {
    let mut put = Req::post(
        format!(
            "/teams/{}/environments/{}/variables/{name}",
            sel.team_id, sel.env.id
        ),
        json!({ "type": kind, "value": value }),
    );
    put.verb = Some(reqwest::Method::PUT);
    let cloud_error = ctx.call(&put).await.err();
    // A write whose outcome is unknown may have landed: the checks before it are stale as well.
    if cloud_error.as_ref().is_none_or(write_may_have_landed) {
        mark_values_saved(ctx, &sel.env.id);
    }
    if sel.workspace.as_os_str().is_empty() {
        return Written {
            cloud_error,
            local: LocalOutcome::Skipped,
            skipped: Some(LocalSkip::NoRunHere),
            local_error: None,
        };
    }
    let env_file = place::env_file(&sel.workspace, manifest);
    // A `${NAME}` the run needs, and a `${NAME:-}` too once iii cloud has a value for it
    // (the run takes that one from the folder then): the value typed on the page reaches
    // the run's `.env` as well. (`wanted` below counts a cloud write that succeeded.)
    let loaded = crate::local::Manifest::load(&sel.workspace, manifest);
    // What reads the name isn't known then: it may be the vault alone.
    let unread = match &loaded {
        Some(_) => None,
        None => {
            let file = manifest.unwrap_or("worker-compose.yaml");
            crate::local::Manifest::left_out(&sel.workspace, file)
        }
    };
    // A name read only through the `secrets` worker goes to its vault, never to a `.env`.
    let vault_only = loaded.as_ref().is_some_and(|m| m.only_in_vault(name));
    let run_needs = loaded.as_ref().is_some_and(|m| run_takes(m, name, value));
    // A value of the vault never lands on disk: not even as the fallback of a write iii cloud refused.
    let wanted = !vault_only
        && unread.is_none()
        && match cloud_error {
            None => run_needs,
            Some(_) => local_fallback,
        };
    // A value of several lines (a key file) is for iii cloud only: `.env` can't hold it.
    let skip_multiline = value.contains(['\n', '\r', '\0']);
    // Exit 1 is "not tracked" and 0 "tracked"; anything else (no repository, no git) is unknown,
    // which keeps it out too.
    let tracked = || async {
        tool::run(
            "git",
            // Literal: the folder's name may hold `[` or `*`.
            &[
                "--literal-pathspecs",
                "ls-files",
                "--error-unmatch",
                &env_file.to_string_lossy(),
            ],
            Some(&sel.workspace),
            None,
            "TOOL_MISSING",
        )
        .await
        .ok()
        .and_then(|o| match o.code {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        })
    };
    let skip = if !wanted {
        Some(if vault_only {
            LocalSkip::Vault
        } else if cloud_error.is_some() {
            LocalSkip::CloudFailed
        } else {
            LocalSkip::NotRead
        })
    } else if skip_multiline {
        Some(LocalSkip::MultiLine)
    } else {
        match tracked().await {
            Some(false) => None,
            Some(true) => Some(LocalSkip::Tracked),
            None => Some(LocalSkip::NoRepository),
        }
    };
    let (local, skipped, local_error) = match (skip, unread) {
        (Some(LocalSkip::NotRead), Some(why)) => (
            LocalOutcome::Skipped,
            Some(LocalSkip::WriteFailed),
            Some(
                CloudError::new(
                    "LOCAL_NOT_SAVED",
                    format!("{why} So {name} isn't written to the `.env` of the run here."),
                )
                .to_worker_error(),
            ),
        ),
        (Some(why), _) => (LocalOutcome::Skipped, Some(why), None),
        // Looked at again now: the folder may have been put to another environment while iii cloud answered.
        (None, _) => match write_here(ctx, sel, manifest, name, value) {
            Ok(true) => (LocalOutcome::Set, None, None),
            Ok(false) => (LocalOutcome::Skipped, Some(LocalSkip::NoRunHere), None),
            Err(e) => (
                LocalOutcome::Skipped,
                Some(LocalSkip::WriteFailed),
                Some(e.to_worker_error()),
            ),
        },
    };
    Written {
        cloud_error,
        local,
        skipped,
        local_error,
    }
}

/// A value reached iii cloud for `env_id` now: the checks before it are of another plan.
pub(crate) fn mark_values_saved(ctx: &Ctx, env_id: &str) {
    ctx.store.update(|s| {
        s.values_saved_at.insert(env_id.to_string(), now());
    });
}

/// One writer per name of an environment at a time, whichever call it comes from (`secret::provide`, `values::save`,
/// `secret::generate`, `auto::fill`): the person's own value and a generated one never cross. Held until what waits
/// for the name is answered.
pub(crate) fn name_lock(env_id: &str, name: &str) -> Arc<tokio::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock, Weak};
    type Names = HashMap<(String, String), Weak<tokio::sync::Mutex<()>>>;
    static LOCKS: OnceLock<Mutex<Names>> = OnceLock::new();
    let locks = LOCKS.get_or_init(Default::default).lock();
    let mut locks = locks.unwrap_or_else(|e| e.into_inner());
    locks.retain(|_, l| l.strong_count() > 0);
    let slot = locks.entry((env_id.to_string(), name.to_string()));
    let slot = slot.or_default();
    slot.upgrade().unwrap_or_else(|| {
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        *slot = Arc::downgrade(&lock);
        lock
    })
}

/// One writer per `.env` at a time: two secrets provided together both land.
fn env_lock(path: &Path) -> std::sync::Arc<std::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static LOCKS: OnceLock<Mutex<HashMap<std::path::PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(path.to_path_buf())
        .or_default()
        .clone()
}

/// How often a write starts over because what was used here changed meanwhile.
const AGAIN: usize = 5;

/// Writes the value into the environment's `.env`; not when that one is another environment's (false). Nothing is read
/// from the disk while the records are held, for everything here waits for them: whose the file is and what it will say
/// is found before, and they are held only to see that nothing of it changed and to put the file in its place.
fn write_here(
    ctx: &Ctx,
    sel: &Selected,
    manifest: Option<&str>,
    name: &str,
    value: &str,
) -> Res<bool> {
    let path = place::env_file(&sel.workspace, manifest);
    let lock = env_lock(&path);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..AGAIN {
        let used = ctx.store.read(Used::of);
        if used.is_anothers(&sel.env.id, manifest, &sel.workspace) {
            return Ok(false);
        }
        let ready = with_line(&path, name, value)?;
        if let Some(done) = ready.put_while(&ctx.store, &used) {
            return done.map(|()| true);
        }
    }
    Err(CloudError::new(
        "LOCAL_NOT_SAVED",
        format!("The projects in use here keep changing, so {name} wasn't written to its `.env`."),
    ))
}

/// A `.env` as it will be, beside the one it replaces. Gone when it isn't put there.
struct Ready {
    path: PathBuf,
    beside: PathBuf,
}

impl Ready {
    fn put(&self) -> Res<()> {
        std::fs::rename(&self.beside, &self.path).map_err(|e| not_written(&self.path, &e))
    }

    /// Puts it in its place, unless what was used here is no longer what it was made for.
    fn put_while(&self, store: &crate::store::Store, used: &Used) -> Option<Res<()>> {
        store.read(|s| (Used::of(s) == *used).then(|| self.put()))
    }
}

impl Drop for Ready {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.beside);
    }
}

fn not_written(path: &Path, e: &std::io::Error) -> CloudError {
    // One of this worker's own says it in plain words.
    let why = match e.kind() {
        std::io::ErrorKind::Other => e.to_string(),
        kind => kind.to_string(),
    };
    CloudError::new(
        "INVALID_REQUEST",
        format!("cannot write {}: {why}", path.display()),
    )
}

/// Replace `NAME=...` in place or append it. Atomic, mode 0600, serialized per file.
pub fn set_env_line(path: &Path, name: &str, value: &str) -> Res<()> {
    let lock = env_lock(path);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    with_line(path, name, value)?.put()
}

/// The file at `path` with the value in it, still beside it.
fn with_line(path: &Path, name: &str, value: &str) -> Res<Ready> {
    if value.contains(['\n', '\r', '\0']) {
        return Err(CloudError::invalid("the value must fit on one line"));
    }
    let io = |e: std::io::Error| not_written(path, &e);
    // Only a missing file starts empty: an unreadable or non-UTF-8 one is left alone.
    let current = match crate::bounded::text(path, crate::bounded::WRITTEN) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(io(e)),
    };
    // As written, else in single quotes, else in double quotes with `"` escaped:
    // the first that `parse_env` reads back as the value.
    let reads_back = |text: &str| {
        crate::local::parse_env(text)
            .into_iter()
            .find(|(n, _)| n == name)
            .is_some_and(|(_, v)| v == value)
    };
    let not_saved = || {
        CloudError::new(
            "LOCAL_NOT_SAVED",
            format!(
                "{name} can't be written to {} so that it reads back the same.",
                path.display()
            ),
        )
    };
    let line = [
        value.to_string(),
        format!("'{value}'"),
        format!("\"{}\"", value.replace('"', "\\\"")),
    ]
    .into_iter()
    .map(|v| format!("{name}={v}"))
    .find(|l| reads_back(l))
    .ok_or_else(not_saved)?;
    // One line for the name: the first is replaced, later ones (which would win) go.
    let mut replaced = false;
    let mut lines: Vec<String> = vec![];
    for l in current.lines() {
        let key = l
            .trim_start()
            .strip_prefix("export ")
            .unwrap_or(l.trim_start());
        if !key.split_once('=').is_some_and(|(k, _)| k.trim() == name) {
            lines.push(l.to_string());
        } else if !replaced {
            replaced = true;
            lines.push(line.clone());
        }
    }
    if !replaced {
        lines.push(line);
    }
    let text = lines.join("\n") + "\n";
    if !reads_back(&text) {
        return Err(not_saved());
    }
    let ready = Ready {
        path: path.to_path_buf(),
        beside: path.with_file_name(".env.tmp"),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    // One that was left there, or put there to lead elsewhere, isn't written to.
    let _ = std::fs::remove_file(&ready.beside);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&ready.beside).map_err(io)?;
    file.write_all(text.as_bytes()).map_err(io)?;
    Ok(ready)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn folder(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".env");
        std::fs::write(&file, text).unwrap();
        (dir, file)
    }

    fn recent(folder: &Path, environment: &str) -> RecentProject {
        serde_json::from_value(json!({
            "path": folder, "repository": "acme/courier", "cloud_project_id": environment, "cloud_project_name": "courier",
            "team_id": null, "team_name": null, "environment_id": environment, "environment_name": null, "mode": "checkout",
            "used_at": "2026-12-23T00:00:00Z"
        }))
        .unwrap()
    }

    /// The folder is put to another environment after the look at whose its `.env` is, and before the write.
    #[test]
    fn what_was_made_for_another_use_of_the_folder_is_not_put_there() {
        let (dir, file) = folder("CITY=Natal\n");
        let store = Store::open(&dir.path().join("data"));
        store.update(|s| s.remember_project(recent(dir.path(), "test")));
        let used = store.read(Used::of);
        let changes: [fn(&mut crate::store::State, RecentProject); 3] = [
            |s, web| s.remember_project(web),
            |s, _| s.note_compose_file("web", Some("web/worker-compose.yaml")),
            |s, _| s.recent_projects.clear(),
        ];
        let mut used = used;
        for change in changes {
            let ready = with_line(&file, "CITY", "Recife").unwrap();
            store.update(|s| change(s, recent(dir.path(), "web")));
            assert!(ready.put_while(&store, &used).is_none());
            drop(ready);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "CITY=Natal\n");
            assert!(!dir.path().join(".env.tmp").exists());
            used = store.read(Used::of);
        }
        // Another change is none of this.
        let ready = with_line(&file, "CITY", "Recife").unwrap();
        store.update(|s| s.variables.clear());
        ready.put_while(&store, &used).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "CITY=Recife\n");
    }

    /// What stands where the new file is written may lead elsewhere.
    #[test]
    fn a_link_where_the_new_file_is_written_is_not_written_through() {
        let (dir, file) = folder("CITY=Natal\n");
        let other = dir.path().join("other");
        std::fs::write(&other, "the person's\n").unwrap();
        std::os::unix::fs::symlink(&other, dir.path().join(".env.tmp")).unwrap();
        set_env_line(&file, "CITY", "Recife").unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "the person's\n");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "CITY=Recife\n");
        assert!(!file.is_symlink());
    }
}
