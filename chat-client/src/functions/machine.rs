//! The person's machines, how one comes in, and the recovery code.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Empty, IdInput, add};
use crate::chat::Chat;
use crate::view::{self, AskView, MachineView};

#[derive(Debug, Deserialize, JsonSchema)]
struct CreateInput {
    /// Give up the machines and private messages of before, when no other machine and no recovery code is left.
    #[serde(default)]
    start_over: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RecoveryCode {
    /// Shown this once. It lets a new machine in when no other is left.
    recovery_code: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RecoverInput {
    recovery_code: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ApproveInput {
    /// Of `chat-client::machine::list`, under `waiting`.
    id: String,
    /// The code the new machine shows.
    code: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Machines {
    machines: Vec<MachineView>,
    /// New machines of this person that ask to come in.
    waiting: Vec<AskView>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct PendingCode {
    /// None when this machine has it no more: a new one can be made.
    recovery_code: Option<String>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::setup::create",
        Some("Set the chat up"),
        "Set the chat up for a person who opens it for the first time, on any machine. Answers their recovery code, shown this once. With `start_over: true` for somebody who lost every machine and the code: their old private messages stay closed and the others are asked to check their new key.",
        async |chat: Arc<Chat>, input: CreateInput| {
            let recovery_code = chat.session()?.create(input.start_over).await?;
            Ok(RecoveryCode { recovery_code })
        },
    );
    add(
        chat,
        "chat-client::setup::recover",
        Some("Come in with the recovery code"),
        "Let this new machine in with the person's recovery code, when no other machine of theirs is at hand.",
        async |chat: Arc<Chat>, input: RecoverInput| {
            chat.session()?.recover(&input.recovery_code).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::setup::ask-again",
        Some("Ask to come in again"),
        "Ask the person's other machines again to let this one in.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.session()?.ask_to_come_in().await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::setup::come-back",
        Some("Set this machine up again"),
        "Set up again a machine that was removed from the chat, or whose person started over on another one. It comes in like a new machine.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.come_back().await?;
            Ok(chat.status())
        },
    );
    add(
        chat,
        "chat-client::machine::list",
        Some("List your machines in the chat"),
        "The machines this person reads the chat on, and the new ones that wait to be let in with the code each shows.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let (machines, waiting) = view::machines(&session.core())?;
            Ok(Machines { machines, waiting })
        },
    );
    add(
        chat,
        "chat-client::machine::approve",
        Some("Let a new machine in"),
        "Let in a new machine of this person. `code` is what that machine shows on its screen.",
        async |chat: Arc<Chat>, input: ApproveInput| {
            let code = input.code.trim().to_uppercase();
            chat.session()?.approve(&input.id, &code).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::machine::dismiss",
        Some("Turn a new machine away"),
        "Turn away a machine that waits to be let in. It can not ask again, nor start over in this person's name.",
        async |chat: Arc<Chat>, input: IdInput| {
            chat.session()?.dismiss(&input.id).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::machine::remove",
        Some("Remove one of your machines"),
        "Take a machine of this person out of the chat, for one that was lost or is not used any more. It can not open anything written from then on.",
        async |chat: Arc<Chat>, input: IdInput| {
            chat.session()?.remove_machine(&input.id).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::machine::seen",
        None,
        "Internal: the person looked at the list of their machines, so none of them is new any more.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.session()?.machines_seen()?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::recovery::pending",
        None,
        "Internal: the recovery code this machine made, until the person says that they kept it or this worker restarts.",
        async |chat: Arc<Chat>, _: Empty| {
            let (_, recovery_code) = chat.session()?.code_not_kept()?;
            Ok(PendingCode { recovery_code })
        },
    );
    add(
        chat,
        "chat-client::recovery::kept",
        None,
        "Internal: the person says that they kept the recovery code. It is not shown again.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.session()?.code_kept()?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::recovery::renew",
        Some("Make a new recovery code"),
        "Make a new recovery code for this person. The one before stops working. The new one is shown this once.",
        async |chat: Arc<Chat>, _: Empty| {
            let recovery_code = chat.session()?.renew_recovery().await?;
            Ok(RecoveryCode { recovery_code })
        },
    );
}
