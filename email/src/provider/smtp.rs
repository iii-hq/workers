use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use iii_sdk::errors::Error;
use lettre::{
    AsyncTransport, Tokio1Executor,
    message::{
        Attachment as LAttach, Mailbox, Message, MultiPart, SinglePart, header::ContentType,
    },
    transport::smtp::{
        AsyncSmtpTransport, AsyncSmtpTransportBuilder,
        authentication::{Credentials, DEFAULT_MECHANISMS, Mechanism},
    },
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

use crate::config::SmtpConfig;
use crate::handlers::send::SendReq;
use crate::provider::credential::{Credential, LoginError};

#[derive(Debug, Deserialize, JsonSchema, Clone)]
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    pub source: AttachmentSource,
}

#[derive(Debug, Deserialize, JsonSchema, Clone)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AttachmentSource {
    /// Inline base64 bytes.
    // Bounces the full payload through the engine; a stream-source variant fed
    // by a `storage` worker upload is the intended path for large files.
    Base64(String),
}

/// What became of a mail that was sent.
pub struct Sent {
    /// The server's answer to it, often with the id it queued the mail under.
    pub reply: String,
    /// The `Message-ID` header the mail carries.
    pub header_message_id: String,
}

pub async fn send(
    from: &str,
    cfg: &SmtpConfig,
    cred: &Credential,
    req: &SendReq,
    timeout_ms: u64,
) -> Result<Sent, LoginError> {
    // `starttls: false` is plain text end to end: a bearer token would cross
    // the network readable. A password keeps working there as before.
    if cred.is_oauth() && !cfg.starttls {
        return Err(LoginError::Failed(Error::Handler(
            json!({
                "code": "E615",
                "message": "an OAuth access token is not sent over plain SMTP; set smtp.starttls: true",
            })
            .to_string(),
        )));
    }
    let message = build_message(from, req)?;
    let header_message_id = message
        .headers()
        .get_raw("Message-ID")
        .unwrap_or_default()
        .to_string();
    let builder = if cfg.starttls {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&cfg.host).map_err(|e| {
            Error::Handler(json!({"code":"E609","message":e.to_string()}).to_string())
        })?
    } else {
        // starttls: false → plain SMTP. `builder_dangerous` skips implicit
        // TLS. Operators opting out of starttls are expected to be on a
        // trusted network (loopback / VPN / private VLAN).
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&cfg.host)
    };
    let reply = deliver(builder.port(cfg.port), cred, message, timeout_ms).await?;
    Ok(Sent {
        reply,
        header_message_id,
    })
}

/// Builds the MIME message `email::send` describes.
pub fn build_message(from: &str, req: &SendReq) -> Result<Message, Error> {
    let from_mb: Mailbox = from.parse().map_err(|e| {
        Error::Handler(
            json!({"code":"E609","message":format!("invalid from address `{from}`: {e}")})
                .to_string(),
        )
    })?;

    // Replies name the mail by this header, so it is ours rather than one the
    // server may add and never tell.
    // With a letter outside ASCII the header would be sent encoded, which is
    // no Message-ID and not the one the caller gets.
    let domain = match from_mb.email.domain() {
        domain if domain.is_ascii() => domain,
        _ => "email.invalid",
    };
    let message_id = format!("<{}@{domain}>", uuid::Uuid::new_v4());
    let mut builder = Message::builder()
        .message_id(Some(message_id))
        .from(from_mb)
        .subject(req.subject.clone());

    for addr in &req.to {
        builder = builder.to(parse_addr("to", addr)?);
    }
    for addr in &req.cc {
        builder = builder.cc(parse_addr("cc", addr)?);
    }
    for addr in &req.bcc {
        builder = builder.bcc(parse_addr("bcc", addr)?);
    }
    if let Some(ref reply) = req.reply_to {
        builder = builder.reply_to(parse_addr("reply_to", reply)?);
    }
    if let Some(ref irt) = req.in_reply_to {
        builder = builder.in_reply_to(irt.clone());
    }
    if !req.references.is_empty() {
        builder = builder.references(req.references.join(" "));
    }

    let body_part = build_body(req.html.as_deref(), req.text.as_deref())?;

    let multipart = if req.attachments.is_empty() {
        body_part
    } else {
        let mut mp = MultiPart::mixed().multipart(into_multipart(body_part));
        for a in &req.attachments {
            mp = mp.singlepart(build_attachment_part(a)?);
        }
        mp
    };

    builder.multipart(multipart).map_err(|e| {
        Error::Handler(json!({"code":"E609","message":format!("build message: {e}")}).to_string())
    })
}

/// Logs in with `cred` over the transport `builder` describes and hands
/// `message` over. [`send`] chooses the transport, refusing a token over
/// plain text; tests drive the login exchange against plain-text fakes here.
/// Call [`send`] instead: this takes the transport as given.
#[doc(hidden)]
pub async fn deliver(
    builder: AsyncSmtpTransportBuilder,
    cred: &Credential,
    message: Message,
    timeout_ms: u64,
) -> Result<String, LoginError> {
    let (creds, mechanisms) = match cred {
        Credential::Password { username, password } => (
            Credentials::new(username.clone(), password.clone()),
            DEFAULT_MECHANISMS.to_vec(),
        ),
        Credential::OAuth {
            username,
            access_token,
            ..
        } => (
            Credentials::new(username.clone(), access_token.clone()),
            vec![Mechanism::Xoauth2],
        ),
    };
    let transport: AsyncSmtpTransport<Tokio1Executor> = builder
        .credentials(creds)
        .authentication(mechanisms)
        .timeout(Some(Duration::from_millis(timeout_ms)))
        .build();

    // A password login keeps the error it always had; only a token can be
    // renewed, so only a token login tells a refusal apart.
    let oauth = cred.is_oauth();
    let response = transport.send(message).await.map_err(|e| {
        let message = if oauth && is_xoauth2_error_challenge(&e) {
            "smtp XOAUTH2 login refused: the server answered with an error challenge".to_string()
        } else {
            format!("smtp send failed: {e}")
        };
        let err = Error::Handler(json!({"code":"E620","message":message}).to_string());
        if oauth && is_refused_login(&e) {
            LoginError::Refused(err)
        } else {
            LoginError::Failed(err)
        }
    })?;

    // lettre returns the SMTP response; extract the queued Message-ID if the
    // server included one, otherwise synthesize from response code+message.
    let message_id = response
        .message()
        .next()
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}", response.code()));

    Ok(message_id)
}

/// Whether the server refused the login itself: a `534`/`535` reply
/// (RFC 4954 §6), or the `334` error challenge Gmail sends first for a bad
/// `XOAUTH2` token. Both happen during `AUTH`, before any mail is handed
/// over, so trying again cannot send a message twice.
fn is_refused_login(e: &lettre::transport::smtp::Error) -> bool {
    let code = e.status().map(|c| c.to_string());
    matches!(code.as_deref(), Some("534" | "535")) || is_xoauth2_error_challenge(e)
}

/// lettre's `XOAUTH2` does not answer a `334` challenge; it gives up with this
/// client error, which during an `XOAUTH2` login only `AUTH` can raise. The loopback test of a
/// refused token fails if lettre changes the wording.
fn is_xoauth2_error_challenge(e: &lettre::transport::smtp::Error) -> bool {
    e.is_client() && e.to_string().contains("does not expect a challenge")
}

fn parse_addr(field: &str, addr: &str) -> Result<Mailbox, Error> {
    addr.parse::<Mailbox>().map_err(|e| {
        Error::Handler(
            json!({"code":"E609","message":format!("invalid {field} address `{addr}`: {e}")})
                .to_string(),
        )
    })
}

fn build_body(html: Option<&str>, text: Option<&str>) -> Result<MultiPart, Error> {
    let mp = match (html, text) {
        (Some(h), Some(t)) => MultiPart::alternative()
            .singlepart(
                SinglePart::builder()
                    .header(ContentType::TEXT_PLAIN)
                    .body(t.to_string()),
            )
            .singlepart(
                SinglePart::builder()
                    .header(ContentType::TEXT_HTML)
                    .body(h.to_string()),
            ),
        (Some(h), None) => MultiPart::alternative().singlepart(
            SinglePart::builder()
                .header(ContentType::TEXT_HTML)
                .body(h.to_string()),
        ),
        (None, Some(t)) => MultiPart::alternative().singlepart(
            SinglePart::builder()
                .header(ContentType::TEXT_PLAIN)
                .body(t.to_string()),
        ),
        (None, None) => unreachable!("handler validates body presence"),
    };
    Ok(mp)
}

fn into_multipart(mp: MultiPart) -> MultiPart {
    mp
}

fn build_attachment_part(a: &Attachment) -> Result<SinglePart, Error> {
    let ct: ContentType = a.content_type.parse().map_err(|e| {
        Error::Handler(
            json!({
                "code":"E609",
                "message":format!("invalid attachment content_type `{}`: {e}", a.content_type)
            })
            .to_string(),
        )
    })?;
    // E626 distinguishes "malformed base64 payload" from E605 which is
    // reserved for size-limit violations.
    let bytes = match &a.source {
        AttachmentSource::Base64(s) => B64.decode(s.as_bytes()).map_err(|e| {
            Error::Handler(
                json!({"code":"E626","message":format!("attachment `{}` base64 decode failed: {e}", a.filename)}).to_string(),
            )
        })?,
    };

    Ok(LAttach::new(a.filename.clone()).body(bytes, ct))
}
