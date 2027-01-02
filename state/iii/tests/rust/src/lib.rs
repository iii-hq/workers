//! What the tests of the Rust worker use of it, over the worker in iii: `boot::start` starts the built program
//! (`III_STATE_IN_III`, `../../build/state` by default) on the engine of the client, with a configuration entry of its own.

pub use real::{adapters, config, entries, functions, on_changed};

pub mod boot {
    use std::process::Stdio;
    use std::sync::Arc;
    use std::time::Duration;

    use iii_sdk::{CallRequest, IIIClient};
    use serde_json::{Value, json};
    use tokio::process::{Child, Command};
    use tokio::sync::{Mutex, RwLock};

    use real::{config::StateConfig, functions::ConfigCell};

    pub type ApplyLock = Arc<Mutex<()>>;

    /// What `observe_config_changes_of` needs to hand a change on.
    pub struct Ctx {
        pub(crate) entry: String,
        pub(crate) cell: ConfigCell,
    }
    pub struct BootHandle {
        pub ctx: Arc<Ctx>,
        pub config: ConfigCell,
        pub apply_lock: ApplyLock,
        process: Mutex<Child>,
    }

    pub(crate) async fn call(iii: &IIIClient, id: &str, payload: Value) -> Result<Value, String> {
        let request = CallRequest { function_id: id.into(), payload, action: None, timeout_ms: Some(5000) };
        iii.call(request).await.map_err(|e| e.to_string())
    }

    pub async fn start(iii: Arc<IIIClient>, config: StateConfig) -> anyhow::Result<BootHandle> {
        let entry = format!("iii-state-{}", uuid::Uuid::new_v4());
        let mut value = serde_json::to_value(&config)?;
        if let Value::Object(v) = &mut value { v.retain(|_, v| !v.is_null()) }
        let schema = StateConfig::json_schema();
        let ensure = json!({"id": entry, "name": "State", "description": "A store of the tests.", "schema": schema, "initial_value": value});
        call(&iii, "configuration::ensure", ensure).await.map_err(anyhow::Error::msg)?;
        let bin = std::env::var("III_STATE_IN_III").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/state").into());
        let url = std::env::var("III_ENGINE_WS_URL")?;
        let mut process = Command::new(bin).env("III_URL", url).env("III_CONFIG_NAME", &entry).stdin(Stdio::null()).kill_on_drop(true).spawn()?;
        for _ in 0..1000 {
            if let Some(status) = process.try_wait()? { anyhow::bail!("the worker ended: {status}") }
            if call(&iii, "state::scopes", json!({})).await.is_ok() {
                let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(config)));
                let ctx = Arc::new(Ctx { entry, cell: cell.clone() });
                return Ok(BootHandle { ctx, config: cell, apply_lock: Default::default(), process: Mutex::new(process) });
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        anyhow::bail!("the worker does not answer")
    }
    impl BootHandle {
        pub async fn shutdown(&self) {
            let mut process = self.process.lock().await;
            if let Some(pid) = process.id() {
                let _ = Command::new("kill").arg(pid.to_string()).status().await;
                let _ = process.wait().await;
            }
        }
    }
}

pub mod configuration {
    use std::sync::Arc;
    use std::time::Duration;

    use iii_sdk::errors::Error;
    use iii_sdk::{Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
    use real::config::StateConfig;
    pub use real::configuration::{fetch_config_from, register_config_as};
    use serde_json::{Value, json};

    use crate::boot::{ApplyLock, Ctx, call};

    /// Hands each change of `id` on to the entry of the running program, and says so in the cell when it is there.
    pub fn observe_config_changes_of(iii: &Arc<IIIClient>, ctx: Arc<Ctx>, lock: ApplyLock, id: &str) -> ObserverHandle {
        let (client, entry) = (iii.clone(), id.to_string());
        iii.register_function(
            "state::on-config-change-of-the-test",
            RegisterFunction::new_async(move |_: Value| {
                let (iii, entry, ctx, lock) = (client.clone(), entry.clone(), ctx.clone(), lock.clone());
                async move {
                    let _one = lock.lock().await;
                    let now = call(&iii, "configuration::get", json!({"id": entry})).await.map_err(Error::Handler)?;
                    let value = now.get("value").cloned().unwrap_or(json!({}));
                    call(&iii, "configuration::set", json!({"id": ctx.entry, "value": value})).await.map_err(Error::Handler)?;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    *ctx.cell.write().await = Arc::new(StateConfig::from_json(&value).map_err(Error::Handler)?);
                    Ok::<Value, Error>(json!({}))
                }
            }),
        );
        let of = json!({"input.id": {"$eq": id}, "input.event_type": {"$eq": "configuration:updated"}});
        iii.observe(Source::function("configuration::on-updated").filters(of).capture([Capture::Output]), "state::on-config-change-of-the-test")
    }
}
