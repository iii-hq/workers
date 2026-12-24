//! What Compose says of the workers of this engine that are not here: one that
//! is on its way, one that stopped, or one that was never added.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

/// Compose says how its workers are between two changes, and never in the
/// middle of one: while it starts, adds or updates a worker, it is silent.
const TIMEOUT_MS: u64 = 10_000;
/// Nobody waits for Compose longer than this.
const SOON: Duration = Duration::from_millis(400);
/// A worker on its way is looked at again this often, for some minutes.
const AGAIN: Duration = Duration::from_secs(2);
const LOOKS: usize = 150;

/// Where a worker is that is not on the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Compose runs it, or tries to: it starts, restarts, or has not connected
    /// again since the engine did.
    Coming,
    /// It failed, or somebody stopped it. Compose leaves it so until somebody
    /// adds it again or starts it.
    Stopped,
    NeverAdded,
}

type Rows = HashMap<String, Standing>;

/// What is known of the workers that are not here.
#[derive(Debug, Clone, Default)]
pub struct Added {
    project: Rows,
    /// Compose said it now: whoever is not in its project was never added.
    now: bool,
}

impl Added {
    pub fn of(project: &[(&str, Standing)], now: bool) -> Self {
        let rows = project.iter().map(|(name, at)| (name.to_string(), *at));
        Self {
            project: rows.collect(),
            now,
        }
    }

    /// `None`: nobody can tell.
    pub fn standing(&self, worker: &str) -> Option<Standing> {
        let known = self.project.get(worker).copied();
        known.or(self.now.then_some(Standing::NeverAdded))
    }

    /// It is in the project, whatever became of it.
    pub fn has(&self, worker: &str) -> bool {
        self.project.contains_key(worker)
    }
}

/// The daemon that started this worker.
#[derive(Debug, Clone)]
pub struct Daemon {
    /// Its functions are here, not in the namespace of the project.
    pub namespace: String,
    pub file: Option<String>,
}

impl Daemon {
    fn from_env() -> Option<Self> {
        let given = |name: &str| std::env::var(name).ok().filter(|it| !it.trim().is_empty());
        Some(Self {
            namespace: given("III_COMPOSE_NAMESPACE")?,
            file: given("III_COMPOSE_FILE"),
        })
    }

    async fn ask(&self, iii: &IIIClient, function_id: &str) -> Option<Value> {
        let mut payload = json!({ "namespace": self.namespace });
        if let Some(file) = &self.file {
            payload["file"] = json!(file);
        }
        let request = CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        };
        let request = request.namespace(self.namespace.clone());
        iii.call(request).await.ok()
    }
}

/// How each worker of the project is, running or not.
fn rows(status: &Value) -> Option<Rows> {
    let rows = status["containers"].as_array()?.iter();
    let row = |row: &Value| {
        let standing = match row["state"].as_str() {
            Some("ready" | "starting" | "restarting") => Standing::Coming,
            _ => Standing::Stopped,
        };
        Some((row["container"].as_str()?.to_string(), standing))
    };
    Some(rows.filter_map(row).collect())
}

#[derive(Default)]
struct Known {
    /// What Compose said last, and who was seen running since.
    project: Rows,
    /// Compose has said how its workers are, since this worker started.
    told: bool,
    /// The question on its way, for whoever asks meanwhile.
    asking: Option<Shared<BoxFuture<'static, Option<Rows>>>>,
    /// The workers that are not here, as the list was last drawn. `None`: as
    /// one to add.
    shown: HashMap<String, Option<Standing>>,
    followed: bool,
}

#[derive(Default)]
struct Inner {
    daemon: Option<Daemon>,
    known: Mutex<Known>,
}

impl Inner {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The project that started this worker, and what is known of it. By default
/// the one of this process.
#[derive(Clone)]
pub struct Project(Arc<Inner>);

impl Default for Project {
    fn default() -> Self {
        static OURS: OnceLock<Project> = OnceLock::new();
        OURS.get_or_init(|| Self::of(Daemon::from_env())).clone()
    }
}

impl Project {
    pub fn of(daemon: Option<Daemon>) -> Self {
        Self(Arc::new(Inner {
            daemon,
            ..Inner::default()
        }))
    }

    /// Compose started this worker, so it is known who was added.
    pub fn is_known(&self) -> bool {
        self.0.daemon.is_some()
    }

    /// These run now. When the engine starts again they are away for a moment,
    /// and so is Compose, which would know them.
    pub fn saw<'a>(&self, workers: impl Iterator<Item = &'a String>) {
        if self.is_known() {
            let running = workers.map(|name| (name.clone(), Standing::Coming));
            self.0.known().project.extend(running);
        }
    }

    /// Asks Compose, or joins who is asking.
    fn ask(&self, daemon: &Daemon, iii: &IIIClient) -> Shared<BoxFuture<'static, Option<Rows>>> {
        let mut known = self.0.known();
        if let Some(asking) = &known.asking {
            return asking.clone();
        }
        let (project, daemon, iii) = (self.clone(), daemon.clone(), iii.clone());
        // Goes on when nobody waits for it any more.
        let task = tokio::spawn(async move {
            let status = daemon.ask(&iii, "compose::status").await;
            let news = status.as_ref().and_then(rows);
            let mut known = project.0.known();
            known.asking = None;
            if let Some(news) = &news {
                known.project.clone_from(news);
                known.told = true;
            }
            news
        });
        let asking = task.map(|news| news.ok().flatten()).boxed().shared();
        known.asking = Some(asking.clone());
        asking
    }

    /// What Compose says at once, else what it said last. Before its first word
    /// its whole project is on the way: it is starting it.
    pub async fn look(&self, iii: &IIIClient) -> Added {
        let Some(daemon) = &self.0.daemon else {
            return Added::default();
        };
        let asking = self.ask(daemon, iii);
        if let Ok(Some(project)) = tokio::time::timeout(SOON, asking).await {
            return Added { project, now: true };
        }
        if !self.0.known().told {
            // Reads the file, and waits for no change.
            let file = daemon.ask(iii, "compose::validate");
            let file = tokio::time::timeout(SOON, file).await.ok().flatten();
            let file = file.unwrap_or_default();
            let names = file["start_order"].as_array().into_iter().flatten();
            let mut known = self.0.known();
            for name in names.filter_map(Value::as_str) {
                let row = known.project.entry(name.to_string());
                row.or_insert(Standing::Coming);
            }
        }
        Added {
            project: self.0.known().project.clone(),
            now: false,
        }
    }

    /// The list was drawn with `added` of those `missing`. While Compose has not
    /// said it, or one is on its way, it is asked again, and `changed` tells
    /// that it says something else than was drawn.
    pub fn follow(
        &self,
        iii: &IIIClient,
        missing: &HashSet<String>,
        added: &Added,
        changed: impl Fn() + Send + 'static,
    ) {
        let Some(daemon) = self.0.daemon.clone() else {
            return;
        };
        let standing = |name: &String| (name.clone(), added.project.get(name).copied());
        let drawn: HashMap<_, _> = missing.iter().map(standing).collect();
        let mut known = self.0.known();
        // Another screen drew it before, and still shows that.
        let differs = |(name, now): (&String, &Option<Standing>)| {
            let was = known.shown.get(name);
            was.is_some_and(|was| was != now)
        };
        if drawn.iter().any(differs) {
            changed();
        }
        known.shown = drawn;
        let is_open = |known: &Known| {
            let mut shown = known.shown.values();
            shown.any(|standing| *standing == Some(Standing::Coming))
        };
        let open = is_open(&known) || (!missing.is_empty() && !added.now);
        if !open || std::mem::replace(&mut known.followed, true) {
            return;
        }
        drop(known);
        let (project, iii, mut waits) = (self.clone(), iii.clone(), added.now);
        tokio::spawn(async move {
            for _ in 0..LOOKS {
                if std::mem::replace(&mut waits, true) {
                    tokio::time::sleep(AGAIN).await;
                }
                let Some(news) = project.ask(&daemon, &iii).await else {
                    continue;
                };
                let mut known = project.0.known();
                let mut other = false;
                for (name, shown) in &mut known.shown {
                    let now = news.get(name).copied();
                    other |= std::mem::replace(shown, now) != now;
                }
                // Under one lock with the look, so that a list drawn now is
                // followed by this or by its own.
                known.followed = is_open(&known);
                let goes_on = known.followed;
                drop(known);
                if other {
                    changed();
                }
                if !goes_on {
                    return;
                }
            }
            project.0.known().followed = false;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_is_on_its_way_only_while_compose_brings_it() {
        let states = [
            ("ready", Standing::Coming),
            ("starting", Standing::Coming),
            ("restarting", Standing::Coming),
            ("failed", Standing::Stopped),
            ("stopped", Standing::Stopped),
            ("of a later Compose", Standing::Stopped),
        ];
        for (state, standing) in states {
            let row = json!({ "container": "provider-elevenlabs", "state": state, "owned": false });
            let project = rows(&json!({ "containers": [row] })).unwrap();
            let added = Added { project, now: true };
            let of = |name: &str| added.standing(name);
            assert_eq!(of("provider-elevenlabs"), Some(standing), "{state}");
            assert_eq!(of("provider-sarvam"), Some(Standing::NeverAdded));
        }
        assert_eq!(rows(&json!({ "containers": [] })), Some(Rows::new()));
        assert_eq!(rows(&Value::Null), None);
        assert_eq!(Added::default().standing("provider-elevenlabs"), None);
    }
}
