//! The answers of `acp-<key>::harness::describe`, `::models` and `::commands`, built from
//! the agent's cached probe alone: they never start a process.

use serde_json::{Map, Value, json};

use crate::builtin::{self, BUILTINS};
use crate::cache::{AgentCache, ProbeStatus};
use crate::config::AgentEntry;
use crate::descriptors::descriptors;
use crate::habits::Habits;
use crate::model_options::NO_EFFORT;
use crate::options::{Choice, Kind};

pub const WORKER: &str = "acp-client";

pub fn describe(entry: &AgentEntry, cache: Option<&AgentCache>) -> Value {
    let info = cache.and_then(|c| c.agent_info.as_ref());
    let description = match info {
        Some(info) => {
            let name = info.title.as_deref().unwrap_or(&info.name);
            match &info.version {
                Some(version) => format!("{name} {version}, over ACP"),
                None => format!("{name}, over ACP"),
            }
        }
        None => format!("`{}`, over ACP", builtin::command_line(entry)),
    };
    let (state, detail) = match cache {
        None => ("soon", Some("Checking the agent".to_string())),
        Some(c) => match c.status {
            ProbeStatus::Ready => ("ready", None),
            ProbeStatus::Install => ("install", c.detail.clone()),
            ProbeStatus::SignIn => (
                "sign_in",
                Some(
                    c.detail
                        .clone()
                        .unwrap_or_else(|| c.sign_in_detail(&entry.command, &entry.args)),
                ),
            ),
            ProbeStatus::Failed => ("soon", failed_detail(entry, c.detail.as_deref())),
        },
    };
    let mut answer = json!({
        "id": entry.harness_id(),
        "worker": WORKER,
        "name": entry.name,
        "description": description,
        "state": state,
        "capabilities": {
            "model": cache.and_then(AgentCache::model).is_some(),
            "effort": !efforts(cache).is_empty(),
            "profiles": false,
            "attachments": true,
            // `@attachment(id="…")` in the words is read as the file's name (`uploads.rs`).
            "attachment_mentions": true,
            // The command goes to the agent as typed, like any slash command.
            // Kiro has a method for it instead, and lists no such command.
            "compact": cache.is_some_and(|c| {
                let mut commands = c.available_commands.iter().flatten();
                Habits::of(entry).compact(&c.caps).is_some()
                    || commands.any(|command| command["name"] == "compact")
            }),
            "stop": true,
            "switch_from": true,
            "switch_to": true,
            "steer": (entry.protocol == 2 && !cache.is_some_and(|c| c.v2_refused))
                || cache.is_some_and(|c| c.status == ProbeStatus::Ready && crate::habits::Habits::of(entry).steering(c).is_some()),
            "said": true,
        },
    });
    if let Some(detail) = detail {
        answer["detail"] = Value::String(detail);
    }
    // Its turns get an account of the family (harness-hub W8); a harness
    // that doesn't know the field ignores it.
    if let Some(family) = builtin::account_family(BUILTINS, entry) {
        answer["account_family"] = json!(family);
    }
    answer
}

/// A built-in that fails may be another program sharing its row's command
/// name, so its detail says how to turn it off. One run through `npx` most
/// likely failed its download, so its detail says how to do without it. One
/// with nothing to run says what to install.
fn failed_detail(entry: &AgentEntry, detail: Option<&str>) -> Option<String> {
    if !entry.builtin {
        return detail.map(str::to_string);
    }
    if let Some(missing) = builtin::missing_adapter(BUILTINS, entry) {
        return Some(missing.to_string());
    }
    let mut off = format!(
        "Turn it off with `\"agents\": {{\"{}\": {{\"disabled\": true}}}}`.",
        entry.key
    );
    if let Some(fallback) = builtin::fallback_of(BUILTINS, entry) {
        let package = fallback.package;
        let name = builtin::package_name(package);
        off = format!(
            "Through `npx`, the first start downloads `{package}` from npm; a slow, offline or blocked download fails it. \
             Install it with `npm install -g {name}`, and the next recheck runs it. {off}"
        );
    }
    Some(match detail {
        Some(detail) => format!("{detail} {off}"),
        None => off,
    })
}

pub fn models(entry: &AgentEntry, cache: Option<&AgentCache>) -> Value {
    let provider = entry.harness_id();
    let model = cache.and_then(AgentCache::model);
    let efforts = efforts(cache);
    let current_model = model.as_ref().and_then(|m| m.current.as_ref());
    let mut group = Map::new();
    group.insert("id".into(), json!(provider));
    group.insert("display_name".into(), json!(entry.name));
    if let Some(current) = current_model {
        group.insert("default_model".into(), json!(current));
    }
    let current_effort = cache
        .and_then(AgentCache::effort)
        .and_then(|e| e.current)
        .filter(|current| efforts.iter().any(|level| level.value == *current));
    if let Some(effort) = current_effort {
        group.insert("default_thinking_level".into(), json!(effort));
    }

    let reasoning_efforts: Vec<Value> = efforts
        .iter()
        .map(|level| {
            let text = level.description.as_ref().unwrap_or(&level.name);
            json!({"effort": level.value, "description": text})
        })
        .collect();
    let thinking_off = efforts.iter().any(|level| level.value == "off");
    let vision = cache.is_some_and(|c| c.caps.prompt_image);
    let rows: Vec<Value> = model
        .iter()
        .flat_map(|m| &m.values)
        .map(|(value, name)| {
            let mut row = json!({
                "id": value,
                "provider": provider,
                "display_name": name,
                "supports_thinking": !efforts.is_empty(),
                // Unset, the ADE shows a disabled Off row.
                "supports_thinking_off": thinking_off,
                "reasoning_efforts": reasoning_efforts,
                "supports_vision": vision,
            });
            if let Some(cache) = cache {
                row["option_descriptors"] = json!(descriptors(entry, cache, value));
            }
            if let Some(size) = cache.and_then(|c| c.window_of(value)) {
                row["context_window"] = json!(size);
            }
            row
        })
        .collect();
    json!({"providers": [group], "models": rows})
}

/// The agent's slash commands, names without the slash; none when none are known.
pub fn commands(cache: Option<&AgentCache>) -> Value {
    let rows: Vec<Value> = cache
        .and_then(|c| c.available_commands.as_ref())
        .into_iter()
        .flatten()
        .filter_map(|command| {
            let name = command.get("name")?.as_str()?.trim_start_matches('/');
            if name.is_empty() {
                return None;
            }
            let description = command.get("description").and_then(Value::as_str);
            let mut row = json!({"name": name, "description": description.unwrap_or("")});
            let hint = command.get("input").and_then(|i| i.get("hint"));
            if let Some(hint) = hint.and_then(Value::as_str) {
                row["input_hint"] = json!(hint);
            }
            Some(row)
        })
        .collect();
    json!({"commands": rows})
}

/// Every effort level the agent lists, in its order: which ones there are is
/// the agent's to say. One called as a client's word for none is left out.
fn efforts(cache: Option<&AgentCache>) -> Vec<Choice> {
    let option = cache.and_then(AgentCache::effort_option);
    let Some(Kind::Select(mut levels)) = option.map(|option| option.kind) else {
        return Vec::new();
    };
    levels.retain(|level| !level.value.is_empty() && level.value != NO_EFFORT);
    levels
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> AgentEntry {
        AgentEntry {
            key: "antigravity".into(),
            name: "Antigravity".into(),
            command: "agy".into(),
            args: vec!["acp".into()],
            env: Default::default(),
            mode: None,
            cwd: None,
            disabled: false,
            builtin: false,
            installed: None,
            protocol: 1,
        }
    }

    fn select(category: &str, current: &str, values: &[&str]) -> Value {
        let options: Vec<Value> = values
            .iter()
            .map(|v| json!({"value": v, "name": v.to_uppercase()}))
            .collect();
        json!({"id": category, "name": category, "category": category, "type": "select", "currentValue": current, "options": options})
    }

    /// A probed agent with a model option (m1, m2; current m2), an effort
    /// option (low, high; current high), images and a 200k window.
    fn probed() -> AgentCache {
        let mut cache = AgentCache::new(&entry().fingerprint());
        cache.absorb_initialize(&json!({
            "protocolVersion": 1,
            "agentInfo": {"name": "Antigravity ACP Server", "version": "1.5.22"},
            "agentCapabilities": {"promptCapabilities": {"image": true}},
            "authMethods": [{"id": "login", "name": "Login", "description": "Run `agy login` in the terminal"}],
        }));
        cache.absorb_session(&json!({"configOptions": [
            select("model", "m2", &["m1", "m2"]),
            select("thought_level", "high", &["low", "high"]),
        ]}));
        cache.context_size = Some(200_000);
        cache
    }

    fn with(status: ProbeStatus, detail: Option<&str>) -> AgentCache {
        let mut cache = probed();
        cache.status = status;
        cache.detail = detail.map(str::to_string);
        cache
    }

    #[test]
    fn before_any_probe_the_agent_is_soon_and_checking() {
        let d = describe(&entry(), None);
        assert_eq!(d["state"], "soon");
        assert_eq!(d["detail"], "Checking the agent");
        assert_eq!(d["description"], "`agy`, over ACP");
    }

    #[test]
    fn states_follow_the_last_probe() {
        let install = describe(
            &entry(),
            Some(&with(
                ProbeStatus::Install,
                Some("`agy` was not found on the worker's PATH"),
            )),
        );
        assert_eq!(install["state"], "install");
        assert_eq!(
            install["detail"],
            "`agy` was not found on the worker's PATH"
        );

        let sign_in = describe(
            &entry(),
            Some(&with(
                ProbeStatus::SignIn,
                Some("Run `agy login` in the terminal"),
            )),
        );
        assert_eq!(sign_in["state"], "sign_in");
        assert_eq!(sign_in["detail"], "Run `agy login` in the terminal");
        // A sign-in the runtime recorded without a detail still says how.
        let bare = describe(&entry(), Some(&with(ProbeStatus::SignIn, None)));
        assert_eq!(
            bare["detail"],
            "Sign in from this harness's settings (Run `agy login` in the terminal)"
        );

        let failed = describe(&entry(), Some(&with(ProbeStatus::Failed, Some("boom"))));
        assert_eq!(failed["state"], "soon");
        assert_eq!(failed["detail"], "boom");

        let ready = describe(&entry(), Some(&probed()));
        assert_eq!(ready["state"], "ready");
        assert!(ready.get("detail").is_none());
    }

    #[test]
    fn a_failed_builtin_says_how_to_turn_it_off() {
        let builtin = AgentEntry {
            builtin: true,
            ..entry()
        };
        let failed = with(ProbeStatus::Failed, Some("boom"));
        assert_eq!(
            describe(&builtin, Some(&failed))["detail"],
            "boom Turn it off with `\"agents\": {\"antigravity\": {\"disabled\": true}}`."
        );
        let bare = with(ProbeStatus::Failed, None);
        assert_eq!(
            describe(&builtin, Some(&bare))["detail"],
            "Turn it off with `\"agents\": {\"antigravity\": {\"disabled\": true}}`."
        );
        assert_eq!(describe(&entry(), Some(&failed))["detail"], "boom");
    }

    /// The Codex built-in run through `npx`.
    fn codex_through_npx() -> AgentEntry {
        AgentEntry {
            key: "codex".into(),
            name: "Codex".into(),
            command: "/usr/bin/npx".into(),
            args: vec![
                "--prefix=/usr".into(),
                "-y".into(),
                builtin::CODEX_ACP.into(),
            ],
            builtin: true,
            ..entry()
        }
    }

    #[test]
    fn a_builtin_before_its_probe_shows_its_command_with_its_args() {
        assert_eq!(
            describe(&codex_through_npx(), None)["description"],
            "`/usr/bin/npx --prefix=/usr -y @agentclientprotocol/codex-acp@2.18.0`, over ACP"
        );
        // An entry of the person's shows its command alone: its args may hold a secret.
        let mine = AgentEntry {
            builtin: false,
            ..codex_through_npx()
        };
        assert_eq!(
            describe(&mine, None)["description"],
            "`/usr/bin/npx`, over ACP"
        );
    }

    #[test]
    fn a_failed_builtin_through_npx_names_the_download_and_the_way_out() {
        let failed = with(ProbeStatus::Failed, Some("initialize timed out"));
        assert_eq!(
            describe(&codex_through_npx(), Some(&failed))["detail"],
            "initialize timed out Through `npx`, the first start downloads `@agentclientprotocol/codex-acp@2.18.0` from npm; \
             a slow, offline or blocked download fails it. Install it with `npm install -g @agentclientprotocol/codex-acp`, \
             and the next recheck runs it. Turn it off with `\"agents\": {\"codex\": {\"disabled\": true}}`."
        );
        // Codex run by the adapter's own command is not told about `npx`.
        let adapter = AgentEntry {
            command: "/usr/bin/codex-acp".into(),
            args: vec![],
            ..codex_through_npx()
        };
        assert_eq!(
            describe(&adapter, Some(&failed))["detail"],
            "initialize timed out Turn it off with `\"agents\": {\"codex\": {\"disabled\": true}}`."
        );
    }

    #[test]
    fn codex_without_its_adapter_says_only_how_to_install_it() {
        let alone = AgentEntry {
            command: "codex-acp".into(),
            args: vec![],
            ..codex_through_npx()
        };
        let failed = with(ProbeStatus::Failed, Some("anything"));
        let d = describe(&alone, Some(&failed));
        assert_eq!(d["state"], "soon");
        assert_eq!(d["detail"], builtin::CODEX_ACP_MISSING);
    }

    #[test]
    fn id_worker_name_and_description() {
        let d = describe(&entry(), Some(&probed()));
        assert_eq!(d["id"], "acp-antigravity");
        assert_eq!(d["worker"], "acp-client");
        assert_eq!(d["name"], "Antigravity");
        assert_eq!(d["description"], "Antigravity ACP Server 1.5.22, over ACP");

        // The agent's title wins over its name, and a missing version is left out.
        let mut titled = probed();
        titled.absorb_initialize(&json!({"agentInfo": {"name": "opencode", "title": "OpenCode"}}));
        assert_eq!(
            describe(&entry(), Some(&titled))["description"],
            "OpenCode, over ACP"
        );
    }

    // Prevents: a Codex conversation that never gets one of its accounts
    // (harness-hub W8), or an agent of the person's own handed one.
    #[test]
    fn only_the_codex_built_in_runs_on_an_account_family() {
        let codex = AgentEntry {
            key: "codex".into(),
            name: "Codex".into(),
            command: "codex-acp".into(),
            args: vec![],
            builtin: true,
            ..entry()
        };
        assert_eq!(describe(&codex, None)["account_family"], "codex");
        let own = AgentEntry {
            builtin: false,
            ..codex
        };
        assert!(describe(&own, None).get("account_family").is_none());
        assert!(describe(&entry(), None).get("account_family").is_none());
    }

    #[test]
    fn antigravity_offers_steering_after_the_probe_finds_a_supported_version() {
        let all = describe(&entry(), Some(&probed()));
        assert_eq!(
            all["capabilities"],
            json!({"model": true, "effort": true, "profiles": false, "attachments": true, "attachment_mentions": true, "compact": false, "stop": true, "switch_from": true, "switch_to": true, "steer": true, "said": true})
        );

        let none = describe(&entry(), None);
        assert_eq!(
            none["capabilities"],
            json!({"model": false, "effort": false, "profiles": false, "attachments": true, "attachment_mentions": true, "compact": false, "stop": true, "switch_from": true, "switch_to": true, "steer": false, "said": true})
        );
    }

    #[test]
    fn compact_is_declared_when_the_agent_has_a_compact_command() {
        let mut cache = probed();
        assert_eq!(
            describe(&entry(), Some(&cache))["capabilities"]["compact"],
            false
        );
        for (names, compact) in [
            (json!(["compacted", "review"]), false),
            (json!(["review", "/compact"]), true),
            (json!([]), false),
        ] {
            let list: Vec<Value> = names
                .as_array()
                .unwrap()
                .iter()
                .map(|n| json!({"name": n, "description": ""}))
                .collect();
            cache.absorb_update(
                &json!({"sessionUpdate": "available_commands_update", "availableCommands": list}),
            );
            assert_eq!(
                describe(&entry(), Some(&cache))["capabilities"]["compact"],
                compact,
                "{names}"
            );
        }
    }

    #[test]
    fn compact_is_declared_when_kiro_has_a_method_for_it() {
        let kiro = AgentEntry {
            command: "kiro-cli".into(),
            ..entry()
        };
        let mut cache = probed();
        let compact = |entry: &AgentEntry, cache: &AgentCache| {
            describe(entry, Some(cache))["capabilities"]["compact"].clone()
        };
        assert_eq!(compact(&kiro, &cache), false);
        cache.caps.kiro_compact = true;
        assert_eq!(compact(&kiro, &cache), true);
        assert_eq!(compact(&entry(), &cache), false);
    }

    #[test]
    fn steer_is_declared_for_a_v2_entry_until_its_agent_refuses_v2() {
        let v2 = AgentEntry {
            protocol: 2,
            ..codex_through_npx()
        };
        let mut cache = AgentCache::new(&v2.fingerprint());
        assert_eq!(describe(&v2, None)["capabilities"]["steer"], true);
        assert_eq!(describe(&v2, Some(&cache))["capabilities"]["steer"], true);
        cache.v2_refused = true;
        assert_eq!(describe(&v2, Some(&cache))["capabilities"]["steer"], false);
    }

    #[test]
    fn models_answer_one_group_and_a_row_per_model_value() {
        let m = models(&entry(), Some(&probed()));
        assert_eq!(
            m["providers"],
            json!([{"id": "acp-antigravity", "display_name": "Antigravity", "default_model": "m2", "default_thinking_level": "high"}])
        );
        let rows = m["models"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["id"], "m1");
        assert_eq!(rows[0]["provider"], "acp-antigravity");
        assert_eq!(rows[0]["display_name"], "M1");
        assert_eq!(rows[0]["supports_vision"], true);
        assert_eq!(rows[1]["id"], "m2");
    }

    #[test]
    fn efforts_are_the_same_on_every_row_and_the_window_only_on_the_current_model() {
        let m = models(&entry(), Some(&probed()));
        let efforts = json!([{"effort": "low", "description": "LOW"}, {"effort": "high", "description": "HIGH"}]);
        for row in m["models"].as_array().unwrap() {
            assert_eq!(row["supports_thinking"], true);
            assert_eq!(row["reasoning_efforts"], efforts);
        }
        assert!(m["models"][0].get("context_window").is_none());
        assert_eq!(m["models"][1]["context_window"], 200_000);
    }

    // Prevents: one model's window shown for another, or forgotten with the next probe.
    #[test]
    fn a_model_a_turn_ran_on_keeps_its_window() {
        let mut old = probed();
        old.learn_windows([("m1".into(), 950_000), ("m2".into(), 1)]);
        // The new probe's own word counts before the old one.
        let mut cache = probed();
        cache.learn_windows([("m2".into(), 258_400)]);
        cache.keep_model_lists(&old);
        let m = models(&entry(), Some(&cache));
        assert_eq!(m["models"][0]["context_window"], 950_000);
        assert_eq!(m["models"][1]["context_window"], 258_400);
        // So does what it measured: an update gave the current model another.
        let mut cache = probed();
        cache.keep_model_lists(&old);
        let m = models(&entry(), Some(&cache));
        assert_eq!(m["models"][0]["context_window"], 950_000);
        assert_eq!(m["models"][1]["context_window"], 200_000);
        // One that measured nothing keeps what is known.
        let mut cache = probed();
        cache.context_size = None;
        cache.keep_model_lists(&old);
        let m = models(&entry(), Some(&cache));
        assert_eq!(m["models"][1]["context_window"], 1);
    }

    #[test]
    fn thinking_off_is_offered_only_when_the_agent_has_off() {
        let mut cache = probed();
        assert_eq!(
            models(&entry(), Some(&cache))["models"][0]["supports_thinking_off"],
            false
        );
        cache.absorb_session(&json!({"configOptions": [
            select("model", "m1", &["m1"]),
            select("thought_level", "low", &["off", "low"]),
        ]}));
        assert_eq!(
            models(&entry(), Some(&cache))["models"][0]["supports_thinking_off"],
            true
        );
    }

    #[test]
    fn legacy_models_without_effort_have_no_thinking() {
        let mut cache = AgentCache::new(&entry().fingerprint());
        cache.absorb_session(&json!({"models": {
            "availableModels": [{"modelId": "a", "name": "A"}, {"modelId": "b", "name": "B"}],
            "currentModelId": "a",
        }}));
        let m = models(&entry(), Some(&cache));
        assert_eq!(
            m["providers"],
            json!([{"id": "acp-antigravity", "display_name": "Antigravity", "default_model": "a"}])
        );
        let rows = m["models"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row["supports_thinking"], false);
            assert_eq!(row["reasoning_efforts"], json!([]));
            assert_eq!(row["supports_vision"], false);
        }
        assert_eq!(rows[1]["display_name"], "B");
        assert_eq!(
            describe(&entry(), Some(&cache))["capabilities"]["effort"],
            false
        );
    }

    // `warp` is a level nobody knows. Prevents: a list of levels here, which
    // hides each new one until a release.
    #[test]
    fn every_level_the_agent_lists_is_there_in_its_order_and_words() {
        let mut cache = probed();
        let mut effort = select("thought_level", "warp", &["low", "warp", "max", "default"]);
        effort["options"][1]["description"] = json!("Goes on by itself");
        cache.absorb_session(&json!({"configOptions": [select("model", "m1", &["m1"]), effort]}));
        let m = models(&entry(), Some(&cache));
        assert_eq!(
            m["models"][0]["reasoning_efforts"],
            json!([
                {"effort": "low", "description": "LOW"},
                {"effort": "warp", "description": "Goes on by itself"},
                {"effort": "max", "description": "MAX"},
            ])
        );
        assert_eq!(m["models"][0]["supports_thinking"], true);
        assert_eq!(m["providers"][0]["default_thinking_level"], "warp");
        let described = describe(&entry(), Some(&cache));
        assert_eq!(described["capabilities"]["effort"], true);
        let listed = &m["models"][0]["option_descriptors"][0]["options"][1];
        assert_eq!(
            *listed,
            json!({"id": "warp", "label": "WARP", "description": "Goes on by itself", "isDefault": true})
        );
    }

    #[test]
    fn no_model_option_answers_the_group_and_no_rows() {
        let mut cache = probed();
        cache.absorb_session(&json!({"configOptions": []}));
        let m = models(&entry(), Some(&cache));
        assert_eq!(
            m,
            json!({"providers": [{"id": "acp-antigravity", "display_name": "Antigravity"}], "models": []})
        );
        assert_eq!(
            describe(&entry(), Some(&cache))["capabilities"]["model"],
            false
        );
        assert_eq!(
            models(&entry(), None),
            json!({"providers": [{"id": "acp-antigravity", "display_name": "Antigravity"}], "models": []})
        );
    }

    #[test]
    fn commands_answer_the_agents_last_list_without_slashes() {
        assert_eq!(commands(None), json!({"commands": []}));
        let mut cache = probed();
        assert_eq!(commands(Some(&cache)), json!({"commands": []}));
        cache.absorb_update(&json!({"sessionUpdate": "available_commands_update", "availableCommands": [
            {"name": "review", "description": "Review the changes", "input": null},
            {"name": "/init", "description": "Write AGENTS.md", "input": {"hint": "what to cover"}},
            {"name": "", "description": "no name"},
            {"description": "no name either"},
            {"name": "bare"},
        ]}));
        assert_eq!(
            commands(Some(&cache)),
            json!({"commands": [
                {"name": "review", "description": "Review the changes"},
                {"name": "init", "description": "Write AGENTS.md", "input_hint": "what to cover"},
                {"name": "bare", "description": ""},
            ]})
        );
    }
}
