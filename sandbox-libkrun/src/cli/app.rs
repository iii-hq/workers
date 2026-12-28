// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

use clap::{Parser, Subcommand};

/// `--version`'s second line: the build kind, which the release sign job
/// reads in the raw binary (a release adapter must have no dev self-sign,
/// cfg `door_dev_sign`). Exactly one marker is linked; `-V` prints only the
/// version.
#[cfg(door_dev_sign)]
const LONG_VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    "\niii-door-build:dev-self-sign:v1"
);
#[cfg(not(door_dev_sign))]
const LONG_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\niii-door-build:release:v1");

/// With no subcommand, serves the adapter.
#[derive(Parser, Debug)]
#[command(
    name = "sandbox-libkrun",
    bin_name = "sandbox-libkrun",
    version,
    long_version = LONG_VERSION,
    about = "libkrun sandbox adapter"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

// __sealed-boot and __sealed-vmm are exec protocols, not CLI subcommands:
// even their argument validation must run before creating the normal runtime.
#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Internal: boot a libkrun VM (crash-isolated subprocess)
    #[command(name = "__vm-boot", hide = true)]
    VmBoot(Box<super::vm_boot::VmBootArgs>),
    /// Internal: run one jail sandbox (the jail boundary's `__vm-boot`)
    #[cfg(target_os = "linux")]
    #[command(name = "__jail-boot", hide = true)]
    JailBoot(Box<super::jail_boot::JailBootArgs>),
    /// Internal: run one `worker::build` in a jail (the build VM's `__vm-boot`)
    #[cfg(target_os = "linux")]
    #[command(name = "__jail-build", hide = true)]
    JailBuild(Box<super::jail_build::JailBuildArgs>),
}
