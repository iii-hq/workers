//! A GitHub that is made up, on a port of this computer, and whoever asks.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::relays::{Opened, Relays};
use super::upstream::Upstream;
use super::*;

pub const TOKEN: &str = "ghs_madeUpTokenOfNobody0123456789";
pub const SECRET: &str = "5ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2";

/// What a request to it was.
#[derive(Clone, Debug)]
pub struct Asked {
    /// Its first line and its headers, in small letters.
    pub head: String,
    pub body: Vec<u8>,
}

/// Its own answer to some requests, in place of the good one.
type Instead = Box<dyn Fn(&Asked) -> Option<Vec<u8>> + Send + Sync>;

pub struct GitHub {
    _dir: tempfile::TempDir,
    pub top: PathBuf,
    pub address: String,
    pub asked: Arc<Mutex<Vec<Asked>>>,
    pub instead: Arc<Mutex<Option<Instead>>>,
}

impl GitHub {
    /// It has one private repository, `acme/web`.
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        let source = top.join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("app.txt"), "app\n").unwrap();
        std::fs::write(source.join(".gitattributes"), "*.txt filter=own\n").unwrap();
        let who = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["add", "."],
            [&who[..], &["commit", "-q", "-m", "one"]].concat(),
        ] {
            let done = git(&source, &args, &[]);
            assert!(done.status.success(), "{done:?}");
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let github = Self {
            address: format!("http://{}", listener.local_addr().unwrap()),
            _dir: dir,
            top,
            asked: Arc::default(),
            instead: Arc::default(),
        };
        let (asked, instead) = (github.asked.clone(), github.instead.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (asked, instead) = (asked.clone(), instead.clone());
                let source = source.clone();
                std::thread::spawn(move || {
                    let Some(ask) = read(&stream) else { return };
                    asked.lock().unwrap().push(ask.clone());
                    let other = instead.lock().unwrap().as_ref().and_then(|f| f(&ask));
                    let answer = other.unwrap_or_else(|| good(&source, &ask));
                    let _ = (&stream).write_all(&answer);
                });
            }
        });
        github
    }

    pub fn answers(&self, instead: impl Fn(&Asked) -> Option<Vec<u8>> + Send + Sync + 'static) {
        *self.instead.lock().unwrap() = Some(Box::new(instead));
    }

    /// What it was asked about repositories, and not about who asks.
    pub fn fetches(&self) -> Vec<Asked> {
        let asked = self.asked.lock().unwrap().clone();
        let api = |ask: &Asked| ask.head.starts_with("post /graphql ");
        asked.into_iter().filter(|ask| !api(ask)).collect()
    }

    pub fn relays(&self) -> Relays {
        self.relays_quiet_for(Duration::from_secs(60))
    }

    pub fn relays_quiet_for(&self, silence: Duration) -> Relays {
        Relays::new(Upstream::made_up(&self.address), silence)
    }
}

pub fn hash() -> [u8; 32] {
    Sha256::digest(SECRET).into()
}

pub async fn opened(relays: &Relays) -> Opened {
    let repo = "acme/web".parse().unwrap();
    relays.open(&repo, hash(), TOKEN).await.unwrap()
}

fn read(stream: &TcpStream) -> Option<Asked> {
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let mut from = BufReader::new(stream);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        if from.read_line(&mut head).ok()? == 0 {
            return None;
        }
    }
    let small = head.to_lowercase();
    let mut body = Vec::new();
    if let Some((_, length)) = small.split_once("\r\ncontent-length: ") {
        body.resize(length.split_once("\r\n")?.0.parse().ok()?, 0);
        from.read_exact(&mut body).ok()?;
    } else if small.contains("\r\ntransfer-encoding: chunked") {
        loop {
            let mut size = String::new();
            from.read_line(&mut size).ok()?;
            let size = usize::from_str_radix(size.trim(), 16).ok()?;
            let mut chunk = vec![0; size + 2];
            from.read_exact(&mut chunk).ok()?;
            if size == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..size]);
        }
    }
    // The login is in there as it was sent.
    let first = small.lines().next()?.to_string();
    let rest = head.split_once("\r\n")?.1.lines().map(|line| {
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        format!("{}:{value}\n", name.to_lowercase())
    });
    let head = format!("{first}\n{}", rest.collect::<String>());
    Some(Asked { head, body })
}

pub fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let length = body.len();
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n{headers}\r\n"
    );
    [head.as_bytes(), body].concat()
}

pub fn about(id: u64, full_name: &str) -> Vec<u8> {
    let about = json!({ "data": {
        "viewer": { "login": "octocat" },
        "repository": { "databaseId": id, "nameWithOwner": full_name },
    } });
    response(
        "200 OK",
        "Content-Type: application/json\r\n",
        about.to_string().as_bytes(),
    )
}

pub fn basic() -> String {
    use base64::Engine as _;
    let both = format!("x-access-token:{TOKEN}");
    base64::engine::general_purpose::STANDARD.encode(both)
}

fn good(source: &Path, ask: &Asked) -> Vec<u8> {
    let first = ask.head.lines().next().unwrap();
    let signed_in = |how: &str| ask.head.contains(&format!("\nauthorization: {how}\n"));
    if first == "post /graphql http/1.1" {
        return match signed_in(&format!("Bearer {TOKEN}")) {
            true => about(42, "acme/web"),
            false => response("401 Unauthorized", "", b""),
        };
    }
    if !signed_in(&format!("Basic {}", basic())) {
        return response(
            "401 Unauthorized",
            "WWW-Authenticate: Basic realm=\"x\"\r\n",
            b"",
        );
    }
    let (args, kind, start): (&[&str], _, &[u8]) = match first {
        "get /acme/web.git/info/refs?service=git-upload-pack http/1.1" => (
            &["--http-backend-info-refs"],
            "advertisement",
            b"001e# service=git-upload-pack\n0000",
        ),
        "post /acme/web.git/git-upload-pack http/1.1" => (&[], "result", b""),
        _ => return response("404 Not Found", "", b""),
    };
    let version = ask.head.split_once("\ngit-protocol: ");
    let version = version.map_or("", |(_, rest)| rest.lines().next().unwrap());
    let mut pack = Command::new("git")
        .args(["upload-pack", "--stateless-rpc"])
        .args(args)
        .arg(source)
        .env("GIT_PROTOCOL", version)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    pack.stdin.take().unwrap().write_all(&ask.body).unwrap();
    let packed = pack.wait_with_output().unwrap().stdout;
    let kind = format!("Content-Type: application/x-git-upload-pack-{kind}\r\n");
    response("200 OK", &kind, &[start, &packed].concat())
}

/// Git with no settings but `environment`.
pub fn git(folder: &Path, args: &[&str], environment: &[(String, String)]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(folder)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .envs(environment.iter().map(|(key, value)| (key, value)))
        .output()
        .unwrap()
}

/// The settings `ide` gives Git for a relay at `port`, for its environment.
pub fn way_in(port: u16) -> Vec<(String, String)> {
    let there = format!("http://127.0.0.1:{port}/repository");
    let settings = [
        (
            format!("url.{there}.insteadOf"),
            "https://github.com/acme/web".into(),
        ),
        (
            format!("http.{there}.extraHeader"),
            format!("X-Iii-Relay: {SECRET}"),
        ),
        (format!("http.{there}.proxy"), String::new()),
        ("http.followRedirects".into(), "false".into()),
        ("credential.helper".into(), String::new()),
    ];
    let mut environment = vec![
        ("GIT_ALLOW_PROTOCOL".into(), "http".into()),
        ("GIT_CONFIG_COUNT".into(), settings.len().to_string()),
    ];
    for (n, (key, value)) in settings.into_iter().enumerate() {
        environment.push((format!("GIT_CONFIG_KEY_{n}"), key));
        environment.push((format!("GIT_CONFIG_VALUE_{n}"), value));
    }
    environment
}

/// [`git`] off the async threads.
pub async fn fetch(folder: &Path, args: &[&str], environment: Vec<(String, String)>) -> Output {
    let folder = folder.to_path_buf();
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let run = move || {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        git(&folder, &args, &environment)
    };
    tokio::task::spawn_blocking(run).await.unwrap()
}

pub fn printed(output: &Output) -> String {
    let (out, err) = (&output.stdout, &output.stderr);
    format!(
        "{}{}",
        String::from_utf8_lossy(out),
        String::from_utf8_lossy(err)
    )
}

/// Every file below `folder`, as one text.
pub fn all_in(folder: &Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all.push_str(&all_in(&path));
        } else {
            let bytes = std::fs::read(&path).unwrap_or_default();
            all.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    all
}

/// The bytes of a request as they are, and all of what comes back.
pub async fn raw(port: u16, request: &[u8]) -> String {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    // It can be refused before all of it was sent.
    let _ = stream.write_all(request).await;
    let mut answer = Vec::new();
    let read = stream.read_to_end(&mut answer);
    let _ = tokio::time::timeout(Duration::from_secs(40), read)
        .await
        .unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

/// A request that comes in, up to `more` headers of its own.
pub fn request(port: u16, line: &str, more: &str) -> String {
    format!("{line} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Iii-Relay: {SECRET}\r\n{more}\r\n")
}

pub fn status(answer: &str) -> &str {
    answer.split(' ').nth(1).unwrap_or(answer)
}

/// Neither GitHub's login nor what opens the relay.
pub fn is_clean(text: &str) -> bool {
    ![TOKEN, &basic(), SECRET]
        .iter()
        .any(|secret| text.contains(secret))
}
