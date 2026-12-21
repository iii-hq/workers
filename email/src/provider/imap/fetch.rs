//! IMAP FETCH helpers. Header summaries for list/idle, full body for get,
//! body-part streaming for attachment::get. All functions take `&mut Session`
//! so the caller owns serialization across the half-duplex IMAP socket.

use anyhow::{Result, anyhow};
use bytes::BytesMut;
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use iii_sdk::OutputStream;
use mail_parser::MessageParser;
use schemars::JsonSchema;
use serde::Serialize;

use super::Session;
use crate::events::Envelope;
use crate::events::auth::{self, Authentication};
use async_imap::imap_proto::types::{BodyParams, BodyStructure};
use iii_activity::channel::{InboundAttachment, MAX_INBOUND_TEXT};

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct HeaderSummary {
    pub uid: u32,
    pub message_id: Option<String>,
    pub from: Option<String>,
    pub subject: Option<String>,
    pub snippet: Option<String>,
    pub ts: Option<DateTime<Utc>>,
    pub seen: bool,
    pub flagged: bool,
    /// What the account's own provider verified about the sender.
    #[serde(skip)]
    #[schemars(skip)]
    pub authentication: Authentication,
    /// The ids in `In-Reply-To`, without brackets.
    #[serde(skip)]
    #[schemars(skip)]
    pub in_reply_to: Vec<String>,
    /// A bounded prefix of the text body, decoded.
    #[serde(skip)]
    #[schemars(skip)]
    pub body_head: String,
    /// What the inbound report reads.
    #[serde(skip)]
    #[schemars(skip)]
    pub envelope: Envelope,
}

/// How much of the body the attention channel reads, in characters.
const BODY_HEAD_CHARS: usize = 2048;

/// The text body, decoded, up to `MAX_INBOUND_TEXT` bytes: the header block
/// and the fetched prefix of the text are parsed together so a transfer
/// encoding and a multipart boundary are read the way the sender declared them.
fn decoded_body(header: &[u8], text: &[u8]) -> String {
    let mut whole = header.to_vec();
    if !whole.ends_with(b"\r\n\r\n") && !whole.ends_with(b"\n\n") {
        whole.extend_from_slice(b"\r\n");
    }
    whole.extend_from_slice(text);
    let body = MessageParser::default()
        .parse(&whole)
        .and_then(|parsed| parsed.body_text(0).map(|body| body.into_owned()))
        .unwrap_or_default();
    let mut end = body.len().min(MAX_INBOUND_TEXT);
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    body[..end].to_owned()
}

/// The start of the text body for the attention channel.
fn decoded_body_head(body: &str) -> String {
    body.chars().take(BODY_HEAD_CHARS).collect()
}

/// How many bytes of the text the header fetch asks for: enough for
/// `MAX_INBOUND_TEXT` bytes of text even in base64.
const TEXT_PREFIX_BYTES: usize = MAX_INBOUND_TEXT * 3 / 2;

/// What the inbound report reads out of a message's header block and the
/// start of its text.
pub fn envelope_of(header: &[u8], text: &[u8]) -> Envelope {
    let mut envelope = Envelope {
        text: decoded_body(header, text),
        ..Envelope::default()
    };
    if let Some(parsed) = MessageParser::default().parse(header) {
        envelope.from_name = parsed
            .from()
            .and_then(|addrs| addrs.first())
            .and_then(|a| a.name())
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        let addresses = |list: Option<&mail_parser::Address<'_>>| -> Vec<String> {
            list.map(|list| {
                list.iter()
                    .filter_map(|a| a.address())
                    .map(|a| a.trim().to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default()
        };
        envelope.to = addresses(parsed.to());
        envelope.cc = addresses(parsed.cc());
    }
    envelope.references = auth::first_header(header, "References")
        .map(|value| auth::message_ids(&value))
        .unwrap_or_default();
    envelope.list = auth::first_header(header, "List-Id").is_some()
        || auth::first_header(header, "List-Unsubscribe").is_some();
    envelope.auto_submitted = auth::first_header(header, "Auto-Submitted");
    envelope.precedence = auth::first_header(header, "Precedence");
    envelope
}

/// The attachments a BODYSTRUCTURE names: the parts marked `attachment` or
/// carrying a file name. Names only, as the server sent them.
pub fn attachments_of(structure: &BodyStructure<'_>) -> Vec<InboundAttachment> {
    fn param(params: &BodyParams<'_>, key: &str) -> Option<String> {
        params
            .as_ref()?
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.to_string())
    }
    fn walk(part: &BodyStructure<'_>, out: &mut Vec<InboundAttachment>) {
        let common = match part {
            BodyStructure::Multipart { bodies, .. } => {
                bodies.iter().for_each(|body| walk(body, out));
                return;
            }
            BodyStructure::Basic { common, .. }
            | BodyStructure::Text { common, .. }
            | BodyStructure::Message { common, .. } => common,
        };
        let name = common
            .disposition
            .as_ref()
            .and_then(|d| param(&d.params, "filename"))
            .or_else(|| param(&common.ty.params, "name"));
        let attached = common
            .disposition
            .as_ref()
            .is_some_and(|d| d.ty.eq_ignore_ascii_case("attachment"));
        if !attached && name.is_none() {
            return;
        }
        let ty = common.ty.ty.to_ascii_lowercase();
        let kind = match ty.as_str() {
            "image" | "audio" | "video" => ty,
            _ => "file".to_owned(),
        };
        out.push(InboundAttachment {
            name: name.unwrap_or_else(|| "attachment".to_owned()),
            kind,
        });
    }
    let mut out = Vec::new();
    walk(structure, &mut out);
    out
}

pub async fn uids_above(session: &mut Session, high_water: u32) -> Result<Vec<u32>> {
    let query = format!("UID {}:*", high_water.saturating_add(1));
    let result = session
        .uid_search(&query)
        .await
        .map_err(|e| anyhow!("uid_search {query} failed: {e}"))?;
    let mut uids: Vec<u32> = result.into_iter().filter(|u| *u > high_water).collect();
    uids.sort_unstable();
    Ok(uids)
}

/// The summary `email::list` and `email::search` show: headers and a short
/// start of the text.
pub async fn header_summary(session: &mut Session, uid: u32) -> Result<HeaderSummary> {
    summary_of(
        session,
        uid,
        "(UID FLAGS INTERNALDATE RFC822.HEADER BODY.PEEK[TEXT]<0.4096>)",
    )
    .await
}

/// The summary of a new message: the headers, up to `MAX_INBOUND_TEXT` bytes
/// of text and the attachments' names, for the inbound report.
pub async fn new_message_summary(session: &mut Session, uid: u32) -> Result<HeaderSummary> {
    let query = format!(
        "(UID FLAGS INTERNALDATE BODYSTRUCTURE RFC822.HEADER BODY.PEEK[TEXT]<0.{TEXT_PREFIX_BYTES}>)"
    );
    summary_of(session, uid, &query).await
}

async fn summary_of(session: &mut Session, uid: u32, query: &str) -> Result<HeaderSummary> {
    let mut stream = session
        .uid_fetch(uid.to_string(), query)
        .await
        .map_err(|e| anyhow!("uid_fetch headers for {uid} failed: {e}"))?;

    let mut summary = HeaderSummary {
        uid,
        message_id: None,
        from: None,
        subject: None,
        snippet: None,
        ts: None,
        seen: false,
        flagged: false,
        authentication: Authentication::default(),
        in_reply_to: Vec::new(),
        body_head: String::new(),
        envelope: Envelope::default(),
    };

    while let Some(msg) = stream.next().await {
        let msg = msg.map_err(|e| anyhow!("fetch stream: {e}"))?;
        if let Some(flags) = msg.flags().next() {
            // Iterate via flags() lazily — async-imap exposes Flag enum per item.
            // We re-iterate below to scan all flags.
            let _ = flags;
        }
        for flag in msg.flags() {
            match flag {
                async_imap::types::Flag::Seen => summary.seen = true,
                async_imap::types::Flag::Flagged => summary.flagged = true,
                _ => {}
            }
        }
        if let Some(date) = msg.internal_date() {
            summary.ts = Some(date.with_timezone(&Utc));
        }
        if let Some(header_bytes) = msg.header()
            && let Some(parsed) = MessageParser::default().parse(header_bytes)
        {
            summary.message_id = parsed.message_id().map(|s| s.to_string());
            summary.from = parsed
                .from()
                .and_then(|addrs| addrs.first())
                .and_then(|a| a.address.as_ref().map(|s| s.to_string()));
            summary.subject = parsed.subject().map(|s| s.to_string());
            let from_domain = summary.from.as_deref().and_then(auth::domain_of);
            summary.authentication = auth::dkim_result(
                auth::first_header(header_bytes, "Authentication-Results").as_deref(),
                from_domain.as_deref(),
            );
            summary.in_reply_to = auth::first_header(header_bytes, "In-Reply-To")
                .map(|value| auth::message_ids(&value))
                .unwrap_or_default();
        }
        if let Some(header_bytes) = msg.header() {
            summary.envelope = envelope_of(header_bytes, msg.text().unwrap_or_default());
            summary.body_head = decoded_body_head(&summary.envelope.text);
        }
        // BODY.PEEK[TEXT]<0.512> — short snippet.
        if let Some(text_section) = msg.text() {
            let s = String::from_utf8_lossy(text_section).to_string();
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                summary.snippet = Some(trimmed.chars().take(200).collect());
            }
        }
        if let Some(structure) = msg.bodystructure() {
            summary.envelope.attachments = attachments_of(structure);
        }
    }

    Ok(summary)
}

pub async fn full_body(session: &mut Session, uid: u32) -> Result<Vec<u8>> {
    let mut stream = session
        .uid_fetch(uid.to_string(), "BODY[]")
        .await
        .map_err(|e| anyhow!("uid_fetch body for {uid} failed: {e}"))?;
    let mut out = BytesMut::new();
    while let Some(msg) = stream.next().await {
        let msg = msg.map_err(|e| anyhow!("fetch stream: {e}"))?;
        if let Some(body) = msg.body() {
            out.extend_from_slice(body);
        }
    }
    Ok(out.to_vec())
}

/// Stream a specific MIME part directly onto `writer`. No buffering: bytes are
/// written as they arrive from IMAP.
pub async fn stream_part_bytes(
    session: &mut Session,
    uid: u32,
    part_id: &str,
    writer: &OutputStream,
) -> Result<()> {
    // Reject empty / whitespace-only part_id: BODY[] would fetch the
    // whole message, which silently bypasses the attachment contract.
    if part_id.trim().is_empty() {
        return Err(anyhow!("part_id must not be empty"));
    }
    let query = format!("BODY[{part_id}]");
    let mut stream = session
        .uid_fetch(uid.to_string(), query)
        .await
        .map_err(|e| anyhow!("uid_fetch part {part_id} for {uid} failed: {e}"))?;
    let mut written: usize = 0;
    while let Some(msg) = stream.next().await {
        let msg = msg.map_err(|e| anyhow!("fetch stream: {e}"))?;
        if let Some(body) = msg.body() {
            writer
                .write(body)
                .await
                .map_err(|e| anyhow!("channel write: {e}"))?;
            written += body.len();
        }
    }
    // A successful FETCH for a non-existent part returns no body bytes.
    // Treat zero-byte responses as not-found so the caller sees a real
    // error instead of an empty success.
    if written == 0 {
        return Err(anyhow!(
            "imap returned no bytes for BODY[{part_id}] on uid {uid} (part not found?)"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_imap::imap_proto::{Response, parser::parse_response};

    const HEADER: &[u8] = b"From: Bob Builder <bob@bob.test>\r\n\
To: Ada <ada@demo.test>, carol@carol.test\r\n\
Cc: \"Dave\" <Dave@Dave.test>\r\n\
Subject: Lunch\r\n\
Message-ID: <m1@bob.test>\r\n\
References: <root@x.test>\r\n <mid@x.test>\r\n\
In-Reply-To: <mid@x.test>\r\n\
List-Unsubscribe: <mailto:off@bob.test>\r\n\
Auto-Submitted: auto-replied\r\n\
Precedence: bulk\r\n\
Content-Type: text/plain; charset=utf-8\r\n\r\n";

    #[test]
    fn the_envelope_reads_names_recipients_references_and_list_headers() {
        let envelope = envelope_of(HEADER, b"Are you free?\r\n");
        assert_eq!(envelope.from_name.as_deref(), Some("Bob Builder"));
        assert_eq!(envelope.to, vec!["ada@demo.test", "carol@carol.test"]);
        assert_eq!(envelope.cc, vec!["dave@dave.test"]);
        assert_eq!(envelope.references, vec!["root@x.test", "mid@x.test"]);
        assert!(envelope.list, "List-Unsubscribe alone makes it a list");
        assert_eq!(envelope.auto_submitted.as_deref(), Some("auto-replied"));
        assert_eq!(envelope.precedence.as_deref(), Some("bulk"));
        assert_eq!(envelope.text.trim(), "Are you free?");
    }

    #[test]
    fn a_plain_mail_has_none_of_the_list_marks() {
        let envelope = envelope_of(
            b"From: bob@bob.test\r\nTo: ada@demo.test\r\nSubject: Hi\r\n\r\n",
            b"hello",
        );
        assert_eq!(envelope.from_name, None);
        assert!(!envelope.list);
        assert_eq!(envelope.auto_submitted, None);
        assert_eq!(envelope.precedence, None);
        assert!(envelope.references.is_empty());
    }

    #[test]
    fn the_text_stops_at_24_kib_on_a_character_boundary() {
        let text = "é".repeat(MAX_INBOUND_TEXT);
        let envelope = envelope_of(
            b"From: bob@bob.test\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n",
            text.as_bytes(),
        );
        assert_eq!(envelope.text.len(), MAX_INBOUND_TEXT);
        assert!(envelope.text.chars().all(|c| c == 'é'));
        assert_eq!(
            decoded_body_head(&envelope.text).chars().count(),
            BODY_HEAD_CHARS
        );
    }

    #[test]
    fn the_attachments_are_the_named_parts_and_the_marked_ones() {
        let raw = b"* 1 FETCH (BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"utf-8\") NIL NIL \"7BIT\" 5 1)\
(\"APPLICATION\" \"PDF\" (\"NAME\" \"menu.pdf\") NIL NIL \"BASE64\" 100)\
(\"IMAGE\" \"PNG\" NIL NIL NIL \"BASE64\" 50 NIL (\"ATTACHMENT\" (\"FILENAME\" \"photo.png\")))\
(\"APPLICATION\" \"OCTET-STREAM\" NIL NIL NIL \"BASE64\" 9 NIL (\"ATTACHMENT\" NIL)) \"MIXED\"))\r\n";
        let (_, response) = parse_response(raw).expect("a FETCH response");
        let Response::Fetch(_, attributes) = response else {
            panic!("a fetch");
        };
        let structure = attributes
            .iter()
            .find_map(|a| match a {
                async_imap::imap_proto::types::AttributeValue::BodyStructure(s) => Some(s),
                _ => None,
            })
            .expect("a body structure");
        let attachments = attachments_of(structure);
        let named: Vec<(&str, &str)> = attachments
            .iter()
            .map(|a| (a.name.as_str(), a.kind.as_str()))
            .collect();
        assert_eq!(
            named,
            vec![
                ("menu.pdf", "file"),
                ("photo.png", "image"),
                ("attachment", "file"),
            ]
        );
    }
}
