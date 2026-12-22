//! The router advertises models, the secrets worker stores key material, and
//! the router configuration holds only its vault reference, as in the ADE.
use super::{Catalog, recipe};
use crate::engine::Engine;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::time::Duration;

fn rows<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    value[key]
        .as_array()
        .with_context(|| format!("Missing {key} in engine response"))
}

pub(super) async fn catalog(engine: &Engine) -> Result<Catalog> {
    let (models, providers, workers) = tokio::join!(
        engine.call("router::models::list", json!({})),
        engine.call("router::provider::list", json!({})),
        engine.call_with_timeout("engine::workers::list", json!({}), 2_000)
    );
    let models = models?;
    let providers = providers?;
    let mut catalog = Catalog {
        models: rows(&models, "models")?
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect::<Result<_, _>>()?,
        providers: rows(&providers, "providers")?
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect::<Result<_, _>>()?,
    };
    // A disconnected provider can leave a cached declaration in the router.
    if let Ok(workers) = workers
        && let Some(list) = workers["workers"].as_array()
    {
        let names: Vec<_> = list.iter().filter_map(|w| w["name"].as_str()).collect();
        if !names.is_empty() {
            for p in &mut catalog.providers {
                if recipe(&p.id).is_some()
                    && !names.contains(&format!("provider-{}", p.id).as_str())
                {
                    p.available = false;
                }
            }
        }
    }
    Ok(catalog)
}

pub(super) async fn signed_in(engine: &Engine) -> Vec<String> {
    // ADE is optional. Only keep the public identifiers, never credential paths.
    let Ok(scan) = engine
        .call_with_timeout("ade::onboarding::scan", json!({}), 2_000)
        .await
    else {
        return vec![];
    };
    scan["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["signed_in"] == true)
        .filter_map(|t| {
            t["provider_worker"]
                .as_str()?
                .strip_prefix("provider-")
                .map(str::to_owned)
        })
        .collect()
}

/// What one worker needs from the Compose project before it can register.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Not declared: `compose::add` declares and starts it.
    Add,
    /// Declared but not running. `compose::add` leaves a declared container
    /// as it is, so only `compose::up` brings it back.
    Start,
    /// Declared and running, or on its way up: nothing to ask Compose.
    Running,
}

fn step(project: &Value, worker: &str) -> Step {
    let declared = project["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["container"] == worker);
    match declared.map(|c| c["state"].as_str()) {
        None => Step::Add,
        Some(Some("starting" | "ready" | "restarting")) => Step::Running,
        Some(_) => Step::Start,
    }
}

async fn add_workers(engine: &Engine, workers: &[String]) -> Result<()> {
    let list = engine
        .call("compose::list", json!({}))
        .await
        .context("Could not read the Compose project")?;
    let projects = rows(&list, "projects")?;
    let owners: Vec<_> = projects
        .iter()
        .filter(|p| {
            p["containers"]
                .as_array()
                .is_some_and(|cs| cs.iter().any(|c| c["container"] == "llm-router"))
        })
        .collect();
    let project = match owners.as_slice() {
        [p] => *p,
        [] if projects.len() == 1 => &projects[0],
        _ => bail!(
            "Could not identify the Compose project for llm-router. Add {} to that project and retry.",
            workers.join(", ")
        ),
    };
    let file = project["file"]
        .as_str()
        .context("Compose did not report a project file")?;
    let (mut missing, mut stopped) = (Vec::new(), Vec::new());
    for worker in workers {
        match step(project, worker) {
            Step::Add => missing.push(worker.clone()),
            Step::Start => stopped.push(worker.as_str()),
            Step::Running => {}
        }
    }
    if !missing.is_empty() {
        compose_add(engine, file, &missing).await?;
    }
    for container in stopped {
        let started = engine
            .call_with_timeout(
                "compose::up",
                json!({"file":file,"container":container}),
                300_000,
            )
            .await
            .with_context(|| format!("Could not start {container} in the Compose project"))?;
        ensure!(
            started["status"] != "failed",
            "Compose could not start {container}. Check the project's Compose logs."
        );
    }
    Ok(())
}

async fn compose_add(engine: &Engine, file: &str, workers: &[String]) -> Result<()> {
    let worker = workers.join(", ");
    let accepted = engine
        .call_with_timeout(
            "compose::add",
            json!({"file":file,"workers":workers}),
            300_000,
        )
        .await
        .context("Could not add the provider to the Compose project")?;
    if let Some(operation) = accepted["operation_id"].as_str() {
        loop {
            let op = engine
                .call("compose::operation", json!({"operation_id":operation}))
                .await?;
            match op["status"].as_str() {
                Some("succeeded") => break,
                Some("failed" | "cancelled") => {
                    bail!("Compose could not start {worker}. Check the project's Compose logs.")
                }
                _ => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    }
    Ok(())
}

fn router_id(list: &Value) -> Result<&str> {
    let mut ids = rows(list, "configurations")?
        .iter()
        .filter(|c| {
            c["id"] == "llm-router"
                || c.pointer("/metadata/ui_form")
                    .is_some_and(|v| v == "llm-router")
        })
        .filter_map(|c| c["id"].as_str());
    let id = ids.next().context("The router configuration is missing")?;
    ensure!(
        ids.next().is_none(),
        "Multiple routers are configured. Choose the router in ADE Settings."
    );
    Ok(id)
}

fn set_reference(config: &mut Value, id: &str, name: &str) -> Result<()> {
    let mut node = config;
    for key in ["providers", id] {
        if node.is_null() {
            *node = json!({});
        }
        node = node
            .as_object_mut()
            .context("Invalid router configuration")?
            .entry(key)
            .or_insert(Value::Null);
    }
    if node.is_null() {
        *node = json!({});
    }
    node.as_object_mut()
        .context("Invalid provider configuration")?
        .insert("api_key".into(), json!(format!("secret://{name}")));
    Ok(())
}

const ROUTER: &str = "llm-router";

fn consumers_of(meta: &Value) -> Result<Vec<String>> {
    serde_json::from_value(meta["consumers"].clone()).context("Could not read the key access")
}

/// `current` plus the router, nobody else added or removed: the list to
/// write, or `None` when the router can already read the key.
fn with_router(current: &[String]) -> Option<Vec<String>> {
    if current.iter().any(|c| c == ROUTER) {
        return None;
    }
    let mut next = current.to_vec();
    next.push(ROUTER.into());
    Some(next)
}

/// A change to a secret, made for the person at this terminal: it carries the
/// secrets worker's manager token, when that worker has one.
async fn change_secret(engine: &Engine, id: &str, mut payload: Value) -> Result<Value> {
    if let Ok(status) = engine.call(iii_secrets_manager::STATUS_FN, json!({})).await {
        iii_secrets_manager::attach(&mut payload, &status);
    }
    engine.call(id, payload).await
}

/// Lets the router read the key. The secrets worker has no merge or
/// compare-and-swap for an allowlist a foreign caller changes, so the write
/// replaces the list read just before it: a change landing between that read
/// and the write is still lost, and cannot be seen. A change landing after
/// the write is seen by the read back, and the grant is written once more on
/// top of the list now in force.
async fn allow_router(engine: &Engine, name: &str, mut current: Vec<String>) -> Result<()> {
    for _ in 0..2 {
        let Some(next) = with_router(&current) else {
            return Ok(());
        };
        change_secret(
            engine,
            "secrets::access",
            json!({"name":name,"consumers":next}),
        )
        .await
        .map_err(|_| {
            anyhow!(
                "Could not let the router read the API key. Check the secrets worker and retry."
            )
        })?;
        let meta = engine
            .call("secrets::get", json!({"name":name}))
            .await
            .map_err(|_| {
                anyhow!("Could not read the key access back. Check the secrets worker.")
            })?;
        current = consumers_of(&meta)?;
    }
    ensure!(
        with_router(&current).is_none(),
        "The key's access changed while it was being updated. Retry in a moment."
    );
    Ok(())
}

/// The router configuration is rewritten at most this many times when
/// someone else keeps changing it.
const CONFIG_WRITES: usize = 3;

/// One write of the router configuration: `value` was built on `base`, the
/// snapshot read before it.
struct Write {
    base: Value,
    value: Value,
}

impl Write {
    fn new(base: Value, provider: &str, name: &str) -> Result<Self> {
        let mut value = base.clone();
        set_reference(&mut value, provider, name)?;
        Ok(Self { base, value })
    }

    /// `configuration::set` hands back the value it replaced, atomically with
    /// the write. When that is not the snapshot this write was built on, the
    /// configuration changed in between and the write has just replaced that
    /// change (reading again would only return this write). The next write
    /// puts the selected provider's reference on top of the replaced value
    /// and nothing else of ours. `None` when only the snapshot was replaced,
    /// or the answer carries no previous value to compare.
    fn rebase(self, replaced: &Value, provider: &str, name: &str) -> Result<Option<Self>> {
        if replaced.is_null() || *replaced == self.base {
            return Ok(None);
        }
        let mut value = replaced.clone();
        set_reference(&mut value, provider, name)?;
        Ok(Some(Self {
            base: self.value,
            value,
        }))
    }
}

async fn save_key(engine: &Engine, provider: &str, name: &str, value: &str) -> Result<()> {
    let list = engine.call("configuration::list", json!({})).await?;
    let router = router_id(&list)?;
    // No `consumers` on purpose: the secrets worker keeps the allowlist in
    // force under its own lock when it rotates a value (`[]` for a new
    // secret), so a rotation cannot bring back a list read earlier. Its
    // answer carries that list.
    let stored = change_secret(
        engine,
        "secrets::set",
        json!({"name":name,"value":value.trim()}),
    )
    .await
    .map_err(|_| anyhow!("Could not store the API key. Check the secrets worker and retry."))?;
    allow_router(engine, name, consumers_of(&stored)?).await?;
    let current = engine
        .call("configuration::get", json!({"id":router,"raw":true}))
        .await?;
    let base = current
        .get("value")
        .cloned()
        .context("The router did not return its configuration")?;
    if base
        .get("providers")
        .and_then(|v| v.get(provider))
        .and_then(|v| v.get("api_key"))
        == Some(&json!(format!("secret://{name}")))
    {
        return Ok(());
    }
    let mut write = Write::new(base, provider, name)?;
    for _ in 0..CONFIG_WRITES {
        let saved = engine
            .call(
                "configuration::set",
                json!({"id":router,"value":write.value}),
            )
            .await
            .map_err(|_| {
                anyhow!("The key was stored, but the router could not save its reference.")
            })?;
        match write.rebase(&saved["old_value"], provider, name)? {
            None => return Ok(()),
            Some(next) => write = next,
        }
    }
    bail!(
        "The key was stored, but the router configuration kept changing and a change made at the same time may have been overwritten. Check the router settings and retry."
    )
}

pub(super) async fn install(engine: &Engine, id: &str) -> Result<Catalog> {
    ensure!(recipe(id).is_some(), "Unknown provider worker");
    tokio::time::timeout(
        Duration::from_secs(300),
        add_workers(engine, &[format!("provider-{id}")]),
    )
    .await
    .context("The workers are still starting. Check Compose and retry.")??;
    tokio::time::timeout(Duration::from_secs(45), async {
        loop {
            if let Ok(catalog) = catalog(engine).await
                && catalog.provider(id).is_some_and(|p| p.available)
            {
                return catalog;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
    .await
    .with_context(|| {
        format!("Compose added provider-{id}, but it has not registered with the router yet.")
    })
}

pub(super) async fn connect(
    engine: &Engine,
    id: &str,
    key: Option<(String, String)>,
) -> Result<Catalog> {
    let keyed = key.is_some();
    if let Some((name, value)) = key {
        // A previously installed provider can belong to an older project without a vault.
        if engine
            .call_with_timeout("secrets::status", json!({}), 2_000)
            .await
            .is_err()
        {
            let registered = engine.call("engine::workers::list", json!({})).await?;
            if !rows(&registered, "workers")?
                .iter()
                .any(|w| w["name"] == "secrets")
            {
                tokio::time::timeout(
                    Duration::from_secs(300),
                    add_workers(engine, &["secrets".into()]),
                )
                .await
                .context("The secrets worker is still starting. Check Compose and retry.")??;
            }
            tokio::time::timeout(Duration::from_secs(30), async {
                while engine
                    .call_with_timeout("secrets::status", json!({}), 2_000)
                    .await
                    .is_err()
                {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            })
            .await
            .context("The secrets worker has not opened its vault. Check Compose and retry.")?;
        }
        save_key(engine, id, &name, &value).await?;
    }
    let guidance = match id {
        "claude-code" => "Sign in to Claude Code on the engine host, then retry.",
        "llamacpp" => "Start llama-server on the engine host or set its API URL, then retry.",
        "openai-codex" => "Run codex login on the engine host, then retry.",
        _ if keyed => "Check the API key and its model access, then retry.",
        _ => "Check the provider configuration and retry.",
    };
    let wait = async {
        let mut refreshed = false;
        loop {
            let catalog = catalog(engine).await?;
            if let Some(p) = catalog.provider(id)
                && p.available
                && (!keyed || p.configured)
            {
                if !refreshed {
                    let result = engine
                        .call(&format!("provider::{id}::refresh_models"), json!({}))
                        .await;
                    ensure!(
                        result.is_ok_and(|r| r["count"].as_u64().is_some_and(|n| n > 0)),
                        "Could not refresh the provider's chat models. {guidance}"
                    );
                    refreshed = true;
                } else if catalog.usable(p) {
                    return Ok(catalog);
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(45), wait)
        .await
        .map_err(|_| anyhow!("No chat models are available yet. {guidance}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_reference_changes_only_the_selected_provider() {
        let mut config = json!({"providers":{"alpha":{"api_url":"local"},"other":{"api_key":"env://OTHER"}},"routing":{"retries":3}});
        set_reference(&mut config, "alpha", "KEY").unwrap();
        assert_eq!(
            config,
            json!({"providers":{"alpha":{"api_url":"local","api_key":"secret://KEY"},"other":{"api_key":"env://OTHER"}},"routing":{"retries":3}})
        );
        assert!(set_reference(&mut json!({"providers":[]}), "alpha", "KEY").is_err());
    }

    fn project(states: &[(&str, &str)]) -> Value {
        let containers: Vec<_> = states
            .iter()
            .map(|(container, state)| json!({"container":container,"state":state}))
            .collect();
        json!({"file":"worker-compose.yaml","containers":containers})
    }

    #[test]
    fn declared_but_stopped_worker_is_started_not_added_again() {
        let project = project(&[("provider-openai", "stopped"), ("provider-xai", "failed")]);
        assert_eq!(step(&project, "provider-openai"), Step::Start);
        assert_eq!(step(&project, "provider-xai"), Step::Start);
    }

    #[test]
    fn undeclared_worker_is_added() {
        let project = project(&[("llm-router", "ready")]);
        assert_eq!(step(&project, "provider-openai"), Step::Add);
        assert_eq!(step(&json!({}), "provider-openai"), Step::Add);
    }

    #[test]
    fn declared_and_running_worker_needs_neither() {
        let project = project(&[
            ("provider-openai", "ready"),
            ("provider-xai", "starting"),
            ("provider-zai", "restarting"),
        ]);
        for worker in ["provider-openai", "provider-xai", "provider-zai"] {
            assert_eq!(step(&project, worker), Step::Running);
        }
    }

    /// The configuration worker's `set`: stores `value`, answers what it replaced.
    fn put(stored: &mut Value, value: &Value) -> Value {
        std::mem::replace(stored, value.clone())
    }

    #[test]
    fn two_providers_connected_from_one_snapshot_both_end_up_referenced() {
        let snapshot =
            json!({"providers":{"other":{"api_key":"env://OTHER"}},"routing":{"retries":3}});
        let mut stored = snapshot.clone();
        let alpha = Write::new(snapshot.clone(), "alpha", "A_KEY").unwrap();
        let beta = Write::new(snapshot, "beta", "B_KEY").unwrap();

        let replaced = put(&mut stored, &alpha.value);
        assert!(alpha.rebase(&replaced, "alpha", "A_KEY").unwrap().is_none());

        // Built on the same snapshot, beta has just replaced alpha's write.
        let replaced = put(&mut stored, &beta.value);
        let beta = beta.rebase(&replaced, "beta", "B_KEY").unwrap().unwrap();
        let replaced = put(&mut stored, &beta.value);
        assert!(beta.rebase(&replaced, "beta", "B_KEY").unwrap().is_none());

        assert_eq!(
            stored,
            json!({"providers":{
                "other":{"api_key":"env://OTHER"},
                "alpha":{"api_key":"secret://A_KEY"},
                "beta":{"api_key":"secret://B_KEY"}
            },"routing":{"retries":3}})
        );
    }

    #[test]
    fn rebase_changes_only_the_selected_provider_of_the_replaced_value() {
        let write = Write::new(json!({"providers":{}}), "alpha", "KEY").unwrap();
        let replaced = json!({"providers":{},"routing":{"retries":5}});
        let next = write.rebase(&replaced, "alpha", "KEY").unwrap().unwrap();
        assert_eq!(
            next.value,
            json!({"providers":{"alpha":{"api_key":"secret://KEY"}},"routing":{"retries":5}})
        );
    }

    #[test]
    fn write_is_final_when_the_replaced_value_is_the_snapshot_or_unknown() {
        let snapshot = json!({"providers":{}});
        let write = Write::new(snapshot.clone(), "alpha", "KEY").unwrap();
        assert!(write.rebase(&snapshot, "alpha", "KEY").unwrap().is_none());
        let write = Write::new(snapshot, "alpha", "KEY").unwrap();
        assert!(
            write
                .rebase(&Value::Null, "alpha", "KEY")
                .unwrap()
                .is_none()
        );
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn router_grant_keeps_the_current_consumers_and_adds_only_the_router() {
        assert_eq!(
            with_router(&names(&["b", "a"])),
            Some(names(&["b", "a", "llm-router"]))
        );
        assert_eq!(with_router(&[]), Some(names(&["llm-router"])));
    }

    #[test]
    fn router_grant_is_skipped_when_the_router_already_reads_the_key() {
        assert_eq!(with_router(&names(&["a", "llm-router"])), None);
    }

    #[test]
    fn key_access_is_read_from_the_secret_metadata() {
        let meta = json!({"name":"KEY","consumers":["a","llm-router"]});
        assert_eq!(consumers_of(&meta).unwrap(), names(&["a", "llm-router"]));
        assert!(consumers_of(&json!(null)).is_err());
    }

    #[test]
    fn renamed_router_is_supported_and_ambiguous_router_is_rejected() {
        let listing =
            json!({"configurations":[{"id":"named","metadata":{"ui_form":"llm-router"}}]});
        assert_eq!(router_id(&listing).unwrap(), "named");
        let ambiguous = json!({"configurations":[{"id":"llm-router"},{"id":"named","metadata":{"ui_form":"llm-router"}}]});
        assert!(router_id(&ambiguous).is_err());
    }
}
