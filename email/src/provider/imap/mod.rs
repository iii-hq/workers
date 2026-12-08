pub mod connection;
pub mod fetch;
pub mod idle;
pub mod reconnect;

use dashmap::DashMap;
use iii_sdk::errors::Error;
use serde_json::json;
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio_rustls::client::TlsStream;

use crate::configuration::ConfigCell;

/// Pool of ad-hoc IMAP sessions, one per (account, folder), used by
/// list/get/search/flag/move/attachment::get. The IDLE listener runs in a
/// separate task per (account, folder) and holds its own connection — these
/// pool entries are for synchronous request/response work only.
pub struct ImapPool {
    sessions: DashMap<(String, String), Arc<Mutex<Option<Pooled>>>>,
    cfg: ConfigCell,
}

pub type Session = async_imap::Session<TlsStream<TcpStream>>;

/// A pooled session and when the access token it logged in with expires.
struct Pooled {
    session: Session,
    expires_at: Option<i64>,
}

/// A pooled session is reopened this long before its access token expires,
/// since a server may end the session once the token is no longer valid.
const TOKEN_EXPIRY_MARGIN_SECS: i64 = 60;

fn expiring(expires_at: Option<i64>, now: i64) -> bool {
    expires_at.is_some_and(|at| at <= now.saturating_add(TOKEN_EXPIRY_MARGIN_SECS))
}

impl ImapPool {
    pub fn new(cfg: ConfigCell) -> Self {
        Self {
            sessions: DashMap::new(),
            cfg,
        }
    }

    pub fn reset(&self) {
        self.sessions.clear();
    }

    /// Acquire (or open) a connection for the given (account, folder). Returns
    /// an owned guard that holds the lock for the duration of the IMAP
    /// exchange. Reconnects transparently on first acquire after a drop.
    pub async fn acquire(&self, account: &str, folder: &str) -> Result<SessionGuard, Error> {
        let cfg = self.cfg.read().await.clone();
        // Validate FIRST — invalid (account, folder) tuples must never reach
        // the DashMap, otherwise a malformed-payload flood from a hostile
        // caller can balloon `self.sessions` without bound.
        let acct = cfg.accounts.get(account).ok_or_else(|| {
            Error::Handler(
                json!({"code":"E600","message":format!("unknown account `{account}`")}).to_string(),
            )
        })?;
        let imap_cfg = acct.imap.as_ref().ok_or_else(|| {
            Error::Handler(
                json!({"code":"E603","message":format!("account `{account}` has no imap config")})
                    .to_string(),
            )
        })?;
        if !imap_cfg.folders.iter().any(|f| f == folder) {
            return Err(Error::Handler(
                json!({
                    "code":"E613",
                    "message":format!("folder `{folder}` not in account `{account}`.imap.folders")
                })
                .to_string(),
            ));
        }

        let key = (account.to_string(), folder.to_string());
        let slot = self
            .sessions
            .entry(key)
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone();

        let mut guard = slot.lock_owned().await;
        let now = chrono::Utc::now().timestamp();
        if guard.as_ref().is_some_and(|p| expiring(p.expires_at, now)) {
            *guard = None;
        }
        if guard.is_none() {
            let opened = connection::open_and_select(
                account,
                folder,
                imap_cfg,
                cfg.limits.imap_connect_timeout_ms,
            )
            .await?;
            *guard = Some(Pooled {
                session: opened.session,
                expires_at: opened.expires_at,
            });
        }
        Ok(SessionGuard { guard })
    }
}

pub struct SessionGuard {
    guard: OwnedMutexGuard<Option<Pooled>>,
}

impl SessionGuard {
    pub fn session(&mut self) -> &mut Session {
        &mut self
            .guard
            .as_mut()
            .expect("session populated on acquire")
            .session
    }

    /// Mark the underlying session as dead so the next `acquire` opens a fresh
    /// one. Call after any error that suggests the socket is no longer healthy.
    pub fn poison(&mut self) {
        *self.guard = None;
    }
}

#[cfg(test)]
mod tests {
    use super::expiring;

    #[test]
    fn a_session_is_reopened_shortly_before_its_token_expires() {
        let now = 1_900_000_000;
        assert!(!expiring(None, now), "a password session never expires");
        assert!(!expiring(Some(now + 3600), now));
        assert!(expiring(Some(now + 30), now));
        assert!(expiring(Some(now - 1), now));
    }
}
