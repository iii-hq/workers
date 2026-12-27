//! `kanban` — a file-backed kanban board for iii: tickets, threaded comments,
//! agent assignment, the `kanban::on-change` / `kanban::on-comment` event
//! functions and an injectable console board.
//!
//! - [`config`] — the `kanban` configuration entry and its repair rules.
//! - [`store`] — the board file and the serialized read/mutate/write path.
//! - [`board`] — pure ticket/comment/activity operations and the ticket views.
//! - [`plan`] — projects, releases, shipping and the label conversion.
//! - [`milestones`] — the steps of a project; [`criteria`] — what done means for a ticket.
//! - [`progress`] — a ticket's plan and its criteria, as the work goes on.
//! - [`stages`] — what a column means.
//! - [`events`] — the two event functions, their observers and delivery.
//! - [`functions`] — the typed `kanban::*` function catalog.
//! - [`agents`] — assignable profiles via iii-directory or the agents folder.
//! - [`dispatch`] — opt-in: start the agent assigned to a To do card.
//! - [`mentions`] — the `@kanban(id=…)` chat mention provider.
//! - [`session_links`] — the agent session behind each change, and ticket ↔ session links.
//! - [`ui`] — the injected console UI; [`native_ui`] — the app for the iii app.

pub mod agents;
pub mod board;
pub mod config;
pub mod configuration;
pub mod criteria;
pub mod dispatch;
pub mod events;
pub mod functions;
pub mod mentions;
pub mod milestones;
pub mod native_ui;
pub mod plan;
pub mod progress;
pub mod questions;
pub mod session_links;
pub mod shared;
pub mod stages;
pub mod store;
pub mod ui;
