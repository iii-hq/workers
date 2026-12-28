// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Internal building blocks for sealed starts. A spawn or a worker message is
//! not evidence that the requested seal was applied. Only a trusted boot
//! handshake for the reserved instance may turn a start into a ready reply.

pub(crate) mod boot_plan;
pub(crate) mod caps;
#[cfg(target_os = "linux")]
pub(crate) mod cgroup;
pub(crate) mod control;
#[cfg(target_os = "linux")]
pub(crate) mod door;
// R8 (C2): on macOS the callers land with the VMM (B1) and the sealed
// start (D); G3 removes the `allow`.
#[cfg(any(target_os = "linux", sealed_hvf))]
#[cfg_attr(sealed_hvf, allow(dead_code))]
pub(crate) mod exact_file;
pub(crate) mod handoff;
#[cfg(target_os = "linux")]
pub(crate) mod inherited;
#[cfg(target_os = "linux")]
pub(crate) mod landlock_abi;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod limits;
pub(crate) mod manifest;
pub(crate) mod mounts;
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) mod output;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod platform;
#[cfg(target_os = "linux")]
pub(crate) mod root_step;
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) mod runtime;
pub(crate) mod staging;
#[cfg(target_os = "linux")]
pub(crate) mod start_failure;
pub(crate) mod supervisor;
