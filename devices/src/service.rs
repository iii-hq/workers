//! The pools of the configuration with their tokens, and what is done on the
//! devices they lent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::stream::{self, Stream};
use iii_device_control::{Step, keys};
use serde_json::json;
use tokio::sync::Mutex as AsyncMutex;

use crate::commands::Do;
use crate::config::{PoolConfig, SharedConfig};
use crate::frames::{Frame, Splitter};
use crate::input::Line;
use crate::leases::{Leases, Limits, Owner, Who};
use crate::models::{Model, Platform};
use crate::places::Places;
use crate::pool::{Failure, Pool};
use crate::secrets::{Missing, Read, reference};

/// A token is read again after this long, in case nobody told that it changed.
const TOKEN_FOR: Duration = Duration::from_secs(5 * 60);
/// While somebody watches, the device counts as used this often.
const WATCHED_EVERY: Duration = Duration::from_secs(30);
/// The pool says that it is there every few seconds. Without a word for this
/// long, the line is dead.
const SILENT_FOR: Duration = Duration::from_secs(30);

/// A pool that was reached with its token.
struct Known {
    config: PoolConfig,
    pool: Arc<Pool>,
    /// `None`: read the token again before the next use.
    read: Option<Instant>,
}

/// One device in use by a call.
pub struct Using {
    pub id: String,
    pub platform: Platform,
    pub name: String,
    lease: String,
    pool: Arc<Pool>,
}

type Slot = Arc<AsyncMutex<Option<Arc<Line>>>>;

pub struct Devices {
    pub config: SharedConfig,
    pub leases: Arc<Leases>,
    token: Read,
    places: Places,
    known: Mutex<HashMap<String, Known>>,
    /// One input line for each device, opened when it is first needed.
    lines: Mutex<HashMap<String, Slot>>,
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
        Arc::new(Self {
            config,
            leases,
            token,
            places,
            known: Mutex::default(),
            lines: Mutex::default(),
        })
    }

    // ── pools ───────────────────────────────────────────────────────────

    /// The pool, once its token is known to be an agent's.
    pub async fn pool(&self, id: &str) -> Result<(Arc<Pool>, Limits), Missing> {
        let no = |why: String| Missing {
            why,
            for_sure: false,
        };
        let config = {
            let config = self.config.load();
            let pools = config.pools();
            let found = pools.into_iter().find(|(p, _)| p.id == id);
            let (pool, fine) = found.ok_or_else(|| no("unknown pool: see devices::list".into()))?;
            fine.map_err(no)?;
            pool.clone()
        };
        let limits = config.limits();
        // In one spelling: it is what the token's address is noted under.
        let reference = reference(&config.token).unwrap_or_default();
        let before = {
            let known = locked(&self.known);
            // Name, address or token's name changed: another pool.
            let same = known.get(id).filter(|k| k.config.same_place(&config));
            if let Some(same) = same
                && same.read.is_some_and(|at| at.elapsed() < TOKEN_FOR)
            {
                return Ok((same.pool.clone(), limits));
            }
            same.map(|k| k.pool.clone())
        };
        let secret = match ((self.token)(reference.clone()).await, &before) {
            (Ok(secret), _) => secret,
            // The secrets worker restarts: no reason to lose sight of a device.
            (Err(missing), Some(pool)) if !missing.for_sure => return Ok((pool.clone(), limits)),
            (Err(missing), _) => {
                self.forget(id);
                return Err(missing);
            }
        };
        self.places
            .allow(&reference, &config.url, secret.stored)
            .map_err(no)?;
        let token = secret.token;
        let pool = match before.filter(|pool| pool.has(&token)) {
            Some(pool) => pool,
            None => {
                let pool = Pool::new(&config.name, &config.url, token).map_err(no)?;
                pool.check_token().await.map_err(|e| no(e.to_string()))?;
                Arc::new(pool)
            }
        };
        let known = Known {
            config,
            pool: pool.clone(),
            read: Some(Instant::now()),
        };
        locked(&self.known).insert(id.to_string(), known);
        Ok((pool, limits))
    }

    fn forget(&self, id: &str) {
        locked(&self.known).remove(id);
    }

    /// The settings or a secret changed: reach every pool, and note which address
    /// its token belongs to.
    pub async fn settle_in(&self) {
        self.read_tokens_again();
        let ids: Vec<String> = {
            let config = self.config.load();
            config.pools.iter().map(|p| p.id.clone()).collect()
        };
        let reached = ids.iter().map(|id| async move {
            if let Err(missing) = self.pool(id).await {
                let why = missing.why;
                tracing::warn!(pool = id, %why, "a pool can't be used now");
            }
        });
        futures_util::future::join_all(reached).await;
    }

    /// Read the tokens again before their next use.
    pub fn read_tokens_again(&self) {
        for known in locked(&self.known).values_mut() {
            known.read = None;
        }
    }

    /// What can be opened, pool by pool, and why a pool has nothing to say.
    pub async fn models(&self, only: Option<&str>) -> Vec<(String, Result<Vec<Model>, String>)> {
        let ids: Vec<String> = self
            .config
            .load()
            .pools
            .iter()
            .filter(|p| only.is_none_or(|id| p.id == id))
            .map(|p| p.id.clone())
            .collect();
        let asked = ids.into_iter().map(|id| async move {
            let models = match self.pool(&id).await {
                Ok((pool, _)) => pool.models().await.map_err(|e| e.to_string()),
                Err(missing) => Err(missing.why),
            };
            (id, models)
        });
        futures_util::future::join_all(asked).await
    }

    /// Ask for a device: its id. Without a pool's name, the first pool
    /// that has such a model.
    pub async fn open(
        &self,
        pool: Option<&str>,
        model: &str,
        owner: Option<Owner>,
    ) -> Result<String, String> {
        let mut said = Vec::new();
        for (id, models) in self.models(pool).await {
            let models = match models {
                Ok(models) => models,
                Err(why) => {
                    said.push(why);
                    continue;
                }
            };
            let wanted = model.trim();
            let Some(model) = models
                .into_iter()
                .find(|m| m.name.eq_ignore_ascii_case(wanted))
            else {
                continue;
            };
            let (pool, limits) = self.pool(&id).await.map_err(|m| m.why)?;
            return self.leases.open(&id, pool, limits, model, owner);
        }
        Err(if said.is_empty() {
            "no pool has such a model: see devices::models".to_string()
        } else {
            said.join("; ")
        })
    }

    // ── one device ──────────────────────────────────────────────────────

    /// Begin something on a device.
    pub async fn begin(&self, id: &str, who: &Who) -> Result<Using, String> {
        let held = self.leases.device(id, who)?;
        if self.leases.used(id) {
            self.told(id, held.client.renew(&held.lease.id).await)?;
        }
        Ok(Using {
            id: id.to_string(),
            platform: Platform::parse(&held.lease.platform)
                .ok_or("this worker has no controls for such a device")?,
            name: held.lease.device,
            lease: held.lease.id,
            pool: held.client,
        })
    }

    /// What the pool answered, in words; a lease that is over is taken note of.
    fn told<T>(&self, id: &str, answer: Result<T, Failure>) -> Result<T, String> {
        answer.map_err(|failure| {
            // One the pool doesn't know just now is looked at again: see `leases`.
            if failure == Failure::LeaseEnded {
                self.leases.ended(id, "the pool ended the lease");
            }
            failure.to_string()
        })
    }

    /// Run one of the fixed commands.
    pub async fn run(&self, using: &Using, what: Do<'_>) -> Result<Vec<u8>, String> {
        let answer = using.pool.exec(&using.lease, using.platform, what).await;
        self.told(&using.id, answer)
    }

    /// The device's input line. Whoever comes second waits for the first to
    /// have opened it.
    pub async fn line(&self, using: &Using) -> Result<Arc<Line>, String> {
        let slot = locked(&self.lines)
            .entry(using.id.clone())
            .or_default()
            .clone();
        let mut slot = slot.lock().await;
        if let Some(line) = slot.as_ref().filter(|line| line.is_open()) {
            return Ok(line.clone());
        }
        *slot = None;
        let line = self.told(&using.id, Line::open(&using.pool, &using.lease).await)?;
        *slot = Some(line.clone());
        Ok(line)
    }

    /// Press a button for a moment.
    pub async fn press(&self, using: &Using, button: &str) -> Result<(), String> {
        // The pool passes over what a device doesn't have, and says nothing.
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

    /// Play steps on it. A line the pool closed with the lease is taken note of.
    pub async fn play(&self, using: &Using, steps: Vec<Step>) -> Result<(), String> {
        let line = self.line(using).await?;
        let played = line.play(steps).await;
        if line.lease_ended() {
            return self.told(&using.id, Err(Failure::LeaseEnded));
        }
        played
    }

    pub async fn type_text(&self, using: &Using, text: &str) -> Result<(), String> {
        let commands = match keys::type_commands(text) {
            Some(commands) => commands,
            // Letters no US key has: over the clipboard.
            None => {
                self.run(using, Do::Copy(text)).await?;
                keys::chord_commands(&["cmd".into(), "v".into()])?
            }
        };
        self.play(using, commands.into_iter().map(|c| (c, 0)).collect())
            .await
    }

    /// The pool's own frames, for as long as somebody reads them. Each piece is
    /// looked at first: nothing but a picture goes on.
    pub async fn watch(
        self: &Arc<Self>,
        using: &Using,
    ) -> Result<impl Stream<Item = Result<Vec<u8>, String>> + Send + 'static, String> {
        let answer = self.told(&using.id, using.pool.stream(&using.lease).await)?;
        let watching = (answer, Splitter::default(), Instant::now());
        let (this, id) = (self.clone(), using.id.clone());
        Ok(stream::unfold(Some(watching), move |watching| {
            let (this, id) = (this.clone(), id.clone());
            async move {
                let (mut answer, mut splitter, mut since) = watching?;
                let piece = match tokio::time::timeout(SILENT_FOR, answer.chunk()).await {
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
                    return Some((Ok(piece.to_vec()), None));
                }
                if since.elapsed() >= WATCHED_EVERY {
                    this.leases.used(&id);
                    since = Instant::now();
                }
                Some((Ok(piece.to_vec()), Some((answer, splitter, since))))
            }
        }))
    }

    // ── time passes ─────────────────────────────────────────────────────

    /// Keep what is used, give back what is not, and find again what this
    /// server had before a restart. Called every half minute.
    pub async fn look_after(&self) {
        let mut limits: HashMap<String, Limits> = {
            let config = self.config.load();
            let each = config.pools.iter().map(|p| (p.id.clone(), p.limits()));
            each.collect()
        };
        let ids: Vec<String> = limits.keys().cloned().collect();
        for id in ids {
            let again = self.leases.may_find(&id);
            let ours = again || self.leases.held().iter().any(|(_, h)| h.pool == id);
            // One that couldn't be reached yet is tried until it can.
            if !ours && locked(&self.known).contains_key(&id) {
                continue;
            }
            match self.pool(&id).await {
                Ok((pool, _)) if again => {
                    if let Err(error) = self.leases.find_again(&id, &pool).await {
                        tracing::warn!(pool = id, %error, "could not look for devices of before");
                    }
                }
                Ok(_) => {}
                // Its token was taken away: what it lent goes back.
                Err(missing) if missing.for_sure => {
                    limits.remove(&id);
                }
                Err(missing) if ours => {
                    let why = missing.why;
                    tracing::warn!(pool = id, %why, "a pool with devices of ours can't be used now");
                }
                Err(_) => {}
            }
        }
        self.leases.look_after(&limits).await;
        locked(&self.known).retain(|id, _| limits.contains_key(id));
        let held = self.leases.held();
        locked(&self.lines).retain(|id, _| held.iter().any(|(h, _)| h == id));
    }
}
