//! What a command palette (⌘K) lists: the caller's rows and this engine's
//! chats, workers and functions, ranked and grouped the same for every app. It
//! draws nothing and runs nothing: the app that asks does.

pub mod bus;
pub mod engine;
pub mod functions;
pub mod list;
pub mod rank;
pub mod recents;
pub mod row;
pub mod said;
mod turns;
