//! A machine for the tests: a folder with a home, tools and a stand-in for `ssh`
//! that leads into it.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use devices::config::MachineConfig;
use devices::machine::{Machine, Pace};
use devices::models::{Model, Platform};
use devices::source::{Lease, Progress};

/// Longer than anything here takes, also on a slow computer.
pub const PATIENCE: Duration = Duration::from_secs(60);
pub const OFF: &str = "AAAAAAAA-0000-4000-8000-000000000001";
pub const ON: &str = "BBBBBBBB-0000-4000-8000-000000000002";

pub const PACE: Pace = Pace {
    health: Duration::from_millis(200),
    again: Duration::from_millis(50),
    look: Duration::from_millis(100),
    left_alone: Duration::from_secs(600),
    listed: Duration::from_secs(4),
};

/// The real one, whatever wraps it.
static NODE: LazyLock<String> = LazyLock::new(|| {
    let said = Command::new("node")
        .args(["-p", "process.execPath"])
        .output();
    let said = String::from_utf8(said.expect("these tests need Node.js").stdout);
    said.unwrap().trim().to_string()
});

const ENVIRONMENT: &str = include_str!("../../src/machine/environment.sh");

const NPM: &str = r#"#!/bin/sh
[ -e "$MACHINE/no-npm" ] && exit 1
[ "$1" = --version ] && echo 11.0.0 && exit 0
echo "$6" >> "$MACHINE/installed"
to="$3/node_modules/expo-device-hub/dist/server"
mkdir -p "$to" && cp "$MACHINE/hub.mjs" "$to/cli.mjs"
"#;
const XCRUN: &str = r#"#!/bin/sh
[ -e "$MACHINE/no-xcode" ] && exit 1
echo "$@" >> "$MACHINE/ran"
case "$2" in pbcopy) cat > "$MACHINE/pasted" ;; io) printf shot ;; launch) echo /Users/somebody >&2; exit 4 ;; esac
"#;
const ADB: &str = r#"#!/bin/sh
echo "$@" >> "$MACHINE/ran"
case "$*" in
devices) echo 'List of devices attached'; [ -e "$MACHINE/on/Pixel_8" ] && printf 'emulator-5554\tdevice\n' ;;
*boot_completed) echo 1 ;;
esac
exit 0
"#;
const EMULATOR: &str = r#"#!/bin/sh
[ "$1" = -list-avds ] && echo 'INFO    | Storing crashdata in: /tmp' && echo Pixel_8
exit 0
"#;

pub struct There {
    pub dir: PathBuf,
}

/// Write a program by way of another process: written by this one, it is "busy"
/// while a program that another test starts at that moment still holds the file.
fn write_program(path: &Path, text: &str) {
    let mut writer = Command::new("sh")
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = writer.stdin.take().unwrap();
    std::io::Write::write_all(&mut input, text.as_bytes()).unwrap();
    drop(input);
    assert!(writer.wait().unwrap().success());
}

impl There {
    pub fn new() -> Self {
        static MACHINES: AtomicU32 = AtomicU32::new(0);
        let number = MACHINES.fetch_add(1, Ordering::Relaxed);
        let name = format!("devices-machine-{}-{number}", std::process::id());
        let there = Self {
            dir: std::env::temp_dir().join(name),
        };
        for folder in ["home/.local/bin", "pids", "on", "notes"] {
            fs::create_dir_all(there.dir.join(folder)).unwrap();
        }
        symlink(&*NODE, there.dir.join("home/.local/bin/node")).unwrap();
        let ssh = format!("#!{}\n{}", *NODE, include_str!("ssh.cjs"));
        there.program("ssh", &ssh);
        there.program("home/.local/bin/npm", NPM);
        there.program("home/.local/bin/xcrun", XCRUN);
        there.program("sdk/platform-tools/adb", ADB);
        there.program("sdk/emulator/emulator", EMULATOR);
        there.program("sdk/cmdline-tools/latest/bin/avdmanager", "#!/bin/sh\n");
        there.tell("hub.mjs", include_str!("hub.mjs"));
        there.finds_its_own_tools();
        there.tell(&format!("on/{ON}"), "");
        there
    }

    /// Nothing of the computer that runs this may be taken for the machine's: a
    /// real `npm` would put the real helper there.
    fn finds_its_own_tools(&self) {
        let look = "for tool in node npm xcrun adb emulator; do command -v $tool; done";
        let found = Command::new("/bin/sh")
            .args(["-c", &format!("{ENVIRONMENT}{look}")])
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", "/usr/bin:/bin")
            .env("ANDROID_HOME", self.dir.join("sdk"))
            .env("JAVA_HOME", self.dir.join("jdk"))
            .output()
            .unwrap();
        let found = String::from_utf8(found.stdout).unwrap();
        let ours = found
            .lines()
            .filter(|l| Path::new(l).starts_with(&self.dir));
        assert_eq!(ours.count(), 5, "a real tool would be used: {found}");
    }

    fn program(&self, name: &str, text: &str) {
        let file = self.dir.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        write_program(&file, text);
    }

    pub fn tell(&self, name: &str, text: &str) {
        fs::write(self.dir.join(name), text).unwrap();
    }

    pub fn untell(&self, name: &str) {
        let _ = fs::remove_file(self.dir.join(name));
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    pub fn has(&self, name: &str) -> bool {
        self.dir.join(name).exists()
    }

    pub fn runs(&self, device: &str) -> bool {
        self.has(&format!("on/{device}"))
    }

    pub fn times(&self, log: &str, line: &str) -> usize {
        self.read(log)
            .lines()
            .filter(|l| l.starts_with(line))
            .count()
    }

    pub fn config(&self) -> MachineConfig {
        MachineConfig {
            id: "studio".into(),
            name: "Studio".into(),
            target: "me@studio".into(),
            identity_file: None,
            port: None,
            max_devices: 2,
        }
    }

    pub fn machine(&self, pace: Pace) -> Arc<Machine> {
        let (notes, ssh) = (self.dir.join("notes"), self.dir.join("ssh"));
        Machine::new(&self.config(), &notes, ssh, pace).unwrap()
    }

    /// The processes of one kind that still run.
    pub fn processes(&self, kind: &str) -> Vec<String> {
        let files = fs::read_dir(self.dir.join("pids")).unwrap();
        let ours = files.map(|f| f.unwrap().path());
        let ours = ours.filter(|f| fs::read_to_string(f).is_ok_and(|k| k == kind));
        let pids = ours.map(|f| f.file_name().unwrap().to_string_lossy().into_owned());
        pids.filter(|pid| signal(pid, "-0")).collect()
    }

    /// The secret its helper was started with.
    pub fn token(&self) -> String {
        let hosts = self.dir.join("home/.iii/devices/hosts");
        let host = fs::read_dir(hosts).unwrap().next().unwrap().unwrap().path();
        let hub: serde_json::Value =
            serde_json::from_slice(&fs::read(host.join("hub.json")).unwrap()).unwrap();
        hub["token"].as_str().unwrap().to_string()
    }
}

impl Drop for There {
    fn drop(&mut self) {
        for kind in ["ssh", "remote", "hub"] {
            for pid in self.processes(kind) {
                signal(&pid, "-9");
            }
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub fn signal(pid: &str, which: &str) -> bool {
    let mut kill = Command::new("kill");
    kill.args([which, pid]).stderr(std::process::Stdio::null());
    kill.status().is_ok_and(|status| status.success())
}

pub async fn until(what: &str, mut so: impl AsyncFnMut() -> bool) {
    let all = async {
        while !so().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let ended = tokio::time::timeout(PATIENCE, all).await;
    assert!(ended.is_ok(), "waited in vain until {what}");
}

pub fn model(platform: Platform, id: &str) -> Model {
    Model {
        platform,
        name: "as the caller says".into(),
        version: String::new(),
        id: Some(id.into()),
        running: false,
        phone: false,
        closed_to_us: None,
    }
}

/// Ask for a device and wait for it.
pub async fn open(machine: &Machine, model: &Model, name: &str) -> Lease {
    let asked = machine.ask(model, "Login", name).await.unwrap();
    match machine.progress(&asked, true).await.unwrap() {
        Progress::Granted(lease) => lease,
        other => panic!("{name}: {other:?}"),
    }
}

/// Where the notes of the only machine are.
pub fn notes(folder: &Path) -> PathBuf {
    let mut files = fs::read_dir(folder.join("notes")).unwrap();
    files.next().unwrap().unwrap().path()
}
