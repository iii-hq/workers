//! `III_TAILSCALE_NODE_GUARD` as the worker reads it. One test, in a process of its own, since the
//! environment is the whole process's.

use tailscale::config::WorkerConfig;
use tailscale::egress::config::RouteConfig;
use tailscale::guard::{self, NodeAction, NodeGuard};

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
    assert_eq!(guard::on_reload(&started, &started, wide.clone()), wide);

    // SAFETY: as above.
    unsafe { std::env::set_var("III_TAILSCALE_NODE_GUARD", "required") };
    let started = guard::at_start(guarded(None));
    assert_eq!(started.node_guard, Some(NodeGuard::default()));
    for next in [wide, guarded(None)] {
        let held = guard::on_reload(&started, &started, next);
        assert_eq!(held.node_guard, started.node_guard);
    }

    // What a change would do to a route that is locked, and whether it is taken.
    let route = |locked, socks5_port, exit_node: &str| RouteConfig {
        exit_nodes: vec![exit_node.into()],
        socks5_port,
        locked,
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
    let locked = with(&[("home", route(true, 1055, "home"))]);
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
        // Locked since the worker started, or later.
        for started in [&locked, &guarded(None)] {
            let started = guard::at_start(started.clone());
            let held = guard::on_reload(&started, &locked, next.clone());
            let expected = if taken { &next } else { &locked };
            assert_eq!(held.egress, expected.egress, "{change:?}");
        }
    }
    let mut other_page = locked.clone();
    other_page.egress.check_url = "https://example.com".into();
    let mut seldom = locked.clone();
    seldom.egress.check_seconds = 3600;
    for next in [other_page, seldom] {
        let held = guard::on_reload(&locked, &locked, next);
        assert_eq!(held.egress, locked.egress);
    }
    // Ports where there were none only narrow a locked route, as when `port` is put right. They
    // cannot be taken off again.
    let any_port = with(&[(
        "home",
        RouteConfig {
            ports: vec![],
            ..route(true, 1055, "home")
        },
    )]);
    let held = guard::on_reload(&any_port, &any_port, locked.clone());
    assert_eq!(held.egress, locked.egress);
    let held = guard::on_reload(&locked, &locked, any_port);
    assert_eq!(held.egress, locked.egress);
    // A route that is not locked can change in any way, and be locked.
    let open = with(&[("home", route(false, 1055, "home"))]);
    let held = guard::on_reload(&open, &open, locked.clone());
    assert_eq!(held.egress, locked.egress);

    // The environment locks every route, whatever the settings say, and nothing takes that off.
    // SAFETY: as above.
    unsafe { std::env::set_var("III_TAILSCALE_LOCK_ROUTES", "443, 8443") };
    let all = RouteConfig {
        ports: vec![443, 8443],
        ..route(true, 1055, "home")
    };
    let mut proxied = open.clone();
    let home = proxied.egress.routes.get_mut("home").unwrap();
    (home.http_port, home.ports) = (1056, vec![]);
    let started = guard::at_start(proxied.clone());
    assert_eq!(started.egress, with(&[("home", all.clone())]).egress);
    let held = guard::on_reload(&started, &started, proxied);
    assert_eq!(held.egress, started.egress);
    let more = [("home", all.clone()), ("office", route(false, 1056, "hub"))];
    let held = guard::on_reload(&started, &started, with(&more));
    assert_eq!(held.egress.routes["office"].ports, all.ports);
    assert!(held.egress.routes["office"].locked);
    for wrong in ["", "0", "443,", "https"] {
        // SAFETY: as above.
        unsafe { std::env::set_var("III_TAILSCALE_LOCK_ROUTES", wrong) };
        assert!(guard::locked_ports().is_err(), "`{wrong}` starts nothing");
    }
}
