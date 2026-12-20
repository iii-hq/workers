//! The chat through iii cloud, encrypted end to end (company view §3): the
//! `chat` kind of `remote::execute`, the browsers' keys and the frames sealed
//! for them. iii cloud carries only ciphertext.

use std::sync::Arc;

use iii_sdk::IIIClient;

use super::remote::{Command, Outcome, refused};
use crate::ctx::Ctx;

/// What the chat keeps between requests.
#[derive(Default)]
pub struct State {}

/// The `chat` kind of `remote::execute`: the checks of §3.7, in order.
pub(super) async fn judge(_ctx: &Arc<Ctx>, _command: &Command) -> (String, Outcome) {
    (String::new(), refused("unknown_kind"))
}

/// Seals frames for the browsers that watch a conversation, while one does.
pub async fn run(_ctx: Arc<Ctx>) {}

/// `control-plane::federation::chat_keys` and `control-plane::on-chat-frames`.
pub fn register(_iii: &IIIClient, _ctx: &Arc<Ctx>) {}
