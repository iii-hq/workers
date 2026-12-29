//! A project's worktree default and its scripts, as `harness::projects::*`
//! stores them. The harness only keeps them: making a worktree and running a
//! script is the client's.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::error::HarnessError;

pub const MAX_SCRIPTS: usize = 50;
const MAX_NAME_CHARS: usize = 60;
const MAX_COMMAND_CHARS: usize = 4096;
const MAX_BASE_CHARS: usize = 250;
const ICONS: [&str; 6] = ["play", "test", "lint", "configure", "build", "debug"];

/// What a project holds until someone sets it.
pub fn default_worktree() -> Value {
    json!({ "mode": "inherit" })
}

fn refuse(field: &str, message: impl Into<String>) -> HarnessError {
    HarnessError::rejected("bad_setting", message, json!({ "field": field }))
}

/// `{mode: "inherit" | "on" | "off", base?, from_remote?}`: whether a new
/// chat gets a worktree of its own, the branch it starts from (the default
/// branch when absent), and whether that is fetched first (the Chat setting's
/// `worktrees.from_remote` when absent, whatever the mode).
pub fn validate_worktree(value: &Value) -> Result<Value, HarnessError> {
    let bad = || {
        refuse(
            "worktree",
            "Worktrees are { mode: \"inherit\" | \"on\" | \"off\", base?, from_remote? }.",
        )
    };
    let object = value.as_object().ok_or_else(bad)?;
    let mode = object.get("mode").and_then(Value::as_str).ok_or_else(bad)?;
    if !["inherit", "on", "off"].contains(&mode) {
        return Err(bad());
    }
    let mut stored = Map::from_iter([("mode".to_string(), json!(mode))]);
    for (key, value) in object {
        match (key.as_str(), value) {
            ("mode", _) | ("base" | "from_remote", Value::Null) => {}
            ("base", Value::String(base)) => {
                let base = text("worktree", "The base branch", base, MAX_BASE_CHARS)?;
                // Git would read it as an option.
                if base.starts_with('-') {
                    return Err(bad());
                }
                stored.insert(key.clone(), json!(base));
            }
            ("from_remote", Value::Bool(_)) => {
                stored.insert(key.clone(), value.clone());
            }
            _ => return Err(bad()),
        }
    }
    Ok(Value::Object(stored))
}

fn text(field: &str, what: &str, raw: &str, max: usize) -> Result<String, HarnessError> {
    verbatim(field, what, raw.trim(), max)
}

/// `raw` as it is, spaces at its ends too: a shell can need them.
fn verbatim(field: &str, what: &str, raw: &str, max: usize) -> Result<String, HarnessError> {
    if raw.trim().is_empty() || raw.chars().count() > max || raw.contains('\0') {
        return Err(refuse(field, format!("{what} has 1 to {max} characters.")));
    }
    Ok(raw.to_string())
}

/// The scripts as stored: at most [`MAX_SCRIPTS`], ids unique, at most one
/// `on_worktree_create` and one `on_done`. A script is `{id, name, command,
/// icon?, on_worktree_create?, wait?, on_done?}`; `wait` holds a new chat's
/// agent until the script has ended.
pub fn validate_scripts(scripts: &[Value]) -> Result<Vec<Value>, HarnessError> {
    let bad = |message: String| refuse("scripts", message);
    if scripts.len() > MAX_SCRIPTS {
        return Err(bad(format!("A project has at most {MAX_SCRIPTS} scripts.")));
    }
    let mut ids = BTreeSet::new();
    let stored = scripts
        .iter()
        .map(|script| validate_script(script, &mut ids))
        .collect::<Result<Vec<Value>, _>>()?;
    for flag in ["on_worktree_create", "on_done"] {
        if stored.iter().filter(|s| s[flag] == json!(true)).count() > 1 {
            return Err(bad(format!("Only one script can have {flag}.")));
        }
    }
    Ok(stored)
}

fn validate_script(script: &Value, ids: &mut BTreeSet<String>) -> Result<Value, HarnessError> {
    let bad = |message: String| refuse("scripts", message);
    let object = script
        .as_object()
        .ok_or_else(|| bad("A script is { id, name, command, ... }.".into()))?;
    let raw = |key: &str| object.get(key).and_then(Value::as_str).unwrap_or_default();
    let required = |key: &str, what: &str, max: usize| text("scripts", what, raw(key), max);
    let id = required("id", "A script's id", MAX_NAME_CHARS)?;
    let mut stored = Map::from_iter([
        ("id".to_string(), json!(id)),
        (
            "name".to_string(),
            json!(required("name", "A script's name", MAX_NAME_CHARS)?),
        ),
        (
            "command".to_string(),
            json!(verbatim(
                "scripts",
                "A script's command",
                raw("command"),
                MAX_COMMAND_CHARS
            )?),
        ),
    ]);
    for (key, value) in object {
        match (key.as_str(), value) {
            ("id" | "name" | "command", _) => {}
            ("icon" | "on_worktree_create" | "wait" | "on_done", Value::Null) => {}
            ("icon", Value::String(icon)) if ICONS.contains(&icon.as_str()) => {
                stored.insert(key.clone(), value.clone());
            }
            ("on_worktree_create" | "wait" | "on_done", Value::Bool(_)) => {
                stored.insert(key.clone(), value.clone());
            }
            _ => return Err(bad(format!("A script cannot have {key}: {value}."))),
        }
    }
    if !ids.insert(id.clone()) {
        return Err(bad(format!("Two scripts have the id {id}.")));
    }
    Ok(Value::Object(stored))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(error: HarnessError) -> Option<String> {
        error.rejected_code()
    }

    #[test]
    fn a_worktree_setting_keeps_only_what_it_knows() {
        let full = json!({ "mode": "on", "base": " main ", "from_remote": false });
        assert_eq!(
            validate_worktree(&full).unwrap(),
            json!({ "mode": "on", "base": "main", "from_remote": false })
        );
        let nulls = json!({ "mode": "off", "base": null, "from_remote": null });
        assert_eq!(validate_worktree(&nulls).unwrap(), json!({ "mode": "off" }));
        for bad in [
            json!("on"),
            json!({}),
            json!({ "mode": "always" }),
            json!({ "mode": "on", "base": "" }),
            json!({ "mode": "on", "base": "--detach" }),
            json!({ "mode": "on", "from_remote": "yes" }),
            json!({ "mode": "on", "until": 5 }),
        ] {
            let refused = validate_worktree(&bad).unwrap_err();
            assert_eq!(code(refused).as_deref(), Some("bad_setting"), "{bad}");
        }
    }

    #[test]
    fn scripts_are_checked_and_trimmed() {
        let setup = json!({ "id": "setup", "name": " Setup ", "command": "pnpm install",
            "icon": "configure", "on_worktree_create": true, "wait": false });
        let check = json!({ "id": "check", "name": "Check", "command": "pnpm test" });
        let stored = validate_scripts(&[setup.clone(), check.clone()]).unwrap();
        assert_eq!(stored[0]["name"], "Setup");
        assert_eq!(stored[1], check);
        // The space at its end is a part of what it prints.
        let spaces = json!({ "id": "c", "name": "C", "command": " printf '<%s>' foo\\ " });
        let stored = validate_scripts(std::slice::from_ref(&spaces)).unwrap();
        assert_eq!(stored, [spaces]);
        let second = json!({ "id": "b", "name": "B", "command": "b", "on_worktree_create": true });
        for bad in [
            vec![check.clone(), check.clone()],
            vec![setup, second],
            vec![json!({ "id": "a", "name": "A", "command": " " })],
            vec![json!({ "id": "a", "name": "A", "command": "a", "icon": "rocket" })],
            vec![json!({ "id": "a", "name": "A", "command": "a", "shell": "fish" })],
            vec![check; MAX_SCRIPTS + 1],
        ] {
            let refused = validate_scripts(&bad).unwrap_err();
            assert_eq!(code(refused).as_deref(), Some("bad_setting"), "{bad:?}");
        }
    }
}
