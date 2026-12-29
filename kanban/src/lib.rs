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
//! - [`stages`] — what a column means; [`days`] — the caller's days.
//! - [`pace`] — how fast a project goes, when it lands, whether it is late;
//!   [`schedule`] — the same for each of its milestones, read from the board.
//! - [`overview`] — every project at once; [`for_you`] — what waits for the person;
//!   [`choices`] — what a widget can be about.
//! - [`events`] — the two event functions, their observers and delivery.
//! - [`functions`] — the typed `kanban::*` function catalog.
//! - [`activities`] — the activity provider: tickets in progress as work in the local control plane.
//! - [`agents`] — assignable profiles via iii-directory or the agents folder.
//! - [`dispatch`] — opt-in: start the agent assigned to a To do card;
//!   [`limits`] — how many a project may have at once.
//! - [`mentions`] — the chat mention providers: tickets, projects and milestones.
//! - [`session_links`] — the agent session behind each change, and ticket ↔ session links.
//! - [`working`] — who works on which ticket, now.
//! - [`team`] — opt-in: this machine's board as a team's, and [`members`], who is on it.
//! - [`remote`] — opt-in: the board of a team on another engine, next to the local one.
//! - [`route`] — which of the two boards a call is about.
//! - [`share`] — moving a project from the local board to the team's.
//! - [`inbox`] — what asks for the attention of the person of this machine.
//! - [`backup`] — copies of the board file.
//! - [`ui`] — the injected console UI; [`native_ui`] — the app for the iii app.

pub mod activities;
pub mod after;
pub mod agents;
pub mod backup;
pub mod board;
pub mod choices;
pub mod config;
pub mod configuration;
pub mod criteria;
pub mod days;
pub mod dispatch;
pub mod events;
pub mod for_you;
pub mod functions;
pub mod inbox;
pub mod limits;
pub mod members;
pub mod mentions;
pub mod milestones;
pub mod native_ui;
pub mod overview;
pub mod pace;
pub mod plan;
pub mod progress;
pub mod questions;
pub mod remote;
pub mod route;
pub mod schedule;
pub mod session_links;
pub mod share;
pub mod shared;
pub mod stages;
pub mod store;
pub mod team;
pub mod ui;
pub mod working;
