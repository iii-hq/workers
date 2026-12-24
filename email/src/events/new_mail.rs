//! `email::on-new-mail`: a private function whose handler returns the new-mail
//! event it is called with. The listener of each configured
//! `(account, folder)` calls it for each new message; observers select
//! messages with filters on `input.account` and `input.folder`.

use iii_sdk::{IIIClient, RegisterFunction, errors::Error};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Event;

/// Id of the function observers observe for new mail.
pub const ON_NEW_MAIL_FN: &str = "email::on-new-mail";

pub const ON_NEW_MAIL_DESCRIPTION: &str = "Called for each new message in a configured (account, folder), oldest \
     first. With limits.max_catch_up_messages above 0 (default 0) also for mail that arrived \
     while its listener was away, and then a message may repeat with the same event_id \
     (unique while the account reads the same server and login). \
     Observe with filters on input.account and input.folder. Only the email worker calls it. \
     A server without IDLE is looked at every limits.poll_interval_ms while this is observed.";

/// One new message in a watched `(account, folder)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NewMailEvent {
    /// Names this message: the same when it is announced again. Made of
    /// `account`, `folder`, `uid_validity` and `uid`, so it is unique while
    /// the account reads the same server and login.
    pub event_id: String,
    /// Configured account name.
    pub account: String,
    /// IMAP folder the message landed in.
    pub folder: String,
    /// IMAP UID of the message in `folder`.
    pub uid: u32,
    /// The folder's `UIDVALIDITY`: UIDs repeat after it changes, so a
    /// message is `(account, folder, uid_validity, uid)` while the account
    /// reads the same server and login. `None` when the server did not
    /// report one.
    #[serde(default)]
    pub uid_validity: Option<u32>,
    pub message_id: Option<String>,
    pub from: Option<String>,
    pub subject: Option<String>,
    /// First ~200 characters of the body.
    pub snippet: Option<String>,
    /// RFC 3339 `Date` header, when the message carries one.
    pub ts: Option<String>,
}

impl From<Event> for NewMailEvent {
    fn from(event: Event) -> Self {
        Self {
            event_id: event_id(&event.account, &event.folder, event.uid_validity, event.uid),
            account: event.account,
            folder: event.folder,
            uid: event.uid,
            uid_validity: event.uid_validity,
            message_id: event.message_id,
            from: event.from,
            subject: event.subject,
            snippet: event.snippet,
            ts: event.ts.map(|t| t.to_rfc3339()),
        }
    }
}

/// `<account>/<folder>/<uid_validity>/<uid>`, with a `/` in the first two
/// escaped, so no two messages share one; `-` for a server that reports no
/// `UIDVALIDITY`.
pub(crate) fn event_id(account: &str, folder: &str, uid_validity: Option<u32>, uid: u32) -> String {
    let escaped = |part: &str| part.replace('%', "%25").replace('/', "%2F");
    let uid_validity = uid_validity.map_or_else(|| "-".to_string(), |v| v.to_string());
    format!(
        "{}/{}/{uid_validity}/{uid}",
        escaped(account),
        escaped(folder)
    )
}

/// Registers `email::on-new-mail`: private (only this worker calls it), and
/// observable by any worker. iii delivers each call to every observer whose
/// filters match it.
pub fn register(iii: &IIIClient) {
    iii.register_function(
        ON_NEW_MAIL_FN,
        RegisterFunction::new(|event: NewMailEvent| Ok::<_, Error>(event))
            .description(ON_NEW_MAIL_DESCRIPTION)
            .private(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    #[test]
    fn event_keeps_every_field_and_formats_ts_as_rfc3339() {
        let event = Event {
            account: "support".into(),
            folder: "INBOX".into(),
            uid: 12345,
            uid_validity: Some(7),
            message_id: Some("<abc@mx.example.com>".into()),
            from: Some("alice@example.com".into()),
            subject: Some("Ticket #42".into()),
            snippet: Some("hello".into()),
            ts: Some(Utc.with_ymd_and_hms(2026, 5, 28, 10, 14, 0).unwrap()),
        };
        let wire = serde_json::to_value(NewMailEvent::from(event)).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({
                "event_id": "support/INBOX/7/12345",
                "account": "support",
                "folder": "INBOX",
                "uid": 12345,
                "uid_validity": 7,
                "message_id": "<abc@mx.example.com>",
                "from": "alice@example.com",
                "subject": "Ticket #42",
                "snippet": "hello",
                "ts": "2026-05-28T10:14:00+00:00",
            })
        );
    }

    #[test]
    fn an_event_id_names_one_message() {
        let id = event_id("support", "INBOX", Some(7), 42);
        assert_eq!(id, event_id("support", "INBOX", Some(7), 42), "stable");
        for other in [
            event_id("sales", "INBOX", Some(7), 42),
            event_id("support", "Archive", Some(7), 42),
            event_id("support", "INBOX", Some(8), 42),
            event_id("support", "INBOX", Some(7), 43),
            event_id("support", "INBOX", None, 42),
        ] {
            assert_ne!(id, other);
        }
        assert_ne!(
            event_id("a/b", "c", Some(7), 1),
            event_id("a", "b/c", Some(7), 1)
        );
        assert_ne!(
            event_id("a%2Fb", "c", Some(7), 1),
            event_id("a/b", "c", Some(7), 1)
        );
    }
}
