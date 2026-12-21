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
//!   * [`provider::imap`] — persistent connections + IDLE push. No polling:
//!     server `EXISTS` notifications drive fan-out. If a server lacks the
//!     `IDLE` capability, the account fails to register at startup with
//!     `E610`.
//!   * [`events`] — `email::on-new-mail`, the observable function each IDLE
//!     push calls, and its dispatcher.
//!   * [`attention`] — `email::attention::deliver` and `withdraw`: e-mail as a
//!     channel for what needs the person; it sends to the configured address.
//!   * [`inbound`] — mail addressed to the person, reported to the control plane,
//!     and `email::inbound::reply`, their answer.
//!   * [`manifest`] — `--manifest` payload exposed to the iii registry.

pub mod attention;
pub mod config;
pub mod configuration;
pub mod events;
pub mod handlers;
pub mod inbound;
pub mod manifest;
pub mod provider;

pub fn worker_name() -> &'static str {
    "email"
}
