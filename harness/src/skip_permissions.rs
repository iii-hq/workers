//! Skipping Claude Code's permission prompts (claude-code-skip-permissions
//! §1-§3): the global switch (`harness::chat-settings`,
//! `claude_code.skip_permissions`, off by default), a project's override
//! (`skip_permissions {mode}` on its record), and what each turn of the
//! external harness `claude-code` is told when it starts.
//!
//! The permission mode picked in the chat itself (Manual, Auto or Full, kept
//! by approval-gate) comes before both: a confirmed Full skips the prompts, Manual and
//! Auto ask, and the turn names which. The switch decides where nobody
//! picked one.
//!
//! The harness only decides and tells (D3): provider-claude-code starts
//! Claude Code with `--dangerously-skip-permissions` for a turn whose
//! `skip_permissions.on` is true, and never for a conversation an iii agent
//! started as its sub-agent (D5). Doubt asks (D10): a turn whose project
//! cannot be told, or whose project holds a mode this harness cannot read,
//! is told `on: false`, and so is one whose approval-gate gives no clear
//! answer.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::accounts_facade::calls::{self, CallError};
use crate::clients::SessionClient;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::Project;

/// The external harness whose turns carry the setting: provider-claude-code's
/// (its harness id is also the provider's name).
pub const HARNESS: &str = crate::accounts::PROVIDER;

/// The project record's field.
pub const PROJECT_FIELD: &str = "skip_permissions";

/// approval-gate's read of a chat's permission mode.
const GATE_FN: &str = "approval::get-settings";
/// How long a turn waits for it in all; then it asks.
const GATE_MS: u64 = 2_000;

/// A project's `skip_permissions.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectMode {
    /// Follow the global Chat setting (the default).
    Inherit,
    /// Always skip the prompts in this project.
    On,
    /// Always ask in this project, whatever the global setting says.
    Off,
}

impl ProjectMode {
    fn parse(mode: &str) -> Option<Self> {
        match mode {
            "inherit" => Some(Self::Inherit),
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

/// The value a project holds until someone sets it, and what a record
/// stored before this feature reads as.
pub fn default_project_setting() -> Value {
    json!({ "mode": "inherit" })
}

/// A project's setting as `harness::projects::create` and `update` store
/// it: exactly `{mode: "inherit" | "on" | "off"}`. Anything else is refused
/// with `bad_setting`, `field: "skip_permissions"`.
pub fn validate_project_setting(value: &Value) -> Result<Value, HarnessError> {
    let refuse = || {
        HarnessError::rejected(
            "bad_setting",
            "Permission prompts are { mode: \"inherit\" } (the default), { mode: \"on\" } (skip) \
             or { mode: \"off\" } (ask).",
            json!({ "field": PROJECT_FIELD, "skip_permissions": value }),
        )
    };
    let object = value.as_object().ok_or_else(refuse)?;
    if object.len() != 1 {
        return Err(refuse());
    }
    let mode = object
        .get("mode")
        .and_then(Value::as_str)
        .and_then(ProjectMode::parse)
        .ok_or_else(refuse)?;
    Ok(json!({ "mode": mode.as_str() }))
}

/// A stored project's mode. A record stored before this feature has none
/// and reads as `inherit` ([`default_project_setting`]); a value this
/// harness cannot read (written by hand, or by a later harness) counts as
/// `off` (D10): doubt never turns prompts off.
pub fn project_mode(value: &Value) -> ProjectMode {
    value
        .get("mode")
        .and_then(Value::as_str)
        .and_then(ProjectMode::parse)
        .unwrap_or(ProjectMode::Off)
}

/// A stored project's setting as `harness::projects::list` and the writes
/// answer it: `{mode}` as the resolution reads it ([`project_mode`]). The
/// stored value itself stays as written until an update sets it.
pub fn shown_project_setting(value: &Value) -> Value {
    json!({ "mode": project_mode(value).as_str() })
}

/// Which level decided a turn's setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SkipPermissionsSource {
    /// Somebody picked a permission mode in this chat: Full skips the
    /// prompts, Manual and Auto ask.
    Chat,
    /// The conversation's project says `on` or `off` (a mode this harness
    /// cannot read counts as `off`).
    Project,
    /// The global Chat setting (no project, or one that inherits).
    Global,
    /// The conversation's project could not be told (its metadata, a
    /// parent's, or the projects could not be read), or approval-gate did
    /// not say which mode its chat is in: the turn asks (D10).
    Unresolved,
}

/// A permission mode picked in the chat with which Claude Code asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskMode {
    /// Claude Code asks the person.
    Manual,
    /// Claude Code's own auto mode decides what it asks about.
    Auto,
}

/// `skip_permissions {on, source, mode?}`: what a `claude-code` turn's payload
/// carries, always (also when `on` is false), and what the verbose
/// `harness::status` shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnSkipPermissions {
    /// Run Claude Code with `--dangerously-skip-permissions`.
    pub on: bool,
    pub source: SkipPermissionsSource,
    /// The mode picked in this chat, for `source: "chat"` with `on: false`:
    /// the one Claude Code starts in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<AskMode>,
}

impl TurnSkipPermissions {
    fn global(on: bool) -> Self {
        Self {
            on,
            source: SkipPermissionsSource::Global,
            mode: None,
        }
    }

    fn chat(picked: Picked) -> Self {
        let mode = match picked {
            Picked::Full => None,
            Picked::Asks(mode) => Some(mode),
        };
        Self {
            on: picked == Picked::Full,
            source: SkipPermissionsSource::Chat,
            mode,
        }
    }

    /// What a turn gets when its project, or its chat's mode, cannot be told
    /// (D10): it asks.
    pub fn unresolved() -> Self {
        Self {
            on: false,
            source: SkipPermissionsSource::Unresolved,
            mode: None,
        }
    }
}

/// The setting as a turn's record keeps it. A harness from before the chat's own
/// mode counted doesn't know the source `chat` and could not read the record, so
/// it finds `unresolved` there, and beside it what it passes over.
pub(crate) mod stored {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{SkipPermissionsSource, TurnSkipPermissions};

    #[derive(Serialize, Deserialize)]
    struct Stored {
        #[serde(flatten)]
        setting: TurnSkipPermissions,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        picked_in_chat: bool,
    }

    pub fn serialize<S: Serializer>(
        setting: &Option<TurnSkipPermissions>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let stored = setting.map(|mut setting| {
            let picked_in_chat = setting.source == SkipPermissionsSource::Chat;
            if picked_in_chat {
                setting.source = SkipPermissionsSource::Unresolved;
            }
            Stored {
                setting,
                picked_in_chat,
            }
        });
        stored.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<TurnSkipPermissions>, D::Error> {
        let stored = Option::<Stored>::deserialize(deserializer)?;
        Ok(stored.map(|stored| {
            let mut setting = stored.setting;
            if stored.picked_in_chat {
                setting.source = SkipPermissionsSource::Chat;
            }
            setting
        }))
    }
}

/// The permission mode somebody picked in a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picked {
    Full,
    Asks(AskMode),
}

/// The mode picked in a chat, from what the gate `answer`ed about it. `None`:
/// nobody picked one. A record alone is no pick: "always allow" writes one
/// too, with the default mode in it and no `mode_set_at`. Full counts only once
/// somebody confirmed in this chat that it asks nothing (`full_confirmed_at`): a
/// console also writes the deployment's default into a chat it opens.
fn picked_in(answer: &Value) -> Result<Option<Picked>, String> {
    let settings = &answer["settings"];
    match answer["source"].as_str() {
        Some("defaults") => return Ok(None),
        Some("stored") => {}
        _ => return Err("the answer does not say whether the chat has settings".into()),
    }
    if settings["mode_set_at"].as_i64().unwrap_or(0) <= 0 {
        return Ok(None);
    }
    match settings["mode"].as_str() {
        Some("full") => {
            let confirmed = settings["full_confirmed_at"].as_i64().unwrap_or(0) > 0;
            Ok(confirmed.then_some(Picked::Full))
        }
        Some("manual") => Ok(Some(Picked::Asks(AskMode::Manual))),
        Some("auto") => Ok(Some(Picked::Asks(AskMode::Auto))),
        _ => Err("the chat has a mode this harness does not know".into()),
    }
}

/// The mode somebody picked in this very chat; no other chat's counts. `None`:
/// nobody did, or no approval-gate runs here.
async fn picked(deps: &Deps, session_id: &str) -> Result<Option<Picked>, String> {
    if deps.function_known_absent(GATE_FN).await {
        return Ok(None);
    }
    let payload = json!({ "session_id": session_id });
    let answer = match calls::call(&deps.iii, GATE_FN, payload, GATE_MS).await {
        Ok(answer) => answer,
        Err(CallError::Absent) => return Ok(None),
        Err(error) => return Err(format!("{error:?}")),
    };
    picked_in(&answer)
}

/// §3's order below the chat's own mode (pure): the conversation's project
/// when it says `on` or `off` (or holds a mode this harness cannot read,
/// which is `off`), else the global value. `project` is `None` for a
/// conversation in no project, or in one that is gone.
pub fn resolve_with(project: Option<&Project>, global: bool) -> TurnSkipPermissions {
    match project.map(|project| project_mode(&project.skip_permissions)) {
        Some(ProjectMode::On) => TurnSkipPermissions {
            on: true,
            source: SkipPermissionsSource::Project,
            mode: None,
        },
        Some(ProjectMode::Off) => TurnSkipPermissions {
            on: false,
            source: SkipPermissionsSource::Project,
            mode: None,
        },
        Some(ProjectMode::Inherit) | None => TurnSkipPermissions::global(global),
    }
}

fn project_id_of(metadata: &Map<String, Value>) -> Option<&str> {
    metadata
        .get(crate::projects::METADATA_KEY)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && *id != crate::projects::NONE)
}

/// Most links followed up from a conversation towards its root: well past
/// the sub-agent depth budget (`max_depth`, 3 by default) plus a side chat.
/// A longer chain is unresolved, as a loop is.
const MAX_HOPS: usize = 16;

/// The session one level up: a sub-agent's parent (`parent_session_id`),
/// else a side chat's conversation (`side_chat_of`; a side chat kept as a
/// conversation of its own has none).
fn link_up(metadata: &Map<String, Value>) -> Option<String> {
    metadata
        .get("parent_session_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .or_else(|| crate::side_chat::side_chat_parent(metadata))
        .map(str::to_string)
}

/// The project a conversation's turns follow (§3): its root
/// conversation's, reached by walking up from a sub-agent to its parent
/// (`parent`, else its own `metadata.parent_session_id`) and from a side
/// chat to its conversation, as many levels as there are (at most
/// [`MAX_HOPS`]). The copies of `project_id` made at spawn time go stale
/// when the root moves. An ancestor that is gone leaves the deepest copy
/// that still exists. `Ok(None)`: no project (`"none"` included). `Err`:
/// the project cannot be told (a read failed, the session itself is gone,
/// the parents loop or run deeper than [`MAX_HOPS`]).
async fn conversation_project(
    session: &SessionClient,
    session_id: &str,
    parent: Option<&str>,
) -> Result<Option<String>, String> {
    let read = |id: String| async move {
        session
            .metadata_of(&id)
            .await
            .map_err(|error| format!("the metadata of {id} could not be read: {error}"))
    };
    let mut metadata = read(session_id.to_string())
        .await?
        .ok_or_else(|| format!("the session {session_id} does not exist"))?;
    let mut seen = std::collections::HashSet::from([session_id.to_string()]);
    let mut next = parent.map(str::to_string).or_else(|| link_up(&metadata));
    while let Some(up) = next {
        if !seen.insert(up.clone()) {
            return Err(format!("the conversation's parents loop at {up}"));
        }
        if seen.len() > MAX_HOPS + 1 {
            return Err(format!("the conversation has more than {MAX_HOPS} parents"));
        }
        match read(up).await? {
            Some(above) => {
                next = link_up(&above);
                metadata = above;
            }
            None => break,
        }
    }
    Ok(project_id_of(&metadata).map(str::to_string))
}

/// Resolve the setting of a `claude-code` turn of `session_id` that is
/// starting (§3): the mode picked in the chat, else its project's, else the
/// global one. Never fails the turn: when the conversation's project cannot
/// be told (its metadata, a parent's, or the projects cannot be read), or
/// approval-gate is there and does not say the chat's mode in time, the turn
/// asks (`unresolved`, D10) and a warning is logged.
///
/// Not for a chat that was handed over: its turns get [`beside_the_mode`].
pub async fn resolve(deps: &Deps, session_id: &str, parent: Option<&str>) -> TurnSkipPermissions {
    let limit = std::time::Duration::from_millis(GATE_MS);
    let picked = tokio::time::timeout(limit, picked(deps, session_id))
        .await
        .unwrap_or_else(|_| Err("no answer in time".into()));
    match picked {
        Ok(Some(picked)) => return TurnSkipPermissions::chat(picked),
        Ok(None) => {}
        Err(error) => {
            tracing::warn!(session_id, %error, "skip_permissions: approval-gate did not say the chat's mode; the turn asks");
            return TurnSkipPermissions::unresolved();
        }
    }
    beside_the_mode(deps, session_id, parent).await
}

/// What the project and the global switch say, without the mode picked in the
/// chat. A turn of a chat that was handed over gets this: Claude Code reads the
/// mode itself at each question there, and a project set to Ask asks on Full
/// too, which the picked mode would hide.
pub async fn beside_the_mode(
    deps: &Deps,
    session_id: &str,
    parent: Option<&str>,
) -> TurnSkipPermissions {
    let (global, projects_file_path) = {
        let cfg = deps.cfg().await;
        (
            cfg.claude_code.skip_permissions,
            cfg.projects_file_path.clone(),
        )
    };
    let session = deps.session().await;
    let project_id = match conversation_project(&session, session_id, parent).await {
        Ok(Some(id)) => id,
        Ok(None) => return TurnSkipPermissions::global(global),
        Err(error) => {
            tracing::warn!(session_id, %error, "skip_permissions: the conversation's project could not be told; the turn asks");
            return TurnSkipPermissions::unresolved();
        }
    };
    match deps.projects.list(&projects_file_path).await {
        Ok(document) => resolve_with(
            document
                .projects
                .iter()
                .find(|project| project.id == project_id),
            global,
        ),
        Err(error) => {
            tracing::warn!(session_id, project_id, %error, "skip_permissions: the projects could not be read; the turn asks");
            TurnSkipPermissions::unresolved()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(skip_permissions: Value) -> Project {
        serde_json::from_value(json!({
            "id": "prj_a", "name": "acme-web", "color": "teal", "folders": ["/home/dev/acme-web"],
            "skip_permissions": skip_permissions, "created_at_ms": 1, "updated_at_ms": 1
        }))
        .unwrap()
    }

    #[test]
    fn a_project_setting_is_exactly_one_of_three_modes() {
        for mode in ["inherit", "on", "off"] {
            assert_eq!(
                validate_project_setting(&json!({ "mode": mode })).unwrap(),
                json!({ "mode": mode })
            );
        }
        for bad in [
            json!({ "mode": "ON" }),
            json!({ "mode": "skip" }),
            json!({ "mode": null }),
            json!({ "mode": "on", "source": "project" }),
            json!({ "on": true }),
            json!({}),
            json!("inherit"),
            json!(false),
            Value::Null,
        ] {
            let error = validate_project_setting(&bad).unwrap_err();
            assert_eq!(
                error.rejected_code().as_deref(),
                Some("bad_setting"),
                "{bad}"
            );
            let HarnessError::Rejected(wire) = &error else {
                unreachable!()
            };
            let body: Value = serde_json::from_str(wire).unwrap();
            assert_eq!(body["field"], "skip_permissions", "{bad}");
        }
    }

    #[test]
    fn a_stored_value_it_cannot_read_counts_as_off() {
        assert_eq!(project_mode(&json!({ "mode": "on" })), ProjectMode::On);
        assert_eq!(project_mode(&json!({ "mode": "off" })), ProjectMode::Off);
        assert_eq!(
            project_mode(&json!({ "mode": "inherit" })),
            ProjectMode::Inherit
        );
        // A later harness's extra field beside a mode this one knows.
        assert_eq!(
            project_mode(&json!({ "mode": "on", "until": 5 })),
            ProjectMode::On
        );
        for odd in [
            json!({ "mode": "sometimes" }),
            json!({ "mode": 7 }),
            json!({}),
            json!("on"),
            Value::Null,
        ] {
            assert_eq!(project_mode(&odd), ProjectMode::Off, "{odd}");
            assert_eq!(
                shown_project_setting(&odd),
                json!({ "mode": "off" }),
                "{odd}"
            );
        }
        assert_eq!(
            shown_project_setting(&json!({ "mode": "on", "until": 5 })),
            json!({ "mode": "on" })
        );
        // A record stored before this feature inherits.
        let old: Project = serde_json::from_value(json!({
            "id": "prj_old", "name": "old", "color": "teal", "folders": ["/w"],
            "created_at_ms": 1, "updated_at_ms": 1
        }))
        .unwrap();
        assert_eq!(old.skip_permissions, json!({ "mode": "inherit" }));
        assert_eq!(project_mode(&old.skip_permissions), ProjectMode::Inherit);
    }

    /// §3's table: a project's `on`/`off` wins over the global value (a
    /// mode it cannot read is `off`, D10); a project that inherits, none,
    /// or one gone follows it.
    #[test]
    fn the_project_decides_before_the_global_setting() {
        let on = project(json!({ "mode": "on" }));
        let off = project(json!({ "mode": "off" }));
        let inherit = project(json!({ "mode": "inherit" }));
        let unreadable = project(json!({ "mode": 7 }));
        for global in [false, true] {
            assert_eq!(
                resolve_with(Some(&on), global),
                TurnSkipPermissions {
                    on: true,
                    source: SkipPermissionsSource::Project,
                    mode: None
                }
            );
            for asks in [&off, &unreadable] {
                assert_eq!(
                    resolve_with(Some(asks), global),
                    TurnSkipPermissions {
                        on: false,
                        source: SkipPermissionsSource::Project,
                        mode: None
                    }
                );
            }
            for follows in [Some(&inherit), None] {
                assert_eq!(
                    resolve_with(follows, global),
                    TurnSkipPermissions {
                        on: global,
                        source: SkipPermissionsSource::Global,
                        mode: None
                    }
                );
            }
        }
        assert_eq!(
            serde_json::to_value(resolve_with(Some(&on), false)).unwrap(),
            json!({ "on": true, "source": "project" })
        );
        assert_eq!(
            serde_json::to_value(resolve_with(None, false)).unwrap(),
            json!({ "on": false, "source": "global" })
        );
        assert_eq!(
            serde_json::to_value(TurnSkipPermissions::unresolved()).unwrap(),
            json!({ "on": false, "source": "unresolved" })
        );
    }

    // Prevents: a record that only an "always allow" wrote taken for a pick,
    // which would turn the switch off (or, on a default of Full, the prompts)
    // in a chat where nobody chose; and an answer this harness cannot read
    // taken for "nobody picked one".
    #[test]
    fn only_a_mode_somebody_set_is_a_pick() {
        let answer = |source: &str, mode: &str, set_at: i64| json!({ "source": source, "settings": { "mode": mode, "mode_set_at": set_at } });
        for (mode, picked) in [
            ("manual", Picked::Asks(AskMode::Manual)),
            ("auto", Picked::Asks(AskMode::Auto)),
        ] {
            assert_eq!(picked_in(&answer("stored", mode, 7)), Ok(Some(picked)));
            assert_eq!(picked_in(&answer("stored", mode, 0)), Ok(None), "{mode}");
            assert_eq!(picked_in(&answer("defaults", mode, 7)), Ok(None), "{mode}");
        }
        for (set_at, confirmed_at, picked) in
            [(7, 7, Some(Picked::Full)), (7, 0, None), (0, 7, None)]
        {
            let mut full = answer("stored", "full", set_at);
            assert_eq!(picked_in(&full), Ok(None), "an older gate");
            full["settings"]["full_confirmed_at"] = json!(confirmed_at);
            assert_eq!(picked_in(&full), Ok(picked), "{full}");
        }
        for odd in [
            answer("stored", "sometimes", 7),
            answer("elsewhere", "full", 7),
            json!({ "settings": { "mode": "full", "mode_set_at": 7 } }),
            json!({ "source": "stored", "settings": { "mode_set_at": 7 } }),
            Value::Null,
        ] {
            assert!(picked_in(&odd).is_err(), "{odd}");
        }
        assert_eq!(
            serde_json::to_value(TurnSkipPermissions::chat(Picked::Full)).unwrap(),
            json!({ "on": true, "source": "chat" })
        );
        assert_eq!(
            serde_json::to_value(TurnSkipPermissions::chat(Picked::Asks(AskMode::Manual))).unwrap(),
            json!({ "on": false, "source": "chat", "mode": "manual" })
        );
    }
}
