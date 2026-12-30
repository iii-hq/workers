//! Hands a folder's mail to the control plane in order, each mail once, and
//! what arrived while the machine was off when it is back (D-83).
//!
//! The state keeps, per account and folder, the last mail the control plane
//! took. The first time there is no such mark: it is set where the folder is
//! when the control plane takes the channel's destination, so a machine
//! without a control plane keeps nothing and reports nothing.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;

use super::Event;
use super::dispatcher::{EventDispatcher, Mark};
use crate::provider::imap::{Session, fetch};

/// The longest wait before a mail nobody took is handed again.
const MAX_RETRY: Duration = Duration::from_secs(60);

enum Read {
    /// The state did not answer yet.
    Unknown,
    /// No control plane took anything of this folder.
    Never,
    Upto(u32),
}

/// What the watcher does after a [`Reader::pass`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Mails were handed over, which took a while: look for new ones before waiting.
    Look,
    /// Nobody took a mail: hand it again after this long.
    Retry(Duration),
    /// Nothing waits.
    Idle,
}

pub struct Reader {
    dispatcher: Arc<dyn EventDispatcher>,
    account: String,
    folder: String,
    validity: u32,
    read: Read,
    /// Since when nothing is missing (Unix ms): 0 with a mark kept from before.
    since: i64,
    retry: Duration,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.inbox_read(None);
    }
}

impl Reader {
    pub fn new(
        dispatcher: Arc<dyn EventDispatcher>,
        account: &str,
        folder: &str,
        validity: u32,
    ) -> Self {
        Self {
            dispatcher,
            account: account.to_owned(),
            folder: folder.to_owned(),
            validity,
            read: Read::Unknown,
            since: chrono::Utc::now().timestamp_millis(),
            retry: Duration::ZERO,
        }
    }

    /// Ends when there is a control plane to start reading for; never once
    /// the reading started.
    pub async fn starts(&self) {
        match self.read {
            Read::Never => self.dispatcher.linked().await,
            _ => std::future::pending().await,
        }
    }

    /// Starts at `newest`: what is there already is not news.
    pub async fn start(&mut self, newest: u32) {
        self.advance(newest).await;
    }

    /// Hands over what is above the mark. `newest` is the newest mail known
    /// to be in the folder and `fresh` the mails already fetched.
    pub async fn pass(
        &mut self,
        session: &mut Session,
        newest: u32,
        mut fresh: BTreeMap<u32, Event>,
    ) -> Result<Next> {
        if matches!(self.read, Read::Unknown) {
            match self.dispatcher.mark(&self.account, &self.folder).await {
                Ok(Some(mark)) if mark.validity == self.validity => {
                    self.read = Read::Upto(mark.uid);
                    self.since = 0;
                }
                Ok(Some(_)) => {
                    tracing::warn!(account = %self.account, folder = %self.folder,
                        "the server renumbered this folder; reading starts at its newest mail");
                    self.advance(newest).await;
                }
                Ok(None) => self.read = Read::Never,
                Err(error) => {
                    tracing::debug!(%error, "the last mail read is not known yet");
                    return Ok(self.wait());
                }
            }
        }
        let Read::Upto(mark) = self.read else {
            self.inbox_read(Some(self.since));
            return Ok(Next::Idle);
        };
        let mut next = Next::Idle;
        for uid in fetch::uids_above(session, mark).await? {
            let event = match fresh.remove(&uid) {
                Some(event) => event,
                None => match fetch::new_message_summary(session, uid).await {
                    Ok(summary) => Event::of(&self.account, &self.folder, summary),
                    // A mail the server cannot give is skipped; a dead
                    // connection is opened again, and the mail comes back.
                    Err(error) => {
                        session.noop().await?;
                        tracing::warn!(uid, %error, "a mail could not be read; skipping it");
                        self.advance(uid).await;
                        continue;
                    }
                },
            };
            if let Err(error) = self.dispatcher.report(&event).await {
                tracing::warn!(uid, %error, "nobody took this mail; it will be handed again");
                return Ok(self.wait());
            }
            self.advance(uid).await;
            next = Next::Look;
        }
        self.retry = Duration::ZERO;
        self.inbox_read(Some(self.since));
        Ok(next)
    }

    async fn advance(&mut self, uid: u32) {
        self.read = Read::Upto(uid);
        let mark = Mark {
            validity: self.validity,
            uid,
        };
        self.dispatcher
            .keep_mark(&self.account, &self.folder, mark)
            .await;
    }

    fn wait(&mut self) -> Next {
        self.retry = (self.retry * 2).clamp(Duration::from_secs(1), MAX_RETRY);
        Next::Retry(self.retry)
    }

    fn inbox_read(&self, since: Option<i64>) {
        if self.folder.eq_ignore_ascii_case(crate::inbound::INBOX) {
            self.dispatcher.inbox_read(&self.account, since);
        }
    }
}
