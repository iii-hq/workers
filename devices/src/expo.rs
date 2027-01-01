//! Cloud simulators from Expo. Each is a session that costs its account money
//! until it stops, so every one is noted before Expo is asked for it, is asked
//! for once and never again, and is stopped until Expo says that it is over.
//!
//! `leases` tells a device's life as for any source. Only what it can't know is
//! kept here: see [`ledger`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use arc_swap::ArcSwapOption;
use url::Url;

use crate::allowed::Allowed;
use crate::commands::Do;
use crate::config::ExpoConfig;
use crate::expo_api::{ADDRESS, ExpoApi, Refusal, Screen, Session, Wish};
use crate::models::{Model, Platform};
use crate::source::{Failure, Input, Lease, Progress, Token, other};
use crate::sums::Sums;

mod apps;
pub mod day;
pub mod ledger;
pub mod preview;
pub mod spent;

use day::Day;
use ledger::{Entry, Ledger, MAY_RUN_FOR, UNCERTAIN_FOR, now_ms};
use preview::Preview;
use spent::{Price, Spent};

/// Expo's own program waits this long for a simulator.
const START_WITHIN: Duration = Duration::from_secs(15 * 60);
/// So often Expo is asked whether one that was stopped is over.
const LOOKS: u32 = 3;
/// Expo picks the model and the version.
const VERSION: &str = "Cloud";

/// How long is waited between two questions.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// While a simulator starts.
    pub starting: Duration,
    /// While one stops.
    pub stopping: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            starting: Duration::from_secs(5),
            stopping: Duration::from_secs(2),
        }
    }
}

/// What outlives a change of a source's settings: its sessions, and the tokens
/// they are stopped with. The newest one comes first. Those before it are tried
/// when Expo refuses it: it can be mistyped, or another account's.
struct Books {
    ledger: Ledger,
    spent: Spent,
    /// The same for all sources.
    day: Arc<Day>,
    api: ArcSwapOption<ExpoApi>,
    older: Mutex<Vec<Arc<ExpoApi>>>,
}

/// So many tokens of before are remembered, until the worker ends.
const OLDER: usize = 3;

impl Books {
    fn older(&self) -> MutexGuard<'_, Vec<Arc<ExpoApi>>> {
        self.older.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn renew(&self, api: ExpoApi) {
        let api = Arc::new(api);
        let before = self.api.swap(Some(api.clone()));
        let mut older = self.older();
        if let Some(before) = before {
            older.insert(0, before);
        }
        let mut seen: Vec<Arc<ExpoApi>> = vec![api];
        older.retain(|one| {
            let new = !seen.iter().any(|s| s.is_same(one));
            seen.push(one.clone());
            new
        });
        older.truncate(OLDER);
    }
}

/// Where Expo is, and where its sessions are noted.
pub struct Near {
    folder: PathBuf,
    address: Url,
    pace: Pace,
    /// By the source's id.
    books: Mutex<HashMap<String, Arc<Books>>>,
    day: Arc<Day>,
    pub sums: Arc<Sums>,
    pub allowed: Allowed,
}

impl Near {
    /// `folder`: the worker's data.
    pub fn new(folder: &Path) -> Self {
        let address = Url::parse(ADDRESS).expect("Expo's address is one");
        Self::at(folder, address, Pace::default())
    }

    /// For tests: a made-up Expo.
    pub fn at(folder: &Path, address: Url, pace: Pace) -> Self {
        let allowed = Allowed::new(folder);
        let folder = folder.join("expo");
        Self {
            day: Arc::new(Day::new(folder.clone(), allowed.clone())),
            allowed,
            // No source's id has a line like this in it.
            sums: Arc::new(Sums::new(folder.join("_sums.json"))),
            folder,
            address,
            pace,
            books: Mutex::default(),
        }
    }

    fn books(&self, id: &str) -> Arc<Books> {
        let mut books = self.books.lock().unwrap_or_else(PoisonError::into_inner);
        // An id that isn't right is refused, but asked about before that.
        let of_ids = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let file = id.replace(|c: char| !of_ids(c), "_");
        let new = || {
            Arc::new(Books {
                ledger: Ledger::new(self.folder.join(format!("{file}.json"))),
                // No id has a line like this in it.
                spent: Spent::new(self.folder.join(format!("{file}{}", spent::FILE))),
                day: self.day.clone(),
                api: ArcSwapOption::empty(),
                older: Mutex::default(),
            })
        };
        books.entry(id.to_string()).or_insert_with(new).clone()
    }

    pub fn api(&self, token: Token) -> Result<ExpoApi, String> {
        ExpoApi::new(&self.address, token)
    }

    /// Whether one more of this source fits into what it may cost in a day.
    pub fn has_room(&self, paid: &ExpoConfig) -> Result<(), String> {
        let Books { spent, ledger, .. } = &*self.books(&paid.id);
        spent.has_room(price(paid), paid.max_cents_per_day, ledger)?;
        self.day.has_room(paid.max_minutes)
    }

    /// Whether it can't be told any more what was started here in a day.
    pub fn count_is_lost(&self, id: &str) -> bool {
        let Books { spent, ledger, .. } = &*self.books(id);
        spent.is_lost(ledger) || ledger.may_run().is_err()
    }

    /// Count again, for a person who looked at Expo. Changes nothing while the
    /// count can be read.
    pub fn count_again(&self, paid: &ExpoConfig) -> Result<(), String> {
        let Books { spent, ledger, .. } = &*self.books(&paid.id);
        ledger.start_over()?;
        spent.start_over(paid.cents_per_minute, ledger)
    }

    /// The leases of a source that have to be taken for running.
    pub fn may_run(&self, id: &str) -> Result<Vec<String>, String> {
        self.books(id).ledger.may_run()
    }

    /// All that is noted of a source, also what Expo refused.
    pub fn noted(&self, id: &str) -> Result<Vec<String>, String> {
        let entries = self.books(id).ledger.entries()?;
        Ok(entries.into_iter().map(|entry| entry.lease).collect())
    }

    /// A source as the settings have it. Expo isn't asked anything for that.
    pub fn source(&self, config: &ExpoConfig, token: Token) -> Result<Expo, String> {
        let books = self.books(&config.id);
        books.renew(self.api(token)?);
        Ok(Expo {
            config: config.clone(),
            books,
            pace: self.pace,
            stand_in: self.address.as_str() != ADDRESS,
            sums: self.sums.clone(),
            previews: Mutex::default(),
        })
    }
}

pub struct Expo {
    config: ExpoConfig,
    books: Arc<Books>,
    pace: Pace,
    /// For tests: Expo is on this same machine, and so are its screens.
    stand_in: bool,
    sums: Arc<Sums>,
    /// By lease. Expo tells them again after a restart.
    previews: Mutex<HashMap<String, Arc<Preview>>>,
}

fn price(paid: &ExpoConfig) -> Price {
    Price {
        cents_per_minute: paid.cents_per_minute,
        minutes: paid.max_minutes,
    }
}

fn model_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Ios => "iPhone (Expo Simulator)",
        Platform::Android => "Android (Expo Simulator)",
    }
}

impl Expo {
    fn previews(&self) -> MutexGuard<'_, HashMap<String, Arc<Preview>>> {
        self.previews.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn api(&self) -> Result<Arc<ExpoApi>, Failure> {
        let api = self.books.api.load_full();
        api.ok_or_else(|| other("the Expo access token wasn't read yet"))
    }

    /// The settings it was made with: what one costs, and who pays.
    pub fn config(&self) -> &ExpoConfig {
        &self.config
    }

    /// Something about a session that is there already.
    async fn asked<T, F>(&self, ask: impl Fn(Arc<ExpoApi>) -> F) -> Result<T, Failure>
    where
        F: Future<Output = Result<T, Refusal>>,
    {
        let refused = match ask(self.api()?).await {
            Ok(answer) => return Ok(answer),
            Err(refusal) => refusal,
        };
        if refused.for_sure {
            let older = self.books.older().clone();
            for api in older {
                if let Ok(answer) = ask(api).await {
                    return Ok(answer);
                }
            }
        }
        Err(refused.into())
    }

    async fn session(&self, id: &str) -> Result<Session, Failure> {
        self.asked(|api| async move { api.session(id).await }).await
    }

    pub fn has(&self, token: &Token) -> bool {
        self.books
            .api
            .load()
            .as_ref()
            .is_some_and(|api| api.has(token))
    }

    /// Expo picks the simulator, so there is one of each kind.
    pub async fn models(&self) -> Result<Vec<Model>, Failure> {
        let model = |platform| Model {
            platform,
            name: model_name(platform).into(),
            version: VERSION.into(),
            id: None,
            running: false,
            phone: false,
            closed_to_us: None,
        };
        Ok([Platform::Ios, Platform::Android].map(model).into())
    }

    /// Start a session called after `lease`, once. Asked again with the same
    /// name, or after a restart (`may_start` is false), it only looks whether
    /// the earlier try went through.
    pub async fn ask(
        &self,
        model: &Model,
        lease: &str,
        may_start: bool,
    ) -> Result<String, Failure> {
        let ledger = &self.books.ledger;
        let Some(entry) = ledger.entry(lease).map_err(other)? else {
            if !may_start {
                return Err(other(
                    "the worker restarted before Expo was asked, so nothing was started; open it \
                     again",
                ));
            }
            return self.start(model, lease).await;
        };
        match self.find(&entry).await? {
            Some(_) => Ok(lease.to_string()),
            None if entry.refused => Err(other("Expo refused to start it")),
            None if entry.age() < UNCERTAIN_FOR => Err(Failure::Unreachable(
                "Expo didn't say whether it started a simulator; if it did, it is stopped as \
                 soon as Expo lists it"
                    .into(),
            )),
            None => {
                ledger.rule_out(lease).map_err(other)?;
                Err(other("Expo didn't start a simulator; open it again"))
            }
        }
    }

    /// The only way to a new session.
    async fn start(&self, model: &Model, lease: &str) -> Result<String, Failure> {
        let api = self.api()?;
        let config = &self.config;
        let entry = Entry {
            lease: lease.to_string(),
            name: format!("iii · {} · {lease}", config.called()),
            project: config.project.trim().to_string(),
            platform: model.platform,
            asked_ms: now_ms(),
            max_minutes: config.max_minutes,
            session: None,
            refused: false,
            ruled_out: false,
            over: false,
        };
        let wish = Wish {
            project: &entry.project,
            platform: entry.platform,
            name: &entry.name,
            max_minutes: config.max_minutes,
            idle_minutes: config.idle_minutes,
        };
        let ledger = &self.books.ledger;
        let at_once = config.limits().at_once;
        // Whoever asks, and whatever they call themselves.
        let spent = &self.books.spent;
        let most = config.max_cents_per_day;
        {
            let day = &self.books.day;
            let _alone = day.alone();
            (spent.has_room(price(config), most, ledger)).map_err(other)?;
            day.has_room(config.max_minutes).map_err(other)?;
            (spent.begin(lease, price(config), most, ledger)).map_err(other)?;
        }
        if let Err(why) = ledger.begin(entry.clone(), at_once) {
            spent.over(lease, 0, ledger);
            return Err(other(why));
        }
        let noted = match api.create(&wish).await {
            Ok(session) => ledger.found(lease, &session),
            Err(refusal) => {
                if refusal.for_sure {
                    spent.over(lease, 0, ledger);
                    if let Err(why) = ledger.refuse(lease) {
                        tracing::warn!(%why, "a refused Expo simulator still takes a place");
                    }
                }
                return Err(refusal.into());
            }
        };
        // Without its id it is found by its name.
        if let Err(why) = noted {
            tracing::warn!(%why, "Expo's id of a simulator wasn't noted");
        }
        Ok(lease.to_string())
    }

    /// Expo's id for a session: as it was noted, or by its name there.
    async fn find(&self, entry: &Entry) -> Result<Option<String>, Failure> {
        if let Some(session) = &entry.session {
            return Ok(Some(session.clone()));
        }
        let project = entry.project.as_str();
        let active = self
            .asked(|api| async move { api.active(project).await })
            .await?;
        let Some(ours) = active.into_iter().find(|s| s.name == entry.name) else {
            return Ok(None);
        };
        let ledger = &self.books.ledger;
        ledger.found(&entry.lease, &ours.id).map_err(other)?;
        Ok(Some(ours.id))
    }

    /// Expo says that it doesn't run.
    fn forget(&self, lease: &str) -> Result<(), Failure> {
        self.previews().remove(lease);
        // First what it cost: once it is forgotten, it counts as one that never
        // came.
        if let Ok(Some(entry)) = self.books.ledger.entry(lease) {
            let minutes = entry.age().as_secs().div_ceil(60);
            let ran = u32::try_from(minutes).unwrap_or(u32::MAX);
            let ran = if entry.session.is_some() { ran } else { 0 };
            self.sums.over(lease, ran);
            self.books.spent.over(lease, ran, &self.books.ledger);
        }
        self.books.ledger.forget(lease).map_err(other)
    }

    /// How far a start is. One that takes too long, or can't be used, is
    /// stopped. A miss is `leases`' to try again.
    pub async fn progress(&self, lease: &str, wait: bool) -> Result<Progress, Failure> {
        let entry = self.books.ledger.entry(lease).map_err(other)?;
        // It was stopped in between.
        let Some(entry) = entry else {
            return Ok(Progress::Cancelled);
        };
        let Some(id) = self.find(&entry).await? else {
            return Err(Failure::Unreachable(
                "Expo doesn't list the simulator yet".into(),
            ));
        };
        let so_far = match self.session(&id).await? {
            Session::Over => {
                self.forget(lease)?;
                let why = "Expo ended the simulator before it was ready; open it again";
                return Ok(Progress::Failed(other(why)));
            }
            Session::Running(Some(screen)) => {
                let preview = Preview::open(screen, entry.platform, self.stand_in).await?;
                self.previews().insert(lease.to_string(), Arc::new(preview));
                return Ok(Progress::Granted(as_lease(&entry)));
            }
            Session::Running(None) => {
                return Ok(self
                    .give_up(lease, "Expo gave no way to the simulator's screen")
                    .await);
            }
            Session::Queued => Progress::Queued(None),
            Session::Starting => Progress::Preparing,
        };
        if entry.age() > START_WITHIN {
            let why = "Expo didn't have the simulator ready in 15 minutes";
            return Ok(self.give_up(lease, why).await);
        }
        if wait {
            tokio::time::sleep(self.pace.starting).await;
        }
        Ok(so_far)
    }

    async fn give_up(&self, lease: &str, why: &str) -> Progress {
        // One that can't be stopped now is still noted, and tried again.
        let _ = self.release(lease).await;
        Progress::Failed(other(why))
    }

    /// A session can be stopped at any time, also while it starts.
    pub async fn cancel(&self, lease: &str) -> Result<bool, Failure> {
        match self.release(lease).await {
            Ok(()) | Err(Failure::LeaseEnded) => Ok(true),
            Err(Failure::Unknown) => Ok(false),
            Err(failure) => Err(failure),
        }
    }

    /// Nothing here makes Expo keep a session: it ends one that isn't used, by
    /// a limit it was given at the start. So this only looks whether it is
    /// still there.
    pub async fn renew(&self, lease: &str) -> Result<(), Failure> {
        self.lease(lease).await.map(|_| ())
    }

    /// Stop a session. Done only when Expo says so; `Unknown` while Expo lists
    /// no such session, but could still come to it.
    pub async fn release(&self, lease: &str) -> Result<(), Failure> {
        let Some(entry) = self.books.ledger.entry(lease).map_err(other)? else {
            return Err(Failure::LeaseEnded);
        };
        // By now Expo would list one, and would have ended it.
        let over = entry.age() >= MAY_RUN_FOR || (entry.refused && entry.age() >= UNCERTAIN_FOR);
        let found = match self.find(&entry).await {
            // Its project is gone, or was never right.
            Err(Failure::Other(_)) if over => None,
            found => found?,
        };
        let Some(id) = found else {
            if over {
                self.forget(lease)?;
                return Err(Failure::LeaseEnded);
            }
            if entry.age() >= UNCERTAIN_FOR && !entry.ruled_out {
                self.books.ledger.rule_out(lease).map_err(other)?;
            }
            return Err(Failure::Unknown);
        };
        self.stop(&id).await?;
        self.forget(lease)
    }

    async fn stop(&self, id: &str) -> Result<(), Failure> {
        let refused = match self.asked(|api| async move { api.stop(id).await }).await {
            Ok(true) => return Ok(()),
            Ok(false) => None,
            Err(failure) => Some(failure),
        };
        for look in 0..LOOKS {
            // One that is over already may refuse to be stopped.
            if matches!(self.session(id).await, Ok(Session::Over)) {
                return Ok(());
            }
            if refused.is_some() || look + 1 == LOOKS {
                break;
            }
            tokio::time::sleep(self.pace.stopping).await;
        }
        let still =
            || Failure::Unreachable("Expo has not said yet that the simulator stopped".into());
        Err(refused.unwrap_or_else(still))
    }

    /// Those of ours that run, or of which Expo couldn't say: one that is unsure
    /// hides no other. Others in the same project are not looked at.
    pub async fn held(&self) -> Result<Vec<String>, Failure> {
        let mut held = Vec::new();
        let mut away = false;
        for entry in self.books.ledger.entries().map_err(other)? {
            if !away {
                match self.lease(&entry.lease).await {
                    Err(Failure::LeaseEnded | Failure::Unknown) => continue,
                    Err(Failure::Unreachable(_)) => away = true,
                    _ => {}
                }
            }
            held.push(entry.lease);
        }
        Ok(held)
    }

    pub async fn lease(&self, lease: &str) -> Result<Lease, Failure> {
        let (entry, _) = self.running(lease).await?;
        Ok(as_lease(&entry))
    }

    /// One of ours that runs, and where its screen is.
    async fn running(&self, lease: &str) -> Result<(Entry, Screen), Failure> {
        let entry = self.books.ledger.entry(lease).map_err(other)?;
        let entry = entry.ok_or(Failure::LeaseEnded)?;
        let id = self.find(&entry).await?.ok_or(Failure::Unknown)?;
        match self.session(&id).await? {
            Session::Running(Some(screen)) => Ok((entry, screen)),
            Session::Over => {
                self.forget(lease)?;
                Err(Failure::LeaseEnded)
            }
            _ => Err(Failure::Unknown),
        }
    }

    /// How long after its start Expo ends it by itself.
    pub fn longest(&self, lease: &str) -> Duration {
        let entry = self.books.ledger.entry(lease).ok().flatten();
        let minutes = entry.map_or(self.config.max_minutes, |e| e.max_minutes);
        Duration::from_secs(u64::from(minutes) * 60)
    }

    async fn preview(&self, lease: &str) -> Result<Arc<Preview>, Failure> {
        let known = self.previews().get(lease).cloned();
        if let Some(preview) = known {
            return Ok(preview);
        }
        let (entry, screen) = self.running(lease).await?;
        let preview = Arc::new(Preview::open(screen, entry.platform, self.stand_in).await?);
        self.previews().insert(lease.to_string(), preview.clone());
        Ok(preview)
    }

    /// Do something at the simulator itself. When it doesn't answer, Expo may
    /// have ended it: then that is what is told.
    pub async fn at<T, F>(
        &self,
        lease: &str,
        what: impl FnOnce(Arc<Preview>) -> F,
    ) -> Result<T, Failure>
    where
        F: Future<Output = Result<T, Failure>>,
    {
        let answer = what(self.preview(lease).await?).await;
        if matches!(answer, Err(Failure::Unreachable(_))) {
            // Where it is, is asked again before the next try.
            self.previews().remove(lease);
            if matches!(self.lease(lease).await, Err(Failure::LeaseEnded)) {
                return Err(Failure::LeaseEnded);
            }
        }
        answer
    }

    pub async fn exec(&self, lease: &str, _: Platform, what: Do<'_>) -> Result<Vec<u8>, Failure> {
        self.at(lease, |preview| async move { preview.exec(what).await })
            .await
    }

    pub async fn input(&self, lease: &str) -> Result<Input, Failure> {
        self.at(lease, |preview| async move { preview.input().await })
            .await
    }
}

fn as_lease(entry: &Entry) -> Lease {
    Lease {
        id: entry.lease.clone(),
        platform: entry.platform.as_str().into(),
        device: model_name(entry.platform).into(),
        os: VERSION.into(),
        udid: None,
        label: None,
    }
}
