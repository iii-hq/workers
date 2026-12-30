//! `identity`: who is on a team, for the workers that serve one.
//!
//! - [`team`]: members, their machines, invites, and the file they are in.
//! - [`provider`]: accounts that another worker vouches for, as `identity-<provider>::*`.
//! - [`client`]: the teams this machine joined on other engines.
//! - [`functions`]: the `identity::*` functions.
//! - [`config`] and [`configuration`]: the settings.

pub mod client;
pub mod config;
pub mod configuration;
pub mod door;
pub mod functions;
pub mod provider;
pub mod team;
