//! What the workers that drive a screen a person can touch share: who has
//! [`control`] of it and which [`chat`] uses it, input as [`keys`] and
//! [`steps`] that stop when control changes hands, and the [`room`] a device
//! takes, and that what is [`typed`] stays out of logs and traces. It drives no
//! device: commands are JSON for the worker's own helper. What two workers need
//! for the same kind is in [`android`].

pub mod android;
pub mod chat;
pub mod control;
pub mod keys;
pub mod room;
pub mod steps;
pub mod typed;

pub use chat::{Chat, Chats, calling_session, is_for_others};
pub use control::{Act, Asked, Caller, ControlTold, Controls, Doing, UseTold, called_by_a_chat};
pub use steps::{Gesture, Pressed, Step, run_steps};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
