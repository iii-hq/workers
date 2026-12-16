//! The worker's state: the configuration in force, the provider clients built
//! from it, the mock backend and where events go. Function handlers call
//! [`Push`]; a configuration change calls [`Push::apply`].

use std::sync::{Arc, RwLock};
use std::time::Duration;

use crate::apns::{self, ApnsClient, ApnsSettings};
use crate::clock::SharedClock;
use crate::config::PushConfig;
use crate::error::PushError;
use crate::events::{EventSink, token_sha256};
use crate::fcm::{self, FcmClient, FcmSettings};
use crate::http::{TrustAnchors, apns_client, google_client};
use crate::mock::MockBackend;
use crate::secrets::SecretCache;
use crate::types::{
    ApnsSendRequest, ApnsSendResult, ApnsStatus, FcmSendRequest, FcmSendResult, FcmStatus, Mode,
    Outcome, Provider, StatusResponse, TokenDeadEvent,
};

struct Active {
    config: PushConfig,
    apns: Option<Arc<ApnsClient>>,
    fcm: Option<Arc<FcmClient>>,
}

pub struct Push {
    active: RwLock<Arc<Active>>,
    mock: MockBackend,
    events: Arc<dyn EventSink>,
    secrets: Arc<SecretCache>,
    clock: SharedClock,
    anchors: TrustAnchors,
}

impl Push {
    pub fn new(
        config: PushConfig,
        secrets: Arc<SecretCache>,
        events: Arc<dyn EventSink>,
        clock: SharedClock,
        anchors: TrustAnchors,
    ) -> Result<Self, String> {
        let push = Self {
            active: RwLock::new(Arc::new(Active {
                config: PushConfig::default(),
                apns: None,
                fcm: None,
            })),
            mock: MockBackend::default(),
            events,
            secrets,
            clock,
            anchors,
        };
        push.apply(config)?;
        Ok(push)
    }

    fn active(&self) -> Arc<Active> {
        self.active
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Put `config` in force. A provider whose settings did not change keeps
    /// its client, and with it its token (APNs throttles provider token
    /// refreshes); a new `request_timeout_ms` only swaps its HTTP client. A
    /// mode switch empties the mock record and script.
    pub fn apply(&self, config: PushConfig) -> Result<(), String> {
        config.validate()?;
        let current = self.active();
        let timeout = Duration::from_millis(config.request_timeout_ms);
        let same_timeout = current.config.request_timeout_ms == config.request_timeout_ms;

        let mut apns_http = None;
        let apns = match &config.apns {
            None => None,
            Some(section) => {
                let settings = ApnsSettings::from_config(section)?;
                match &current.apns {
                    Some(client) if client.settings() == &settings => {
                        if !same_timeout {
                            apns_http =
                                Some((client.clone(), apns_client(timeout, &self.anchors)?));
                        }
                        Some(client.clone())
                    }
                    _ => Some(Arc::new(ApnsClient::new(
                        settings,
                        apns_client(timeout, &self.anchors)?,
                        self.secrets.clone(),
                        self.clock.clone(),
                    ))),
                }
            }
        };
        let mut fcm_http = None;
        let fcm = match &config.fcm {
            None => None,
            Some(section) => {
                let settings = FcmSettings::from_config(section)?;
                match &current.fcm {
                    Some(client) if client.settings() == &settings => {
                        if !same_timeout {
                            fcm_http =
                                Some((client.clone(), google_client(timeout, &self.anchors)?));
                        }
                        Some(client.clone())
                    }
                    _ => Some(Arc::new(FcmClient::new(
                        settings,
                        google_client(timeout, &self.anchors)?,
                        self.secrets.clone(),
                        self.clock.clone(),
                    ))),
                }
            }
        };
        // Nothing can fail past this point.
        if let Some((client, http)) = apns_http {
            client.set_http(http);
        }
        if let Some((client, http)) = fcm_http {
            client.set_http(http);
        }
        let mode_changed = current.config.mode != config.mode;
        *self.active.write().unwrap_or_else(|p| p.into_inner()) =
            Arc::new(Active { config, apns, fcm });
        if mode_changed {
            self.mock.reset();
        }
        Ok(())
    }

    pub fn mode(&self) -> Mode {
        self.active().config.mode
    }

    pub fn mock(&self) -> &MockBackend {
        &self.mock
    }

    pub fn secrets(&self) -> &SecretCache {
        &self.secrets
    }

    pub async fn apns_send(&self, request: &ApnsSendRequest) -> Result<ApnsSendResult, PushError> {
        let active = self.active();
        let result = match active.config.mode {
            Mode::Mock => match apns::check(request, self.clock.now_s()) {
                Some(refused) => refused,
                None => self.mock.apns_send(request, self.clock.now_ms()),
            },
            Mode::Live => {
                let client = active.apns.as_ref().ok_or_else(|| {
                    PushError::not_configured("apns is not in the push configuration")
                })?;
                client.send(request).await?
            }
        };
        self.after_send(
            Provider::Apns,
            &request.token,
            result.outcome,
            result.status,
            result.reason.as_deref(),
        );
        Ok(result)
    }

    pub async fn fcm_send(&self, request: &FcmSendRequest) -> Result<FcmSendResult, PushError> {
        let active = self.active();
        let result = match active.config.mode {
            Mode::Mock => match fcm::check(request) {
                Some(refused) => refused,
                None => self.mock.fcm_send(request, self.clock.now_ms()),
            },
            Mode::Live => {
                let client = active.fcm.as_ref().ok_or_else(|| {
                    PushError::not_configured("fcm is not in the push configuration")
                })?;
                client.send(request).await?
            }
        };
        self.after_send(
            Provider::Fcm,
            &request.token,
            result.outcome,
            result.status,
            result.reason.as_deref(),
        );
        Ok(result)
    }

    /// Log the outcome (by the token's hash, never the token) and announce a
    /// dead token. The announcement is fire-and-forget: one lost on the way
    /// costs nothing lasting, since the next send to that token is
    /// `unregistered` again and announces it again.
    fn after_send(
        &self,
        provider: Provider,
        token: &str,
        outcome: Outcome,
        status: u16,
        reason: Option<&str>,
    ) {
        let hash = token_sha256(token);
        let token_ref = &hash[..12];
        match outcome {
            Outcome::Sent => tracing::debug!(provider = provider.as_str(), token_ref, "sent"),
            _ => tracing::info!(
                provider = provider.as_str(),
                token_ref,
                ?outcome,
                status,
                reason = reason.unwrap_or_default(),
                "not sent"
            ),
        }
        if outcome == Outcome::Unregistered {
            self.events.token_dead(TokenDeadEvent {
                provider,
                token_sha256: hash,
                reason: reason.unwrap_or("Unregistered").to_owned(),
                at_ms: self.clock.now_ms(),
                caller_worker_id: None,
            });
        }
    }

    pub async fn status(&self) -> StatusResponse {
        let active = self.active();
        let (jwt_age_s, apns_key_error) = match &active.apns {
            Some(client) => (client.jwt_age_s().await, client.key_error().await),
            None => (None, None),
        };
        let (token_age_s, fcm_key_error) = match &active.fcm {
            Some(client) => (client.token_age_s().await, client.key_error().await),
            None => (None, None),
        };
        StatusResponse {
            mode: active.config.mode,
            apns: ApnsStatus {
                configured: active.config.apns.is_some(),
                jwt_age_s,
                key_error: apns_key_error,
            },
            fcm: FcmStatus {
                configured: active.config.fcm.is_some(),
                token_age_s,
                key_error: fcm_key_error,
            },
        }
    }
}
