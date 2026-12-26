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
    let named = json!({"route": "home", "exit_nodes": ["office-router"], "hostname": "office"});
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
    ] {
        let error = refused(input).await;
        assert!(
            error.starts_with("invalid_request:") && error.contains(why),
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
