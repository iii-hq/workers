//! What the tests of the Rust worker use of it, over the worker in iii: `boot::start` starts the built program
//! (`III_CRON_BIN`, `../../build/cron` by default) on the engine the tests use.

pub use real::{definition, manage};

pub mod boot {
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use iii_sdk::{CallRequest, IIIClient};
    use serde_json::{Value, json};

    pub use real::boot::refused;

    pub fn bin() -> String {
        std::env::var("III_CRON_BIN")
            .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/cron").into())
    }

    /// What the tests ask of the Rust worker's scheduler, from what the one in iii lists.
    pub struct Scheduler(Arc<IIIClient>);
    impl Scheduler {
        async fn observers(&self) -> Vec<Value> {
            let request = CallRequest {
                timeout_ms: Some(5000),
                ..CallRequest::new("cron::schedules::list", json!({}))
            };
            let all: Value = self.0.call(request).await.unwrap_or_default();
            all["schedules"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["origin"] != "saved")
                .cloned()
                .collect()
        }
        pub async fn job_count(&self) -> usize {
            let all = self.observers().await;
            all.iter()
                .map(|s| s["expression"].to_string())
                .collect::<std::collections::HashSet<_>>()
                .len()
        }
        pub async fn retains(&self, id: &str) -> bool {
            self.observers().await.iter().any(|s| s["id"] == id)
        }
    }
    pub struct BootHandle {
        pub scheduler: Scheduler,
        process: Mutex<Child>,
    }
    /// A connection that the tests made for the worker itself: the program takes its name.
    pub fn start(iii: Arc<IIIClient>) -> BootHandle {
        let url = std::env::var("III_ENGINE_WS_URL")
            .or_else(|_| std::env::var("III_URL"))
            .unwrap_or_else(|_| "ws://127.0.0.1:49134".into());
        let process = Command::new(bin())
            .env("III_URL", &url)
            .stdin(Stdio::null())
            .spawn()
            .expect("the built worker starts");
        // The Rust worker's functions are there when this returns; those of a program only once it has connected, its
        // screens last.
        std::thread::spawn(move || {
            let run = tokio::runtime::Runtime::new().expect("a runtime");
            run.block_on(async {
                let own = iii_sdk::register_worker(
                    &url,
                    iii_sdk::InitOptions {
                        metadata: Some(iii_sdk::runtime::WorkerMetadata {
                            name: "cron-tests-wait".into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                );
                for _ in 0..500 {
                    let request = CallRequest {
                        timeout_ms: Some(1000),
                        ..CallRequest::new(
                            "engine::functions::info",
                            json!({"function_id": "cron::native-ui"}),
                        )
                    };
                    if own.call(request).await.is_ok() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                own.shutdown_async().await;
            });
        })
        .join()
        .expect("the worker answers");
        BootHandle {
            scheduler: Scheduler(iii),
            process: Mutex::new(process),
        }
    }
    impl BootHandle {
        pub async fn shutdown(&self) {
            let mut process = self.process.lock().unwrap();
            let _ = Command::new("kill").arg(process.id().to_string()).status();
            for _ in 0..500 {
                if process.try_wait().is_ok_and(|s| s.is_some()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = process.kill();
            let _ = process.wait();
        }
    }
    impl Drop for BootHandle {
        fn drop(&mut self) {
            if let Ok(process) = self.process.get_mut() {
                let _ = process.kill();
                let _ = process.wait();
            }
        }
    }
}
