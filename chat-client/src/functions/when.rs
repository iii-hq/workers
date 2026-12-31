//! The moments a person can choose, for both pages.

use std::sync::Arc;

use iii_chat_protocol::Res;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::add;
use crate::chat::Chat;
use crate::now_ms;
use crate::when::{Choice, Clock, Moment, Purpose};

#[derive(Debug, Deserialize, JsonSchema)]
struct ChoicesInput {
    purpose: Purpose,
    /// Where the person is, such as `America/Sao_Paulo`.
    zone: String,
    /// Times are written as 9:00 AM.
    #[serde(default)]
    hour12: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Choices {
    choices: Vec<Choice>,
    /// Where a field to pick another time in begins.
    start: Moment,
    /// The earliest one to pick.
    soonest: Moment,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReadInput {
    /// What the field says, such as `2027-01-14T08:30`.
    local: String,
    zone: String,
    #[serde(default)]
    hour12: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Read {
    #[serde(flatten)]
    moment: Moment,
    /// It is over already.
    passed: bool,
}

/// Now as the team's server has it, where there is one.
fn now(chat: &Chat) -> i64 {
    chat.session().map_or_else(|_| now_ms(), |s| s.now())
}

async fn choices(chat: Arc<Chat>, input: ChoicesInput) -> Res<Choices> {
    let clock = Clock::new(now(&chat), &input.zone, input.hour12)?;
    Ok(Choices {
        choices: clock.choices(input.purpose),
        start: clock.tomorrow(),
        soonest: clock.soonest(),
    })
}

async fn read(chat: Arc<Chat>, input: ReadInput) -> Res<Read> {
    let clock = Clock::new(now(&chat), &input.zone, input.hour12)?;
    let moment = clock.read(&input.local)?;
    Ok(Read {
        passed: moment.at <= clock.now,
        moment,
    })
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::when::choices",
        None,
        "Internal: the usual moments to send a message, be reminded, pause or clear a status, in the person's zone.",
        choices,
    );
    add(
        chat,
        "chat-client::when::read",
        None,
        "Internal: which moment a date and time field says, and how it is said in a sentence.",
        read,
    );
}
