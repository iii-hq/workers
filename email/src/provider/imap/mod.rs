pub mod connection;
pub mod fetch;
pub mod idle;
pub mod reconnect;

use dashmap::DashMap;
use iii_sdk::errors::Error;
use serde_json::json;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio_rustls::client::TlsStream;

use crate::configuration::ConfigCell;
use crate::provider::credential::TOKEN_EXPIRY_MARGIN_SECS;

/// Pool of ad-hoc IMAP sessions, one per (account, folder), used by
/// list/get/search/flag/move/attachment::get. The IDLE listener runs in a
/// separate task per (account, folder) and holds its own connection — these
/// pool entries are for synchronous request/response work only.
pub struct ImapPool {
    sessions: DashMap<(String, String), Arc<Mutex<Option<Pooled>>>>,
    cfg: ConfigCell,
}

pub type Session = async_imap::Session<ImapStream>;

/// The socket an IMAP session runs on: TLS, or plain text for a loopback
/// server (a local test mail server) when the account says `tls: false`.
#[derive(Debug)]
pub enum ImapStream {
    Tls(Box<TlsStream<TcpStream>>),
    Plain(TcpStream),
}

impl AsyncRead for ImapStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tls(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for ImapStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Tls(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tls(stream) => Pin::new(stream).poll_flush(cx),
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tls(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

/// A pooled session and when to reopen it for a fresh access token.
struct Pooled {
    session: Session,
    renew_at: Option<i64>,
}

/// When a session opened at `now` with a token expiring at `expires_at` is
/// reopened: a minute before the token expires, so it is renewed first. When
/// the store had nothing fresher than a token already in that last minute,
/// the session is kept until the token expires instead of being reopened on
/// every read.
fn renew_at(expires_at: Option<i64>, now: i64) -> Option<i64> {
    expires_at.map(|at| {
        let early = at.saturating_sub(TOKEN_EXPIRY_MARGIN_SECS);
        if early > now { early } else { at }
    })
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
        if guard
            .as_ref()
            .is_some_and(|p| p.renew_at.is_some_and(|at| at <= now))
        {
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
                renew_at: renew_at(opened.expires_at, chrono::Utc::now().timestamp()),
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
    use super::renew_at;

    #[test]
    fn renew_at_is_a_minute_before_expiry_or_at_expiry_in_the_last_minute() {
        let now = 1_900_000_000;
        assert_eq!(renew_at(None, now), None, "a password session is kept");
        assert_eq!(renew_at(Some(now + 3600), now), Some(now + 3540));
        assert_eq!(renew_at(Some(now + 30), now), Some(now + 30));
    }
}
