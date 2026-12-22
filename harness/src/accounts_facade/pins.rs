//! Pins (contract §2.5, D112, D113) and `resolve` (§4.3). Claude Code's are
//! a session's `claude_account` and a project's `account`; every other
//! family's are its entry in the `accounts` of both. Those are the harness's
//! own, whoever holds the family; a window's is tmux's mark on the pane.

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::feed::{Subject, changed};
use super::wire::{
    ChangeKind, Effective, EffectiveSource, Family, FamilyState, Pin, PinKind, PinRequest,
    PinResponse, PinState, PinTarget, PinnedKind, PinnedTarget, PinsRequest, PinsResponse,
    ResolveRequest, ResolveResponse, ResolveSource,
};
use super::{
    OWNER_MS, SWITCH_MS, Served, ask, invalid_input, not_supported, owners, refused, served, tmux,
    unknown_account, unknown_harness,
};
use crate::accounts::{
    AccountSource, SESSION_ACCOUNTS_KEY, SESSION_KEY, pinned_in, session_choice,
};
use crate::clients::session::MetaPatch;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::{self, Project};

/// How long `resolve` waits for the owner of a pinned account: tmux waits 2 s
/// for its answer, with a window opening.
const RESOLVE_WAIT: Duration = Duration::from_millis(1_500);

/// The projects, as a facade error when they can't be read.
async fn read_projects(deps: &Deps) -> Result<Vec<Project>, HarnessError> {
    let path = deps.cfg().await.projects_file_path.clone();
    let document = deps.projects.list(&path).await.map_err(|error| {
        refused(
            "failed",
            format!("The chat projects could not be read ({error})."),
        )
    })?;
    Ok(document.projects)
}

fn unknown_target(what: &str) -> HarnessError {
    refused("unknown_target", format!("There is no {what}."))
}

fn failed(error: HarnessError) -> HarnessError {
    match error {
        HarnessError::Rejected(_) => error,
        other => refused("failed", other.to_string()),
    }
}

pub(super) async fn pin(deps: &Deps, request: PinRequest) -> Result<PinResponse, HarnessError> {
    let served = served(deps, &request.harness, "pin").await?;
    let Some(account) = request.account else {
        return Err(invalid_input(
            "`account` is an account id, \"global\" for the default account, or null to remove the pin.",
        ));
    };
    let account = account.map(|account| account.trim().to_string());
    if account.as_deref() == Some("") {
        return Err(invalid_input("`account` is empty: null removes the pin."));
    }
    let target = request.target;
    let (kind, id) = match (&target.conversation, &target.project, &target.window) {
        (Some(session), None, None) => (PinKind::Conversation, session.trim().to_string()),
        (None, Some(project), None) => (PinKind::Project, project.trim().to_string()),
        (None, None, Some(pane)) => (PinKind::Window, pane.trim().to_string()),
        _ => {
            return Err(invalid_input(
                "`target` is one of { conversation }, { project } or { window }.",
            ));
        }
    };
    // The default account, to say what the target runs on now; only an
    // account id needs the owner to answer.
    let (family, read) = match &served {
        Served::Tmux => (tmux::CLAUDE_CODE, tmux_accounts(deps).await),
        Served::Owner(owned) => {
            let read = owners::read(deps, owned, Instant::now()).await;
            let can = match &read {
                Ok(family) => &family.can,
                Err(_) => &owned.info.can,
            };
            if kind == PinKind::Window || !can.pin.contains(&kind) {
                // It never said what it can: that is why.
                if owned.failing.is_some() {
                    read?;
                }
                let what = "be pinned to that";
                return Err(not_supported(&owned.info.name, what));
            }
            (owned.info.id.as_str(), read.map(known))
        }
    };
    let default = match (&account, read) {
        (Some(id), read) if id != tmux::GLOBAL => {
            let (accounts, default) = read?;
            if !accounts.contains(id) {
                return Err(unknown_account(id));
            }
            default
        }
        (_, read) => read.ok().and_then(|(_, default)| default),
    };
    let pinning = Pinning {
        family,
        target,
        account,
        default: default.unwrap_or_else(|| tmux::GLOBAL.into()),
    };
    match kind {
        PinKind::Conversation => pin_conversation(deps, pinning, &id).await,
        PinKind::Project => pin_project(deps, pinning, &id).await,
        PinKind::Window => pin_window(deps, pinning, &id).await,
    }
}

/// A family's account ids, and its default one.
type Known = (Vec<String>, Option<String>);

async fn tmux_accounts(deps: &Deps) -> Result<Known, HarnessError> {
    let value = ask(deps, tmux::LIST_ID, json!({}), OWNER_MS).await?;
    let snapshot: tmux::Snapshot = super::parse(tmux::LIST_ID, value)?;
    let accounts = snapshot.accounts.into_iter().map(|account| account.id);
    let default = Some(snapshot.global).filter(|id| !id.is_empty());
    Ok((accounts.collect(), default))
}

fn known(family: Family) -> Known {
    let accounts = family.accounts.into_iter().map(|account| account.id);
    (accounts.collect(), family.default)
}

/// A pin asked for, checked.
struct Pinning<'a> {
    family: &'a str,
    target: PinTarget,
    account: Option<String>,
    /// The family's default account, or [`tmux::GLOBAL`] when it isn't known.
    default: String,
}

async fn pin_conversation(
    deps: &Deps,
    pinning: Pinning<'_>,
    session_id: &str,
) -> Result<PinResponse, HarnessError> {
    let Pinning {
        family,
        target,
        account,
        default,
    } = pinning;
    let session = deps.session().await;
    let _one = deps.accounts_facade.0.pinning.lock().await;
    let mut metadata = session
        .metadata_of(session_id)
        .await
        .map_err(failed)?
        .ok_or_else(|| unknown_target("conversation with this id"))?;
    // Read before the write: a call that fails changes nothing.
    let projects = read_projects(deps).await?;
    if session_choice(&metadata, family) != account.as_deref() {
        let (key, value) = stored(&metadata, family, account.as_deref());
        let patch = match &value {
            Some(value) => MetaPatch::set(key, value.clone()),
            None => MetaPatch::unset(key),
        };
        // Choosing an account is not activity: the lists keep their order.
        session
            .patch_meta(session_id, &patch.quiet())
            .await
            .map_err(failed)?;
        match value {
            Some(value) => metadata.insert(key.into(), value),
            None => metadata.remove(key),
        };
        changed(
            deps,
            family,
            ChangeKind::Pins,
            account.as_deref().map(Subject::account).unwrap_or_default(),
        );
    }
    // The order a turn takes its account in (D139).
    let pin = crate::accounts::pin_of(family, &metadata, &projects);
    let effective = match pin.account {
        Some((account, source)) => Effective {
            account,
            source: match source {
                AccountSource::Session => EffectiveSource::Conversation,
                AccountSource::Project => EffectiveSource::Project,
                AccountSource::Global | AccountSource::Fallback => EffectiveSource::Default,
            },
            project_id: pin.project_id,
        },
        None => Effective {
            account: default,
            source: EffectiveSource::Default,
            project_id: pin.project_id,
        },
    };
    Ok(PinResponse {
        target,
        account,
        effective,
        state: None,
    })
}

/// The metadata field that keeps a conversation's account in `family`, and
/// its value with `account` there; `None` to remove it.
fn stored(
    metadata: &Map<String, Value>,
    family: &str,
    account: Option<&str>,
) -> (&'static str, Option<Value>) {
    if family == tmux::CLAUDE_CODE {
        return (SESSION_KEY, account.map(|account| json!(account)));
    }
    let all = metadata
        .get(SESSION_ACCOUNTS_KEY)
        .and_then(Value::as_object);
    let mut all = all.cloned().unwrap_or_default();
    match account {
        Some(account) => all.insert(family.into(), json!(account)),
        None => all.remove(family),
    };
    let all = (!all.is_empty()).then_some(Value::Object(all));
    (SESSION_ACCOUNTS_KEY, all)
}

async fn pin_project(
    deps: &Deps,
    pinning: Pinning<'_>,
    project_id: &str,
) -> Result<PinResponse, HarnessError> {
    let Pinning {
        family,
        target,
        account,
        default,
    } = pinning;
    if !read_projects(deps)
        .await?
        .iter()
        .any(|project| project.id == project_id)
    {
        return Err(unknown_target("chat project with this id"));
    }
    // A project follows the default account or is pinned: `null` and
    // `"global"` say the same of it (D112).
    let pinned = account.filter(|account| account != tmux::GLOBAL);
    let value = match &pinned {
        Some(id) => json!({ "mode": "pinned", "account_id": id }),
        None => projects::default_account(),
    };
    let field = match family {
        tmux::CLAUDE_CODE => json!({ "account": value }),
        other => json!({ "accounts": { other: value } }),
    };
    let mut request = field;
    request["id"] = json!(project_id);
    let request =
        serde_json::from_value(request).map_err(|error| refused("failed", error.to_string()))?;
    // It tells its own observers, and through them this event's
    // ([`super::projects_changed`]).
    crate::functions::projects::update(deps, request)
        .await
        .map_err(failed)?;
    let effective = Effective {
        account: pinned.clone().unwrap_or(default),
        source: if pinned.is_some() {
            EffectiveSource::Project
        } else {
            EffectiveSource::Default
        },
        project_id: Some(project_id.to_string()),
    };
    Ok(PinResponse {
        target,
        account: pinned,
        effective,
        state: None,
    })
}

async fn read_sessions(deps: &Deps) -> Result<Value, HarnessError> {
    ask(deps, tmux::SESSIONS_LIST_ID, json!({}), OWNER_MS).await
}

async fn pin_window(
    deps: &Deps,
    pinning: Pinning<'_>,
    pane: &str,
) -> Result<PinResponse, HarnessError> {
    let Pinning {
        target, account, ..
    } = pinning;
    if !tmux::has_pane(&read_sessions(deps).await?, pane) {
        return Err(unknown_target("tmux window with this pane"));
    }
    // An older tmux ignores `over_project` and gives the window to the
    // default account: never that in its project's place.
    if account.is_none() {
        match super::takes(deps, tmux::PANE_ACCOUNT_ID, "over_project").await {
            Some(true) => {}
            Some(false) => {
                return Err(refused(
                    "not_supported",
                    "This tmux gives the window to the default account; update tmux to give it \
                     back to its project.",
                ));
            }
            None => {
                return Err(super::owner_unavailable(
                    "What the tmux worker takes could not be read: try again.",
                ));
            }
        }
    }
    let payload = tmux::pane_account_payload(pane, account.as_deref());
    let answer = ask(deps, tmux::PANE_ACCOUNT_ID, payload, SWITCH_MS).await?;
    let state: PinState = super::parse(tmux::PANE_ACCOUNT_ID, answer["state"].clone())?;
    let runs_on = answer["account"].as_str().unwrap_or(tmux::GLOBAL);
    let pinned = account
        .as_deref()
        .is_some_and(|account| account != tmux::GLOBAL);
    // Who pins it, as tmux says from W2 on; an older one doesn't.
    let source = match answer["pinned_by"].as_str() {
        Some("project") => EffectiveSource::Project,
        Some("window") => EffectiveSource::Window,
        _ if pinned => EffectiveSource::Window,
        _ => EffectiveSource::Default,
    };
    let project_id = (source == EffectiveSource::Project)
        .then(|| answer["project_id"].as_str().map(str::to_string))
        .flatten();
    Ok(PinResponse {
        target,
        effective: Effective {
            account: runs_on.to_string(),
            source,
            project_id,
        },
        account,
        state: Some(state),
    })
}

/// The projects and windows pinned to an account. Without tmux there are no
/// windows to list.
pub(super) async fn pins(deps: &Deps, request: PinsRequest) -> Result<PinsResponse, HarnessError> {
    let harness = request.harness.as_deref().map(str::trim);
    let harness = harness.filter(|harness| !harness.is_empty());
    let mut families = Vec::new();
    if harness.is_none_or(|harness| harness == tmux::CLAUDE_CODE) {
        families.push(tmux::CLAUDE_CODE.to_string());
    }
    if harness != Some(tmux::CLAUDE_CODE) {
        let owned = owners::owned(deps).await;
        let held = owned.iter().map(|owned| owned.info.id.clone());
        families.extend(held.filter(|id| harness.is_none_or(|harness| harness == id)));
    }
    match harness {
        // Its usage is all there is of it while no worker holds it.
        Some(tmux::CODEX) if families.is_empty() => {
            return Ok(PinsResponse { pins: Vec::new() });
        }
        Some(harness) if families.is_empty() => return Err(unknown_harness(harness)),
        _ => {}
    }
    let projects = read_projects(deps).await?;
    let pinned = |family: &String| {
        let pins = projects.iter().filter_map(|project| {
            Some(Pin {
                harness: family.clone(),
                account: pinned_in(project, family)?.to_string(),
                target: PinnedTarget {
                    kind: PinnedKind::Project,
                    id: project.id.clone(),
                    name: project.name.clone(),
                    folder: project.folders.first().cloned(),
                    session: None,
                },
            })
        });
        pins.collect::<Vec<Pin>>()
    };
    let mut pins: Vec<Pin> = families.iter().flat_map(pinned).collect();
    if harness.is_some_and(|harness| harness != tmux::CLAUDE_CODE) {
        return Ok(PinsResponse { pins });
    }
    match read_sessions(deps).await {
        Ok(sessions) => pins.extend(tmux::window_pins(&sessions).into_iter().map(|pin| Pin {
            harness: tmux::CLAUDE_CODE.into(),
            target: PinnedTarget {
                kind: PinnedKind::Window,
                id: pin.pane,
                name: pin.name,
                folder: pin.folder,
                session: pin.session,
            },
            account: pin.account,
        })),
        Err(error) => {
            tracing::debug!(%error, "the pinned windows could not be listed; the projects are");
        }
    }
    Ok(PinsResponse { pins })
}

/// The account a window opened in `folder` takes: its project's pin, else
/// the default account, also when the pinned one was removed. `"global"`
/// rather than the default's id: tmux asks, and tmux knows it.
pub(super) async fn resolve(
    deps: &Deps,
    request: ResolveRequest,
) -> Result<ResolveResponse, HarnessError> {
    let family = request.harness.trim();
    // Asked while a window opens: who is known needs no worker's answer.
    if family != tmux::CLAUDE_CODE && !owners::is_known(family) {
        served(deps, family, "resolve a folder's account").await?;
    }
    let folder = projects::normalize_folder(&request.folder, projects::home_dir().as_deref())
        .map_err(|_| invalid_input("`folder` is an absolute folder on the engine's computer."))?;
    let projects = read_projects(deps).await?;
    let project = project_of(&folder, &projects);
    let pinned = project.and_then(|project| pinned_in(project, family));
    let pinned = match pinned {
        Some(account) if !is_gone(deps, family, account).await => Some(account),
        _ => None,
    };
    let (account, source) = match pinned {
        Some(account) => (account, ResolveSource::Project),
        None => (tmux::GLOBAL, ResolveSource::Default),
    };
    Ok(ResolveResponse {
        account: account.to_string(),
        source,
        project_id: project.map(|project| project.id.clone()),
    })
}

/// Whether the family's owner says that it has no `account`. One that doesn't
/// answer in time, or lists no account at all, says nothing: the pin stands,
/// as the default account may be somebody else's.
async fn is_gone(deps: &Deps, family: &str, account: &str) -> bool {
    let accounts = async {
        if family == tmux::CLAUDE_CODE {
            return Some(tmux_accounts(deps).await.ok()?.0);
        }
        let owned = owners::find(deps, family).await?;
        let family = owners::read(deps, &owned, Instant::now()).await.ok()?;
        (family.state != FamilyState::Unavailable).then(|| known(family).0)
    };
    let accounts = tokio::time::timeout(RESOLVE_WAIT, accounts).await;
    let accounts = accounts.ok().flatten().unwrap_or_default();
    !accounts.is_empty() && !accounts.iter().any(|id| id == account)
}

/// The project whose folder holds `folder`: the deepest one; of two that
/// list the same folder, the oldest project (contract §4.3).
fn project_of<'a>(folder: &str, projects: &'a [Project]) -> Option<&'a Project> {
    projects
        .iter()
        .flat_map(|project| project.folders.iter().map(move |own| (project, own)))
        .filter(|(_, own)| projects::folder_contains(own, folder))
        .min_by(|(a, own_a), (b, own_b)| {
            own_b
                .len()
                .cmp(&own_a.len())
                .then(a.created_at_ms.cmp(&b.created_at_ms))
                .then(a.id.cmp(&b.id))
        })
        .map(|(project, _)| project)
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
