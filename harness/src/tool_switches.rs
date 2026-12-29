//! Skills and MCP servers switched off, for a project or in general.
//!
//! The switches are kept by name, `{skills: {<name>: true | false}, servers:
//! {<name>: true | false}}`, on a project's record (`tools`) and in the Chat
//! settings (`tools`), and only where they differ: the project's word counts
//! first, then the general one, else a name is on. [`resolve`] works out at
//! the start of a turn what is off for it, from its root conversation's
//! project; [`policy`] is the turn's dispatch policy with that in it, which
//! every list, search, load and call of the turn goes through.
//!
//! Off is no lock on a skill's file: an agent that may read files can still
//! read it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::LoadedEntry;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::{chat_settings, projects};
use crate::policy::CompiledPolicy;
use crate::projects::Project;
use crate::skills::{SKILLS_GET_ID, SkillsSnapshot};
use crate::skip_permissions::{conversation_project, link_up, project_id_of};
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::{FunctionPolicy, TurnRecord};
use crate::window::Window;

/// The key on a project's record and in the Chat settings.
pub const FIELD: &str = "tools";

const SKILLS_INDEX_ID: &str = "directory::skills::index";
/// In the index's input what to leave out, in its answer what was.
const WITHOUT: &str = "without";

/// What can be switched, as `harness::projects::list` tells clients.
pub const KINDS: [&str; 2] = ["skills", "servers"];

/// The switches of one level. Names count without regard to case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolSwitches {
    /// Skills, by the name agents call them (`name` in
    /// `directory::skills::list`): `true` is on, `false` is off.
    #[serde(default)]
    pub skills: BTreeMap<String, bool>,
    /// MCP servers, by their name in mcp-client (`mcp::<name>::*`).
    #[serde(default)]
    pub servers: BTreeMap<String, bool>,
}

impl ToolSwitches {
    /// The stored switches. A value that is not `true` or `false` (written by
    /// hand, or by a later harness) counts as off.
    pub fn read(stored: &Value) -> Self {
        let kind = |kind: &str| {
            let names = stored.get(kind).and_then(Value::as_object);
            names
                .into_iter()
                .flatten()
                .map(|(name, on)| (name.clone(), on == &Value::Bool(true)))
                .collect()
        };
        Self {
            skills: kind("skills"),
            servers: kind("servers"),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.skills.is_empty() && self.servers.is_empty()
    }
}

/// A change of the switches: only the names it changes, `null` takes one away.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolsPatch {
    #[serde(default)]
    pub skills: BTreeMap<String, Option<bool>>,
    #[serde(default)]
    pub servers: BTreeMap<String, Option<bool>>,
}

impl ToolsPatch {
    /// The patch in `value`, or `bad_setting` with `field: "tools"`.
    pub fn parse(value: &Value) -> Result<Self, HarnessError> {
        // An empty list would be read as an empty patch.
        let object = value.is_object().then(|| value.clone());
        object
            .and_then(|value| serde_json::from_value::<Self>(value).ok())
            .filter(|patch| {
                let mut names = patch.skills.keys().chain(patch.servers.keys());
                names.all(|name| !name.trim().is_empty())
            })
            .ok_or_else(|| {
                HarnessError::rejected(
                    "bad_setting",
                    "Switches are { skills: { \"<name>\": true | false | null }, servers: { \
                     \"<name>\": true | false | null } }; null takes a name away.",
                    json!({ "field": FIELD, "tools": value }),
                )
            })
    }

    /// The patch for the general switches, where on is what a name without a
    /// switch is.
    pub fn general(mut self) -> Self {
        for on in self.skills.values_mut().chain(self.servers.values_mut()) {
            *on = on.filter(|on| !on);
        }
        self
    }

    /// `stored` with this patch in it, `null` when no switch is left. What
    /// this harness does not know stays.
    pub fn merge_into(&self, stored: &Value) -> Value {
        let mut tools = stored.as_object().cloned().unwrap_or_default();
        for (kind, changes) in [("skills", &self.skills), ("servers", &self.servers)] {
            if changes.is_empty() {
                continue;
            }
            let mut names = match tools.remove(kind) {
                Some(Value::Object(names)) => names,
                _ => Map::new(),
            };
            for (name, on) in changes {
                names.retain(|kept, _| key(kept) != key(name));
                if let Some(on) = on {
                    names.insert(name.trim().to_string(), json!(on));
                }
            }
            if !names.is_empty() {
                tools.insert(kind.into(), Value::Object(names));
            }
        }
        if tools.is_empty() {
            return Value::Null;
        }
        Value::Object(tools)
    }
}

/// What two spellings of one name have in common.
fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Which level switched a name off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchedOffBy {
    /// The conversation's project.
    Project,
    /// The general switch, in the Chat settings.
    Global,
}

/// One skill or server that is off, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OffName {
    /// The name as it was switched.
    pub name: String,
    pub by: SwitchedOffBy,
}

impl OffName {
    /// Where it is off, for a sentence.
    fn level(&self) -> &'static str {
        match self.by {
            SwitchedOffBy::Project => "for this project",
            SwitchedOffBy::Global => "in the settings",
        }
    }
}

/// What is off for a turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolsOff {
    #[serde(default)]
    pub skills: Vec<OffName>,
    #[serde(default)]
    pub servers: Vec<OffName>,
}

impl ToolsOff {
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty() && self.servers.is_empty()
    }

    /// The order: the project's switch, the general one, else on.
    fn of(project: Option<&ToolSwitches>, general: &ToolSwitches) -> Self {
        let off = |general: &BTreeMap<String, bool>, project: Option<&BTreeMap<String, bool>>| {
            let general = general.iter().map(|row| (row, SwitchedOffBy::Global));
            let project = project.into_iter().flatten();
            let project = project.map(|row| (row, SwitchedOffBy::Project));
            let mut names = BTreeMap::new();
            for ((name, on), by) in general.chain(project) {
                let name = name.clone();
                names.insert(key(&name), (*on, OffName { name, by }));
            }
            let off = names.into_values().filter(|(on, _)| !on);
            off.map(|(_, name)| name).collect()
        };
        Self {
            skills: off(&general.skills, project.map(|p| &p.skills)),
            servers: off(&general.servers, project.map(|p| &p.servers)),
        }
    }

    /// This and what `before` has off.
    fn with(mut self, before: Self) -> Self {
        for (off, before) in [
            (&mut self.skills, before.skills),
            (&mut self.servers, before.servers),
        ] {
            for name in before {
                if find(off, &name.name).is_none() {
                    off.push(name);
                }
            }
        }
        self
    }

    /// `tools_off` of a turn another harness runs: the names alone.
    pub fn names(&self) -> Value {
        let names = |off: &[OffName]| off.iter().map(|off| off.name.clone()).collect::<Vec<_>>();
        json!({ "skills": names(&self.skills), "servers": names(&self.servers) })
    }
}

fn find<'a>(off: &'a [OffName], name: &str) -> Option<&'a OffName> {
    let wanted = key(name);
    off.iter().find(|off| key(&off.name) == wanted)
}

const PERSON_ONLY: &str = "Only a person switches skills and servers. Tell them which one and why.";
const TOO_DEEP: &str = "it makes too many calls inside one another";

/// Why an agent's call is refused: only a person changes the switches, also by
/// a call that this one makes.
pub(crate) fn agent_refusal(
    function_id: &str,
    namespace: &str,
    arguments: &Value,
) -> Option<String> {
    crate::limits::find_call(function_id, namespace, arguments, |id, payload, landing| {
        writes_switches(id, payload, landing).then(|| PERSON_ONLY.to_string())
    })
    .unwrap_or_else(|_| Some(format!("`{function_id}` was not run: {TOO_DEEP}.")))
}

/// Whether the call changes a switch, or may: another step's result lands
/// where the switches are.
fn writes_switches(function_id: &str, payload: &Value, landing: Option<&str>) -> bool {
    let at = match function_id {
        projects::CREATE_ID | projects::UPDATE_ID => "/tools",
        chat_settings::SET_ID => "/patch/tools",
        _ => return false,
    };
    let within = |inner: &str, outer: &str| {
        let rest = inner.strip_prefix(outer);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    landing.is_some_and(|landing| within(at, landing) || within(landing, at))
        || payload.pointer(at).is_some_and(|tools| !tools.is_null())
}

// ── what is off for a conversation ──

async fn levels(deps: &Deps) -> (ToolSwitches, Result<Vec<Project>, HarnessError>) {
    let cfg = deps.cfg().await;
    let projects = deps.projects.list(&cfg.projects_file_path).await;
    (
        cfg.tools.clone(),
        projects.map(|document| document.projects),
    )
}

fn off_in(id: Option<&str>, projects: &[Project], general: &ToolSwitches) -> ToolsOff {
    let project = projects.iter().find(|project| Some(&*project.id) == id);
    ToolsOff::of(
        project.map(|p| ToolSwitches::read(&p.tools)).as_ref(),
        general,
    )
}

/// What is off for a turn of `session_id` that is starting: its root
/// conversation's project decides, then the general switches. When that
/// project cannot be told, what was off `before` stays off (a first turn
/// takes its parent's), beside what is off in general, and the turn runs.
pub async fn resolve(
    deps: &Deps,
    session_id: &str,
    parent: Option<&str>,
    before: Option<&ToolsOff>,
) -> ToolsOff {
    let (general, projects) = levels(deps).await;
    let told = async {
        let projects = projects.map_err(|error| error.to_string())?;
        // No project has a switch: whose conversation it is changes nothing.
        let id = if projects.iter().all(|project| project.tools.is_null()) {
            None
        } else {
            conversation_project(&deps.session().await, session_id, parent).await?
        };
        Ok::<_, String>(off_in(id.as_deref(), &projects, &general))
    };
    match told.await {
        Ok(off) => off,
        Err(error) => {
            tracing::warn!(session_id, %error, "tools: the conversation's project could not be told; what was off stays off");
            let before = match before.filter(|before| !before.is_empty()) {
                Some(before) => before.clone(),
                None => last_off(deps, parent.unwrap_or(session_id)).await,
            };
            ToolsOff::of(None, &general).with(before)
        }
    }
}

/// What was off for the last turn of `session_id`.
async fn last_off(deps: &Deps, session_id: &str) -> ToolsOff {
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    let off = turn.ok().flatten().and_then(|turn| turn.tools_off);
    off.map(|off| *off).unwrap_or_default()
}

/// [`resolve`] for a conversation before its first turn, whose session may
/// not be stored yet: from the `metadata` it has or gets, else from its
/// folder `root`, as the send that starts it will stamp it.
pub async fn resolve_new(
    deps: &Deps,
    metadata: Option<&Map<String, Value>>,
    root: Option<&str>,
) -> ToolsOff {
    if let Some(up) = metadata.and_then(link_up) {
        return resolve(deps, &up, None, None).await;
    }
    let (general, projects) = levels(deps).await;
    let projects = projects.unwrap_or_else(|error| {
        tracing::warn!(%error, "tools: the projects could not be read; a new conversation starts with the general switches alone");
        Vec::new()
    });
    let stamped = projects::stamp_decision(metadata, root, &projects);
    let id = stamped
        .map(|project| project.id.as_str())
        .or_else(|| metadata.and_then(project_id_of));
    off_in(id, &projects, &general)
}

/// What the turn of `record`, which is at its first step, has off.
pub async fn for_turn(deps: &Deps, record: &TurnRecord) -> Option<Box<ToolsOff>> {
    let parent = record.parent.as_ref().map(|link| link.session_id.as_str());
    let before = record.tools_off.as_deref();
    let off = resolve(deps, &record.session_id, parent, before).await;
    (!off.is_empty()).then(|| Box::new(off))
}

// ── the turn's policy ──

/// The dispatch policy of `record`'s turn, with what is off for it.
pub async fn policy(deps: &Deps, record: &TurnRecord) -> CompiledPolicy {
    let functions = record.options.functions.as_ref();
    policy_with(deps, functions, record.tools_off.as_deref()).await
}

/// `functions` as a dispatch policy, with `off` in it.
pub async fn policy_with(
    deps: &Deps,
    functions: Option<&FunctionPolicy>,
    off: Option<&ToolsOff>,
) -> CompiledPolicy {
    let policy = CompiledPolicy::from(functions);
    match off.filter(|off| !off.is_empty()) {
        None => policy,
        Some(off) => policy.with_switched_off(SwitchedOff {
            off: off.clone(),
            catalog: deps.skills().await,
        }),
    }
}

/// Why `function_id`, called with `payload` for `session_id` outside a turn (an
/// observer's target or condition), is refused: it changes a switch, or an MCP
/// server it reaches is off.
pub async fn unattended_refusal(
    deps: &Deps,
    session_id: &str,
    function_id: &str,
    payload: &Value,
) -> Option<String> {
    let namespace = crate::clients::engine::resolve_namespace(function_id, None);
    if let Some(refusal) = agent_refusal(function_id, &namespace, payload) {
        return Some(refusal);
    }
    let reaches_a_server = |id: &str, _: &Value, _: Option<&str>| server_of(id).map(drop);
    if crate::limits::find_call(function_id, &namespace, payload, reaches_a_server) == Ok(None) {
        return None;
    }
    let off = resolve(deps, session_id, None, None).await;
    let refusal = |id: &str| server_refusal(&off, id);
    call_refusal(function_id, &namespace, payload, refusal)
}

/// Why a call to `function_id` is refused, when `refusal` says so of a function
/// it runs.
fn call_refusal(
    function_id: &str,
    namespace: &str,
    payload: &Value,
    refusal: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    crate::limits::find_call(function_id, namespace, payload, |id, _, _| {
        let refusal = refusal(id)?;
        Some(match id == function_id {
            true => refusal,
            false => format!("it calls `{id}`, and {refusal}"),
        })
    })
    .unwrap_or_else(|_| Some(TOO_DEEP.to_string()))
}

/// The MCP server `function_id` belongs to.
fn server_of(function_id: &str) -> Option<&str> {
    function_id.strip_prefix("mcp::")?.split("::").next()
}

fn server_refusal(off: &ToolsOff, function_id: &str) -> Option<String> {
    let server = find(&off.servers, server_of(function_id)?)?;
    Some(format!(
        "the MCP server `{}` is switched off {}. Only the person can switch it on",
        server.name,
        server.level()
    ))
}

/// What is off, as [`CompiledPolicy`] carries it, with the skill catalog
/// that says which name an id has.
pub struct SwitchedOff {
    off: ToolsOff,
    catalog: Arc<SkillsSnapshot>,
}

impl SwitchedOff {
    /// Why `function_id` is refused, when its MCP server is off.
    pub fn server_refusal(&self, function_id: &str) -> Option<String> {
        server_refusal(&self.off, function_id)
    }

    /// Why a call is refused, when it or a call that its payload names is to an
    /// MCP server that is off, or when it loads a skill inside another call,
    /// whose answer nobody looks through for one that is off.
    pub fn call_refusal(
        &self,
        namespace: &str,
        function_id: &str,
        payload: &Value,
    ) -> Option<String> {
        if self.off.is_empty() {
            return None;
        }
        call_refusal(function_id, namespace, payload, |id| {
            if id == SKILLS_GET_ID && id != function_id && !self.off.skills.is_empty() {
                let why = "some skills are switched off: load each skill with a call of its own";
                return Some(why.to_string());
            }
            self.server_refusal(id)
        })
    }

    /// The skill with this id, when it is off.
    fn skill(&self, id: &str) -> Option<&OffName> {
        find(&self.off.skills, self.catalog.name_of(id))
    }

    /// Whether the skill called `name` is off.
    pub fn name_is_off(&self, name: &str) -> bool {
        find(&self.off.skills, name).is_some()
    }

    pub fn skill_is_off(&self, id: &str) -> bool {
        self.skill(id).is_some()
    }

    /// Why the skill `id`, called `name`, is not given, when it is off.
    fn skill_refusal(&self, id: &str, name: &str) -> Option<String> {
        let skill = find(&self.off.skills, name)?;
        Some(format!(
            "The skill `{id}` is switched off {}. Go on without it, or say so if the task needs \
             it. Only the person can switch it on.",
            skill.level()
        ))
    }

    /// Have the directory leave out of its index what is off. One that doesn't know
    /// `without` answers all of it, and [`Self::strip`] takes it out.
    pub fn ask_without(&self, function_id: &str, arguments: &mut Value) {
        if function_id != SKILLS_INDEX_ID || self.off.skills.is_empty() {
            return;
        }
        let asked = arguments.get(WITHOUT).and_then(Value::as_array);
        let mut without = asked.cloned().unwrap_or_default();
        without.extend(self.off.skills.iter().map(|skill| json!(skill.name)));
        if !arguments.is_object() {
            *arguments = json!({});
        }
        arguments[WITHOUT] = Value::Array(without);
    }

    /// Take what is off out of a directory function's `answer`. The refusal
    /// when the answer itself is a skill that is off: the directory also
    /// finds one by another spelling of its id, so its answer decides, and by
    /// its name where it says one: the catalog may not have been read yet.
    pub fn strip(&self, function_id: &str, answer: &mut Value) -> Option<String> {
        match function_id {
            SKILLS_GET_ID => {
                let text = |key: &str| answer.get(key).and_then(Value::as_str);
                let id = text("id")?;
                let name = text("name").unwrap_or_else(|| self.catalog.name_of(id));
                return self.skill_refusal(id, name);
            }
            "directory::skills::list" => self.strip_rows(answer),
            SKILLS_INDEX_ID => {
                // One that says it left all of them out has done it.
                let without = answer.as_object_mut()?.remove(WITHOUT);
                let without = without.as_ref().and_then(Value::as_array);
                let is_left_out = |off: &OffName| {
                    let mut names = without.into_iter().flatten().filter_map(Value::as_str);
                    names.any(|name| key(name) == key(&off.name))
                };
                if !self.off.skills.iter().all(is_left_out) {
                    self.strip_index(answer);
                }
            }
            "directory::search_functions" => {
                self.strip_rows(answer);
                self.strip_workers(answer);
            }
            _ => {}
        }
        None
    }

    fn strip_rows(&self, answer: &mut Value) {
        let Some(rows) = answer.get_mut("skills").and_then(Value::as_array_mut) else {
            return;
        };
        rows.retain(|row| {
            let text = |key: &str| row.get(key).and_then(Value::as_str);
            let name = text("name").or_else(|| text("id").map(|id| self.catalog.name_of(id)));
            name.is_none_or(|name| find(&self.off.skills, name).is_none())
        });
    }

    fn strip_workers(&self, answer: &mut Value) {
        let Some(workers) = answer.get_mut("workers").and_then(Value::as_array_mut) else {
            return;
        };
        workers.retain_mut(|worker| {
            let Some(rows) = worker.get_mut("functions").and_then(Value::as_array_mut) else {
                return true;
            };
            rows.retain(|row| {
                let id = row.get("function_id").and_then(Value::as_str);
                id.is_none_or(|id| self.server_refusal(id).is_none())
            });
            !rows.is_empty()
        });
    }

    /// The index of a directory that doesn't know `without`: one text with a block
    /// per worker, each naming the id that loads its skill.
    fn strip_index(&self, answer: &mut Value) {
        let Some(body) = answer.get("body").and_then(Value::as_str) else {
            return;
        };
        let mut blocks = body.split("\n## ");
        let mut kept = blocks.next().unwrap_or_default().to_string();
        let (mut before, mut left) = (0, 0);
        for block in blocks {
            before += 1;
            let id = block.split_once("{ \"id\": \"");
            let id = id.and_then(|(_, rest)| Some(rest.split_once('"')?.0));
            if id.is_none_or(|id| !self.skill_is_off(id)) {
                left += 1;
                kept.push_str("\n## ");
                kept.push_str(block);
            }
        }
        if left == before {
            return;
        }
        answer["body"] = json!(kept.replacen(
            &format!("\n{before} worker(s)."),
            &format!("\n{left} worker(s)."),
            1
        ));
        answer["workers_count"] = json!(left);
    }
}

// ── a skill that was loaded before it was switched off ──

pub(crate) const SKILLS_OFF_NOTICE_KIND: &str = "skills-switched-off";

/// What the agent is told about skills this conversation has loaded: which are
/// off now, or that none is any more. Their text stays in the conversation, so
/// the list without them is not enough. Told once while it stays true and in the
/// window, and again when the text of one came after it (the person picked it
/// for one message). A name it holds stays in it while it is off, also when a
/// compaction took the skill's text away; `cut` is the last notice when a
/// compaction may have taken that too. Nothing is said of those the person
/// picked for the message being answered.
pub(crate) fn loaded_skills_notice(
    policy: &CompiledPolicy,
    system_prompt: Option<&str>,
    entries: &[LoadedEntry],
    window: &Window,
    cut: Option<&str>,
) -> Option<String> {
    let (told_at, told) =
        crate::window::latest_notice(entries, window, SKILLS_OFF_NOTICE_KIND).unzip();
    let told_of: BTreeSet<&str> = told.into_iter().flat_map(names_told).collect();
    let cut = cut.filter(|_| told.is_none());
    let Loaded { ids, picked } = loaded_ids(system_prompt, entries, window);
    let mut off = BTreeMap::new();
    let mut is_news = false;
    let mut in_use = false;
    if let Some(switched) = policy.switched_off() {
        let picked: BTreeSet<&str> = picked
            .iter()
            .filter_map(|id| Some(&*switched.skill(id)?.name))
            .collect();
        in_use = !picked.is_empty();
        let mut add = |skill: &OffName, is_new: bool| {
            if !picked.contains(&*skill.name) {
                is_news |= is_new;
                off.insert(skill.name.clone(), skill.level());
            }
        };
        for (id, at) in &ids {
            if let Some(skill) = switched.skill(id) {
                let came_after = told_at.is_some_and(|told| *at > told);
                add(skill, came_after || !told_of.contains(&*skill.name));
            }
        }
        for name in &told_of {
            if let Some(skill) = find(&switched.off.skills, name) {
                add(skill, false);
            }
        }
        for name in cut.into_iter().flat_map(names_told) {
            if let Some(skill) = find(&switched.off.skills, name) {
                add(skill, true);
            }
        }
    }
    // Who picked one is not told that others are still off, or that none is.
    if in_use && !is_news {
        return None;
    }
    let text = if off.is_empty() {
        told?;
        "None of the skills loaded in this conversation is switched off any more: you may follow \
         them again."
            .to_string()
    } else {
        let off: Vec<_> = off
            .iter()
            .map(|(name, level)| format!("`{name}` ({level})"))
            .collect();
        format!(
            "Of the skills loaded in this conversation, these are switched off now: {}. Do not \
             follow them any more.",
            off.join(", ")
        )
    };
    (is_news || told != Some(&*text)).then_some(text)
}

/// The names in a notice of [`loaded_skills_notice`].
fn names_told(notice: &str) -> impl Iterator<Item = &str> {
    notice.split('`').skip(1).step_by(2)
}

/// The skills whose text is in the conversation.
struct Loaded {
    /// By id, with where in the window it stands last: loaded by the agent, sent
    /// along by the person, or preloaded by the profile.
    ids: BTreeMap<String, usize>,
    /// What came with the person's last words, also in a turn a notification
    /// starts after them: they picked it by hand for that.
    picked: BTreeSet<String>,
}

fn loaded_ids(system_prompt: Option<&str>, entries: &[LoadedEntry], window: &Window) -> Loaded {
    let by_machine: BTreeSet<&str> = entries
        .iter()
        .filter(|entry| {
            let origin = entry.origin.as_ref();
            origin.is_some_and(|o| o["notification"] == true || o["skill_update"] == true)
        })
        .map(|entry| entry.entry_id.as_str())
        .collect();
    let messages = &window.candidate;
    let is_user = |(_, message): &(String, AgentMessage)| matches!(message, AgentMessage::User(_));
    let last_words = messages
        .iter()
        .rposition(|row| is_user(row) && !by_machine.contains(row.0.as_str()))
        .map_or(0..0, |last| {
            let before = messages[..last].iter().rposition(|row| !is_user(row));
            before.map_or(0, |before| before + 1)..last + 1
        });
    let mut picked = BTreeSet::new();
    let mut ids = BTreeMap::new();
    ids.extend(blocks_in(system_prompt.unwrap_or_default()).map(|id| (id, 0)));
    for (at, (entry_id, message)) in messages.iter().enumerate() {
        match message {
            AgentMessage::User(user) => {
                let text = ContentBlock::join_text(&user.content);
                match last_words.contains(&at) && !by_machine.contains(entry_id.as_str()) {
                    true => picked.extend(blocks_in(&text)),
                    false => ids.extend(blocks_in(&text).map(|id| (id, at))),
                }
            }
            AgentMessage::FunctionResult(result)
                if result.function_id == SKILLS_GET_ID && !result.is_error =>
            {
                let id = result.details.get("id").and_then(Value::as_str);
                ids.extend(id.map(|id| (id.to_string(), at)));
            }
            _ => {}
        }
    }
    Loaded { ids, picked }
}

/// The ids of the `<skill id="…">` blocks in `text`.
fn blocks_in(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split("<skill id=\"")
        .skip(1)
        .filter_map(|rest| Some(rest.split_once('"')?.0.to_string()))
}

#[cfg(test)]
#[path = "tool_switches_tests.rs"]
mod tests;
