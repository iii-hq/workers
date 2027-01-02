//! Kilo 7 lists rules like OpenCode 1. Its Plan and Explore agents
//! add rules of their own after the ones they read from the environment.
use std::collections::BTreeMap;

use serde_json::value::{RawValue, to_raw_value};

use super::{Agent, Effect, Given, MOST, Rule, SpawnSpec, in_force, list, permissions, process};

pub(crate) const SETTINGS: &str = "KILO_CONFIG_CONTENT";

pub(super) async fn settings(spec: &SpawnSpec<'_>) -> Result<Given, String> {
    let own = list(spec, &process::env_of(spec).0, false).await?;
    let agents: Vec<_> = own.iter().map(|agent| asking(agent, &own)).collect();
    let settings = with_rules(spec.env.get(SETTINGS).map(String::as_str), &agents)?;
    if settings.len() > MOST {
        return Err("Kilo's settings and rules are too many to hand over".into());
    }
    let given = Given {
        variable: SETTINGS,
        settings,
        once_only: true,
        agents,
    };
    let mut env = spec.env.clone();
    env.insert(SETTINGS.into(), given.settings.clone());
    given.holds_in(&SpawnSpec { env: &env, ..*spec }).await?;
    Ok(given)
}

fn guard(name: &str) -> Option<&'static str> {
    match name {
        "plan" => Some("edit"),
        "explore" => Some("bash"),
        _ => None,
    }
}

fn asking(agent: &Agent, others: &[Agent]) -> Agent {
    let mut given = agent.asking(others);
    if let Some(tool) = guard(&agent.name) {
        given.rules.push(Rule {
            permission: tool.into(),
            pattern: "*".into(),
            action: Effect::Deny,
        });
    }
    given
}

// Keep the order within the person's own rules and settings. The list
// Kilo printed already includes the rules from their inline settings.
type Object = BTreeMap<String, Box<RawValue>>;

fn read(text: Option<&str>) -> Result<Object, String> {
    text.map(serde_json::from_str)
        .transpose()
        .map(Option::unwrap_or_default)
        .map_err(|_| "Kilo needs a JSON object for its inline settings and agents".into())
}

fn with_rules(own: Option<&str>, agents: &[Agent]) -> Result<String, String> {
    let mut root = read(own)?;
    let failed = |e: serde_json::Error| e.to_string();
    for key in ["mode", "agent"] {
        let mut entries = read(root.get(key).map(|v| v.get()))?;
        for agent in agents.iter().filter(|a| a.is("primary") == (key == "mode")) {
            let mut entry = read(entries.get(&agent.name).map(|v| v.get()))?;
            let rules = permissions(agent, guard(&agent.name))?;
            // Inline settings expand references. The names and patterns
            // from a workspace must arrive as Kilo printed them.
            if [&agent.name, &rules]
                .iter()
                .any(|s| s.contains("{env:") || s.contains("{file:"))
            {
                return Err("Kilo's rules include a reference it would expand".into());
            }
            entry.insert(
                "permission".into(),
                RawValue::from_string(rules).map_err(failed)?,
            );
            entries.insert(agent.name.clone(), to_raw_value(&entry).map_err(failed)?);
        }
        root.insert(key.into(), to_raw_value(&entries).map_err(failed)?);
    }
    serde_json::to_string(&root).map_err(failed)
}

/// Only Kilo's own final unconditional refusal of the tool counts.
/// Its internal agents for titles and summaries refuse every tool.
pub(super) fn verified(now: &[Agent], given: &[Agent]) -> Result<(), String> {
    for agent in now {
        let Some(expected) = given
            .iter()
            .find(|a| a.name == agent.name && a.mode == agent.mode)
        else {
            return Err("Kilo's list of agents changed".into());
        };
        let denied = |r: &Rule| r.action == Effect::Deny && r.pattern == "*";
        if agent
            .rules
            .last()
            .is_some_and(|r| denied(r) && r.permission == "*")
        {
            continue;
        }
        let mut current = agent.clone();
        if let Some(tool) = guard(&agent.name) {
            let Some(last) = agent
                .rules
                .iter()
                .rposition(|r| r.permission == tool && denied(r))
            else {
                return Err(format!("Kilo did not refuse {tool} in {}", agent.name));
            };
            current.rules = agent
                .rules
                .iter()
                .enumerate()
                .filter(|(i, r)| *i >= last || r.permission != tool)
                .map(|(_, r)| r.clone())
                .collect();
        }
        in_force(&[current], std::slice::from_ref(expected))?;
    }
    Ok(())
}
