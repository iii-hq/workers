use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, ObserverHandle, RegisterFunction, Source,
    errors::Error, register_worker,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

const STACK: &[(&str, &str)] = &[
    ("state", "state::get"),
    ("queue", "queue::define"),
    ("cron", "cron::on-tick"),
    ("session-manager", "session::messages"),
    ("context-manager", "context::assemble"),
    ("approval-gate", "approval::gate"),
    ("harness", "harness::send"),
];

fn binary(name: &str) -> Result<PathBuf> {
    let key = format!("III_{}_BIN", name.to_uppercase().replace('-', "_"));
    let path = env::var_os(&key)
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("III_WORKERS_DIR")
                .map(|dir| PathBuf::from(dir).join(if name == "engine" { "iii" } else { name }))
        })
        .with_context(|| format!("missing {name}: set {key} or III_WORKERS_DIR"))?;
    ensure!(
        path.is_file(),
        "missing {name}: check {key} ({})",
        path.display()
    );
    Ok(path.canonicalize()?)
}

#[derive(Default)]
struct Children(Vec<(String, Child)>);

impl Drop for Children {
    fn drop(&mut self) {
        for (_, child) in self.0.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Children {
    fn launch(&mut self, name: &str, cmd: &mut Command, dir: &Path, url: &str) -> Result<()> {
        let child = cmd
            .current_dir(dir)
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .env("HOME", dir)
            .env("TMPDIR", dir)
            .env("III_URL", url)
            .env("III_ENGINE_WS_URL", url)
            .env("AGENT_CONTRACT_DIR", dir)
            .stdin(Stdio::null())
            .stdout(File::create(dir.join(format!("{name}.out")))?)
            .stderr(File::create(dir.join(format!("{name}.err")))?)
            .spawn()
            .with_context(|| format!("could not start {name}"))?;
        self.0.push((name.into(), child));
        Ok(())
    }

    fn alive(&mut self) -> Result<()> {
        for (name, child) in &mut self.0 {
            if let Some(status) = child.try_wait()? {
                bail!("{name} exited early ({status}). Check its command and settings.")
            }
        }
        Ok(())
    }
}

pub struct Stack {
    pub client: IIIClient,
    children: Children,
    pub dir: TempDir,
    ends: Arc<Mutex<Vec<Value>>>,
    observers: Vec<ObserverHandle>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.observers.clear();
        self.client.shutdown();
    }
}

pub async fn call(client: &IIIClient, id: &str, payload: Value) -> Result<Value> {
    client
        .call(CallRequest {
            function_id: id.to_owned(),
            payload,
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .with_context(|| format!("{id} did not answer successfully"))
}

impl Stack {
    pub async fn start(worker: &str, settings: Option<&Value>) -> Result<Self> {
        let engine = binary("engine")?;
        let workers = STACK
            .iter()
            .map(|&(name, ready)| Ok((name, ready, binary(name)?)))
            .collect::<Result<Vec<_>>>()?;
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let url = format!("ws://127.0.0.1:{port}");
        let config = json!({"workers":[
            {"name":"iii-worker-manager","config":{"host":"127.0.0.1","port":port}},
            {"name":"configuration","config":{"adapter":{"name":"fs","config":{"directory":root.join("configuration")}}}}
        ]});
        fs::write(root.join("engine.yaml"), config.to_string())?;
        let mut children = Children::default();
        children.launch(
            "engine",
            Command::new(engine).args(["--no-update-check", "--config", "engine.yaml"]),
            root,
            &url,
        )?;
        let opts = InitOptions {
            metadata: Some(iii_sdk::runtime::WorkerMetadata {
                name: "agent-contract".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut stack = Self {
            client: register_worker(&url, opts),
            children,
            dir,
            ends: Default::default(),
            observers: vec![],
        };
        stack.wait("engine", "configuration::get").await?;
        for (name, ready, path) in workers {
            let root = stack.dir.path();
            let mut cmd = Command::new(path);
            let seed = match name {
                "state" => Some(
                    json!({"adapter":{"name":"kv","config":{"store_method":"file_based","file_path":root.join("state")}}}),
                ),
                "session-manager" => Some(
                    json!({"adapter":{"name":"fs","config":{"data_dir":root.join("sessions")}}}),
                ),
                "context-manager" => Some(json!({"lease_dir":root.join("leases")})),
                "harness" => Some(json!({"default_filesystem_root":"off"})),
                _ => None,
            };
            if let Some(seed) = seed {
                let file = root.join(format!("{name}.yaml"));
                fs::write(&file, seed.to_string())?;
                cmd.arg("--config").arg(file);
            }
            stack.children.launch(name, &mut cmd, root, &url)?;
            stack.wait(name, ready).await?;
        }
        stack.listen().await?;
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(format!("exec {worker}"));
        stack
            .children
            .launch("worker under test", &mut cmd, stack.dir.path(), &url)?;
        if let Some(settings) = settings {
            let id = settings["id"].as_str().context("settings needs an id")?;
            timeout(Duration::from_secs(20), async {
                loop {
                    stack.children.alive()?;
                    if call(&stack.client, "configuration::get", json!({"id":id}))
                        .await
                        .is_ok_and(|v| v.get("value").is_some())
                    {
                        break;
                    }
                    sleep(Duration::from_millis(100)).await;
                }
                call(&stack.client, "configuration::set", settings.clone()).await
            })
            .await
            .context("worker did not register its settings")??;
        }
        Ok(stack)
    }

    pub async fn functions(&mut self) -> Result<BTreeSet<String>> {
        self.children.alive()?;
        let v = call(
            &self.client,
            "engine::functions::list",
            json!({"include_internal":true}),
        )
        .await?;
        Ok(v["functions"]
            .as_array()
            .context("no function list")?
            .iter()
            .filter_map(|row| row["function_id"].as_str().map(str::to_owned))
            .collect())
    }

    async fn wait(&mut self, name: &str, ready: &str) -> Result<()> {
        timeout(Duration::from_secs(25), async {
            loop {
                self.children.alive()?;
                if self.functions().await.is_ok_and(|ids| ids.contains(ready)) {
                    return Ok(());
                }
                sleep(Duration::from_millis(80)).await;
            }
        })
        .await
        .with_context(|| format!("{name} did not register {ready}"))?
    }

    async fn listen(&mut self) -> Result<()> {
        let ends = self.ends.clone();
        self.client.register_function(
            "contract::end",
            RegisterFunction::new_async(move |event: Value| {
                ends.lock().unwrap().push(event["input"].clone());
                async { Ok::<_, Error>(json!({})) }
            }),
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        self.client.register_function(
            "contract::ready",
            RegisterFunction::new_async(move |_: Value| {
                let _ = tx.send(());
                async { Ok::<_, Error>(json!({})) }
            }),
        );
        for (event, target) in [
            ("harness::on-turn-completed", "contract::end"),
            ("harness::on-ready", "contract::ready"),
        ] {
            self.observers.push(
                self.client
                    .observe(Source::function(event).capture([Capture::Input]), target),
            );
        }
        timeout(Duration::from_secs(30), rx.recv())
            .await
            .context("harness did not signal readiness")?
            .context("ready observer closed")?;
        Ok(())
    }

    pub fn ends(&self, session: &str) -> Vec<Value> {
        self.ends
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["session_id"] == session)
            .cloned()
            .collect()
    }
}
