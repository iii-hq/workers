//! A person's control of a session: a short lease the app renews while
//! somebody drives from their phone. While it is live, callers without the
//! token are refused, and only its holder may reshape the desktop. It lives
//! in memory only, so a worker restart frees every desktop (and the sandbox
//! bootstrap puts it back to its own size).

use std::sync::{Arc, Weak};
use std::time::Duration;

use iii_sdk::errors::Error;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::{Session, now_ms};
use crate::driver::Screen;
use crate::events::{ControlChangedEvent, Emitter, EventKind};

pub const DEFAULT_LEASE_MS: u64 = 60_000;
pub const MIN_LEASE_MS: u64 = 5_000;
pub const MAX_LEASE_MS: u64 = 120_000;

/// How often a held lease is checked for having lapsed.
#[cfg(not(test))]
const LAPSE_POLL: Duration = Duration::from_millis(500);
#[cfg(test)]
const LAPSE_POLL: Duration = Duration::from_millis(5);

/// What an agent is told while a person drives the desktop.
pub const PERSON_IN_CONTROL: &str = "PERSON_IN_CONTROL: a person has taken control of this desktop, \
     so nothing was done. Wait and try again later; do not open another session to get around it.";

struct Lease {
    token: String,
    until: Instant,
}

impl Lease {
    fn live(&self) -> bool {
        Instant::now() < self.until
    }
}

/// The session's lease and the task that notices it lapsing.
#[derive(Default)]
pub(super) struct Control {
    lease: Option<Lease>,
    watcher: Option<JoinHandle<()>>,
    /// The session is shutting down: no new lease, so no task outlives it.
    closed: bool,
}

/// What [`Session::take_control`] granted.
#[derive(Debug)]
pub struct Grant {
    pub token: String,
    pub until_ms: i64,
    pub screen: Screen,
}

/// An error whose code and message prefix are both `code`, so a caller can
/// tell it apart wherever only the message survives.
fn refusal(code: &str, message: &str) -> Error {
    Error::Remote {
        code: code.to_string(),
        message: message.to_string(),
        stacktrace: None,
    }
}

fn held() -> Error {
    refusal(
        "CONTROL_HELD",
        "CONTROL_HELD: somebody else is in control of this desktop; try again once they release it",
    )
}

impl Session {
    fn control(&self) -> std::sync::MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether a person holds a live lease.
    pub fn controlled(&self) -> bool {
        self.control().lease.as_ref().is_some_and(Lease::live)
    }

    /// The gate of everything an agent does to the desktop or reads from it:
    /// open without a live lease, and to the lease's own token.
    pub fn refuse_without_control(&self, token: Option<&str>) -> Result<(), Error> {
        match &self.control().lease {
            Some(lease) if lease.live() && token != Some(lease.token.as_str()) => {
                Err(refusal("PERSON_IN_CONTROL", PERSON_IN_CONTROL))
            }
            _ => Ok(()),
        }
    }

    /// The gate of what only the person in control may do: a live lease, and
    /// its token.
    pub fn require_control(&self, token: Option<&str>) -> Result<(), Error> {
        match &self.control().lease {
            Some(lease) if lease.live() => {
                if token == Some(lease.token.as_str()) {
                    Ok(())
                } else {
                    Err(held())
                }
            }
            _ => Err(refusal(
                "CONTROL_REQUIRED",
                "CONTROL_REQUIRED: take control of this desktop first (computer::control::take)",
            )),
        }
    }

    /// Renew the live lease `token` holds; `None` when no lease is live.
    fn renew(&self, token: Option<&str>, ttl: Duration) -> Option<Result<Grant, Error>> {
        let mut control = self.control();
        let lease = control.lease.as_mut().filter(|l| l.live())?;
        if token != Some(lease.token.as_str()) {
            return Some(Err(held()));
        }
        lease.until = Instant::now() + ttl;
        self.touch();
        Some(Ok(Grant {
            token: lease.token.clone(),
            until_ms: now_ms() + ttl.as_millis() as i64,
            screen: self.screen(),
        }))
    }

    /// Take control, or renew it with the current `token`. A first take waits
    /// for an act in flight (`act_lock`), so none lands under the person's
    /// hands; a renewal never waits.
    pub async fn take_control(
        self: &Arc<Self>,
        emitter: &Arc<Emitter>,
        token: Option<&str>,
        lease_ms: Option<u64>,
    ) -> Result<Grant, Error> {
        let ttl = Duration::from_millis(
            lease_ms
                .unwrap_or(DEFAULT_LEASE_MS)
                .clamp(MIN_LEASE_MS, MAX_LEASE_MS),
        );
        if let Some(renewed) = self.renew(token, ttl) {
            return renewed;
        }
        let _act = self.act_lock.lock().await;
        if let Some(renewed) = self.renew(token, ttl) {
            return renewed;
        }
        // A lapsed lease nobody noticed yet ends first, as it would have.
        if self.control().lease.is_some() {
            self.end_control(emitter).await;
        }
        let token = tokio_tungstenite::tungstenite::handshake::client::generate_key();
        {
            let mut control = self.control();
            if control.closed {
                return Err(Error::Handler(format!("session {} was stopped", self.id)));
            }
            control.lease = Some(Lease {
                token: token.clone(),
                until: Instant::now() + ttl,
            });
            let watcher = tokio::spawn(watch(Arc::downgrade(self), emitter.clone()));
            if let Some(old) = control.watcher.replace(watcher) {
                old.abort();
            }
        }
        self.touch();
        self.announce_control(emitter, true).await;
        Ok(Grant {
            token,
            until_ms: now_ms() + ttl.as_millis() as i64,
            screen: self.screen(),
        })
    }

    /// Give control back. Only the live lease's own token releases it.
    pub async fn release_control(&self, emitter: &Arc<Emitter>, token: &str) -> bool {
        let _act = self.act_lock.lock().await;
        if self.require_control(Some(token)).is_err() {
            return false;
        }
        if let Some(watcher) = self.control().watcher.take() {
            watcher.abort();
        }
        self.touch();
        self.end_control(emitter).await;
        true
    }

    /// Drop the lease, put the desktop back to its own size and say so. The
    /// caller holds `act_lock`.
    async fn end_control(&self, emitter: &Arc<Emitter>) {
        self.control().lease = None;
        if let Err(e) = self.restore_size().await {
            tracing::warn!(session = %self.id, error = %e, "the desktop kept the person's size");
        }
        self.announce_control(emitter, false).await;
    }

    async fn announce_control(&self, emitter: &Emitter, controlled: bool) {
        emitter
            .emit(
                EventKind::ControlChanged,
                &ControlChangedEvent {
                    session_id: self.id.clone(),
                    controlled,
                    timestamp: now_ms(),
                },
            )
            .await;
    }

    /// No lease from here on, and no watcher left behind.
    pub(super) fn close_control(&self) {
        let mut control = self.control();
        control.closed = true;
        control.lease = None;
        if let Some(watcher) = control.watcher.take() {
            watcher.abort();
        }
    }

    /// Make the current lease lapse now (the shortest real one is 5 s).
    #[cfg(test)]
    pub(crate) fn expire_control(&self) {
        if let Some(lease) = &mut self.control().lease {
            lease.until = Instant::now();
        }
    }
}

/// End the lease once it lapses. Holds the session weakly: a stopped one is
/// never kept alive by its own lease.
async fn watch(session: Weak<Session>, emitter: Arc<Emitter>) {
    loop {
        tokio::time::sleep(LAPSE_POLL).await;
        let Some(session) = session.upgrade() else {
            return;
        };
        let lapsed = session.control().lease.as_ref().map(|l| !l.live());
        match lapsed {
            None => return,
            Some(false) => {}
            Some(true) => {
                let _act = session.act_lock.lock().await;
                if session.control().lease.as_ref().is_some_and(|l| !l.live()) {
                    session.end_control(&emitter).await;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::act;
    use crate::test_support::{code, recording_emitter, session_with};
    use std::sync::atomic::Ordering;

    fn click(token: Option<&str>) -> act::ActInput {
        serde_json::from_value(serde_json::json!({
            "session_id": "c1", "action": "click", "x": 5, "y": 5, "control_token": token
        }))
        .unwrap()
    }

    fn message(e: Error) -> String {
        match e {
            Error::Remote { message, .. } => message,
            other => panic!("expected Error::Remote, got {other}"),
        }
    }

    async fn wait_until(mut cond: impl FnMut() -> bool) {
        for _ in 0..400 {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("timed out");
    }

    #[tokio::test]
    async fn one_holder_at_a_time_and_only_its_token_renews_or_releases() {
        let (s, _) = session_with(None);
        let (emitter, events) = recording_emitter();
        let first = s.take_control(&emitter, None, None).await.unwrap();
        assert!(first.token.len() >= 20 && s.controlled());
        assert!(first.until_ms - now_ms() > 55_000);
        assert_eq!(first.screen.width, 1280);
        for token in [None, Some("guess")] {
            let e = s.take_control(&emitter, token, None).await.unwrap_err();
            assert_eq!(code(e.clone()), "CONTROL_HELD");
            assert!(message(e).starts_with("CONTROL_HELD:"));
        }
        // Renewed with the same token, clamped, and announced once.
        let renewed = s
            .take_control(&emitter, Some(&first.token), Some(1))
            .await
            .unwrap();
        assert_eq!(renewed.token, first.token);
        assert!((4_000..=5_000).contains(&(renewed.until_ms - now_ms())));
        let long = s
            .take_control(&emitter, Some(&first.token), Some(u64::MAX))
            .await
            .unwrap();
        assert!(long.until_ms - now_ms() <= 120_000);
        assert!(!s.release_control(&emitter, "guess").await);
        assert!(s.controlled());
        assert!(s.release_control(&emitter, &first.token).await);
        assert!(!s.controlled());
        assert!(!s.release_control(&emitter, &first.token).await);
        let second = s.take_control(&emitter, None, None).await.unwrap();
        assert_ne!(second.token, first.token);
        assert_eq!(events.controlled(), vec![true, false, true]);
        s.shutdown().await;
    }

    #[tokio::test]
    async fn only_the_holder_acts_while_a_lease_lives_and_errors_never_show_tokens() {
        let (s, d) = session_with(None);
        let (emitter, events) = recording_emitter();
        let token = s.take_control(&emitter, None, None).await.unwrap().token;
        for wrong in [None, Some("guess")] {
            let e = act::handle(&s, click(wrong)).await.unwrap_err();
            let text = message(e);
            assert!(text.starts_with("PERSON_IN_CONTROL:"), "{text}");
            assert!(!text.contains(&token));
        }
        assert_eq!(d.inputs.load(Ordering::SeqCst), 0);
        let done = act::handle(&s, click(Some(&token))).await.unwrap();
        assert!(!done.detail.contains(&token));
        assert_eq!(d.inputs.load(Ordering::SeqCst), 1);
        assert!(!format!("{:?}", events.0.lock().unwrap()).contains(&token));
        s.release_control(&emitter, &token).await;
        act::handle(&s, click(None)).await.unwrap();
    }

    #[tokio::test]
    async fn a_lapsed_lease_is_free_and_noticed_by_itself() {
        let (s, _) = session_with(None);
        let (emitter, events) = recording_emitter();
        let token = s.take_control(&emitter, None, None).await.unwrap().token;
        s.expire_control();
        assert!(!s.controlled());
        s.refuse_without_control(None).unwrap();
        assert!(!s.release_control(&emitter, &token).await);
        wait_until(|| events.controlled() == [true, false]).await;
        // Its own token takes a new lease, not the old one.
        let again = s.take_control(&emitter, Some(&token), None).await.unwrap();
        assert_ne!(again.token, token);
        // A take that finds a lapsed lease before the watcher ends it first.
        s.expire_control();
        s.take_control(&emitter, None, None).await.unwrap();
        assert_eq!(events.controlled(), vec![true, false, true, false, true]);
        s.shutdown().await;
    }

    #[tokio::test]
    async fn take_waits_for_the_act_in_flight_and_refuses_the_ones_queued_behind_it() {
        let (s, d) = session_with(None);
        let (emitter, _) = recording_emitter();
        d.hold.store(true, Ordering::SeqCst);
        let bg = s.clone();
        let first = tokio::spawn(async move { act::handle(&bg, click(None)).await });
        wait_until(|| d.inputs.load(Ordering::SeqCst) == 1).await;
        let bg = s.clone();
        let taking = emitter.clone();
        let take = tokio::spawn(async move { bg.take_control(&taking, None, None).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!take.is_finished(), "an input is still landing");
        // Passed the first check before the lease existed.
        let bg = s.clone();
        let second = tokio::spawn(async move { act::handle(&bg, click(None)).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        d.hold.store(false, Ordering::SeqCst);
        first.await.unwrap().unwrap();
        take.await.unwrap().unwrap();
        let e = second.await.unwrap().unwrap_err();
        assert_eq!(code(e), "PERSON_IN_CONTROL");
        assert_eq!(d.inputs.load(Ordering::SeqCst), 1);
        s.shutdown().await;
    }

    #[tokio::test]
    async fn a_stopped_session_keeps_no_lease_task_and_takes_no_new_one() {
        let (s, _) = session_with(None);
        let (emitter, _) = recording_emitter();
        s.take_control(&emitter, None, None).await.unwrap();
        s.shutdown().await;
        assert!(!s.controlled());
        assert!(s.control().watcher.is_none());
        assert!(s.take_control(&emitter, None, None).await.is_err());
        let weak = Arc::downgrade(&s);
        drop(s);
        assert!(weak.upgrade().is_none());
    }
}
