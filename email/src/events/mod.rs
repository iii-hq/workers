//! `email::on-new-mail`: the observable function an IMAP `IDLE` push calls
//! once per new message, and the dispatcher that calls it.

pub mod auth;
pub mod dispatcher;
pub mod new_mail;
pub mod reader;

use chrono::{DateTime, Utc};
use iii_activity::channel::InboundAttachment;
use serde::Serialize;

use crate::provider::imap::fetch::HeaderSummary;

/// Normalized event handed from `provider::imap::idle` to the dispatcher.
#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub account: String,
    pub folder: String,
    pub uid: u32,
    pub message_id: Option<String>,
    pub from: Option<String>,
    pub subject: Option<String>,
    pub snippet: Option<String>,
    pub ts: Option<DateTime<Utc>>,
    /// The DKIM verdict of the account's own provider.
    pub authentication: auth::Authentication,
    /// The ids in `In-Reply-To`, without brackets. Stays in the worker.
    pub in_reply_to: Vec<String>,
    /// The start of the text body (a bounded prefix). Stays in the worker.
    pub body_head: String,
    /// What the inbound report reads. Stays in the worker.
    #[serde(skip)]
    pub envelope: Envelope,
}

impl Event {
    pub fn of(account: &str, folder: &str, summary: HeaderSummary) -> Self {
        Self {
            account: account.to_owned(),
            folder: folder.to_owned(),
            uid: summary.uid,
            message_id: summary.message_id,
            from: summary.from,
            subject: summary.subject,
            snippet: summary.snippet,
            ts: summary.ts,
            authentication: summary.authentication,
            in_reply_to: summary.in_reply_to,
            body_head: summary.body_head,
            envelope: summary.envelope,
        }
    }
}

/// The parts of a message the inbound report needs besides what observers get:
/// who it went to, what makes it a list or automatic mail, where it sits in a
/// conversation, and its text.
#[derive(Debug, Clone, Default)]
pub struct Envelope {
    /// The display name in `From`, when it has one.
    pub from_name: Option<String>,
    /// The addresses in `To`, lower-cased.
    pub to: Vec<String>,
    /// The addresses in `Cc`, lower-cased.
    pub cc: Vec<String>,
    /// The ids in `References`, without brackets, oldest first.
    pub references: Vec<String>,
    /// `List-Id` or `List-Unsubscribe` is present.
    pub list: bool,
    pub auto_submitted: Option<String>,
    pub precedence: Option<String>,
    /// The text part, up to `MAX_INBOUND_TEXT` bytes.
    pub text: String,
    /// By name only.
    pub attachments: Vec<InboundAttachment>,
}
