//! `III_TAILSCALE_NODE_GUARD` as the worker reads it. One test, in a process of its own, since the
//! environment is the whole process's.

mod stand_in;

use std::sync::{Arc, Mutex};

use serde_json::json;
use tailscale::config::WorkerConfig;
use tailscale::egress::Egress;
use tailscale::egress::config::RouteConfig;
use tailscale::egress::routes::{self, RemoveInput};
use tailscale::guard::{self, NodeAction, NodeGuard};

/// What `routes::set` and `routes::remove` answer in a worker that runs with `running` while
/// `stored` is in its settings: `office` set, `home` removed. What is refused changes nothing.
fn set_and_remove(
    running: &WorkerConfig,
    stored: &WorkerConfig,
) -> (Result<routes::RouteSummary, String>, Result<(), String>) {
    let shared: stand_in::Shared = Arc::new(Mutex::new(stand_in::Engine::default()));
    let before = stored.to_json();
    let egress = Egress::new(
        running.clone().into_shared(),
        stand_in::engine(shared.clone()),
        Arc::new(|_| {}),
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let put_back = || shared.lock().unwrap().config = Some(before.clone());
    let unchanged = || shared.lock().unwrap().config.as_ref() == Some(&before);
    put_back();
    let office = json!({"route": "office", "exit_nodes": ["hub"]});
    let set = runtime.block_on(routes::set(
        &egress,
        serde_json::from_value(office).unwrap(),
    ));
    assert_eq!(set.is_err(), unchanged());
    put_back();
    let route = "home".to_string();
    let removed = runtime.block_on(routes::remove(&egress, RemoveInput { route }));
    assert_eq!(removed.is_err(), unchanged());
    (set, removed.map(drop))
}

#[test]
fn the_environment_requires_a_guard_and_holds_it() {
    let guarded = |guard| WorkerConfig {
        node_guard: guard,
        ..WorkerConfig::default()
    };
    let wide = guarded(Some(NodeGuard {
        ports: vec![443],
        allow: vec![NodeAction::Logout],
    }));

    // SAFETY: this is the process's only test, and it starts no other thread.
    unsafe { std::env::remove_var("III_TAILSCALE_NODE_GUARD") };
    let started = guard::at_start(guarded(None));
    assert_eq!(started.node_guard, None);
    let reloaded = guard::on_reload(&started, &started, wide.clone()).unwrap();
    assert_eq!(reloaded, wide);

    // SAFETY: as above.
    unsafe { std::env::set_var("III_TAILSCALE_NODE_GUARD", "required") };
    let started = guard::at_start(guarded(None));
    assert_eq!(started.node_guard, Some(NodeGuard::default()));
    for next in [wide, guarded(None)] {
        let held = guard::on_reload(&started, &started, next).unwrap();
        assert_eq!(held.node_guard, started.node_guard);
    }

    // What a change would do to a route that is confined, and whether it is taken.
    let route = |confined, socks5_port, exit_node: &str| RouteConfig {
        exit_nodes: vec![exit_node.into()],
        socks5_port,
        confined,
        ports: vec![443],
        ..RouteConfig::default()
    };
    let with = |routes: &[(&str, RouteConfig)]| {
        let mut config = guarded(None);
        for (name, route) in routes {
            let routes = &mut config.egress.routes;
            routes.insert((*name).to_string(), route.clone());
        }
        config
    };
    let confined = with(&[("home", route(true, 1055, "home"))]);
    let other_ports = RouteConfig {
        ports: vec![443, 8443],
        ..route(true, 1055, "home")
    };
    for (change, taken) in [
        (vec![("home", route(true, 1055, "hub"))], true),
        (
            vec![
                ("home", route(true, 1055, "home")),
                ("office", route(false, 1056, "hub")),
            ],
            true,
        ),
        (vec![("home", route(false, 1055, "home"))], false),
        (vec![("home", other_ports)], false),
        (vec![], false),
        // Another route on the port its callers know.
        (vec![("office", route(false, 1055, "home"))], false),
        (
            vec![
                ("home", route(true, 1056, "home")),
                ("office", route(false, 1055, "home")),
            ],
            false,
        ),
    ] {
        let next = with(&change);
        // Confined since the worker started, or later.
        for started in [&confined, &guarded(None)] {
            let started = guard::at_start(started.clone());
            let held = guard::on_reload(&started, &confined, next.clone()).unwrap();
            let expected = if taken { &next } else { &confined };
            assert_eq!(held.egress, expected.egress, "{change:?}");
        }
    }
    let mut other_page = confined.clone();
    other_page.egress.check_url = "https://example.com".into();
    let mut seldom = confined.clone();
    seldom.egress.check_seconds = 3600;
    for next in [other_page, seldom] {
        let held = guard::on_reload(&confined, &confined, next).unwrap();
        assert_eq!(held.egress, confined.egress);
    }
    // The functions refuse what the worker would not take on, whoever stored it.
    let waits = |error: String| assert!(error.contains("only when it restarts"), "{error}");
    let (set, removed) = set_and_remove(&confined, &confined);
    assert!(set.is_ok(), "{set:?}");
    waits(removed.unwrap_err());
    let opened = with(&[("home", route(false, 1055, "home"))]);
    let (set, removed) = set_and_remove(&confined, &opened);
    waits(set.unwrap_err());
    waits(removed.unwrap_err());
    let (set, removed) = set_and_remove(&opened, &opened);
    assert!(set.is_ok() && removed.is_ok(), "{set:?} {removed:?}");
    // Ports where there were none only narrow a confined route, as when `port` is put right. They
    // cannot be taken off again.
    let any_port = with(&[(
        "home",
        RouteConfig {
            ports: vec![],
            ..route(true, 1055, "home")
        },
    )]);
    let held = guard::on_reload(&any_port, &any_port, confined.clone()).unwrap();
    assert_eq!(held.egress, confined.egress);
    let held = guard::on_reload(&confined, &confined, any_port).unwrap();
    assert_eq!(held.egress, confined.egress);
    // A route that is not confined can change in any way, and be confined.
    let open = with(&[("home", route(false, 1055, "home"))]);
    let held = guard::on_reload(&open, &open, confined.clone()).unwrap();
    assert_eq!(held.egress, confined.egress);

    // A route that is locked too keeps everything it has, and stays confined. Without the lock its
    // exit node may change, as above.
    let mut both = confined.clone();
    both.egress.routes.get_mut("home").unwrap().locked = true;
    for change in [
        vec![("home", route(true, 1055, "hub"))],
        vec![("home", route(false, 1055, "home"))],
        vec![],
    ] {
        let held = guard::on_reload(&both, &both, with(&change)).unwrap();
        assert_eq!(held.egress, both.egress, "{change:?}");
    }

    // The environment confines every route, whatever the settings say, and nothing takes that off.
    // SAFETY: as above.
    unsafe { std::env::set_var("III_TAILSCALE_CONFINE_ROUTES", "443, 8443") };
    let all = RouteConfig {
        ports: vec![443, 8443],
        ..route(true, 1055, "home")
    };
    let mut proxied = open.clone();
    let home = proxied.egress.routes.get_mut("home").unwrap();
    (home.http_port, home.ports) = (1056, vec![]);
    let started = guard::at_start(proxied.clone());
    assert_eq!(started.egress, with(&[("home", all.clone())]).egress);
    let held = guard::on_reload(&started, &started, proxied).unwrap();
    assert_eq!(held.egress, started.egress);
    let more = [("home", all.clone()), ("office", route(false, 1056, "hub"))];
    let held = guard::on_reload(&started, &started, with(&more)).unwrap();
    assert_eq!(held.egress.routes["office"].ports, all.ports);
    assert!(held.egress.routes["office"].confined);
    // `set` answers with the route as it runs: confined, so without an HTTP proxy.
    let mut stored = started.clone();
    let office = RouteConfig {
        http_port: 1058,
        ports: vec![],
        ..route(false, 1057, "far")
    };
    stored.egress.routes.insert("office".into(), office);
    let (set, removed) = set_and_remove(&started, &stored);
    assert_eq!(set.unwrap().http_proxy, None);
    waits(removed.unwrap_err());
    for wrong in ["", "0", "443,", "https"] {
        // SAFETY: as above.
        unsafe { std::env::set_var("III_TAILSCALE_CONFINE_ROUTES", wrong) };
        assert!(guard::confined_ports().is_err(), "`{wrong}` starts nothing");
    }
}
