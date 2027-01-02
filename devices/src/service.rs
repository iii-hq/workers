//! What is done on the devices the sources lent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::stream::{self, Stream};
use iii_device_control::{Step, keys};
use serde_json::json;
use tokio::sync::Mutex as AsyncMutex;
use url::Url;

use crate::allowed::Phone;
use crate::commands::Do;
use crate::config::{ExpoConfig, Settings, SharedConfig};
use crate::expo::Near;
use crate::expo::preview::Preview;
use crate::frames::{Frame, Splitter};
use crate::hub::emu;
use crate::input::Line;
use crate::leases::{Held, Leases, Limits, Owner, Stage, Who};
use crate::models::{Model, Platform, is_a_phone, means_a_phone};
use crate::places::Places;
use crate::pool::address;
use crate::secrets::Read;
use crate::source::{Checked, Failure, Source};
use crate::sources::Sources;
use crate::sums::Whose;

/// While somebody watches, the device counts as used this often.
const WATCHED_EVERY: Duration = Duration::from_secs(30);
/// A source says that it is there every few seconds. Without a word for this
/// long, the line is dead.
const SILENT_FOR: Duration = Duration::from_secs(30);

/// One device in use by a call.
pub struct Using {
    pub id: String,
    pub platform: Platform,
    pub name: String,
    lease: String,
    source: Arc<Source>,
}

/// Whether a call may open a device that costs money.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pay {
    /// It didn't say so.
    No,
    /// An agent's, whatever it says.
    Agent,
    /// An agent's of a chat that is known: it can have a sum of its own.
    Chat,
    /// A person said so.
    Yes,
}

/// To whoever isn't a person at a page.
pub const PHONE: &str =
    "this is a real phone: only the person opens and uses it, on the Devices page";
/// `how`: the command, which stands after this one, or why there is none.
fn not_allowed(serial: &str, how: Result<String, String>) -> String {
    let what = format!("This is a real phone, serial number {serial}, and not allowed yet");
    match how {
        Ok(_) => format!(
            "{what}. Whoever is at the computer of the devices worker allows it there with this \
             command"
        ),
        Err(why) => format!("{what}: {why}"),
    }
}
/// A device doesn't say when it has pasted a text. Until then no other text gets
/// onto its clipboard.
const PASTES_WITHIN: Duration = Duration::from_secs(1);
/// To an agent that wants one that costs money.
const ASK: &str = "this one costs money: ask for it with devices::open-paid, or ask the person to \
                   open it on the Devices page";

/// What the calls for one device share.
#[derive(Default)]
struct Ways {
    /// Its input line, opened when it is first needed.
    line: AsyncMutex<Option<Arc<Line>>>,
    /// Its clipboard, from when a text gets there until it is pasted.
    clipboard: Arc<AsyncMutex<()>>,
}

pub struct Devices {
    pub config: SharedConfig,
    pub leases: Arc<Leases>,
    pub sources: Sources,
    /// By the device's id.
    ways: Mutex<HashMap<String, Arc<Ways>>>,
}

/// Why the pool ended a lease, by its own word for it.
fn in_words(reason: &str) -> &'static str {
    match reason {
        "explicit" => "it was given back",
        "expired" => "its time at the pool ran out",
        "killed" => "whoever runs the pool ended it",
        "idle" => "it went unused for too long, says the pool",
        "device-lost" => "the device stopped working",
        _ => "the pool ended the lease",
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Devices {
    pub fn new(
        config: SharedConfig,
        leases: Arc<Leases>,
        token: Read,
        places: Places,
    ) -> Arc<Self> {
        let near = Near::new(&crate::config::data_root());
        Self::with(config, leases, token, places, near)
    }

    /// With another Expo than the real one, for tests.
    pub fn with(
        config: SharedConfig,
        leases: Arc<Leases>,
        token: Read,
        places: Places,
        near: Near,
    ) -> Arc<Self> {
        Arc::new(Self {
            sources: Sources::new(config.clone(), token, places, near),
            config,
            leases,
            ways: Mutex::default(),
        })
    }

    // ── sources ─────────────────────────────────────────────────────────

    /// The settings or a secret changed: reach every source, and note which
    /// address its token belongs to.
    pub async fn settle_in(&self) {
        self.sources.read_tokens_again();
        let ids = self.sources.ids();
        let reached = ids.iter().map(|id| async move {
            if let Err(missing) = self.sources.reach(id).await {
                let why = missing.why;
                tracing::warn!(source = id, %why, "a source can't be used now");
            }
        });
        futures_util::future::join_all(reached).await;
    }

    /// What can be opened, source by source, and why one has nothing to say.
    /// `phones`: real ones too, for a person.
    pub async fn models(
        &self,
        only: Option<&str>,
        phones: bool,
    ) -> Vec<(String, Result<Vec<Model>, String>)> {
        let mut ids = self.sources.ids();
        ids.retain(|id| only.is_none_or(|only| id == only));
        self.models_of(ids, phones).await
    }

    async fn models_of(
        &self,
        ids: Vec<String>,
        phones: bool,
    ) -> Vec<(String, Result<Vec<Model>, String>)> {
        let ids = ids.into_iter();
        let asked = ids.map(|id| async move {
            let models = match self.sources.reach(&id).await {
                Ok((source, _)) => self
                    .models_at(&source, phones)
                    .await
                    .map_err(|e| e.to_string()),
                Err(missing) => Err(missing.why),
            };
            (id, models)
        });
        futures_util::future::join_all(asked).await
    }

    /// What one source has. `phones`: with a pool's real ones, for a person. Those
    /// that aren't allowed say what to type at this computer.
    async fn models_at(&self, source: &Source, phones: bool) -> Result<Vec<Model>, Failure> {
        let mut models = source.models().await?;
        let Source::Pool(pool) = source else {
            return Ok(models);
        };
        if !phones {
            return Ok(models);
        }
        match pool.phones().await {
            Ok(found) => {
                let allowed = self.sources.allowed();
                let trouble = allowed.trouble();
                models.extend(found.there.into_iter().map(|mut model| {
                    let serial = model.serial().unwrap_or_default();
                    if allowed.phone(pool.address(), serial).is_none() {
                        let why = trouble.clone().unwrap_or_else(|| {
                            not_allowed(serial, allowed.how(pool.address(), serial))
                        });
                        model.closed_to_us = Some(why);
                    }
                    model
                }));
            }
            // The rest is there all the same.
            Err(why) => tracing::warn!(%why, "a pool doesn't say which phones it has"),
        }
        Ok(models)
    }

    /// How a real phone of a source is allowed, if it is.
    pub fn allowed(&self, source: &str, serial: &str) -> Option<Phone> {
        let pool = self.address_of(source)?;
        self.sources.allowed().phone(&pool, serial)
    }

    /// The command that allows a real phone of a source, if that is what it needs
    /// and there is one.
    pub fn to_allow(&self, source: &str, serial: &str) -> Option<String> {
        let (pool, allowed) = (self.address_of(source)?, self.sources.allowed());
        let needs_it = allowed.trouble().is_none() && allowed.phone(&pool, serial).is_none();
        needs_it.then(|| allowed.how(&pool, serial).ok())?
    }

    fn address_of(&self, source: &str) -> Option<Url> {
        let settings = self.config.load().sources();
        let mut pools = settings
            .into_iter()
            .filter_map(|(settings, _)| match settings {
                Settings::Pool(pool) if pool.id == source => address(&pool.url).ok(),
                _ => None,
            });
        pools.next()
    }

    /// Look whether a source can be used, for a person in the settings.
    pub async fn check(&self, id: &str) -> Result<Checked, String> {
        let (source, _) = self.sources.reach(id).await.map_err(|m| m.why)?;
        source.check().await.map_err(|e| e.to_string())
    }

    /// Ask for a device: its id. Without a source's name, the first one
    /// that has such a model. Never one that costs money.
    pub async fn open(
        &self,
        source: Option<&str>,
        model: &str,
        owner: Option<Owner>,
    ) -> Result<String, String> {
        self.open_paying(source, model, owner, Pay::No).await
    }

    /// The same, and one that costs money too: with a person's word for it, and
    /// from the source they named.
    pub async fn open_paying(
        &self,
        source: Option<&str>,
        model: &str,
        owner: Option<Owner>,
        pay: Pay,
    ) -> Result<String, String> {
        let mut ids = self.sources.ids();
        match source {
            Some(source) => {
                if self.sources.costs(source) {
                    match pay {
                        // What a chat owns, its agent asked for.
                        Pay::Yes if owner.is_none() => {}
                        Pay::Chat if owner.is_some() => {}
                        Pay::No if owner.is_none() => {
                            return Err(
                                "this one costs money: it is opened only with `pay: true`".into()
                            );
                        }
                        _ => {
                            return Err(ASK.into());
                        }
                    }
                }
                ids.retain(|id| id == source);
            }
            None => ids.retain(|id| !self.sources.costs(id)),
        }
        let (id, source, limits, model) = self.ready(ids, model).await?;
        if let Some(paid) = source.paid() {
            self.sources.has_room(paid)?;
        }
        // Both of these a person at a screen has, and nobody else.
        if model.phone && (owner.is_some() || !matches!(pay, Pay::Yes | Pay::No)) {
            return Err(PHONE.into());
        }
        let device = self.leases.new_id(&id, model.phone);
        let paid = source.paid().cloned();
        let chat = owner.as_ref().map(|owner| owner.id.clone());
        let start = || {
            self.leases
                .open_as(&device, source.clone(), limits, model, owner)
        };
        match (paid, pay, chat) {
            (None, ..) | (Some(_), Pay::Yes, None) => start()?,
            (Some(paid), Pay::Chat, Some(chat)) => {
                if !self.spend(&paid, &chat, &device, start)? {
                    return Err(ASK.into());
                }
            }
            _ => return Err(ASK.into()),
        }
        Ok(device)
    }

    /// Start one that costs money for an agent, once `yes` tells that a person
    /// allowed it as `paid` says. What can stand in the way is looked at before: a
    /// yes counts once. With `chat_minutes` they allowed the chat so many. Answers
    /// with the device, and what `yes` told.
    pub async fn open_agreed(
        &self,
        paid: &ExpoConfig,
        model: &str,
        owner: Owner,
        chat_minutes: Option<u32>,
        yes: impl Future<Output = Result<String, String>>,
    ) -> Result<(String, String), String> {
        let source = paid.id.as_str();
        let (_, client, limits, model) = self.ready(vec![source.to_string()], model).await?;
        if client.paid() != Some(paid) {
            return Err("its settings changed just now; look at devices::models again".into());
        }
        self.leases.has_room(source, limits)?;
        if self.sources.may_run(source)?.len() >= limits.at_once {
            return Err(
                "as many of this source's simulators as it may have can still be running".into(),
            );
        }
        self.sources.has_room(paid)?;
        if let Some(minutes) = chat_minutes {
            if paid.cents_per_minute.saturating_mul(minutes) > paid.max_cents_per_day {
                return Err(format!(
                    "that is more than this source may cost in a day; chat_minutes has to be {} or \
                     less",
                    paid.max_cents_per_day / paid.cents_per_minute
                ));
            }
            let runs = |lease: &str| self.is_counted(source, lease);
            let in_use = self.sources.sums().in_use(&owner.id, source, runs);
            let least = in_use + paid.max_minutes;
            if minutes < least {
                return Err(format!(
                    "chat_minutes has to be {least} or more: {in_use} of this chat's are in use"
                ));
            }
        }
        let by = yes.await?;
        tracing::info!(
            source,
            by,
            chat_minutes,
            "a person allowed a simulator that costs money"
        );
        let device = self.leases.new_id(source, false);
        let chat = owner.id.clone();
        let start = || {
            self.leases
                .open_as(&device, client.clone(), limits, model, Some(owner))
        };
        let Some(minutes) = chat_minutes else {
            start()?;
            return Ok((device, by));
        };
        let terms = paid.terms();
        let whose = Whose {
            chat: &chat,
            source,
            terms: &terms,
        };
        self.sources.sums().allow(whose, minutes)?;
        if self.spend(paid, &chat, &device, start)? {
            Ok((device, by))
        } else {
            Err("this chat's minutes were used up in the same moment; ask again".into())
        }
    }

    /// Start `device` if the chat may still spend as much. False when not.
    fn spend(
        &self,
        paid: &ExpoConfig,
        chat: &str,
        device: &str,
        start: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        let terms = paid.terms();
        let whose = Whose {
            chat,
            source: &paid.id,
            terms: &terms,
        };
        let lease = device.split_once('/').map_or(device, |(_, lease)| lease);
        let runs = |lease: &str| self.is_counted(&paid.id, lease);
        let sums = self.sources.sums();
        sums.take(whose, (lease, paid.max_minutes), runs, start)
    }

    /// The first of these sources that has the model, reached.
    async fn ready(
        &self,
        ids: Vec<String>,
        model: &str,
    ) -> Result<(String, Arc<Source>, Limits, Model), String> {
        let mut said = Vec::new();
        for (id, models) in self.models_of(ids, means_a_phone(model)).await {
            let models = match models {
                Ok(models) => models,
                Err(why) => {
                    said.push(why);
                    continue;
                }
            };
            let wanted = model.trim();
            // A phone can have the same name as something that can be opened.
            let mut same: Vec<_> = models.into_iter().filter(|m| m.is(wanted)).collect();
            same.sort_by_key(|m| m.closed_to_us.is_some());
            let Some(model) = same.into_iter().next() else {
                continue;
            };
            if let Some(why) = &model.closed_to_us {
                let how = model.serial().and_then(|serial| self.to_allow(&id, serial));
                said.push(how.map_or(why.clone(), |how| format!("{why}: {how}")));
                continue;
            }
            let (source, limits) = self.sources.reach(&id).await.map_err(|m| m.why)?;
            return Ok((id, source, limits, model));
        }
        Err(if said.is_empty() {
            "no source has such a model: see devices::models".to_string()
        } else {
            said.join("; ")
        })
    }

    /// Whether a device can still be running and cost money, or is on its way.
    fn is_counted(&self, source: &str, lease: &str) -> bool {
        let id = format!("{source}/{lease}");
        let (held, coming) = self.leases.all();
        let coming = coming.into_iter();
        let mut coming = coming.filter(|(_, c)| !matches!(c.stage, Stage::Failed(_)));
        self.sources
            .may_run(source)
            .map_or(true, |runs| runs.iter().any(|r| r == lease))
            || held.iter().any(|(held, _)| *held == id)
            || coming.any(|(coming, _)| coming == id)
    }

    /// Whether something may run at a source and cost money that isn't in the
    /// list any more, or not yet again.
    pub fn may_still_cost(&self, id: &str) -> bool {
        let (held, coming) = self.leases.all();
        let held = held.into_iter().map(|(id, _)| id);
        let coming = coming.into_iter();
        let coming = coming.filter(|(_, c)| !matches!(c.stage, Stage::Failed(_)));
        let known = held.chain(coming.map(|(id, _)| id));
        let known: Vec<String> = known
            .filter_map(|device| Some(device.strip_prefix(id)?.strip_prefix('/')?.to_string()))
            .collect();
        self.sources.may_still_cost(id, &known)
    }

    // ── one device ──────────────────────────────────────────────────────

    /// Begin something on a device.
    pub async fn begin(&self, id: &str, who: &Who) -> Result<Using, String> {
        let held = self.leases.device(id, who)?;
        if is_a_phone(id) {
            if *who != Who::Person {
                return Err(PHONE.into());
            }
            if !self.may_use(&held) {
                return Err("this phone isn't allowed any more: it goes back now".into());
            }
            if let (Source::Pool(pool), Some(serial)) = (&*held.client, &held.lease.udid) {
                self.sources.allowed().used(pool.address(), serial);
            }
        }
        if self.leases.used(id) {
            self.told(id, held.client.renew(&held.lease.id).await)?;
            self.leases.renewed(id);
        }
        Ok(Using {
            id: id.to_string(),
            platform: Platform::parse(&held.lease.platform)
                .ok_or("this worker has no controls for such a device")?,
            name: held.lease.device,
            lease: held.lease.id,
            source: held.client,
        })
    }

    /// Whether a real phone that is open is still allowed.
    fn may_use(&self, held: &Held) -> bool {
        match (&*held.client, held.lease.udid.as_deref()) {
            (Source::Pool(pool), Some(serial)) => {
                let phone = self.sources.allowed().phone(pool.address(), serial);
                phone.is_some()
            }
            _ => false,
        }
    }

    /// One that was unplugged has to be allowed anew, and an open one that isn't
    /// allowed any more goes back.
    async fn look_after_phones(&self) {
        let allowed = self.sources.allowed();
        for id in self.sources.ids() {
            let Some(source) = self.sources.connected(&id) else {
                continue;
            };
            let Source::Pool(pool) = &*source else {
                continue;
            };
            let serials = allowed.phones_of(pool.address());
            if serials.is_empty() {
                continue;
            }
            // It can't be told now: at the next look.
            let Ok(phones) = pool.phones().await else {
                continue;
            };
            for serial in serials.iter().filter(|serial| phones.is_gone(serial)) {
                allowed.is_gone(pool.address(), serial);
                tracing::info!(
                    source = id,
                    serial,
                    "a phone was unplugged: it is allowed no more"
                );
            }
        }
        for (id, held) in self.leases.held() {
            if is_a_phone(&id) && !self.may_use(&held) {
                self.leases.give_back(&id).await;
            }
        }
    }

    /// What its source answered, in words; a lease that is over is taken note of.
    fn told<T>(&self, id: &str, answer: Result<T, Failure>) -> Result<T, String> {
        answer.map_err(|failure| {
            // One its source doesn't know just now is looked at again: see `leases`.
            if failure == Failure::LeaseEnded {
                self.leases.ended(id, self.over(id));
            }
            failure.to_string()
        })
    }

    /// Why this device is gone when its source says no more.
    fn over(&self, id: &str) -> &'static str {
        let held = self.leases.held().into_iter().find(|(h, _)| h == id);
        held.map_or("it is gone", |(_, held)| held.client.over())
    }

    /// Run one of the fixed commands.
    pub async fn run(&self, using: &Using, what: Do<'_>) -> Result<Vec<u8>, String> {
        let answer = using.source.run(&using.lease, using.platform, what).await;
        self.told(&using.id, answer)
    }

    fn ways(&self, using: &Using) -> Arc<Ways> {
        let mut ways = locked(&self.ways);
        ways.entry(using.id.clone()).or_default().clone()
    }

    /// The device's input line. Whoever comes second waits for the first to
    /// have opened it.
    pub async fn line(&self, using: &Using) -> Result<Arc<Line>, String> {
        let ways = self.ways(using);
        let mut slot = ways.line.lock().await;
        if let Some(line) = slot.as_ref().filter(|line| line.is_open()) {
            return Ok(line.clone());
        }
        *slot = None;
        let line = self.told(&using.id, Line::open(&using.source, &using.lease).await)?;
        *slot = Some(line.clone());
        Ok(line)
    }

    /// Something at the simulator itself that only Expo's have.
    pub async fn at_expo<T, F>(
        &self,
        using: &Using,
        what: impl FnOnce(Arc<Preview>) -> F,
    ) -> Result<T, String>
    where
        F: Future<Output = Result<T, Failure>>,
    {
        let Source::Expo(expo) = &*using.source else {
            return Err("this device's picture comes from devices::watch".into());
        };
        let answer = expo.at(&using.lease, what).await;
        self.told(&using.id, answer)
    }

    /// Press a button for a moment.
    pub async fn press(&self, using: &Using, button: &str) -> Result<(), String> {
        // It is passed over what a device doesn't have, and says nothing.
        if button == "back" && using.platform == Platform::Ios {
            return Err("an iPhone has no back button; swipe from the left edge".into());
        }
        let press = json!({ "op": "button", "button": button });
        self.play(using, vec![(press, 0)]).await
    }

    /// One finger of the live view, at a part of the screen's width and height.
    pub async fn touch(&self, using: &Using, phase: &str, x: f64, y: f64) -> Result<(), String> {
        let line = self.line(using).await?;
        let screen = line
            .screen()
            .ok_or("the line to the device broke; try again")?;
        let (x, y) = (x * screen.width, y * screen.height);
        line.finger(json!({ "op": "touch", "phase": phase, "x": x, "y": y }))
            .await
    }

    /// Play steps on it. A line that was closed with the lease is taken note of.
    pub async fn play(&self, using: &Using, steps: Vec<Step>) -> Result<(), String> {
        let line = self.line(using).await?;
        let played = line.play(steps).await;
        if line.lease_ended() {
            return self.told(&using.id, Err(Failure::LeaseEnded));
        }
        played
    }

    pub async fn type_text(&self, using: &Using, text: &str) -> Result<(), String> {
        let line = self.line(using).await?;
        if line.takes_text() {
            let steps = emu::text(text)?.into_iter().map(|c| (c, 0)).collect();
            return self.play(using, steps).await;
        }
        let commands = match keys::type_commands(text) {
            Some(commands) => commands,
            None => return self.paste(using, text).await,
        };
        self.play(using, commands.into_iter().map(|c| (c, 0)).collect())
            .await
    }

    /// Letters no US key has go over the clipboard, one text at a time: two calls
    /// would paste each other's.
    async fn paste(&self, using: &Using, text: &str) -> Result<(), String> {
        let keys = keys::chord_commands(&["cmd".into(), "v".into()])?;
        let clipboard = self.ways(using).clipboard.clone().lock_owned().await;
        self.run(using, Do::Copy(text)).await?;
        let pasted = self.play(using, keys.into_iter().map(|c| (c, 0)).collect());
        let pasted = pasted.await;
        tokio::spawn(async move {
            tokio::time::sleep(PASTES_WITHIN).await;
            drop(clipboard);
        });
        pasted
    }

    /// Its frames, for as long as somebody reads them. Each piece is
    /// looked at first: nothing but a picture goes on.
    pub async fn watch(
        self: &Arc<Self>,
        using: &Using,
    ) -> Result<impl Stream<Item = Result<Vec<u8>, String>> + Send + 'static, String> {
        let picture = self.told(&using.id, using.source.picture(&using.lease).await)?;
        let watching = (picture, Splitter::default(), Instant::now());
        let (this, id) = (self.clone(), using.id.clone());
        Ok(stream::unfold(Some(watching), move |watching| {
            let (this, id) = (this.clone(), id.clone());
            async move {
                let (mut picture, mut splitter, mut since) = watching?;
                let piece = match tokio::time::timeout(SILENT_FOR, picture.piece()).await {
                    Ok(Ok(Some(piece))) => piece,
                    Ok(Ok(None)) => return None,
                    _ => return Some((Err("the picture broke off".to_string()), None)),
                };
                let frames = match splitter.push(&piece) {
                    Ok(frames) => frames,
                    Err(why) => return Some((Err(why), None)),
                };
                let ended = frames.iter().find_map(|frame| match frame {
                    Frame::Ended(reason) => Some(in_words(reason)),
                    _ => None,
                });
                if let Some(why) = ended {
                    this.leases.ended(&id, why);
                    return Some((Ok(piece), None));
                }
                if since.elapsed() >= WATCHED_EVERY {
                    this.leases.used(&id);
                    since = Instant::now();
                }
                Some((Ok(piece), Some((picture, splitter, since))))
            }
        }))
    }

    // ── time passes ─────────────────────────────────────────────────────

    /// Keep what is used, give back what is not, and find again what this
    /// server had before a restart. Called every half minute.
    pub async fn look_after(&self) {
        let mut limits = self.sources.limits();
        let ids: Vec<String> = limits.keys().cloned().collect();
        for id in ids {
            let again = self.leases.may_find(&id);
            let ours = again || self.leases.held().iter().any(|(_, h)| h.source == id);
            // One that couldn't be reached yet is tried until it can.
            if !ours && self.sources.is_known(&id) {
                continue;
            }
            match self.sources.reach(&id).await {
                Ok((source, _)) if again => {
                    if let Err(error) = self.leases.find_again(&id, &source).await {
                        tracing::warn!(source = id, %error, "could not look for devices of before");
                    }
                }
                Ok(_) => {}
                // Its token was taken away: what it lent goes back.
                Err(missing) if missing.for_sure => {
                    limits.remove(&id);
                }
                Err(missing) if ours => {
                    let why = missing.why;
                    tracing::warn!(source = id, %why, "a source with devices of ours can't be used now");
                }
                Err(_) => {}
            }
        }
        for id in limits.keys().filter(|id| self.sources.costs(id)) {
            let noted = match self.sources.noted(id) {
                Ok(noted) if noted.is_empty() => continue,
                Ok(noted) => noted,
                Err(why) => {
                    tracing::warn!(source = id, %why, "can't tell what may run and cost money");
                    continue;
                }
            };
            if let Ok((source, _)) = self.sources.reach(id).await {
                self.leases.give_back_strays(id, &source, noted);
            }
        }
        self.look_after_phones().await;
        self.leases.look_after(&limits).await;
        self.sources.keep_only(|id| limits.contains_key(id));
        let held = self.leases.held();
        locked(&self.ways).retain(|id, _| held.iter().any(|(h, _)| h == id));
    }
}
