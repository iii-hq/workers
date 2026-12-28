//! Repositories to clone, from folders and a server of this computer.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::Value;

use super::clones::Clones;
use super::event::Feed;
use super::guard::{Through, set_person};
use super::relay::Calls;
use super::status::{CloneRequest, CloneStatus, StatusRequest};
use crate::config::ShellConfig;
pub use crate::worktree::testing::{commit, sh, write};

/// No other worker is there.
struct Nobody;

#[async_trait::async_trait]
impl Calls for Nobody {
    async fn call(&self, function: &str, _: Value, _: Duration) -> Result<Value, Error> {
        Err(remote("function_not_found", function))
    }
}

pub fn nobody() -> Arc<dyn Calls> {
    Arc::new(Nobody)
}

pub fn remote(code: &str, message: &str) -> Error {
    Error::Remote {
        code: code.into(),
        message: message.into(),
        stacktrace: None,
    }
}

/// What every test clones. Nothing is there: git gets there another way.
pub const URL: &str = "https://git.test/acme/web";

pub struct World {
    _dir: tempfile::TempDir,
    pub top: PathBuf,
    /// The repository behind [`URL`], with one commit.
    pub source: PathBuf,
    /// Where repositories go.
    pub projects: PathBuf,
    /// The worker's own folder, and its notes in there.
    pub data: PathBuf,
    pub notes: PathBuf,
    pub clones: Clones,
}

pub fn world() -> World {
    world_with(nobody())
}

pub fn world_with(calls: Arc<dyn Calls>) -> World {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let [source, projects, data] = ["source", "projects", "data"].map(|name| top.join(name));
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&projects).unwrap();
    sh(&source, &["init", "-q", "-b", "main"]);
    commit(&source, "base.txt", "base");
    World {
        clones: Clones::new(data.clone(), Feed::new(None), calls),
        _dir: dir,
        top,
        source,
        projects,
        notes: data.join("clones"),
        data,
    }
}

pub fn cfg() -> ShellConfig {
    let mut cfg = ShellConfig::default();
    cfg.fs.allow_unjailed = true;
    // Nobody knows how full the disk is a test runs on.
    cfg.worktrees.keep_free_mb = 0;
    cfg
}

impl World {
    pub fn person(&self, settings: &str) {
        let file = self.top.join("person");
        std::fs::write(&file, settings).unwrap();
        set_person(file);
    }

    pub fn ask(&self, name: &str) -> CloneRequest {
        CloneRequest {
            url: URL.into(),
            path: self.projects.join(name).to_string_lossy().into_owned(),
            key: None,
            older_files_later: false,
        }
    }

    /// From the folder: a way that is open in tests only.
    pub fn near(&self) -> Option<Through> {
        folder(&self.source)
    }

    pub async fn start(&self, name: &str) -> String {
        let started = self
            .clones
            .start_through(self.ask(name), Arc::new(cfg()), self.near());
        started.await.unwrap().clone.id
    }

    pub fn status(&self, id: &str) -> CloneStatus {
        status(&self.clones, id)
    }

    /// Waits for it to end.
    pub async fn ended(&self, id: &str) -> CloneStatus {
        self.until(id, |status| status.ended_at.is_some()).await
    }

    pub async fn until(&self, id: &str, is: impl Fn(&CloneStatus) -> bool) -> CloneStatus {
        let wait = async {
            while !is(&self.status(id)) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let limit = Duration::from_secs(60);
        if tokio::time::timeout(limit, wait).await.is_err() {
            panic!("{:?}", self.status(id));
        }
        self.status(id)
    }

    /// What is in the folder repositories go to.
    pub fn in_projects(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.projects).unwrap().flatten();
        let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
        let mut names: Vec<String> = names.collect();
        names.sort();
        names
    }
}

pub fn status(clones: &Clones, id: &str) -> CloneStatus {
    let one = StatusRequest {
        id: Some(id.into()),
    };
    clones.status(&one).unwrap().clones.remove(0)
}

pub fn folder(repository: &Path) -> Option<Through> {
    Some(Through {
        address: format!("file://{}", repository.display()),
        header: String::new(),
        transport: "file",
    })
}

/// A server on a port of its own, until the tests end. `answer` gets the head
/// of a request; `None` never answers it.
pub fn serve(answer: impl Fn(&str) -> Option<Vec<u8>> + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut left_waiting: Vec<TcpStream> = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let (mut head, mut byte) = (Vec::new(), [0]);
            while !head.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                head.push(byte[0]);
            }
            match answer(&String::from_utf8_lossy(&head)) {
                Some(bytes) => drop(stream.write_all(&bytes)),
                None => left_waiting.push(stream),
            }
        }
    });
    address
}

/// One that lets git wait for ever.
pub fn silent() -> Option<Through> {
    Through::relay(&format!("{}/r/web", serve(|_| None)), "X-Relay: s3cret")
}

pub fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let length = body.len();
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n{headers}\r\n"
    );
    [head.as_bytes(), body].concat()
}
