//! Shared test support: the golden-file harness, a fake platform (vault and
//! events) and a context builder that points at a mock cloud.
#![allow(dead_code)]

pub mod fixes;
pub mod keys;
pub mod live;
#[cfg(unix)]
pub mod pipe;
pub mod real_engine;
pub mod repo;
pub mod screens;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_cloud::config::Config;
use iii_cloud::ctx::{Ctx, Fut, Platform};
use iii_cloud::error::Res;
use iii_cloud::store::Store;
use iii_cloud::types::ChangeEvent;
use tokio::sync::RwLock;

/// Held by a test that measures what something takes, or compares two: they run one at a time.
pub async fn alone() -> tokio::sync::MutexGuard<'static, ()> {
    static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    ALONE.lock().await
}

/// The seconds that this thread has worked. A clock counts the turns of the others too, on a machine that is busy.
pub fn worked() -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let told = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    assert_eq!(told, 0);
    time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
}

/// A call as the engine hands it over: from the worker `name`, with the harness's mark when it is for an agent.
pub fn called_by(name: &str, agent: bool) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: "iii-cloud::secret::generate".into(),
        invocation_id: "i-1".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some(name.into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: agent.then(|| serde_json::json!({"__harness_session": "s-1"})),
        traceparent: None,
        baggage: None,
    }
}

/// Workers that call whatever function somebody else names, and the harness for an agent.
pub fn not_the_person() -> Vec<iii_sdk::InvocationCtx> {
    let mut calls = vec![
        called_by("harness", true),
        called_by("iii-desktop-0a1b2c3d", true),
    ];
    calls.extend(["queue", "cron", "code-runner", "fp"].map(|name| called_by(name, false)));
    calls
}

/// The console, the phone, the desktop, a screen that comes through the proxy, and an engine that doesn't say who calls.
pub fn the_person() -> Vec<Option<iii_sdk::InvocationCtx>> {
    let screens = [
        "browser:0a1b2c3d",
        "ide-android-4f2a9c1e7b30-0a1b2c3d",
        "iii-desktop-0a1b2c3d",
        "rbac-proxy:s1:browser:0a1b2c3d",
    ];
    let mut calls: Vec<_> = screens.map(|name| Some(called_by(name, false))).into();
    calls.push(None);
    calls
}

pub fn golden_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Compare `actual` with `tests/golden/<rel>`; `UPDATE_GOLDENS=1` rewrites it.
pub fn check_golden(rel: &str, actual: &str) -> Result<(), String> {
    let path = golden_root().join(rel);
    if std::env::var("UPDATE_GOLDENS").is_ok_and(|v| v == "1") {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        return std::fs::write(&path, actual).map_err(|e| e.to_string());
    }
    let expected = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "golden {} unreadable ({e}). Run `UPDATE_GOLDENS=1 cargo test` and review the diff.",
            path.display()
        )
    })?;
    if expected == actual {
        return Ok(());
    }
    let line = expected
        .lines()
        .zip(actual.lines())
        .position(|(e, a)| e != a)
        .unwrap_or(0)
        + 1;
    Err(format!(
        "golden mismatch: {rel} (first divergence at line {line}). Run `UPDATE_GOLDENS=1 cargo test`, review and commit."
    ))
}

pub fn assert_typed_schema(label: &str, schema: &schemars::schema::RootSchema) {
    let value = serde_json::to_value(schema).unwrap();
    let obj = value
        .as_object()
        .unwrap_or_else(|| panic!("{label}: not an object"));
    let defining = [
        "type",
        "properties",
        "$ref",
        "allOf",
        "anyOf",
        "oneOf",
        "enum",
        "items",
    ];
    assert!(
        defining.iter().any(|k| obj.contains_key(*k)),
        "{label}: permissive schema"
    );
}

/// A vault in a map and the events in a list.
#[derive(Default)]
pub struct Fake {
    pub secrets: Mutex<HashMap<String, String>>,
    pub events: Mutex<Vec<ChangeEvent>>,
    /// Every `on-log` / `on-stream` call: (function, payload).
    pub pushed: Mutex<Vec<(String, serde_json::Value)>>,
    /// Fake engine functions (session::*, harness::*) by id.
    pub fns: Mutex<HashMap<String, FakeFn>>,
    /// Every call made to a fake function: (id, payload).
    pub calls: Mutex<Vec<(String, serde_json::Value)>>,
    /// A real engine, which is then asked what connections there are.
    pub engine: Mutex<Option<Arc<iii_sdk::IIIClient>>>,
}

pub type FakeFn = std::sync::Arc<dyn Fn(serde_json::Value) -> Res<serde_json::Value> + Send + Sync>;

impl Fake {
    pub fn with_secret(self: Arc<Self>, name: &str, value: &str) -> Arc<Self> {
        self.secrets
            .lock()
            .unwrap()
            .insert(name.into(), value.into());
        self
    }

    pub fn on(
        &self,
        id: &str,
        f: impl Fn(serde_json::Value) -> Res<serde_json::Value> + Send + Sync + 'static,
    ) {
        self.fns
            .lock()
            .unwrap()
            .insert(id.into(), std::sync::Arc::new(f));
    }

    pub fn kinds(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .map(|e| {
                format!(
                    "{}:{}",
                    serde_json::to_value(e.kind).unwrap().as_str().unwrap(),
                    e.terminal
                )
            })
            .collect()
    }
}

impl Platform for Fake {
    fn secret_resolve<'a>(&'a self, name: &'a str) -> Fut<'a, Res<Option<String>>> {
        Box::pin(async move { Ok(self.secrets.lock().unwrap().get(name).cloned()) })
    }

    fn secret_cas<'a>(
        &'a self,
        name: &'a str,
        expected: Option<&'a str>,
        value: &'a str,
    ) -> Fut<'a, Res<bool>> {
        Box::pin(async move {
            let mut map = self.secrets.lock().unwrap();
            if map.get(name).map(String::as_str) != expected {
                return Ok(false);
            }
            map.insert(name.into(), value.into());
            Ok(true)
        })
    }

    /// By name: that the engine's word is behind it is `iii_activity::CallerCheck`'s to test.
    fn control_plane_calls(&self) -> Fut<'_, bool> {
        let by = iii_sdk::current_invocation().and_then(|call| call.caller?.worker_name);
        Box::pin(async move { by.as_deref() == Some("control-plane") })
    }

    fn emit(&self, event: ChangeEvent) {
        if let Some(iii) = self.engine.lock().unwrap().clone() {
            iii_cloud::ctx::IiiPlatform { iii }.emit(event.clone());
        }
        self.events.lock().unwrap().push(event);
    }

    fn push(&self, function: &'static str, payload: serde_json::Value) {
        // On a real engine it goes out as the product's does.
        if let Some(iii) = self.engine.lock().unwrap().clone() {
            iii_cloud::ctx::IiiPlatform { iii }.push(function, payload.clone());
        }
        self.pushed.lock().unwrap().push((function.into(), payload));
    }

    fn is_heard(&self, function: &str, follow: &str) -> bool {
        let real = self.engine.lock().unwrap().clone();
        real.is_none_or(|iii| iii_cloud::ctx::IiiPlatform { iii }.is_heard(function, follow))
    }

    fn call<'a>(
        &'a self,
        function: &'a str,
        payload: serde_json::Value,
    ) -> Fut<'a, Res<serde_json::Value>> {
        Box::pin(async move {
            self.calls
                .lock()
                .unwrap()
                .push((function.to_string(), payload.clone()));
            let real = self.engine.lock().unwrap().clone();
            // What a test says of an observer goes before what the engine does.
            let own = self.fns.lock().unwrap().contains_key(function);
            if let Some(iii) = real.filter(|_| match function {
                "engine::functions::info" => true,
                _ if function.starts_with("engine::observers::") => !own,
                _ => function.starts_with("engine::workers::"),
            }) {
                return iii_cloud::ctx::IiiPlatform { iii }
                    .call(function, payload)
                    .await;
            }
            let f = self.fns.lock().unwrap().get(function).cloned();
            match f {
                Some(f) => f(payload),
                // Nothing waits for the person, unless a test says so.
                None if function == "harness::needs-you::list" => {
                    Ok(serde_json::json!({ "items": [] }))
                }
                None => Err(iii_cloud::error::CloudError::new(
                    "ENGINE_CALL_FAILED",
                    format!("{function} is not registered"),
                )),
            }
        })
    }
}

pub struct Harness {
    pub ctx: Arc<Ctx>,
    pub fake: Arc<Fake>,
    pub dir: tempfile::TempDir,
}

impl Harness {
    /// The worker started again, on the records this one wrote.
    pub async fn again(&self) -> Arc<Ctx> {
        let cfg = self.ctx.config().await;
        let store = Arc::new(Store::open(&cfg.data_path()));
        let cell = Arc::new(RwLock::new(cfg));
        let ctx = Ctx::with_tick(
            cell,
            store,
            self.fake.clone(),
            Some(Duration::from_millis(10)),
        );
        *ctx.cred.lock().unwrap() = self.ctx.cred.lock().unwrap().clone();
        ctx
    }
}

impl Harness {
    /// `then`, as the registration of `id` serves this call: what is the person's is asked first.
    pub async fn as_called<T>(
        &self,
        call: Option<iii_sdk::InvocationCtx>,
        id: &str,
        then: impl Future<Output = Result<T, iii_cloud::error::CloudError>>,
    ) -> Result<T, iii_cloud::error::CloudError> {
        use iii_cloud::power::{Caller, persons_call};
        let asked = async {
            persons_call(&self.ctx, id, &Caller::asking(&self.ctx).await).await?;
            then.await
        };
        iii_sdk::scope(call, asked).await
    }
}

/// A context against `cloud_url`, its store in a temp dir, waits of 10 ms. Its `iii` is the test's own, which
/// reports the engine the fixtures' cloud runs: with the machine's, every check of a runner without iii 0.27
/// carries `LOCAL_ENGINE_VERSION`, and the tests pass on one machine and fail on the next.
pub fn harness(cloud_url: &str, fake: Arc<Fake>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let iii = dir.path().join("iii");
    std::fs::write(&iii, "#!/bin/sh\necho 'iii 0.27.0'\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&iii, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A `gh` that is logged in: the checks of a production environment ask, and the machine's is not the test's.
    let gh = dir.path().join("gh");
    std::fs::write(&gh, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = Config {
        cloud_url: cloud_url.into(),
        data_dir: dir.path().join("data").to_string_lossy().into_owned(),
        iii_bin: iii.to_string_lossy().into_owned(),
        gh_bin: gh.to_string_lossy().into_owned(),
        ..Config::default()
    };
    let store = Arc::new(Store::open(&cfg.data_path()));
    // Drawn on a real machine: `ready-<env>-0a1b2` here.
    store.update(|s| s.branch_part = "0a1b2".into());
    let cell = Arc::new(RwLock::new(Arc::new(cfg)));
    let ctx = Ctx::with_tick(cell, store, fake.clone(), Some(Duration::from_millis(10)));
    Harness { ctx, fake, dir }
}

/// A run for a stored check, on the selected environment's workspace.
pub async fn start(ctx: &Arc<Ctx>, check_id: String) -> Res<iii_cloud::types::Run> {
    let sel = iii_cloud::check::selected(ctx)?;
    let until = std::time::Instant::now() + iii_cloud::run::call_wait(ctx);
    iii_cloud::run::start_with(ctx, check_id, sel, None, until).await
}

/// Stop the run going for the selected environment.
pub async fn cancel(ctx: &Arc<Ctx>) -> Res<iii_cloud::types::Run> {
    iii_cloud::run::cancel_run(ctx, None).await
}

/// What a worker start does with earlier runs: record them, then clean what they left.
pub async fn recover(ctx: &Arc<Ctx>) {
    let stale = iii_cloud::run::recover_runs(ctx).await;
    iii_cloud::run::clean_stale(stale).await;
}
