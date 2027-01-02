//! Claude Code over its input and output: the messages Anthropic's Agent SDK
//! exchanges with the `claude` program, one JSON object per line. The other way
//! to run a conversation beside the background sessions (`bg.rs`, `pane.rs`).
//!
//! - `message.rs`: the lines, read and written.
//! - `args.rs`: what `claude` is started with.
//! - `trust.rs`: whether the person trusts the folder. Asked before every
//!   start: Claude Code starts only in a folder the person trusts.
//! - `servers.rs`: the project's MCP servers nobody has allowed: they stay off.
//! - `connection.rs`: requests both ways, over any pair of streams.
//! - `process.rs`: the program itself, from the start to the end of its group.
//! - `turns.rs`: whose turn a message belongs to, when one begins and ends.
//! - `failure.rs`: what went wrong in one.
//! - `open.rs`: a conversation's connection: what was sent, for which turn.
//! - `start.rs`: starts it for a turn, or moves a conversation over.
//! - `change.rs`: another model or effort for one that runs.
//! - `again.rs`: goes on with a turn the worker's restart cut.
//! - `left.rs`: ends one that outlived its worker.
//! - `unused.rs`: ends one nobody uses.
//! - `watch.rs`: a turn nothing comes of, and a command a message waits for.
//! - `follow.rs`: what comes back, for the Chat.
//! - `asked.rs`: what Claude Code asks the person, on the Chat's cards.
//! - `way.rs`: whether a conversation runs this way or as a background session.
//! - `skill.rs`, `own_skills.rs`: a skill of the person's, handed over as Claude
//!   Code's own.
//!
//! The protocol is not promised to stay as it is. What this worker does not
//! know is passed over, or refused when Claude Code waits for an answer, and a
//! Claude Code that does not get through the handshake is an error of the
//! start, so a conversation can stay with its background session.

pub(crate) mod after;
pub(crate) mod again;
pub mod args;
pub(crate) mod asked;
mod change;
pub mod connection;
pub mod failure;
pub(crate) mod files;
mod follow;
pub(crate) mod left;
pub mod message;
pub mod open;
pub mod own_skills;
pub(crate) mod pictures;
pub mod process;
pub(crate) mod servers;
pub mod skill;
pub(crate) mod start;
pub mod trust;
pub mod turns;
mod unused;
pub(crate) mod watch;
pub mod way;

#[cfg(test)]
mod real_tests;
#[cfg(test)]
mod run_tests;
