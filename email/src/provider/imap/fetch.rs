//! IMAP FETCH helpers. Header summaries for list/idle, full body for get,
//! body-part streaming for attachment::get. All functions take `&mut Session`
//! so the caller owns serialization across the half-duplex IMAP socket.

use anyhow::{Result, anyhow};
use async_imap::imap_proto::{MailboxDatum, Response, Status};
use bytes::BytesMut;
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use iii_sdk::OutputStream;
use mail_parser::MessageParser;
use schemars::JsonSchema;
use serde::Serialize;
use std::fmt::Debug;
use tokio::io::{AsyncRead, AsyncWrite};

use super::Session;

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
}

/// The UIDs above `high_water`, oldest first, or `None` when the server
/// refused the search. A connection that ends before the search is done is an
/// error. (`Session::uid_search` gives no UIDs for either.)
pub async fn uids_above<T>(
    session: &mut async_imap::Session<T>,
    high_water: u32,
) -> Result<Option<Vec<u32>>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    Ok(search_above(session, high_water).await?.ok())
}

/// [`uids_above`], with what the server said when it refused the search.
pub async fn search_above<T>(
    session: &mut async_imap::Session<T>,
    high_water: u32,
) -> Result<Result<Vec<u32>, String>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let query = format!("UID {}:*", high_water.saturating_add(1));
    let mut found = search(session, &query).await?;
    if let Ok(uids) = &mut found {
        // `n:*` always matches the highest UID (RFC 3501 §6.4.8).
        uids.retain(|uid| *uid > high_water);
    }
    Ok(found)
}

/// The UIDs that match `query`, oldest first, or what the server said when it
/// refused the search. The errors leave the query out: it may name a mail.
pub async fn search<T>(
    session: &mut async_imap::Session<T>,
    query: &str,
) -> Result<Result<Vec<u32>, String>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let id = session
        .run_command(format!("UID SEARCH {query}"))
        .await
        .map_err(|e| anyhow!("UID SEARCH failed: {e}"))?;
    let mut uids = Vec::new();
    while let Some(response) = session.read_response().await {
        let response = response.map_err(|e| anyhow!("UID SEARCH failed: {e}"))?;
        match response.parsed() {
            Response::MailboxData(MailboxDatum::Search(found)) => uids.extend(found),
            Response::Done {
                tag,
                status,
                code,
                information,
            } if *tag == id => {
                if *status != Status::Ok {
                    return Ok(Err(format!("code: {code:?}, info: {information:?}")));
                }
                uids.sort_unstable();
                uids.dedup();
                return Ok(Ok(uids));
            }
            _ => {}
        }
    }
    Err(anyhow!("connection lost during UID SEARCH"))
}

/// What the server sent about `uid`; a fetch it answered with nothing (a
/// `NO`, which the fetch stream does not report as an error, or a message
/// already gone) gives a summary with every field empty.
pub async fn header_summary<T>(
    session: &mut async_imap::Session<T>,
    uid: u32,
) -> Result<HeaderSummary>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    Ok(fetch_summary(session, uid).await?.0)
}

/// `uid`'s headers, or `None` when the server sent none. A `FETCH` without
/// them is not an answer to this: a flags update of that message, say, before
/// the connection ends, which the fetch stream does not report as an error.
pub async fn fetched_headers<T>(
    session: &mut async_imap::Session<T>,
    uid: u32,
) -> Result<Option<HeaderSummary>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let (summary, has_headers) = fetch_summary(session, uid).await?;
    Ok(has_headers.then_some(summary))
}

/// What the server sent about `uid`, and whether its headers were in it.
async fn fetch_summary<T>(
    session: &mut async_imap::Session<T>,
    uid: u32,
) -> Result<(HeaderSummary, bool)>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let query = "(UID FLAGS INTERNALDATE RFC822.HEADER BODY.PEEK[TEXT]<0.512>)";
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
    };

    let mut has_headers = false;
    while let Some(msg) = stream.next().await {
        let msg = msg.map_err(|e| anyhow!("fetch stream: {e}"))?;
        // Unsolicited FETCH responses about other messages can arrive too.
        if msg.uid != Some(uid) {
            continue;
        }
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
        if let Some(header_bytes) = msg.header() {
            has_headers = true;
            if let Some(parsed) = MessageParser::default().parse(header_bytes) {
                summary.message_id = parsed.message_id().map(|s| s.to_string());
                summary.from = parsed
                    .from()
                    .and_then(|addrs| addrs.first())
                    .and_then(|a| a.address.as_ref().map(|s| s.to_string()));
                summary.subject = parsed.subject().map(|s| s.to_string());
            }
        }
        // BODY.PEEK[TEXT]<0.512> — short snippet.
        if let Some(text_section) = msg.text() {
            let s = String::from_utf8_lossy(text_section).to_string();
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                summary.snippet = Some(trimmed.chars().take(200).collect());
            }
        }
    }

    Ok((summary, has_headers))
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
        .uid_fetch(uid.to_string(), query.as_str())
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
