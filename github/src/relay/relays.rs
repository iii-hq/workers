//! The relays that are open now.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rand::RngCore;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tracing::Instrument;

use super::door::{Door, serve};
use super::login::Login;
use super::upstream::{About, Upstream, bad_token};
use crate::gh::GhError;
use crate::repo::Repo;

/// `ide` clones three at once.
const MOST: usize = 8;

struct Open {
    /// The relay ends when this goes, too.
    stop: oneshot::Sender<()>,
    ended: JoinHandle<()>,
}

pub(super) struct Opened {
    pub id: String,
    pub port: u16,
    pub about: About,
}

pub struct Relays {
    upstream: Arc<Upstream>,
    silence: Duration,
    open: Mutex<HashMap<String, Open>>,
}

impl Relays {
    pub(super) fn new(upstream: Upstream, silence: Duration) -> Self {
        Self {
            upstream: Arc::new(upstream),
            silence,
            open: Mutex::default(),
        }
    }

    fn all(&self) -> MutexGuard<'_, HashMap<String, Open>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) async fn open(
        &self,
        repo: &Repo,
        hash: [u8; 32],
        token: &str,
    ) -> Result<Opened, GhError> {
        let login = Login::new(token).ok_or_else(bad_token)?;
        let about = self.upstream.about(&login, repo).await?;
        let failed = |_| GhError::new("relay_failed", "no port could be opened on this computer");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let listener = listener.map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let mut id = [0; 16];
        rand::rngs::OsRng.fill_bytes(&mut id);
        let id = format!("relay-{}", hex::encode(id));
        // Of the call that opens it, so what the account was used for can be
        // followed from there. By number: a private name is nobody's business.
        let span = tracing::info_span!("relay", relay = %id, repository_id = about.id);
        let door = Door {
            host: format!("{}:{port}", Ipv4Addr::LOCALHOST),
            hash,
            full_name: about.full_name.clone(),
            login,
            upstream: self.upstream.clone(),
            silence: self.silence,
            last: Mutex::new(Instant::now()),
            turned_away: AtomicBool::new(false),
        };
        let mut all = self.all();
        all.retain(|_, open| !open.ended.is_finished());
        if all.len() >= MOST {
            return Err(GhError::new(
                "too_many_relays",
                "too many repositories are fetched with this account at once",
            ));
        }
        let (stop, stopped) = oneshot::channel();
        let ended = tokio::spawn(serve(listener, Arc::new(door), stopped).instrument(span));
        all.insert(id.clone(), Open { stop, ended });
        Ok(Opened { id, port, about })
    }

    /// Once this answers, nothing listens and nothing is under way. Whether
    /// it was still open.
    pub(super) async fn close(&self, id: &str) -> bool {
        let Some(open) = self.all().remove(id) else {
            return false;
        };
        let was_open = open.stop.send(()).is_ok();
        let _ = open.ended.await;
        was_open
    }

    /// For the worker's end.
    pub async fn close_all(&self) {
        let ids: Vec<String> = self.all().keys().cloned().collect();
        for id in ids {
            self.close(&id).await;
        }
    }
}
