//! `III_TAILSCALE_NODE_GUARD` as the worker reads it. One test, in a process of its own, since the
//! environment is the whole process's.

use tailscale::config::WorkerConfig;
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
        problem: None,
    }));

    // SAFETY: this is the process's only test, and it starts no other thread.
    unsafe { std::env::remove_var("III_TAILSCALE_NODE_GUARD") };
    let started = guard::at_start(guarded(None));
    assert_eq!(started.node_guard, None);
    assert_eq!(guard::on_reload(&started, wide.clone()), wide);

    // SAFETY: as above.
    unsafe { std::env::set_var("III_TAILSCALE_NODE_GUARD", "required") };
    let started = guard::at_start(guarded(None));
    let error = guard::allow(&started, NodeAction::Logout).unwrap_err();
    assert!(
        error.contains("none is set") && error.ends_with("restart the worker"),
        "{error}"
    );
    for next in [wide, guarded(None)] {
        let held = guard::on_reload(&started, next);
        assert_eq!(held.node_guard, started.node_guard);
    }
}
