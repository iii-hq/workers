//! `sqlite`: SQLite files for the other workers. A statement goes in and its rows come out; who may send which, and
//! what an error means for a person, is for the worker that calls.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_helpers::observability::OtelConfig;
use iii_sdk::fx::{Fx, Idempotent, Location, Place as Where, Read, Resource, Write};
use iii_sdk::runtime::{FunctionRef, WorkerMetadata};
use iii_sdk::{
    CallRequest, Error, IIIClient, InitOptions, Match, ObserveRejection, Observer,
    RegisterFunction, Source, context::current_invocation, register_worker,
};
use notify::{RecursiveMode, Watcher};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlite::{Answer, Changes, Done, Files, Place, Refused, Statement, Together, file_of};

const CHANGED: &str = "sqlite::on-changed";
/// Nobody tells that a folder on a network has changed.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// Longer than any transaction may take: who opened it is gone, and nobody said so.
const FORGOTTEN: Duration = Duration::from_secs(600);

#[derive(Deserialize, JsonSchema)]
struct Name {
    connection: String,
}
#[derive(Serialize, JsonSchema)]
struct Opened {
    open: bool,
}
#[derive(Serialize, JsonSchema)]
struct Closed {
    closed: bool,
}
/// A commit in the file, by whoever wrote it.
#[derive(Serialize, Deserialize, JsonSchema)]
struct Changed {
    /// The file as the observer wrote it.
    path: String,
}

fn told(e: Refused) -> Error {
    Error::Remote {
        code: e.code,
        message: e.message,
        stacktrace: None,
        details: None,
    }
}

/// The files that it may open: all of the machine, when nobody has said a folder.
struct Folder;
impl Resource for Folder {
    const PLACE: Where = Where::Folder {
        path: Location::Env {
            key: "SQLITE_FOLDER",
            default: Some("/"),
        },
    };
}

/// The engine says who calls, so nobody gets at the connection of another worker. And only the workers that
/// `SQLITE_FOR` names get at any: who may reach which file is their business, and this worker knows nothing of it.
fn owner() -> Result<String, Error> {
    let caller = current_invocation().and_then(|i| i.caller);
    let (id, name) = caller.map_or((None, None), |c| (c.worker_id, c.worker_name));
    let served = std::env::var("SQLITE_FOR").unwrap_or("database".into());
    match id {
        Some(id) if name.is_some_and(|n| served.split(',').any(|s| s.trim() == n)) => Ok(id),
        _ => Err(told(Refused {
            code: "NotServed".into(),
            message: format!(
                "`sqlite` works only for {served}: ask `database::*` for your databases"
            ),
        })),
    }
}

/// SQLite waits, so it does that beside the calls and not in front of them.
async fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::Runtime(e.to_string()))
}

fn offer(iii: &IIIClient, files: &Arc<Files>) {
    let f = files.clone();
    let open = move |at: Place| {
        let (f, owner) = (f.clone(), owner());
        async move {
            let owner = owner?;
            aside(move || f.open(&owner, &at))
                .await?
                .fx::<Write<Folder>>()
                .map(|()| Opened { open: true })
                .map_err(told)
        }
    };
    iii.register_function(
        "sqlite::open",
        RegisterFunction::new_async(open)
            .description("Opens a connection to a SQLite file, and makes the file and its folder when they are not there. `run` does this by itself: this says early whether it works.")
            .fx::<Idempotent>(),
    );
    let f = files.clone();
    let run = move |ask: Statement| {
        let (f, owner) = (f.clone(), owner());
        async move {
            let owner = owner?;
            let done = aside(move || f.run(&owner, &ask)).await?;
            done.fx::<Write<Folder>>().map_err(told) as Result<Answer, Error>
        }
    };
    iii.register_function(
        "sqlite::run",
        RegisterFunction::new_async(run)
            .description("Runs one statement on a connection of the caller. ATTACH, and pragmas that open a hole in the file, are refused."),
    );
    let f = files.clone();
    let all = move |ask: Together| {
        let (f, owner) = (f.clone(), owner());
        async move {
            let owner = owner?;
            let done = aside(move || f.all(&owner, &ask)).await?;
            done.fx::<Write<Folder>>().map_err(told) as Result<Done, Error>
        }
    };
    iii.register_function(
        "sqlite::transaction",
        RegisterFunction::new_async(all)
            .description("Runs statements one after the other in a transaction of their own, in one call. When one does not work, `failed` says which and why, and nothing of them stays."),
    );
    let f = files.clone();
    let close = move |n: Name| {
        let (f, owner) = (f.clone(), owner());
        async move {
            let owner = owner?;
            Ok::<_, Error>(Closed {
                closed: aside(move || f.close(&owner, &n.connection)).await?,
            })
        }
    };
    iii.register_function(
        "sqlite::close",
        RegisterFunction::new_async(close)
            .description("Closes a connection of the caller. A transaction that is open on it is rolled back.")
            .fx::<Idempotent>(),
    );
}

/// What a worker had open goes with it.
fn close_after(iii: &IIIClient, files: &Arc<Files>) {
    let f = files.clone();
    let gone = move |event: Value| {
        let (f, id) = (
            f.clone(),
            event["worker_id"].as_str().unwrap_or_default().to_owned(),
        );
        async move {
            aside(move || f.close_all_of(&id))
                .await
                .map(|n| json!({ "closed": n }))
        }
    };
    iii.register_function(
        "sqlite::on-worker-gone",
        RegisterFunction::new_async(gone).private(),
    );
    let left = Source::function("engine::on-workers-changed")
        .filters(json!({"input.event": "worker_disconnected"}));
    iii.observe(left, "sqlite::on-worker-gone");
    let f = files.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(FORGOTTEN / 10);
            f.close_idle(FORGOTTEN);
        }
    });
}

/// One thread for each file that somebody observes.
struct Watched {
    observers: usize,
    over: Arc<AtomicBool>,
    wake: Sender<()>,
}
type Watches = Arc<Mutex<HashMap<String, Watched>>>;

fn tell_changes(iii: &IIIClient, files: &Arc<Files>) {
    let watches = Watches::default();
    let (added, client, files) = (watches.clone(), iii.clone(), files.clone());
    iii.on_observer_added_for(CHANGED, move |o: Observer| {
        let (watches, iii, files) = (added.clone(), client.clone(), files.clone());
        async move {
            let Changed { path } = o.args()?;
            let begun = aside(move || {
                files
                    .may_open(&path)
                    .and_then(|()| begin(&watches, &iii, path))
            });
            let begun = begun.await?.fx::<Read<Folder>>();
            begun.map_err(|e| ObserveRejection::new(e.code, e.message))
        }
    });
    iii.on_observer_removed_for(CHANGED, move |o: Observer| {
        if let Ok(Changed { path }) = o.args() {
            let mut all = watches.lock().unwrap();
            if let Some(w) = all.get_mut(&path) {
                w.observers -= 1;
                if w.observers == 0 {
                    w.over.store(true, Relaxed);
                    let _ = w.wake.send(());
                    all.remove(&path);
                }
            }
        }
        async {}
    });
    let key = |v: &Value| vec![v["path"].to_string()];
    iii.on_observation_match_for(
        CHANGED,
        Match::keys(
            move |o| key(o.args_value()).into(),
            move |c| key(&c.input).into(),
        ),
    );
    let _: FunctionRef = iii.register_function(
        CHANGED,
        RegisterFunction::new(|event: Changed| Ok::<_, Error>(event))
            .description("Somebody, in whatever program, has committed a change to a SQLite file. Observe it with args { path }: a file that is there. Many commits close together may be told once.")
            .args_format::<Changed>()
            .private(),
    );
}

fn begin(watches: &Watches, iii: &IIIClient, path: String) -> Result<(), Refused> {
    let mut all = watches.lock().unwrap();
    if let Some(w) = all.get_mut(&path) {
        w.observers += 1;
        return Ok(());
    }
    let none = || Refused {
        code: "CannotOpen".into(),
        message: format!("{path} is not a file"),
    };
    let file = file_of(&path).ok_or_else(none)?;
    let changes = Changes::of(&path)?;
    let (wake, woken) = channel();
    let over = Arc::new(AtomicBool::new(false));
    all.insert(
        path.clone(),
        Watched {
            observers: 1,
            over: over.clone(),
            wake: wake.clone(),
        },
    );
    drop(all);

    // The folder, because the journals beside the file come and go.
    let name = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let of_it = move |p: &std::path::PathBuf| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(&name))
    };
    let mut eye = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        if e.is_ok_and(|e| !e.kind.is_access() && e.paths.iter().any(&of_it)) {
            let _ = wake.send(());
        }
    })
    .ok();
    let folder = file
        .parent()
        .filter(|f| !f.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let sees = eye
        .as_mut()
        .is_some_and(|eye| eye.watch(folder, RecursiveMode::NonRecursive).is_ok());
    if !sees {
        eprintln!(
            "sqlite: {path} is looked at every {LOOK_EVERY:?}, as its folder tells no changes"
        );
    }
    let (iii, on) = (iii.clone(), tokio::runtime::Handle::current());
    std::thread::spawn(move || {
        let (_eye, mut changes) = (eye, changes);
        while !over.load(Relaxed) {
            match changes.any() {
                Ok(true) => {
                    let call = CallRequest {
                        function_id: CHANGED.into(),
                        payload: json!({ "path": path }),
                        action: None,
                        timeout_ms: Some(10_000),
                    };
                    if let Err(e) = on.block_on(iii.call(call)) {
                        eprintln!("sqlite: a change of {path} was not told: {e}");
                    }
                }
                Ok(false) => {}
                Err(e) => eprintln!("sqlite: {path}: {}", e.message),
            }
            let _ = woken.recv_timeout(LOOK_EVERY);
            while woken.try_recv().is_ok() {}
        }
    });
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A relative path is of the project, wherever this program is.
    if let Some(project) = std::env::var_os("III_COMPOSE_DIR") {
        std::env::set_current_dir(project)?;
    }
    let url = std::env::var("III_URL").unwrap_or("ws://127.0.0.1:49134".into());
    let mut about = WorkerMetadata::default();
    if std::env::var("III_WORKER_NAME").map_or(true, |name| name.is_empty()) {
        about.name = "sqlite".into();
    }
    about.description = Some(
        "SQLite files: statements, transactions, and the changes that anybody makes in a file."
            .into(),
    );
    // A span as soon as a call begins is a message for each statement. They come a little later, many together.
    let otel = OtelConfig {
        live_spans: Some(false),
        ..Default::default()
    };
    let iii = register_worker(
        &url,
        InitOptions {
            metadata: Some(about),
            otel: Some(otel),
            ..Default::default()
        },
    );
    let files = Arc::new(Files::within(
        std::env::var_os("SQLITE_FOLDER").map(Into::into),
    ));
    close_after(&iii, &files);
    tell_changes(&iii, &files);
    offer(&iii, &files);
    let mut end = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! { _ = end.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    iii.shutdown_async().await;
    Ok(())
}
