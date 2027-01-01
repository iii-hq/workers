use anyhow::{Result, ensure};
use backup::{
    Host, Settings, Status, busy,
    fault::{Explain, Fault, describe, fault},
    keys, now, objects,
    restic::{Mode, Repository},
    save, schedule, snapshot,
};
use chrono::{DateTime, Local, NaiveTime, Utc};
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, ObserverHandle, ObserverState, RegisterFunction,
    Source, errors::Error, runtime::WorkerMetadata,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    env, fs,
    path::Path,
    process::ExitCode,
    sync::{
        Arc, Mutex as SyncMutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Mutex;

// Not `deny_unknown_fields`: the engine adds `_caller_worker_id` to every call.
#[derive(Serialize, Deserialize, JsonSchema)]
struct Empty {}

/// What an observer of `cron::on-tick` receives.
#[derive(Deserialize, JsonSchema)]
struct Tick {
    output: Fire,
}
#[derive(Deserialize, JsonSchema)]
struct Fire {
    /// The time this tick stands for, in RFC 3339.
    scheduled_time: String,
}

#[derive(Serialize, JsonSchema)]
struct Scheduled {
    /// False at the UTC time that stands for `daily_at` in the other half of
    /// the year, when that day has its backup already, and when `daily_at` is empty.
    ran: bool,
}

/// The daily schedule in force, and what is wrong with it.
#[derive(Default)]
struct Daily {
    held: Option<Held>,
    problem: Option<String>,
}

struct Held {
    time: NaiveTime,
    expression: String,
    observer: ObserverHandle,
}

impl Daily {
    fn problem(&self) -> Option<String> {
        if self.problem.is_some() {
            return self.problem.clone();
        }
        let observer = &self.held.as_ref()?.observer;
        match observer.state() {
            ObserverState::Active => None,
            ObserverState::Error | ObserverState::Disposed => Some(format!(
                "The engine refused the daily schedule [{}]",
                observer.reason().map_or("no code".into(), |r| r.code)
            )),
            _ => Some(
                "The daily schedule waits for the `cron` worker; check that it is installed and runs"
                    .into(),
            ),
        }
    }
}

const ON_SCHEDULE: &str = "backup::on-schedule";
const UNREADABLE: &str = "SETTINGS_UNREADABLE";

#[derive(Clone, Copy)]
enum Job {
    Backup(Mode),
    Rehearse,
}

struct Service {
    iii: Arc<IIIClient>,
    host: Host,
    id: &'static str,
    daily: SyncMutex<Daily>,
    /// Held from reading the settings until they are in force, so that an older
    /// read cannot replace a newer one.
    refresh: Mutex<()>,
    gate: Mutex<()>,
    /// For `backup::status`, which must not touch the gate: a run that starts at
    /// that moment would find it taken.
    running: AtomicBool,
}

impl Service {
    async fn register(&self) -> Result<()> {
        // Written to a file that projects commit, so nothing here may change from
        // run to run. `backup::status` has the times.
        let value = json!({"id":self.id,"name":"Backups","description":"Encrypted backups of this project, each checked by restoring it.",
            "schema":schemars::schema_for!(Settings),"initial_value":Settings::default(),
            "metadata":{"ui_form":"backup"}});
        iii_config_client::initialization::ensure_with(value, |id, payload| async move {
            self.iii
                .call(
                    CallRequest {
                        function_id: id.into(),
                        payload,
                        action: None,
                        timeout_ms: Some(10000),
                    }
                    .namespace("default"),
                )
                .await
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|_| {
            fault(
                UNREADABLE,
                "cannot register this worker's settings; check that the `configuration` worker answers",
            )
        })
    }

    async fn settings(&self) -> Result<Settings> {
        let value = iii_config_client::fetch(&self.iii, self.id)
            .await
            .ok()
            .flatten()
            .ok_or_else(|| {
                fault(
                    UNREADABLE,
                    "cannot read this worker's settings; check that the `configuration` worker answers",
                )
            })?;
        serde_json::from_value(value).explain("INVALID_SETTINGS", || {
            "the settings hold an unknown name or a value of the wrong kind; they are destination, daily_at and keep_days".into()
        })
    }

    async fn execute(&self, job: Job) -> Result<Status> {
        let _guard = self.gate.try_lock().map_err(|_| busy())?;
        self.running.store(true, Ordering::Relaxed);
        let result = self.attempt(job).await;
        self.running.store(false, Ordering::Relaxed);
        result
    }

    async fn attempt(&self, job: Job) -> Result<Status> {
        let mut status = self.host.status()?;
        status.running = true;
        status.last_attempt = now();
        status.rehearsal = matches!(job, Job::Rehearse);
        let path = self.host.home.join("status.json");
        save(&path, &status)?;
        let result = self.run(job, status.clone()).await;
        let mut next = match &result {
            Ok(done) => done.clone(),
            Err(error) => {
                let mut failed = self.host.status().unwrap_or(status);
                failed.fail(&describe(error));
                failed
            }
        };
        next.running = false;
        save(&path, &next)?;
        result
    }

    async fn run(&self, job: Job, status: Status) -> Result<Status> {
        let settings = self.settings().await?;
        let location = self.host.repository(&settings)?;
        if matches!(job, Job::Backup(Mode::Online | Mode::Prepare)) {
            objects::check(&self.iii, &self.host).await?;
        }
        let auth = keys::load(&self.iii, &self.host, &location).await?;
        let host = self.host.clone();
        tokio::task::spawn_blocking(move || {
            let repo = Repository {
                host: &host,
                location,
                auth: &auth,
            };
            match job {
                Job::Backup(mode) => repo.run(&settings, mode, status),
                Job::Rehearse => repo.recheck(status),
            }
        })
        .await?
    }

    /// Observe `cron::on-tick` for the `daily_at` of the settings. Returns the
    /// time in force, which stays the last one while the settings are no use.
    async fn schedule(&self) -> Option<NaiveTime> {
        let _latest = self.refresh.lock().await;
        let daily = match self.settings().await {
            Ok(settings) => settings.validate().and_then(|()| settings.daily()),
            Err(error) => Err(error),
        };
        let mut now = self.daily.lock().unwrap_or_else(|e| e.into_inner());
        let time = match daily {
            Ok(time) => {
                now.problem = None;
                time
            }
            Err(error) => {
                let why = describe(&error);
                eprintln!("cannot follow daily_at: {}", why.with_code());
                // A read that failed once says nothing about the schedule.
                if now.held.is_none() || why.code != UNREADABLE {
                    let problem = format!("The daily backup cannot run: {}", why.with_code());
                    now.problem = Some(problem);
                }
                return now.held.as_ref().map(|held| held.time);
            }
        };
        let expression = time.map(|time| schedule::expression(time, &Local, Utc::now()));
        if now.held.as_ref().map(|held| &held.expression) == expression.as_ref() {
            return time;
        }
        // The new one first, so that no time falls between the two. A day with
        // a backup does not get another.
        let next = time.zip(expression).map(|(time, expression)| {
            let source = Source::function("cron::on-tick")
                .args(json!({"expression":expression}))
                .capture([Capture::Output]);
            Held {
                time,
                expression,
                observer: self.iii.observe(source, ON_SCHEDULE),
            }
        });
        if let Some(old) = std::mem::replace(&mut now.held, next) {
            tokio::spawn(async move {
                if old.observer.dispose().await.is_err() {
                    eprintln!("cannot end the previous daily schedule");
                }
            });
        }
        time
    }

    /// Take the daily backup if `tick` is its time on this computer.
    async fn on_schedule(&self, tick: Tick) -> Result<Scheduled> {
        let tick = tick
            .output
            .scheduled_time
            .parse::<DateTime<Utc>>()
            .explain("INVALID_TICK", || {
                "this function takes a tick of cron::on-tick; call backup::run for a backup".into()
            })?;
        // The time zone of this computer may have changed since.
        let Some(time) = self.schedule().await else {
            return Ok(Scheduled { ran: false });
        };
        let day = tick.with_timezone(&Local).format("%Y-%m-%d").to_string();
        let mark = self.host.home.join("scheduled");
        if !schedule::is_due(time, &Local, tick)
            || fs::read_to_string(&mark).ok().as_deref() == Some(&day)
        {
            return Ok(Scheduled { ran: false });
        }
        self.execute(Job::Backup(Mode::Online)).await?;
        fs::write(mark, day).explain("HOST_SETUP", || "cannot write to BACKUP_HOME".into())?;
        Ok(Scheduled { ran: true })
    }
}

/// Do `work` to its end, also when the caller disconnects, and say why it failed.
async fn finish<T: Send + 'static>(
    name: &str,
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T, Error> {
    let result = tokio::spawn(work)
        .await
        .unwrap_or_else(|_| Err(fault("INTERNAL", "the backup worker stopped in the middle")));
    result.map_err(|error| {
        let why = describe(&error);
        eprintln!("{name} failed: {}", why.with_code());
        let Fault { code, message } = why;
        Error::Remote {
            code: code.into(),
            message,
            stacktrace: None,
        }
    })
}

/// A killed run may have left copies that are not encrypted, and it could not
/// record that it failed.
fn recover(host: &Host) -> Result<()> {
    let mut status = host.status()?;
    if status.running {
        status.fail(&Fault {
            code: "INTERRUPTED",
            message: "the worker was killed or the machine stopped during the run; try again"
                .into(),
        });
        save(&host.home.join("status.json"), &status)?;
    }
    snapshot::sweep(host)?;
    snapshot::discard(host)
}

fn functions(service: Arc<Service>) {
    let client = service.iii.clone();
    for (name, title, description, job) in [
        (
            "backup::run",
            "Back up and verify this instance",
            "Back up this instance and verify an isolated restore.",
            Job::Backup(Mode::Online),
        ),
        (
            "backup::prepare",
            "Prepare for a shutdown backup",
            "Verify an online backup and keep it ready for the host to run backup --checkpoint once the project has stopped.",
            Job::Backup(Mode::Prepare),
        ),
        (
            "backup::finish",
            "Finish the shutdown backup",
            "Archive the prepared backup with the state and queue that backup --checkpoint captured, without those left out in BACKUP_OMIT_STORES.",
            Job::Backup(Mode::Finish),
        ),
        (
            "backup::rehearse",
            "Check the last backup by restoring it",
            "Restore the last snapshot to a new temporary directory and verify its contents.",
            Job::Rehearse,
        ),
    ] {
        let svc = service.clone();
        client.register_function(
            name,
            RegisterFunction::new_async(move |_: Empty| {
                let svc = svc.clone();
                finish(name, async move { svc.execute(job).await })
            })
            .metadata(json!({"title":title}))
            .description(description),
        );
    }
    let svc = service.clone();
    client.register_function(
        ON_SCHEDULE,
        RegisterFunction::new_async(move |tick: Tick| {
            let svc = svc.clone();
            finish(ON_SCHEDULE, async move { svc.on_schedule(tick).await })
        })
        .metadata(json!({"title":"Take the daily backup","internal":true}))
        .description(
            "Take the daily backup when a tick of cron::on-tick is its time on this computer.",
        ),
    );
    client.register_function(
        "backup::status",
        RegisterFunction::new_async(move |_: Empty| {
            let svc = service.clone();
            finish("backup::status", async move {
                let mut status = svc.host.status()?;
                status.running = svc.running.load(Ordering::Relaxed);
                let daily = svc.daily.lock().unwrap_or_else(|e| e.into_inner());
                status.schedule_problem = daily.problem();
                Ok(status)
            })
        })
        .metadata(json!({"title":"Check backup status"}))
        .description(
            "When the last backup and verified restore were (Unix seconds), its size in bytes, why the last backup or a restore check after it failed, and what keeps the daily backup from running.",
        ),
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    match start().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("backup: {}", describe(&error).with_code());
            ExitCode::FAILURE
        }
    }
}

async fn start() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--recover-key") {
        ensure!(
            args.len() == 4,
            fault(
                "USAGE",
                "usage: backup --recover-key VAULT_JSON EMPTY_KEY_DIR"
            )
        );
        return keys::recover(Path::new(&args[2]), Path::new(&args[3]))
            .explain("VAULT_KEY", || "the key was not recovered".into());
    }
    let host = Host::load()?;
    if args.get(1).is_some_and(|arg| arg == "--disarm") {
        host.initialize()?;
        let _lock = host.lock()?;
        return snapshot::clear(&host);
    }
    if args.get(1).is_some_and(|arg| arg == "--checkpoint") {
        if host.home.join("armed").try_exists()? {
            host.initialize()?;
            snapshot::checkpoint(&host)?;
        } else {
            eprintln!("no backup is prepared here, so nothing was captured");
        }
        return Ok(());
    }
    ensure!(
        args.len() == 1,
        fault(
            "USAGE",
            "the commands are --checkpoint, --disarm and --recover-key; without one the worker starts"
        )
    );
    let url = env::var("III_URL").unwrap_or_else(|_| "ws://127.0.0.1:49134".into());
    let iii = Arc::new(iii_sdk::register_worker(
        &url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "backup".into(),
                os: env::consts::OS.into(),
                pid: Some(std::process::id()),
                ..Default::default()
            }),
            ..Default::default()
        },
    ));
    host.initialize()?;
    if let Ok(_lock) = host.lock()
        && let Err(error) = recover(&host)
    {
        eprintln!("cannot clean up after an earlier run: {}", describe(&error));
    }
    let service = Arc::new(Service {
        iii: iii.clone(),
        host,
        // It lives as long as the process, as its observer does.
        id: env::var("III_CONFIG_NAME")
            .ok()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .map_or("backup", |name| &*name.leak()),
        daily: SyncMutex::default(),
        refresh: Mutex::new(()),
        gate: Mutex::new(()),
        running: AtomicBool::new(false),
    });
    service.register().await?;
    functions(service.clone());
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let svc = service.clone();
    let reload = iii_config_client::on_change(
        &iii,
        service.id,
        "backup::on-config-change",
        "Follow a change of the time of the daily backup.",
        move || {
            let svc = svc.clone();
            async move {
                svc.schedule().await;
            }
        },
    );
    tokio::spawn(async move { reload.run().await });
    tokio::select! {
        _ = terminate.recv() => (),
        _ = tokio::signal::ctrl_c() => (),
    }
    backup::stop();
    // Let an interrupted job record its failure and remove its scratch copy.
    let _ = tokio::time::timeout(Duration::from_secs(5), service.gate.lock()).await;
    iii.shutdown_async().await;
    // Returning would wait for a job that is still reading a large database.
    // The next start removes its copies.
    std::process::exit(0)
}
