//! `tailscale::egress::routes::*` against a stand-in engine: a route is created, changed and
//! removed as the worker's own settings, and its auth key is only ever named. No daemon starts:
//! the worker never ticks here.

mod stand_in;

use std::sync::{Arc, Mutex};

use serde_json::json;
use tailscale::config::WorkerConfig;
use tailscale::egress::Egress;
use tailscale::egress::config::RouteConfig;
use tailscale::egress::routes::{self, ListInput, RemoveInput, SetInput};

struct Rig {
    egress: Egress,
    config: tailscale::config::SharedConfig,
    engine: stand_in::Shared,
}

fn rig() -> Rig {
    let mut config = WorkerConfig::default();
    config.egress.routes.insert(
        "home".into(),
        RouteConfig {
            exit_nodes: vec!["exit-1".into()],
            socks5_port: 1055,
            http_port: 1056,
            wireguard_port: 41642,
            ..RouteConfig::default()
        },
    );
    config.validate().unwrap();
    let engine: stand_in::Shared = Arc::new(Mutex::new(stand_in::Engine::default()));
    engine.lock().unwrap().config = Some(config.to_json());
    let shared = config.into_shared();
    let egress = Egress::new(
        shared.clone(),
        stand_in::engine(engine.clone()),
        Arc::new(|_| {}),
    );
    Rig {
        egress,
        config: shared,
        engine,
    }
}

fn stored(rig: &Rig) -> serde_json::Value {
    rig.engine.lock().unwrap().config.clone().unwrap()
}

/// Has the worker run with what is stored now, as it does a moment after each change.
fn reload(rig: &Rig) {
    rig.config
        .store(Arc::new(WorkerConfig::from_json(&stored(rig)).unwrap()));
}

fn set_input(route: &str, auth_key: Option<&str>) -> SetInput {
    serde_json::from_value(json!({
        "route": route,
        "exit_nodes": ["office-router"],
        "auth_key": auth_key,
    }))
    .unwrap()
}

#[tokio::test]
async fn a_route_is_created_beside_the_others_with_ports_of_its_own() {
    let rig = rig();
    let made = routes::set(
        &rig.egress,
        set_input("office", Some("secret://OFFICE_KEY")),
    )
    .await
    .unwrap();
    // Past the ones `home` holds.
    assert_eq!(made.proxy, "socks5h://127.0.0.1:1057");
    assert_eq!(made.wireguard_port, 41643);
    assert_eq!(made.auth_key, "secret://OFFICE_KEY");
    assert!(!made.joined && made.state.is_none());

    reload(&rig);
    let listed = routes::list(&rig.egress, ListInput {});
    let names: Vec<&str> = listed.routes.iter().map(|r| r.route.as_str()).collect();
    assert_eq!(names, vec!["home", "office"]);
}

#[tokio::test]
async fn a_change_keeps_every_setting_it_does_not_name() {
    let rig = rig();
    // Templates as stored, in the route itself, beside it and above it.
    let mut before = stored(&rig);
    before["egress"]["check_url"] = json!("${CHECK_URL:https://example.com}");
    before["egress"]["routes"]["far"] = json!({"exit_nodes": ["${FAR:far}"], "socks5_port": 1090});
    before["egress"]["routes"]["home"]["hostname"] = json!("${HOME_NAME:home-egress}");
    before["egress"]["routes"]["home"]["auth_key"] = json!("${HOME_KEY:secret://HOME_KEY}");
    rig.engine.lock().unwrap().config = Some(before.clone());

    let changed = routes::set(&rig.egress, set_input("home", None))
        .await
        .unwrap();
    assert_eq!(changed.exit_nodes, vec!["office-router"]);
    assert_eq!(changed.proxy, "socks5h://127.0.0.1:1055");
    assert_eq!(changed.http_proxy.as_deref(), Some("http://127.0.0.1:1056"));
    assert_eq!(changed.auth_key, "secret://HOME_KEY");

    let mut expected = before.clone();
    expected["egress"]["routes"]["home"]["exit_nodes"] = json!(["office-router"]);
    assert_eq!(stored(&rig), expected);

    // A stored 0, the system's pick, is a choice like any other.
    before = expected.clone();
    before["egress"]["routes"]["home"]["wireguard_port"] = json!(0);
    rig.engine.lock().unwrap().config = Some(before.clone());
    let kept = routes::set(&rig.egress, set_input("home", None))
        .await
        .unwrap();
    assert_eq!(kept.wireguard_port, 0);
    assert_eq!(stored(&rig), before);
    expected = before;

    // A field the call names is replaced, whatever was stored there; the others still are not.
    // What the engine adds to a call is no reason to refuse it.
    let named = json!({"route": "home", "exit_nodes": ["office-router"], "hostname": "office", "_caller_worker_id": "x"});
    routes::set(&rig.egress, serde_json::from_value(named).unwrap())
        .await
        .unwrap();
    expected["egress"]["routes"]["home"]["hostname"] = json!("office");
    assert_eq!(stored(&rig), expected);
    let read = |(function, payload): &(String, serde_json::Value)| {
        function == "configuration::get" && payload["raw"] == true
    };
    assert!(rig.engine.lock().unwrap().calls.iter().any(read));
}

#[tokio::test]
async fn naming_a_tag_or_a_key_replaces_the_other() {
    let rig = rig();
    let set = async |fields: serde_json::Value| {
        let mut input = json!({"route": "home", "exit_nodes": ["exit-1"]});
        input
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let input = serde_json::from_value(input).unwrap();
        routes::set(&rig.egress, input).await
    };
    let route = set(json!({"auth_key": "secret://HOME_KEY"})).await.unwrap();
    assert_eq!(
        (route.auth_key.as_str(), route.tag.as_str()),
        ("secret://HOME_KEY", "")
    );
    let route = set(json!({"tag": "tag:egress"})).await.unwrap();
    assert_eq!(
        (route.auth_key.as_str(), route.tag.as_str()),
        ("", "tag:egress")
    );
    let saved = stored(&rig)["egress"]["routes"]["home"].clone();
    assert_eq!(
        (&saved["auth_key"], &saved["tag"]),
        (&json!(""), &json!("tag:egress"))
    );
    // A call that names neither keeps what the route has.
    assert_eq!(set(json!({})).await.unwrap().tag, "tag:egress");
    let route = set(json!({"tag": "", "auth_key": "secret://HOME_KEY"}))
        .await
        .unwrap();
    assert_eq!(route.auth_key, "secret://HOME_KEY");
    // A template that reads as empty now does not stay behind to clash later.
    let mut templated = stored(&rig);
    templated["egress"]["routes"]["home"]["auth_key"] = json!("${HOME_KEY:}");
    rig.engine.lock().unwrap().config = Some(templated);
    set(json!({"tag": "tag:egress"})).await.unwrap();
    assert_eq!(stored(&rig)["egress"]["routes"]["home"]["auth_key"], "");
    set(json!({"auth_key": "secret://HOME_KEY"})).await.unwrap();
    let route = set(json!({"tag": ""})).await.unwrap();
    assert_eq!(
        route.auth_key, "secret://HOME_KEY",
        "no tag takes no key away"
    );
    set(json!({"tag": "tag:egress"})).await.unwrap();
    let both = json!({"auth_key": "secret://HOME_KEY", "tag": "tag:egress"});
    let error = set(both).await.unwrap_err();
    assert!(error.contains("not both"), "{error}");
    let route = set(json!({"auth_key": "secret://HOME_KEY"})).await.unwrap();
    assert_eq!(
        (route.auth_key.as_str(), route.tag.as_str()),
        ("secret://HOME_KEY", "")
    );
}

#[tokio::test]
async fn routes_created_at_once_get_ports_of_their_own() {
    // The worker has not reloaded its settings between them.
    let rig = rig();
    let (a, b) = tokio::join!(
        routes::set(&rig.egress, set_input("a", None)),
        routes::set(&rig.egress, set_input("b", None)),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.proxy, b.proxy);
    assert_ne!(a.wireguard_port, b.wireguard_port);
    let stored = WorkerConfig::from_json(&stored(&rig)).unwrap();
    let names: Vec<&str> = stored.egress.routes.keys().map(String::as_str).collect();
    assert_eq!(names, ["a", "b", "home"]);
}

#[tokio::test]
async fn an_edit_checks_the_stored_exit_nodes_in_order_before_saving() {
    let rig = rig();
    let listed = routes::list(&rig.egress, ListInput {});
    let seen = listed.routes[0].exit_nodes.clone();
    let mut before = stored(&rig);
    before["egress"]["routes"]["home"]["exit_nodes"] = json!(["${FIRST:exit-1}", "exit-2"]);
    rig.engine.lock().unwrap().config = Some(before.clone());

    let edit = async |expected| {
        let mut input = set_input("home", None);
        input.expected_exit_nodes = Some(expected);
        routes::set(&rig.egress, input).await
    };
    for expected in [seen, vec!["exit-2".into(), "exit-1".into()], vec![]] {
        let error = edit(expected).await.unwrap_err();
        assert_eq!(
            error,
            "conflict: its exit nodes were changed meanwhile. Check the choice, then apply it again."
        );
    }
    assert_eq!(stored(&rig), before);
    {
        let engine = rig.engine.lock().unwrap();
        assert!(
            engine
                .calls
                .iter()
                .all(|(id, _)| id == "configuration::get")
        );
    }

    let saved = edit(vec!["exit-1".into(), "exit-2".into()]).await.unwrap();
    assert_eq!(saved.exit_nodes, ["office-router"]);
}

#[tokio::test]
async fn an_edit_cannot_recreate_a_removed_route() {
    let rig = rig();
    let route = "home".into();
    routes::remove(&rig.egress, RemoveInput { route })
        .await
        .unwrap();
    let before = stored(&rig);
    let mut input = set_input("home", None);
    input.expected_exit_nodes = Some(vec!["exit-1".into()]);
    let error = routes::set(&rig.egress, input).await.unwrap_err();
    assert_eq!(error, "conflict: the route was removed meanwhile.");
    assert_eq!(stored(&rig), before);
}

#[tokio::test]
async fn only_one_of_two_edits_to_the_same_list_wins() {
    let rig = rig();
    let edit = |node: &str| {
        let mut input = set_input("home", None);
        input.expected_exit_nodes = Some(vec!["exit-1".into()]);
        input.exit_nodes.push(node.into());
        routes::set(&rig.egress, input)
    };
    let (a, b) = tokio::join!(edit("a"), edit("b"));
    let (saved, error) = match (a, b) {
        (Ok(saved), Err(error)) | (Err(error), Ok(saved)) => (saved, error),
        other => panic!("expected one edit to win, got {other:?}"),
    };
    assert!(error.starts_with("conflict:"), "{error}");
    assert_eq!(
        stored(&rig)["egress"]["routes"]["home"]["exit_nodes"],
        json!(saved.exit_nodes)
    );
}

#[tokio::test]
async fn a_change_that_does_not_fit_saves_nothing() {
    let rig = rig();
    let before = stored(&rig);
    let refused = async |input: serde_json::Value| {
        let input = serde_json::from_value(input).unwrap();
        routes::set(&rig.egress, input).await.unwrap_err()
    };
    // The key itself is refused, and not repeated.
    let error =
        refused(json!({"route": "a", "exit_nodes": ["x"], "auth_key": "tskey-auth-SECRET"})).await;
    assert!(
        error.contains("never the key") && !error.contains("SECRET"),
        "{error}"
    );
    let hidden =
        json!({"route": "a", "exit_nodes": ["x"], "auth_key": "secret://tskey-auth-SECRET"});
    let error = refused(hidden).await;
    assert!(
        error.contains("never the key") && !error.contains("SECRET"),
        "{error}"
    );
    for (input, why) in [
        (
            json!({"route": "Office", "exit_nodes": ["x"]}),
            "route name",
        ),
        (json!({"route": "a", "exit_nodes": []}), "exit_nodes"),
        (
            json!({"route": "a", "exit_nodes": ["x"], "socks5_port": 1056}),
            "used by",
        ),
        (
            json!({"route": "a", "exit_nodes": ["x"], "loked": true}),
            "not one of this function's",
        ),
    ] {
        let error = refused(input).await;
        assert!(
            error.starts_with("invalid_request:")
                && error.contains(why)
                && !error.contains("loked"),
            "{error}"
        );
    }
    assert_eq!(stored(&rig), before);
}

#[tokio::test]
async fn a_route_is_removed_and_the_others_stay() {
    let rig = rig();
    routes::set(&rig.egress, set_input("office", None))
        .await
        .unwrap();
    reload(&rig);
    let remove = async |route: &str| {
        let route = route.into();
        routes::remove(&rig.egress, RemoveInput { route }).await
    };
    assert!(remove("office").await.unwrap().removed);
    let routes = &stored(&rig)["egress"]["routes"];
    assert!(routes.get("office").is_none() && routes.get("home").is_some());
    let error = remove("nowhere").await.unwrap_err();
    assert!(error.starts_with("unknown_route:"), "{error}");
}

#[tokio::test]
async fn a_new_route_keeps_off_the_ports_of_a_locked_one_the_settings_dropped() {
    let rig = rig();
    let mut running = WorkerConfig::from_json(&stored(&rig)).unwrap();
    running.egress.routes.get_mut("home").unwrap().locked = true;
    rig.config.store(Arc::new(running));
    let before = WorkerConfig::default().to_json();
    rig.engine.lock().unwrap().config = Some(before.clone());

    let on_its_port = json!({"route": "office", "exit_nodes": ["x"], "socks5_port": 1055});
    let error = routes::set(&rig.egress, serde_json::from_value(on_its_port).unwrap())
        .await
        .unwrap_err();
    assert!(
        error.contains("used by") && error.contains("locked"),
        "{error}"
    );
    assert_eq!(stored(&rig), before);

    let made = routes::set(&rig.egress, set_input("office", None))
        .await
        .unwrap();
    assert_eq!(made.proxy, "socks5h://127.0.0.1:1057");
    assert_eq!(made.wireguard_port, 41643);
}

#[tokio::test]
async fn routes_on_the_ports_of_a_locked_one_are_removed_one_by_one() {
    let rig = rig();
    let mut running = WorkerConfig::from_json(&stored(&rig)).unwrap();
    running.egress.routes.get_mut("home").unwrap().locked = true;
    rig.config.store(Arc::new(running));
    let mut edited = stored(&rig);
    edited["egress"]["routes"] = json!({
        "a": {"exit_nodes": ["x"], "socks5_port": 1055},
        "b": {"exit_nodes": ["x"], "socks5_port": 1056},
    });
    rig.engine.lock().unwrap().config = Some(edited);
    for route in ["a", "b"] {
        let route = route.to_string();
        routes::remove(&rig.egress, RemoveInput { route })
            .await
            .unwrap();
    }
    assert_eq!(stored(&rig)["egress"]["routes"], json!({}));
}

#[tokio::test]
async fn a_locked_route_is_refused_by_every_function_that_changes_one() {
    use tailscale::egress::functions::{self, UseInput};
    let rig = rig();
    let lock = |config: &mut WorkerConfig, locked| {
        config.egress.routes.get_mut("home").unwrap().locked = locked;
    };
    let refused = async || {
        let route = || "home".to_string();
        let set = routes::set(&rig.egress, set_input("home", None)).await;
        let remove = routes::remove(&rig.egress, RemoveInput { route: route() }).await;
        [set.map(drop), remove.map(drop)]
            .into_iter()
            .all(|result| result.is_err_and(|error| error.starts_with("refused:")))
    };
    let unlocked = WorkerConfig::from_json(&stored(&rig)).unwrap();
    let mut locked = unlocked.clone();
    lock(&mut locked, true);

    // The worker runs with the lock; it was taken off in the stored settings since.
    rig.config.store(Arc::new(locked.clone()));
    let before = stored(&rig);
    assert!(refused().await);
    assert_eq!(stored(&rig), before);
    assert!(routes::list(&rig.egress, ListInput {}).routes[0].locked);
    let input = UseInput {
        route: "home".into(),
        exit_node: Some("exit-1".into()),
        hold_minutes: None,
    };
    let error = functions::use_exit_node(&rig.egress, input)
        .await
        .unwrap_err();
    assert!(error.starts_with("refused:"), "{error}");
    // Another route is not held.
    routes::set(&rig.egress, set_input("office", None))
        .await
        .unwrap();

    // The lock is stored, and the worker has not taken it on yet.
    rig.config.store(Arc::new(unlocked));
    rig.engine.lock().unwrap().config = Some(locked.to_json());
    assert!(refused().await);
}
