//! Messages addressed to the person (company view, stage 4). A bot cannot read
//! what other people send to the person, but it hears what they send to the
//! bot. Once a chat is linked, a message from any other chat is reported to the
//! control plane as a message for the person (`why: bot`) and never starts the
//! agent (Q14, option a); the linked chat keeps talking to the agent, and
//! `bridge_users` lists the other chats or users that may too. The answer goes
//! back through `telegram-bot::inbound::reply`, from the bot.

use iii_activity::channel::{
    self, INBOUND_CONTRACT, InboundAttachment, InboundFrom, InboundMessage, InboundRefusalReason,
    InboundReplyRequest, InboundReplyResponse, InboundWhere, InboundWhereKind, InboundWhy,
    MAX_INBOUND_TEXT,
};
use iii_sdk::errors::Error;

use crate::channel::{CHANNEL, destination, identity_proven, label_of, not_taken};
use crate::clients::telegram;
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::types::TelegramMessage;

/// What the webhook does with a message after this module looked at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It is for the agent, as before.
    Bridge,
    /// Reported: the agent never sees it.
    Taken,
}

/// Q14: whether this chat or user may talk to the agent besides the linked
/// chat. Empty means only the linked chat; `*` means everybody. One function,
/// so the other option (the bridge stays open) is a small change.
pub(crate) fn may_bridge(cfg: &WorkerConfig, chat_id: i64, user_id: Option<i64>) -> bool {
    cfg.bridge_users.iter().any(|id| {
        id == "*"
            || *id == chat_id.to_string()
            || user_id.is_some_and(|user| *id == user.to_string())
    })
}

/// At most [`MAX_INBOUND_TEXT`] bytes, cut at a character boundary.
fn cut_text(text: &str) -> String {
    let text = text.trim();
    if text.len() <= MAX_INBOUND_TEXT {
        return text.to_string();
    }
    let mut end = MAX_INBOUND_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Names only: what the message carries besides its text.
fn attachments(message: &TelegramMessage) -> Vec<InboundAttachment> {
    let mut out = Vec::new();
    if message.photo.is_some() {
        out.push(InboundAttachment {
            name: "photo".into(),
            kind: "image".into(),
        });
    }
    if let Some(document) = &message.document {
        out.push(InboundAttachment {
            name: document
                .file_name
                .clone()
                .unwrap_or_else(|| "document".into()),
            kind: "file".into(),
        });
    }
    if message.voice.is_some() {
        out.push(InboundAttachment {
            name: "voice message".into(),
            kind: "audio".into(),
        });
    }
    out
}

/// Reports a message from a chat that is not the linked one. Called with a
/// message that is not a command, nor an answer to an item, nor empty. `Err`
/// when nobody took the report: the update is to be handled again.
pub async fn route(deps: &Deps, message: &TelegramMessage) -> Result<Verdict, Error> {
    let cfg = deps.cfg().await;
    // Who wrote only counts when the update proves it, and with no chat linked
    // there is no person to report to: the bot answers everybody, as before.
    if !identity_proven(&cfg) {
        return Ok(Verdict::Bridge);
    }
    let Some(linked) = destination(deps).await? else {
        return Ok(Verdict::Bridge);
    };
    let chat_id = message.chat.id;
    let user_id = message.from.as_ref().map(|from| from.id);
    if linked == chat_id.to_string() || may_bridge(&cfg, chat_id, user_id) {
        return Ok(Verdict::Bridge);
    }
    let private = message.chat.kind.as_deref() == Some("private");
    let from = message.from.as_ref();
    let report = InboundMessage {
        contract: INBOUND_CONTRACT,
        channel: CHANNEL.to_string(),
        account: None,
        thread_ref: chat_id.to_string(),
        message_ref: message.message_id.to_string(),
        from: InboundFrom {
            id: from.map_or_else(|| chat_id.to_string(), |from| from.id.to_string()),
            label: from.map_or_else(|| chat_id.to_string(), label_of),
            me: false,
        },
        why: Some(InboundWhy::Bot),
        place: Some(InboundWhere {
            kind: if private {
                InboundWhereKind::Dm
            } else {
                InboundWhereKind::Group
            },
            // A private chat is named by who is in it.
            label: message
                .chat
                .title
                .clone()
                .filter(|title| !private && !title.is_empty()),
        }),
        text: cut_text(
            message
                .text
                .as_deref()
                .or(message.caption.as_deref())
                .unwrap_or_default(),
        ),
        attachments: attachments(message),
        at: message.date.map_or_else(now_ms, |seconds| seconds * 1000),
        earlier: Vec::new(),
    };
    if let Err(error) = channel::received(&deps.iii, &report).await {
        if channel::report_again(&error) {
            return Err(not_taken(error));
        }
        tracing::warn!(%error, "messages::received refused a message");
    }
    Ok(Verdict::Taken)
}

fn refused(reason: InboundRefusalReason) -> Result<InboundReplyResponse, Error> {
    Ok(InboundReplyResponse::refused(reason))
}

/// `telegram-bot::inbound::reply`: the answer goes out from the bot, in the
/// chat, quoting the message it answers.
pub async fn reply(deps: &Deps, req: InboundReplyRequest) -> Result<InboundReplyResponse, Error> {
    let Ok(chat_id) = req.thread_ref.parse::<i64>() else {
        return refused(InboundRefusalReason::Failed);
    };
    let reply_to = req
        .in_reply_to
        .as_deref()
        .and_then(|id| id.parse::<i64>().ok());
    match telegram::send_reply(deps, chat_id, &req.text, reply_to).await {
        Ok(message_id) => Ok(InboundReplyResponse::Sent {
            message_ref: message_id.to_string(),
            at: now_ms(),
        }),
        Err(error) => {
            tracing::warn!(%error, "inbound reply failed");
            // Telegram says 403 when the bot was blocked or removed from the chat.
            refused(if error.to_string().contains("\"error_code\":403") {
                InboundRefusalReason::NotAllowed
            } else {
                InboundRefusalReason::Failed
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_chats_or_users_or_everybody_may_use_the_bridge() {
        let mut cfg = WorkerConfig::default();
        assert!(!may_bridge(&cfg, 5, Some(7)));
        cfg.bridge_users = vec!["5".into()];
        assert!(may_bridge(&cfg, 5, None) && !may_bridge(&cfg, 6, Some(7)));
        cfg.bridge_users = vec!["7".into()];
        assert!(may_bridge(&cfg, 6, Some(7)) && !may_bridge(&cfg, 6, None));
        cfg.bridge_users = vec!["*".into()];
        assert!(may_bridge(&cfg, 6, None));
    }

    #[test]
    fn a_long_text_is_cut_at_a_character_boundary() {
        let cut = cut_text(&"é".repeat(MAX_INBOUND_TEXT));
        assert!(cut.len() <= MAX_INBOUND_TEXT && cut.chars().all(|c| c == 'é'));
    }
}
