//! The skills and MCP servers a person switched off for a chat, as Codex
//! takes them: in the settings of the chat's thread, never in a file.
//!
//! Tried with 0.156.0 and 0.180.0: the thread's rule wins over one in the
//! person's own settings, and a loaded thread keeps those it was opened with.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::skill::Enabled;

/// What the harness sends with a turn: names, whose capitals don't count.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ToolsOff {
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub servers: Vec<String>,
}

/// As the harness compares names.
fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn keys(names: &[String]) -> BTreeSet<String> {
    names.iter().map(|name| key(name)).collect()
}

impl ToolsOff {
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty() && self.servers.is_empty()
    }

    /// The same names, in whatever order.
    pub fn same_as(&self, other: &ToolsOff) -> bool {
        keys(&self.skills) == keys(&other.skills) && keys(&self.servers) == keys(&other.servers)
    }

    /// What goes into the `config` of the thread. `config` is Codex's answer
    /// to `config/read` in the chat's folder, and the skills that are off
    /// leave `on`, those Codex lists as on.
    pub fn settings(&self, config: &Value, on: &mut Enabled) -> Map<String, Value> {
        let mut settings = Map::new();
        let skills = self.rules(on);
        if !skills.is_empty() {
            settings.insert("skills.config".into(), json!(skills));
        }
        let off = keys(&self.servers);
        // Any name Codex doesn't define makes it refuse the thread.
        let defined = config["config"]["mcp_servers"].as_object();
        let servers: Map<String, Value> = (defined.into_iter().flatten())
            .filter(|(name, _)| off.contains(&key(name)))
            .map(|(name, _)| (name.clone(), json!({"enabled": false})))
            .collect();
        if !servers.is_empty() {
            // Not `mcp_servers.<name>.enabled`: a name can have a dot in it.
            settings.insert("mcp_servers".into(), json!(servers));
        }
        settings
    }

    /// The rules for each skill: by the path of every copy Codex lists, and by
    /// the name for one that comes later. Codex compares names exactly: one it
    /// doesn't list goes as it was sent and in small letters. A rule with a
    /// path and a name counts for nothing there; one that fits no skill does no
    /// harm.
    fn rules(&self, on: &mut Enabled) -> Vec<Value> {
        let off = keys(&self.skills);
        let (mut rules, mut listed) = (Vec::new(), BTreeSet::new());
        let mut names = BTreeSet::new();
        on.retain(|path, name| {
            let stays = !off.contains(&key(name));
            if !stays {
                rules.push(json!({"path": path, "enabled": false}));
                listed.insert(key(name));
                names.insert(name.clone());
            }
            stays
        });
        for name in &self.skills {
            let small = key(name);
            if !small.is_empty() && !listed.contains(&small) {
                names.extend([name.trim().to_string(), small]);
            }
        }
        let names = names.into_iter();
        rules.extend(names.map(|name| json!({"name": name, "enabled": false})));
        rules
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn off(skills: &[&str], servers: &[&str]) -> ToolsOff {
        serde_json::from_value(json!({"skills": skills, "servers": servers})).unwrap()
    }

    fn on(skills: &[(&str, &str)]) -> Enabled {
        let skills = skills.iter();
        skills
            .map(|(path, name)| (path.to_string(), name.to_string()))
            .collect()
    }

    #[test]
    fn every_copy_of_a_skill_goes_off_by_codexs_own_path() {
        let mut skills = on(&[
            ("/home/skills/review/SKILL.md", "Review"),
            ("/repo/.agents/skills/review/SKILL.md", "review"),
            ("/home/skills/reviewer/SKILL.md", "reviewer"),
        ]);
        let settings = off(&[" REVIEW"], &[]).settings(&json!({"config": {}}), &mut skills);
        let expected = json!({"skills.config": [
            {"path": "/home/skills/review/SKILL.md", "enabled": false},
            {"path": "/repo/.agents/skills/review/SKILL.md", "enabled": false},
            {"name": "Review", "enabled": false},
            {"name": "review", "enabled": false},
        ]});
        assert_eq!(Value::Object(settings), expected);
        // A picked one that is off goes as text, so it is no longer among these.
        assert_eq!(
            skills,
            on(&[("/home/skills/reviewer/SKILL.md", "reviewer")])
        );
    }

    /// Prevents: a skill that stays on because Codex didn't list it in time.
    #[test]
    fn a_skill_codex_does_not_list_goes_off_by_its_name() {
        let mut skills = on(&[("/a/SKILL.md", "a")]);
        let settings = off(&["B", "a", ""], &[]).settings(&Value::Null, &mut skills);
        let expected = json!([
            {"path": "/a/SKILL.md", "enabled": false},
            {"name": "B", "enabled": false},
            {"name": "a", "enabled": false},
            {"name": "b", "enabled": false},
        ]);
        assert_eq!(settings["skills.config"], expected);
    }

    /// Prevents: a chat that can't start, because Codex refuses a thread with
    /// a server it doesn't define.
    #[test]
    fn only_a_server_codex_defines_is_named() {
        let config = json!({"config": {"mcp_servers": {
            "Linear": {"command": "x"}, "a.b": {"url": "y"}, "other": {"command": "z"},
        }}});
        let mut none = Enabled::new();
        let settings = off(&[], &["linear", "A.B", "unknown"]).settings(&config, &mut none);
        let expected = json!({"mcp_servers": {
            "Linear": {"enabled": false}, "a.b": {"enabled": false},
        }});
        assert_eq!(Value::Object(settings), expected);
        for config in [json!({"config": {"mcp_servers": null}}), Value::Null] {
            let settings = off(&[], &["linear"]).settings(&config, &mut none);
            assert!(settings.is_empty(), "{config}");
        }
    }

    #[test]
    fn with_nothing_off_codex_is_told_nothing() {
        let mut skills = on(&[("/a/SKILL.md", "a")]);
        let config = json!({"config": {"mcp_servers": {"one": {}}}});
        let settings = off(&[], &[]).settings(&config, &mut skills);
        assert!(settings.is_empty());
        assert_eq!(skills.len(), 1);
    }

    #[test]
    fn neither_order_nor_capitals_are_a_change() {
        let one = off(&["a", "B"], &["s"]);
        assert!(one.same_as(&off(&["b", "A", "a"], &["S"])));
        assert!(!one.same_as(&off(&["a", "b"], &[])));
        assert!(!one.same_as(&off(&["a"], &["s"])));
        let none: ToolsOff = serde_json::from_value(json!({})).unwrap();
        assert!(none.same_as(&off(&[], &[])));
    }
}
