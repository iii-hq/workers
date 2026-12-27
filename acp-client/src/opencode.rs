//! OpenCode allows nearly everything until its own settings say otherwise, and
//! has no mode that asks. In a chat that asks, it starts with rules of its own
//! turned to `ask`, through the settings it reads from its environment.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::process::{self, SpawnSpec};

/// Read after the person's own settings and the project's, for one process.
pub(crate) const SETTINGS: &str = "OPENCODE_CONFIG_CONTENT";

const LIST_TIMEOUT: Duration = Duration::from_secs(15);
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

/// The same in OpenCode 2. A script of `execute` asks for each file, address
/// and tool it uses.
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

/// The settings a process of a chat that asks starts with, and whether they
/// follow the agents' rules. Without those everything asks, also what the
/// person's own settings refuse.
pub(crate) async fn settings(spec: &SpawnSpec<'_>, version: Option<&str>) -> (String, bool) {
    let second = second_generation(version);
    let args: &[&str] = match second {
        true => &["debug", "agents", "--standalone"],
        false => &["agent", "list"],
    };
    let (program, env) = (Path::new(spec.command), process::env_of(spec));
    // It ends by itself: no line marks the end.
    let printed = process::read_output(
        program,
        args,
        &env,
        spec.cwd,
        LIST_BYTES,
        LIST_TIMEOUT,
        "\0",
    );
    let agents = printed.await.and_then(|text| match second {
        true => agents_2(&text),
        false => agents_1(&text),
    });
    match agents {
        Ok(agents) if second => (settings_2(&agents), true),
        Ok(agents) => (settings_1(&agents), true),
        Err(error) => {
            tracing::warn!(%error, "OpenCode did not list its agents' rules, so all of them ask");
            let none = Agents::new();
            let all = match second {
                true => settings_2(&none),
                false => settings_1(&none),
            };
            (all, false)
        }
    }
}

/// Whether OpenCode's version is 2 or later; one that is not known counts as
/// the first.
fn second_generation(version: Option<&str>) -> bool {
    let digits = version.unwrap_or_default().trim_start_matches('v');
    let major = digits.split('.').next().unwrap_or_default();
    major.parse::<u32>().is_ok_and(|major| major >= 2)
}

type Agents = Vec<(String, Vec<Rule>)>;

/// `opencode agent list`: a line `name (mode)`, then the rules as indented JSON.
fn agents_1(text: &str) -> Result<Agents, String> {
    let mut agents = Agents::new();
    let mut rest = text;
    while let Some(start) = rest.find("\n  [") {
        let (head, list) = rest.split_at(start);
        let name = head.lines().last().and_then(|line| line.rsplit_once(" ("));
        let (name, _) = name.ok_or("it printed rules without an agent's name")?;
        let mut parsed = serde_json::Deserializer::from_str(list).into_iter::<Vec<Rule>>();
        let rules = parsed.next().ok_or("it printed no rules")?;
        let rules = rules.map_err(|error| format!("its rules can't be read: {error}"))?;
        agents.push((name.to_string(), rules));
        rest = &list[parsed.byte_offset()..];
    }
    match agents.is_empty() {
        true => Err("it listed no agents".into()),
        false => Ok(agents),
    }
}

/// `opencode debug agents`: one JSON list.
fn agents_2(text: &str) -> Result<Agents, String> {
    #[derive(Deserialize)]
    struct Agent {
        id: String,
        permissions: Vec<Rule2>,
    }
    let start = text.find('[').ok_or("it listed no agents")?;
    let mut parsed = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Vec<Agent>>();
    let agents = parsed.next().ok_or("it listed no agents")?;
    let agents = agents.map_err(|error| format!("its rules can't be read: {error}"))?;
    let agents: Agents = agents
        .into_iter()
        .map(|agent| {
            let rules = agent.permissions.into_iter().map(|rule| Rule {
                permission: rule.action,
                pattern: rule.resource,
                action: rule.effect,
            });
            (agent.id, rules.collect())
        })
        .collect();
    match agents.is_empty() {
        true => Err("it listed no agents".into()),
        false => Ok(agents),
    }
}

/// `rules` with what they allow asked about, but for looking.
fn asking(rules: &[Rule], looks: &[&str]) -> Vec<Rule> {
    let mut asking = Vec::new();
    for rule in rules {
        let stays = match rule.action {
            Effect::Allow if rule.permission == OUTSIDE => !is_any(&rule.pattern),
            Effect::Allow => looks.contains(&rule.permission.as_str()),
            _ => true,
        };
        if stays {
            asking.push(rule.clone());
            continue;
        }
        asking.push(Rule {
            action: Effect::Ask,
            ..rule.clone()
        });
        let named = looks.iter().filter(|look| matches(&rule.permission, look));
        asking.extend(named.map(|look| Rule {
            permission: look.to_string(),
            ..rule.clone()
        }));
    }
    asking
}

/// For OpenCode 2 an agent's rules are a list, and these come after its own.
/// What holds for every agent comes before: one that isn't listed asks too.
fn settings_2(agents: &Agents) -> String {
    let all = json!({"action": "*", "resource": "*", "effect": "ask"});
    let mut listed = serde_json::Map::new();
    for (id, rules) in agents {
        let rules = asking(rules, LOOKS_2).into_iter().map(|rule| {
            json!({"action": rule.permission, "resource": rule.pattern,
                "effect": word(rule.action)})
        });
        let rules: Vec<Value> = rules.collect();
        listed.insert(id.clone(), json!({"permissions": rules}));
    }
    json!({"permissions": [all], "agents": listed}).to_string()
}

/// For OpenCode 1 they are an object whose order counts, joined key by key
/// with the person's: a key they have too keeps their place, so ours are
/// written in a way of their own. By hand, as a [`Value`] sorts its keys.
/// What holds for every agent comes before: one listed under another name than
/// its settings have asks too.
fn settings_1(agents: &Agents) -> String {
    let permission = |rules: String| object([("permission".to_string(), rules)]);
    let listed = agents.iter().map(|(name, rules)| {
        let rules = object(own_keys(&asking(rules, LOOKS)));
        (name.clone(), permission(rules))
    });
    let all = object([("**".to_string(), quoted(word(Effect::Ask)))]);
    object([
        ("permission".to_string(), all),
        ("agent".to_string(), object(listed)),
    ])
}

/// The rules under keys no settings of a person's have: first the ones for
/// many tools, in order, then all that is said of each tool by its name.
fn own_keys(rules: &[Rule]) -> Vec<(String, String)> {
    let mut keys: Vec<(String, String)> = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for (at, rule) in rules.iter().enumerate() {
        let name = rule.permission.as_str();
        if name.contains('*') {
            // Any number of stars says the same.
            let key = name.replacen('*', &"*".repeat(at + 2), 1);
            let pattern = [(rule.pattern.clone(), quoted(word(rule.action)))];
            keys.push((key, object(pattern)));
        } else if !names.contains(&name) {
            names.push(name);
        }
    }
    for name in names {
        let mut patterns: Vec<(String, String)> = Vec::new();
        for rule in rules.iter().filter(|rule| matches(&rule.permission, name)) {
            // The last of a pattern decides, from its own place.
            patterns.retain(|(pattern, _)| *pattern != rule.pattern);
            patterns.push((rule.pattern.clone(), quoted(word(rule.action))));
        }
        // OpenCode's patterns may leave out a space and a star at the end, and
        // no tool has a space in its name: it means this one alone.
        keys.push((format!("{name} *"), object(patterns)));
    }
    keys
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

    /// What OpenCode 1 makes of an agent's `permission` in `settings`, key by
    /// key, after the `own` rules: the last that matches.
    fn decided(own: &[Rule], keys: &[(String, String)], tool: &str, input: &str) -> Effect {
        let mut rules = own.to_vec();
        for (key, patterns) in keys {
            // Read in order, which `Value` doesn't keep.
            let inner = patterns.trim_start_matches('{').trim_end_matches('}');
            for entry in inner.split("\",\"") {
                let (pattern, effect) = entry.split_once("\":\"").unwrap();
                let effect = serde_json::from_value(json!(effect.trim_matches('"'))).unwrap();
                rules.push(rule(key, pattern.trim_matches('"'), effect));
            }
        }
        let bare = |key: &str| key.strip_suffix(" *").unwrap_or(key).to_string();
        let last = rules
            .iter()
            .rfind(|r| matches(&bare(&r.permission), tool) && matches(&r.pattern, input));
        last.map_or(Effect::Ask, |rule| rule.action)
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
            rule("bash", "*", Allow),
            rule("bash", "rm *", Deny),
            rule("notes_*", "*", Deny),
        ]);
        let changed = asking(&own, LOOKS);
        let keys = own_keys(&changed);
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
            assert_eq!(decided(&own, &keys, tool, input), wanted, "{tool} {input}");
            let listed: Vec<Rule> = own.iter().chain(&changed).cloned().collect();
            assert_eq!(decided(&listed, &[], tool, input), wanted, "{tool} {input}");
        }
    }

    #[test]
    fn an_agent_that_only_looks_stays_as_it_is() {
        use Effect::*;
        let looks = [
            rule("*", "*", Deny),
            rule("grep", "*", Allow),
            rule("external_directory", "/skills/*", Allow),
        ];
        assert_eq!(asking(&looks, LOOKS), looks);
        let any = asking(&[rule("external_directory", "*", Allow)], LOOKS);
        assert_eq!(any, [rule("external_directory", "*", Ask)]);
        // In the first generation, a tool of a person's own by that name.
        let execute = [rule("execute", "*", Allow)];
        assert_eq!(asking(&execute, LOOKS), [rule("execute", "*", Ask)]);
        assert_eq!(asking(&execute, LOOKS_2), execute);
    }

    /// A key the person's settings have too would keep their place, before
    /// the rules it has to come after.
    #[test]
    fn no_key_is_one_a_person_writes() {
        let own = build(&[rule("*", "*", Effect::Allow), rule("*", "x", Effect::Deny)]);
        let keys = own_keys(&asking(&own, LOOKS));
        let mut names: Vec<&String> = keys.iter().map(|(key, _)| key).collect();
        assert!(names.iter().all(|key| *key != "*" && *key != "read"));
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count, "{names:?}");
    }

    #[test]
    fn both_generations_lists_are_read() {
        let text = "note of a plugin\nbuild (primary)\n  [\n  {\n    \"permission\": \"*\",\n    \"action\": \"allow\",\n    \"pattern\": \"*\"\n  }\n]\nmy (own) one (all)\n  []\n";
        let agents = agents_1(text).unwrap();
        assert_eq!(agents[0].0, "build");
        assert_eq!(agents[0].1, [rule("*", "*", Effect::Allow)]);
        assert_eq!(agents[1], ("my (own) one".to_string(), Vec::new()));
        let text = r#"[{"id": "build", "mode": "primary", "permissions": [
            {"action": "shell", "resource": "*", "effect": "deny"}]}]"#;
        let agents = agents_2(text).unwrap();
        assert_eq!(agents[0].1, [rule("shell", "*", Effect::Deny)]);
        for other in ["", "usage: opencode", "a (b)\n  [{\"permission\": 1}]\n"] {
            assert!(agents_1(other).is_err(), "{other}");
            assert!(agents_2(other).is_err(), "{other}");
        }
    }

    #[test]
    fn the_settings_of_each_generation_are_json() {
        let rules = vec![rule("*", "*", Effect::Allow)];
        let agents = vec![("say \"hi\"".to_string(), rules)];
        let first: Value = serde_json::from_str(&settings_1(&agents)).unwrap();
        assert_eq!(first["permission"], json!({"**": "ask"}));
        let rules = &first["agent"]["say \"hi\""]["permission"];
        assert_eq!(rules["**"], json!({"*": "ask"}));
        assert_eq!(rules["read *"], json!({"*": "allow"}));
        let second: Value = serde_json::from_str(&settings_2(&agents)).unwrap();
        let rules = &second["agents"]["say \"hi\""]["permissions"];
        let ask = json!({"action": "*", "resource": "*", "effect": "ask"});
        assert_eq!(rules[0], ask);
        assert_eq!(rules.as_array().unwrap().len(), 1 + LOOKS_2.len());
    }

    #[test]
    fn the_generation_is_told_by_its_version() {
        for (version, second) in [
            (Some("1.3.15"), false),
            (Some("2.4.0"), true),
            (Some("v2.0.0-beta.1"), true),
            (Some("local"), false),
            (None, false),
        ] {
            assert_eq!(second_generation(version), second, "{version:?}");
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
