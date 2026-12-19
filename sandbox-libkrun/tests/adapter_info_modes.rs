// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! `adapter::info` advertises `worker.build` only where a build can boot: the
//! overlay rootfs mode, which needs an embedded iii-init; and `worker.seal`
//! only there, on a host with a sealed backend. Its own binary, so setting
//! `III_ROOTFS_MODE` races no other test.

use sandbox_libkrun::sandbox_daemon::adapter_info;
use sandbox_libkrun::wire::{
    FEATURE_BINARY, FEATURE_BUILD, FEATURE_MOUNTS, FEATURE_PRUNE, FEATURE_WORKER_SEAL,
};
use sandbox_libkrun::worker_vm::{sealed_backend_supported, sealed_backend_unavailable};

fn advertises_build() -> bool {
    let info = adapter_info();
    let advertises = |feature: &str| info.features.iter().any(|f| f == feature);
    let build = advertises(FEATURE_BUILD);
    // A sealed start stages in the overlay mode, on a backend this host runs.
    assert_eq!(
        advertises(FEATURE_WORKER_SEAL),
        build && sealed_backend_supported()
    );
    // And why not, exactly when it is not advertised.
    assert_eq!(
        info.seal_unavailable.is_none(),
        advertises(FEATURE_WORKER_SEAL)
    );
    // The start's own reasons: the mode lines first (separate for the mode
    // switch and a missing iii-init), then the backends'.
    if let Some(reasons) = &info.seal_unavailable {
        assert_eq!(Some(reasons), sealed_backend_unavailable().as_ref());
        let mode = reasons
            .iter()
            .take_while(|r| r.starts_with("worker.seal needs the overlay rootfs mode: "))
            .count();
        assert_eq!(mode > 0, !build, "{reasons:?}");
        let off = std::env::var("III_ROOTFS_MODE").is_ok();
        assert_eq!(
            reasons
                .iter()
                .any(|r| r.ends_with("III_ROOTFS_MODE turns it off")),
            off
        );
        assert_eq!(
            reasons.iter().any(|r| r.ends_with("no embedded iii-init")),
            !iii_filesystem::init::has_init()
        );
        assert!(reasons.len() > mode || !build);
        for r in &reasons[mode..] {
            assert!(
                ["vm: ", "jail: ", "cgroup: "]
                    .iter()
                    .any(|p| r.starts_with(p)),
                "{r}"
            );
        }
        assert!(
            reasons
                .iter()
                .all(|r| !r.contains("/sys/") && !r.contains("/proc/"))
        );
    }
    // Why a sealed start takes the jail and not a VM: only beside `worker.seal`.
    if let Some(vm) = &info.seal_vm_unavailable {
        assert!(advertises(FEATURE_WORKER_SEAL), "{vm}");
        assert!(!vm.contains("/sys/") && !vm.contains("/proc/"), "{vm}");
    }
    // A binary package boots only a build, and only a start with build boots on
    // the data a destroy without prune kept. Mounts need the overlay mode too.
    assert_eq!(advertises(FEATURE_BINARY), build);
    assert_eq!(advertises(FEATURE_PRUNE), build);
    assert_eq!(advertises(FEATURE_MOUNTS), build);
    build
}

#[test]
fn worker_build_is_advertised_in_the_overlay_mode_only() {
    // SAFETY: the only test in this binary.
    unsafe { std::env::remove_var("III_ROOTFS_MODE") };
    assert_eq!(
        advertises_build(),
        iii_filesystem::init::has_init(),
        "overlay is the default whenever iii-init is embedded"
    );
    for legacy in ["legacy", "off", "0"] {
        unsafe { std::env::set_var("III_ROOTFS_MODE", legacy) };
        assert!(!advertises_build(), "III_ROOTFS_MODE={legacy}");
    }
    unsafe { std::env::remove_var("III_ROOTFS_MODE") };
}
