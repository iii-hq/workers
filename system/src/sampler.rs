//! The sampler: one loop that reads the machine, keeps the history and
//! publishes each sample to the observers of `system::on-sample`.
//!
//! - It samples every second (`observed_interval_ms`) while the function has
//!   an observer and every 10 seconds (`idle_interval_ms`) otherwise. The
//!   observers are counted with the SDK's hooks, set before the function is
//!   registered; nothing polls `is_observed`.
//! - A new observer, once accepted, wakes the loop: it samples at once and
//!   sends that sample to the new observer alone (a call with metadata
//!   `{ for_observer }`, which the match hook gives to that observer only).
//! - Ticks fall in the middle of their slot of wall-clock time (x.5 s at
//!   1 s, x5 s at 10 s), so a late tick never lands in the next slot of
//!   the history; rates divide by the time that actually passed.
//! - Publishing is a fire-and-forget call of the worker's own function,
//!   skipped while the engine connection is down so samples do not pile up
//!   in the SDK's buffer.
//! - Devices are found again every 60 seconds and on each snapshot.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iii_sdk::IIIClient;
use iii_sdk::runtime::IIIConnectionState;
use serde_json::Value;
use tokio::sync::Notify;

use crate::config::Config;
use crate::model::{
    Battery, Cpu, Disk, Fan, Gpu, HistoryRequest, HistoryResponse, Host, MemoryNow, Net,
    OptionItem, Options, Power, Pressure, SampleEvent, Snapshot, Ssd, Temp, Volume, human_bytes,
};
use crate::platform::Probe;
use crate::reading::{Devices, PressureNow, Reading, delta, rate, rate64, stalled, watts};
use crate::ring::{History, Window};
use crate::series::{Layout, Rates, decimals, rounded};
use crate::trouble::{Figures, VolumeLeft};
use crate::watch::Watch;

pub const ON_SAMPLE_FN: &str = "system::on-sample";

/// How often the device lists are found again.
const DISCOVERY_EVERY: Duration = Duration::from_secs(60);
/// The wall clock this far ahead of the monotonic one: the machine slept.
const SLEEP_MS: i64 = 30_000;
/// As many samples are kept for the judge, when nobody takes them.
const MAX_UNJUDGED: usize = 64;
/// A snapshot older than this takes a sample of its own.
const SNAPSHOT_FRESH: Duration = Duration::from_secs(2);

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The readers, the latest two readings, the rates between them and the
/// history. Everything a sample changes; one lock.
pub struct State {
    config: Config,
    probe: Probe,
    devices: Devices,
    layout: Layout,
    /// The history ring of each layout entry.
    rings: Vec<usize>,
    prev: Reading,
    cur: Reading,
    prev_at: Option<Instant>,
    cur_at: Option<Instant>,
    /// When the latest sample was taken, ms since the epoch.
    at: i64,
    rates: Rates,
    values: Vec<f32>,
    history: History,
    discovered_at: Option<Instant>,
    /// What the judge has not seen yet: a snapshot samples too.
    unjudged: VecDeque<Figures>,
}

/// `old` (laid out by `old_ids`) laid out by `new_ids`: a device that stays
/// keeps its counters, a new one starts unknown.
fn remap<T: Clone + Default, K: PartialEq>(old: &[T], old_ids: &[K], new_ids: &[K]) -> Vec<T> {
    new_ids
        .iter()
        .map(|id| {
            old_ids
                .iter()
                .position(|o| o == id)
                .and_then(|i| old.get(i).cloned())
                .unwrap_or_default()
        })
        .collect()
}

fn gpu_ids(d: &Devices) -> Vec<String> {
    d.gpus.iter().map(|g| g.id.clone()).collect()
}

fn mounts(d: &Devices) -> Vec<String> {
    d.volumes.iter().map(|v| v.mount.clone()).collect()
}

fn sensor_ids(list: &[crate::reading::SensorInfo]) -> Vec<String> {
    list.iter().map(|s| s.id.clone()).collect()
}

/// Values of sensors as `f32` with `NaN` for unknown: a new one is unknown.
fn remap_values(old: &[f32], old_ids: &[String], new_ids: &[String]) -> Vec<f32> {
    new_ids
        .iter()
        .map(|id| {
            old_ids
                .iter()
                .position(|o| o == id)
                .and_then(|i| old.get(i).copied())
                .unwrap_or(f32::NAN)
        })
        .collect()
}

fn relayout(reading: &Reading, old: &Devices, new: &Devices) -> Reading {
    Reading {
        gpus: remap(&reading.gpus, &gpu_ids(old), &gpu_ids(new)),
        disks: remap(&reading.disks, &old.disks, &new.disks),
        nets: remap(&reading.nets, &old.nets, &new.nets),
        volumes: remap(&reading.volumes, &mounts(old), &mounts(new)),
        cores: {
            let ids = |d: &Devices| d.cores.iter().map(|c| c.to_string()).collect::<Vec<_>>();
            remap_values(&reading.cores, &ids(old), &ids(new))
        },
        temps: remap_values(
            &reading.temps,
            &sensor_ids(&old.temps),
            &sensor_ids(&new.temps),
        ),
        fans: remap_values(
            &reading.fans,
            &sensor_ids(&old.fans),
            &sensor_ids(&new.fans),
        ),
        ..reading.clone()
    }
}

impl State {
    pub fn new(config: Config, probe: Probe) -> Self {
        Self {
            config,
            probe,
            devices: Devices::default(),
            layout: Layout::default(),
            rings: Vec::new(),
            prev: Reading::default(),
            cur: Reading::default(),
            prev_at: None,
            cur_at: None,
            at: 0,
            rates: Rates::default(),
            values: Vec::new(),
            history: History::default(),
            discovered_at: None,
            unjudged: VecDeque::new(),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn devices(&self) -> &Devices {
        &self.devices
    }

    /// Finds the devices again and lays the series out for them.
    pub fn discover(&mut self, now: Instant) {
        let devices = self.probe.discover(&self.config);
        self.discovered_at = Some(now);
        if devices == self.devices && !self.layout.is_empty() {
            return;
        }
        self.prev = relayout(&self.prev, &self.devices, &devices);
        self.cur = relayout(&self.cur, &self.devices, &devices);
        self.rates = Rates::sized(&devices);
        self.layout = Layout::new(&devices);
        self.history.prune(now_ms());
        self.rings = self
            .layout
            .keys
            .iter()
            .map(|k| self.history.ensure(k))
            .collect();
        self.values = vec![f32::NAN; self.layout.len()];
        tracing::info!(
            gpus = devices.gpus.len(),
            disks = ?devices.disks,
            nets = ?devices.nets,
            volumes = ?devices.volumes.iter().map(|v| &v.mount).collect::<Vec<_>>(),
            cpu_temp = devices.cpu_temp,
            cores = devices.cores.len(),
            sensors = devices.temps.len(),
            fans = devices.fans.len(),
            cpu_power = devices.cpu_power,
            pressure = ?devices.pressure,
            battery = devices.battery,
            series = self.layout.len(),
            "devices found"
        );
        self.devices = devices;
    }

    /// One sample at `at` (ms since the epoch, `now` on the monotonic
    /// clock): read, rates, history. `observed`: it also fills the 1 s tier.
    pub fn sample(&mut self, observed: bool, at: i64, now: Instant) {
        if self
            .discovered_at
            .is_none_or(|t| now.duration_since(t) >= DISCOVERY_EVERY)
        {
            self.discover(now);
        }
        std::mem::swap(&mut self.prev, &mut self.cur);
        self.prev_at = self.cur_at;
        self.probe.read(&mut self.cur);
        self.cur_at = Some(now);
        // Only the wall clock goes on while the machine sleeps.
        let slept = self.prev_at.is_some_and(|prev| {
            let awake = now.duration_since(prev).as_millis() as i64;
            at - self.at - awake > SLEEP_MS
        });
        self.at = at;
        self.compute_rates();
        self.layout.values(&self.cur, &self.rates, &mut self.values);
        for (ring, value) in self.rings.iter().zip(&self.values) {
            self.history.push(*ring, at, *value, observed);
        }
        self.history.mark(at);
        if self.unjudged.len() == MAX_UNJUDGED {
            self.unjudged.pop_front();
        }
        let figures = self.figures(slept);
        self.unjudged.push_back(figures);
    }

    fn compute_rates(&mut self) {
        let secs = match (self.prev_at, self.cur_at) {
            (Some(p), Some(c)) => c.duration_since(p).as_secs_f64(),
            _ => 0.0,
        };
        for (i, slot) in self.rates.disks.iter_mut().enumerate() {
            let (p, c) = (self.prev.disks[i], self.cur.disks[i]);
            *slot = (rate64(p.read, c.read, secs), rate64(p.write, c.write, secs));
            self.rates.disk_busy[i] = match delta(p.busy_ms, c.busy_ms) {
                Some(ms) if secs > 0.0 => (ms as f64 / (secs * 1000.0) * 100.0).min(100.0),
                _ => f64::NAN,
            };
        }
        for (i, slot) in self.rates.nets.iter_mut().enumerate() {
            let (p, c) = (self.prev.nets[i], self.cur.nets[i]);
            *slot = (rate(p.rx, c.rx, secs), rate(p.tx, c.tx, secs));
        }
        self.rates.cpu_power = watts(self.prev.cpu_energy, self.cur.cpu_energy, secs);
        for (k, slot) in self.rates.pressure.iter_mut().enumerate() {
            *slot = stalled(self.prev.pressure[k], self.cur.pressure[k], secs);
        }
    }

    /// Every sample since the last call, as the judge of [`crate::trouble`]
    /// reads it.
    pub fn take_figures(&mut self) -> VecDeque<Figures> {
        std::mem::take(&mut self.unjudged)
    }

    fn figures(&self, slept: bool) -> Figures {
        let known = |v: f64| v.is_finite().then_some(v);
        let r = &self.cur;
        // macOS gives memory a level where Linux gives a share of the time.
        let (memory_stalled, memory_level) = match r.pressure[1] {
            PressureNow::Percent(level) => (None, known(f64::from(level))),
            _ => (known(self.rates.pressure[1]), None),
        };
        Figures {
            at: self.at,
            elapsed_ms: match (self.prev_at, self.cur_at) {
                (Some(p), Some(c)) => c.duration_since(p).as_millis() as i64,
                _ => 0,
            },
            slept,
            cpu: known(f64::from(r.cpu)),
            cpu_stalled: known(self.rates.pressure[0]),
            load_per_cpu: match r.cores.len() {
                0 => None,
                n => known(f64::from(r.load[0]) / n as f64),
            },
            memory: r.memory.map(|m| (m.available, m.total)),
            memory_stalled,
            memory_level,
            volumes: self
                .devices
                .volumes
                .iter()
                .zip(&r.volumes)
                .filter(|(v, _)| v.work)
                .filter_map(|(v, space)| {
                    let space = (*space)?;
                    Some(VolumeLeft {
                        mount: v.mount.clone(),
                        available: space.avail,
                        total: space.used.saturating_add(space.avail),
                    })
                })
                .collect(),
        }
    }

    /// When the latest sample was taken, ms; 0 before the first.
    pub fn at(&self) -> i64 {
        self.at
    }

    /// The latest sample as `system::on-sample` carries it.
    pub fn event(&self) -> SampleEvent {
        let values = self
            .layout
            .keys
            .iter()
            .zip(&self.values)
            .filter_map(|(key, v)| Some((key.clone(), rounded(*v, decimals(key))?)))
            .collect();
        SampleEvent {
            at: self.at,
            values,
        }
    }

    pub fn history(&self, request: &HistoryRequest) -> HistoryResponse {
        let window: Window = request.window.into();
        let slice = self.history.slice(&request.series, window);
        HistoryResponse {
            window: request.window,
            step_s: (slice.step_ms / 1000) as u32,
            end_at: slice.end_at,
            series: slice
                .series
                .into_iter()
                .map(|(key, points)| {
                    let d = decimals(&key);
                    let points = points.into_iter().map(|v| rounded(v, d)).collect();
                    (key, points)
                })
                .collect::<BTreeMap<_, _>>(),
        }
    }

    /// Everything now: the devices found again, a fresh sample when the
    /// latest is older than 2 seconds, and what only the snapshot reads.
    pub fn snapshot(&mut self, observed: bool) -> Snapshot {
        let now = Instant::now();
        self.discover(now);
        if self
            .cur_at
            .is_none_or(|t| now.duration_since(t) > SNAPSHOT_FRESH)
        {
            self.sample(observed, now_ms(), now);
        }
        let details = self.probe.details();
        let ssd = self.probe.ssd();
        let r = &self.cur;
        let one = |v: f32| rounded(v, 1);
        let memory = r.memory.unwrap_or_default();
        let mut power: Vec<Power> = self
            .devices
            .gpus
            .iter()
            .zip(&r.gpus)
            .filter_map(|(g, now)| {
                Some(Power {
                    id: format!("gpu:{}", g.id),
                    label: g.name.clone(),
                    w: one(now.power?)?,
                })
            })
            .collect();
        if let Some(w) = rounded(self.rates.cpu_power as f32, 1) {
            power.push(Power {
                id: "cpu".into(),
                label: "CPU package".into(),
                w,
            });
        }
        let pressure = self.devices.has_pressure().then(|| {
            let at = |k: usize| {
                self.devices.pressure[k]
                    .then(|| rounded(self.rates.pressure[k] as f32, 1))
                    .flatten()
            };
            Pressure {
                cpu: at(0),
                mem: at(1),
                io: at(2),
            }
        });
        Snapshot {
            at: self.at,
            host: Host {
                name: details.host.name,
                os: details.host.os,
                kernel: details.host.kernel,
                arch: details.host.arch,
                uptime_s: details.host.uptime_s,
                virtualized: details.host.virtualized,
            },
            cpu: Cpu {
                model: details.cpu_model,
                threads: details.threads,
                usage: one(r.cpu),
                cores: r.cores.iter().map(|c| one(*c)).collect(),
                mhz: details.mhz,
                load: r.load.iter().filter_map(|v| rounded(*v, 2)).collect(),
            },
            memory: MemoryNow {
                total: memory.total,
                used: memory.total.saturating_sub(memory.available),
                available: memory.available,
                swap_total: memory.swap_total,
                swap_used: memory.swap_total.saturating_sub(memory.swap_free),
            },
            temps: details
                .temps
                .into_iter()
                .filter_map(|t| {
                    Some(Temp {
                        c: one(t.c)?,
                        max: t.max.and_then(one),
                        id: t.id,
                        label: t.label,
                    })
                })
                .collect(),
            fans: details
                .fans
                .into_iter()
                .map(|f| Fan {
                    id: f.id,
                    label: f.label,
                    rpm: f64::from(f.rpm.round()),
                })
                .collect(),
            power,
            pressure,
            battery: details.battery.map(|b| Battery {
                pct: f64::from(b.pct.round()),
                state: b.state.to_string(),
                time_s: b.time_s,
                health_pct: b.health_pct.and_then(one),
                cycles: b.cycles,
            }),
            ssd: ssd
                .into_iter()
                .map(|d| match d.health {
                    Ok(h) => Ssd::Health {
                        id: d.id,
                        model: d.model,
                        wear_pct: h.wear_pct,
                        written_bytes: h.written_bytes,
                        errors: h.errors,
                        power_on_h: h.power_on_h,
                        c: d.c.and_then(one),
                    },
                    Err(e) => Ssd::Unavailable {
                        id: d.id,
                        model: d.model,
                        error: e.as_str().to_string(),
                        c: d.c.and_then(one),
                    },
                })
                .collect(),
            gpus: self
                .devices
                .gpus
                .iter()
                .enumerate()
                .map(|(i, g)| {
                    let now = r.gpus.get(i).copied().unwrap_or_default();
                    Gpu {
                        id: g.id.clone(),
                        name: g.name.clone(),
                        busy: now.busy.and_then(one),
                        vram_used: now.vram_used,
                        vram_total: now
                            .vram_total
                            .or_else(|| details.gpu_vram_total.get(i).copied().flatten()),
                        c: details.gpu_temps.get(i).copied().flatten().and_then(one),
                    }
                })
                .collect(),
            disks: self
                .devices
                .disks
                .iter()
                .enumerate()
                .map(|(i, id)| {
                    let (read, write) = self.rates.disks[i];
                    Disk {
                        id: id.clone(),
                        read_bps: bps(read),
                        write_bps: bps(write),
                        busy: rounded(self.rates.disk_busy[i] as f32, 1),
                    }
                })
                .collect(),
            volumes: self
                .devices
                .volumes
                .iter()
                .zip(&r.volumes)
                .filter_map(|(v, space)| {
                    let space = (*space)?;
                    Some(Volume {
                        mount: v.mount.clone(),
                        fs: v.fs.clone(),
                        total: space.total,
                        used: space.used,
                        available: space.avail,
                    })
                })
                .collect(),
            net: self
                .devices
                .nets
                .iter()
                .enumerate()
                .map(|(i, id)| {
                    let (rx, tx) = self.rates.nets[i];
                    Net {
                        id: id.clone(),
                        rx_bps: bps(rx),
                        tx_bps: bps(tx),
                    }
                })
                .collect(),
            net_virtual: self.devices.net_virtual.clone(),
        }
    }

    /// The devices found once at least: discovers them on first use.
    fn found(&mut self) -> &Devices {
        if self.discovered_at.is_none() {
            self.discover(Instant::now());
        }
        &self.devices
    }

    /// The volumes as `param.from` options: `/` first.
    pub fn volume_options(&mut self) -> Options {
        self.found();
        Options {
            options: self
                .devices
                .volumes
                .iter()
                .zip(&self.cur.volumes)
                .map(|(v, space)| OptionItem {
                    value: v.mount.clone(),
                    label: v.mount.clone(),
                    detail: Some(match space {
                        Some(s) => format!(
                            "{} · {} of {}",
                            v.fs,
                            human_bytes(s.used),
                            human_bytes(s.used.saturating_add(s.avail))
                        ),
                        None => v.fs.clone(),
                    }),
                })
                .collect(),
        }
    }

    /// The GPUs (`gpu:<value>`), after `Automatic` (`""`: the `gpu`
    /// series, the GPU with the most memory) and in its order; the detail
    /// is the memory.
    pub fn gpu_options(&mut self) -> Options {
        let gpus = self.found().gpus.iter().map(|g| OptionItem {
            value: g.id.clone(),
            label: g.name.clone(),
            detail: Some(match g.vram_total {
                Some(bytes) => gpu_memory(bytes),
                None => "Shared memory".into(),
            }),
        });
        Options {
            options: aggregate(
                "Automatic",
                Some("the GPU with the most memory"),
                gpus.collect(),
            ),
        }
    }

    /// The physical interfaces (`net.rx:<value>`), after `All interfaces`
    /// (`""`: the `net.rx` series); the detail is Wi-Fi or Ethernet and the
    /// link speed when the system says.
    pub fn interface_options(&mut self) -> Options {
        let nets = self.found().nets.clone();
        let nets = nets.into_iter().map(|id| OptionItem {
            detail: self.probe.net_detail(&id),
            label: id.clone(),
            value: id,
        });
        Options {
            options: aggregate("All interfaces", None, nets.collect()),
        }
    }

    /// The physical disks (`disk.read:<value>`), after `All disks` (`""`:
    /// the `disk.read` series); the detail is the model and size.
    pub fn disk_options(&mut self) -> Options {
        let disks = self.found().disks.clone();
        let disks = disks.into_iter().map(|id| OptionItem {
            detail: self.probe.disk_detail(&id),
            label: id.clone(),
            value: id,
        });
        Options {
            options: aggregate("All disks", None, disks.collect()),
        }
    }

    /// The temperature sensors (`temp:<value>`), the CPU's first; the
    /// detail is the sensor's limit.
    pub fn sensor_options(&mut self) -> Options {
        Options {
            options: self
                .found()
                .temps
                .iter()
                .map(|t| OptionItem {
                    value: t.id.clone(),
                    label: t.label.clone(),
                    detail: t.max.map(|c| format!("limit {c:.0} °C")),
                })
                .collect(),
        }
    }
}

/// `devices` after the option that stands for them all (value `""`), when
/// there is one at least.
fn aggregate(label: &str, detail: Option<&str>, devices: Vec<OptionItem>) -> Vec<OptionItem> {
    if devices.is_empty() {
        return devices;
    }
    let mut options = Vec::with_capacity(devices.len() + 1);
    options.push(OptionItem {
        value: String::new(),
        label: label.into(),
        detail: detail.map(Into::into),
    });
    options.extend(devices);
    options
}

/// A GPU's memory as its maker says it: binary gigabytes (`16 GB`).
fn gpu_memory(bytes: u64) -> String {
    const GIB: f64 = (1u64 << 30) as f64;
    let gib = bytes as f64 / GIB;
    if gib >= 1.0 {
        format!("{} GB", gib.round())
    } else {
        format!("{} MB", (bytes as f64 / (1u64 << 20) as f64).round())
    }
}

fn bps(v: f64) -> Option<u64> {
    v.is_finite().then(|| v.round().max(0.0) as u64)
}

/// The sampler as the worker shares it: its state, its observers and the
/// loop's wake-up.
pub struct Shared {
    state: Mutex<State>,
    observers: Mutex<HashSet<String>>,
    /// Accepted observers still waiting for their first sample.
    pending: Mutex<Vec<String>>,
    wake: Notify,
    samples: AtomicU64,
    published: AtomicU64,
    observed_ms: u64,
    idle_ms: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    pub fn new(state: State) -> Arc<Self> {
        let (observed_ms, idle_ms) = (
            state.config().observed_interval_ms,
            state.config().idle_interval_ms,
        );
        Arc::new(Self {
            state: Mutex::new(state),
            observers: Mutex::new(HashSet::new()),
            pending: Mutex::new(Vec::new()),
            wake: Notify::new(),
            samples: AtomicU64::new(0),
            published: AtomicU64::new(0),
            observed_ms,
            idle_ms,
        })
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn observers(&self) -> usize {
        lock(&self.observers).len()
    }

    pub fn observed(&self) -> bool {
        self.observers() > 0
    }

    /// Samples taken since the start.
    pub fn samples(&self) -> u64 {
        self.samples.load(Ordering::SeqCst)
    }

    /// Samples published to observers since the start.
    pub fn published(&self) -> u64 {
        self.published.load(Ordering::SeqCst)
    }

    /// An observer was added: counted now, served its first sample once
    /// the SDK accepted it.
    pub fn observer_added(&self, id: &str) {
        lock(&self.observers).insert(id.to_string());
    }

    pub fn observer_accepted(&self, id: &str) {
        if lock(&self.observers).contains(id) {
            lock(&self.pending).push(id.to_string());
            self.wake.notify_one();
        }
    }

    pub fn observer_removed(&self, id: &str) {
        lock(&self.observers).remove(id);
        lock(&self.pending).retain(|p| p != id);
        self.wake.notify_one();
    }

    pub fn snapshot(&self) -> Snapshot {
        let observed = self.observed();
        self.state().snapshot(observed)
    }

    /// The next tick: the middle of the next slot of the cadence at least
    /// half an interval after the latest sample.
    fn next_tick(&self, last_at: i64, observed: bool) -> Duration {
        let interval = if observed {
            self.observed_ms
        } else {
            self.idle_ms
        } as i64;
        let phase = interval / 2;
        let earliest = last_at + interval / 2;
        let k = (earliest - phase + interval - 1).div_euclid(interval);
        let at = k * interval + phase;
        Duration::from_millis((at - now_ms()).max(0) as u64)
    }

    /// The loop. Runs until the task is aborted.
    pub async fn run(self: Arc<Self>, iii: IIIClient, watch: Arc<Watch>) {
        let mut next = Instant::now();
        loop {
            let wake = self.wake.notified();
            tokio::select! {
                _ = tokio::time::sleep_until(next.into()) => {}
                _ = wake => {}
            }
            let observed = self.observed();
            let due = Instant::now() >= next;
            let pending = std::mem::take(&mut *lock(&self.pending));
            if !due && pending.is_empty() {
                // The observers changed: only the cadence does.
                let last = self.state().at();
                next = Instant::now() + self.next_tick(last, observed);
                continue;
            }
            let (event, at) = {
                let mut state = self.state();
                state.sample(observed, now_ms(), Instant::now());
                for figures in state.take_figures() {
                    watch.judge(&figures);
                }
                let event = (observed || !pending.is_empty()).then(|| state.event());
                (event, state.at())
            };
            self.samples.fetch_add(1, Ordering::SeqCst);
            if let Some(event) = event
                && iii.get_connection_state() == IIIConnectionState::Connected
            {
                match serde_json::to_value(&event) {
                    // A regular tick reaches every observer, new ones too.
                    Ok(payload) if due => self.publish(&iii, payload, None).await,
                    Ok(payload) => {
                        for id in &pending {
                            self.publish(&iii, payload.clone(), Some(id)).await;
                        }
                    }
                    Err(error) => tracing::warn!(%error, "sample did not serialize"),
                }
            }
            next = Instant::now() + self.next_tick(at, self.observed());
        }
    }

    async fn publish(&self, iii: &IIIClient, payload: Value, for_observer: Option<&str>) {
        if crate::streams::publish(iii, ON_SAMPLE_FN, payload, for_observer).await {
            self.published.fetch_add(1, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_that_stay_keep_their_counters() {
        let old = vec!["a".to_string(), "b".to_string()];
        let new = vec!["b".to_string(), "c".to_string()];
        assert_eq!(remap(&[1, 2], &old, &new), vec![2, 0]);
        let values = remap_values(&[1.0, 2.0], &old, &new);
        assert_eq!(values[0], 2.0);
        assert!(values[1].is_nan());
    }

    #[test]
    fn gpu_memory_reads_as_its_maker_says_it() {
        assert_eq!(gpu_memory(17_095_983_104), "16 GB");
        assert_eq!(gpu_memory(2_147_483_648), "2 GB");
        assert_eq!(gpu_memory(536_870_912), "512 MB");
    }

    #[test]
    fn ticks_fall_in_the_middle_of_their_slot() {
        let state = State::new(Config::default(), Probe::default());
        let shared = Shared::new(state);
        let now = now_ms();
        // Observed: the next x.5 s at least half a second after the last.
        let wait = shared.next_tick(now, true).as_millis() as i64;
        let at = now + wait;
        assert!((499..=1_500).contains(&(at - now)), "{wait}");
        assert!(
            ((at % 1_000) - 500).abs() <= 2 || wait == 0,
            "{}",
            at % 1_000
        );
        // Idle: the next x5 s.
        let wait = shared.next_tick(now, false).as_millis() as i64;
        assert!((4_990..=15_000).contains(&wait), "{wait}");
    }
}
