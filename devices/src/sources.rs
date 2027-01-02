//! The sources in the settings, reached when they are needed: with their token,
//! if they have one, and only at the address that token was given for.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::Mutex as AsyncMutex;

use crate::allowed::Allowed;
use crate::config::{ExpoConfig, Settings, SharedConfig};
use crate::expo::Near;
use crate::expo_api::{ADDRESS, Viewer};
use crate::leases::Limits;
use crate::machine::{Machine, Pace};
use crate::places::Places;
use crate::secrets::{Missing, Read, reference};
use crate::source::Source;
use crate::sums::Sums;

/// A token is read again after this long, in case nobody told that it changed.
const TOKEN_FOR: Duration = Duration::from_secs(5 * 60);
/// A source is reached anew so many times when its token changes meanwhile.
const TRIES: u32 = 5;

/// A source that was reached.
struct Known {
    settings: Settings,
    source: Arc<Source>,
    /// `None`: read the token again before the next use.
    read: Option<Instant>,
}

pub struct Sources {
    config: SharedConfig,
    token: Read,
    places: Places,
    near: Near,
    known: Mutex<HashMap<String, Known>>,
    /// How often the tokens had to be read again. It changes, and is compared,
    /// while `known` is locked.
    changes: AtomicU64,
    /// The sources without a token that were taken out. One that comes back is
    /// the same again: two would keep the same notes.
    left: Mutex<Vec<Known>>,
    /// A source without a token is made once, whoever asks first: a machine
    /// keeps notes of its own.
    making: AsyncMutex<()>,
}

impl Sources {
    pub fn new(config: SharedConfig, token: Read, places: Places, near: Near) -> Self {
        Self {
            config,
            token,
            places,
            near,
            known: Mutex::default(),
            changes: AtomicU64::default(),
            left: Mutex::default(),
            making: AsyncMutex::default(),
        }
    }

    /// What only somebody at this computer allows.
    pub fn allowed(&self) -> &Allowed {
        &self.near.allowed
    }

    fn known(&self) -> MutexGuard<'_, HashMap<String, Known>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What it has of ours goes back.
    fn leave(&self, known: Known) {
        known.source.retire();
        if known.settings.secret().is_none() {
            let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
            left.push(known);
        }
    }

    /// Give back what is open on machines that left the settings while this
    /// worker was away. `folder` is where the machines' notes are.
    pub fn find_left_behind(&self, folder: &Path) {
        let config = self.config.load();
        let machines = Machine::left_behind(&config.machines, folder, "ssh", Pace::default());
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        left.extend(machines.into_iter().map(|(config, machine)| Known {
            settings: Settings::Machine(config),
            source: Arc::new(Source::Machine(machine)),
            read: None,
        }));
    }

    fn back(&self, settings: &Settings) -> Option<Arc<Source>> {
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |known: &Known| {
            known.settings.id() == settings.id() && known.settings.same_place(settings)
        };
        let at = left.iter().position(same)?;
        let source = left.swap_remove(at).source;
        source.stay();
        source.rename(settings.name());
        Some(source)
    }

    /// A source that was reached before, without reaching for it.
    pub fn connected(&self, id: &str) -> Option<Arc<Source>> {
        self.known().get(id).map(|known| known.source.clone())
    }

    /// The source, once it is known to be one that may be used.
    pub async fn reach(&self, id: &str) -> Result<(Arc<Source>, Limits), Missing> {
        for _ in 0..TRIES {
            let since = self.changes.load(Ordering::SeqCst);
            match self.try_to_reach(id, since).await {
                Ok(Some(reached)) => return Ok(reached),
                Err(missing) if self.known_since(since).is_some() => return Err(missing),
                // What came of an old token, good or bad, isn't so any more.
                _ => {}
            }
        }
        Err(Missing {
            why: "its token or the settings change all the time; try again in a moment".into(),
            for_sure: false,
        })
    }

    /// What is known, unless the tokens have to be read again since. Whoever asked
    /// before that has an old one in hand, and puts it over no newer one.
    fn known_since(&self, since: u64) -> Option<MutexGuard<'_, HashMap<String, Known>>> {
        let known = self.known();
        (self.changes.load(Ordering::SeqCst) == since).then_some(known)
    }

    /// `None` when the tokens have to be read again meanwhile.
    async fn try_to_reach(
        &self,
        id: &str,
        since: u64,
    ) -> Result<Option<(Arc<Source>, Limits)>, Missing> {
        let no = |why: String| Missing {
            why,
            for_sure: false,
        };
        let settings = {
            let config = self.config.load();
            let found = config.sources().into_iter().find(|(s, _)| s.id() == id);
            let (settings, fine) =
                found.ok_or_else(|| no("unknown source: see devices::list".into()))?;
            fine.map_err(no)?;
            settings
        };
        let limits = settings.limits();
        let _alone = match settings.secret() {
            None => Some(self.making.lock().await),
            Some(_) => None,
        };
        let before = {
            let known = self.known();
            // Something about where it is changed: another source.
            let same = known.get(id).filter(|k| k.settings.same_place(&settings));
            if let Some(same) = same
                && same.settings == settings
                && same.read.is_some_and(|at| at.elapsed() < TOKEN_FOR)
            {
                return Ok(Some((same.source.clone(), limits)));
            }
            same.map(|k| k.source.clone())
        };
        let source = match settings.secret() {
            None => match before {
                Some(source) => {
                    source.rename(settings.name());
                    source
                }
                None => match self.back(&settings) {
                    Some(source) => source,
                    None => Arc::new(settings.connect(None, &self.near).await.map_err(no)?),
                },
            },
            Some((reference, address)) => {
                let secret = match ((self.token)(reference.clone()).await, &before) {
                    (Ok(secret), _) => secret,
                    // The secrets worker restarts: no reason to lose sight of a device.
                    (Err(missing), Some(source)) if !missing.for_sure => {
                        let same = self.known_since(since);
                        return Ok(same.map(|_| (source.clone(), limits)));
                    }
                    (Err(missing), _) => {
                        if let Some(mut known) = self.known_since(since) {
                            known.remove(id);
                        }
                        return Err(missing);
                    }
                };
                {
                    let Some(_same) = self.known_since(since) else {
                        return Ok(None);
                    };
                    let allowed = self.places.allow(&reference, address, secret.change);
                    allowed.map_err(no)?;
                }
                let token = secret.token;
                match before.filter(|source| source.has(&token)) {
                    Some(source) => source,
                    None => {
                        Arc::new((settings.connect(Some(token), &self.near).await).map_err(no)?)
                    }
                }
            }
        };
        let has_token = settings.secret().is_some();
        let new = Known {
            settings,
            source: source.clone(),
            read: Some(Instant::now()),
        };
        let before = {
            // A source without a token is the only one of its kind: it stays.
            let known = match has_token {
                true => self.known_since(since),
                false => Some(self.known()),
            };
            let Some(mut known) = known else {
                return Ok(None);
            };
            known.insert(id.to_string(), new)
        };
        if let Some(before) = before.filter(|b| !Arc::ptr_eq(&b.source, &source)) {
            self.leave(before);
        }
        Ok(Some((source, limits)))
    }

    /// Whose an Expo source's token is, and what projects are there. It needs no
    /// project of its own yet.
    pub async fn account(&self, id: &str) -> Result<Viewer, String> {
        let sources = self.config.load().without_projects().sources();
        let mut sources = sources.into_iter();
        let found = sources.find(|(s, _)| s.id() == id && matches!(s, Settings::Expo(_)));
        let (settings, fine) = found.ok_or("unknown Expo source: save it first")?;
        fine?;
        let (reference, address) = settings.secret().ok_or("it has no access token")?;
        let secret = (self.token)(reference.clone()).await.map_err(|m| m.why)?;
        self.places.allow(&reference, address, secret.change)?;
        let api = self.near.api(secret.token)?;
        api.viewer().await.map_err(|refusal| refusal.why)
    }

    /// The same for a token that isn't in the settings yet, by its place in the
    /// `secrets` worker.
    pub async fn account_of(&self, token: &str) -> Result<Viewer, String> {
        let reference = reference(token).ok_or("store the token in the secrets worker first")?;
        let sources = self.config.load().sources();
        let elsewhere = |(settings, _): &(Settings, _)| {
            (settings.secret()).is_some_and(|(theirs, to)| theirs == reference && to != ADDRESS)
        };
        if sources.iter().any(elsewhere) {
            return Err(
                "that secret belongs to another source; store Expo's token under a name of its own"
                    .into(),
            );
        }
        let secret = (self.token)(reference.clone()).await.map_err(|m| m.why)?;
        self.places.allow(&reference, ADDRESS, secret.change)?;
        let api = self.near.api(secret.token)?;
        api.viewer().await.map_err(|refusal| refusal.why)
    }

    /// Whether it lost the way to its devices, and looks for it.
    pub fn is_reconnecting(&self, id: &str) -> bool {
        let known = self.known();
        known.get(id).is_some_and(|k| k.source.is_reconnecting())
    }

    /// The settings of a source that costs money.
    pub fn paid(&self, id: &str) -> Option<ExpoConfig> {
        let config = self.config.load();
        config.expo.iter().find(|expo| expo.id == id).cloned()
    }

    /// What people allowed their chats to spend.
    pub fn sums(&self) -> &Sums {
        &self.near.sums
    }

    /// Whether this source costs money, by the settings.
    pub fn costs(&self, id: &str) -> bool {
        let sources = self.config.load().sources();
        sources.iter().any(|(s, _)| s.id() == id && s.costs())
    }

    /// Whether one more fits into what a source may cost in a day.
    pub fn has_room(&self, paid: &ExpoConfig) -> Result<(), String> {
        self.near.has_room(paid)
    }

    pub fn count_is_lost(&self, id: &str) -> bool {
        self.costs(id) && self.near.count_is_lost(id)
    }

    pub fn count_again(&self, paid: &ExpoConfig) -> Result<(), String> {
        self.near.count_again(paid)
    }

    /// The leases of a source that have to be taken for running, and costing.
    pub fn may_run(&self, id: &str) -> Result<Vec<String>, String> {
        self.near.may_run(id)
    }

    /// What a source that costs money has noted as started and not yet over.
    pub fn noted(&self, id: &str) -> Result<Vec<String>, String> {
        self.near.noted(id)
    }

    /// Whether something that isn't among `known` may run at a source and cost
    /// money. When that can't be told, it may.
    pub fn may_still_cost(&self, id: &str, known: &[String]) -> bool {
        self.costs(id)
            && (self.near.may_run(id))
                .map_or(true, |running| running.iter().any(|r| !known.contains(r)))
    }

    /// Whether it was reached and nothing about it changed since.
    pub fn is_known(&self, id: &str) -> bool {
        self.known().contains_key(id)
    }

    /// Read the tokens again before their next use.
    pub fn read_tokens_again(&self) {
        let mut known = self.known();
        self.changes.fetch_add(1, Ordering::SeqCst);
        for known in known.values_mut() {
            known.read = None;
        }
    }

    /// Forget the sources that aren't in the settings any more.
    pub fn keep_only(&self, ids: impl Fn(&str) -> bool) {
        let gone: Vec<_> = self.known().extract_if(|id, _| !ids(id)).collect();
        for (_, known) in gone {
            self.leave(known);
        }
    }

    /// The ids of all sources in the settings, usable or not.
    pub fn ids(&self) -> Vec<String> {
        let sources = self.config.load().sources();
        sources.iter().map(|(s, _)| s.id().to_string()).collect()
    }

    /// What this server may have of each.
    pub fn limits(&self) -> HashMap<String, Limits> {
        let sources = self.config.load().sources();
        let each = sources
            .iter()
            .map(|(s, _)| (s.id().to_string(), s.limits()));
        each.collect()
    }
}
