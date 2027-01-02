//! Workers in iii in a namespace of their own, for one client of a test.
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker, runtime::WorkerMetadata};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

/// The calls of all tests run here, so that a test can wait for one on any runtime.
fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| Runtime::new().unwrap())
}

/// Starts the built program of a worker. It ends with this process.
pub fn start(
    worker: &str,
    engine: &str,
    namespace: &str,
    env: &[(&str, String)],
    args: &[String],
) -> Child {
    let program = format!(
        "{}/../../../../../{worker}/iii/build/{worker}",
        env!("CARGO_MANIFEST_DIR")
    );
    // Settings that no other test has, as all of them have one configuration worker.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let settings = format!(
        "{worker}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    );
    let mut command = Command::new(&program);
    command.env("III_CONFIG_NAME", settings);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .env("III_URL", engine)
        .env("III_NAMESPACE", namespace);
    command.envs(env.iter().map(|(k, v)| (*k, v))).args(args);
    // SAFETY: between fork and exec it makes only this one system call.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        })
    };
    command.spawn().unwrap_or_else(|e| panic!("{program}: {e}"))
}

pub struct Mesh {
    engine: String,
    pub namespace: String,
    pub client: IIIClient,
    processes: Vec<Child>,
}
impl Drop for Mesh {
    fn drop(&mut self) {
        for p in &mut self.processes {
            let _ = p.kill();
            let _ = p.wait();
        }
    }
}
impl Mesh {
    /// With `judge-base`, which has to answer before it returns.
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let engine = std::env::var("III_ENGINE_WS_URL").expect("III_ENGINE_WS_URL names an engine");
        let namespace = format!(
            "judges-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        let client = connect(&engine, &namespace);
        let processes = ["judge-base"]
            .map(|w| start(w, &engine, &namespace, &[], &[]))
            .into();
        let mesh = Self {
            engine,
            namespace,
            client,
            processes,
        };
        mesh.wait_for(
            "judge-base::cancel",
            json!({"judge": "x", "caller": "x", "request_id": "x"}),
        );
        mesh
    }
    /// Another worker of the same namespace, with its own settings, once its `function` answers.
    pub fn worker(
        &self,
        worker: &str,
        env: &[(&str, String)],
        args: &[String],
        function: &str,
    ) -> Child {
        let p = start(worker, &self.engine, &self.namespace, env, args);
        self.wait_for(function, json!({}));
        p
    }
    pub fn connect(&self) -> IIIClient {
        connect(&self.engine, &self.namespace)
    }
    fn wait_for(&self, function: &str, payload: Value) {
        for _ in 0..500 {
            if call_now(&self.client, function, payload.clone()).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{function} does not answer");
    }
}
fn connect(engine: &str, namespace: &str) -> IIIClient {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let metadata = WorkerMetadata {
        name: format!(
            "test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ),
        ..WorkerMetadata::default()
    };
    register_worker(
        engine,
        InitOptions {
            namespace: Some(namespace.into()),
            metadata: Some(metadata),
            ..InitOptions::default()
        },
    )
}
fn request(function: &str, payload: Value) -> CallRequest {
    CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(310_000),
    }
}
/// Waits on a thread of its own, as the test may be in a runtime.
pub fn call_now(client: &IIIClient, function: &str, payload: Value) -> Result<Value, String> {
    let (client, request) = (client.clone(), request(function, payload));
    std::thread::spawn(move || {
        runtime()
            .block_on(client.call(request))
            .map_err(|e| e.to_string())
    })
    .join()
    .unwrap()
}
/// Starts the judge in the place of this client, which gives its name to it, with the workers that it needs.
pub fn replace(client: &IIIClient, judge: &str, env: &[(&str, String)]) {
    let (client, engine) = (client.clone(), client.address().to_string());
    std::thread::spawn(move || runtime().block_on(client.shutdown_async()))
        .join()
        .unwrap();
    for (worker, env) in [("judge-base", &[][..]), (judge, env)] {
        start(worker, &engine, "default", env, &[]);
    }
}
pub async fn call(client: &IIIClient, function: &str, payload: Value) -> Value {
    let (client, request, name) = (
        client.clone(),
        request(function, payload),
        function.to_string(),
    );
    runtime()
        .spawn(async move { client.call(request).await })
        .await
        .unwrap()
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}
