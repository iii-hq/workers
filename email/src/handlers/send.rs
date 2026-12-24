use iii_sdk::{IIIClient, RegisterFunction, errors::Error};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;

use crate::configuration::ConfigCell;
use crate::provider::credential::login_with_refresh;
use crate::provider::smtp::{Attachment, AttachmentSource};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SendReq {
    pub account: String,
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    pub subject: String,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct SendResp {
    /// The mail server's answer, often with the id it queued the mail under.
    message_id: String,
    /// The `Message-ID` header the mail carries, which replies refer to.
    header_message_id: String,
}

pub fn register(iii: &Arc<IIIClient>, cell: &ConfigCell) {
    let cell = cell.clone();
    let iii_inner = iii.clone();
    iii.register_function(
        "email::send",
        RegisterFunction::new_async(move |req: SendReq| {
            let cell = cell.clone();
            let iii = iii_inner.clone();
            async move {
                let cfg = cell.read().await.clone();
                if req.to.is_empty() {
                    return Err(Error::Handler(
                        json!({"code":"E601","message":"at least one recipient required in `to`"})
                            .to_string(),
                    ));
                }
                if req.html.is_none() && req.text.is_none() {
                    return Err(Error::Handler(
                        json!({"code":"E604","message":"provide at least one of `html` or `text`"})
                            .to_string(),
                    ));
                }
                let total = req.to.len() + req.cc.len() + req.bcc.len();
                if total > cfg.limits.max_recipients {
                    return Err(Error::Handler(
                        json!({
                            "code":"E602",
                            "message":format!("recipient count {} exceeds max {}", total, cfg.limits.max_recipients)
                        }).to_string(),
                    ));
                }

                let acct = cfg.accounts.get(&req.account).ok_or_else(|| {
                    Error::Handler(
                        json!({"code":"E600","message":format!("unknown account `{}`", req.account)})
                            .to_string(),
                    )
                })?;
                let smtp_cfg = acct.smtp.as_ref().ok_or_else(|| {
                    Error::Handler(
                        json!({"code":"E603","message":format!("account `{}` has no smtp transport configured", req.account)})
                            .to_string(),
                    )
                })?;

                // Validate attachment sizes up-front before any network call.
                let max_bytes = cfg.limits.max_attachment_bytes;
                for a in &req.attachments {
                    let AttachmentSource::Base64(ref b) = a.source;
                    // Base64 inflates by ~4/3 → conservative check on decoded size.
                    let approx = b.len() * 3 / 4;
                    if approx > max_bytes {
                        return Err(Error::Handler(
                            json!({
                                "code":"E605",
                                "message":format!("attachment `{}` exceeds max {} bytes", a.filename, max_bytes)
                            }).to_string(),
                        ));
                    }
                }

                let timeout_ms = cfg.limits.send_timeout_ms;
                let sent = login_with_refresh(
                    &req.account,
                    "E620",
                    smtp_cfg.credential(),
                    smtp_cfg.username.as_deref(),
                    || crate::provider::fetch_vault_credential(&iii, &req.account, "smtp"),
                    |cred| {
                        let req = &req;
                        async move {
                            crate::provider::smtp::send(&acct.from, smtp_cfg, &cred, req, timeout_ms)
                                .await
                        }
                    },
                )
                .await?;

                Ok::<_, Error>(SendResp {
                    message_id: sent.reply,
                    header_message_id: sent.header_message_id,
                })
            }
        })
        .description(
            "Send an email via the account's SMTP transport; provide `html`, `text` or both. \
             The SMTP login comes from the account's `smtp.username` / `smtp.password` \
             configuration, else from `auth::get_token` under provider key `email::<account>` \
             (a password, or an OAuth access token sent with XOAUTH2). Returns { message_id, \
             header_message_id }: the server's answer, and the Message-ID header replies refer to.",
        ),
    );
}
