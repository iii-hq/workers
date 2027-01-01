//! `chat-client`: the team chat on a person's machine.
//!
//! - [`store`]: what this machine keeps.
//! - [`core`]: whom and what it believes, from signatures.
//! - [`entries`]: how what comes from a conversation is read; [`unknown`]: what a newer version wrote; [`again`]: what an
//!   older version left out.
//! - [`personal`]: what a person keeps for themselves, on all of their machines.
//! - [`people`]: who is active, and what people say of themselves; [`notify`]: of what the person is told.
//! - [`saved`]: what of that they come back to; [`remind`]: when it is time.
//! - [`activity`]: what happened around them; [`unreads`]: what they did not read.
//! - [`search`]: what was said and sent, by what a person types ([`query`]).
//! - [`session`]: one team's chat: comes in, keeps up, sends.
//! - [`forward`]: a message in another conversation; [`links`]: links to one.
//! - [`link`]: the connection to the engine the chat is on.
//! - [`parts`]: questions, cards and voice messages; [`things`]: what a card shows, of [`others`]; [`voice`]: what is
//!   said aloud; [`agents`]: a message for an agent, and [`offers`]: what it wrote for the person to send.
//! - [`vault`]: this machine's keys, in the `secrets` worker.
//! - [`chat`]: which team is open, and the task that keeps it connected.
//! - [`view`], [`functions`], [`events`]: what the pages, the app and agents
//!   see, call and observe.
//! - [`ui`]: the page in the ADE.

// A lock taken in the head of an `if let` or a `match` is held to its end: what asks for it inside waits for ever.
#![warn(clippy::significant_drop_in_scrutinee)]

pub mod activity;
pub mod again;
pub mod agents;
pub mod bookmarks;
pub mod browse;
pub mod chat;
pub mod commands;
pub mod config;
pub mod configuration;
pub mod core;
pub mod drafts;
pub mod emoji;
pub mod entries;
pub mod events;
pub mod forward;
pub mod functions;
pub mod keywords;
pub mod link;
pub mod links;
pub mod native_ui;
pub mod notify;
pub mod offers;
pub mod others;
pub mod parts;
pub mod people;
pub mod personal;
pub mod pictures;
pub mod previews;
pub mod query;
pub mod remind;
pub mod saved;
pub mod schedule;
pub mod search;
pub mod sections;
pub mod session;
pub mod store;
pub mod things;
pub mod ui;
pub mod unknown;
pub mod unreads;
pub mod uploads;
pub mod vault;
pub mod view;
pub mod voice;
pub mod when;

use std::sync::Arc;

pub const WORKER_NAME: &str = "chat-client";

/// Registers everything this worker offers.
pub fn start(chat: &Arc<chat::Chat>) {
    events::register(&chat.iii);
    functions::register(chat);
    others::follow(chat);
    ui::register(&chat.iii);
    native_ui::register(&chat.iii);
}

/// Milliseconds since 1970.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The SDK writes what every function takes and gives into the traces. Here that is people's private messages, so
/// this worker never does.
///
/// # Safety
/// The process must still have one thread.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller says so.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}
