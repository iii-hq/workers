//! The sign-ins under way: a link that works once, and a way back that works once and only in the browser that opened
//! the link. In memory: a restart ends them.
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use oauth2::RedirectUrl;
use schemars::JsonSchema;
use serde::Serialize;
use url::Url;

use crate::bound::Bound;
use crate::config::Token;
use crate::error::Trouble;
use crate::provider::{Endpoints, random};
use crate::secret::Secret;
use crate::tokens::unix_now;

/// How long the person has.
pub const LIFE: Duration = Duration::from_secs(600);
/// How long one that is over can still be asked about.
const REMEMBERED: Duration = Duration::from_secs(3600);
/// How many of those there are at most.
const MOST: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    /// The person has not come back yet.
    Waiting,
    /// They have, and the token is being fetched.
    Finishing,
    Done,
    /// The person said no at the provider.
    Declined,
    Cancelled,
    /// Another sign-in for the same token was started.
    Replaced,
    /// Ten minutes went by.
    Expired,
    Failed,
}

/// What the way back is checked against, and what it is finished with. No `Debug`.
pub struct Handshake {
    pub token: Arc<Token>,
    pub endpoints: Endpoints,
    pub redirect: RedirectUrl,
    pub state: Secret,
    pub verifier: Secret,
    /// For a worker that gave a key.
    pub bound: Option<Bound>,
}

struct SignIn {
    id: String,
    token: String,
    started: Instant,
    expires_at: i64,
    state: SignInState,
    /// Once it is saving, nothing stops it.
    saving: bool,
    link: Option<Secret>,
    url: Url,
    cookie: Secret,
    /// Taken by the way back.
    handshake: Option<Handshake>,
    missing: Vec<String>,
    trouble: Option<Trouble>,
    /// The worker that started it; `None`: the person did.
    reader: Option<String>,
}

/// A started sign-in: `link` is the last part of the address to open.
pub struct Started {
    pub id: String,
    pub link: Secret,
    pub expires_at: i64,
}

/// An opened link: where to go, and the cookie to take along.
pub struct Opened {
    pub url: Url,
    pub provider: String,
    pub cookie_name: String,
    pub cookie: Secret,
    /// The worker that asked for it, if the person did not start it.
    pub asked_by: Option<String>,
}

/// How a sign-in stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub id: String,
    pub token: String,
    pub state: SignInState,
    pub expires_at: i64,
    pub missing: Vec<String>,
    pub trouble: Option<Trouble>,
}

impl SignIn {
    fn is_open(&self) -> bool {
        matches!(self.state, SignInState::Waiting | SignInState::Finishing) && !self.saving
    }

    fn end(&mut self, state: SignInState) {
        self.state = state;
        self.link = None;
        self.handshake = None;
    }

    fn standing(&self) -> Standing {
        Standing {
            id: self.id.clone(),
            token: self.token.clone(),
            state: self.state,
            expires_at: self.expires_at,
            missing: self.missing.clone(),
            trouble: self.trouble,
        }
    }
}

/// One cookie for each sign-in, so two at a time don't take each other's.
pub fn cookie_name(id: &str) -> String {
    format!("iii_oauth_{id}")
}

#[derive(Default)]
pub struct SignIns {
    all: Mutex<Vec<SignIn>>,
}

impl SignIns {
    /// Runs `work` on what there is `now`.
    fn at<T>(&self, now: Instant, work: impl FnOnce(&mut Vec<SignIn>) -> T) -> T {
        let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        let age = |sign_in: &SignIn| now.saturating_duration_since(sign_in.started);
        for sign_in in all.iter_mut() {
            if sign_in.state == SignInState::Waiting && age(sign_in) >= LIFE {
                sign_in.end(SignInState::Expired);
            }
        }
        all.retain(|sign_in| age(sign_in) < REMEMBERED);
        work(&mut all)
    }

    /// Starts one that goes to `url`, and ends another one for the same token or of the same worker.
    pub fn begin(&self, now: Instant, url: Url, handshake: Handshake) -> Started {
        // Its own randomness: it is shown, and says nothing of the link or the cookie.
        let id = random().expose()[..16].to_owned();
        let link = random();
        let expires_at = unix_now().saturating_add(LIFE.as_secs() as i64);
        let sign_in = SignIn {
            id: id.clone(),
            token: handshake.token.name.clone(),
            started: now,
            expires_at,
            state: SignInState::Waiting,
            saving: false,
            link: Some(link.clone()),
            url,
            cookie: random(),
            reader: handshake.bound.as_ref().map(|bound| bound.reader.clone()),
            handshake: Some(handshake),
            missing: Vec::new(),
            trouble: None,
        };
        self.at(now, |all| {
            for other in all.iter_mut() {
                let same_worker = other.reader.is_some() && other.reader == sign_in.reader;
                if (other.token == sign_in.token || same_worker) && other.is_open() {
                    other.end(SignInState::Replaced);
                }
            }
            if all.len() >= MOST {
                let oldest = all.iter().position(|other| !other.is_open()).unwrap_or(0);
                all.remove(oldest);
            }
            all.push(sign_in);
        });
        Started {
            id,
            link,
            expires_at,
        }
    }

    /// Opens a link, once.
    pub fn open(&self, now: Instant, link: &str) -> Option<Opened> {
        self.at(now, |all| {
            let sign_in = all
                .iter_mut()
                .find(|sign_in| sign_in.link.as_ref().is_some_and(|own| own.is(link)))?;
            let provider = sign_in.handshake.as_ref()?.token.provider.name.clone();
            sign_in.link = None;
            Some(Opened {
                url: sign_in.url.clone(),
                provider,
                cookie_name: cookie_name(&sign_in.id),
                cookie: sign_in.cookie.clone(),
                asked_by: sign_in.reader.clone(),
            })
        })
    }

    /// Takes the sign-in that `state` belongs to, once: at its provider's address, and with the cookie of the browser
    /// that opened its link. Anything else changes nothing.
    pub fn come_back(
        &self,
        now: Instant,
        provider: &str,
        state: &str,
        cookie: impl Fn(&str) -> Option<String>,
    ) -> Option<(String, Handshake)> {
        self.at(now, |all| {
            let sign_in = all.iter_mut().find(|sign_in| {
                sign_in.handshake.as_ref().is_some_and(|handshake| {
                    handshake.state.is(state) && handshake.token.provider.name == provider
                })
            })?;
            let same_browser = sign_in.link.is_none()
                && cookie(&cookie_name(&sign_in.id)).is_some_and(|sent| sign_in.cookie.is(&sent));
            if !same_browser {
                return None;
            }
            let handshake = sign_in.handshake.take()?;
            sign_in.state = SignInState::Finishing;
            Some((sign_in.id.clone(), handshake))
        })
    }

    /// Asked right before the new token takes the old one's place: from here on nothing stops it. `false`: it was
    /// cancelled, or another one was started.
    pub fn commit(&self, id: &str) -> bool {
        self.at(Instant::now(), |all| {
            let open = all
                .iter_mut()
                .find(|sign_in| sign_in.id == id && sign_in.is_open());
            open.map(|sign_in| sign_in.saving = true).is_some()
        })
    }

    pub fn finish(
        &self,
        id: &str,
        state: SignInState,
        missing: Vec<String>,
        trouble: Option<Trouble>,
    ) {
        self.at(Instant::now(), |all| {
            let under_way =
                |sign_in: &&mut SignIn| sign_in.id == id && sign_in.state == SignInState::Finishing;
            if let Some(sign_in) = all.iter_mut().find(under_way) {
                sign_in.end(state);
                sign_in.saving = false;
                sign_in.missing = missing;
                sign_in.trouble = trouble;
            }
        });
    }

    /// Ends it unless it is over or being saved, and says how it stands.
    pub fn cancel(&self, now: Instant, id: &str) -> Option<Standing> {
        self.at(now, |all| {
            let sign_in = all.iter_mut().find(|sign_in| sign_in.id == id)?;
            if sign_in.is_open() {
                sign_in.end(SignInState::Cancelled);
            }
            Some(sign_in.standing())
        })
    }

    /// Ends the one for a token that is being removed.
    pub fn cancel_for(&self, token: &str) {
        self.at(Instant::now(), |all| {
            for sign_in in all.iter_mut() {
                if sign_in.token == token && sign_in.is_open() {
                    sign_in.end(SignInState::Cancelled);
                }
            }
        });
    }

    /// For the worker that started it, until ten minutes after its time was up. `None`: there is none, or it is somebody
    /// else's.
    pub fn standing_for(&self, now: Instant, id: &str, reader: &str) -> Option<Standing> {
        self.at(now, |all| {
            all.iter()
                .find(|sign_in| sign_in.id == id && sign_in.reader.as_deref() == Some(reader))
                .filter(|sign_in| now.saturating_duration_since(sign_in.started) < LIFE * 2)
                .map(SignIn::standing)
        })
    }

    pub fn standing(&self, now: Instant, id: &str) -> Option<Standing> {
        self.at(now, |all| {
            all.iter()
                .find(|sign_in| sign_in.id == id)
                .map(SignIn::standing)
        })
    }
}

#[cfg(test)]
mod tests;
