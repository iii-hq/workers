//! The tick (§6.1): one `system::processes::usage` for every active activity
//! with a process, at a pace that depends on whether anybody watches. What it
//! measures goes on the activity rows (so every list shows it), into the
//! series, into memory (admission reads it), and into the pressure episodes.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use iii_activity::{ProcessIdentity, now_ms};
use iii_sdk::CallRequest;
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use super::outside::{self, TopProc};
use super::{Listener, Machine, SystemWorker, metrics, ports};
use crate::config::{self, ResourceSettings};
use crate::ctx::Ctx;
use crate::ingest::Emit;
use crate::types::{PressureEvent, SampledEvent};

pub const SAMPLED: &str = "control-plane::on-resources-sampled";
pub const PRESSURE: &str = "control-plane::on-resource-pressure";
const USAGE_FN: &str = "system::processes::usage";
const CAPABILITIES_FN: &str = "system::capabilities";
/// While the `system` worker is missing the tick never runs faster than this.
const MISSING_BACKOFF_S: u32 = 30;

/// What decides how often to sample.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Need {
    /// Somebody observes `on-resources-sampled` (the Console is open).
    pub observed: bool,
    /// An active activity has a process.
    pub process_activity: bool,
    /// A memory budget is configured: admission needs the machine's memory.
    pub memory_budget: bool,
    /// The person asked to list the listeners nobody owns.
    pub listeners: bool,
    /// The heavy processes and the containers outside iii, which are always
    /// shown: there is no switch for them.
    pub outside: bool,
}

/// Seconds between ticks, or `None` for no sampling at all (nothing runs and
/// nobody watches: the idle CPU target).
pub fn interval(need: &Need, settings: &ResourceSettings) -> Option<u32> {
    if need.observed {
        Some(settings.sample_interval_observed_s.max(1))
    } else if need.process_activity || need.memory_budget || need.listeners || need.outside {
        Some(settings.sample_interval_s.max(1))
    } else {
        None
    }
}

fn need(ctx: &Ctx, observed: bool, settings: &ResourceSettings) -> Need {
    let process_activity = ctx
        .store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM activities WHERE process IS NOT NULL AND process != 'null'
                   AND observed_state NOT IN ('stopped','completed','failed'))",
                [],
                |r| r.get::<_, bool>(0),
            )
        })
        .unwrap_or(false);
    let budgets = config::current(&ctx.policy).budgets;
    Need {
        observed,
        process_activity,
        memory_budget: budgets.machine.reserve_memory_bytes.is_some()
            || budgets
                .projects
                .values()
                .any(|p| p.max_memory_bytes.is_some()),
        listeners: settings.show_unmanaged_listeners,
        outside: true,
    }
}

/// The sampler: wakes every observed interval, and ticks when the pace its
/// need asks for has passed.
pub async fn run(ctx: Arc<Ctx>) {
    let mut last: i64 = 0;
    loop {
        let settings = config::current(&ctx.policy).resources;
        let wait = Duration::from_secs(u64::from(settings.sample_interval_observed_s.max(1)));
        // Discovery woke us: the `system` worker may just have come. Sample at
        // once instead of at the next tick (and past the missing backoff).
        let notified = tokio::select! {
            () = tokio::time::sleep(wait) => false,
            () = ctx.resources.kick.notified() => true,
        };
        if notified && ctx.resources.system() == SystemWorker::Missing {
            tick(&ctx, ctx.iii.is_observed(SAMPLED)).await;
            last = now_ms();
            continue;
        }
        let observed = ctx.iii.is_observed(SAMPLED);
        let since = now_ms() - last;
        // The cheapest check first: unobserved, the idle pace is the longer one.
        let floor = if observed {
            settings.sample_interval_observed_s
        } else {
            settings.sample_interval_s
        };
        if since < i64::from(floor.max(1)) * 1000 {
            continue;
        }
        let Some(mut seconds) = interval(&need(&ctx, observed, &settings), &settings) else {
            continue;
        };
        if ctx.resources.system() == SystemWorker::Missing {
            seconds = seconds.max(MISSING_BACKOFF_S);
        }
        if since >= i64::from(seconds) * 1000 {
            tick(&ctx, observed).await;
            last = now_ms();
        }
    }
}

/// Each process belongs to one activity: the nearest one above it. The
/// `system` worker measures every target's whole tree, so a worker's tree
/// includes the jobs it started, which are targets themselves. What a nested
/// target uses is taken from the targets that contain it (a worker is not
/// blamed for its job, and the treemap does not count the job twice).
pub fn own_processes_once(samples: &mut [ProcSample], targets: &[Target]) {
    let root_of: HashMap<&str, u32> = targets
        .iter()
        .map(|t| (t.key.as_str(), t.process.pid))
        .collect();
    let whole: Vec<ProcSample> = samples.to_vec();
    for sample in samples.iter_mut().filter(|s| s.live()) {
        let Some(&own_root) = root_of.get(sample.key.as_str()) else {
            continue;
        };
        // The live targets inside this one's tree, other than itself.
        let inside: Vec<&ProcSample> = whole
            .iter()
            .filter(|other| {
                other.live()
                    && other.key != sample.key
                    && root_of
                        .get(other.key.as_str())
                        .is_some_and(|root| *root != own_root && sample.pids.contains(root))
            })
            .collect();
        // Only the outermost ones: a target inside another of them is counted there.
        for nested in inside.iter().filter(|n| {
            let root = root_of[n.key.as_str()];
            !inside
                .iter()
                .any(|o| o.key != n.key && o.pids.contains(&root))
        }) {
            sample.cpu_percent = match (sample.cpu_percent, nested.cpu_percent) {
                (Some(all), Some(part)) => Some((all - part).max(0.0)),
                (all, _) => all,
            };
            sample.rss_bytes = sample.rss_bytes.saturating_sub(nested.rss_bytes);
            sample.process_count = sample.process_count.saturating_sub(nested.process_count);
            sample.pids.retain(|pid| !nested.pids.contains(pid));
        }
    }
}

/// An active activity with a process, as the tick asks about it.
#[derive(Debug, Clone)]
pub struct Target {
    pub key: String,
    pub process: ProcessIdentity,
    pub project_id: Option<String>,
    pub wants_ports: bool,
    /// The row of a port nobody owns (provider `ports`): measured like any
    /// other, but never the owner of a port.
    pub port_row: bool,
    /// The port such a row stands for, from its external id
    /// (`<port>:<pid>:<start_time>`).
    pub port: Option<u16>,
}

/// The active activities with a process, but the heavy processes outside iii
/// (provider `processes`): they come from `top`, which leaves out every
/// target's tree, so as a target one would hide itself and leave (D-44).
pub fn load_targets(conn: &Connection) -> rusqlite::Result<Vec<Target>> {
    let mut statement = conn.prepare(
        "SELECT id, process, project_id, local_port_targets, provider, external_id FROM activities
         WHERE process IS NOT NULL AND process != 'null'
           AND observed_state NOT IN ('stopped','completed','failed')
           AND COALESCE(provider, '') != ?1",
    )?;
    let rows = statement
        .query_map([outside::PROVIDER], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(key, process, project_id, ports, provider, external_id)| {
            let process: ProcessIdentity = serde_json::from_str(&process).ok()?;
            let wants_ports = ports
                .and_then(|p| serde_json::from_str::<Vec<u16>>(&p).ok())
                .is_some_and(|p| !p.is_empty());
            let port_row = provider.as_deref() == Some(ports::PROVIDER);
            let port = external_id
                .filter(|_| port_row)
                .and_then(|id| id.split(':').next()?.parse().ok());
            Some(Target {
                key,
                process,
                project_id,
                wants_ports,
                port_row,
                port,
            })
        })
        .collect())
}

/// One activity's tree, as `system::processes::usage` measured it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcSample {
    pub key: String,
    pub alive: bool,
    pub same_process: bool,
    /// Null on the first reading.
    pub cpu_percent: Option<f64>,
    pub rss_bytes: u64,
    pub process_count: u32,
    pub pids: Vec<u32>,
}

impl ProcSample {
    fn live(&self) -> bool {
        self.alive && self.same_process
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub machine: Machine,
    pub samples: Vec<ProcSample>,
    /// `None` where the machine cannot list them (or they were not asked).
    pub listeners: Option<Vec<Listener>>,
    /// The heaviest processes outside the activities' trees; empty when the
    /// system did not answer `top`.
    pub top: Vec<TopProc>,
}

/// Reads an answer of `system::processes::usage`, tolerating fields it does
/// not know and numbers that are null.
pub fn parse(answer: &Value, now: i64) -> Parsed {
    let machine = &answer["machine"];
    let unsigned = |value: &Value| value.as_u64();
    let samples = answer["samples"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|s| {
                    Some(ProcSample {
                        key: s["key"].as_str()?.to_owned(),
                        alive: s["alive"].as_bool().unwrap_or(false),
                        same_process: s["same_process"].as_bool().unwrap_or(false),
                        cpu_percent: s["cpu_percent"].as_f64(),
                        rss_bytes: s["rss_bytes"].as_u64().unwrap_or(0),
                        process_count: s["process_count"].as_u64().unwrap_or(0) as u32,
                        pids: s["pids"]
                            .as_array()
                            .map(|p| {
                                p.iter()
                                    .filter_map(|v| v.as_u64())
                                    .map(|v| v as u32)
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let listeners = answer["listeners"].as_array().map(|list| {
        list.iter()
            .filter_map(|l| {
                Some(Listener {
                    protocol: l["protocol"].as_str().unwrap_or("tcp").to_owned(),
                    address: l["address"].as_str().unwrap_or_default().to_owned(),
                    port: u16::try_from(l["port"].as_u64()?).ok()?,
                    pid: u32::try_from(l["pid"].as_u64()?).ok()?,
                    start_time: l["start_time"].as_u64().unwrap_or(0),
                    name: l["name"].as_str().map(str::to_owned),
                    cwd: l["cwd"].as_str().map(str::to_owned),
                    activity_id: None,
                })
            })
            .collect()
    });
    let top = answer["top"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|p| {
                    Some(TopProc {
                        pid: u32::try_from(p["pid"].as_u64()?).ok()?,
                        start_time: p["start_time"].as_u64().unwrap_or(0),
                        ppid: p["ppid"]
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .unwrap_or(0),
                        name: p["name"].as_str()?.to_owned(),
                        cpu_percent: p["cpu_percent"].as_f64().unwrap_or(0.0),
                        rss_bytes: p["rss_bytes"].as_u64().unwrap_or(0),
                        cwd: p["cwd"].as_str().map(str::to_owned),
                        user: p["user"].as_str().map(str::to_owned),
                        command: p["command"].as_str().map(str::to_owned),
                        in_container: p["container"].is_string(),
                        app: p["app_pid"]
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .map(|pid| (pid, p["app_start_time"].as_u64().unwrap_or(0))),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Parsed {
        machine: Machine {
            cpu_percent: machine["cpu_percent"].as_f64(),
            memory_used: unsigned(&machine["memory_used"]),
            memory_total: unsigned(&machine["memory_total"]),
            pressure: machine["pressure"].as_str().unwrap_or("unknown").to_owned(),
            memory_stall_percent: machine["memory_stall_percent"].as_f64(),
            cpu_count: machine["cpu_count"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok()),
            sampled_at: answer["sampled_at"].as_i64().unwrap_or(now),
        },
        samples,
        listeners,
        top,
    }
}

/// What a sample implies for the whole machine.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub listeners: Option<Vec<Listener>>,
    pub project_rss: HashMap<String, u64>,
    pub project_cpu: HashMap<String, f64>,
}

/// Writes a sample: the rows, the series, the ports and what hangs from them.
pub fn apply(
    conn: &Connection,
    parsed: &Parsed,
    targets: &[Target],
    now: i64,
) -> rusqlite::Result<Outcome> {
    let by_key: HashMap<&str, &ProcSample> =
        parsed.samples.iter().map(|s| (s.key.as_str(), s)).collect();
    let live: Vec<&ProcSample> = parsed.samples.iter().filter(|s| s.live()).collect();
    let port_rows: HashMap<&str, Option<u16>> = targets
        .iter()
        .filter(|t| t.port_row)
        .map(|t| (t.key.as_str(), t.port))
        .collect();
    type Tree<'a> = (&'a str, &'a [u32]);
    let (rows_of_ports, candidates): (Vec<Tree>, Vec<Tree>) = live
        .iter()
        .map(|s| (s.key.as_str(), s.pids.as_slice()))
        .partition(|(key, _)| port_rows.contains_key(key));
    let mut listeners = parsed.listeners.clone();
    let mut listening: HashMap<&str, Vec<u16>> = HashMap::new();
    if let Some(list) = listeners.as_mut() {
        for listener in list.iter_mut() {
            // A port's own row lists the port but does not own it: as its
            // owner, the port would stop being nobody's and its row would end,
            // then come back at the next sample (D-44).
            let owner = ports::owner_of(&candidates, listener.pid);
            if let Some(owner) = owner {
                listener.activity_id = Some(owner.to_owned());
            }
            // A program on several ports has a row per port: each lists its own.
            let own_row = || {
                rows_of_ports
                    .iter()
                    .find(|(key, pids)| {
                        pids.contains(&listener.pid)
                            && port_rows.get(key).copied().flatten() == Some(listener.port)
                    })
                    .map(|(key, _)| *key)
            };
            if let Some(key) = owner.or_else(own_row) {
                let found = listening.entry(key).or_default();
                if !found.contains(&listener.port) {
                    found.push(listener.port);
                }
            }
        }
    }
    for target in targets {
        match by_key.get(target.key.as_str()).filter(|s| s.live()) {
            Some(sample) => {
                let mut open = listening
                    .get(target.key.as_str())
                    .cloned()
                    .unwrap_or_default();
                open.sort_unstable();
                conn.execute(
                    "UPDATE activities SET cpu_permille = ?2, rss_bytes = ?3,
                            listening_ports = CASE WHEN ?5 THEN ?4 ELSE listening_ports END WHERE id = ?1",
                    params![
                        target.key,
                        sample.cpu_percent.map(|c| (c * 10.0).round() as i64),
                        sample.rss_bytes as i64,
                        serde_json::to_string(&open).unwrap_or_default(),
                        parsed.listeners.is_some(),
                    ],
                )?;
                metrics::write_raw(
                    conn,
                    &target.key,
                    now,
                    sample.cpu_percent,
                    Some(sample.rss_bytes),
                )?;
            }
            None => {
                conn.execute(
                    "UPDATE activities SET cpu_permille = NULL, rss_bytes = NULL WHERE id = ?1",
                    [&target.key],
                )?;
            }
        }
    }
    metrics::write_raw(
        conn,
        metrics::MACHINE,
        now,
        parsed.machine.cpu_percent,
        parsed.machine.memory_used,
    )?;
    metrics::aggregate(conn, now)?;
    if let Some(list) = &listeners {
        ports::derive_relations(conn, list, now)?;
    }
    // Per project, counting a tree that sits inside another one once.
    let mut outcome = Outcome {
        listeners,
        ..Outcome::default()
    };
    let project_of: HashMap<&str, &str> = targets
        .iter()
        .filter_map(|t| Some((t.key.as_str(), t.project_id.as_deref()?)))
        .collect();
    for sample in &live {
        let Some(project) = project_of.get(sample.key.as_str()) else {
            continue;
        };
        let nested = live.iter().any(|other| {
            other.key != sample.key
                && project_of.get(other.key.as_str()) == Some(project)
                && sample.pids.iter().all(|p| other.pids.contains(p))
                && (other.pids.len() > sample.pids.len()
                    || (other.pids.len() == sample.pids.len() && other.key < sample.key))
        });
        if nested {
            continue;
        }
        *outcome
            .project_rss
            .entry((*project).to_owned())
            .or_default() += sample.rss_bytes;
        *outcome
            .project_cpu
            .entry((*project).to_owned())
            .or_default() += sample.cpu_percent.unwrap_or(0.0);
    }
    Ok(outcome)
}

async fn call(ctx: &Ctx, function_id: &str, payload: Value) -> Result<Value, iii_sdk::Error> {
    ctx.iii
        .call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
}

/// One tick: ask, write, then tell what changed.
pub async fn tick(ctx: &Arc<Ctx>, observed: bool) {
    let settings = config::current(&ctx.policy).resources;
    let Ok(targets) = ctx.store.with_conn(load_targets) else {
        return;
    };
    let want_ports =
        observed || settings.show_unmanaged_listeners || targets.iter().any(|t| t.wants_ports);
    let payload = json!({
        "targets": targets.iter().map(|t| json!({
            "key": t.key, "pid": t.process.pid, "start_time": t.process.start_time,
        })).collect::<Vec<_>>(),
        "ports": want_ports,
        // The heavy processes come in the same call.
        "top": outside::ASKED,
    });
    let answer = match call(ctx, USAGE_FN, payload).await {
        Ok(answer) => answer,
        Err(error) => {
            if ctx.resources.system() != SystemWorker::Missing {
                tracing::info!(%error, "the system worker does not answer; resources are unavailable until it does");
            }
            ctx.resources.set_missing(error.to_string());
            return;
        }
    };
    let now = now_ms();
    let mut parsed = parse(&answer, now);
    own_processes_once(&mut parsed.samples, &targets);
    let outcome = match ctx
        .store
        .with_tx(|conn| apply(conn, &parsed, &targets, now))
    {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::warn!(%error, "could not write a resource sample");
            return;
        }
    };
    if ctx.resources.needs_capabilities()
        && let Ok(found) = call(ctx, CAPABILITIES_FN, json!({})).await
    {
        ctx.resources.set_capabilities(found);
    }
    let previous = ctx.resources.set_sample(
        parsed.machine.clone(),
        outcome.listeners.clone(),
        outcome.project_rss,
        outcome.project_cpu,
    );
    pressure(ctx, &parsed.machine, previous).await;
    // Memory moved: what waited for it may fit now.
    crate::admission::promote(ctx).await;
    if settings.show_unmanaged_listeners {
        let unowned: Vec<Listener> = outcome
            .listeners
            .unwrap_or_default()
            .into_iter()
            .filter(|l| l.activity_id.is_none())
            .collect();
        ctx.resources.ports.refresh(ctx, &unowned).await;
    } else {
        ctx.resources.ports.refresh(ctx, &[]).await;
    }
    ctx.resources
        .processes
        .refresh(
            ctx,
            &parsed.top,
            parsed.machine.memory_total,
            &settings.heavy,
            settings.outside.max_rows,
        )
        .await;
    ctx.resources.containers.refresh(ctx).await;
    // Last, when every row has this sample's numbers.
    ctx.resources
        .heavy
        .refresh(ctx, parsed.machine.memory_total, &settings.heavy);
    ctx.send(vec![Emit {
        function: SAMPLED,
        payload: json!(SampledEvent { at: now }),
    }])
    .await;
}

/// A change of the machine's pressure level opens or closes an episode: an
/// event, and an attention item while it is `warning` or `critical`. The
/// level is the system's: where it reports none (`unknown`), nothing is
/// raised, and this worker never compares memory to a threshold of its own.
async fn pressure(ctx: &Arc<Ctx>, machine: &Machine, previous: Option<String>) {
    let level = machine.pressure.as_str();
    if !matches!(level, "normal" | "warning" | "critical") {
        return;
    }
    let before = previous.as_deref().unwrap_or("normal");
    if before == level {
        return;
    }
    ctx.resources.set_level(level);
    crate::attention::pressure_changed(ctx, level, machine.sampled_at).await;
    crate::policies::pressure_changed(ctx, level, machine.sampled_at).await;
    ctx.send(vec![Emit {
        function: PRESSURE,
        payload: json!(PressureEvent {
            level: level.to_owned(),
            at: machine.sampled_at,
        }),
    }])
    .await;
}

/// Forgets what a sample put on the rows (a restart does not keep numbers
/// whose process may be gone).
pub fn clear_stale(ctx: &Ctx) {
    let _ = ctx.store.with_conn(|conn| {
        conn.execute(
            "UPDATE activities SET cpu_permille = NULL, rss_bytes = NULL WHERE cpu_permille IS NOT NULL OR rss_bytes IS NOT NULL",
            [],
        )
        .map(|_| ())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn settings() -> ResourceSettings {
        ResourceSettings::default()
    }

    #[test]
    fn the_pace_follows_who_watches_and_what_runs() {
        let s = settings();
        let none = Need::default();
        assert_eq!(
            interval(&none, &s),
            None,
            "nothing runs and nobody watches: no sampling"
        );
        let watched = Need {
            observed: true,
            ..none
        };
        assert_eq!(interval(&watched, &s), Some(5));
        let running = Need {
            process_activity: true,
            ..none
        };
        assert_eq!(interval(&running, &s), Some(30));
        let budget = Need {
            memory_budget: true,
            ..none
        };
        assert_eq!(interval(&budget, &s), Some(30));
        let both = Need {
            observed: true,
            process_activity: true,
            ..none
        };
        assert_eq!(interval(&both, &s), Some(5), "watching wins");
        let listeners = Need {
            listeners: true,
            ..none
        };
        assert_eq!(interval(&listeners, &s), Some(30));
        // The ports nobody owns show by default, so the defaults sample at
        // the idle pace even when nothing of iii runs.
        let by_default = Need {
            listeners: s.show_unmanaged_listeners,
            ..none
        };
        assert_eq!(interval(&by_default, &s), Some(30));
        // The heavy processes and the containers have no switch: they alone
        // keep the idle pace.
        let outside = Need {
            outside: true,
            ..none
        };
        assert_eq!(interval(&outside, &s), Some(30));
    }

    #[test]
    fn the_listener_names_and_the_heaviest_processes_are_read() {
        let answer = json!({
            "machine": {}, "samples": [],
            "listeners": [{ "protocol": "tcp", "address": "127.0.0.1", "port": 3000, "pid": 7,
                            "start_time": 9, "name": "node", "cwd": "/work/app" }],
            "top": [
                { "pid": 8, "start_time": 10, "ppid": 1, "name": "ffmpeg", "cpu_percent": 120.5,
                  "rss_bytes": 4096, "cwd": "/work/video", "user": "ana", "command": "ffmpeg -i a b" },
                { "pid": 9, "start_time": 11, "ppid": 8, "name": "postgres", "cpu_percent": 1.0,
                  "rss_bytes": 1, "container": "6829e3056f35" },
            ],
        });
        let parsed = parse(&answer, 1);
        let listener = &parsed.listeners.unwrap()[0];
        assert_eq!(listener.name.as_deref(), Some("node"));
        assert_eq!(listener.cwd.as_deref(), Some("/work/app"));
        assert_eq!(parsed.top.len(), 2);
        assert_eq!(parsed.top[0].name, "ffmpeg");
        assert_eq!(parsed.top[0].cwd.as_deref(), Some("/work/video"));
        assert_eq!(parsed.top[0].user.as_deref(), Some("ana"));
        assert_eq!(parsed.top[0].command.as_deref(), Some("ffmpeg -i a b"));
        assert!(!parsed.top[0].in_container);
        assert!(parsed.top[1].in_container);
        assert!(parse(&json!({}), 1).top.is_empty());
    }

    #[test]
    fn a_job_inside_a_worker_is_the_jobs_and_not_the_workers() {
        let target = |key: &str, pid: u32| Target {
            key: key.into(),
            process: ProcessIdentity {
                pid,
                start_time: 1,
                pgid: None,
            },
            project_id: None,
            wants_ports: false,
            port_row: false,
            port: None,
        };
        let sample = |key: &str, cpu: f64, rss: u64, pids: &[u32]| ProcSample {
            key: key.into(),
            alive: true,
            same_process: true,
            cpu_percent: Some(cpu),
            rss_bytes: rss,
            process_count: pids.len() as u32,
            pids: pids.to_vec(),
        };
        // worker 10 started job 20, which started helper 30 (also a target).
        let targets = [
            target("worker", 10),
            target("job", 20),
            target("helper", 30),
        ];
        let mut samples = vec![
            sample("worker", 130.0, 700, &[10, 11, 20, 21, 30]),
            sample("job", 120.0, 400, &[20, 21, 30]),
            sample("helper", 100.0, 100, &[30]),
        ];
        own_processes_once(&mut samples, &targets);
        assert_eq!(
            samples[0].cpu_percent,
            Some(10.0),
            "the worker keeps its own"
        );
        assert_eq!(samples[0].rss_bytes, 300);
        assert_eq!(samples[0].pids, vec![10, 11]);
        assert_eq!(
            samples[1].cpu_percent,
            Some(20.0),
            "the job without its helper"
        );
        assert_eq!(samples[1].pids, vec![20, 21]);
        assert_eq!(samples[2].cpu_percent, Some(100.0));
    }

    #[test]
    fn the_answer_of_a_linux_and_of_an_old_system_worker_both_read() {
        let linux = json!({
            "sampled_at": 100,
            "machine": { "cpu_percent": null, "memory_used": 4, "memory_total": 8,
                         "pressure": "unknown", "memory_stall_percent": 1.5, "future_field": true },
            "samples": [
                { "key": "a", "alive": true, "same_process": true, "cpu_percent": null,
                  "rss_bytes": 10, "process_count": 2, "pids": [1, 2], "extra": 1 },
                { "key": "b", "alive": true, "same_process": false, "rss_bytes": 5, "pids": [] },
            ],
            "listeners": [{ "protocol": "tcp", "address": "::", "port": 3000, "pid": 2, "start_time": 7 }],
        });
        let parsed = parse(&linux, 0);
        assert_eq!(parsed.machine.pressure, "unknown");
        assert_eq!(parsed.machine.cpu_percent, None);
        assert_eq!(parsed.machine.memory_stall_percent, Some(1.5));
        assert_eq!(parsed.machine.available(), Some(4));
        assert_eq!(parsed.samples.len(), 2);
        assert_eq!(parsed.samples[0].cpu_percent, None);
        assert!(!parsed.samples[1].live(), "a reused pid is not the process");
        assert_eq!(parsed.listeners.unwrap()[0].port, 3000);
        let minimal = parse(&json!({}), 9);
        assert_eq!(minimal.machine.sampled_at, 9);
        assert!(minimal.samples.is_empty() && minimal.listeners.is_none());
    }

    fn put(store: &Store, id: &str, project: &str, ports: &str) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO activities (id, project_id, observed_state, process, local_port_targets)
                     VALUES (?1, ?2, 'running', '{\"pid\":1,\"start_time\":1}', ?3)",
                    [id, project, ports],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    #[test]
    fn a_sample_lands_on_the_rows_the_series_the_ports_and_the_projects() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "server", "p", "[]");
        put(&store, "browser", "p", "[3000]");
        put(&store, "gone", "p", "[]");
        let targets = store.with_conn(load_targets).unwrap();
        assert_eq!(targets.len(), 3);
        assert!(targets.iter().any(|t| t.key == "browser" && t.wants_ports));
        let answer = json!({
            "machine": { "cpu_percent": 12.5, "memory_used": 100, "memory_total": 200, "pressure": "normal",
                         "cpu_count": 8 },
            "samples": [
                { "key": "server", "alive": true, "same_process": true, "cpu_percent": 3.25,
                  "rss_bytes": 1000, "process_count": 2, "pids": [10, 11] },
                { "key": "browser", "alive": true, "same_process": true, "cpu_percent": 1.0,
                  "rss_bytes": 500, "process_count": 1, "pids": [20] },
                { "key": "gone", "alive": false, "same_process": false, "rss_bytes": 0, "pids": [] },
            ],
            "listeners": [
                { "protocol": "tcp", "address": "0.0.0.0", "port": 3000, "pid": 11, "start_time": 1 },
                { "protocol": "tcp", "address": "0.0.0.0", "port": 5432, "pid": 999, "start_time": 1 },
            ],
        });
        let parsed = parse(&answer, 60_000);
        assert_eq!(parsed.machine.cpu_count, Some(8));
        let outcome = store
            .with_tx(|c| apply(c, &parsed, &targets, 60_000))
            .unwrap();
        // Rows.
        let row = |id: &str| -> (Option<i64>, Option<i64>, Option<String>) {
            store
                .with_conn(|c| {
                    c.query_row(
                        "SELECT cpu_permille, rss_bytes, listening_ports FROM activities WHERE id = ?1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                })
                .unwrap()
        };
        assert_eq!(row("server"), (Some(33), Some(1000), Some("[3000]".into())));
        assert_eq!(row("gone").0, None, "a process that is gone shows nothing");
        // The port belongs to the server; the one nobody owns has no activity.
        let listeners = outcome.listeners.unwrap();
        assert_eq!(listeners[0].activity_id.as_deref(), Some("server"));
        assert_eq!(listeners[1].activity_id, None);
        // The browser uses what the server serves.
        let uses: i64 = store
            .with_conn(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM relations WHERE source_id = 'browser' AND target_id = 'server' AND relation = 'uses'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(uses, 1);
        // Series: the machine and the activities.
        let (_, machine) = store
            .with_conn(|c| metrics::series(c, &metrics::Subject::Machine, "30m", 61_000))
            .unwrap();
        assert_eq!(machine[0]["cpu_percent"], 12.5);
        // Per project.
        assert_eq!(outcome.project_rss["p"], 1500);
    }

    #[test]
    fn a_tree_inside_another_counts_once_per_project() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "outer", "p", "[]");
        put(&store, "inner", "p", "[]");
        let targets = store.with_conn(load_targets).unwrap();
        let parsed = parse(
            &json!({
                "samples": [
                    { "key": "outer", "alive": true, "same_process": true, "rss_bytes": 900, "pids": [1, 2, 3] },
                    { "key": "inner", "alive": true, "same_process": true, "rss_bytes": 400, "pids": [2, 3] },
                ],
            }),
            1,
        );
        let outcome = store.with_tx(|c| apply(c, &parsed, &targets, 1)).unwrap();
        assert_eq!(outcome.project_rss["p"], 900);
    }

    fn put_from(store: &Store, id: &str, provider: &str, pid: u32) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO activities (id, provider, observed_state, process)
                     VALUES (?1, ?2, 'running', ?3)",
                    params![id, provider, format!("{{\"pid\":{pid},\"start_time\":1}}")],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    fn put_port(store: &Store, id: &str, pid: u32, port: u16) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO activities (id, provider, external_id, observed_state, process)
                     VALUES (?1, 'ports', ?2, 'running', ?3)",
                    params![
                        id,
                        format!("{port}:{pid}:1"),
                        format!("{{\"pid\":{pid},\"start_time\":1}}")
                    ],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    fn ports_of(store: &Store, id: &str) -> Option<String> {
        store
            .with_conn(|c| {
                c.query_row(
                    "SELECT listening_ports FROM activities WHERE id = ?1",
                    [id],
                    |r| r.get(0),
                )
            })
            .unwrap()
    }

    /// D-44: a program listening on several ports has a row per port, and
    /// each row lists its own port, not every port of the program.
    #[test]
    fn each_port_row_lists_only_its_own_port() {
        let store = Store::open_in_memory().unwrap();
        put_port(&store, "p41000", 70, 41000);
        put_port(&store, "p41001", 70, 41001);
        let targets = store.with_conn(load_targets).unwrap();
        let parsed = parse(
            &json!({
                "samples": [
                    { "key": "p41000", "alive": true, "same_process": true, "rss_bytes": 10, "pids": [70] },
                    { "key": "p41001", "alive": true, "same_process": true, "rss_bytes": 10, "pids": [70] },
                ],
                "listeners": [
                    { "protocol": "tcp", "address": "0.0.0.0", "port": 41000, "pid": 70, "start_time": 1 },
                    { "protocol": "tcp", "address": "0.0.0.0", "port": 41001, "pid": 70, "start_time": 1 },
                ],
            }),
            1,
        );
        let outcome = store.with_tx(|c| apply(c, &parsed, &targets, 1)).unwrap();
        assert!(
            outcome
                .listeners
                .unwrap()
                .iter()
                .all(|l| l.activity_id.is_none())
        );
        assert_eq!(ports_of(&store, "p41000").as_deref(), Some("[41000]"));
        assert_eq!(ports_of(&store, "p41001").as_deref(), Some("[41001]"));
    }

    /// D-44: a heavy program outside iii is measured by `top`, which leaves
    /// out every target's tree; as a target it would hide itself and leave.
    #[test]
    fn a_heavy_program_outside_iii_is_never_a_target() {
        let store = Store::open_in_memory().unwrap();
        put_from(&store, "heavy", "processes", 40);
        put_from(&store, "worker", "engine", 10);
        let targets = store.with_conn(load_targets).unwrap();
        let keys: Vec<&str> = targets.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, ["worker"]);
    }

    /// D-44: the row of a port nobody owns lists its port but never owns it,
    /// so the port stays nobody's and the row does not end at the next sample;
    /// an activity of iii whose tree holds the program still owns the port.
    #[test]
    fn a_port_row_shows_its_port_and_never_owns_it() {
        let store = Store::open_in_memory().unwrap();
        put_port(&store, "port-row", 50, 8088);
        put_port(&store, "port-row-2", 60, 3000);
        put_from(&store, "server", "engine", 55);
        let targets = store.with_conn(load_targets).unwrap();
        let parsed = parse(
            &json!({
                "samples": [
                    { "key": "port-row", "alive": true, "same_process": true, "rss_bytes": 10, "pids": [50] },
                    { "key": "port-row-2", "alive": true, "same_process": true, "rss_bytes": 10, "pids": [60] },
                    { "key": "server", "alive": true, "same_process": true, "rss_bytes": 10, "pids": [55, 60] },
                ],
                "listeners": [
                    { "protocol": "tcp", "address": "0.0.0.0", "port": 8088, "pid": 50, "start_time": 1 },
                    { "protocol": "tcp", "address": "0.0.0.0", "port": 3000, "pid": 60, "start_time": 1 },
                ],
            }),
            1,
        );
        let outcome = store.with_tx(|c| apply(c, &parsed, &targets, 1)).unwrap();
        let listeners = outcome.listeners.unwrap();
        assert_eq!(listeners[0].activity_id, None, "8088 is still nobody's");
        assert_eq!(listeners[1].activity_id.as_deref(), Some("server"));
        assert_eq!(ports_of(&store, "port-row").as_deref(), Some("[8088]"));
        assert_eq!(ports_of(&store, "server").as_deref(), Some("[3000]"));
    }

    /// D-49: Chrome's processes are one app, the browser the system names,
    /// though the browser itself is not among the heaviest.
    #[test]
    fn the_processes_of_one_app_are_one_row_by_the_app_the_system_names() {
        let renderer = |pid: u64| {
            json!({ "pid": pid, "start_time": 7, "ppid": 15, "name": "chrome-headless-shell",
                    "cpu_percent": 40.0, "rss_bytes": 100, "cwd": "/work",
                    "app_pid": 10, "app_start_time": 5 })
        };
        let parsed = parse(
            &json!({ "top": [renderer(20), renderer(21), renderer(22)] }),
            1,
        );
        assert_eq!(parsed.top[0].app, Some((10, 5)));
        let apps = outside::apps(&parsed.top);
        assert_eq!(apps.len(), 1, "{apps:?}");
        assert_eq!((apps[0].pid, apps[0].start_time), (10, 5));
        assert_eq!(apps[0].name, "chrome-headless-shell");
        assert_eq!(apps[0].process_count, 3);
        assert_eq!(apps[0].cpu_percent, 120.0);
    }
}
