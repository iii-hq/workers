//! What a watch reads of a message: the headers that say who sent it, what it
//! answers and whether a machine wrote it. They stay in memory for the
//! comparison and are never logged, stored or put in an event.

use anyhow::{Result, anyhow};
use futures_util::StreamExt;
use mail_parser::{Message, MessageParser, MimeHeaders};
use std::fmt::Debug;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::provider::imap::idle;

const HEADERS: &str = "(UID BODY.PEEK[HEADER.FIELDS (FROM SUBJECT IN-REPLY-TO REFERENCES \
     AUTO-SUBMITTED X-AUTOREPLY X-AUTORESPOND X-FAILED-RECIPIENTS PRECEDENCE CONTENT-TYPE)])";
/// The start of a delivery report, which quotes the headers of the mail it is
/// about.
const REPORT: &str = "(UID BODY.PEEK[TEXT]<0.65536>)";

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A person, or a machine that writes of its own accord (a newsletter).
    Sender,
    /// A machine answering, such as an out-of-office notice.
    AutomaticReply,
    /// A mail server: a mail was not delivered, or is late.
    Bounce,
}

pub struct Headers {
    /// The sender's address, in lower case.
    pub from: String,
    /// In lower case.
    pub subject: String,
    /// The Message-IDs it answers, without `<` and `>`.
    pub refers_to: Vec<String>,
    pub origin: Origin,
}

impl Headers {
    pub fn parse(bytes: &[u8]) -> Self {
        let Some(message) = MessageParser::default().parse(bytes) else {
            // A mail with none of these headers is from nobody, about nothing.
            return Self {
                from: String::new(),
                subject: String::new(),
                refers_to: Vec::new(),
                origin: Origin::Sender,
            };
        };
        let from = message
            .from()
            .and_then(|from| from.first())
            .and_then(|from| from.address.as_deref())
            .unwrap_or_default()
            .to_lowercase();
        let refers_to: Vec<String> = [message.in_reply_to(), message.references()]
            .into_iter()
            .filter_map(|ids| ids.as_text_list())
            .flatten()
            .map(str::to_string)
            .collect();
        Self {
            origin: origin(&message, &from, !refers_to.is_empty()),
            from,
            subject: message.subject().unwrap_or_default().to_lowercase(),
            refers_to,
        }
    }
}

fn origin(message: &Message, from: &str, answers: bool) -> Origin {
    let header = |name: &str| {
        let mut headers = message.headers().iter();
        let found = headers.find(|header| header.name().eq_ignore_ascii_case(name))?;
        let text = found.value().as_text().unwrap_or_default();
        Some(text.trim().to_lowercase())
    };
    let report = message
        .content_type()
        .filter(|of| of.ctype().eq_ignore_ascii_case("multipart"))
        .filter(|of| {
            of.subtype()
                .is_some_and(|s| s.eq_ignore_ascii_case("report"))
        });
    let failed = report
        .and_then(|of| of.attribute("report-type"))
        .is_some_and(|of| of.eq_ignore_ascii_case("delivery-status"));
    if failed || header("X-Failed-Recipients").is_some() || from.starts_with("mailer-daemon@") {
        return Origin::Bounce;
    }
    // RFC 3834. Exchange marks its out-of-office notices `auto-generated`, as
    // newsletters are, but only the notices answer a mail.
    let automatic = header("Auto-Submitted").is_some_and(|value| {
        value.starts_with("auto-replied") || (answers && !value.starts_with("no"))
    });
    // The other reports are read receipts.
    if automatic
        || report.is_some()
        || header("X-Autoreply").is_some()
        || header("X-Autorespond").is_some()
        || header("Precedence").is_some_and(|value| value == "auto_reply")
    {
        return Origin::AutomaticReply;
    }
    Origin::Sender
}

/// The headers of `uid`; `None` when the server sent none for it.
pub async fn headers<T>(session: &mut async_imap::Session<T>, uid: u32) -> Result<Option<Headers>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let bytes = section(session, uid, HEADERS).await?;
    Ok(bytes.map(|bytes| Headers::parse(&bytes)))
}

/// The start of the delivery report `uid`.
pub async fn report<T>(session: &mut async_imap::Session<T>, uid: u32) -> Result<String>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let bytes = section(session, uid, REPORT).await?.unwrap_or_default();
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What the server sent of `uid` for `query`, one section of its text.
async fn section<T>(
    session: &mut async_imap::Session<T>,
    uid: u32,
    query: &str,
) -> Result<Option<Vec<u8>>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let mut answers = session
        .uid_fetch(uid.to_string(), query)
        .await
        .map_err(|e| anyhow!("uid_fetch for {uid} failed: {e}"))?;
    let mut found = None;
    while let Some(answer) = answers.next().await {
        let answer = answer.map_err(|_| anyhow!("the answer for uid {uid} could not be read"))?;
        // Unsolicited FETCH responses about other messages can arrive too.
        if answer.uid == Some(uid)
            && let Some(bytes) = answer.header().or_else(|| answer.text())
        {
            found = Some(bytes.to_vec());
        }
    }
    drop(answers);
    if found.is_none() {
        // The answers also just stop when the connection ends.
        idle::still_there(session).await?;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(lines: &[&str]) -> Headers {
        let text = format!(
            "From: Anna <Anna@Example.com>\r\n{}\r\n\r\n",
            lines.join("\r\n")
        );
        Headers::parse(text.as_bytes())
    }

    #[test]
    fn a_reply_names_what_it_answers() {
        let mail = read(&[
            "Subject: Re: Offer",
            "In-Reply-To: <b@example.com>",
            "References: <a@example.com>\r\n <b@example.com>",
        ]);
        assert_eq!(mail.from, "anna@example.com");
        assert_eq!(mail.subject, "re: offer");
        for id in ["a@example.com", "b@example.com"] {
            assert!(mail.refers_to.iter().any(|named| named == id), "{id}");
        }
        assert_eq!(mail.origin, Origin::Sender);
    }

    #[test]
    fn a_machines_answer_is_told_from_a_persons() {
        let answers = "In-Reply-To: <a@example.com>";
        let of = |lines: &[&str]| read(lines).origin;
        assert_eq!(of(&[answers, "Auto-Submitted: no"]), Origin::Sender);
        assert_eq!(
            of(&["Auto-Submitted: auto-generated"]),
            Origin::Sender,
            "a newsletter"
        );
        for lines in [
            &["Auto-Submitted: auto-replied (vacation)"][..],
            &[answers, "Auto-Submitted: auto-generated"],
            &["X-Autoreply: yes"],
            &["Precedence: auto_reply"],
            &["Content-Type: multipart/report; report-type=disposition-notification; boundary=b"],
        ] {
            assert_eq!(of(lines), Origin::AutomaticReply, "{lines:?}");
        }
    }

    #[test]
    fn a_delivery_report_is_a_bounce() {
        for line in [
            "Content-Type: multipart/report; report-type=delivery-status; boundary=\"b\"",
            "X-Failed-Recipients: gone@example.com",
        ] {
            assert_eq!(read(&[line]).origin, Origin::Bounce, "{line}");
        }
        let daemon = Headers::parse(b"From: MAILER-DAEMON@mx.example.com\r\n\r\n");
        assert_eq!(daemon.origin, Origin::Bounce);
    }
}
