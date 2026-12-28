//! What the workers that drive a screen a person can touch share: which [`chat`]
//! makes a call, and input as [`keys`] and [`steps`] that stop when somebody
//! says so. It knows no device: commands are JSON for the worker's own helper.

pub mod chat;
pub mod keys;
pub mod steps;

pub use chat::{Chat, Chats, calling_session};
pub use steps::{Gesture, Pressed, Step, run_steps};
