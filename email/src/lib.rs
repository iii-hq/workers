//! `email` — SMTP send + real-time IMAP read worker for the iii engine.
//!
//! Surface:
//!
//!   * [`config`] — worker config (accounts, providers, limits).
//!   * [`configuration`] — the `configuration` worker integration: register,
//!     fetch, hot-reload, `email::config-status`.
//!   * [`handlers`] — `email::send`, `email::accounts::list`, `email::list`,
//!     `email::get`, `email::search`, `email::flag`, `email::move`,
//!     `email::attachment::get`.
//!   * [`provider::smtp`] — outbound transport via `lettre`.
//!   * [`provider::imap`] — persistent connections + IDLE push: server `EXISTS`
//!     notifications drive fan-out. A server without `IDLE` is asked on an
//!     interval, only while something observes.
//!   * [`events`] — `email::on-new-mail`, the observable function called for
//!     each new message, and its dispatcher.
//!   * [`watch`] — `email::message::*`: one chat watches one thing in a folder.
//!   * [`manifest`] — `--manifest` payload exposed to the iii registry.

pub mod config;
pub mod configuration;
pub mod events;
pub mod handlers;
pub mod manifest;
pub mod provider;
pub mod watch;

pub fn worker_name() -> &'static str {
    "email"
}
