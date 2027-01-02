//! Run Genymobile's scrcpy server (Apache-2.0) on one emulator.
//! Each connection goes through the worker's adb server. Nothing listens here.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use iii_device_control::android::scrcpy::{ADDRESS, Start, VERSION, Video, WRONG_FILE};
use ring::{digest, rand};
use tokio::fs;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::process::Child;
use tokio::sync::Mutex;
use tokio::time::{sleep, timeout};

use super::recovery;
use crate::adb::{Adb, serial};

const LIMIT: usize = 2 * 1024 * 1024;
const TOO_BIG: &str = "scrcpy's server is over 2 MiB";
const FETCH: &str = "could not download scrcpy's server over HTTPS";
const SAVE: &str = "could not save scrcpy's server in the worker's data folder";
const WRONG: &str = "wrong SHA-256 for scrcpy's server";
static DOWNLOAD: Mutex<()> = Mutex::const_new(());

fn check(bytes: &[u8], expected: &str) -> Result<(), String> {
    if bytes.len() > LIMIT {
        return Err(TOO_BIG.into());
    }
    let hash = digest::digest(&digest::SHA256, bytes);
    let mut sum = String::with_capacity(64);
    for byte in hash.as_ref() {
        use std::fmt::Write;
        write!(sum, "{byte:02x}").unwrap();
    }
    if sum != expected {
        return Err(WRONG.into());
    }
    Ok(())
}

async fn download() -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| FETCH)?;
    let mut response = client
        .get(ADDRESS)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| FETCH)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| FETCH)? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err(TOO_BIG.into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn file(root: &Path, expected: &str) -> Result<PathBuf, String> {
    let _turn = DOWNLOAD.lock().await;
    let path = root.join(format!("scrcpy-server-v{VERSION}"));
    match fs::File::open(&path).await {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(LIMIT as u64 + 1)
                .read_to_end(&mut bytes)
                .await
                .map_err(|_| "could not read scrcpy's server")?;
            if let Err(why) = check(&bytes, expected) {
                fs::remove_file(&path)
                    .await
                    .map_err(|_| format!("{why}, could not delete it"))?;
                return Err(format!("{why}, deleted it"));
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let bytes = download().await?;
            check(&bytes, expected)?;
            fs::create_dir_all(root).await.map_err(|_| SAVE)?;
            let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(|_| SAVE)?;
            tmp.write_all(&bytes).map_err(|_| SAVE)?;
            tmp.persist(&path).map_err(|_| SAVE)?;
        }
        Err(_) => return Err("could not open scrcpy's server".into()),
    }
    Ok(path)
}

pub(super) struct Server {
    adb: Adb,
    port: u16,
    start: Start,
    note: Option<PathBuf>,
    child: Option<Child>,
    // Keep the picture open until the hand has lifted its fingers.
    pub video: Option<Video<TcpStream>>,
}

impl Server {
    pub fn new(adb: Adb, port: u16) -> Result<Self, String> {
        let random = rand::generate::<[u8; 4]>(&rand::SystemRandom::new())
            .map_err(|_| "could not name the video socket")?;
        let start = Start::new(u32::from_ne_bytes(random.expose()));
        Ok(Self {
            adb,
            port,
            start,
            note: None,
            child: None,
            video: None,
        })
    }

    pub async fn open(
        &mut self,
        root: &Path,
        udid: &str,
        expected: &str,
    ) -> Result<TcpStream, String> {
        let path = file(root, expected).await?;
        let serial = serial(self.port);
        let remote = self.start.file();
        let adb = &self.adb;
        adb.meet(self.port).await?;
        let note = recovery::note(root, udid);
        recovery::clear(&note, adb, self.port).await?;
        recovery::remember(&note, &self.start).await?;
        self.note = Some(note);
        let pushed = adb
            .command(&["-s", &serial, "push"])
            .arg(path)
            .arg(&remote)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        if !pushed.is_ok_and(|status| status.success()) {
            return Err("could not put scrcpy's server on the emulator".into());
        }
        let sum = super::guard::query(adb, self.port, &format!("sha256sum {remote}")).await?;
        if sum.split_whitespace().next() != Some(expected) {
            return Err(format!("{WRONG} on the emulator"));
        }
        // A terminal gives the server SIGHUP when adb leaves, even if it
        // is still waiting for a connection and cannot see a socket close.
        let child = adb
            .command(&["-s", &serial, "shell", "-tt", &self.start.line()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "could not start scrcpy on the emulator")?;
        self.child = Some(child);
        let socket = self.start.socket();
        let connect = async {
            let picture = connect(adb.port, &serial, &socket).await?;
            self.video = Some(Video::new(picture));
            connect(adb.port, &serial, &socket).await
        };
        let child = self.child.as_mut().ok_or("could not start scrcpy")?;
        tokio::select! {
            biased;
            status = child.wait() => {
                if status.ok().and_then(|s| s.code()) == Some(WRONG_FILE) {
                    Err(format!("{WRONG} on the emulator"))
                } else {
                    Err("scrcpy ended before both connections opened".into())
                }
            }
            result = timeout(Duration::from_secs(2), connect) => {
                result.map_err(|_| "both scrcpy connections must open within two seconds")?
                    .map_err(|_| "adb did not connect to scrcpy".into())
            }
        }
    }

    pub async fn clean(&mut self) {
        self.video = None;
        let Some(note) = self.note.take() else { return };
        if let Some(child) = self.child.as_mut()
            && timeout(Duration::from_millis(500), child.wait())
                .await
                .is_err()
        {
            let _ = child.kill().await;
        }
        let _ = recovery::clear(&note, &self.adb, self.port).await;
    }
}

async fn ask(stream: &mut TcpStream, words: &str) -> io::Result<bool> {
    let request = format!("{:04x}{words}", words.len());
    stream.write_all(request.as_bytes()).await?;
    let mut answer = [0; 4];
    stream.read_exact(&mut answer).await?;
    match &answer {
        b"OKAY" => Ok(true),
        // Discard the connection, including the server's explanation.
        b"FAIL" => Ok(false),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

async fn connect(port: u16, serial: &str, socket: &str) -> io::Result<TcpStream> {
    loop {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
        stream.set_nodelay(true)?;
        if !ask(&mut stream, &format!("host:transport:{serial}")).await? {
            return Err(io::ErrorKind::NotConnected.into());
        }
        if ask(&mut stream, &format!("localabstract:{socket}")).await? {
            return Ok(stream);
        }
        drop(stream);
        sleep(Duration::from_millis(80)).await;
    }
}
