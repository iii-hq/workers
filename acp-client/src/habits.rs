//! Where a known agent does something else than ACP, or than what it says.
//! An agent with no row here gets nothing of this, but for a switch like
//! Kiro's Autopilot, which is told by itself ([`Modes::of`]).

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::antigravity::{Checklist, Watch};
use crate::builtin::names_package;
use crate::cache::{AgentCache, AgentCaps, KIRO_COMPACT, OptionKind};
use crate::config::AgentEntry;
use crate::opencode;
use crate::options::{AgentOption, ChatMode, Kind, OptionValue};
use crate::rpc::{Inbound, RpcError};

#[derive(Debug, PartialEq)]
pub(crate) struct Habits {
    /// The options written once per opened session, also where the agent
    /// already reports the value.
    writes: &'static [OptionKind],
    /// A new session lists its models only a moment later, and the answer to
    /// a set can leave them out. A model that was set is in force once the
    /// agent lists it as the current one.
    pub(crate) models_come_late: bool,
    /// A prompt in a model it can't use fails with the code others use for a
    /// missing sign-in, and a sentence meant for the person.
    names_missing_model: bool,
    /// It drops a `session/cancel` that comes before it began the prompt, and
    /// runs the turn to its end.
    pub(crate) drops_early_cancel: bool,
    pub(crate) after_stop: AfterStop,
    /// It sends its plan as calls of `update_steps`.
    update_steps: bool,
    /// It has no mode that asks. In a chat that asks, its process starts with
    /// something that does.
    asks_at_start: Option<AsksBy>,
    /// It keeps the steps of a conversation in a database of its own, which
    /// says more about a prompt's end than its answer does ([`Watch`]).
    keeps_steps: bool,
    /// Its modes from the strictest on, where a client can't give it one for a
    /// chat alone. Then a chat's mode only says which it may be in.
    keeps_mode: &'static [&'static str],
    /// The variable that gives one process its mode, and the modes it takes.
    /// The agent saves nothing of it.
    start_mode: Option<(&'static str, &'static [&'static str])>,
    /// Its sub-agents work in the chat's own session, and each update of
    /// theirs names its sub-agent in `_meta.kiro` (see [`crate::launch`]).
    pub(crate) tags_subagents: bool,
    /// It answers `/compact` as chat, and compacts its session through a
    /// method of its own, which not every version of it has.
    own_compact: bool,
    pub(crate) modes: Modes,
    /// How this program can take a message on ACP version 1.
    pub(crate) steer: Option<Steer>,
}

/// What to do once the cancelled prompt has answered.
#[derive(Debug, PartialEq)]
pub(crate) enum AfterStop {
    Keep,
    /// Antigravity's next answer can belong to the message before.
    Restart,
    /// fx stops waiting for reports on cancel. Close stops the sub-agents.
    CloseAndRestart,
}

/// The mode a process of an agent was started in, and with which variable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Begun {
    pub(crate) variable: &'static str,
    pub(crate) mode: &'static str,
    /// The chat's permission mode gave it, and nobody picked it.
    pub(crate) by_chat: bool,
}

/// What makes an agent without such a mode ask, from its start on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AsksBy {
    /// Its own rules, turned to `ask` ([`crate::opencode`]).
    Rules,
    /// An extension of ours, as it has no rules ([`crate::pi`]).
    Extension,
    /// Nothing yet: it doesn't start in such a chat.
    Nothing,
}

/// Which of an agent's modes a chat's permission mode gives it.
#[derive(Debug, PartialEq)]
pub(crate) struct Modes {
    /// The option that holds them; none for the agent's mode.
    option: Option<&'static str>,
    /// The modes known to differ in what they ask, the strictest first. A
    /// switch is `off` or `on`.
    steps: &'static [&'static str],
    /// The step a chat on Auto gives.
    auto: usize,
    /// The agent's `mode` says nothing about what it asks: it is a list of
    /// agents, and switching to one sets that agent's own model.
    pub(crate) mode_is_other: bool,
}

/// `workspace-write` asks the person before it leaves the workspace, `agent`
/// asks a second model.
const CODEX: Modes = Modes {
    option: None,
    steps: &["workspace-write", "agent", "agent-full-access"],
    auto: 1,
    mode_is_other: false,
};

/// Kiro's switch, on in every new session: with it on, Kiro changes files
/// without asking.
/// Any agent that has one follows the chat with it, since Kiro behind a
/// wrapper can't be told by its program. Only of Kiro is it known that its
/// `mode` is something else.
const AUTOPILOT: Modes = Modes {
    option: Some("autopilot"),
    steps: &["off", "on"],
    auto: 0,
    mode_is_other: false,
};

/// An agent with Codex's modes follows the chat under any program's name.
const NONE: Habits = Habits {
    writes: &[],
    steer: None,
    models_come_late: false,
    names_missing_model: false,
    drops_early_cancel: false,
    after_stop: AfterStop::Keep,
    update_steps: false,
    asks_at_start: None,
    keeps_steps: false,
    keeps_mode: &[],
    start_mode: None,
    tags_subagents: false,
    own_compact: false,
    modes: CODEX,
};

/// It reports a model before one is set, and the first prompt then fails.
const ANTIGRAVITY: Habits = Habits {
    steer: Some(Steer::Prompt),
    writes: &[OptionKind::Model],
    after_stop: AfterStop::Restart,
    keeps_steps: true,
    update_steps: true,
    ..NONE
};

/// fx before 0.0.14, told by its `code`, needs its mode written in each
/// session. Later ones have `auto`, and save each mode a client writes as the
/// person's own for every new session, their terminal's included: those get
/// theirs with the start of the process, and none in a session.
const FX: Habits = Habits {
    steer: Some(Steer::Fx),
    after_stop: AfterStop::CloseAndRestart,
    writes: &[OptionKind::Mode],
    // In `auto` it reviews its own calls, in `full-access` nobody does.
    keeps_mode: &["ask", "auto"],
    start_mode: Some(("FX_PERMISSION_MODE", &["ask", "auto", "full-access"])),
    // `code` has fx review its own calls.
    modes: Modes {
        steps: &["ask", "code"],
        ..CODEX
    },
    ..NONE
};

/// Kiro's `mode` is its list of agents.
const KIRO: Habits = Habits {
    steer: Some(Steer::Kiro),
    models_come_late: true,
    names_missing_model: true,
    drops_early_cancel: true,
    tags_subagents: true,
    own_compact: true,
    modes: Modes {
        mode_is_other: true,
        ..AUTOPILOT
    },
    ..NONE
};

/// Its `mode` is one of its agents, such as Build and Plan.
const OPENCODE: Habits = Habits {
    asks_at_start: Some(AsksBy::Rules),
    ..NONE
};

const PI: Habits = Habits {
    asks_at_start: Some(AsksBy::Extension),
    ..NONE
};

/// An agent of iii's own ([`crate::registry::own`]).
const OWN: Habits = Habits {
    asks_at_start: Some(AsksBy::Nothing),
    ..NONE
};
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Steer {
    Kiro,
    Fx,
    Prompt,
}

impl Habits {
    /// Go by the probe for the menu and by this session for the message.
    /// Kiro's engine 3 offers Autopilot even in CLI versions that also ship 2.
    pub(crate) fn steering(&self, values: &AgentCache) -> Option<Steer> {
        self.steer.filter(|how| match how {
            Steer::Kiro => {
                !values.lent.contains("autopilot") && values.chat_options().iter().any(is_autopilot)
            }
            Steer::Fx => values.caps.fx_steering,
            Steer::Prompt => values
                .agent_info
                .as_ref()
                .and_then(|info| info.version.as_deref())
                .is_some_and(steers_with_prompt),
        })
    }

    /// Told by the program, so an entry of the person's that runs the same
    /// one counts too, under any key.
    pub(crate) fn of(entry: &AgentEntry) -> &'static Habits {
        let installed = entry.installed.as_ref();
        if installed.is_some_and(|installed| installed.adapter.is_some()) {
            return &OWN;
        }
        // Started through its script, whose file has any name. A fork, or a
        // package with a name like it, is another program.
        match installed.and_then(|installed| installed.package.as_deref()) {
            Some("pi-acp") => return &PI,
            Some("@opencode/cli") => return &OPENCODE,
            _ => {}
        }
        let program = Path::new(&entry.command).file_name();
        let program = program.and_then(|name| name.to_str()).unwrap_or_default();
        // `npx`, or Node itself, runs the adapter named in its arguments.
        if entry.args.iter().any(|arg| names_package(arg, "pi-acp")) {
            return &PI;
        }
        // On Windows a program from npm is a `.cmd`.
        let bare = [".exe", ".cmd"]
            .iter()
            .find_map(|end| program.strip_suffix(end));
        match bare.unwrap_or(program) {
            "agy" => &ANTIGRAVITY,
            "fx" => &FX,
            "kiro-cli" => &KIRO,
            "opencode" => &OPENCODE,
            "pi-acp" => &PI,
            _ => &NONE,
        }
    }

    pub(crate) fn checklist(&self) -> Checklist {
        Checklist::new(self.update_steps)
    }

    pub(crate) fn writes(&self, kind: OptionKind) -> bool {
        self.writes.contains(&kind)
    }

    /// What the agent of `entry` starts with in a chat that asks. Settings the
    /// entry gives it the same way are the person's word.
    pub(crate) fn asks_by(entry: &AgentEntry) -> Option<AsksBy> {
        let by = Habits::of(entry).asks_at_start;
        by.filter(|by| *by != AsksBy::Rules || !entry.env.contains_key(opencode::SETTINGS))
    }

    /// Whether the chat's mode decides what the agent starts with.
    pub(crate) fn start_follows(entry: &AgentEntry) -> bool {
        Habits::asks_by(entry).is_some_and(|by| by != AsksBy::Nothing)
    }

    /// Adds to what opens a session of the agent for a chat. One that asks
    /// nobody only gets here where nobody has to be asked, and its adapter
    /// opens none without this word.
    pub(crate) fn opens(entry: &AgentEntry, params: &mut Value) {
        if Habits::asks_by(entry) == Some(AsksBy::Nothing) {
            params["_meta"] = json!({"iii": {"mode": "full"}});
        }
    }

    /// The same for a session that is only to be asked what it offers: it
    /// starts nothing of the person's and takes no message.
    pub(crate) fn looks(entry: &AgentEntry, params: &mut Value) {
        if Habits::asks_by(entry) == Some(AsksBy::Nothing) {
            params["_meta"] = json!({"iii": {"probe": true}});
        }
    }

    /// A look at the prompt about to go to `session` of the agent `entry`
    /// runs, for one that keeps its steps. `grace` is how long the prompt may
    /// stay open after its answer, `since` as in [`Watch::begin`].
    pub(crate) async fn watch(
        entry: &AgentEntry,
        session: &str,
        grace: Duration,
        since: &mut Option<i64>,
    ) -> Option<Watch> {
        match Habits::of(entry).keeps_steps {
            true => Some(Watch::begin(entry, session, grace, since).await),
            false => None,
        }
    }

    /// The variable that gives the agent its mode at the start, for an entry
    /// that doesn't set it itself, which is the person's word.
    pub(crate) fn mode_variable(&self, entry: &AgentEntry) -> Option<&'static str> {
        let (variable, _) = self.start_mode?;
        (!entry.env.contains_key(variable)).then_some(variable)
    }

    /// That variable, whatever the entry says: for a mode somebody picked.
    pub(crate) fn start_variable(&self) -> Option<&'static str> {
        self.start_mode.map(|(variable, _)| variable)
    }

    /// `mode` as the variable takes it.
    pub(crate) fn mode_at_start(&self, mode: &str) -> Option<&'static str> {
        let (_, modes) = self.start_mode?;
        modes.iter().find(|known| **known == mode).copied()
    }

    /// The mode a chat on `chat` starts the agent in, whose new sessions start
    /// in `saved` by themselves. On Auto it is the agent's own, unless that is
    /// known to ask less.
    pub(crate) fn chat_starts_in(
        &self,
        chat: Option<ChatMode>,
        saved: Option<&str>,
    ) -> Option<&'static str> {
        self.start_mode?;
        match chat? {
            ChatMode::Manual => self.keeps_mode.first().copied(),
            ChatMode::Auto => {
                let less = saved.is_some() && !self.asks_enough(ChatMode::Auto, saved);
                self.keeps_mode.last().copied().filter(|_| less)
            }
            ChatMode::Full => None,
        }
    }

    pub(crate) fn keeps_its_mode(&self) -> bool {
        !self.keeps_mode.is_empty()
    }

    /// Whether an agent that keeps its own mode asks at least as much in `mode`
    /// as a chat on `chat` shows. One it doesn't name counts as asking less.
    pub(crate) fn asks_enough(&self, chat: ChatMode, mode: Option<&str>) -> bool {
        let most = match chat {
            ChatMode::Manual => 1,
            ChatMode::Auto => 2,
            ChatMode::Full => return true,
        };
        let mut known = self.keeps_mode.iter().take(most);
        mode.is_some_and(|mode| known.any(|known| *known == mode))
    }

    /// The agent's own method that compacts a session, where it has one.
    pub(crate) fn compact(&self, caps: &AgentCaps) -> Option<&'static str> {
        (self.own_compact && caps.kiro_compact).then_some(KIRO_COMPACT)
    }

    /// The same, where `prompt` is `/compact` and nothing else: the method
    /// takes neither files nor what to keep, so with either the message goes
    /// to the agent as any other.
    pub(crate) fn compact_call(&self, caps: &AgentCaps, prompt: &[Value]) -> Option<&'static str> {
        let [only] = prompt else { return None };
        let text = only["text"].as_str().map(str::trim_end);
        self.compact(caps).filter(|_| text == Some("/compact"))
    }

    /// The agent's own sentence about a model it can't use.
    pub(crate) fn missing_model(&self, error: &RpcError) -> Option<String> {
        let RpcError::Remote { message, .. } = error else {
            return None;
        };
        let says_so = message.starts_with("The model ") && message.contains("not available");
        (self.names_missing_model && says_so).then(|| message.clone())
    }
}

/// Antigravity 1.4 queues the prompt instead. A missing or unreadable
/// version tells us nothing.
fn steers_with_prompt(version: &str) -> bool {
    let mut parts = version.split('.');
    let mut number = || parts.next()?.parse::<u32>().ok();
    match (number(), number(), number(), parts.next()) {
        (Some(major), Some(minor), Some(_), None) => (major, minor) >= (1, 5),
        _ => false,
    }
}

impl Modes {
    /// Those of the agent `entry` runs, which lists its options in `values`.
    pub(crate) fn of<'a>(
        entry: &AgentEntry,
        values: impl IntoIterator<Item = &'a AgentCache>,
    ) -> &'static Modes {
        let known = &Habits::of(entry).modes;
        if known != &CODEX {
            return known;
        }
        let listed = values.into_iter().flat_map(AgentCache::chat_options);
        let listed: Vec<AgentOption> = listed.collect();
        let has_codexs = listed.iter().any(|o| o.permission && CODEX.fit(o));
        match !has_codexs && listed.iter().any(is_autopilot) {
            true => &AUTOPILOT,
            false => known,
        }
    }

    /// The mode a chat on `chat` gives an agent whose session started in
    /// `start`. It only ever makes an agent ask more, so it takes the place
    /// of a start mode known to ask less and of no other, such as Codex's
    /// `read-only` or a permission profile of the person's.
    pub(crate) fn given(
        &self,
        chat: ChatMode,
        option: &AgentOption,
        start: Option<&OptionValue>,
    ) -> Option<OptionValue> {
        let step = match chat {
            ChatMode::Manual => 0,
            ChatMode::Auto => self.auto,
            // iii allows every request there, so the agent keeps its own.
            ChatMode::Full => return None,
        };
        let replaces = start.is_none_or(|start| self.steps[step..].contains(&word(start)));
        self.step(option, step)
            .filter(|_| replaces && self.fit(option))
    }

    /// True for an option that has these modes: at least the first two steps.
    pub(crate) fn fit(&self, option: &AgentOption) -> bool {
        self.step(option, 0).is_some() && self.step(option, 1).is_some()
    }

    fn step(&self, option: &AgentOption, step: usize) -> Option<OptionValue> {
        offered(option, self.steps[step])
    }

    /// The id of the option that holds them.
    pub(crate) fn id(&self, values: &AgentCache) -> Option<String> {
        match self.option {
            Some(id) => values.listed(id).map(|_| id.to_string()),
            None => values.mode_id(),
        }
    }

    /// The mode a session is in, as its row keeps the one it started in.
    pub(crate) fn current(&self, values: &AgentCache) -> Option<String> {
        match self.option {
            Some(id) => Some(word(&values.listed(id)?.1?).to_string()),
            None => values.mode()?.current,
        }
    }

    /// The value `kept` stands for in `option`. A row from before this kept
    /// the agent's `mode`, which an option of another id doesn't know.
    pub(crate) fn value(&self, option: Option<&AgentOption>, kept: &str) -> Option<OptionValue> {
        match self.option {
            Some(_) => offered(option?, kept),
            None => Some(OptionValue::Text(kept.into())),
        }
    }

    /// The id of the option that says what the agent asks, for an agent that
    /// keeps it in one of its own.
    pub(crate) fn own_id(&self) -> Option<&'static str> {
        self.option
    }

    /// True when only the chat's options set `option`, never a message: what
    /// the agent asks, and any mode. Kiro's `mode` says nothing about that by
    /// itself, but it names an agent, which can bring tools that run unasked.
    pub(crate) fn only_in_chat(&self, option: &AgentOption) -> bool {
        option.permission || self.asks_by(option)
    }

    /// `options` with `permission` as it is for this agent.
    pub(crate) fn told(&self, mut options: Vec<AgentOption>) -> Vec<AgentOption> {
        for option in &mut options {
            option.permission = self.asks_by(option);
        }
        options
    }

    /// True when picking `option` in a chat is picking what the agent asks.
    /// Where the agent's `mode` is something else, that one isn't. Before
    /// [`Modes::told`]: `permission` is as the agent's list has it.
    pub(crate) fn asks_by(&self, option: &AgentOption) -> bool {
        match self.option {
            Some(id) if self.mode_is_other => option.id == id,
            _ => option.permission,
        }
    }
}

/// A switch, or a list of `on` and `off` and nothing else, called like Kiro's.
fn is_autopilot(option: &AgentOption) -> bool {
    let only_two = match &option.kind {
        Kind::Boolean => true,
        Kind::Select(choices) => choices.len() == 2,
    };
    AUTOPILOT.option == Some(option.id.as_str()) && only_two && AUTOPILOT.fit(option)
}

/// Whether `message` shows that the agent works on the prompt of `session`:
/// it says or does something, asks something, or tells so itself (Kiro).
pub(crate) fn begun(message: &Inbound, session: &str) -> bool {
    let update = match message {
        Inbound::Request { params, .. } => return params["sessionId"] == session,
        Inbound::Notification { method, params }
            if method == "session/update" && params["sessionId"] == session =>
        {
            &params["update"]
        }
        _ => return false,
    };
    match update["sessionUpdate"].as_str().unwrap_or_default() {
        "agent_message_chunk"
        | "agent_thought_chunk"
        | "tool_call"
        | "tool_call_update"
        | "plan" => true,
        "session_info_update" => {
            update.pointer("/_meta/kiro/kind").and_then(Value::as_str) == Some("turn_start")
        }
        _ => false,
    }
}

/// How Kiro's own call to compact ended: `{success}`, or an error whose
/// sentence is meant for the person.
pub(crate) fn compacted(answer: Result<Value, RpcError>) -> Result<(), String> {
    match answer {
        Ok(answer) if answer["success"] == true => Ok(()),
        Err(RpcError::Remote { message, .. }) => Err(message),
        Ok(_) | Err(RpcError::Closed) => Err(String::new()),
    }
}

/// A value in a word, a switch's as `on` or `off`.
fn word(value: &OptionValue) -> &str {
    match value {
        OptionValue::Bool(true) => "on",
        OptionValue::Bool(false) => "off",
        OptionValue::Text(text) => text,
    }
}

/// The value of `option` that `name` stands for, when it offers that.
fn offered(option: &AgentOption, name: &str) -> Option<OptionValue> {
    let value = match (&option.kind, name) {
        (Kind::Boolean, "on") => OptionValue::Bool(true),
        (Kind::Boolean, "off") => OptionValue::Bool(false),
        _ => OptionValue::Text(name.into()),
    };
    option.offers(&value).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Choice;

    fn option(id: &str, kind: Kind) -> AgentOption {
        AgentOption {
            id: id.into(),
            name: id.into(),
            description: None,
            kind,
            permission: false,
            current: None,
        }
    }

    fn select(values: &[&str]) -> Kind {
        let choice = |value: &&str| Choice {
            value: value.to_string(),
            name: value.to_string(),
            description: None,
        };
        Kind::Select(values.iter().map(choice).collect())
    }

    fn text(value: &str) -> OptionValue {
        OptionValue::Text(value.into())
    }

    // Prevents: pi or OpenCode from npm, started through a script of any name,
    // that asks nobody in a chat on Manual; and another package taken for one.
    #[test]
    fn an_agent_from_npm_is_known_by_the_package_the_installer_wrote_down() {
        let raw = serde_json::json!({"agents": {"k": {"command": "/a/pi-acp/dist/index.js"}}});
        let settings = crate::config::parse(&crate::config::RawConfig::from_value(&raw));
        let dir = tempfile::tempdir().unwrap();
        let seal = crate::registry::seal::Seal::of(dir.path()).unwrap();
        let of = |package: Option<&str>| {
            let mut entry = settings.agents["k"].clone();
            entry.installed = Some(crate::checked::Installed {
                folder: dir.path().to_path_buf(),
                seal: seal.clone(),
                adapter: None,
                package: package.map(str::to_string),
            });
            Habits::of(&entry)
        };
        assert_eq!(of(Some("pi-acp")), &PI);
        assert_eq!(of(Some("@opencode/cli")), &OPENCODE);
        // The folder it lies in says nothing.
        let others = ["@somebody/pi-acp", "pi-acp-plus", "opencode", "made-up"];
        for other in others.map(Some).into_iter().chain([None]) {
            assert_eq!(of(other), &NONE, "{other:?}");
        }
    }

    fn habits(command: &str) -> &'static Habits {
        let raw = serde_json::json!({"agents": {"k": {"command": command}}});
        let settings = crate::config::parse(&crate::config::RawConfig::from_value(&raw));
        Habits::of(&settings.agents["k"])
    }

    #[test]
    fn an_agent_is_told_by_its_program() {
        assert_eq!(habits("fx"), &FX);
        assert_eq!(habits("/opt/kiro/bin/kiro-cli"), &KIRO);
        assert_eq!(habits("agy.exe"), &ANTIGRAVITY);
        assert_eq!(habits("fx.cmd"), &FX);
        assert_eq!(habits("/opt/bin/opencode"), &OPENCODE);
        for other in ["opencode-next", "fx-agent", "/opt/fx/run"] {
            assert_eq!(habits(other), &NONE);
        }
    }

    #[test]
    fn pi_is_told_by_its_adapter_whatever_runs_it() {
        let runs = |command: &str, args: &[&str]| {
            let entry = serde_json::json!({"command": command, "args": args});
            let raw = serde_json::json!({"agents": {"k": entry}});
            let settings = crate::config::parse(&crate::config::RawConfig::from_value(&raw));
            Habits::of(&settings.agents["k"])
        };
        assert_eq!(runs("/opt/bin/pi-acp", &[]), &PI);
        assert_eq!(runs("npx", &["-y", crate::builtin::PI_ACP]), &PI);
        assert_eq!(runs("npx", &["-y", "other-acp"]), &NONE);
    }

    #[test]
    fn only_a_bare_compact_is_kiros_own_call_and_only_where_it_has_one() {
        let has = AgentCaps {
            kiro_compact: true,
            ..AgentCaps::default()
        };
        let text = |text: &str| serde_json::json!({"type": "text", "text": text});
        for bare in ["/compact", "/compact \n"] {
            assert_eq!(KIRO.compact_call(&has, &[text(bare)]), Some(KIRO_COMPACT));
            assert_eq!(
                KIRO.compact_call(&AgentCaps::default(), &[text(bare)]),
                None
            );
            assert_eq!(NONE.compact_call(&has, &[text(bare)]), None);
        }
        for other in ["/compact keep the notes", "/compacted", "compact"] {
            assert_eq!(KIRO.compact_call(&has, &[text(other)]), None, "{other}");
        }
        let file = serde_json::json!({"type": "resource_link", "uri": "file:///a", "name": "a"});
        assert_eq!(KIRO.compact_call(&has, &[text("/compact"), file]), None);
    }

    #[test]
    fn only_work_on_the_own_prompt_shows_that_it_began() {
        let update = |session: &str, update: Value| Inbound::Notification {
            method: "session/update".into(),
            params: serde_json::json!({"sessionId": session, "update": update}),
        };
        let kind = |kind: &str| serde_json::json!({"sessionUpdate": kind});
        assert!(begun(&update("s", kind("agent_thought_chunk")), "s"));
        assert!(!begun(&update("child", kind("tool_call")), "s"));
        // The person's own message, sent back, and a list of commands.
        for other in ["user_message_chunk", "available_commands_update"] {
            assert!(!begun(&update("s", kind(other)), "s"), "{other}");
        }
        let info = |kind: &str| {
            let meta = serde_json::json!({"kiro": {"kind": kind}});
            serde_json::json!({"sessionUpdate": "session_info_update", "_meta": meta})
        };
        assert!(begun(&update("s", info("turn_start")), "s"));
        assert!(!begun(&update("s", info("title")), "s"));
    }

    #[test]
    fn a_chat_never_gives_a_looser_mode_than_the_session_started_in() {
        let fx = option("mode", select(&["ask", "code", "mine"]));
        let given = |chat, start: &str| FX.modes.given(chat, &fx, Some(&text(start)));
        for start in ["ask", "code"] {
            assert_eq!(given(ChatMode::Manual, start), Some(text("ask")));
        }
        assert_eq!(given(ChatMode::Auto, "ask"), None);
        assert_eq!(given(ChatMode::Auto, "code"), Some(text("code")));
        for start in ["ask", "code"] {
            assert_eq!(given(ChatMode::Full, start), None);
        }
        // One it doesn't know stays.
        assert_eq!(given(ChatMode::Manual, "mine"), None);
        assert_eq!(given(ChatMode::Auto, "mine"), None);
        // A later fx would save what it is given as the person's own mode.
        let later = option("mode", select(&["auto", "ask", "full-access"]));
        assert!(!FX.modes.fit(&later));
        // Codex's third step is looser than its second.
        let codex = select(&["read-only", "workspace-write", "agent", "agent-full-access"]);
        let codex = option("mode", codex);
        let full = text("agent-full-access");
        assert_eq!(
            CODEX.given(ChatMode::Auto, &codex, Some(&full)),
            Some(text("agent"))
        );
        let strict = text("read-only");
        assert_eq!(CODEX.given(ChatMode::Manual, &codex, Some(&strict)), None);
        // Kilo's `ask` answers questions: not a mode like these.
        let kilo = option("mode", select(&["code", "ask", "architect"]));
        assert!(!habits("kilo").modes.fit(&kilo));
    }

    #[test]
    fn an_autopilot_is_told_by_itself() {
        let raw = serde_json::json!({"agents": {
            "other": {"command": "wrapper"}, "kiro": {"command": "kiro-cli"}, "fx": {"command": "fx"}}});
        let agents = crate::config::parse(&crate::config::RawConfig::from_value(&raw)).agents;
        let of = |agent: &str, options: Value| {
            let mut values = AgentCache::new("fp");
            values.absorb_session(&serde_json::json!({"configOptions": options}));
            Modes::of(&agents[agent], [&values])
        };
        let select = |id: &str, values: &[&str]| {
            let values = values.iter();
            let values: Vec<Value> = values
                .map(|value| serde_json::json!({"value": value, "name": value}))
                .collect();
            serde_json::json!({"id": id, "name": id, "type": "select",
                "currentValue": values[0]["value"], "options": values})
        };
        let switch = serde_json::json!({"id": "autopilot", "name": "Autopilot",
            "type": "boolean", "currentValue": true});
        let list = select("autopilot", &["on", "off"]);
        for option in [&switch, &list] {
            assert_eq!(of("other", serde_json::json!([option])), &AUTOPILOT);
            assert_eq!(of("kiro", serde_json::json!([option])), &KIRO.modes);
            assert_eq!(of("fx", serde_json::json!([option])), &FX.modes);
        }
        // Something else of that name, and none.
        let more = select("autopilot", &["on", "off", "careful"]);
        for options in [serde_json::json!([more]), serde_json::json!([])] {
            assert_eq!(of("other", options), &CODEX);
        }
        // Codex's modes say more than a switch does.
        let modes = select("mode", &["workspace-write", "agent"]);
        assert_eq!(of("other", serde_json::json!([modes, switch])), &CODEX);
    }

    #[test]
    fn kiros_switch_is_off_in_a_chat_that_asks_whatever_its_form() {
        let on_off = option("autopilot", select(&["on", "off"]));
        let switch = option("autopilot", Kind::Boolean);
        for (option, on, off) in [
            (on_off, text("on"), text("off")),
            (switch, OptionValue::Bool(true), OptionValue::Bool(false)),
        ] {
            let modes = &KIRO.modes;
            for chat in [ChatMode::Manual, ChatMode::Auto] {
                assert_eq!(modes.given(chat, &option, Some(&on)), Some(off.clone()));
            }
            assert_eq!(modes.given(ChatMode::Full, &option, Some(&on)), None);
            assert_eq!(modes.value(Some(&option), "on"), Some(on));
            // What a row from before this kept: Kiro's agent.
            assert_eq!(modes.value(Some(&option), "kiro_default"), None);
            assert!(modes.asks_by(&option));
            let agents = AgentOption {
                permission: true,
                ..self::option("mode", select(&["kiro_default", "planner"]))
            };
            // Of an agent nobody knows, a mode can be what it asks.
            assert!(!modes.asks_by(&agents) && AUTOPILOT.asks_by(&agents));
        }
    }
}
