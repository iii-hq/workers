//! What people say of themselves: their status, what they do, whether they are at one of their machines.

use iii_chat_protocol::{ChatError, Res};

use crate::session::Session;
use crate::view::PersonStatus;

/// Says what this person is at, or nothing any more. The server knows it: it shows it to the team.
pub async fn set_status(_session: &Session, _status: Option<PersonStatus>) -> Res<()> {
    Err(ChatError::new(
        "SERVER_OLD",
        "The team's server does not know this yet.",
    ))
}
