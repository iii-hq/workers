//! `browser::profiles::*` — the browser's profiles: sets of sign-ins of their
//! own. `list` is for everybody; the rest are for people.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{FunctionSpec, handler_err, spec};
use crate::caller;
use crate::profiles::{DEFAULT_ID, MAX_PROFILES, Profile};
use crate::session::{Sessions, now_ms};

pub const LIST_ID: &str = "browser::profiles::list";
pub const LIST_DESC: &str = "List the browser profiles: sets of sign-ins kept apart from each other, \"Default\" first. \
     Open a tab in one with `profile` on browser::sessions::start. An agent gets only those it \
     may use.";
pub const CREATE_ID: &str = "browser::profiles::create";
pub const CREATE_DESC: &str = "Make a browser profile, signed in nowhere. At most 24 beside \"Default\". For people, not \
     agents.";
pub const RENAME_ID: &str = "browser::profiles::rename";
pub const RENAME_DESC: &str = "Give a browser profile another name; its tabs and sign-ins stay. \"Default\" keeps its \
     name. For people, not agents.";
pub const SET_AGENTS_ID: &str = "browser::profiles::set-agents";
pub const SET_AGENTS_DESC: &str = "Say whether agents may use a browser profile. When not, an agent can neither open a tab \
     in it nor act in or read its tabs, and recordings of its tabs end. A call without a \
     conversation is taken for a person's, whoever makes it. For people, not agents.";
pub const REMOVE_ID: &str = "browser::profiles::remove";
pub const REMOVE_DESC: &str = "Remove a browser profile and all it holds. Without confirm it only names the open tabs \
     that would close. With confirm: true it closes them, then deletes the profile's sign-ins \
     and downloads, then its name; when the data cannot be deleted the profile stays. For \
     people, not agents.";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProfileInfo {
    /// Stays the same when the profile is renamed.
    pub id: String,
    pub name: String,
    /// The one a tab opens in when nobody names another.
    pub default: bool,
    /// Whether agents may use it.
    pub agents: bool,
    /// Its open tabs, live or asleep.
    pub tabs: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    pub profiles: Vec<ProfileInfo>,
    /// How many there may be beside "Default".
    pub limit: u64,
    /// Why the other profiles are missing, when the list of them cannot be
    /// read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateInput {
    /// 1 to 48 characters. No two profiles have the same name, in any case.
    pub name: String,
    /// Whether agents may use it. Default true.
    #[serde(default)]
    pub agents: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenameInput {
    /// The profile's id, or its name.
    pub profile: String,
    /// 1 to 48 characters. No two profiles have the same name, in any case.
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetAgentsInput {
    /// The profile's id, or its name.
    pub profile: String,
    /// Whether agents may use it.
    pub agents: bool,
}

/// The profile as it is now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ProfileOutput {
    pub profile: ProfileInfo,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SetAgentsOutput {
    pub profile: ProfileInfo,
    /// The tabs whose recording was stopped, since agents may no longer use the
    /// profile: any of them may have been started by one.
    pub recordings_stopped: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveInput {
    /// The profile's id, or its name.
    pub profile: String,
    /// Really remove it. Default false, which only names what would close.
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProfileTab {
    pub session_id: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoveOutput {
    /// False when the call did not say confirm: nothing happened yet.
    pub removed: bool,
    /// The name of the profile.
    pub name: String,
    /// The open tabs that close with it, or have.
    pub tabs: Vec<ProfileTab>,
}

fn info(sessions: &Sessions, profile: Profile) -> ProfileInfo {
    ProfileInfo {
        default: profile.is_default(),
        agents: profile.agents,
        tabs: sessions.tabs_of(&profile.id).len() as u64,
        id: profile.id,
        name: profile.name,
    }
}

/// Refuse an agent what is a person's to decide.
pub(super) fn people_only(what: &str) -> Result<(), Error> {
    if caller::is_agent() {
        return Err(handler_err(format!("{what} is for a person, not an agent")));
    }
    Ok(())
}

/// The profile a person named, by id or by name.
pub(super) fn named(sessions: &Sessions, wanted: &str) -> Result<Profile, Error> {
    sessions
        .profiles
        .find(wanted)
        .map_err(handler_err)?
        .ok_or_else(|| handler_err(format!("there is no browser profile {wanted:?}")))
}

/// The profile a caller may clear: any for a person, for an agent one it may
/// use. The default one when nobody named another.
pub(super) fn to_clear(sessions: &Sessions, wanted: Option<&str>) -> Result<Profile, Error> {
    let name = wanted.unwrap_or(DEFAULT_ID);
    if !caller::is_agent() {
        return named(sessions, name);
    }
    match sessions.profiles.find(name).map_err(handler_err)? {
        Some(profile) if profile.agents => Ok(profile),
        _ if wanted.is_none() => Err(handler_err(
            "agents may not use the default browser profile, nor clear it",
        )),
        // The same for one that is closed to agents: it is not named to them.
        _ => Err(handler_err(format!(
            "there is no browser profile {name:?} for agents"
        ))),
    }
}

fn list(sessions: &Sessions) -> ListOutput {
    let (mut profiles, error) = sessions.profiles.all();
    if caller::is_agent() {
        profiles.retain(|profile| profile.agents);
    }
    ListOutput {
        profiles: profiles.into_iter().map(|p| info(sessions, p)).collect(),
        limit: MAX_PROFILES as u64,
        error,
    }
}

fn create(sessions: &Sessions, req: CreateInput) -> Result<ProfileOutput, Error> {
    people_only("making a browser profile")?;
    let made = sessions
        .profiles
        .create(&req.name, req.agents.unwrap_or(true), now_ms())
        .map_err(handler_err)?;
    Ok(ProfileOutput {
        profile: info(sessions, made),
    })
}

async fn rename(sessions: &Sessions, req: RenameInput) -> Result<ProfileOutput, Error> {
    people_only("renaming a browser profile")?;
    let profile = named(sessions, &req.profile)?;
    let renamed = sessions
        .profiles
        .rename(&profile.id, &req.name)
        .map_err(handler_err)?;
    // Their tabs show the name.
    sessions.announce_tabs_of(&renamed.id).await;
    Ok(ProfileOutput {
        profile: info(sessions, renamed),
    })
}

async fn set_agents(sessions: &Sessions, req: SetAgentsInput) -> Result<SetAgentsOutput, Error> {
    people_only("saying which browser profiles agents may use")?;
    let profile = named(sessions, &req.profile)?;
    let (changed, recordings_stopped) = sessions
        .set_agents(&profile.id, req.agents)
        .await
        .map_err(handler_err)?;
    Ok(SetAgentsOutput {
        profile: info(sessions, changed),
        recordings_stopped,
    })
}

async fn remove(sessions: &Arc<Sessions>, req: RemoveInput) -> Result<RemoveOutput, Error> {
    people_only("removing a browser profile")?;
    let profile = named(sessions, &req.profile)?;
    if profile.is_default() {
        return Err(handler_err(
            "the default browser profile cannot be removed; clear its data instead",
        ));
    }
    let tabs = sessions
        .tabs_of(&profile.id)
        .iter()
        .map(|tab| ProfileTab {
            session_id: tab.id.clone(),
            url: tab.url(),
            title: Some(tab.title()).filter(|title| !title.is_empty()),
        })
        .collect();
    if req.confirm {
        sessions
            .remove_profile(&profile.id)
            .await
            .map_err(handler_err)?;
    }
    Ok(RemoveOutput {
        removed: req.confirm,
        name: profile.name,
        tabs,
    })
}

pub(super) fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<ListInput, ListOutput>(LIST_ID, LIST_DESC),
        spec::<CreateInput, ProfileOutput>(CREATE_ID, CREATE_DESC),
        spec::<RenameInput, ProfileOutput>(RENAME_ID, RENAME_DESC),
        spec::<SetAgentsInput, SetAgentsOutput>(SET_AGENTS_ID, SET_AGENTS_DESC),
        spec::<RemoveInput, RemoveOutput>(REMOVE_ID, REMOVE_DESC),
    ]
}

/// None can be observed: they are between the caller and the worker.
pub(super) fn register(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        LIST_ID,
        RegisterFunction::new_async(move |_req: ListInput| {
            let sx = sx.clone();
            async move { Ok::<_, Error>(list(&sx)) }
        })
        .description(LIST_DESC)
        .metadata(json!({ "title": "List browser profiles" }))
        .observable(false),
    );
    let sx = sessions.clone();
    iii.register_function(
        CREATE_ID,
        RegisterFunction::new_async(move |req: CreateInput| {
            let sx = sx.clone();
            async move { create(&sx, req) }
        })
        .description(CREATE_DESC)
        .metadata(json!({ "title": "Make a browser profile" }))
        .observable(false),
    );
    let sx = sessions.clone();
    iii.register_function(
        RENAME_ID,
        RegisterFunction::new_async(move |req: RenameInput| {
            let sx = sx.clone();
            async move { rename(&sx, req).await }
        })
        .description(RENAME_DESC)
        .metadata(json!({ "title": "Rename a browser profile" }))
        .observable(false),
    );
    let sx = sessions.clone();
    iii.register_function(
        SET_AGENTS_ID,
        RegisterFunction::new_async(move |req: SetAgentsInput| {
            let sx = sx.clone();
            async move { set_agents(&sx, req).await }
        })
        .description(SET_AGENTS_DESC)
        .metadata(json!({ "title": "Open a profile to agents" }))
        .observable(false),
    );
    let sx = sessions.clone();
    iii.register_function(
        REMOVE_ID,
        RegisterFunction::new_async(move |req: RemoveInput| {
            let sx = sx.clone();
            async move { remove(&sx, req).await }
        })
        .description(REMOVE_DESC)
        .metadata(json!({ "title": "Remove a browser profile" }))
        .observable(false),
    );
}
