//! `email::message::*`: one chat watches one thing in one folder until it is
//! done, a reply, a sender, a subject or the whole folder. The rules are in
//! `docs/sops/events-and-watches.md`.
//!
//!   * [`mail`] — what the headers of a message say about it.
//!   * [`record`] — a watch, and every rule about when it tells and ends.
//!   * [`event`] — `email::message::on-event`.
//!   * [`observers`] — who observes it, and calling it.
//!   * [`folder`] — reads a folder for its watches.
//!   * [`lost`] — messages that could not be fetched.
//!   * [`store`] — where watches are kept.
//!   * [`watches`] — the running watches: whose turn it is, telling, saving.
//!   * [`functions`] — `watch`, `unwatch` and `watch-status`.

pub mod event;
pub mod folder;
pub mod functions;
pub mod lost;
pub mod mail;
pub mod observers;
pub mod record;
pub mod store;
pub mod watches;
