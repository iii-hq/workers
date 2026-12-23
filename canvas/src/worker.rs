//! What every function works with.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use serde_json::{Map, Value};
use tokio::sync::broadcast;

use crate::agent::Agents;
use crate::config::Config;
use crate::error::{Res, codes, refuse};
use crate::folder::fonts::{Fonts, on};
use crate::folder::{Canvas, Event, Store};
use crate::page::fetch::Fetch;
use crate::pictures::{Browser, Pictures};

/// What the settings are kept in.
#[async_trait::async_trait]
pub trait Keeper: Send + Sync + 'static {
    /// Saves the ones that changed, by name: `configuration` checks them, and
    /// tells of the change.
    async fn save(&self, changed: &Map<String, Value>) -> Res<()>;
}

/// The workers this one talks to.
pub struct Others {
    pub fetch: Arc<dyn Fetch>,
    pub browser: Arc<dyn Browser>,
    pub agents: Arc<dyn Agents>,
    pub keeper: Arc<dyn Keeper>,
}

pub struct Worker {
    pub store: Arc<Store>,
    pub pictures: Pictures,
    pub agents: Arc<dyn Agents>,
    pub keeper: Arc<dyn Keeper>,
    settings: RwLock<Config>,
    fonts: Fonts,
    /// Canvases whose fonts are being brought.
    bringing: Mutex<HashSet<String>>,
    /// An install of the browser is being followed.
    pub following: AtomicBool,
    events: broadcast::Sender<Event>,
}

impl Worker {
    pub fn new(settings: Config, others: Others) -> Res<Arc<Self>> {
        let (events, _) = broadcast::channel(1_024);
        let hear = events.clone();
        let store = Store::new(settings.folder(), move |event| {
            // Nobody listens yet, or any more: it is on disk all the same.
            let _ = hear.send(event);
        })?;
        Ok(Arc::new(Self {
            store: Arc::new(store),
            pictures: Pictures::new(others.browser),
            agents: others.agents,
            keeper: others.keeper,
            settings: RwLock::new(settings),
            fonts: Fonts::new(others.fetch),
            bringing: Mutex::default(),
            following: AtomicBool::new(false),
            events,
        }))
    }

    /// Everything that happens from now on.
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub fn settings(&self) -> Config {
        let settings = self.settings.read().unwrap_or_else(PoisonError::into_inner);
        settings.clone()
    }

    /// Takes new settings. The folder of the canvases is read once, when the
    /// worker starts.
    pub fn set(&self, settings: Config) {
        *self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner) = settings;
    }

    /// Works on a canvas.
    pub async fn on<T: Send + 'static>(
        &self,
        canvas_id: &str,
        work: impl FnOnce(&mut Canvas) -> Res<T> + Send + 'static,
    ) -> Res<T> {
        on(&self.store, canvas_id, work).await
    }

    /// Works on all of them.
    pub async fn off_thread<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> Res<T> + Send + 'static,
    ) -> Res<T> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || work(&store))
            .await
            .map_err(|error| refuse(codes::BROKEN, format!("this can't be done: {error}")))?
    }

    /// Waits for the fonts a canvas asks for, if they are to be fetched.
    pub async fn with_fonts(&self, canvas_id: &str) -> Res<()> {
        match self.settings().fetch_google_fonts {
            true => self.fonts.bring(&self.store, canvas_id).await,
            false => Ok(()),
        }
    }

    /// Brings them while the caller goes on. The canvas tells when it looks
    /// different.
    pub fn bring_fonts(self: &Arc<Self>, canvas_id: &str) {
        if !self.settings().fetch_google_fonts {
            return;
        }
        let bringing = |worker: &Self, id: &str, now: bool| {
            let mut all = worker
                .bringing
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if now {
                all.insert(id.to_string())
            } else {
                all.remove(id)
            }
        };
        if !bringing(self, canvas_id, true) {
            return;
        }
        let (worker, id) = (self.clone(), canvas_id.to_string());
        tokio::spawn(async move {
            if let Err(refusal) = worker.fonts.bring(&worker.store, &id).await {
                tracing::debug!(canvas = %id, "its fonts can't be brought: {refusal}");
            }
            bringing(&worker, &id, false);
        });
    }
}
