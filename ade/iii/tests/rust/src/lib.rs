//! What the tests use of the Rust crate: `server::serve` starts the built program.
//!
//! The tests play the engine that a page talks to, and the program in iii is a worker of that same engine. So it gets an
//! address of its own: what it connects while it starts goes to a real engine (`III_ENGINE_BIN`), and then all goes to the test.

pub mod server {
    use std::net::SocketAddr;
    use std::process::Stdio;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use tokio::net::{TcpListener, TcpStream};
    use tokio::process::Command;
    use tokio::sync::oneshot;

    pub struct AppState(Arc<String>);
    impl AppState {
        pub fn new(engine: Arc<String>, _: Option<()>, _: Option<()>, _: Option<()>) -> Self { AppState(engine) }
    }

    async fn free() -> u16 { TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port() }
    async fn up(port: u16) {
        for _ in 0..600 {
            if TcpStream::connect(("127.0.0.1", port)).await.is_ok() { return }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("nothing listens on {port}");
    }

    pub async fn serve(_port: u16, state: AppState, shutdown: oneshot::Receiver<()>, bound: Option<oneshot::Sender<SocketAddr>>) {
        let dir = std::env::temp_dir().join(format!("ade-served-{}", free().await));
        std::fs::create_dir_all(&dir).unwrap();
        let (real, port) = (free().await, free().await);
        let config = format!("workers:\n  - name: iii-worker-manager\n    config: {{host: 127.0.0.1, port: {real}}}\n  - name: configuration\n    config: {{adapter: {{name: fs, config: {{directory: {}/configuration}}}}}}\n", dir.display());
        std::fs::write(dir.join("engine.yaml"), config).unwrap();
        let engine = std::env::var("III_ENGINE_BIN").expect("III_ENGINE_BIN names an engine");
        let _engine = Command::new(engine).args(["--config", "engine.yaml", "--no-update-check"]).current_dir(&dir)
            .env("III_TELEMETRY_ENABLED", "false").stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        up(real).await;

        let fork = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", fork.local_addr().unwrap());
        let played = state.0.trim_start_matches("ws://").split('/').next().unwrap().to_string();
        let started = Arc::new(AtomicBool::new(false));
        let is_started = started.clone();
        let forks = tokio::spawn(async move {
            while let Ok((mut from, _)) = fork.accept().await {
                let to = if is_started.load(Ordering::SeqCst) { played.clone() } else { format!("127.0.0.1:{real}") };
                tokio::spawn(async move {
                    if let Ok(mut to) = TcpStream::connect(to).await { let _ = tokio::io::copy_bidirectional(&mut from, &mut to).await; }
                });
            }
        });
        // `state.0` may have a path, which the program has to keep.
        let path = state.0.trim_start_matches("ws://").split_once('/').map(|p| format!("/{}", p.1)).unwrap_or_default();
        let _ade = Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../ade")).args(["--url", &format!("{url}{path}"), "--http-port", &port.to_string()])
            .current_dir(&dir).stdout(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        up(port).await;
        started.store(true, Ordering::SeqCst);
        if let Some(bound) = bound { let _ = bound.send(SocketAddr::from(([127, 0, 0, 1], port))); }
        let _ = shutdown.await;
        forks.abort();
        let _ = std::fs::remove_dir_all(dir);
    }
}
