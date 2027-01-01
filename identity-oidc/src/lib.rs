//! `identity-oidc`: accounts of any OpenID Connect provider, for the
//! `identity` worker.
//!
//! - [`token`]: one ID token against the rules.
//! - [`proof`]: what ties a token to one server and to a key of the machine.
//! - [`ties`]: who signed in on which machine, once that was checked.
//! - [`member`]: the sign-in on a member's machine, and what it shows.
//! - [`provider`]: the provider's public keys.
//! - [`callers`]: who may call which function.
//! - [`functions`]: `identity-oidc::verify` on the team's engine and
//!   `identity-oidc::token` on a member's machine.
//! - [`config`] and [`configuration`]: the settings.
pub mod callers;
pub mod config;
pub mod configuration;
pub mod error;
pub mod files;
pub mod functions;
pub mod log;
pub mod member;
pub mod proof;
pub mod provider;
pub mod ties;
pub mod token;
