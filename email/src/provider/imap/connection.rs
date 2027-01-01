//! Open a single TLS+IMAP session, login, ask whether the server has IDLE,
//! select a folder. Used by both the listeners (`idle.rs`, or `poll.rs` for a
//! server without IDLE) and the on-demand pool (`mod.rs::ImapPool`). The two
//! paths must NEVER share a session — IMAP is half-duplex once a command is in
//! flight.

use iii_sdk::{IIIClient, errors::Error};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

use crate::config::{ImapConfig, WorkerConfig};
use crate::events::dispatcher::EventDispatcher;
use crate::provider::credential::{Credential, LoginError, XOAuth2, login_with_refresh};

use super::Session;
use super::lost_fetches::LostFetches;
use super::resume::{Place, Resume};

/// A logged-in session with `folder` selected.
pub struct Opened {
    pub session: Session,
    /// Unix seconds the access token it logged in with stops being valid,
    /// when it logged in with one whose store said.
    pub expires_at: Option<i64>,
    /// The login it signed in as; the resume mark is kept per login.
    pub login: String,
    /// Whether the server has `IDLE`.
    pub has_idle: bool,
}

pub async fn open_and_select(
    account: &str,
    folder: &str,
    cfg: &ImapConfig,
    connect_timeout_ms: u64,
) -> Result<Opened, Error> {
    login_with_refresh(
        account,
        "E616",
        cfg.credential(),
        cfg.username.as_deref(),
        || fetch_credential(account),
        |cred| async move {
            let (session, has_idle) =
                open_and_select_with_cred(account, folder, cfg, connect_timeout_ms, &cred).await?;
            Ok(Opened {
                session,
                expires_at: cred.expires_at(),
                login: cred.username().to_string(),
                has_idle,
            })
        },
    )
    .await
}

/// The session, and whether the server has `IDLE`.
pub async fn open_and_select_with_cred(
    account: &str,
    folder: &str,
    cfg: &ImapConfig,
    connect_timeout_ms: u64,
    cred: &Credential,
) -> Result<(Session, bool), LoginError> {
    let tcp = tokio::time::timeout(
        Duration::from_millis(connect_timeout_ms),
        TcpStream::connect((cfg.host.as_str(), cfg.port)),
    )
    .await
    .map_err(|_| {
        handler_err(
            "E614",
            &format!("imap connect timeout to {}:{}", cfg.host, cfg.port),
        )
    })?
    .map_err(|e| handler_err("E614", &format!("imap connect failed: {e}")))?;

    if !cfg.tls {
        return Err(handler_err(
            "E615",
            "plain (non-TLS) imap is refused; set imap.tls: true",
        )
        .into());
    }

    let tls = build_tls_connector()?;
    let server_name = rustls::pki_types::ServerName::try_from(cfg.host.clone())
        .map_err(|e| handler_err("E614", &format!("invalid imap host `{}`: {e}", cfg.host)))?;
    let timeout = Duration::from_millis(connect_timeout_ms);
    let stream: TlsStream<TcpStream> = tokio::time::timeout(timeout, tls.connect(server_name, tcp))
        .await
        .map_err(|_| handler_err("E614", "imap TLS handshake timed out"))?
        .map_err(|e| handler_err("E614", &format!("imap TLS handshake failed: {e}")))?;

    let client = async_imap::Client::new(stream);
    let mut session = login(client, cred, account, timeout).await?;

    let has_idle = has_idle(&mut session, timeout).await?;

    tokio::time::timeout(timeout, session.select(folder))
        .await
        .map_err(|_| handler_err("E617", &format!("imap SELECT `{folder}` timed out")))?
        .map_err(|e| handler_err("E617", &format!("imap SELECT `{folder}` failed: {e}")))?;

    tracing::info!(account = %account, folder = %folder, host = %cfg.host, has_idle, "imap session ready");
    Ok((session, has_idle))
}

/// Whether the server has `IDLE`. A connection that ends at this command gives
/// an empty list, which no server sends: an error, or the session would count
/// as ready.
pub async fn has_idle<T>(
    session: &mut async_imap::Session<T>,
    timeout: Duration,
) -> Result<bool, Error>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let caps = tokio::time::timeout(timeout, session.capabilities())
        .await
        .map_err(|_| handler_err("E614", "imap CAPABILITY timed out"))?
        .map_err(|e| handler_err("E614", &format!("imap CAPABILITY failed: {e}")))?;
    if caps.is_empty() {
        return Err(handler_err("E614", "imap connection ended at CAPABILITY"));
    }
    Ok(caps.iter().any(|c| {
        matches!(
            c,
            async_imap::types::Capability::Atom(s) if s.eq_ignore_ascii_case("IDLE")
        )
    }))
}

pub async fn run_until_shutdown(
    account: String,
    folder: String,
    cfg: Arc<WorkerConfig>,
    dispatcher: Arc<dyn EventDispatcher>,
    resume: Resume,
) {
    let acct_cfg = match cfg.accounts.get(&account) {
        Some(a) => a.clone(),
        None => {
            tracing::error!(account = %account, "account vanished from config; idle supervisor exiting");
            return;
        }
    };
    let imap_cfg = match acct_cfg.imap.clone() {
        Some(i) => i,
        None => {
            tracing::error!(account = %account, "account has no imap config; idle supervisor exiting");
            return;
        }
    };

    let attempts = Arc::new(Mutex::new(0u32));
    let lost_fetches = Arc::new(LostFetches::default());
    let mut seen = super::poll::Seen::default();

    loop {
        let connect_attempt = {
            let g = attempts.lock().await;
            *g
        };
        if connect_attempt > 0 {
            super::reconnect::backoff(connect_attempt).await;
        }

        // The login is read anew on every pass: a credential that now signs
        // in to another mailbox gets that mailbox's mark.
        let opened = match open_and_select(
            &account,
            &folder,
            &imap_cfg,
            cfg.limits.imap_connect_timeout_ms,
        )
        .await
        {
            Ok(opened) => {
                let mut g = attempts.lock().await;
                *g = 0;
                opened
            }
            Err(e) => {
                tracing::warn!(
                    account = %account,
                    folder = %folder,
                    attempt = connect_attempt,
                    error = %e,
                    "imap connect failed; will retry on reconnect event"
                );
                let mut g = attempts.lock().await;
                *g = (*g).saturating_add(1);
                continue;
            }
        };

        // Hand the session to the listener; returns only when the connection
        // dies or shutdown fires. It logs in anew above on every pass, then
        // resumes from the stored mark.
        let feed = super::idle::Feed {
            dispatcher: dispatcher.clone(),
            marks: resume.marks.clone(),
            place: Place {
                account: account.clone(),
                host: imap_cfg.host.clone(),
                port: imap_cfg.port,
                login: opened.login,
                folder: folder.clone(),
            },
            max_catch_up: resume.max_catch_up.clone(),
            lost_fetches: lost_fetches.clone(),
        };
        let ended = if opened.has_idle {
            super::idle::run(opened.session, feed).await
        } else {
            tracing::info!(account = %account, folder = %folder, "imap server has no IDLE; looking for new mail on an interval while observed");
            super::poll::run(opened.session, feed, &resume.poll_interval_ms, &mut seen).await
        };
        if let Err(e) = ended {
            tracing::warn!(account = %account, folder = %folder, error = %e, "imap listener exited");
        }

        // A login that works says nothing about the next fetch: sessions that
        // keep ending on one wait longer each time.
        let mut g = attempts.lock().await;
        *g = (*g).saturating_add(1).max(lost_fetches.sessions());
    }
}

/// Logs `client` in with `cred`: `LOGIN` for a password, `AUTHENTICATE
/// XOAUTH2` for an OAuth token.
pub async fn login<T>(
    mut client: async_imap::Client<T>,
    cred: &Credential,
    account: &str,
    timeout: Duration,
) -> Result<async_imap::Session<T>, LoginError>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let timed_out = || handler_err("E616", &format!("imap login timed out for {account}"));
    match cred {
        Credential::Password { username, password } => {
            tokio::time::timeout(timeout, client.login(username, password))
                .await
                .map_err(|_| timed_out())?
                .map_err(|(e, _)| {
                    LoginError::Failed(handler_err(
                        "E616",
                        &format!("imap login failed for {account}: {e}"),
                    ))
                })
        }
        Credential::OAuth {
            username,
            access_token,
            ..
        } => {
            // AUTHENTICATE reads the first response as its continuation, so
            // the server greeting has to be consumed first.
            match tokio::time::timeout(timeout, client.read_response()).await {
                Err(_) => return Err(handler_err("E614", "imap greeting timed out").into()),
                Ok(Some(Ok(_))) => {}
                Ok(Some(Err(e))) => {
                    return Err(handler_err("E614", &format!("imap greeting failed: {e}")).into());
                }
                Ok(None) => {
                    return Err(
                        handler_err("E614", "imap server closed before its greeting").into(),
                    );
                }
            }
            tokio::time::timeout(
                timeout,
                client.authenticate("XOAUTH2", XOAuth2::new(username, access_token)),
            )
            .await
            .map_err(|_| timed_out())?
            .map_err(|(e, _)| {
                let err = handler_err(
                    "E616",
                    &format!("imap XOAUTH2 login failed for {account}: {e}"),
                );
                // `NO` is the server turning the token down; anything else
                // (`BAD`, a dropped socket) is not fixed by a new token.
                match e {
                    async_imap::error::Error::No(_) => LoginError::Refused(err),
                    _ => LoginError::Failed(err),
                }
            })
        }
    }
}

async fn fetch_credential(account: &str) -> Result<Value, Error> {
    // The connection module is invoked from contexts that hold an `Arc<III>`
    // upstream. For the supervisor path we re-resolve via the global SDK
    // handle exposed at `connection::iii_handle`. For the pool path the
    // caller already has the engine handle. Both forward to auth-credentials.
    let iii = iii_handle().ok_or_else(|| {
        handler_err(
            "E618",
            "internal: iii handle not initialized for credential fetch",
        )
    })?;
    crate::provider::fetch_vault_credential(&iii, account, "imap").await
}

fn build_tls_connector() -> Result<TlsConnector, Error> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(cfg)))
}

fn handler_err(code: &str, msg: &str) -> Error {
    Error::Handler(json!({ "code": code, "message": msg }).to_string())
}

// ---- shared III handle for credential lookup from non-handler tasks ----
//
// The IMAP supervisor runs in tokio::spawn from main; it doesn't carry an
// Arc<III> through every layer. We stash a OnceCell-backed handle that
// main.rs initializes once after register_worker.

use std::sync::OnceLock;
static III_HANDLE: OnceLock<Arc<IIIClient>> = OnceLock::new();

pub fn install_iii_handle(iii: Arc<IIIClient>) {
    let _ = III_HANDLE.set(iii);
}

fn iii_handle() -> Option<Arc<IIIClient>> {
    III_HANDLE.get().cloned()
}

#[allow(dead_code)]
fn _suppress_unused(_: anyhow::Error) {}
