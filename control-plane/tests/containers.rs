//! The containers outside iii (ARCHITECTURE-empresa 4.1.4, D79) against a live
//! engine, with a stand-in `system` worker that registers
//! `system::containers::list`, `stop` and `restart`: the rows, the dispatch of
//! stop and restart to those functions, and what is left out.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use iii_sdk::{Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};

const WEB: &str = "aaaaaaaaaaaa1111111111111111111111111111111111111111111111111111";
const DB: &str = "bbbbbbbbbbbb2222222222222222222222222222222222222222222222222222";
const OLD: &str = "cccccccccccc3333333333333333333333333333333333333333333333333333";
const OWN: &str = "dddddddddddd4444444444444444444444444444444444444444444444444444";

fn container(id: &str, name: &str, state: &str, labels: Value) -> Value {
    json!({
        "id": id, "name": name, "image": "nginx:1", "state": state, "labels": labels,
        "cpu_percent": 2.5, "rss_bytes": 1048576,
        "ports": [{ "private_port": 80, "public_port": 8080, "protocol": "tcp" }],
    })
}

/// What the stand-in `system` holds and was asked.
#[derive(Default)]
struct Docker {
    containers: Vec<Value>,
    calls: Vec<String>,
}

fn set_state(docker: &mut Docker, id: &str, state: &str) -> Result<Value, Error> {
    let found = docker
        .containers
        .iter_mut()
        .find(|c| c["id"] == id)
        .ok_or_else(|| Error::Handler("not_found".into()))?;
    found["state"] = json!(state);
    Ok(json!({ "ok": true }))
}

fn fake_system(client: &Arc<IIIClient>, docker: &Arc<Mutex<Docker>>) {
    // The control plane's tick asks for usage first; an empty machine will do.
    client.register_function(
        "system::processes::usage",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({
                "sampled_at": 1, "machine": { "memory_used": 1, "memory_total": 1000 },
                "samples": [], "listeners": [], "top": [],
            }))
        }),
    );
    let on_list = docker.clone();
    client.register_function(
        "system::containers::list",
        RegisterFunction::new(move |_: Value| {
            let docker = on_list.lock().unwrap();
            Ok::<_, Error>(json!({ "supported": true, "containers": docker.containers }))
        }),
    );
    for (function, state) in [
        ("system::containers::stop", "exited"),
        ("system::containers::restart", "running"),
    ] {
        let on_call = docker.clone();
        client.register_function(
            function,
            RegisterFunction::new(move |request: Value| {
                let id = request["id"].as_str().unwrap_or_default().to_owned();
                let mut docker = on_call.lock().unwrap();
                docker.calls.push(format!("{function}:{id}"));
                set_state(&mut docker, &id, state)
            }),
        );
    }
}

async fn rows(caller: &IIIClient) -> Vec<Value> {
    call(
        caller,
        "control-plane::activities::list",
        json!({ "filter": { "provider": "containers", "state": "all" }, "limit": 500 }),
    )
    .await
    .unwrap()["activities"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

async fn row(caller: &IIIClient, name: &str) -> Option<Value> {
    let found = rows(caller).await.into_iter().find(|a| a["name"] == name)?;
    call(
        caller,
        "control-plane::activities::get",
        json!({ "activity_id": found["id"] }),
    )
    .await
    .ok()
    .map(|got| got["activity"].clone())
}

async fn act(caller: &IIIClient, action: &str, id: &Value, key: &str) -> Value {
    let preview = call(
        caller,
        "control-plane::commands::preview",
        json!({ "action": action, "target": { "activity_id": id } }),
    )
    .await
    .unwrap();
    call(
        caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": key }),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn containers_outside_iii_show_stop_and_restart_through_the_system_worker() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let system = connect(&engine.url, "system-fake").await;
    let docker = Arc::new(Mutex::new(Docker {
        containers: vec![
            container(
                WEB,
                "web",
                "running",
                json!({
                    "com.docker.compose.project": "shop",
                    "com.docker.compose.project.working_dir": "/work/app/shop",
                }),
            ),
            container(DB, "db", "running", json!({})),
            // Stopped before the control plane ever saw it: not news.
            container(OLD, "old", "exited", json!({})),
            // iii's own container: not outside iii.
            container(
                OWN,
                "own",
                "running",
                json!({ "dev.iii.worker": "iii-cloud" }),
            ),
        ],
        calls: vec![],
    }));
    fake_system(&system, &docker);
    let harness = connect(&engine.url, "harness-fake").await;
    harness.register_function(
        "harness::projects::list",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "projects": [
                { "id": "p1", "name": "My-App", "folders": ["/work/app"] },
            ]}))
        }),
    );
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;

    // 1. The rows: outside containers only, with what the Console reads.
    let web = until(60, || row(&caller, "web")).await.expect("web shows");
    let names: Vec<String> = rows(&caller)
        .await
        .iter()
        .map(|a| a["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(names.contains(&"db".to_owned()), "{names:?}");
    assert!(!names.contains(&"old".to_owned()), "{names:?}");
    assert!(!names.contains(&"own".to_owned()), "{names:?}");
    // D-48: the list carries what the Console groups and names them by.
    let listed = rows(&caller).await;
    let web_row = listed.iter().find(|a| a["name"] == "web").unwrap();
    assert_eq!(
        web_row["attributes"]["compose_project"], "shop",
        "{web_row}"
    );
    assert_eq!(web_row["attributes"]["state"], "running");
    assert_eq!(web["kind"], "container");
    assert_eq!(web["label"], "Container");
    assert_eq!(web["management"], "observed");
    assert_eq!(web["observed_state"], "running");
    assert_eq!(web["capabilities"], json!(["stop", "restart"]));
    assert_eq!(web["project_id"], "p1", "from the compose working dir");
    assert_eq!(web["attributes"]["compose_project"], "shop");
    assert_eq!(web["attributes"]["container_id"], "aaaaaaaaaaaa");
    assert_eq!(web["attributes"]["image"], "nginx:1");
    assert_eq!(web["attributes"]["state"], "running");
    assert_eq!(web["attributes"]["ports"], "8080\u{2192}80");
    let web_id = web["id"].clone();

    let explained = call(
        &caller,
        "control-plane::activities::explain",
        json!({ "activity_id": web_id }),
    )
    .await
    .unwrap();
    assert_eq!(
        explained["safe_to_stop"], true,
        "explain agrees with the plan"
    );

    // 2. Stop goes to system::containers::stop with the id the list gave, and
    // the row says stopped, with Restart only.
    let done = act(&caller, "stop", &web_id, "stop-web").await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(
        docker.lock().unwrap().calls,
        vec![format!("system::containers::stop:{WEB}")]
    );
    let stopped = row(&caller, "web").await.unwrap();
    assert_eq!(stopped["observed_state"], "stopped");
    assert_eq!(stopped["capabilities"], json!(["restart"]));
    assert_eq!(stopped["attributes"]["state"], "exited");

    // 3. Restart of the stopped container goes to system::containers::restart.
    let done = act(&caller, "restart", &web_id, "restart-web").await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(
        docker.lock().unwrap().calls.last().unwrap(),
        &format!("system::containers::restart:{WEB}")
    );
    let again = row(&caller, "web").await.unwrap();
    assert_eq!(again["observed_state"], "running");
    assert_eq!(again["capabilities"], json!(["stop", "restart"]));

    // 4. A container Docker no longer lists is over, at the next read.
    docker.lock().unwrap().containers.retain(|c| c["id"] != DB);
    let db = row(&caller, "db").await.unwrap();
    let done = act(&caller, "restart", &web_id, "restart-web-2").await;
    assert_eq!(done["status"], "completed", "{done}");
    let gone = row(&caller, "db").await.unwrap();
    assert_eq!(gone["id"], db["id"]);
    assert_eq!(gone["observed_state"], "stopped");
    assert_eq!(gone["reason"], "removed");
    drop(harness);
}

#[tokio::test]
async fn a_refusal_of_the_system_is_the_result_of_the_command() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let system = connect(&engine.url, "system-fake").await;
    let docker = Arc::new(Mutex::new(Docker {
        containers: vec![container(WEB, "web", "running", json!({}))],
        calls: vec![],
    }));
    fake_system(&system, &docker);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let web = until(60, || row(&caller, "web")).await.expect("web shows");
    // The container is removed from Docker between the list and the click.
    docker.lock().unwrap().containers.clear();
    let done = act(&caller, "stop", &web["id"], "stop-gone").await;
    assert_eq!(done["status"], "failed", "{done}");
}

/// D-48: a container that stopped and then left Docker (a `--rm` run, a
/// `docker rm`) is over: its row says removed and leaves the list, where it
/// would stay a day with a Restart that has nothing to restart.
#[tokio::test]
async fn a_stopped_container_that_leaves_docker_is_removed() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let system = connect(&engine.url, "system-fake").await;
    let docker = Arc::new(Mutex::new(Docker {
        containers: vec![
            container(WEB, "web", "running", json!({})),
            container(DB, "db", "running", json!({})),
        ],
        calls: vec![],
    }));
    fake_system(&system, &docker);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let web = until(60, || row(&caller, "web")).await.expect("web shows");
    let db = until(60, || row(&caller, "db")).await.expect("db shows");
    let done = act(&caller, "stop", &web["id"], "stop-web").await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(row(&caller, "web").await.unwrap()["reason"], "stopped");
    // web leaves Docker; the next read (after a stop of db) says so.
    docker.lock().unwrap().containers.retain(|c| c["id"] != WEB);
    let done = act(&caller, "stop", &db["id"], "stop-db").await;
    assert_eq!(done["status"], "completed", "{done}");
    let gone = row(&caller, "web").await.unwrap();
    assert_eq!(gone["observed_state"], "stopped");
    assert_eq!(gone["reason"], "removed", "{gone}");
    // db is still in Docker, stopped: it stays, with Restart.
    assert_eq!(row(&caller, "db").await.unwrap()["reason"], "stopped");
}

/// D-47: the providers that live inside the control plane are not workers:
/// a new look at the engine's workers never takes them for gone, so their
/// rows never fall to `unknown`.
#[tokio::test]
async fn the_providers_inside_the_control_plane_never_disconnect() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let system = connect(&engine.url, "system-fake").await;
    let docker = Arc::new(Mutex::new(Docker {
        containers: vec![container(WEB, "web", "running", json!({}))],
        calls: vec![],
    }));
    fake_system(&system, &docker);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    until(60, || row(&caller, "web")).await.expect("web shows");

    call(&caller, "control-plane::rediscover", json!({}))
        .await
        .unwrap();
    let fell = until(10, || async {
        let listed = call(&caller, "control-plane::providers::list", json!({}))
            .await
            .ok()?;
        let containers = listed["providers"]
            .as_array()?
            .iter()
            .find(|p| p["provider"] == "containers")?
            .clone();
        let web = row(&caller, "web").await?;
        (containers["status"] != "connected" || web["observed_state"] != "running")
            .then_some((containers, web))
    })
    .await;
    assert!(fell.is_none(), "{fell:?}");
}
