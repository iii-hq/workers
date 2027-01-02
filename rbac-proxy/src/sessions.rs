//! The open sessions of each key, so that whoever takes a key back can end what
//! it opened at once instead of waiting for `rbac.session_max_age_ms`.
//!
//! A session is known by the SHA-256 of the bearer it signed in with, never by
//! the bearer itself. Two keys that share a namespace stay apart, and a session
//! that signed in without one isn't ended here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::http::{HeaderMap, header};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

/// How long [`Sessions::end`] waits for the sessions to be gone.
const GONE_WITHIN: Duration = Duration::from_secs(3);

/// The one `Authorization` of an upgrade, if it has any: what the auth function
/// is given and what the session is known by. More than one, or one that isn't
/// text, is an error.
pub fn authorization(headers: &HeaderMap) -> Result<Option<&str>, &'static str> {
    let mut all = headers.get_all(header::AUTHORIZATION).iter();
    let Some(value) = all.next() else {
        return Ok(None);
    };
    if all.next().is_some() {
        return Err("more than one Authorization header");
    }
    match value.to_str() {
        Ok(value) => Ok(Some(value)),
        Err(_) => Err("the Authorization header is not text"),
    }
}

/// The SHA-256 of the bearer in an `Authorization` value, in lowercase hex, as
/// whoever keeps the keys has it. `None` when it holds no bearer.
pub fn key_digest(authorization: &str) -> Option<String> {
    let (scheme, key) = authorization.trim().split_once(' ')?;
    let key = key.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !key.is_empty()).then(|| {
        Sha256::digest(key.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    })
}

/// A moment in the order of [`Sessions::end`] calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(u64);

#[derive(Default)]
struct Inner {
    /// How often any key was ended.
    ends: u64,
    /// The last end of each key.
    ended: HashMap<String, u64>,
    next_id: u64,
    open: HashMap<u64, (String, watch::Sender<bool>)>,
}

#[derive(Default)]
pub struct Sessions {
    inner: Mutex<Inner>,
    /// Told each time a session is gone.
    gone: tokio::sync::Notify,
}

impl Sessions {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Take this before a session is authenticated: an [`Sessions::end`] that
    /// comes while the auth function answers counts for that session too.
    pub fn moment(&self) -> Moment {
        Moment(self.inner().ends)
    }

    /// Note a session, authenticated since `since`.
    pub fn enter(self: &Arc<Self>, key: Option<&str>, since: Moment) -> Entered {
        let Some(key) = key else {
            return Entered {
                sessions: self.clone(),
                id: None,
                ended: None,
            };
        };
        let mut inner = self.inner();
        let already = inner.ended.get(key).is_some_and(|&ended| ended > since.0);
        let (tell, ended) = watch::channel(already);
        inner.next_id += 1;
        let id = inner.next_id;
        inner.open.insert(id, (key.to_string(), tell));
        Entered {
            sessions: self.clone(),
            id: Some(id),
            ended: Some(ended),
        }
    }

    /// End every session of `key`, those still signing in included, and
    /// wait until they are gone. Answers how many were open, and how many of
    /// them still are after [`GONE_WITHIN`].
    pub async fn end(&self, key: &str) -> (u32, u32) {
        let ids: Vec<u64> = {
            let mut inner = self.inner();
            inner.ends += 1;
            let now = inner.ends;
            inner.ended.insert(key.to_string(), now);
            inner
                .open
                .iter()
                .filter(|(_, (of, _))| of == key)
                .map(|(id, (_, tell))| {
                    tell.send_replace(true);
                    *id
                })
                .collect()
        };
        let still_open = || {
            let inner = self.inner();
            ids.iter().filter(|id| inner.open.contains_key(id)).count()
        };
        let all_gone = async {
            loop {
                let gone = self.gone.notified();
                tokio::pin!(gone);
                // Listening before looking, so none is missed in between.
                gone.as_mut().enable();
                if still_open() == 0 {
                    return;
                }
                gone.await;
            }
        };
        let _ = tokio::time::timeout(GONE_WITHIN, all_gone).await;
        (count(ids.len()), count(still_open()))
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// One open session; it is gone when this is dropped.
pub struct Entered {
    sessions: Arc<Sessions>,
    id: Option<u64>,
    ended: Option<watch::Receiver<bool>>,
}

impl Entered {
    /// Resolves once the session was ended, at once when it already was; never
    /// for one without a key.
    pub async fn ended(&mut self) {
        match &mut self.ended {
            Some(ended) => {
                let _ = ended.wait_for(|ended| *ended).await;
            }
            None => std::future::pending().await,
        }
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.sessions.inner().open.remove(&id);
            self.sessions.gone.notify_waiters();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn is_ended(entered: &mut Entered) -> bool {
        tokio::time::timeout(Duration::from_millis(50), entered.ended())
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn only_the_named_key_ends_and_the_answer_waits_for_it() {
        let sessions = Arc::new(Sessions::default());
        let since = sessions.moment();
        let mut attic = sessions.enter(Some("attic"), since);
        let mut desk = sessions.enter(Some("desk"), since);
        let mut nobody = sessions.enter(None, since);
        let closing = tokio::spawn(async move {
            attic.ended().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(attic);
        });
        assert_eq!(sessions.end("attic").await, (1, 0));
        assert!(closing.is_finished() || closing.await.is_ok());
        assert!(!is_ended(&mut desk).await);
        assert!(!is_ended(&mut nobody).await);
        assert_eq!(sessions.end("nowhere").await, (0, 0));
    }

    #[tokio::test]
    async fn a_session_that_was_signing_in_ends_and_one_that_signs_in_later_stays() {
        let sessions = Arc::new(Sessions::default());
        let before = sessions.moment();
        assert_eq!(sessions.end("attic").await, (0, 0));
        let mut late = sessions.enter(Some("attic"), before);
        assert!(is_ended(&mut late).await);
        // Added again and signed in anew.
        let mut anew = sessions.enter(Some("attic"), sessions.moment());
        assert!(!is_ended(&mut anew).await);
    }

    #[test]
    fn a_key_is_known_by_its_digest_however_the_header_is_written() {
        // printf abc | sha256sum
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(key_digest("Bearer abc").as_deref(), Some(abc));
        assert_eq!(key_digest("bearer  abc ").as_deref(), Some(abc));
        for none in ["", "Basic abc", "Bearer ", "Bearer\tabc", "abc"] {
            assert_eq!(key_digest(none), None, "{none:?}");
        }
    }

    #[test]
    fn an_upgrade_has_one_authorization_and_it_is_text() {
        let with = |values: &[&[u8]]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(
                    header::AUTHORIZATION,
                    axum::http::HeaderValue::from_bytes(value).unwrap(),
                );
            }
            authorization(&headers).map(|value| value.map(str::to_string))
        };
        assert_eq!(with(&[]), Ok(None));
        assert_eq!(with(&[b"Bearer abc"]), Ok(Some("Bearer abc".into())));
        let bad: [&[&[u8]]; 6] = [
            &[b"\xff"],
            &[b"Bearer abc\xff"],
            &[b"Bearer abc", b"\xff"],
            &[b"\xff", b"Bearer abc"],
            &[b"Bearer abc", b"Bearer abc"],
            &[b"Bearer abc", b""],
        ];
        for bad in bad {
            assert!(with(bad).is_err(), "{bad:?}");
        }
    }

    #[tokio::test]
    async fn one_that_hangs_is_reported_and_does_not_hold_the_answer() {
        let sessions = Arc::new(Sessions::default());
        let _hangs = sessions.enter(Some("attic"), sessions.moment());
        assert_eq!(sessions.end("attic").await, (1, 1));
    }
}
