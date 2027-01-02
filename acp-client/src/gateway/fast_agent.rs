//! fast-agent exposes agent cards as ACP modes, without a separate model
//! option. Bind each card to one overlay and check its mode before prompting.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

use super::profile::{Access, Env, Kind, Pinned, program};
use super::{Model, Speaks, WORD, files};

pub(super) static START: Pinned = Pinned {
    kind: &Kind {
        name: "fast-agent",
        matches: |entry| program(entry, "fast-agent-acp") && entry.args == ["-x"],
        prepare,
        launch,
        provider: None,
        temporary_probe: true,
        check_efforts: false,
        mode_env: None,
        access: Access::Full,
        per_chat: true,
        gemini: false,
        acp_id: alias,
    },
    args: |home, id| {
        vec![
            "--home".into(),
            home.into(),
            "--config-path".into(),
            format!("{home}/fastagent.config.yaml"),
            "--card".into(),
            format!("{home}/gateway-cards"),
            "--model".into(),
            id.into(),
        ]
    },
    by_mode: true,
};

fn alias(model: &Model) -> String {
    format!("iii-{:x}", Sha256::digest(model.id.as_bytes()))
}

fn launch(env: &mut Env, home: String, _: &Model, _: &str) {
    env.insert("FAST_AGENT_HOME".into(), home);
    env.insert("OTEL_SDK_DISABLED".into(), "true".into());
}

fn provider(api: Speaks) -> &'static str {
    match api {
        Speaks::Chat => "generic",
        Speaks::Responses => "openresponses",
        Speaks::Messages => "anthropic",
    }
}

// Overlay names are parsed as model specifications. Skip IDs which would
// be reinterpreted as a provider prefix, query or other selection syntax.
fn supported(m: &Model) -> bool {
    let prefix = provider(m.speaks);
    m.room().is_some_and(|v| v > 0)
        && !m.id.is_empty()
        && m.id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._/".contains(c))
        && !m
            .id
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(['.', '/']))
}

fn overlay(m: &Model, url: &str) -> Value {
    let tokens: &[&str] = if m.sees {
        &["text/plain", "image/jpeg", "image/png", "image/webp"]
    } else {
        &["text/plain"]
    };
    let base = if m.speaks == Speaks::Messages {
        url.to_owned()
    } else {
        format!("{url}/v1")
    };
    json!({
        "name":alias(m), "provider":provider(m.speaks), "model":m.id,
        "connection":{"base_url":base,"auth":"env","api_key_env":WORD,"isolate_origin_headers":true},
        "defaults":{"max_tokens":m.room()},
        "metadata":{"context_window":m.window,"max_output_tokens":m.room(),
            "tokenizes":tokens,"reasoning_effort_spec":false}
    })
}

fn write(home: &Path, env: &Env, url: &str, rows: &[Model]) -> std::io::Result<()> {
    files::directory(home, env.get("FAST_AGENT_HOME").map(Path::new))?;
    let overlays = home.join("model-overlays");
    let cards = home.join("gateway-cards");
    for dir in [&overlays, &cards] {
        files::remove(dir)?;
        files::directory(dir, None)?;
    }
    files::remove(&home.join("model-overlays.secrets.yaml"))?;
    let config = json!({
        "otel":null, "ptc":{"enabled":false},
        "shell_execution":{"tool_profile":"minimal_process"}
    });
    files::replace(home, "fastagent.config.yaml", &serde_json::to_vec(&config)?)?;
    for (i, m) in rows.iter().enumerate() {
        let name = alias(m);
        let file = format!("{name}.yaml");
        let card = json!({"name":name,"model":name,"default":i==0,"shell":true});
        files::replace(&overlays, &file, &serde_json::to_vec(&overlay(m, url))?)?;
        files::replace(&cards, &file, &serde_json::to_vec(&card)?)?;
    }
    Ok(())
}

fn prepare(home: &Path, env: &Env, url: &str, models: &[Model]) -> Result<Vec<Model>, String> {
    let mut rows: Vec<_> = models.iter().filter(|m| supported(m)).cloned().collect();
    for m in &mut rows {
        m.efforts.clear();
        m.usual = None;
    }
    write(home, env, url, &rows).map_err(|e| e.to_string())?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::super::profile::{Fixed, example};
    use super::*;
    use crate::cache::AgentCache;
    #[test]
    fn a_card_selects_one_overlay_and_a_removed_model_disappears() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path();
        let url = "http://127.0.0.1:9";
        let first = example();
        let second = Model {
            id: "other".into(),
            speaks: Speaks::Responses,
            ..example()
        };
        assert_ne!(
            START.kind.fingerprint("entry", &first.id),
            START.kind.fingerprint("entry", &second.id)
        );
        let env = Env::from([(WORD.into(), "for-one-process".into())]);
        let rows = prepare(home, &env, url, &[first.clone(), second.clone()]).unwrap();
        assert!(rows[0].efforts.is_empty());
        let read = |dir: &str, m: &Model| -> Value {
            let file = home.join(dir).join(format!("{}.yaml", alias(m)));
            let text = std::fs::read_to_string(file).unwrap();
            assert!(!text.contains("for-one-process"));
            serde_json::from_str(&text).unwrap()
        };
        let card = read("gateway-cards", &first);
        let model = read("model-overlays", &first);
        assert_eq!(card["model"], model["name"]);
        assert_eq!(model["model"], first.id);
        assert_eq!(model["connection"]["api_key_env"], WORD);
        assert_eq!(model["metadata"]["tokenizes"][2], "image/png");
        assert_eq!(card["default"], true);
        assert_eq!(read("gateway-cards", &second)["default"], false);
        let mut cache = AgentCache::new("");
        let fixed = Fixed {
            args: vec![],
            acp_id: alias(&first),
            by_mode: true,
        };
        cache.absorb_session(&json!({"modes":{"availableModes":[{"id":alias(&first),"name":"First"}],"currentModeId":alias(&first)}}));
        assert!(fixed.confirmed(&cache));
        prepare(home, &env, url, std::slice::from_ref(&second)).unwrap();
        assert_eq!(read("gateway-cards", &second)["default"], true);
        assert!(
            !home
                .join("model-overlays")
                .join(format!("{}.yaml", alias(&first)))
                .exists()
        );
    }
}
