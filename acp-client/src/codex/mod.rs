//! Codex through its own app server (`codex app-server`), without the ACP
//! adapter in between. The protocol is JSON-RPC over stdio, one object per
//! line, without the `jsonrpc` field; `codex app-server generate-ts
//! --experimental` prints it for the installed version.
//!
//! - [`peer`] carries the messages: what Codex starts in the order it wrote
//!   it, and each answer to its request.
//! - [`route`] says whether the app server or the adapter is started.
//! - [`server`] starts a connection and knows which Codex is on it.
//! - [`models`] reads the models with their efforts and speeds.
//! - [`modes`] has the permission modes, [`ask`] what Codex asks before it
//!   acts, [`question`] what it or an MCP server asks the person, and
//!   [`items`] what it does in a turn, each in ACP's words; [`picks`] is
//!   what a chat runs with.
//! - [`children`] are its sub-agents, each a thread of its own, and
//!   [`commands`] its slash commands.
//! - [`skill`] finds the skills of a message that Codex has itself, and
//!   [`off`] leaves out the skills and servers a person switched off.
//! - [`bridge`] is the chat: ACP version 2 towards the rest of the worker,
//!   the app server's protocol towards Codex.
//! - [`login`] has the ways to sign in.
//! - [`stored`] has the threads Codex keeps, for the list and for their earlier
//!   messages.
//! - [`spent`] counts what the model's calls used, each once.
//!
//! Serves the built-in Codex while the setting `codex_app_server` is on: its
//! turns, the probe, signing in and out, the list of its sessions and their
//! earlier messages.

pub mod ask;
pub mod bridge;
pub mod children;
pub mod commands;
pub mod items;
pub mod login;
pub mod models;
pub mod modes;
pub mod off;
pub mod peer;
pub mod picks;
pub mod question;
pub mod route;
pub mod server;
pub mod skill;
pub mod spent;
pub mod stored;
