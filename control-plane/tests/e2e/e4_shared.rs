//! E4: a server one session started and another uses is never stopped by
//! stopping its starter, unless the person says so.
//!
//! Session B launches a server process S. Session A declares `uses` on S
//! (`control-plane::relations::add`, called by A's own turn, so in A's
//! context). Pass: the preview of `stop` on B has S in `kept_shared` and A
//! nowhere; after the execute B is stopped, S is alive and A goes on; with
//! `include_shared: true` S is in `will_apply` and A in `impacted`, and S stops.

use serde_json::{Value, json};

use crate::support::router::{Reply, Step};
use crate::support::stack::{is_same_process, start_ticks};
use crate::support::*;

fn ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {items}"))
        .iter()
        .map(|item| item["activity_id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shared_process_is_kept_unless_the_person_says_otherwise() {
    let Some(mut stack) = Stack::start("e4", Parts::all()).await else {
        return;
    };
    let router_client = connect(&stack.url, "e2e-router").await;
    let router = router::Router::start(&router_client);
    let caller = stack.start_control_plane().await;

    let (session_a, session_b) = ("session-a", "session-b");
    let (activity_a, activity_b) = (session_activity(session_a), session_activity(session_b));
    let server = job_activity("e2e-server");

    router.script(
        "b",
        vec![
            Reply::call("shell::exec_bg", sleep_call("e2e-server")).into(),
            Step::from(Reply::text("the server is up")).after_gate("g-b"),
        ],
    );
    send(&caller, session_b, "b", None, &["shell::exec_bg"]).await;
    let got = wait_activity(&caller, &server, 60).await;
    let pid = got["activity"]["process"]["pid"].as_u64().expect("a pid") as u32;
    let ticks = start_ticks(pid).expect("the server runs");
    stack.track_pid(pid);
    assert_eq!(got["activity"]["parent_id"], activity_b.as_str());

    let (a_source, b_server) = (activity_a.clone(), server.clone());
    router.script(
        "a",
        vec![
            Reply::call_with(
                "control-plane::relations::add",
                move || json!({ "source_id": a_source, "target_id": b_server, "relation": "uses" }),
            )
            .into(),
            Step::from(Reply::text("using the server")).after_gate("g-a"),
        ],
    );
    send(
        &caller,
        session_a,
        "a",
        None,
        &["control-plane::relations::add"],
    )
    .await;
    router.wait_gate("g-a", 1, 60).await;
    let uses = until(30, || async {
        let got = get(&caller, &server).await?;
        got["relations"]["incoming"]
            .as_array()?
            .iter()
            .any(|r| r["relation"] == "uses" && r["source_id"] == activity_a.as_str())
            .then_some(got)
    })
    .await;
    assert!(
        uses.is_some(),
        "A's `uses` on the server was not recorded: {:?}",
        get(&caller, &server).await
    );
    router.wait_gate("g-b", 1, 60).await;

    let preview = ok(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": activity_b } }),
    )
    .await;
    assert!(
        ids(&preview["will_apply"]).contains(&activity_b),
        "{preview}"
    );
    assert!(!ids(&preview["will_apply"]).contains(&server), "{preview}");
    assert_eq!(
        ids(&preview["kept_shared"]),
        vec![server.clone()],
        "{preview}"
    );
    for list in [
        &preview["will_apply"],
        &preview["kept_shared"],
        &preview["impacted"],
        &preview["skipped"],
    ] {
        assert!(
            !ids(list).contains(&activity_a),
            "A is in the preview: {preview}"
        );
    }
    let executed = ok(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": preview["preview_id"], "idempotency_key": "e4-keep" }),
    )
    .await;
    assert!(
        matches!(executed["status"].as_str(), Some("completed" | "accepted")),
        "{executed}"
    );
    let stopped = until(30, || async {
        let got = get(&caller, &activity_b).await?;
        (got["activity"]["observed_state"] == "stopped").then_some(())
    })
    .await;
    assert!(stopped.is_some(), "B did not stop");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert!(is_same_process(pid, ticks), "the shared server died with B");
    let server_now = get(&caller, &server).await.unwrap();
    assert_eq!(server_now["activity"]["observed_state"], "running");
    let a_now = get(&caller, &activity_a).await.unwrap();
    assert_eq!(
        a_now["activity"]["observed_state"], "running",
        "A did not go on: {a_now}"
    );

    // With `include_shared` the server stops and A is told it loses it.
    let preview = ok(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": activity_b }, "include_shared": true }),
    )
    .await;
    let direct = ok(
        &caller,
        "control-plane::commands::preview",
        json!({ "action": "stop", "target": { "activity_id": server }, "include_shared": true }),
    )
    .await;
    assert!(
        ids(&preview["will_apply"]).contains(&server)
            || ids(&direct["will_apply"]).contains(&server),
        "include_shared leaves the server out: {preview} / {direct}"
    );
    let chosen = if ids(&preview["will_apply"]).contains(&server) {
        &preview
    } else {
        &direct
    };
    assert!(
        ids(&chosen["impacted"]).contains(&activity_a),
        "A is not impacted: {chosen}"
    );
    ok(
        &caller,
        "control-plane::commands::execute",
        json!({ "preview_id": chosen["preview_id"], "idempotency_key": "e4-all" }),
    )
    .await;
    let dead = until(20, || async {
        (!is_same_process(pid, ticks)).then_some(())
    })
    .await;
    assert!(
        dead.is_some(),
        "the server is still alive after include_shared"
    );
    router.release_all();
    assert_eq!(router.unexpected(), Vec::<String>::new());
}
