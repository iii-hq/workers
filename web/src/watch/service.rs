//! All watches: start, stop, look, tell. The engine is behind [`Bus`], and
//! the time or the clock is an argument, so the tests need neither.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, TimeDelta, Utc};
use futures::StreamExt;
use tokio::sync::{Notify, OnceCell};

use super::look::{Look, Validators, look};
use super::observers::Audience;
use super::reading::{Reading, plain, read};
use super::types::{
    PageEvent, Part, StoppedBecause, Watch, WatchRequest, WatchResponse, WatchSpec,
};
use crate::config::SharedConfig;
use crate::ssrf::parse_target;

const DEFAULT_EVERY_MINUTES: u32 = 15;
const MIN_EVERY_MINUTES: u32 = 5;
const MAX_EVERY_MINUTES: u32 = 7 * 24 * 60;
const MAX_DAYS: i64 = 90;
const MAX_WATCHES: usize = 100;
const MAX_IGNORE: usize = 20;
const MAX_TEXT_CHARS: usize = 500;
/// How long `watch-status` still knows a watch that has ended.
const REMEMBER_ENDED: TimeDelta = TimeDelta::days(7);
const LOOKS_AT_ONCE: usize = 4;

/// What the watches need from the engine.
pub trait Bus: Send + Sync + 'static {
    fn load(&self) -> impl Future<Output = Result<Vec<Watch>, String>> + Send;
    fn save(&self, watch: &Watch) -> impl Future<Output = Result<(), String>> + Send;
    fn forget(&self, watch_id: &str) -> impl Future<Output = Result<(), String>> + Send;
    /// Call `web::page::on-event`.
    fn tell(&self, event: &PageEvent) -> impl Future<Output = Result<(), String>> + Send;
    /// Who hears of this watch right now.
    fn audience(&self, watch: &Watch) -> Audience;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    Invalid(String),
    /// The first look failed, so nothing was started.
    Unreadable(String),
    Conflict,
    NotFound,
    TooMany,
    Store(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(what) => write!(f, "INVALID_REQUEST: {what}"),
            Self::Unreadable(why) => write!(f, "UNREADABLE: the watch was not started: {why}"),
            Self::Conflict => write!(
                f,
                "WATCH_ID_IN_USE: this watch_id is another page, part or text; choose a new one"
            ),
            Self::NotFound => write!(f, "no watch has this watch_id"),
            Self::TooMany => write!(
                f,
                "TOO_MANY_WATCHES: {MAX_WATCHES} watches are running; stop one with web::page::unwatch"
            ),
            Self::Store(error) => write!(
                f,
                "STATE_UNAVAILABLE: watches are kept in the `state` worker: {error}"
            ),
        }
    }
}

pub struct Watches<B> {
    pub bus: B,
    config: SharedConfig,
    watches: Mutex<BTreeMap<String, Watch>>,
    /// For the next look at a URL. Every watch of it has seen that answer.
    validators: Mutex<HashMap<String, Validators>>,
    loaded: OnceCell<()>,
    /// Held while watches are changed, stored and told; never during a look.
    work: tokio::sync::Mutex<()>,
    /// Something happened that the loop should not sleep through.
    pub changed: Notify,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<B: Bus> Watches<B> {
    pub fn new(bus: B, config: SharedConfig) -> Self {
        Self {
            bus,
            config,
            watches: Mutex::default(),
            validators: Mutex::default(),
            loaded: OnceCell::new(),
            work: tokio::sync::Mutex::default(),
            changed: Notify::new(),
        }
    }

    /// Read the stored watches, once. Until that worked nothing starts, or a
    /// new watch could overwrite a stored one.
    pub async fn load(&self) -> Result<(), Failure> {
        self.loaded
            .get_or_try_init(|| async {
                let stored = self.bus.load().await.map_err(Failure::Store)?;
                let by_id = stored.into_iter().map(|w| (w.spec.watch_id.clone(), w));
                lock(&self.watches).extend(by_id);
                self.changed.notify_one();
                Ok::<_, Failure>(())
            })
            .await
            .copied()
    }

    pub async fn watch(
        &self,
        request: WatchRequest,
        now: DateTime<Utc>,
    ) -> Result<WatchResponse, Failure> {
        self.load().await?;
        let spec = check(request, now)?;
        if let Some(running) = self.running(&spec)? {
            return Ok(running);
        }
        let config = self.config.load_full();
        let body = match look(&spec.part.url, &Validators::default(), &config, now).await {
            Look::Page(body) => body,
            Look::Gone(status) => {
                let answer = format!("the website answered {status}");
                let known = self.gone_since(&spec, &answer, now).await?;
                return known.ok_or(Failure::Unreadable(answer));
            }
            Look::Away { error, .. } | Look::Failed(error) => {
                return Err(Failure::Unreadable(error));
            }
            Look::Unchanged => return Err(Failure::Unreadable("the website sent no page".into())),
        };
        let part = spec.part.clone();
        let reading = blocking(move || read(&body, &part))
            .await
            .map_err(Failure::Unreadable)?;
        if reading.characters == 0 {
            return Err(Failure::Unreadable(
                "`selector` finds no text on the page; it takes a tag, .class, #id or [attribute=value]".into(),
            ));
        }

        let _work = self.work.lock().await;
        if let Some(running) = self.running(&spec)? {
            return Ok(running);
        }
        let running = lock(&self.watches).values().filter(|w| w.live()).count();
        if running >= MAX_WATCHES {
            return Err(Failure::TooMany);
        }
        let (ids, untold) = match self.get(&spec.watch_id) {
            Ok(mut ended) => (ended.ids, ended.take_untold()),
            Err(_) => (0, Vec::new()),
        };
        let mut watch = Watch::start(spec, reading, ids, now);
        // Whoever watches observes first, so its observer is there by now.
        let audience = self.bus.audience(&watch);
        watch.heard_by(audience);
        self.bus.save(&watch).await.map_err(Failure::Store)?;
        watch.unsaved = false;
        let response = WatchResponse {
            untold,
            ..watch.response()
        };
        // Others may watch this page too, and didn't see this answer.
        lock(&self.validators).remove(&watch.spec.part.url);
        lock(&self.watches).insert(watch.spec.watch_id.clone(), watch);
        self.changed.notify_one();
        Ok(response)
    }

    /// The answer for a watch that has ended, whatever ended it, when its page
    /// is gone: nothing starts, and what nobody was told is named. `None` for a
    /// watch nobody knows.
    async fn gone_since(
        &self,
        spec: &WatchSpec,
        answer: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<WatchResponse>, Failure> {
        let _work = self.work.lock().await;
        if let Some(running) = self.running(spec)? {
            return Ok(Some(running));
        }
        let Ok(mut watch) = self.get(&spec.watch_id) else {
            return Ok(None);
        };
        if watch.stopped_because != Some(StoppedBecause::Done) {
            watch.end(StoppedBecause::Done, now);
        }
        if watch.last_error.as_deref() != Some(answer) {
            watch.last_error = Some(answer.to_string());
            watch.unsaved = true;
        }
        let untold = watch.take_untold();
        if watch.unsaved {
            self.bus.save(&watch).await.map_err(Failure::Store)?;
            watch.unsaved = false;
        }
        let response = WatchResponse {
            untold,
            ..watch.response()
        };
        lock(&self.watches).insert(spec.watch_id.clone(), watch);
        Ok(Some(response))
    }

    /// The live watch with this id, if there is one, for the same thing.
    fn running(&self, spec: &WatchSpec) -> Result<Option<WatchResponse>, Failure> {
        match lock(&self.watches).get(&spec.watch_id) {
            Some(watch) if watch.spec.part != spec.part => Err(Failure::Conflict),
            Some(watch) if watch.live() => Ok(Some(watch.response())),
            _ => Ok(None),
        }
    }

    pub async fn unwatch(&self, id: &str, now: DateTime<Utc>) -> Result<WatchResponse, Failure> {
        self.load().await?;
        let _work = self.work.lock().await;
        let mut watch = self.get(id)?;
        // Whoever stops it doesn't want to hear of it.
        watch.outbox = None;
        watch.untold.clear();
        if watch.live() {
            watch.end(StoppedBecause::Unwatched, now);
        }
        self.bus.save(&watch).await.map_err(Failure::Store)?;
        watch.unsaved = false;
        let response = watch.response();
        lock(&self.watches).insert(id.to_string(), watch);
        Ok(response)
    }

    pub async fn status(&self, id: &str) -> Result<WatchResponse, Failure> {
        self.load().await?;
        Ok(self.get(id)?.response())
    }

    fn get(&self, id: &str) -> Result<Watch, Failure> {
        lock(&self.watches)
            .get(id)
            .cloned()
            .ok_or(Failure::NotFound)
    }

    /// Look at the pages that are due, then store and tell what came of it.
    /// Asks `clock` anew for each look: a tick with many slow websites takes
    /// minutes, and what is to happen 30 seconds after a look must not be
    /// overdue when the tick ends.
    pub async fn tick(&self, clock: impl Fn() -> DateTime<Utc> + Send + Sync) {
        let clock = &clock;
        let now = clock();
        let due: BTreeSet<String> = lock(&self.watches)
            .values()
            .filter(|w| w.looks() && w.next_look_at <= now && now < w.spec.expires_at)
            .map(|w| w.spec.part.url.clone())
            .collect();
        futures::stream::iter(due)
            .for_each_concurrent(LOOKS_AT_ONCE, |url| async move {
                self.look_at(&url, clock).await;
            })
            .await;
        self.settle(clock()).await;
    }

    /// One look for everybody who watches this page.
    async fn look_at(&self, url: &str, clock: &(impl Fn() -> DateTime<Utc> + Sync)) {
        let now = clock();
        let mut checking = false;
        let mut parts: Vec<(String, DateTime<Utc>, Part)> = Vec::new();
        for watch in lock(&self.watches).values() {
            if watch.looks() && watch.spec.part.url == url && !watch.too_early(now) {
                checking |= watch.checking();
                let (id, part) = (watch.spec.watch_id.clone(), watch.spec.part.clone());
                parts.push((id, watch.started_at, part));
            }
        }
        // Close looks are asked for without conditions: "not modified" would
        // hide the other variant of a page that has two.
        let since = if checking {
            Validators::default()
        } else {
            lock(&self.validators).get(url).cloned().unwrap_or_default()
        };
        let config = self.config.load_full();
        let look = Arc::new(look(url, &since, &config, now).await);
        let now = clock();
        // By the start too: a watch that was stopped and started again during
        // this look has a newer page already.
        let mut seen: HashMap<(String, DateTime<Utc>), Look<Reading>> = HashMap::new();
        for (id, started_at, part) in parts {
            let page = Arc::clone(&look);
            let read = || {
                blocking(move || match &*page {
                    Look::Page(body) => read(body, &part),
                    _ => Err("no page".into()),
                })
            };
            seen.insert((id, started_at), look.read_by(read).await);
        }

        let _work = self.work.lock().await;
        let mut nothing_new = true;
        for watch in lock(&self.watches).values_mut() {
            if watch.looks() && watch.spec.part.url == url {
                // `None`: too early for it, or started during this look.
                let own = seen.remove(&(watch.spec.watch_id.clone(), watch.started_at));
                nothing_new &= own.is_some_and(|own| watch.saw(own, now));
            }
        }
        let mut validators = lock(&self.validators);
        if !nothing_new {
            validators.remove(url);
        } else if let Look::Page(body) = &*look {
            validators.insert(url.to_string(), body.validators.clone());
        }
    }

    async fn settle(&self, now: DateTime<Utc>) {
        let _work = self.work.lock().await;
        let mut busy = Vec::new();
        let mut old = Vec::new();
        for (id, watch) in lock(&self.watches).iter_mut() {
            let audience = self.bus.audience(watch);
            let observed = watch.heard_by(audience);
            watch.settle(observed, now);
            if watch.unsaved || (observed && watch.outbox.is_some()) {
                busy.push(watch.clone());
            } else if watch
                .ended_at
                .is_some_and(|ended| now - ended >= REMEMBER_ENDED)
            {
                old.push(id.clone());
            }
        }
        for mut watch in busy {
            self.deliver(&mut watch).await;
            lock(&self.watches).insert(watch.spec.watch_id.clone(), watch);
        }
        for id in old {
            if self.bus.forget(&id).await.is_ok() {
                lock(&self.watches).remove(&id);
            }
        }
        let watches = lock(&self.watches);
        lock(&self.validators).retain(|url, _| {
            watches
                .values()
                .any(|w| w.looks() && w.spec.part.url == *url)
        });
    }

    /// Store first, then tell. What fails is tried again at the next tick.
    async fn deliver(&self, watch: &mut Watch) {
        self.store(watch).await;
        if watch.unsaved {
            return;
        }
        // Asked again: storing took a while, and so did the watches before this
        // one. An event told to nobody would count as told.
        let audience = self.bus.audience(watch);
        if !watch.heard_by(audience) {
            return;
        }
        let Some(event) = &watch.outbox else { return };
        let told = self.bus.tell(event).await;
        match told {
            Ok(()) => {
                watch.outbox = None;
                watch.unsaved = true;
                self.store(watch).await;
            }
            Err(error) => {
                tracing::warn!(watch_id = %watch.spec.watch_id, %error, "page event not told yet");
            }
        }
    }

    async fn store(&self, watch: &mut Watch) {
        if !watch.unsaved {
            return;
        }
        match self.bus.save(watch).await {
            Ok(()) => watch.unsaved = false,
            Err(error) => {
                tracing::warn!(watch_id = %watch.spec.watch_id, %error, "page watch not stored yet");
            }
        }
    }

    /// Whether anything runs or waits to be told.
    pub fn idle(&self) -> bool {
        !lock(&self.watches)
            .values()
            .any(|w| w.live() || w.outbox.is_some() || w.unsaved)
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err("the page could not be read".into()))
}

fn check(request: WatchRequest, now: DateTime<Utc>) -> Result<WatchSpec, Failure> {
    let invalid = |what: &str| Failure::Invalid(what.to_string());
    let id = &request.watch_id;
    let allowed = |c: u8| c.is_ascii_alphanumeric() || b"-_.:".contains(&c);
    if id.is_empty() || id.len() > 128 || !id.bytes().all(allowed) {
        return Err(invalid("watch_id takes 1 to 128 of A-Z a-z 0-9 _ . : -"));
    }
    let mut url = parse_target(&request.url).map_err(Failure::Invalid)?.url;
    if !url.username().is_empty() || url.password().is_some() {
        // It would be stored, and told in every event.
        return Err(invalid("url must not carry a user name or password"));
    }
    url.set_fragment(None);
    let mut selectors = request.selector.iter().chain(&request.ignore);
    if request.ignore.len() > MAX_IGNORE || selectors.any(|s| !is_selector(s.trim())) {
        return Err(invalid(
            "`selector` and `ignore` (at most 20) take a tag, .class, #id or [attribute=value], without spaces or >",
        ));
    }
    let mut texts = request.text_appears.iter().chain(&request.text_disappears);
    if texts.any(|t| plain(t).is_empty() || t.chars().count() > MAX_TEXT_CHARS) {
        return Err(invalid("a text to look for has 1 to 500 characters"));
    }
    if request.text_appears.is_some() && request.text_appears == request.text_disappears {
        return Err(invalid(
            "text_appears and text_disappears are the same; without both, every change is told",
        ));
    }
    let every_minutes = request.every_minutes.unwrap_or(DEFAULT_EVERY_MINUTES);
    if !(MIN_EVERY_MINUTES..=MAX_EVERY_MINUTES).contains(&every_minutes) {
        return Err(invalid("every_minutes goes from 5 to 10080"));
    }
    if request.expires_at <= now || request.expires_at > now + TimeDelta::days(MAX_DAYS) {
        // An agent often doesn't know what day it is.
        return Err(Failure::Invalid(format!(
            "expires_at must be in the future, at most 90 days away; it is {} now",
            now.format("%Y-%m-%dT%H:%M:%SZ")
        )));
    }
    Ok(WatchSpec {
        watch_id: request.watch_id,
        part: Part {
            url: url.into(),
            selector: request.selector.map(|s| s.trim().to_string()),
            ignore: request.ignore.iter().map(|s| s.trim().into()).collect(),
            text_appears: request.text_appears,
            text_disappears: request.text_disappears,
        },
        every_minutes,
        stop_on: request.stop_on,
        expires_at: request.expires_at,
    })
}

/// The selectors the parser really applies: it reads `a b` and `a > b` too,
/// and then matches nothing.
fn is_selector(selector: &str) -> bool {
    !selector.is_empty()
        && !selector.contains([' ', '>', ','])
        && tl::parse("", tl::ParserOptions::default())
            .is_ok_and(|dom| dom.query_selector(selector).is_some())
}
