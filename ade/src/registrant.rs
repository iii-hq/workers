//! Whose a page or a file is, as the engine knows it. Asked when there is a
//! list of allowed workers; no answer is an error, and what is asked for then
//! isn't loaded.

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

/// The ADE worker's name, when whoever started it gave it no other.
pub const OWN_NAME: &str = "ade";

/// The connection of what the engine registers itself.
const ENGINE_OWNED: &str = "00000000-0000-0000-0000-000000000000";

const ATTEMPTS: u32 = 2;
const TIMEOUT_MS: u64 = 3_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registrant {
    pub name: String,
    pub version: Option<String>,
    /// This ADE worker itself.
    pub own: bool,
    /// Which namespace it is in, when that isn't the ADE's. The engine keeps a
    /// name to one worker only within a namespace.
    pub elsewhere: Option<String>,
}

/// The worker behind an observer of a page at `path`.
pub async fn of_observer(
    iii: &IIIClient,
    observer_id: &str,
    path: &str,
) -> Result<Registrant, String> {
    let observer = ask(iii, "engine::observers::get", json!({ "id": observer_id })).await?;
    let connection = observer["worker"]["worker_id"].as_str().unwrap_or_default();
    if connection == ENGINE_OWNED {
        // One of the workers built into the engine, which share its connection.
        // The engine takes none of these from outside, so the path tells which.
        return Ok(Registrant {
            name: path.split('/').next().unwrap_or(path).to_string(),
            version: None,
            own: false,
            elsewhere: None,
        });
    }
    // By connection: a name can stand there more than once.
    connected(iii, |worker| worker["id"] == connection).await
}

/// The worker a call of `function_id` reaches, and the namespace it is in.
pub async fn of_function(
    iii: &IIIClient,
    function_id: &str,
) -> Result<(Registrant, String), String> {
    const INFO: &str = "engine::functions::info";
    let here = json!({ "function_id": function_id, "namespace": own_namespace(iii) });
    let info = match ask(iii, INFO, here).await {
        Ok(info) => info,
        Err(_) => ask(iii, INFO, json!({ "function_id": function_id })).await?,
    };
    let namespace = info["namespace"]
        .as_str()
        .ok_or("the engine did not say where it is")?;
    let worker = connected(iii, |worker| {
        worker["namespace"] == namespace && worker["name"] == info["worker_name"]
    })
    .await?;
    Ok((worker, namespace.to_string()))
}

async fn connected(iii: &IIIClient, which: impl Fn(&Value) -> bool) -> Result<Registrant, String> {
    let listed = ask(iii, "engine::workers::list", json!({})).await?;
    let worker = listed["workers"]
        .as_array()
        .and_then(|workers| workers.iter().find(|worker| which(worker)))
        .ok_or("the engine doesn't list its worker")?;
    let name = worker["name"].as_str().ok_or("its worker has no name")?;
    let at = worker["namespace"].as_str().unwrap_or_default();
    let here = own_namespace(iii);
    Ok(Registrant {
        name: name.to_string(),
        version: worker["version"].as_str().map(str::to_string),
        own: name == own_name() && at == here,
        elsewhere: (at != here)
            .then(|| format!("is in the namespace '{at}', and this ADE is in '{here}'")),
    })
}

fn own_namespace(iii: &IIIClient) -> String {
    iii.namespace().unwrap_or_else(|| "default".to_string())
}

/// As the SDK registers this worker.
fn own_name() -> String {
    std::env::var("III_WORKER_NAME")
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| OWN_NAME.to_string())
}

async fn ask(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, String> {
    let mut last = String::new();
    for _ in 0..ATTEMPTS {
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload: payload.clone(),
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        };
        match iii.call(request).await {
            Ok(answer) => return Ok(answer),
            Err(error) => last = error.to_string(),
        }
    }
    Err(format!("the engine did not say whose it is: {last}"))
}
