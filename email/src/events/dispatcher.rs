//! Turns a normalized `Event` into a call of `email::on-new-mail`. iii
//! delivers the call to every observer whose filters match it; the call does
//! not wait for their targets. It also hands the mail to the control plane,
//! which gets what arrived while the machine was off too ([`super::reader`]).

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

use super::Event;
use super::new_mail::{NewMailEvent, ON_NEW_MAIL_FN};
use crate::attention::Attention;
use crate::inbound::Inbound;

#[async_trait]
pub trait EventDispatcher: Send + Sync {
    /// Calls `email::on-new-mail`: what arrives while the worker is connected.
    async fn dispatch(&self, event: Event);

    /// Hands a mail to the attention channel and the inbound report. `Err`
    /// when nobody took it: it is to be handed again.
    async fn report(&self, _event: &Event) -> Result<(), Error> {
        Ok(())
    }

    /// Ends when the control plane took where the channel sends: it is there.
    async fn linked(&self) {
        std::future::pending().await
    }

    /// The last mail of a folder the control plane has.
    async fn mark(&self, _account: &str, _folder: &str) -> Result<Option<Mark>, Error> {
        Ok(None)
    }

    async fn keep_mark(&self, _account: &str, _folder: &str, _mark: Mark) {}

    /// Every mail the account's inbox got since then (Unix ms) was handed
    /// over; `None` while some may be waiting.
    fn inbox_read(&self, _account: &str, _since: Option<i64>) {}
}

/// A place in a folder. The UIDs of another validity are other mails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub validity: u32,
    pub uid: u32,
}

fn mark_key(account: &str, folder: &str) -> String {
    format!("inbound:read:{account}:{folder}")
}

pub struct EngineDispatcher {
    iii: Arc<IIIClient>,
    attention: OnceLock<Arc<Attention>>,
    inbound: OnceLock<Arc<Inbound>>,
}

impl EngineDispatcher {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            attention: OnceLock::new(),
            inbound: OnceLock::new(),
        }
    }

    /// Feeds every new message to the attention channel as well.
    pub fn attach(&self, attention: Arc<Attention>) {
        let _ = self.attention.set(attention);
    }

    /// Feeds every new message to the inbound report as well.
    pub fn attach_inbound(&self, inbound: Arc<Inbound>) {
        let _ = self.inbound.set(inbound);
    }

    async fn state(&self, function: &str, mut request: Value) -> Result<Value, Error> {
        request["scope"] = json!("email");
        self.iii
            .call(CallRequest {
                function_id: format!("state::{function}"),
                payload: request,
                action: None,
                timeout_ms: Some(5_000),
            })
            .await
    }
}

#[async_trait]
impl EventDispatcher for EngineDispatcher {
    async fn dispatch(&self, event: Event) {
        if !self.iii.is_observed(ON_NEW_MAIL_FN) {
            return;
        }
        let (account, folder, uid) = (event.account.clone(), event.folder.clone(), event.uid);
        let payload = match serde_json::to_value(NewMailEvent::from(event)) {
            Ok(payload) => payload,
            Err(e) => {
                tracing::warn!(
                    %account,
                    %folder,
                    uid,
                    error = %e,
                    "email::on-new-mail event did not serialize"
                );
                return;
            }
        };
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(ON_NEW_MAIL_FN, payload)
        };
        if let Err(e) = self.iii.call(request).await {
            tracing::warn!(
                %account,
                %folder,
                uid,
                error = %e,
                "email::on-new-mail call failed"
            );
        }
    }

    async fn report(&self, event: &Event) -> Result<(), Error> {
        // A mail answers a delivered item or is for the person, never both.
        if let Some(attention) = self.attention.get() {
            attention.on_mail(event).await?;
        }
        if let Some(inbound) = self.inbound.get() {
            inbound.on_mail(event).await?;
        }
        Ok(())
    }

    async fn linked(&self) {
        match self.attention.get() {
            Some(attention) => attention.linked().await,
            None => std::future::pending().await,
        }
    }

    async fn mark(&self, account: &str, folder: &str) -> Result<Option<Mark>, Error> {
        let value = self
            .state("get", json!({ "key": mark_key(account, folder) }))
            .await?;
        Ok(serde_json::from_value(value).ok())
    }

    async fn keep_mark(&self, account: &str, folder: &str, mark: Mark) {
        let request = json!({ "key": mark_key(account, folder), "value": mark });
        if let Err(e) = self.state("set", request).await {
            tracing::warn!(%account, %folder, error = %e, "the last mail read was not saved");
        }
    }

    fn inbox_read(&self, account: &str, since: Option<i64>) {
        if let Some(inbound) = self.inbound.get() {
            inbound.inbox_read(account, since.is_some());
        }
        if let Some(attention) = self.attention.get() {
            attention.inbox_read(account, since);
        }
    }
}
