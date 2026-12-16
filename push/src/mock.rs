//! `mode: mock`: nothing leaves the worker. A send runs the same checks as in
//! live mode; one that passes them is recorded (the last [`HISTORY`]
//! messages, for `push::mock::sent`) and answers the next outcome
//! `push::mock::script` queued for its provider, else `sent`. An
//! `unregistered` answer calls `push::on-token-dead` as in live mode. A
//! record keeps the token's hash and last 6 characters, never the token. A
//! mode switch empties the record and the script.

use std::collections::VecDeque;
use std::sync::Mutex;

use crate::events::token_sha256;
use crate::types::{
    ApnsSendRequest, ApnsSendResult, FcmSendRequest, FcmSendResult, MockApns, MockFcm,
    MockScriptRequest, MockScriptResponse, MockSent, MockSentRequest, MockSentResponse, Outcome,
    Provider, ScriptedOutcome,
};

/// How much of a token a record keeps, to tell devices apart in a test.
pub const TOKEN_TAIL_CHARS: usize = 6;

fn token_tail(token: &str) -> String {
    let skip = token.chars().count().saturating_sub(TOKEN_TAIL_CHARS);
    token.chars().skip(skip).collect()
}

/// Messages kept for `push::mock::sent`; older ones are dropped.
pub const HISTORY: usize = 1_000;
/// Outcomes one provider may have queued.
pub const MAX_SCRIPT: usize = 1_000;

#[derive(Default)]
struct Inner {
    seq: u64,
    sent: VecDeque<MockSent>,
    apns: VecDeque<ScriptedOutcome>,
    fcm: VecDeque<ScriptedOutcome>,
}

impl Inner {
    fn script(&mut self, provider: Provider) -> &mut VecDeque<ScriptedOutcome> {
        match provider {
            Provider::Apns => &mut self.apns,
            Provider::Fcm => &mut self.fcm,
        }
    }

    fn counts(&self) -> MockScriptResponse {
        MockScriptResponse {
            apns: self.apns.len(),
            fcm: self.fcm.len(),
        }
    }
}

/// What a provider answers for each outcome when the script leaves it out.
fn default_answer(provider: Provider, outcome: Outcome) -> (u16, Option<&'static str>) {
    match (provider, outcome) {
        (_, Outcome::Sent) => (200, None),
        (Provider::Apns, Outcome::Unregistered) => (410, Some("Unregistered")),
        (Provider::Apns, Outcome::Retry) => (503, Some("ServiceUnavailable")),
        (Provider::Apns, Outcome::Rejected) => (400, None),
        (Provider::Fcm, Outcome::Unregistered) => (404, Some("UNREGISTERED")),
        (Provider::Fcm, Outcome::Retry) => (503, Some("UNAVAILABLE")),
        (Provider::Fcm, Outcome::Rejected) => (400, Some("INVALID_ARGUMENT")),
    }
}

struct Answer {
    outcome: Outcome,
    status: u16,
    reason: Option<String>,
    retry_after_s: Option<u64>,
    seq: u64,
}

#[derive(Default)]
pub struct MockBackend(Mutex<Inner>);

impl MockBackend {
    fn record(
        &self,
        provider: Provider,
        token: &str,
        at_ms: u64,
        apns: Option<MockApns>,
        fcm: Option<MockFcm>,
    ) -> Answer {
        let mut inner = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let scripted = inner.script(provider).pop_front();
        let outcome = scripted.as_ref().map_or(Outcome::Sent, |s| s.outcome);
        let (status, reason) = default_answer(provider, outcome);
        let status = scripted.as_ref().and_then(|s| s.status).unwrap_or(status);
        let reason = scripted
            .as_ref()
            .and_then(|s| s.reason.clone())
            .or_else(|| reason.map(str::to_owned));
        let retry_after_s = scripted.as_ref().and_then(|s| s.retry_after_s);
        inner.seq += 1;
        let seq = inner.seq;
        if inner.sent.len() == HISTORY {
            inner.sent.pop_front();
        }
        inner.sent.push_back(MockSent {
            seq,
            at_ms,
            provider,
            token_sha256: token_sha256(token),
            token_tail: token_tail(token),
            apns,
            fcm,
            outcome,
            status,
            reason: reason.clone(),
        });
        Answer {
            outcome,
            status,
            reason,
            retry_after_s,
            seq,
        }
    }

    /// A mock APNs send; `request` already passed [`crate::apns::check`].
    pub fn apns_send(&self, request: &ApnsSendRequest, at_ms: u64) -> ApnsSendResult {
        let answer = self.record(
            Provider::Apns,
            &request.token,
            at_ms,
            Some(MockApns::from(request)),
            None,
        );
        ApnsSendResult {
            apns_id: (answer.outcome == Outcome::Sent)
                .then(|| format!("00000000-0000-4000-8000-{:012x}", answer.seq)),
            outcome: answer.outcome,
            status: answer.status,
            reason: answer.reason,
            retry_after_s: answer.retry_after_s,
        }
    }

    /// A mock FCM send; `request` already passed [`crate::fcm::check`].
    pub fn fcm_send(&self, request: &FcmSendRequest, at_ms: u64) -> FcmSendResult {
        let answer = self.record(
            Provider::Fcm,
            &request.token,
            at_ms,
            None,
            Some(MockFcm::from(request)),
        );
        FcmSendResult {
            name: (answer.outcome == Outcome::Sent)
                .then(|| format!("projects/mock/messages/{}", answer.seq)),
            outcome: answer.outcome,
            status: answer.status,
            reason: answer.reason,
            retry_after_s: answer.retry_after_s,
        }
    }

    /// Forget every record and every scripted outcome (a mode switch).
    pub fn reset(&self) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Inner::default();
    }

    /// `push::mock::sent`.
    pub fn sent(&self, request: &MockSentRequest) -> MockSentResponse {
        let mut inner = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let sent = inner
            .sent
            .iter()
            .filter(|m| request.provider.is_none_or(|p| p == m.provider))
            .cloned()
            .collect();
        if request.clear {
            match request.provider {
                Some(provider) => inner.sent.retain(|m| m.provider != provider),
                None => inner.sent.clear(),
            }
        }
        MockSentResponse { sent }
    }

    /// `push::mock::script`. Outcomes past [`MAX_SCRIPT`] are dropped.
    pub fn script(&self, request: &MockScriptRequest) -> MockScriptResponse {
        let mut inner = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let script = inner.script(request.provider);
        if request.replace {
            script.clear();
        }
        let room = MAX_SCRIPT.saturating_sub(script.len());
        script.extend(request.outcomes.iter().take(room).cloned());
        inner.counts()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ApnsEnvironment, ApnsPriority, ApnsPushType};
    use serde_json::json;

    fn apns(token: &str) -> ApnsSendRequest {
        ApnsSendRequest {
            token: token.into(),
            topic: "dev.iii".into(),
            environment: ApnsEnvironment::Sandbox,
            push_type: ApnsPushType::Alert,
            priority: ApnsPriority::High,
            collapse_id: None,
            expiration_s: None,
            payload: json!({"aps": {}}).as_object().unwrap().clone(),
            caller_worker_id: None,
        }
    }

    fn fcm(token: &str) -> FcmSendRequest {
        FcmSendRequest {
            message: json!({"data": {"k": "alert"}}).as_object().unwrap().clone(),
            token: token.into(),
            validate_only: false,
            caller_worker_id: None,
        }
    }

    fn scripted(outcome: Outcome) -> ScriptedOutcome {
        ScriptedOutcome {
            outcome,
            status: None,
            reason: None,
            retry_after_s: None,
        }
    }

    fn script(
        provider: Provider,
        outcomes: Vec<ScriptedOutcome>,
        replace: bool,
    ) -> MockScriptRequest {
        MockScriptRequest {
            provider,
            outcomes,
            replace,
            caller_worker_id: None,
        }
    }

    #[test]
    fn unscripted_sends_are_sent_and_recorded_in_order() {
        let mock = MockBackend::default();
        let first = mock.apns_send(&apns("aa11"), 1);
        assert_eq!((first.outcome, first.status), (Outcome::Sent, 200));
        assert!(first.apns_id.unwrap().ends_with("000000000001"));
        let second = mock.fcm_send(&fcm("t2"), 2);
        assert_eq!(second.name.as_deref(), Some("projects/mock/messages/2"));
        let sent = mock.sent(&MockSentRequest::default()).sent;
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].apns.as_ref().unwrap().topic, "dev.iii");
        assert_eq!(sent[0].token_sha256, token_sha256("aa11"));
        assert_eq!(sent[0].token_tail, "aa11", "a short token is kept whole");
        assert_eq!(sent[1].fcm.as_ref().unwrap().message["data"]["k"], "alert");
        assert_eq!((sent[0].seq, sent[1].seq), (1, 2));
    }

    #[test]
    fn scripts_are_per_provider_and_consumed_in_order() {
        let mock = MockBackend::default();
        let counts = mock.script(&script(
            Provider::Apns,
            vec![
                scripted(Outcome::Unregistered),
                ScriptedOutcome {
                    outcome: Outcome::Retry,
                    status: Some(429),
                    reason: Some("TooManyRequests".into()),
                    retry_after_s: Some(30),
                },
            ],
            false,
        ));
        assert_eq!(counts, MockScriptResponse { apns: 2, fcm: 0 });
        assert_eq!(
            mock.fcm_send(&fcm("t"), 0).outcome,
            Outcome::Sent,
            "FCM unaffected"
        );
        let dead = mock.apns_send(&apns("aa"), 0);
        assert_eq!(
            (
                dead.outcome,
                dead.status,
                dead.reason.as_deref(),
                dead.apns_id
            ),
            (Outcome::Unregistered, 410, Some("Unregistered"), None)
        );
        let throttled = mock.apns_send(&apns("aa"), 0);
        assert_eq!(
            (throttled.outcome, throttled.status, throttled.retry_after_s),
            (Outcome::Retry, 429, Some(30))
        );
        assert_eq!(throttled.reason.as_deref(), Some("TooManyRequests"));
        assert_eq!(mock.apns_send(&apns("aa"), 0).outcome, Outcome::Sent);
    }

    #[test]
    fn a_record_keeps_only_the_tokens_hash_and_tail() {
        let mock = MockBackend::default();
        let token = "0123456789abcdef".repeat(4);
        mock.apns_send(&apns(&token), 1);
        mock.fcm_send(&fcm("fcm-registration-token:APA91bTAIL42"), 2);
        let sent = mock.sent(&MockSentRequest::default()).sent;
        assert_eq!(sent[0].token_tail, "abcdef");
        assert_eq!(sent[1].token_tail, "TAIL42");
        let text = serde_json::to_string(&sent).unwrap();
        assert!(!text.contains(&token), "{text}");
        assert!(!text.contains("APA91b"), "{text}");
    }

    #[test]
    fn reset_forgets_records_and_scripts() {
        let mock = MockBackend::default();
        mock.apns_send(&apns("aa"), 1);
        mock.script(&script(
            Provider::Apns,
            vec![scripted(Outcome::Retry)],
            false,
        ));
        mock.reset();
        assert!(mock.sent(&MockSentRequest::default()).sent.is_empty());
        assert_eq!(mock.apns_send(&apns("aa"), 2).outcome, Outcome::Sent);
        let sent = mock.sent(&MockSentRequest::default()).sent;
        assert_eq!(sent[0].seq, 1, "the sequence starts over");
    }

    #[test]
    fn replace_clears_the_script() {
        let mock = MockBackend::default();
        mock.script(&script(
            Provider::Fcm,
            vec![scripted(Outcome::Retry); 6],
            false,
        ));
        let counts = mock.script(&script(Provider::Fcm, vec![], true));
        assert_eq!(counts.fcm, 0);
        assert_eq!(mock.fcm_send(&fcm("t"), 0).outcome, Outcome::Sent);
    }

    #[test]
    fn fcm_defaults_follow_fcm() {
        let mock = MockBackend::default();
        mock.script(&script(
            Provider::Fcm,
            vec![
                scripted(Outcome::Unregistered),
                scripted(Outcome::Retry),
                scripted(Outcome::Rejected),
            ],
            false,
        ));
        let answers: Vec<_> = (0..3)
            .map(|_| {
                let r = mock.fcm_send(&fcm("t"), 0);
                (r.status, r.reason)
            })
            .collect();
        assert_eq!(
            answers,
            vec![
                (404, Some("UNREGISTERED".into())),
                (503, Some("UNAVAILABLE".into())),
                (400, Some("INVALID_ARGUMENT".into()))
            ]
        );
    }

    #[test]
    fn sent_filters_and_clears_by_provider() {
        let mock = MockBackend::default();
        mock.apns_send(&apns("aa"), 0);
        mock.fcm_send(&fcm("t"), 0);
        let apns_only = mock.sent(&MockSentRequest {
            provider: Some(Provider::Apns),
            clear: true,
            caller_worker_id: None,
        });
        assert_eq!(apns_only.sent.len(), 1);
        let rest = mock.sent(&MockSentRequest::default()).sent;
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].provider, Provider::Fcm);
    }

    #[test]
    fn history_is_bounded() {
        let mock = MockBackend::default();
        for _ in 0..HISTORY + 5 {
            mock.fcm_send(&fcm("t"), 0);
        }
        let sent = mock.sent(&MockSentRequest::default()).sent;
        assert_eq!(sent.len(), HISTORY);
        assert_eq!(sent[0].seq, 6);
    }
}
