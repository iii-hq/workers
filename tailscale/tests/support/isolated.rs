use std::collections::BTreeSet;
use std::fs::{self, File};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

// Keep parallel tests from picking the same port between bind and engine startup.
pub fn listener() -> TcpListener {
    static PORTS: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        if !matches!(port, 49134 | 3113) && PORTS.lock().unwrap().insert(port) {
            return listener;
        }
    }
}

pub struct Process(pub Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Project {
    pub folder: PathBuf,
    pub url: String,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

impl Project {
    pub fn new(port: u16) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("tailscale-{}-{port}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let project = Self {
            folder,
            url: format!("ws://127.0.0.1:{port}"),
        };
        for part in ["home", "project", "bin"] {
            fs::create_dir(project.folder.join(part)).unwrap();
        }
        project
    }

    pub fn spawn(&self, name: &str, command: &mut Command, env: &[(&str, &str)]) -> Process {
        let log = File::options()
            .create(true)
            .append(true)
            .open(self.folder.join(format!("{name}.log")))
            .unwrap();
        for (setting, _) in std::env::vars_os() {
            let text = setting.to_string_lossy().to_uppercase();
            if text.starts_with("III_") || text.starts_with("XDG_") || text.ends_with("_PROXY") {
                command.env_remove(setting);
            }
        }
        let child = command
            .env("HOME", self.folder.join("home"))
            .env("III_URL", &self.url)
            .env("III_ENGINE_WS_URL", &self.url)
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "false")
            .envs(env.iter().copied())
            .current_dir(self.folder.join("project"))
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap_or_else(|error| panic!("{name} did not start: {error}"));
        Process(child)
    }

    pub fn tailscale(&self, env: &[(&str, &str)]) -> Process {
        self.spawn(
            "tailscale",
            Command::new(env!("CARGO_BIN_EXE_tailscale"))
                .env("PATH", self.folder.join("bin"))
                .args(["--url", &self.url, "--config"])
                .arg(self.folder.join("seed.yaml")),
            env,
        )
    }
}
