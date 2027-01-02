//! `adb`, through a server of this worker's own.
//!
//! The usual server (port 5037) belongs to Android Studio and whoever else uses
//! it, and it knows every phone this machine was ever paired with. Ours listens
//! elsewhere and is told to look for nothing by itself: no phone on a cable, no
//! paired phone on the network, no emulator somebody else started. An emulator
//! this worker starts reports to it. So a real phone does not exist here, and
//! every call names its emulator.

use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::time::Duration;

use iii_device_control::android::environment;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::process::Command;

use crate::process::PORTS;

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct Adb {
    pub program: PathBuf,
    /// The port of our own server.
    pub port: u16,
}

/// All that adb gets of this worker's own environment. The rest can name another
/// server, a phone or somebody's key, and holds what this worker itself needs
/// for the engine.
const PASSED_ON: [&str; 8] = [
    "PATH",
    "HOME",
    "USER",
    "LANG",
    "TMPDIR",
    "LD_LIBRARY_PATH",
    "ANDROID_USER_HOME",
    "ANDROID_SDK_HOME",
];

/// What an emulator doesn't get of it. It needs more than adb does: a display, a
/// graphics driver, whatever a machine has set for them.
pub fn is_kept_back(name: &str) -> bool {
    let elsewhere = [
        "ANDROID_SERIAL",
        "ADB_SERVER_SOCKET",
        "ANDROID_ADB_SERVER_ADDRESS",
        "ADBHOST",
    ];
    let secret = ["TOKEN", "SECRET", "PASSWORD", "_KEY"];
    elsewhere.contains(&name)
        || name.starts_with("III_")
        || secret.iter().any(|word| name.contains(word))
}

/// Why the emulator's console didn't do something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It said no, and why.
    No(String),
    /// It gave no answer: what it did isn't known.
    Silent(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::No(why) | Self::Silent(why)) = self;
        f.write_str(why)
    }
}

pub const GONE: &str = "the emulator is not running any more";

/// An emulator by the console port this worker gave it.
pub fn serial(port: u16) -> String {
    format!("emulator-{port}")
}

impl Adb {
    /// A call for our server. Any of them may be the one that starts it, so
    /// each says all of it, and none carries a serial from outside.
    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        let own = std::env::vars_os()
            .filter(|(name, _)| name.to_str().is_some_and(|name| PASSED_ON.contains(&name)));
        command
            .env_clear()
            .envs(own)
            .envs(environment(self.port))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    async fn output(&self, args: &[&str]) -> Result<Output, String> {
        tokio::time::timeout(TIMEOUT, self.command(args).output())
            .await
            .map_err(|_| "adb did not answer in 30s".to_string())?
            .map_err(|e| format!("adb: {e}"))
    }

    /// Run to the end: its output, or why not in one line.
    async fn run(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let out = self.output(args).await?;
        if out.status.success() {
            return Ok(out.stdout);
        }
        // A program on the device complains where it writes everything else.
        let complaint = if out.stderr.is_empty() {
            out.stdout
        } else {
            out.stderr
        };
        Err(reason(&String::from_utf8_lossy(&complaint)))
    }

    /// Our server runs when this returns: a new one, or ours of before a
    /// restart. One that knows other devices is somebody else's.
    pub async fn start_server(&self) -> Result<(), String> {
        self.run(&["start-server"]).await?;
        let known = self.run(&["devices"]).await?;
        match a_strangers(&String::from_utf8_lossy(&known)) {
            None => Ok(()),
            Some(_) => Err(format!(
                "the adb server at port {} belongs to another program and knows devices of its \
                 own; set another adb_port",
                self.port
            )),
        }
    }

    /// Run `args` on an emulator. Our server forgets it when somebody ends the
    /// server (`killall adb`): the next one is told of it, once.
    async fn on(&self, port: u16, args: &[&str]) -> Result<Vec<u8>, String> {
        let serial = serial(port);
        let args = [&["-s", serial.as_str()][..], args].concat();
        let first = self.run(&args).await;
        if first.as_ref().is_err_and(|e| e == GONE) && self.introduce(port).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(500)).await;
            return self.run(&args).await;
        }
        first
    }

    /// Whether our server knows the emulator, now that it was asked.
    pub async fn meet(&self, port: u16) -> Result<(), String> {
        self.on(port, &["get-state"]).await.map(|_| ())
    }

    /// Run `line` in the emulator's own shell.
    pub async fn shell(&self, port: u16, line: &str) -> Result<String, String> {
        let out = self.on(port, &["shell", line]).await?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// [`Self::shell`] for a line that answers with what an app shows: no error
    /// repeats any of it, however adb ends.
    pub async fn quietly(&self, port: u16, line: &str) -> Result<String, String> {
        self.meet(port).await?;
        self.quietly_after_meet(port, line).await
    }

    /// After the last check of the caller's turn, send without waiting for adb again.
    pub async fn quietly_after_meet(&self, port: u16, line: &str) -> Result<String, String> {
        let out = self.output(&["-s", &serial(port), "shell", line]).await?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        Err("the emulator went away, or Android did not run it to the end".into())
    }

    /// The screen as it is, uncompressed. What `screencap` warns of would land
    /// in the middle of it.
    pub async fn screen(&self, port: u16) -> Result<Vec<u8>, String> {
        self.on(port, &["exec-out", "screencap 2>/dev/null"]).await
    }

    /// Whether Android runs, not only the emulator: the last thing to come up
    /// is the package manager, and nothing can be opened before it.
    pub async fn is_up(&self, port: u16) -> bool {
        let line = "getprop sys.boot_completed; pm path android";
        self.shell(port, line).await.is_ok_and(|out| came_up(&out))
    }

    /// The virtual device behind `port`, as the emulator itself says: this and
    /// [`Self::kill_emulator`] go to its console, past any server.
    pub async fn avd_name(&self, port: u16) -> Result<String, String> {
        let args = ["-s", &serial(port), "emu", "avd", "name"];
        let out = self.run(&args).await?;
        let out = String::from_utf8_lossy(&out);
        Ok(out.lines().next().unwrap_or_default().trim().to_string())
    }

    /// Ask the emulator's own console. adb ends well whatever it says there:
    /// `KO` tells that it didn't.
    pub async fn console(&self, port: u16, words: &[&str]) -> Result<(), Refusal> {
        let serial = serial(port);
        let args = [&["-s", serial.as_str(), "emu"][..], words].concat();
        let out = self.run(&args).await.map_err(Refusal::Silent)?;
        agreed(&String::from_utf8_lossy(&out)).map_err(Refusal::No)
    }

    pub async fn kill_emulator(&self, port: u16) -> Result<(), String> {
        let args = ["-s", &serial(port), "emu", "kill"];
        self.run(&args).await.map(|_| ())
    }

    /// Tell our server of an emulator it lost sight of, as the emulator itself
    /// does when it starts. For one that outlived the server.
    pub async fn introduce(&self, port: u16) -> Result<(), String> {
        let ask = async {
            let mut server = TcpStream::connect(("127.0.0.1", self.port)).await?;
            let words = format!("host:emulator:{}", port + 1);
            let message = format!("{:04x}{words}", words.len());
            server.write_all(message.as_bytes()).await?;
            // It says nothing, and closes.
            let mut rest = Vec::new();
            server.read_to_end(&mut rest).await?;
            Ok::<_, std::io::Error>(())
        };
        tokio::time::timeout(Duration::from_secs(3), ask)
            .await
            .map_err(|_| "adb's server did not answer".to_string())?
            .map_err(|e| format!("adb's server: {e}"))
    }
}

/// The first device in `adb devices` that is no emulator of ours.
fn a_strangers(known: &str) -> Option<&str> {
    let ours = |serial: &str| {
        let port = serial
            .strip_prefix("emulator-")
            .and_then(|p| p.parse().ok());
        port.is_some_and(|port| PORTS.contains(&port))
    };
    let mut serials = known
        .lines()
        .filter_map(|line| Some(line.split_once('\t')?.0));
    serials.find(|serial| !ours(serial))
}

/// `1` from the property, and the framework's own package.
fn came_up(out: &str) -> bool {
    let mut lines = out.lines().map(str::trim);
    lines.next() == Some("1") && lines.any(|line| line.starts_with("package:"))
}

/// `OK`, or `KO: Recording has already started`.
fn agreed(out: &str) -> Result<(), String> {
    match out.lines().find_map(|line| line.trim().strip_prefix("KO")) {
        Some(why) => Err(why.trim_start_matches(':').trim().to_string()),
        None => Ok(()),
    }
}

/// adb's complaint in words a person can use.
fn reason(stderr: &str) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty() && !line.starts_with('*'))
        .unwrap_or("adb failed");
    if line.contains("not found") || line.contains("no devices") {
        GONE.into()
    } else if line.contains("offline") {
        "the emulator does not answer (it is starting, or it hangs)".into()
    } else {
        line.trim_start_matches("adb: ")
            .trim_start_matches("error: ")
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_server_looks_for_nothing_by_itself() {
        let adb = Adb {
            program: "/sdk/platform-tools/adb".into(),
            port: 5137,
        };
        let command = adb.command(&["start-server"]);
        let env: Vec<(String, Option<String>)> = command
            .as_std()
            .get_envs()
            .map(|(k, v)| {
                let text = |s: &std::ffi::OsStr| s.to_string_lossy().into_owned();
                (text(k), v.map(text))
            })
            .collect();
        let set = |name: &str, value: &str| env.contains(&(name.into(), Some(value.into())));
        assert!(set("ANDROID_ADB_SERVER_PORT", "5137"));
        assert!(set("ADB_USB", "0"), "a phone on a cable");
        assert!(set("ADB_MDNS_AUTO_CONNECT", "0"), "a paired phone");
        assert!(set("ADB_MDNS", "0"), "looking for one at all");
        assert!(set("ADB_EMU", "0"), "somebody else's emulator");
        let fine = |name: &str| {
            PASSED_ON.contains(&name) || environment(1).iter().any(|(set, _)| *set == name)
        };
        assert!(env.iter().all(|(name, _)| fine(name)), "{env:?}");
    }

    #[test]
    fn an_emulator_gets_no_key_of_ours_and_no_way_to_another_server() {
        for name in [
            "ANDROID_SERIAL",
            "ADB_VENDOR_KEYS",
            "III_ENGINE_KEY",
            "III_URL",
            "GITHUB_TOKEN",
        ] {
            assert!(is_kept_back(name), "{name}");
        }
        for name in ["HOME", "DISPLAY", "XDG_RUNTIME_DIR", "ANDROID_AVD_HOME"] {
            assert!(!is_kept_back(name), "{name}");
        }
    }

    #[test]
    fn a_server_that_knows_a_phone_is_somebody_elses() {
        let list = |lines: &str| format!("List of devices attached\n{lines}\n");
        assert_eq!(a_strangers(&list("")), None);
        assert_eq!(a_strangers(&list("emulator-5586\tdevice\n")), None);
        let phone = list("emulator-5586\tdevice\nR5CT10\tunauthorized\n");
        assert_eq!(a_strangers(&phone), Some("R5CT10"));
        // Android Studio's own.
        assert!(a_strangers(&list("emulator-5554\tdevice\n")).is_some());
    }

    #[test]
    fn android_is_up_when_the_package_manager_answers() {
        assert!(came_up("1\npackage:/system/framework/framework-res.apk\n"));
        assert!(came_up(
            "1\r\npackage:/system/framework/framework-res.apk\r\n"
        ));
        // After a snapshot the property is true too early.
        assert!(!came_up("1\ncmd: Can't find service: package\n"));
        assert!(!came_up("\npackage:/system/framework/framework-res.apk\n"));
        assert!(!came_up(""));
    }

    #[test]
    fn the_console_says_no_in_words_and_not_by_its_end() {
        assert!(agreed("OK\r\n").is_ok());
        assert!(agreed("OK: recording is already stopped.\r\nOK\r\n").is_ok());
        let no = agreed("KO: Recording has already started\r\n");
        assert_eq!(no.unwrap_err(), "Recording has already started");
    }

    #[test]
    fn complaints_are_told_in_words() {
        assert_eq!(reason("adb: device 'emulator-5586' not found\n"), GONE);
        assert_eq!(reason("adb: no devices/emulators found\n"), GONE);
        assert!(reason("error: device offline\n").contains("does not answer"));
        assert_eq!(
            reason("* daemon started successfully\nadb: failed to stat x\n"),
            "failed to stat x"
        );
        assert_eq!(reason(""), "adb failed");
    }
}
