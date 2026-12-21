//! Pins (contract §2.5, D112, D113) and `resolve` (§4.3). A conversation's
//! pin is its session's `claude_account`, a project's is its `account`,
//! both the harness's own; a window's is tmux's mark on the pane.

use serde_json::{Value, json};

use super::feed::{Subject, changed};
use super::tmux;
use super::wire::{
    ChangeKind, Effective, EffectiveSource, Pin, PinRequest, PinResponse, PinState, PinTarget,
    PinnedKind, PinnedTarget, PinsRequest, PinsResponse, ResolveRequest, ResolveResponse,
    ResolveSource,
};
use super::{
    OWNER_MS, SWITCH_MS, driven_family, invalid_input, listed, owner_error, refused,
    unknown_account,
};
use crate::accounts::{AccountSource, SESSION_KEY, pinned_account};
use crate::clients::session::MetaPatch;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::{self, Project};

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
    driven_family(&request.harness, "pin")?;
    let Some(account) = request.account else {
        return Err(invalid_input(
            "`account` is an account id, \"global\" for the default account, or null to remove the pin.",
        ));
    };
    let account = account.map(|account| account.trim().to_string());
    if account.as_deref() == Some("") {
        return Err(invalid_input("`account` is empty: null removes the pin."));
    }
    // The default account, to say what the target runs on now; only an
    // account id needs tmux to answer.
    let snapshot = tmux::call(&deps.iii, tmux::LIST_ID, json!({}), OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::LIST_ID, error))
        .and_then(|value| super::parse::<tmux::Snapshot>(tmux::LIST_ID, value));
    let default = match (&account, snapshot) {
        (Some(id), snapshot) if id != tmux::GLOBAL => {
            let snapshot = snapshot?;
            if snapshot.account(id).is_none() {
                return Err(unknown_account(id));
            }
            snapshot.global
        }
        (_, snapshot) => snapshot.map(|snapshot| snapshot.global).unwrap_or_default(),
    };
    let default = if default.is_empty() {
        tmux::GLOBAL.to_string()
    } else {
        default
    };
    let target = request.target;
    match (&target.conversation, &target.project, &target.window) {
        (Some(session), None, None) => {
            let session = session.trim().to_string();
            pin_conversation(deps, target, &session, account, default).await
        }
        (None, Some(project), None) => {
            let project = project.trim().to_string();
            pin_project(deps, target, &project, account, default).await
        }
        (None, None, Some(pane)) => {
            let pane = pane.trim().to_string();
            pin_window(deps, target, &pane, account).await
        }
        _ => Err(invalid_input(
            "`target` is one of { conversation }, { project } or { window }.",
        )),
    }
}

async fn pin_conversation(
    deps: &Deps,
    target: PinTarget,
    session_id: &str,
    account: Option<String>,
    default: String,
) -> Result<PinResponse, HarnessError> {
    let session = deps.session().await;
    let mut metadata = session
        .metadata_of(session_id)
        .await
        .map_err(failed)?
        .ok_or_else(|| unknown_target("conversation with this id"))?;
    // Read before the write: a call that fails changes nothing.
    let projects = read_projects(deps).await?;
    let wanted = account.as_ref().map(|account| json!(account));
    if metadata.get(SESSION_KEY) != wanted.as_ref() {
        let patch = match &wanted {
            Some(account) => MetaPatch::set(SESSION_KEY, account.clone()),
            None => MetaPatch::unset(SESSION_KEY),
        };
        // Choosing an account is not activity: the lists keep their order.
        session
            .patch_meta(session_id, &patch.quiet())
            .await
            .map_err(failed)?;
        match wanted {
            Some(account) => metadata.insert(SESSION_KEY.into(), account),
            None => metadata.remove(SESSION_KEY),
        };
        changed(
            deps,
            tmux::CLAUDE_CODE,
            ChangeKind::Pins,
            account.as_deref().map(Subject::account).unwrap_or_default(),
        );
    }
    // The order a turn takes its account in (D139).
    let pin = crate::accounts::pin_of(&metadata, &projects);
    let effective = match pin.account {
        Some((account, source)) => Effective {
            account,
            source: match source {
                AccountSource::Session => EffectiveSource::Conversation,
                AccountSource::Project => EffectiveSource::Project,
                AccountSource::Global => EffectiveSource::Default,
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

async fn pin_project(
    deps: &Deps,
    target: PinTarget,
    project_id: &str,
    account: Option<String>,
    default: String,
) -> Result<PinResponse, HarnessError> {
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
    let request = serde_json::from_value(json!({ "id": project_id, "account": value }))
        .map_err(|error| refused("failed", error.to_string()))?;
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
    tmux::call(&deps.iii, tmux::SESSIONS_LIST_ID, json!({}), OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::SESSIONS_LIST_ID, error))
}

async fn pin_window(
    deps: &Deps,
    target: PinTarget,
    pane: &str,
    account: Option<String>,
) -> Result<PinResponse, HarnessError> {
    if !tmux::has_pane(&read_sessions(deps).await?, pane) {
        return Err(unknown_target("tmux window with this pane"));
    }
    let payload = tmux::pane_account_payload(pane, account.as_deref());
    let answer = tmux::call(&deps.iii, tmux::PANE_ACCOUNT_ID, payload, SWITCH_MS)
        .await
        .map_err(|error| owner_error(tmux::PANE_ACCOUNT_ID, error))?;
    let state: PinState = super::parse(tmux::PANE_ACCOUNT_ID, answer["state"].clone())?;
    let runs_on = answer["account"].as_str().unwrap_or(tmux::GLOBAL);
    let pinned = account
        .as_deref()
        .is_some_and(|account| account != tmux::GLOBAL);
    Ok(PinResponse {
        target,
        effective: Effective {
            account: runs_on.to_string(),
            source: if pinned {
                EffectiveSource::Window
            } else {
                EffectiveSource::Default
            },
            project_id: None,
        },
        account,
        state: Some(state),
    })
}

/// The projects and windows pinned to an account. Without tmux there are no
/// windows to list.
pub(super) async fn pins(deps: &Deps, request: PinsRequest) -> Result<PinsResponse, HarnessError> {
    if let Some(harness) = &request.harness {
        match harness.trim() {
            tmux::CLAUDE_CODE => {}
            tmux::CODEX => return Ok(PinsResponse { pins: Vec::new() }),
            other => return Err(super::unknown_harness(other)),
        }
    }
    let mut pins: Vec<Pin> = read_projects(deps)
        .await?
        .into_iter()
        .filter_map(|project| {
            let account = pinned_account(&project.account)?.to_string();
            Some(Pin {
                harness: tmux::CLAUDE_CODE.into(),
                target: PinnedTarget {
                    kind: PinnedKind::Project,
                    id: project.id,
                    name: project.name,
                    folder: project.folders.into_iter().next(),
                    session: None,
                },
                account,
            })
        })
        .collect();
    if listed(&*deps.functions().await, tmux::SESSIONS_LIST_ID) {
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
    }
    Ok(PinsResponse { pins })
}

/// The account a window opened in `folder` takes: its project's pin, else
/// the default account. `"global"` rather than the default's id: tmux asks,
/// and tmux knows it.
pub(super) async fn resolve(
    deps: &Deps,
    request: ResolveRequest,
) -> Result<ResolveResponse, HarnessError> {
    driven_family(&request.harness, "resolve a folder's account")?;
    let folder = projects::normalize_folder(&request.folder, projects::home_dir().as_deref())
        .map_err(|_| invalid_input("`folder` is an absolute folder on the engine's computer."))?;
    let projects = read_projects(deps).await?;
    let project = project_of(&folder, &projects);
    Ok(
        match project.map(|project| (project, pinned_account(&project.account))) {
            Some((project, Some(account))) => ResolveResponse {
                account: account.to_string(),
                source: ResolveSource::Project,
                project_id: Some(project.id.clone()),
            },
            found => ResolveResponse {
                account: tmux::GLOBAL.into(),
                source: ResolveSource::Default,
                project_id: found.map(|(project, _)| project.id.clone()),
            },
        },
    )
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
