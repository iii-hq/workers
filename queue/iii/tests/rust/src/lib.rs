//! What the tests of the Rust worker use of it, over the worker in iii: `boot::start` starts the built program
//! (`III_QUEUE_IN_III`, `../../build/queue` by default) on the engine and in the namespace of the client, with a
//! configuration entry of its own, and what the handle shows is asked from that program.

pub use real::{adapters, config, functions, on_message, overview, store, subscriber_config};
pub mod adapter {
    pub use real::adapter::*;
}

pub mod subscribers {
    use std::sync::Arc;

    use iii_sdk::IIIClient;
    pub use real::subscribers::{
        EngineChanges, EngineEvents, Invoker, RegisteredSubscriber, Subscriber,
    };
    use serde_json::json;

    pub struct Subscribers(pub(crate) Arc<IIIClient>);
    impl Subscribers {
        /// Who observes `queue::on-message` of this worker, as the engine lists them.
        pub async fn registrations(&self) -> Vec<RegisteredSubscriber> {
            let own = self.0.namespace().unwrap_or_else(|| "default".into());
            let all =
                crate::boot::call(&self.0, "engine::observers::list", json!({}), "default").await;
            let all = all.map(|a| a["observers"].as_array().cloned().unwrap_or_default());
            all.unwrap_or_default()
                .into_iter()
                .filter(|o| {
                    o["function_id"] == "queue::on-message" && o["namespace"] == own.as_str()
                })
                .filter(|o| o["state"] == "active")
                .filter_map(|o| {
                    Some(RegisteredSubscriber {
                        id: o["id"].as_str()?.into(),
                        spec: serde_json::from_value(o["args"].clone()).ok()?,
                        target: o["target"]["function_id"].as_str().map(Into::into),
                    })
                })
                .collect()
        }
    }
}

pub mod boot {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use iii_sdk::{CallRequest, IIIClient};
    use real::adapter::{Found, QueueAdapter, SwappableAdapter, TopicInfo};
    use real::store::TopicStats;
    use real::{
        config::QueueConfig, subscriber_config::SubscriberQueueConfig, subscribers::Subscriber,
    };
    use serde_json::{Value, json};
    use tokio::process::{Child, Command};

    use crate::subscribers::Subscribers;

    pub(crate) async fn call(
        iii: &IIIClient,
        id: &str,
        payload: Value,
        namespace: &str,
    ) -> anyhow::Result<Value> {
        let request = CallRequest {
            function_id: id.into(),
            payload,
            action: None,
            timeout_ms: Some(5000),
        };
        Ok(iii.call(request.namespace(namespace)).await?)
    }

    /// The queues of the program, by its functions.
    struct Asked(Arc<IIIClient>);
    impl Asked {
        async fn ask(&self, id: &str, payload: Value) -> anyhow::Result<Value> {
            call(
                &self.0,
                id,
                payload,
                &self.0.namespace().unwrap_or_else(|| "default".into()),
            )
            .await
        }
    }
    #[async_trait]
    impl QueueAdapter for Asked {
        async fn enqueue(
            &self,
            _: &str,
            _: Value,
            _: Option<String>,
            _: Option<String>,
        ) -> anyhow::Result<()> {
            anyhow::bail!("the program does this itself")
        }
        async fn subscribe(
            &self,
            _: &str,
            _: &str,
            _: Subscriber,
            _: Option<SubscriberQueueConfig>,
        ) {
        }
        async fn unsubscribe(&self, _: &str, _: &str, _: Duration) {}
        async fn redrive_dlq(&self, _: &str) -> anyhow::Result<u64> {
            anyhow::bail!("the program does this itself")
        }
        async fn redrive_dlq_message(&self, _: &str, _: &str) -> anyhow::Result<bool> {
            anyhow::bail!("the program does this itself")
        }
        async fn discard_dlq_message(&self, _: &str, _: &str) -> anyhow::Result<bool> {
            anyhow::bail!("the program does this itself")
        }
        async fn redrive_dlq_messages(
            &self,
            _: &str,
            _: &[String],
            _: Duration,
        ) -> anyhow::Result<Found<String>> {
            anyhow::bail!("the program does this itself")
        }
        async fn discard_dlq_messages(
            &self,
            _: &str,
            _: &[String],
            _: Duration,
        ) -> anyhow::Result<Found<String>> {
            anyhow::bail!("the program does this itself")
        }
        async fn dlq_find(
            &self,
            _: &str,
            _: &[String],
            _: Duration,
        ) -> anyhow::Result<Found<Value>> {
            anyhow::bail!("the program does this itself")
        }
        async fn dlq_count(&self, topic: &str) -> anyhow::Result<u64> {
            Ok(self.stats(topic).await?["dlq_depth"].as_u64().unwrap_or(0))
        }
        async fn list_topics(&self) -> anyhow::Result<Vec<TopicInfo>> {
            let all = self
                .ask(real::functions::LIST_TOPICS_FN_ID, json!({}))
                .await?;
            let all = all.as_array().cloned().unwrap_or_default();
            Ok(all
                .iter()
                .map(|t| TopicInfo {
                    name: t["name"].as_str().unwrap_or("").into(),
                    depth: 0,
                })
                .collect())
        }
        async fn topic_stats(&self, topic: &str) -> anyhow::Result<TopicStats> {
            let s = self.stats(topic).await?;
            let n = |k: &str| s[k].as_u64().unwrap_or(0);
            Ok(TopicStats {
                depth: n("depth"),
                dlq_depth: n("dlq_depth"),
                delivered: n("delivered"),
                failed: n("failed"),
                ..Default::default()
            })
        }
        async fn dlq_peek(
            &self,
            topic: &str,
            offset: u64,
            limit: u64,
        ) -> anyhow::Result<Vec<Value>> {
            let asked = json!({ "topic": topic, "offset": offset, "limit": limit });
            let all = self.ask(real::functions::DLQ_MESSAGES_FN_ID, asked).await?;
            Ok(all.as_array().cloned().unwrap_or_default())
        }
        async fn shutdown(&self) {}
    }
    impl Asked {
        async fn stats(&self, topic: &str) -> anyhow::Result<Value> {
            self.ask(
                real::functions::TOPIC_STATS_FN_ID,
                json!({ "topic": topic }),
            )
            .await
        }
    }

    pub struct BootHandle {
        pub adapter: Arc<SwappableAdapter>,
        pub subscribers: Subscribers,
        process: Child,
    }

    pub async fn start(iii: Arc<IIIClient>, config: QueueConfig) -> anyhow::Result<BootHandle> {
        let bin = std::env::var("III_QUEUE_IN_III")
            .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/queue").into());
        let entry = format!("queue-{}", uuid::Uuid::new_v4());
        // JSON is YAML too.
        let mut value = serde_json::to_value(&config)?;
        if let Value::Object(v) = &mut value {
            v.retain(|_, v| !v.is_null())
        }
        let seed = std::env::temp_dir().join(format!("{entry}.yaml"));
        std::fs::write(&seed, value.to_string())?;
        let namespace = iii.namespace().unwrap_or_else(|| "default".into());
        let mut command = std::process::Command::new(bin);
        command.arg("--config").arg(&seed).stdin(Stdio::null());
        command
            .env("III_URL", iii.address())
            .env("III_CONFIG_NAME", &entry)
            .env("III_NAMESPACE", &namespace);
        // It ends with the test.
        // SAFETY: between fork and exec it makes only this one system call.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            })
        };
        let mut process = Command::from(command).kill_on_drop(true).spawn()?;
        let mut up = false;
        for _ in 0..500 {
            if let Some(status) = process.try_wait()? {
                anyhow::bail!("the worker ended: {status}")
            }
            up = call(
                &iii,
                real::functions::LIST_TOPICS_FN_ID,
                json!({}),
                &namespace,
            )
            .await
            .is_ok();
            if up {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let _ = std::fs::remove_file(&seed);
        anyhow::ensure!(up, "the worker does not answer");
        let adapter = Arc::new(SwappableAdapter::new(
            Arc::new(Asked(iii.clone())),
            "builtin",
        ));
        Ok(BootHandle {
            adapter,
            subscribers: Subscribers(iii),
            process,
        })
    }

    impl BootHandle {
        pub async fn shutdown(mut self) {
            if let Some(pid) = self.process.id() {
                let _ = Command::new("kill").arg(pid.to_string()).status().await;
                let _ = self.process.wait().await;
            }
        }
    }
}
