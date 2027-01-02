//! OpenCode allows nearly everything until its own settings say otherwise, and
//! has no mode that asks. In a chat that asks, it starts with rules of its own
//! turned to `ask`, through the settings it reads from its environment.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::process::{self, SpawnSpec};

mod acp;
mod bridge;
mod cards;
mod children;
mod events;
mod followups;
mod kilo;
mod models;
mod server;
mod session;
mod stream;

pub(crate) use kilo::SETTINGS as KILO_SETTINGS;
pub(crate) use server::spawn;

pub(crate) fn second(version: Option<&str>) -> bool {
    matches!(generation(version), Some((2, _)))
}

/// Check the program about to start. A cached probe can predate an upgrade.
pub(crate) async fn installed(spec: &SpawnSpec<'_>) -> bool {
    let version = process::read_output(
        Path::new(spec.command),
        &["--version"],
        &process::env_of(spec).0,
        spec.cwd,
        1024,
        Duration::from_secs(10),
        "\0",
    )
    .await;
    let version = version.as_deref().unwrap_or_default().trim();
    let version = version.strip_prefix("opencode ").unwrap_or(version);
    match generation(Some(version)) {
        Some((major, _)) => major == 2,
        // Some launchers leave stdout empty. Check the same version-specific
        // command as a chat that asks, without changing any rules.
        None => list(spec, &process::env_of(spec).0, true).await.is_ok(),
    }
}

/// Read after the person's own settings and the project's, for one process.
pub(crate) const SETTINGS: &str = "OPENCODE_CONFIG_CONTENT";

/// Its first start after an update takes longer.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const LIST_BYTES: usize = 4 * 1024 * 1024;

/// What runs unasked in a chat that asks, where OpenCode allows it: looking,
/// its own notes, a question to the person, and a sub-agent, whose tools ask
/// for themselves.
const LOOKS: &[&str] = &[
    "read",
    "glob",
    "grep",
    "list",
    "lsp",
    "question",
    "skill",
    "task",
    "todoread",
    "todowrite",
    "plan_enter",
    "plan_exit",
];

/// What acts, in a session OpenCode 1 opens beside the chat's: a sub-agent's,
/// or that of a command such as `/review`, which the chat's own agent runs in.
/// Its questions reach nobody and the turn waits for good, so there these are
/// refused.
const ACTS: &[&str] = &[
    "edit",
    "bash",
    "webfetch",
    "websearch",
    "codesearch",
    "doom_loop",
];

/// The first version 1 this was tried with. The list of a much older one leaves
/// out what plugins change.
const OLDEST: u32 = 15;

/// What one variable of a process may hold: Linux takes 128 KiB, Windows
/// 32,767 characters.
pub(crate) const MOST: usize = if cfg!(windows) { 30_000 } else { 120 * 1024 };

/// The same in OpenCode 2. A script of `execute` asks for each file, command
/// and address it uses.
const LOOKS_2: &[&str] = &[
    "read",
    "glob",
    "grep",
    "question",
    "skill",
    "subagent",
    "execute",
    "todowrite",
    "opencode_list_mcp_resources",
];

/// Allowed folder by folder; an allow of any folder is asked about.
const OUTSIDE: &str = "external_directory";

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Effect {
    Allow,
    Ask,
    Deny,
}

/// One rule of an agent of OpenCode's; the last that matches decides.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Rule {
    permission: String,
    pattern: String,
    action: Effect,
}

/// The same as OpenCode 2 prints it.
#[derive(Deserialize)]
struct Rule2 {
    action: String,
    resource: String,
    effect: Effect,
}

/// The settings a process of a chat that asks starts with, once OpenCode has
/// shown that it goes by them. `Err` says why it would not: a process started
/// all the same could act unasked.
pub(crate) async fn settings(spec: &SpawnSpec<'_>, version: Option<&str>) -> Result<Given, String> {
    if process::kilo_command(spec.command) {
        return kilo::settings(spec).await;
    }
    if matches!(generation(version), Some((1, minor)) if minor < OLDEST) {
        return Err(format!(
            "this version is too old for it, 1.{OLDEST} or a later one isn't"
        ));
    }
    let mut env = process::env_of(spec).0;
    // The version is from when it last ran: it may be another by now.
    let told = generation(version).is_some_and(|(major, _)| major >= 2);
    let (second, agents) = match list(spec, &env, told).await {
        Ok(agents) => (told, agents),
        Err(why) => match list(spec, &env, !told).await {
            Ok(agents) => (!told, agents),
            Err(_) => return Err(why),
        },
    };
    let given: Vec<Agent> = agents.iter().map(|agent| agent.asking(&agents)).collect();
    let settings = match second {
        true => settings_2(&given),
        false => settings_1(&given)?,
    };
    if settings.len() > MOST {
        return Err("the rules of all its agents and skills are too many to hand over".into());
    }
    env.push((SETTINGS.to_string(), settings.clone()));
    in_force(&list(spec, &env, second).await?, &given)?;
    Ok(Given {
        variable: SETTINGS,
        settings,
        once_only: !second,
        agents: given,
    })
}

/// What a process of a chat that asks starts with.
pub(crate) struct Given {
    pub(crate) variable: &'static str,
    pub(crate) settings: String,
    /// OpenCode 1 checks what a person always allowed after all rules: one yes
    /// to every edit in Build would let Plan edit too. So its cards offer none.
    pub(crate) once_only: bool,
    /// With the rules each was given.
    agents: Vec<Agent>,
}

impl Given {
    /// Whether OpenCode goes by these rules also with the settings of `spec`,
    /// which have more than them. `Err` says why not.
    pub(crate) async fn holds_in(&self, spec: &SpawnSpec<'_>) -> Result<(), String> {
        let now = list(spec, &process::env_of(spec).0, !self.once_only).await?;
        let gone = |given: &&Agent| now.iter().all(|agent| agent.name != given.name);
        if let Some(agent) = self.agents.iter().find(gone) {
            return Err(format!("it no longer lists its agent {}", agent.name));
        }
        if self.variable == kilo::SETTINGS {
            kilo::verified(&now, &self.agents)
        } else {
            in_force(&now, &self.agents)
        }
    }
}

/// Takes the "always" out of a permission request's options.
pub(crate) fn offer_once(params: &mut Value) {
    if let Some(options) = params["options"].as_array_mut() {
        options.retain(|option| option["kind"] != "allow_always");
    }
}

/// OpenCode's agents with their finished rules, as a process with `env` in
/// the chat's folder has them.
async fn list(
    spec: &SpawnSpec<'_>,
    env: &[(String, String)],
    second: bool,
) -> Result<Vec<Agent>, String> {
    let args: &[&str] = match second {
        true => &["debug", "agents", "--standalone"],
        false => &["agent", "list"],
    };
    // An agent missing at the end would be one whose rules nobody checked.
    let printed = process::read_whole(
        Path::new(spec.command),
        args,
        env,
        spec.cwd,
        LIST_BYTES,
        LIST_TIMEOUT,
    );
    let agents = printed.await.and_then(|text| match second {
        true => agents_2(&text),
        false => agents_1(&text),
    });
    agents.map_err(|error| format!("it did not list the rules of its agents ({error})"))
}

/// Checks that each of the agents OpenCode lists now has the rules it was
/// `given`, and that none after them allows more than looking: settings of
/// another kind can come later than ours.
fn in_force(now: &[Agent], given: &[Agent]) -> Result<(), String> {
    for agent in now {
        let given = given.iter().find(|other| other.name == agent.name);
        let rules = given.map(|given| given.sent()).unwrap_or_default();
        let at = match rules.is_empty() {
            true => Some(0),
            false => agent.rules.windows(rules.len()).rposition(|w| w == rules),
        };
        let after = at.map(|at| &agent.rules[at + rules.len()..]);
        let looks = |rule: &Rule| match rule.action {
            Effect::Deny => true,
            Effect::Ask => !agent.is("subagent"),
            // `task` for an agent we refused as a sub-agent.
            Effect::Allow => tool(rule) != "task" && agent.looks(rule),
        };
        if !after.is_some_and(|after| after.iter().all(looks)) {
            return Err(format!(
                "settings of yours or your organisation's, or a plugin, allow more to its agent {}",
                agent.name
            ));
        }
    }
    Ok(())
}

/// The first two numbers of OpenCode's version.
fn generation(version: Option<&str>) -> Option<(u32, u32)> {
    let mut parts = version?.trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse().ok();
    Some((next()?, next()?))
}

/// One of OpenCode's agents.
#[derive(Debug, Clone, PartialEq)]
struct Agent {
    name: String,
    /// `primary`, `subagent` or `all`, for either; none in OpenCode 2, where
    /// that makes no difference here.
    mode: Option<String>,
    rules: Vec<Rule>,
}

impl Agent {
    /// It with what its rules allow asked about, but for looking. In OpenCode 1
    /// the questions of a sub-agent reach nobody (see [`ACTS`]): what it would
    /// ask is refused, and an agent that has to ask as the chat's own does not
    /// run as a sub-agent of `others`.
    fn asking(&self, others: &[Agent]) -> Agent {
        let nobody_answers = self.is("subagent");
        let ask = match nobody_answers {
            true => Effect::Deny,
            false => Effect::Ask,
        };
        let mut rules = Vec::new();
        for rule in &self.rules {
            let action = match rule.action {
                Effect::Allow if self.looks(rule) => Effect::Allow,
                Effect::Deny => Effect::Deny,
                _ => ask,
            };
            let kept = Rule {
                action,
                ..rule.clone()
            };
            rules.push(kept);
            if rule.action == Effect::Allow && action != Effect::Allow {
                let named = self.looking().iter();
                let named = named.filter(|look| matches(&rule.permission, look));
                rules.extend(named.map(|look| Rule {
                    permission: look.to_string(),
                    ..rule.clone()
                }));
            }
        }
        let asks = |other: &&Agent| other.mode.is_some() && !other.is("subagent");
        rules.extend(others.iter().filter(asks).map(|other| Rule {
            permission: "task".into(),
            pattern: other.name.clone(),
            action: Effect::Deny,
        }));
        Agent {
            rules,
            ..self.clone()
        }
    }

    fn is(&self, mode: &str) -> bool {
        self.mode.as_deref() == Some(mode)
    }

    fn looking(&self) -> &'static [&'static str] {
        match self.mode {
            Some(_) => LOOKS,
            None => LOOKS_2,
        }
    }

    /// Whether an allow of `rule` is one to look.
    fn looks(&self, rule: &Rule) -> bool {
        match rule.permission == OUTSIDE || rule.permission == bare_key(OUTSIDE) {
            true => !is_any(&rule.pattern),
            false => {
                let name = rule.permission.strip_suffix(" *");
                let name = name.unwrap_or(&rule.permission);
                self.looking().contains(&name)
            }
        }
    }

    /// The rules as OpenCode lists them once it was given them.
    fn sent(&self) -> Vec<Rule> {
        match self.mode {
            None => self.rules.clone(),
            Some(_) => {
                let keys = own_keys(&self.rules).unwrap_or_default().into_iter();
                keys.flat_map(|(permission, patterns)| {
                    patterns.into_iter().map(move |(pattern, action)| Rule {
                        permission: permission.clone(),
                        pattern,
                        action,
                    })
                })
                .collect()
            }
        }
    }
}

/// `opencode agent list`: a line `name (mode)`, then the rules as indented JSON.
fn agents_1(text: &str) -> Result<Vec<Agent>, String> {
    let mut agents = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("\n  [") {
        let (head, list) = rest.split_at(start);
        let line = head.lines().last().and_then(|line| line.rsplit_once(" ("));
        let (name, mode) = line.ok_or("rules without a name")?;
        let mut parsed = serde_json::Deserializer::from_str(list).into_iter::<Vec<Rule>>();
        let rules = parsed.next().ok_or("no rules")?;
        let rules = rules.map_err(|error| error.to_string())?;
        agents.push(Agent {
            name: name.to_string(),
            mode: Some(mode.trim_end().trim_end_matches(')').to_string()),
            rules,
        });
        rest = &list[parsed.byte_offset()..];
    }
    match agents.is_empty() {
        true => Err("none at all".into()),
        false => Ok(agents),
    }
}

/// `opencode debug agents`: one JSON list.
fn agents_2(text: &str) -> Result<Vec<Agent>, String> {
    #[derive(Deserialize)]
    struct Agent2 {
        id: String,
        permissions: Vec<Rule2>,
    }
    let start = text.find('[').ok_or("none at all")?;
    let mut parsed = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Vec<Agent2>>();
    let agents = parsed.next().ok_or("none at all")?;
    let agents = agents.map_err(|error| error.to_string())?;
    let agents = agents.into_iter().map(|agent| {
        let rules = agent.permissions.into_iter().map(|rule| Rule {
            permission: rule.action,
            pattern: rule.resource,
            action: rule.effect,
        });
        Agent {
            name: agent.id,
            mode: None,
            rules: rules.collect(),
        }
    });
    let agents: Vec<Agent> = agents.collect();
    match agents.is_empty() {
        true => Err("none at all".into()),
        false => Ok(agents),
    }
}

/// For OpenCode 2 an agent's rules are a list, and these come after its own.
fn settings_2(agents: &[Agent]) -> String {
    let rule = |rule: &Rule| {
        json!({"action": rule.permission, "resource": rule.pattern,
            "effect": word(rule.action)})
    };
    let agents = agents.iter().map(|agent| {
        let rules: Vec<Value> = agent.rules.iter().map(rule).collect();
        (agent.name.clone(), json!({"permissions": rules}))
    });
    let agents: serde_json::Map<String, Value> = agents.collect();
    json!({"agents": agents}).to_string()
}

/// For OpenCode 1 they are an object whose order counts, joined key by key
/// with the person's: a key they have too keeps their place, so ours are
/// written in a way of their own. By hand, as a [`Value`] sorts its keys. Its
/// older `mode` settings come after `agent` and make an agent the chat's own,
/// so those of such agents go there.
fn settings_1(agents: &[Agent]) -> Result<String, String> {
    let (mut modes, mut others) = (Vec::new(), Vec::new());
    for agent in agents {
        let permission = object([("permission".to_string(), permissions(agent, None)?)]);
        let kind = match agent.is("primary") {
            true => &mut modes,
            false => &mut others,
        };
        kind.push((agent.name.clone(), permission));
    }
    let acts = json!({"primary_tools": ACTS}).to_string();
    Ok(object([
        ("experimental".to_string(), acts),
        ("mode".to_string(), object(modes)),
        ("agent".to_string(), object(others)),
    ]))
}

fn permissions(agent: &Agent, denied: Option<&str>) -> Result<String, String> {
    let keys = own_keys(&agent.rules)?.into_iter().map(|(key, patterns)| {
        let patterns = patterns.into_iter();
        let patterns = patterns.map(|(pattern, effect)| (pattern, quoted(word(effect))));
        (key, object(patterns))
    });
    let last = denied.map(|tool| (tool.to_string(), quoted("deny")));
    Ok(object(keys.chain(last)))
}

type Patterns = Vec<(String, Effect)>;

/// The rules under keys no settings of a person's have: first the ones for
/// many tools, in order, then all that is said of each tool by its name.
fn own_keys(rules: &[Rule]) -> Result<Vec<(String, Patterns)>, String> {
    let mut keys: Vec<(String, Patterns)> = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for (at, rule) in rules.iter().enumerate() {
        let name = tool(rule);
        if name.contains('?') {
            return Err(format!("its rules for `{name}` can't be repeated"));
        }
        if name.contains('*') {
            // Any number of stars says the same.
            let key = name.replacen('*', &"*".repeat(at + 2), 1);
            keys.push((key, vec![(rule.pattern.clone(), rule.action)]));
        } else if !names.contains(&name) {
            names.push(name);
        }
    }
    for name in names {
        let mut patterns = Patterns::new();
        for rule in rules.iter().filter(|rule| matches(tool(rule), name)) {
            // The last that fits decides: one for anything ends what was said
            // before, and one of the same pattern is said from its own place.
            match is_any(&rule.pattern) {
                true => patterns.clear(),
                false => patterns.retain(|(pattern, _)| *pattern != rule.pattern),
            }
            patterns.push((rule.pattern.clone(), rule.action));
        }
        keys.push((bare_key(name), patterns));
    }
    Ok(keys)
}

/// The tool or tools a rule is for. OpenCode's patterns may leave out a space
/// and a star at the end, and no tool has a space in its name.
fn tool(rule: &Rule) -> &str {
    let name = rule.permission.as_str();
    name.strip_suffix(" *").unwrap_or(name)
}

/// Another way to write `name`: see [`tool`].
fn bare_key(name: &str) -> String {
    format!("{name} *")
}

fn word(effect: Effect) -> &'static str {
    match effect {
        Effect::Allow => "allow",
        Effect::Ask => "ask",
        Effect::Deny => "deny",
    }
}

fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

/// A JSON object of `(key, JSON)` in this order.
fn object(entries: impl IntoIterator<Item = (String, String)>) -> String {
    let entries = entries.into_iter();
    let entries: Vec<String> = entries
        .map(|(key, value)| format!("{}:{value}", quoted(&key)))
        .collect();
    format!("{{{}}}", entries.join(","))
}

/// True for a pattern any text fits.
fn is_any(pattern: &str) -> bool {
    let stars = pattern.strip_suffix(" *").unwrap_or(pattern);
    !stars.is_empty() && stars.chars().all(|c| c == '*')
}

/// Whether OpenCode takes a rule for `pattern` as one for the tool `name`:
/// `*` is any text, `?` one character.
fn matches(pattern: &str, name: &str) -> bool {
    let mut pattern_chars = pattern.chars();
    let mut name_chars = name.chars();
    match (pattern_chars.next(), name_chars.next()) {
        (None, None) => true,
        (Some('*'), first) => {
            matches(pattern_chars.as_str(), name)
                || first.is_some() && matches(pattern, name_chars.as_str())
        }
        (Some('?'), Some(_)) => matches(pattern_chars.as_str(), name_chars.as_str()),
        (Some(a), Some(b)) if a == b => matches(pattern_chars.as_str(), name_chars.as_str()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(permission: &str, pattern: &str, action: Effect) -> Rule {
        Rule {
            permission: permission.into(),
            pattern: pattern.into(),
            action,
        }
    }

    fn agent(name: &str, mode: Option<&str>, rules: &[Rule]) -> Agent {
        Agent {
            name: name.into(),
            mode: mode.map(str::to_string),
            rules: rules.to_vec(),
        }
    }

    /// What OpenCode decides by `rules`: the last that fits.
    fn decided(rules: &[Rule], name: &str, input: &str) -> Effect {
        let fits = |rule: &&Rule| matches(tool(rule), name) && matches(&rule.pattern, input);
        rules.iter().rfind(fits).map_or(Effect::Ask, |r| r.action)
    }

    /// The Build agent of OpenCode 1.3, with rules of a person's after it.
    fn build(person: &[Rule]) -> Vec<Rule> {
        use Effect::*;
        let mut rules = vec![
            rule("*", "*", Allow),
            rule("doom_loop", "*", Ask),
            rule("external_directory", "*", Ask),
            rule("external_directory", "/skills/*", Allow),
            rule("question", "*", Deny),
            rule("plan_exit", "*", Deny),
            rule("read", "*", Allow),
            rule("read", "*.env", Ask),
            rule("read", "*.env.example", Allow),
            rule("question", "*", Allow),
        ];
        rules.extend_from_slice(person);
        rules
    }

    #[test]
    fn what_was_allowed_is_asked_but_for_looking() {
        use Effect::*;
        let own = build(&[
            rule("bash *", "*", Allow),
            rule("bash", "rm *", Deny),
            rule("notes_*", "*", Deny),
        ]);
        for mode in [Some("primary"), None] {
            let given = agent("build", mode, &own).asking(&[]);
            // As OpenCode has them: the person's, then ours.
            let rules = [own.clone(), given.sent()].concat();
            for (tool, input, wanted) in [
                ("bash", "git push", Ask),
                ("bash", "rm -r x", Deny),
                ("edit", "src/a.rs", Ask),
                ("webfetch", "https://example.com", Ask),
                ("server_tool", "*", Ask),
                ("notes_write", "*", Deny),
                ("read", "src/a.rs", Allow),
                ("read", ".env", Ask),
                ("read", "a.env.example", Allow),
                ("grep", "x", Allow),
                ("question", "*", Allow),
                ("plan_exit", "*", Deny),
                ("external_directory", "/etc/*", Ask),
                ("external_directory", "/skills/a", Allow),
                ("doom_loop", "bash", Ask),
            ] {
                assert_eq!(decided(&rules, tool, input), wanted, "{tool} {input}");
            }
        }
    }

    /// Its questions reach nobody in OpenCode 1.
    #[test]
    fn a_sub_agent_of_opencode_1_is_refused_what_it_would_ask() {
        use Effect::*;
        let explore = [
            rule("*", "*", Deny),
            rule("grep", "*", Allow),
            rule("bash", "*", Allow),
            rule("read", "*.env", Ask),
        ];
        let agents = [
            agent("build", Some("primary"), &build(&[])),
            agent("explore", Some("subagent"), &explore),
            agent("mine", Some("all"), &build(&[])),
        ];
        let rules = |at: usize| agents[at].asking(&agents).sent();
        for (tool, input, wanted) in [
            ("grep", "x", Allow),
            ("bash", "ls", Deny),
            ("read", ".env", Deny),
            ("edit", "a", Deny),
        ] {
            assert_eq!(decided(&rules(1), tool, input), wanted, "{tool}");
        }
        // One that is either asks as the chat's own, so it is no sub-agent.
        assert_eq!(decided(&rules(2), "bash", "ls"), Ask);
        assert_eq!(decided(&rules(0), "task", "explore"), Allow);
        assert_eq!(decided(&rules(0), "task", "mine"), Deny);
        assert_eq!(decided(&rules(0), "task", "build"), Deny);
    }

    #[test]
    fn only_an_allow_that_looks_stays() {
        use Effect::*;
        for (mode, name, pattern, wanted) in [
            (Some("primary"), "external_directory", "*", Ask),
            (Some("primary"), "external_directory", "/skills/*", Allow),
            // In OpenCode 1 a tool of a person's own by that name.
            (Some("primary"), "execute", "*", Ask),
            (None, "execute", "*", Allow),
            (None, "subagent", "*", Allow),
        ] {
            let given = agent("a", mode, &[rule(name, pattern, Allow)]).asking(&[]);
            assert_eq!(given.rules, [rule(name, pattern, wanted)]);
        }
    }

    /// A key the person's settings have too would keep their place, before
    /// the rules it has to come after.
    #[test]
    fn no_key_is_one_a_person_writes() {
        let rules = build(&[rule("*", "*", Effect::Allow), rule("*", "x", Effect::Deny)]);
        let given = agent("build", Some("primary"), &rules).asking(&[]);
        let keys = own_keys(&given.rules).unwrap();
        let mut names: Vec<&String> = keys.iter().map(|(key, _)| key).collect();
        assert!(names.iter().all(|key| *key != "*" && *key != "read"));
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count, "{names:?}");
        assert!(own_keys(&[rule("b?sh", "*", Effect::Deny)]).is_err());
    }

    #[test]
    fn rules_count_only_where_opencode_shows_them_last() {
        use Effect::*;
        let own = [rule("*", "*", Allow)];
        let given = [agent("build", Some("primary"), &own).asking(&[])];
        let ours = given[0].sent();
        let check = |after: &[Rule]| {
            let rules = [&own[..], &ours, after].concat();
            in_force(&[agent("build", Some("primary"), &rules)], &given)
        };
        assert_eq!(check(&[]), Ok(()));
        assert_eq!(
            check(&[rule("bash", "*", Deny), rule("read", "*", Allow)]),
            Ok(())
        );
        assert!(
            check(&[rule("bash", "*", Allow)])
                .unwrap_err()
                .contains("build")
        );
        // Not there at all, in another order, or of an agent that is new.
        assert!(in_force(&[agent("build", Some("primary"), &own)], &given).is_err());
        let mut other = ours.clone();
        other.reverse();
        assert!(in_force(&[agent("build", Some("primary"), &other)], &given).is_err());
        assert!(in_force(&[agent("new", Some("primary"), &own)], &given).is_err());
        let none = [agent("title", None, &[])];
        assert_eq!(in_force(&none, &none), Ok(()));
    }

    #[test]
    fn both_generations_lists_are_read() {
        let text = "note of a plugin\nbuild (primary)\n  [\n  {\n    \"permission\": \"*\",\n    \"action\": \"allow\",\n    \"pattern\": \"*\"\n  }\n]\nmy (own) one (all)\n  []\n";
        let any = [rule("*", "*", Effect::Allow)];
        let wanted = [
            agent("build", Some("primary"), &any),
            agent("my (own) one", Some("all"), &[]),
        ];
        assert_eq!(agents_1(text).unwrap(), wanted);
        let text = r#"[{"id": "build", "mode": "primary", "permissions": [
            {"action": "shell", "resource": "*", "effect": "deny"}]}]"#;
        let shell = [rule("shell", "*", Effect::Deny)];
        assert_eq!(agents_2(text).unwrap(), [agent("build", None, &shell)]);
        for other in ["", "usage: opencode", "a (b)\n  [{\"permission\": 1}]\n"] {
            assert!(agents_1(other).is_err(), "{other}");
            assert!(agents_2(other).is_err(), "{other}");
        }
    }

    #[test]
    fn the_settings_of_each_generation_are_json() {
        let any = [rule("*", "*", Effect::Allow)];
        let given = |mode| [agent("say \"hi\"", mode, &any).asking(&[])];
        for (mode, kind) in [("primary", "mode"), ("subagent", "agent")] {
            let first = settings_1(&given(Some(mode))).unwrap();
            let first: Value = serde_json::from_str(&first).unwrap();
            assert_eq!(first["experimental"]["primary_tools"][1], "bash");
            let rules = &first[kind]["say \"hi\""]["permission"];
            assert_eq!(rules["read *"], json!({"*": "allow"}));
        }
        let second: Value = serde_json::from_str(&settings_2(&given(None))).unwrap();
        let rules = &second["agents"]["say \"hi\""]["permissions"];
        let ask = json!({"action": "*", "resource": "*", "effect": "ask"});
        assert_eq!(rules[0], ask);
        assert_eq!(rules.as_array().unwrap().len(), 1 + LOOKS_2.len());
    }

    #[test]
    fn the_generation_is_told_by_its_version() {
        for (version, wanted) in [
            (Some("1.19.6"), Some((1, 19))),
            (Some("v2.0.0-beta.1"), Some((2, 0))),
            (Some("local"), None),
            (None, None),
        ] {
            assert_eq!(generation(version), wanted, "{version:?}");
        }
    }

    #[test]
    fn a_pattern_fits_as_opencode_says() {
        assert!(matches("*", "") && matches("**", "bash") && matches("mcp_*", "mcp_a"));
        assert!(matches("b?sh", "bash") && !matches("b?sh", "bsh"));
        assert!(!matches("bash", "bashful") && !matches("", "a"));
        assert!(is_any("*") && is_any("***") && is_any("* *"));
        assert!(!is_any("/a/*") && !is_any(""));
    }
}
