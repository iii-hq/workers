//! Codex through its own app server (`codex app-server`), without the ACP
//! adapter in between. The protocol is JSON-RPC over stdio, one object per
//! line, without the `jsonrpc` field; `codex app-server generate-ts
//! --experimental` prints it for the installed version.
//!
//! - [`peer`] carries the messages: what Codex starts in the order it wrote
//!   it, and each answer to its request.
//! - [`server`] starts a connection and knows which Codex is on it.
//! - [`models`] reads the models with their efforts and speeds.
//! - [`modes`] has the permission modes, [`ask`] what Codex asks before it
//!   acts, and [`items`] what it does in a turn, each in ACP's words;
//!   [`picks`] is what a chat runs with.
//! - [`skill`] finds the skills of a message that Codex has itself, and
//!   [`off`] leaves out the skills and servers a person switched off.
//! - [`bridge`] is the chat: ACP version 2 towards the rest of the worker,
//!   the app server's protocol towards Codex.
//! - [`spent`] counts what the model's calls used, each once.
//!
//! Runs the turns of the built-in Codex while the setting `codex_app_server`
//! is on. Its probe, sign-in, history and list of sessions still go through
//! the adapter.

pub mod ask;
pub mod bridge;
pub mod items;
pub mod models;
pub mod modes;
pub mod off;
pub mod peer;
pub mod picks;
pub mod server;
pub mod skill;
pub mod spent;
