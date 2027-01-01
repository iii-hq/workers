//! Library surface for the `computer` worker: drive a full desktop on the iii
//! bus through a computer-use driver. The binary (`src/main.rs`) is a thin
//! boot sequence; everything testable lives here.

pub mod aim;
pub mod clock;
pub mod config;
pub mod configuration;
pub mod desktop;
pub mod driver;
pub mod events;
pub mod frames;
pub mod functions;
pub mod journal;
pub mod judge;
pub mod manifest;
pub mod motion;
pub mod native_ui;
pub mod pointer;
pub mod presence;
pub mod semantic;
pub mod session;
pub mod snapshots;
pub mod typed;
pub mod ui;

#[cfg(test)]
mod test_support;
