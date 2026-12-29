//! An engine of the tests' own, and a console in front of it.

use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::{accept_hdr_async, connect_async};

pub struct Engine(Child);

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// An engine of this test's own, and its port.
pub async fn engine(dir: &std::path::Path) -> Option<(Engine, u16)> {
    let Ok(iii) = which::which("iii") else {
        assert!(
            std::env::var_os("BROWSER_TEST_REQUIRE_ENGINE").is_none_or(|v| v.is_empty()),
            "BROWSER_TEST_REQUIRE_ENGINE is set but `iii` is missing"
        );
        eprintln!("skipping: `iii` not available");
        return None;
    };
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let config = dir.join("engine.yaml");
    let text = format!(
        "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
    );
    std::fs::write(&config, text).unwrap();
    let engine = Command::new(iii)
        .arg("--config")
        .arg(&config)
        .arg("--no-update-check")
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let engine = Engine(engine);
    timeout(Duration::from_secs(20), async {
        while TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the engine started");
    Some((engine, port))
}

/// The console's two paths: `/ws` is its worker socket, and what is below `/ws`
/// is the engine's own path. As the real one it puts who connects into its own
/// namespace.
pub struct Paths {
    pub port: u16,
    /// How many of the engine's answers about a name don't arrive.
    pub lost: AtomicUsize,
    namespace: Option<&'static str>,
    cut: Notify,
}

impl Paths {
    pub async fn before(engine: u16, namespace: Option<&'static str>) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let paths = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            lost: AtomicUsize::new(0),
            namespace,
            cut: Notify::new(),
        });
        let all = Arc::clone(&paths);
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let paths = Arc::clone(&all);
                tokio::spawn(async move { paths.carry(client, engine).await });
            }
        });
        paths
    }

    /// Every connection breaks off.
    pub fn cut(&self) {
        self.cut.notify_waiters();
    }

    async fn carry(&self, client: TcpStream, engine: u16) {
        let mut path = String::new();
        #[allow(clippy::result_large_err)] // The library's own signature.
        let look = |request: &Request, answer: Response| -> Result<Response, ErrorResponse> {
            path = request.uri().to_string();
            Ok(answer)
        };
        let Ok(mut client) = accept_hdr_async(client, look).await else {
            return;
        };
        let path = path.strip_prefix("/ws").expect("a path of the console");
        let engine = format!("ws://127.0.0.1:{engine}{path}");
        let (mut engine, _) = connect_async(engine).await.unwrap();
        loop {
            // Without the one, the other ends too.
            let sent = tokio::select! {
                () = self.cut.notified() => return,
                message = client.next() => match message {
                    Some(Ok(message)) => engine.send(self.stamped(message)).await,
                    _ => return,
                },
                message = engine.next() => match message {
                    Some(Ok(message)) if self.loses(&message) => continue,
                    Some(Ok(message)) => client.send(message).await,
                    _ => return,
                },
            };
            if sent.is_err() {
                return;
            }
        }
    }

    fn stamped(&self, message: Message) -> Message {
        let Some(namespace) = self.namespace else {
            return message;
        };
        let read = message.to_text().ok().map(serde_json::from_str::<Value>);
        match read {
            Some(Ok(mut call)) if call["function_id"] == "engine::workers::register" => {
                call["data"]["namespace"] = json!(namespace);
                Message::text(call.to_string())
            }
            _ => message,
        }
    }

    fn loses(&self, message: &Message) -> bool {
        let of_a_name = message.to_text().is_ok_and(|text| {
            text.contains("\"invocationresult\"") && text.contains("engine::workers::info")
        });
        let one_less = |lost: usize| lost.checked_sub(1);
        of_a_name
            && self
                .lost
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, one_less)
                .is_ok()
    }
}

pub fn connect(engine: u16, name: &str, namespace: Option<&str>) -> IIIClient {
    register_worker(
        &format!("ws://127.0.0.1:{engine}"),
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_string(),
                ..WorkerMetadata::default()
            }),
            namespace: namespace.map(str::to_string),
            ..InitOptions::default()
        },
    )
}
