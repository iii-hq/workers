//! `iii-cloud::values` and `iii-cloud::values::save`: the names the compose
//! file reads, where each value can come from, and the page's save. A value
//! from a file or typed by the person is never logged, stored, emitted or
//! returned: `values` answers file names and flags only, and the save's input
//! types have no `Debug`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::check::{Selected, selected};
use crate::cloud::Req;
use crate::ctx::{Ctx, now};
use crate::error::{CloudError, Res, WorkerError};
use crate::local::{Manifest, confined, manifest_path, parse_env};
use crate::place::{self, Chosen};
use crate::types::*;

/// An env file larger than this is not read.
pub(crate) const MAX_ENV_FILE: u64 = 1 << 20;
/// A value larger than this is refused.
const MAX_VALUE: usize = 64 << 10;
/// Why a name `secret::valid_name` refuses can't be saved.
const INVALID_NAME: &str = "iii cloud takes names of A-Z, 0-9 and _ (at most 128) that don't start with a digit or with III_ or IIICLOUD_: rename it in the compose file.";

/// What iii cloud stores for a name (`GET .../variables`).
pub(crate) struct Stored {
    pub(crate) kind: String,
    pub(crate) set: bool,
    pub(crate) value: Option<String>,
    pub(crate) updated_at: Option<String>,
    /// The containers iii cloud says read it.
    required_by: Vec<String>,
    /// It is unset, and its default is empty.
    empty_default: bool,
}

pub(crate) async fn stored(
    ctx: &Ctx,
    team_id: &str,
    env_id: &str,
) -> Option<HashMap<String, Stored>> {
    let body = ctx
        .call(&Req::get(format!(
            "/teams/{team_id}/environments/{env_id}/variables"
        )))
        .await
        .ok()?;
    let mut out = HashMap::new();
    for v in body.get("variables").and_then(Value::as_array)? {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let Some(name) = s("name") else { continue };
        let kind = s("type").unwrap_or_else(|| "variable".into());
        out.insert(
            name,
            Stored {
                set: s("status").as_deref() == Some("set"),
                // A secret's value never leaves iii cloud; a variable's may be shown.
                value: (kind == "variable").then(|| s("value")).flatten(),
                updated_at: s("updated_at"),
                required_by: v
                    .get("required_by")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str().map(str::to_owned))
                    .collect(),
                empty_default: s("status").as_deref() == Some("empty_default"),
                kind,
            },
        );
    }
    Some(out)
}

/// The compose file a call means: the request's, else the latest check's
/// when it is of this environment, else the environment's.
pub(crate) fn manifest_of(ctx: &Ctx, sel: &Selected, asked: Option<&str>) -> Res<String> {
    let manifest = asked
        .map(str::to_owned)
        .or_else(|| {
            ctx.store
                .read(|s| s.work_file(&sel.env.id, sel.env.manifest.as_deref()))
        })
        .or_else(|| sel.env.manifest.clone())
        .unwrap_or_else(|| "worker-compose.yaml".into());
    if !manifest_path(&manifest) || confined(&manifest).is_none() {
        return Err(CloudError::invalid(
            "manifest must be a worker-compose*.yaml of the repository, from its root",
        ));
    }
    Ok(manifest)
}

/// The env files a compose file's values may come from, in suggestion order,
/// each with whether it is preselected: `.env.<env>`, `.env.production`
/// (preselected only for production), `.env.local`, `.env`. Each from the
/// manifest's folder, else the repository root: the first file of a name wins.
/// `.env.example` is never read.
fn env_files(root: &Path, manifest: &str, env: &EnvironmentInfo) -> Vec<(String, bool)> {
    let mut names: Vec<(String, bool)> = vec![];
    if let Some(own) = own_file(env) {
        names.push((own, true));
    }
    if env.name != "production" {
        names.push((".env.production".into(), env.production));
    }
    names.push((".env.local".into(), true));
    names.push((".env".into(), true));
    names
        .into_iter()
        .filter_map(|(name, preselect)| Some((located(root, manifest, &name)?, preselect)))
        .collect()
}

/// `name` in the manifest's folder, else at the repository root: the first
/// that is a plain file inside `root`, or a pipe there, from the root.
fn located(root: &Path, manifest: &str, name: &str) -> Option<String> {
    let dir = Path::new(manifest).parent().unwrap_or(Path::new(""));
    [dir.join(name), PathBuf::from(name)]
        .into_iter()
        .find(|rel| env_inside(root, rel).is_some())
        .map(|rel| rel.to_string_lossy().into_owned())
}

/// The values the run here takes from the person's folder (`checkout`) for
/// the `wanted` names: from `.env.<env>`, `.env.local`, `.env`, then
/// `.env.production`, the first file that has the name. Each as (name,
/// value, file). The same file rules as `values`. The values are for the
/// run's environment only: never stored, logged or returned.
pub fn fill_here(
    checkout: &Path,
    manifest: &str,
    env: &EnvironmentInfo,
    wanted: &[String],
) -> Vec<(String, String, String)> {
    let mut order: Vec<String> = own_file(env).into_iter().collect();
    for n in [".env.local", ".env", ".env.production"] {
        if !order.iter().any(|o| o == n) {
            order.push(n.into());
        }
    }
    let mut out: Vec<(String, String, String)> = vec![];
    for file in order.iter().filter_map(|n| located(checkout, manifest, n)) {
        for (name, value) in read_env(checkout, &file).unwrap_or_default() {
            if wanted.contains(&name) && !out.iter().any(|(n, _, _)| *n == name) {
                out.push((name, value, file.clone()));
            }
        }
    }
    out
}

/// The names the env files `files` (from the repository root) hold in `root`. Names only: an unreadable or
/// absent file has none.
pub fn names_in(root: &Path, files: &[String]) -> Vec<String> {
    files
        .iter()
        .filter_map(|f| read_env(root, f))
        .flatten()
        .map(|(k, _)| k)
        .collect()
}

/// The names the run here needs that its own `.env` lacks: `${NAME}` with no
/// default, never iii's own, a binding or a database URL (the run makes its
/// databases, and a production one must never be used here). Only what the compose file
/// interpolates: a name only an `env_file`'s example lists reaches its container from that file,
/// never from the compose process, so no value of the folder's `.env` files is taken for it.
fn run_needs(m: &Manifest, have: &[String], cloud_set: &[String]) -> Vec<String> {
    let mut interpolated: Vec<String> = vec![];
    for u in m.variable_uses().0 {
        if u.default.is_none() && !interpolated.contains(&u.name) {
            interpolated.push(u.name);
        }
    }
    interpolated
        .into_iter()
        .chain(applying_empty_defaults(m, cloud_set))
        .filter(|n| {
            !n.starts_with("IIICLOUD_")
                && !n.starts_with("III_")
                && !m.binds(n)
                && (!crate::local::database_shaped(n) || cloud_set.contains(n))
                && !have.contains(n)
        })
        .collect()
}

/// What iii cloud has or will have for the environment: the plan's names with status `set`
/// plus the databases the person chose to keep outside iii cloud. The one list the local
/// rules, the run and the check read.
pub fn cloud_has(ctx: &Ctx, env_id: &str, plan: Option<&Value>) -> Vec<String> {
    let mut names = plan.map(cloud_set_in).unwrap_or_default();
    ctx.store.read(|s| {
        for r in s.secrets.iter().filter(|r| {
            r.environment_id == env_id && r.external && r.state != crate::types::SecretState::Failed
        }) {
            if !names.contains(&r.name) {
                names.push(r.name.clone());
            }
        }
    });
    names
}

/// The names iii cloud has a value for in the plan the check fetched (`variables` with status `set`):
/// what the cloud will resolve at deploy, so the one source the run, the check and its key share.
pub fn cloud_set_in(plan: &Value) -> Vec<String> {
    plan.get("variables")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|v| v.get("status").and_then(Value::as_str) == Some("set"))
        .filter_map(|v| v.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

/// The `${NAME:-}` names iii cloud has a value for: the cloud will give them it, so the run takes it from the folder.
pub fn applying_empty_defaults(m: &Manifest, cloud_set: &[String]) -> Vec<String> {
    crate::local::empty_default_variables(m)
        .into_iter()
        .filter(|n| cloud_set.contains(n))
        .collect()
}

/// What the run here takes from the person's folder for the compose file
/// `manifest` (default `worker-compose.yaml`) of `workspace`. See [`fill_here`].
pub fn here_values(
    checkout: &Path,
    workspace: &Path,
    manifest: Option<&str>,
    env: &EnvironmentInfo,
    cloud_set: &[String],
) -> Vec<(String, String, String)> {
    let manifest = manifest.unwrap_or("worker-compose.yaml");
    let Some(m) = Manifest::load(workspace, Some(manifest)) else {
        return vec![];
    };
    let have: Vec<String> = crate::local::worktree_env(workspace, &m)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    fill_here(checkout, manifest, env, &run_needs(&m, &have, cloud_set))
}

/// `.env.<environment>`, when the name is `^[a-z0-9-]+$` (never `.env.example`).
fn own_file(env: &EnvironmentInfo) -> Option<String> {
    let plain = !env.name.is_empty()
        && env.name != "example"
        && env
            .name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    plain.then(|| format!(".env.{}", env.name))
}

/// Every allowed env file name for `manifest`, whether it exists or not.
fn allowed_files(manifest: &str, env: &EnvironmentInfo) -> Vec<String> {
    let dir = Path::new(manifest).parent().unwrap_or(Path::new(""));
    let mut names: Vec<String> = own_file(env).into_iter().collect();
    for n in [".env.production", ".env.local", ".env"] {
        if !names.iter().any(|x| x == n) {
            names.push(n.into());
        }
    }
    names
        .iter()
        .flat_map(|n| [dir.join(n), PathBuf::from(n)])
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

/// `rel` in `root`, when it is a plain file (not a link) that stays inside `root`.
pub(crate) fn inside(root: &Path, rel: &Path) -> Option<PathBuf> {
    let path = root.join(rel);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    let canonical = path.canonicalize().ok()?;
    (meta.file_type().is_file() && canonical.starts_with(root.canonicalize().ok()?))
        .then_some(canonical)
}

/// `inside`, for an env file: it may be a pipe too, which is read and never written to.
fn env_inside(root: &Path, rel: &Path) -> Option<PathBuf> {
    let path = root.join(rel);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    match meta.is_symlink() || !crate::pipe::is_one(&path) {
        true => inside(root, rel),
        false => {
            let canonical = path.canonicalize().ok()?;
            (canonical.starts_with(root.canonicalize().ok()?)).then_some(canonical)
        }
    }
}

/// An env file's lines, when it is in `root`, small and UTF-8; else nothing.
fn read_env(root: &Path, rel: &str) -> Option<Vec<(String, String)>> {
    let path = env_inside(root, Path::new(rel))?;
    let look = crate::pipe::Look::to_use();
    let text = crate::bounded::env(&path, MAX_ENV_FILE, look).ok()?;
    Some(parse_env(&text))
}

/// Why one of the env files that `fill_here` reads is a pipe that can't be read, in words that go on from "and".
pub fn pipe_unread(
    checkout: &Path,
    manifest: Option<&str>,
    env: &EnvironmentInfo,
) -> Option<String> {
    let files = allowed_files(manifest.unwrap_or("worker-compose.yaml"), env);
    files.iter().find_map(|file| {
        let why = pipe_why(checkout, file)?;
        Some(format!("`{file}` of your folder can't be read: {why}"))
    })
}

/// Why the env file `rel` is a pipe that can't be read.
fn pipe_why(root: &Path, rel: &str) -> Option<String> {
    let path = env_inside(root, Path::new(rel)).filter(|p| crate::pipe::is_one(p))?;
    let look = crate::pipe::Look::to_use();
    let e = crate::bounded::env(&path, MAX_ENV_FILE, look).err()?;
    Some(e.to_string())
}

/// The `.env` of the run's own copy: at its root, and beside the compose file.
fn own_env(manifest: &str) -> Vec<String> {
    let beside = Path::new(manifest).with_file_name(".env");
    vec![".env".into(), beside.to_string_lossy().into_owned()]
}

/// A value that only means something on this machine.
fn local_looking(value: &str) -> bool {
    ["localhost", "127.0.0.1", "0.0.0.0", "host.docker.internal"]
        .iter()
        .any(|h| value.contains(h))
}

/// A name the environment's address fills.
fn address_name(name: &str) -> bool {
    let rest = ["NEXT_PUBLIC_", "VITE_", "PUBLIC_"]
        .iter()
        .find_map(|p| name.strip_prefix(p))
        .unwrap_or(name);
    ["APP", "SITE", "BASE", "PUBLIC"].iter().any(|head| {
        rest.strip_prefix(head)
            .map(|r| r.strip_prefix("_BASE").unwrap_or(r))
            .is_some_and(|r| r == "_URL")
    })
}

/// A name iii cloud says the environment reads, when the compose file isn't here to say it.
fn cloud_item(name: &str, stored: &Stored) -> ValueItem {
    let need = match (stored.empty_default, stored.set, &stored.updated_at) {
        (true, _, _) => Need::Optional,
        // Set by nobody: the file's own default.
        (_, true, None) => Need::HasDefault,
        _ => Need::Required,
    };
    ValueItem {
        name: name.to_string(),
        need,
        default: stored.empty_default.then(String::new),
        kind: ValueKind::Secret,
        database: false,
        containers: stored.required_by.clone(),
        line: None,
        in_cloud: InCloud::Unknown,
        value: None,
        updated_at: None,
        asked: None,
        suggestions: vec![],
        invalid_name: None,
        here: Here::NotNeeded,
        here_file: None,
        skipped: false,
        filled_by_agent: None,
        vault: None,
    }
}

/// `iii-cloud::values`, as whoever asks may read it: an agent reads no secret that was saved as an ordinary variable.
pub async fn told(ctx: &Arc<Ctx>, request: ValuesRequest) -> Res<Values> {
    let mut values = values(ctx, request).await?;
    if !crate::settings::are_open(ctx).await {
        let mut hidden = 0;
        for item in &mut values.items {
            let value = item.value.as_deref();
            if let Some(shown) = value.and_then(|v| crate::settings::shown(&item.name, v)) {
                item.value = Some(shown);
                hidden += 1;
            }
        }
        values.hidden = Some(hidden);
    }
    Ok(values)
}

/// The names the environment reads, and what is known of each.
pub async fn values(ctx: &Arc<Ctx>, request: ValuesRequest) -> Res<Values> {
    match request.unasked {
        Some(true) => crate::pipe::unasked(read(ctx, request)).await,
        _ => read(ctx, request).await,
    }
}

async fn read(ctx: &Arc<Ctx>, request: ValuesRequest) -> Res<Values> {
    let chosen = match (&request.environment_id, &request.handoff_id) {
        (Some(id), None) => place::chosen(ctx, Some(id)).await?,
        (named, handoff) => {
            let sel = crate::check::selected_for(ctx, handoff.as_deref()).await?;
            if named.as_ref().is_some_and(|id| *id != sel.env.id) {
                return Err(CloudError::invalid(
                    "handoff_id is of another environment than environment_id",
                ));
            }
            Chosen::in_use(sel)?
        }
    };
    let sel = &chosen.sel;
    let manifest = manifest_of(ctx, sel, request.manifest.as_deref())?;
    // Where nothing runs it, the person's folder is what there is to read.
    let runs = !sel.workspace.as_os_str().is_empty();
    let from = match request.from.unwrap_or_default() {
        ValuesFrom::Workspace if runs => ValuesFrom::Workspace,
        _ => ValuesFrom::Checkout,
    };
    let checkout = chosen.folder.clone();
    let root = match from {
        ValuesFrom::Workspace => Some(sel.workspace.clone()),
        ValuesFrom::Checkout => checkout.clone(),
    };
    let m = root
        .as_deref()
        .and_then(|root| Manifest::load(root, Some(&manifest)));
    // For the one in use a file that isn't there is a mistake to tell; for another, iii cloud has the names.
    if let (None, true, Some(root)) = (&m, chosen.in_use, &root) {
        let why = Manifest::left_out(root, &manifest)
            .unwrap_or_else(|| format!("{manifest} isn't in {}, or isn't YAML.", root.display()));
        return Err(CloudError::new("MANIFEST_NOT_FOUND", why));
    }
    let m = m.as_ref();
    let binds = |name: &str| m.is_some_and(|m| m.binds(name));
    let skip =
        |name: &str| name.starts_with("IIICLOUD_") || name.starts_with("III_") || binds(name);
    // A database is iii cloud's only when the compose file binds the name to a managed one and
    // the person did not choose their own: an unbound `*DATABASE_URL` is an ordinary secret.
    let external: Vec<String> = ctx.store.read(|s| {
        s.secrets
            .iter()
            .filter(|r| r.environment_id == sel.env.id && r.external)
            .map(|r| r.name.clone())
            .collect()
    });
    let managed_db = |name: &str| {
        crate::local::database_shaped(name) && binds(name) && !external.iter().any(|n| n == name)
    };
    // The names, in the file's order; a name read with no default anywhere is required.
    let mut items: Vec<ValueItem> = vec![];
    let reads = m.map(Manifest::reads).unwrap_or_default();
    for u in reads.iter().cloned() {
        if skip(&u.name) {
            continue;
        }
        let need = match u.default.as_deref() {
            None => Need::Required,
            Some("") => Need::Optional,
            Some(_) => Need::HasDefault,
        };
        if let Some(item) = items.iter_mut().find(|i| i.name == u.name) {
            if !item.containers.contains(&u.container) {
                item.containers.push(u.container);
            }
            if item.vault.is_none() {
                item.vault = u.vault;
            }
            let rank = |n: Need| match n {
                Need::Required => 0,
                Need::Optional => 1,
                Need::HasDefault => 2,
            };
            if rank(need) < rank(item.need) {
                item.need = need;
                item.default = u.default;
            }
            continue;
        }
        items.push(ValueItem {
            database: managed_db(&u.name),
            name: u.name,
            need,
            default: u.default,
            kind: ValueKind::Secret,
            containers: vec![u.container],
            line: u.line,
            in_cloud: InCloud::Unknown,
            value: None,
            updated_at: None,
            asked: None,
            suggestions: vec![],
            invalid_name: None,
            here: Here::NotNeeded,
            here_file: None,
            skipped: false,
            filled_by_agent: None,
            vault: u.vault,
        });
    }
    // An agent's open ask for a name the file does not read is a row too.
    let asks: Vec<SecretRequest> = ctx.store.read(|s| {
        s.secrets
            .iter()
            .filter(|r| r.environment_id == sel.env.id && r.state == SecretState::Waiting)
            .cloned()
            .collect()
    });
    for ask in &asks {
        if !items.iter().any(|i| i.name == ask.name) && !skip(&ask.name) {
            items.push(ValueItem {
                database: managed_db(&ask.name),
                name: ask.name.clone(),
                need: Need::Required,
                default: None,
                kind: ValueKind::Secret,
                containers: vec![],
                line: None,
                in_cloud: InCloud::Unknown,
                value: None,
                updated_at: None,
                asked: None,
                suggestions: vec![],
                invalid_name: None,
                here: Here::NotNeeded,
                here_file: None,
                skipped: false,
                filled_by_agent: None,
                vault: None,
            });
        }
    }
    let here = stored(ctx, &sel.team_id, &sel.env.id).await;
    // The person's folder may be on another branch than one that isn't in use, or not be here: what
    // iii cloud says it reads counts too.
    if !chosen.in_use {
        let mut more: Vec<ValueItem> = here
            .iter()
            .flatten()
            .filter(|(name, s)| {
                s.kind != "builtin"
                    && !s.required_by.is_empty()
                    && !skip(name)
                    && !items.iter().any(|i| i.name == **name)
            })
            .map(|(name, s)| cloud_item(name, s))
            .collect();
        more.sort_by(|a, b| a.name.cmp(&b.name));
        items.extend(more);
    }
    // Other environments of the project, for copies: one read each, unreadable ones left out.
    let mut others: Vec<(EnvironmentBrief, HashMap<String, Stored>)> = vec![];
    for e in chosen.environments(ctx).await.unwrap_or_default() {
        if e.id != sel.env.id
            && let Some(list) = stored(ctx, &sel.team_id, &e.id).await
        {
            others.push((e, list));
        }
    }
    // Env files are the person's folder's: a worktree never carries untracked `.env*`.
    let files: Vec<(String, bool, HashMap<String, bool>)> = checkout
        .iter()
        .flat_map(|checkout| {
            env_files(checkout, &manifest, &sel.env)
                .into_iter()
                .filter_map(|(file, preselect)| {
                    let lines = read_env(checkout, &file)?;
                    // Only whether each name points at this machine: the values go no further.
                    let local = lines
                        .into_iter()
                        .map(|(name, value)| (name, local_looking(&value)))
                        .collect();
                    Some((file, preselect, local))
                })
        })
        .collect();
    let look = crate::pipe::Look::to_use();
    let mut unopened: Vec<String> = Vec::new();
    for (folder, files) in [
        (checkout.as_deref(), allowed_files(&manifest, &sel.env)),
        (runs.then_some(sel.workspace.as_path()), own_env(&manifest)),
    ] {
        let Some(folder) = folder else { continue };
        for file in files {
            let left = crate::pipe::is_unopened(&folder.join(&file), look);
            if left && !unopened.contains(&file) {
                unopened.push(file);
            }
        }
    }
    let url = sel.env.url.clone();
    let vault_only = crate::local::vault_only(&reads);
    // What the agent filled, by environment: a placeholder or a generated value is never offered as a copy.
    let marks = ctx.store.read(|s| s.auto_filled.clone());
    for item in &mut items {
        item.asked = asks
            .iter()
            .find(|a| a.name == item.name)
            .map(|a| ValueAsked {
                request_id: a.id.clone(),
                description: a.description.clone(),
            });
        let stored = here.as_ref().and_then(|h| h.get(&item.name));
        item.in_cloud = match (&here, stored) {
            (None, _) => InCloud::Unknown,
            (Some(_), Some(s)) if s.set => InCloud::Set,
            (Some(_), _) => InCloud::Unset,
        };
        // A name read only through the `secrets` worker is a credential of its vault: a secret, as
        // `secret::provide` saves it, whatever its shape, and never the environment's address. A
        // kind iii cloud already keeps stays.
        let address = url.is_some() && address_name(&item.name) && !vault_only.contains(&item.name);
        if stored.is_some_and(|s| s.kind == "variable") || address {
            item.kind = ValueKind::Variable;
        }
        if let Some(s) = stored.filter(|s| s.set) {
            item.value = s.value.clone();
            item.updated_at = s.updated_at.clone();
        }
        // A row already set is kept as it is, iii cloud makes a database, and a
        // name it refuses can't be saved: nothing is preselected for any of them.
        if !crate::secret::valid_name(&item.name) {
            item.invalid_name = Some(INVALID_NAME.into());
        }
        let open = item.in_cloud != InCloud::Set;
        let pick = open && !item.database && item.invalid_name.is_none();
        item.suggestions = file_suggestions(&files, &item.name, pick, false);
        if let (true, Some(url)) = (address, url.as_ref()) {
            item.suggestions.push(Suggestion::EnvUrl {
                url: url.clone(),
                preselect: pick,
            });
        }
        item.suggestions
            .extend(file_suggestions(&files, &item.name, pick, true));
        if open {
            for (env, list) in &others {
                if list.get(&item.name).is_some_and(|s| s.set)
                    && !marks
                        .get(&env.id)
                        .is_some_and(|m| m.contains_key(&item.name))
                {
                    item.suggestions.push(Suggestion::Copy {
                        environment_id: env.id.clone(),
                        environment: env.name.clone(),
                        preselect: false,
                    });
                }
            }
        }
    }
    // Whether the run here has each name: its own `.env`, else the folder's
    // env files (only the file name is kept).
    let have: Vec<String> = runs
        .then(|| Manifest::load(&sel.workspace, Some(&manifest)))
        .flatten()
        .map(|w| {
            crate::local::worktree_env(&sel.workspace, &w)
                .into_iter()
                .map(|(k, _)| k)
                .collect()
        })
        .unwrap_or_default();
    // A name with an empty default that iii cloud has a value for is needed here like a required one.
    let in_cloud: Vec<String> = items
        .iter()
        .filter(|i| i.in_cloud == InCloud::Set)
        .map(|i| i.name.clone())
        .collect();
    let needed = |i: &ValueItem| {
        !i.containers.is_empty()
            && (i.need == Need::Required
                || (i.need == Need::Optional && in_cloud.contains(&i.name)))
    };
    let wanted: Vec<String> = items
        .iter()
        .filter(|i| needed(i))
        .map(|i| i.name.clone())
        .collect();
    let wanted = m
        .map(|m| run_needs(m, &have, &in_cloud))
        .unwrap_or_default()
        .into_iter()
        .filter(|n| wanted.contains(n))
        .collect::<Vec<_>>();
    let from_files: Vec<(String, String)> = checkout
        .as_deref()
        .map(|checkout| fill_here(checkout, &manifest, &sel.env, &wanted))
        .unwrap_or_default()
        .into_iter()
        .map(|(name, _, file)| (name, file))
        .collect();
    // What the run here needs: only what the compose file interpolates (`run_needs`'s set). A read
    // through the `secrets` worker reaches the run from that worker's vault, and a name only an env
    // file's example lists reaches its container from that file: neither is needed from the run's
    // `.env` (the row's `need` still counts them), so its cloud value can be replaced from here.
    let interpolated = m.map(|m| m.variable_uses().0).unwrap_or_default();
    let run_reads: Vec<&crate::local::VarUse> = interpolated.iter().collect();
    let required_here = |n: &str| run_reads.iter().any(|u| u.name == n && u.default.is_none());
    let optional_here = |n: &str| {
        !required_here(n)
            && run_reads
                .iter()
                .any(|u| u.name == n && u.default.as_deref() == Some(""))
    };
    for item in &mut items {
        let applies = !item.containers.is_empty()
            && (required_here(&item.name)
                || (optional_here(&item.name) && in_cloud.contains(&item.name)));
        (item.here, item.here_file) = if !applies {
            (Here::NotNeeded, None)
        } else if have.contains(&item.name) {
            (Here::Set, None)
        } else if let Some((_, file)) = from_files.iter().find(|(n, _)| *n == item.name) {
            (Here::FromFile, Some(file.clone()))
        } else if !unopened.is_empty() {
            (Here::NotNeeded, None)
        } else {
            (Here::Unset, None)
        };
    }
    let skipped = skipped_of(ctx, &sel.env.id);
    for item in &mut items {
        item.skipped = skipped.contains(&item.name);
        // A mark of a name iii cloud no longer has set (deleted in the console) is not shown.
        item.filled_by_agent = marks
            .get(&sel.env.id)
            .and_then(|f| f.get(&item.name))
            .copied()
            .filter(|_| item.in_cloud != InCloud::Unset);
    }
    let save = may_save(&ctx.conn().await, sel);
    Ok(Values {
        names_from_cloud: m.is_none(),
        hidden: None,
        environment_id: sel.env.id.clone(),
        environment: sel.env.name.clone(),
        manifest,
        read_from: from,
        cloud: match here {
            Some(_) => CloudRead::Read,
            None => CloudRead::Unreadable,
        },
        save,
        items,
        unopened,
    })
}

/// The env files that have `name`: the named ones first (`late` false), or
/// `.env.local` and `.env` (`late`), which are preselected unless the value
/// points at this machine. Only with `pick` is anything preselected.
fn file_suggestions(
    files: &[(String, bool, HashMap<String, bool>)],
    name: &str,
    pick: bool,
    late: bool,
) -> Vec<Suggestion> {
    files
        .iter()
        .filter_map(|(file, preselect, names)| {
            let base = Path::new(file).file_name()?.to_string_lossy().into_owned();
            let is_late = base == ".env" || base == ".env.local";
            if is_late != late {
                return None;
            }
            let local = *names.get(name)?;
            Some(Suggestion::EnvFile {
                file: file.clone(),
                preselect: pick && *preselect && !(is_late && local),
                local,
            })
        })
        .collect()
}

/// The names the person skipped for now in `env_id`.
pub fn skipped_of(ctx: &Ctx, env_id: &str) -> std::collections::BTreeSet<String> {
    ctx.store
        .read(|s| s.skipped_values.get(env_id).cloned())
        .unwrap_or_default()
}

/// `iii-cloud::values::skip`: the page's own. Records (or with `skip: false`
/// undoes) "skip for now" for names of the environment it names. Names only.
pub async fn skip(ctx: &Arc<Ctx>, request: ValuesSkip) -> Res<ValuesSkipped> {
    let sel = place::chosen(ctx, Some(&request.environment_id)).await?.sel;
    if let Some(i) = request
        .names
        .iter()
        .position(|n| !crate::secret::valid_name(n))
    {
        return Err(CloudError::invalid(format!(
            "name {}: {INVALID_NAME}",
            i + 1
        )));
    }
    let names = ctx.store.update(|s| {
        let set = s.skipped_values.entry(sel.env.id.clone()).or_default();
        for n in &request.names {
            if request.skip {
                set.insert(n.clone());
            } else {
                set.remove(n);
            }
        }
        let names: Vec<String> = set.iter().cloned().collect();
        if set.is_empty() {
            s.skipped_values.remove(&sel.env.id);
        }
        names
    });
    Ok(ValuesSkipped {
        environment_id: sel.env.id.clone(),
        names,
    })
}

/// The cloud warnings "Skip for now" may take: a skipped one turns to info.
pub const SKIPPABLE_PROBLEMS: [&str; 1] = ["LOCAL_CONFIG_NOT_SET"];

/// The warning codes the person skipped for now in `env_id`.
pub fn skipped_problems_of(ctx: &Ctx, env_id: &str) -> std::collections::BTreeSet<String> {
    ctx.store
        .read(|s| s.skipped_problems.get(env_id).cloned())
        .unwrap_or_default()
}

/// `iii-cloud::problem::skip`: the page's own. Records (or with `skip: false`
/// undoes) "skip for now" for a cloud warning of the selected environment;
/// the next check shows it skipped, as info.
pub async fn skip_problem(ctx: &Arc<Ctx>, request: ProblemSkip) -> Res<ProblemsSkipped> {
    let sel = selected(ctx)?;
    if request.environment_id != sel.env.id {
        return Err(CloudError::new(
            "ENVIRONMENT_CHANGED",
            "Another environment is selected now: check again.",
        ));
    }
    if !SKIPPABLE_PROBLEMS.contains(&request.code.as_str()) {
        return Err(CloudError::invalid(format!(
            "code: only these warnings can be skipped: {}",
            SKIPPABLE_PROBLEMS.join(", ")
        )));
    }
    let codes = ctx.store.update(|s| {
        let set = s.skipped_problems.entry(sel.env.id.clone()).or_default();
        if request.skip {
            set.insert(request.code.clone());
        } else {
            set.remove(&request.code);
        }
        let codes: Vec<String> = set.iter().cloned().collect();
        if set.is_empty() {
            s.skipped_problems.remove(&sel.env.id);
        }
        codes
    });
    Ok(ProblemsSkipped {
        environment_id: sel.env.id.clone(),
        codes,
    })
}

/// Spawned tasks that stop when the call that spawned them is dropped (a cancelled
/// save leaves no write running on its own).
struct Tasks<T>(Vec<(usize, tokio::task::JoinHandle<T>)>);

impl<T> Drop for Tasks<T> {
    fn drop(&mut self) {
        for (_, task) in &self.0 {
            task.abort();
        }
    }
}

/// Await spawned tasks in the order given. A task that panicked or was cancelled
/// answers `lost(index)`; the others keep theirs.
async fn join_in_order<T>(mut tasks: Tasks<T>, lost: impl Fn(usize) -> T) -> Vec<T> {
    let mut done = vec![];
    for (i, task) in tasks.0.iter_mut() {
        done.push(task.await.unwrap_or_else(|_| lost(*i)));
    }
    done
}

fn failed(code: &str, message: impl Into<String>, status: Option<u16>) -> WorkerError {
    WorkerError {
        code: code.into(),
        message: message.into(),
        status,
        fix: None,
    }
}

/// A refusal that stops the rest: the session can't write here.
fn stops(e: &CloudError) -> bool {
    matches!(e.status, Some(401 | 403))
        || matches!(
            e.code.as_str(),
            "NEEDS_BROWSER_SIGN_IN"
                | "SIGN_IN_REQUIRED"
                | "KEY_REJECTED"
                | "NOT_CONNECTED"
                | place::ASK_AN_OWNER
        )
}

/// iii cloud's message without the ` (CODE)` the worker appends to it.
fn cloud_sentence(message: &str) -> &str {
    match message.rsplit_once(" (") {
        Some((text, code))
            if code.ends_with(')')
                && code[..code.len() - 1]
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') =>
        {
            text
        }
        _ => message,
    }
}

/// The cloud's refusal in the person's words: its own sentence (it never quotes a value)
/// with the status; "didn't answer" when it did not; the role sentence for a 403.
pub fn refusal_text(ctx: &Ctx, e: &CloudError) -> String {
    match e.status {
        None if matches!(
            e.code.as_str(),
            "NOT_CONNECTED" | "KEY_REJECTED" | "SIGN_IN_REQUIRED"
        ) =>
        {
            "You're not signed in to iii cloud. Sign in, then try again.".into()
        }
        None | Some(500..) => "iii cloud didn't answer. Try again.".into(),
        Some(403) => {
            "Your role in this team can't change this environment's values. Ask an Owner or Admin."
                .into()
        }
        Some(_) => {
            // Through the redaction: a value the person typed never comes back in it.
            let known = ctx.known_secrets.lock().unwrap().clone();
            let text = crate::redact::redact(cloud_sentence(&e.message).trim(), &known);
            if text.is_empty() {
                "iii cloud refused it.".into()
            } else {
                text
            }
        }
    }
}

/// The cloud's refusal of one item: its own sentence, with its status.
fn refused(ctx: &Ctx, e: &CloudError) -> WorkerError {
    if e.code == place::ASK_AN_OWNER {
        return e.to_worker_error();
    }
    failed("NOT_SAVED", refusal_text(ctx, e), e.status)
}

/// Whether this connection may write `sel`'s values: not with an API key, and
/// production's only as the team's Owner or Admin.
pub(crate) fn may_save(conn: &Connection, sel: &Selected) -> SaveAllowed {
    if conn.method == Some(Method::ApiKey) {
        SaveAllowed::ApiKey
    } else if sel.env.production
        && !conn.teams.iter().any(|t| {
            t.id == sel.team_id && matches!(t.role.to_lowercase().as_str(), "owner" | "admin")
        })
    {
        SaveAllowed::Role
    } else {
        SaveAllowed::Ok
    }
}

/// How many names `save` writes to iii cloud at once (it has no batch write).
const WRITE_AT_A_TIME: usize = 4;

/// `iii-cloud::values::save`: the page's own.
pub async fn save(ctx: &Arc<Ctx>, request: ValuesSave) -> Res<ValuesSaved> {
    let conn = ctx.conn().await;
    if conn.method == Some(Method::ApiKey) {
        return Err(CloudError::new(
            "NEEDS_BROWSER_SIGN_IN",
            "An API key can't write values. Set them on iii cloud's website, or sign in with the browser.",
        ));
    }
    let chosen = place::chosen(ctx, Some(&request.environment_id)).await?;
    let sel = chosen.sel.clone();
    if may_save(&conn, &sel) == SaveAllowed::Role {
        return Err(CloudError::new(
            "ROLE_REQUIRED",
            "Changing production's values takes Owner or Admin.",
        ));
    }
    let copies = request
        .items
        .iter()
        .any(|i| matches!(i, SaveItem::Copy { .. }));
    let environments = match copies {
        true => chosen.environments(ctx).await?,
        false => Vec::new(),
    };
    let manifest = manifest_of(ctx, &sel, request.manifest.as_deref())?;
    let allowed = allowed_files(&manifest, &sel.env);
    // The whole call is refused before anything is written. Never the value.
    let mut results: Vec<Option<SaveResult>> = request.items.iter().map(|_| None).collect();
    let mut names: Vec<&str> = vec![];
    for (i, item) in request.items.iter().enumerate() {
        let name = item.name();
        // A name iii cloud refuses fails alone; the rest still run.
        if !crate::secret::valid_name(name) {
            results[i] = Some(result(
                item,
                Err(failed("INVALID_REQUEST", INVALID_NAME, None)),
            ));
        }
        if names.contains(&name) {
            return Err(CloudError::invalid(format!(
                "item {} ({name}): the name appears twice",
                i + 1
            )));
        }
        names.push(name);
        match item {
            SaveItem::Typed { value, .. } if value.len() > MAX_VALUE || value.contains('\0') => {
                return Err(CloudError::invalid(format!(
                    "item {} ({name}): the value is over 64 KiB or holds a NUL",
                    i + 1
                )));
            }
            SaveItem::EnvFile { file, .. } if !allowed.contains(file) => {
                return Err(CloudError::invalid(format!(
                    "item {} ({name}): that file is not an env file this compose file's values come from",
                    i + 1
                )));
            }
            SaveItem::Copy { environment_id, .. }
                if *environment_id == sel.env.id
                    || !environments.iter().any(|e| e.id == *environment_id) =>
            {
                return Err(CloudError::invalid(format!(
                    "item {} ({name}): copy only from another environment of this project",
                    i + 1
                )));
            }
            _ => {}
        }
    }
    // Until the requests for them are answered. In one order, so that two calls never wait for each other.
    names.sort_unstable();
    let mut _one = Vec::with_capacity(names.len());
    for name in names {
        let lock = crate::secret::name_lock(&sel.env.id, name);
        _one.push(lock.lock_owned().await);
    }
    let mut stopped: Option<String> = None;
    let not_tried = |code: &str| {
        let why = match code {
            "NEEDS_BROWSER_SIGN_IN" | "SIGN_IN_REQUIRED" | "KEY_REJECTED" | "NOT_CONNECTED" => {
                "your sign-in to iii cloud was refused"
            }
            place::ASK_AN_OWNER => "iii cloud refused an earlier value, so the rest waited",
            _ => "iii cloud refused an earlier value for your role, so the rest waited",
        };
        failed("NOT_TRIED", format!("Not sent: {why}."), None)
    };
    // Copies: one call per source environment, never overwriting.
    let mut sources: Vec<&str> = vec![];
    for item in &request.items {
        if let SaveItem::Copy { environment_id, .. } = item
            && !sources.contains(&environment_id.as_str())
        {
            sources.push(environment_id);
        }
    }
    for source in sources {
        let picked: Vec<usize> = request
            .items
            .iter()
            .enumerate()
            .filter(|(i, it)| results[*i].is_none() && matches!(it, SaveItem::Copy { environment_id, .. } if environment_id == source))
            .map(|(i, _)| i)
            .collect();
        if picked.is_empty() {
            continue;
        }
        if let Some(code) = &stopped {
            for &i in &picked {
                results[i] = Some(result(&request.items[i], Err(not_tried(code))));
            }
            continue;
        }
        let wanted: Vec<&str> = picked.iter().map(|&i| request.items[i].name()).collect();
        // Marked before the copy is asked for: a deploy meanwhile refuses a check made before it. A copy that
        // fails costs one more check at most.
        crate::secret::mark_values_saved(ctx, &sel.env.id);
        let answer = ctx
            .call(&Req::post(
                format!(
                    "/teams/{}/environments/{}/variables/copy",
                    sel.team_id, sel.env.id
                ),
                json!({ "from_environment_id": source, "names": wanted }),
            ))
            .await
            .map_err(place::owner);
        let listed = |body: &Value, k: &str, n: &str| {
            body.get(k)
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(n)))
        };
        for &i in &picked {
            let name = request.items[i].name();
            let outcome = match &answer {
                Ok(body) if listed(body, "copied", name) => Ok(()),
                Ok(body) if listed(body, "skipped", name) => Err(failed(
                    "ALREADY_SET",
                    format!(
                        "{name} is already set in {}: a copy never overwrites.",
                        sel.env.name
                    ),
                    None,
                )),
                Ok(_) => Err(failed(
                    "NOT_SAVED",
                    format!("iii cloud did not copy {name}."),
                    None,
                )),
                Err(e) => Err(refused(ctx, e)),
            };
            results[i] = Some(result(&request.items[i], outcome));
        }
        if let Err(e) = &answer {
            // A copy whose outcome is unknown (lost answer, a failing cloud) may have landed after a check that
            // started past the mark above: marked again, as a PUT's is.
            if crate::secret::write_may_have_landed(e) {
                crate::secret::mark_values_saved(ctx, &sel.env.id);
            }
            if stops(e) {
                stopped = Some(e.code.clone());
            }
        }
    }
    // Every other item: one PUT each, WRITE_AT_A_TIME at once. A refusal of the
    // session stops the chunks after the one it came in.
    let mut set_names: Vec<(String, LocalOutcome, Option<LocalSkip>)> = vec![];
    for (i, item) in request.items.iter().enumerate() {
        if matches!(item, SaveItem::Copy { .. }) && results[i].as_ref().is_some_and(|r| r.ok) {
            set_names.push((
                item.name().to_string(),
                LocalOutcome::Skipped,
                Some(LocalSkip::Copied),
            ));
        }
    }
    if !set_names.is_empty() {
        crate::secret::mark_values_saved(ctx, &sel.env.id);
    }
    let pending: Vec<usize> = (0..request.items.len())
        .filter(|&i| results[i].is_none() && !matches!(request.items[i], SaveItem::Copy { .. }))
        .collect();
    for chunk in pending.chunks(WRITE_AT_A_TIME) {
        if let Some(code) = &stopped {
            for &i in chunk {
                results[i] = Some(result(&request.items[i], Err(not_tried(code))));
            }
            continue;
        }
        let mut tasks = Tasks(vec![]);
        for &i in chunk {
            let (ctx, sel, manifest) = (ctx.clone(), sel.clone(), manifest.clone());
            let folder = chosen.folder.clone();
            let item = request.items[i].clone();
            tasks.0.push((
                i,
                tokio::spawn(crate::in_use::carried(async move {
                    let (ctx, sel) = (&ctx, &sel);
                    let item = &item;
                    let name = item.name();
                    let chosen: Result<(ValueKind, String), WorkerError> = match item {
                        SaveItem::Typed { kind, value, .. } => Ok((*kind, value.clone())),
                        SaveItem::EnvFile { kind, file, .. } => {
                            // Read again now: the file may have changed since the page listed it.
                            let Some(folder) = folder.as_deref() else {
                                return (
                                    i,
                                    Err(failed(
                                        "NO_FOLDER",
                                        format!("The project's code isn't on this machine, so {name} can't be read from {file}."),
                                        None,
                                    )),
                                );
                            };
                            if let Some(why) = pipe_why(folder, file) {
                                let told = format!("{name} can't be read from {file}: {why}.");
                                return (i, Err(failed("NOT_SAVED", told, None)));
                            }
                            let lines = read_env(folder, file);
                            match lines.and_then(|lines| lines.into_iter().find(|(n, _)| n == name))
                            {
                                None => Err(failed(
                                    "FILE_CHANGED",
                                    format!("{name} is no longer in {file}."),
                                    None,
                                )),
                                Some((_, value))
                                    if value.len() > MAX_VALUE || value.contains('\0') =>
                                {
                                    Err(failed(
                                        "INVALID_REQUEST",
                                        format!("{name} in {file} is over 64 KiB or holds a NUL."),
                                        None,
                                    ))
                                }
                                Some((_, value)) => Ok((*kind, value)),
                            }
                        }
                        SaveItem::EnvUrl { .. } => sel
                            .env
                            .url
                            .clone()
                            .map(|url| (ValueKind::Variable, url))
                            .ok_or_else(|| {
                                failed(
                                    "NO_URL",
                                    format!("{} has no address yet.", sel.env.name),
                                    None,
                                )
                            }),
                        SaveItem::LeaveEmpty { .. } => Ok((ValueKind::Variable, String::new())),
                        SaveItem::Copy { .. } => unreachable!("copies are above"),
                    };
                    match chosen {
                        Err(e) => (i, Err(e)),
                        Ok((kind, value)) => {
                            // Known to redaction before the write starts: a call that is
                            // cancelled or panics meanwhile may still have written it.
                            if value.len() >= 3 {
                                ctx.known_secrets.lock().unwrap().push(value.clone());
                            }
                            let written = crate::secret::write_value(
                                ctx,
                                sel,
                                name,
                                kind.as_str(),
                                &value,
                                Some(manifest.as_str()),
                                false,
                            )
                            .await;
                            (i, Ok((value, written)))
                        }
                    }
                })),
            ));
        }
        // Awaited in the request's order, whichever write ends first. A task that
        // panicked has no answer: that name is not saved, the others keep theirs.
        let done = join_in_order(tasks, |i| {
            (
                i,
                Err(failed(
                    "NOT_SAVED",
                    "The write stopped unexpectedly, so this value may not be saved. Try again.",
                    None,
                )),
            )
        })
        .await;
        for (i, outcome) in done {
            let item = &request.items[i];
            let (value, written) = match outcome {
                Ok(v) => v,
                Err(e) => {
                    results[i] = Some(result(item, Err(e)));
                    continue;
                }
            };
            let mut written = chosen.told(written);
            written.cloud_error = written.cloud_error.map(place::owner);
            let outcome = match &written.cloud_error {
                None => {
                    set_names.push((item.name().to_string(), written.local, written.skipped));
                    Ok(())
                }
                Some(e) => {
                    if stops(e) && stopped.is_none() {
                        stopped = Some(e.code.clone());
                    }
                    Err(refused(ctx, e))
                }
            };
            let mut r = result(item, outcome);
            if r.ok
                && let Some(local) = written.local_error
            {
                // Saved in iii cloud; only the run here's `.env` could not be written.
                r.error = Some(failed("LOCAL_NOT_SAVED", local.message, None));
            } else if r.ok
                && written.skipped == Some(LocalSkip::NoRunHere)
                && stays_as_it_is(&chosen, &manifest, item.name(), &value)
            {
                let why =
                    "The folder here is on another environment now, so its .env keeps what it has.";
                r.error = Some(failed("LOCAL_NOT_SAVED", why, None));
            }
            results[i] = Some(r);
        }
    }
    // The agent's asks for these names are answered.
    let answered: Vec<SecretRequest> = ctx.store.update(|s| {
        let mut out = vec![];
        for r in s
            .secrets
            .iter_mut()
            .filter(|r| r.environment_id == sel.env.id && r.state == SecretState::Waiting)
        {
            if let Some((_, local, skipped)) = set_names.iter().find(|(n, _, _)| *n == r.name) {
                r.state = SecretState::Set;
                r.cloud = Some(CloudOutcome::Set);
                r.local = Some(*local);
                r.local_skipped = *skipped;
                r.error = None;
                r.resolved_at = Some(now());
                out.push(r.clone());
            }
        }
        out
    });
    for r in &answered {
        crate::secret::emit(ctx, r);
    }
    // The person's own value replaces what the agent had filled.
    ctx.store.update(|s| {
        if let Some(marks) = s.auto_filled.get_mut(&sel.env.id) {
            for (name, _, _) in &set_names {
                marks.remove(name);
            }
        }
    });
    if chosen.in_use {
        crate::status::refresh_variables(ctx, &sel).await;
    }
    Ok(ValuesSaved {
        environment_id: sel.env.id.clone(),
        results: results.into_iter().flatten().collect(),
    })
}

/// The project has a `.env` here that a run takes the value from, and it wasn't written.
fn stays_as_it_is(chosen: &Chosen, manifest: &str, name: &str, value: &str) -> bool {
    chosen.compose_dir().is_some_and(|dir| {
        place::env_file(dir, Some(manifest)).exists()
            && Manifest::load(dir, Some(manifest))
                .is_some_and(|m| crate::secret::run_takes(&m, name, value))
    })
}

fn result(item: &SaveItem, outcome: Result<(), WorkerError>) -> SaveResult {
    SaveResult {
        name: item.name().to_string(),
        ok: outcome.is_ok(),
        error: outcome.err(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Tasks, join_in_order};

    #[tokio::test]
    async fn a_task_that_panics_loses_only_its_own_answer() {
        let tasks = Tasks(vec![
            (0, tokio::spawn(async { "zero" })),
            (1, tokio::spawn(async { panic!("a write blew up") })),
            (2, tokio::spawn(async { "two" })),
        ]);
        let done = join_in_order(tasks, |_| "lost").await;
        assert_eq!(done, vec!["zero", "lost", "two"]);
    }

    #[tokio::test]
    async fn dropping_the_tasks_stops_the_writes_still_running() {
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f = flag.clone();
        let tasks = Tasks(vec![(
            0,
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                f.store(true, std::sync::atomic::Ordering::SeqCst);
            }),
        )]);
        drop(tasks);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!flag.load(std::sync::atomic::Ordering::SeqCst));
    }
}
