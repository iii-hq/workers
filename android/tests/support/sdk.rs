//! An Android SDK that isn't one: `adb` and `emulator` are scripts that answer
//! as Android's own programs do and write down what they were asked. What the
//! emulator's console, `screencap` and `getprop` answer was read from a real
//! emulator (Android 14, adb 37.0.3); the rest follows their sources.

use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use android::config::WorkerConfig;
use android::emulators::Emulators;
use android::events::Events;
use iii_device_control::{Act, Caller, Chat, Chats, Doing};
use iii_sdk::{InitOptions, register_worker};

const ADB: &str = r#"#!/bin/sh
here=$(cd "$(dirname "$0")/../.." && pwd)
echo "$ANDROID_ADB_SERVER_PORT $ADB_USB $ADB_EMU $ADB_MDNS_AUTO_CONNECT $*" >> "$here/adb-calls"
gone() { echo "adb: device '$serial' not found" >&2; exit 1; }
case "$1" in
  start-server) echo '* daemon started successfully' >&2; exit 0 ;;
  devices) echo 'List of devices attached'; exit 0 ;;
  -s) serial=$2 ;;
  *) echo "adb: no emulator was named" >&2; exit 1 ;;
esac
shift 2
kill -0 "$(cat "$here/pid" 2>/dev/null)" 2>/dev/null || gone
# Everything but the emulator's own console goes through the server.
case "$1" in emu) ;; *) [ -f "$here/server-knows" ] || gone ;; esac
case "$*" in
  get-state) echo device ;;
  "push "*/data/local/tmp/iii-screen-*.jar)
    cp "$2" "$here/${3##*/}" ;;
  "shell sha256sum /data/local/tmp/iii-screen-"*.jar)
    [ -f "$here/${2##*/}" ] || exit 1
    cat "$here/sum" ;;
  "shell -tt case "*iii-screen-*.jar*)
    [ ! -f "$here/swapped" ] || exit 93
    exec sleep 60 ;;
  "shell logcat -b events "*)
    while [ ! -f "$here/event" ]; do sleep 0.02; done
    [ -s "$here/event" ] || exit 0
    cat "$here/event"
    exec sleep 60 ;;
  "shell for p in /proc/"*)
    # Run the cleanup against files in the fixture. No process gets a signal.
    line=$(printf '%s' "$2" | sed "s#/proc/#$here/processes/#g; s#rm -f /data/local/tmp#rm -f $here#g; s#kill -TERM#echo >> $here/ended#g")
    sh -c "$line" ;;
  "shell -T")
    while IFS= read -r line; do
      printf '%s\n' "$line" >> "$here/typed"
      id=${line##*iii-done }
      echo "WARNING: linker: something Android says by itself"
      echo "iii-done ${id%% *} 0"
    done ;;
  # What reads the screen runs as it is, over programs that answer as Android's.
  "shell iii_open()"* | "shell dumpsys window policy"*)
    line=$(printf '%s' "$2" | sed "s#/data/local/tmp#$here#g")
    here=$here sh -c "$(cat "$here/android.sh")
$line" ;;
  "shell getprop"*) cat "$here/up" 2>/dev/null || echo ;;
  "exec-out screencap 2>/dev/null") cat "$here/screen" ;;
  "shell wm size"*)
    printf 'Physical size: 1080x2400\nmCurrentRotation=ROTATION_%s\n' "$(cat "$here/turned" 2>/dev/null || echo 0)" ;;
  "shell "*)
    if [ -f "$here/shell-fails" ]; then cat "$here/shell-fails"; exit 1; fi ;;
  # The emulator's console says OK or KO, and adb ends well either way.
  "emu screenrecord start --time-limit "*)
    if [ -f "$here/recording" ]; then printf 'KO: Recording has already started\r\n'; exit 0; fi
    printf '%s' "$6" > "$here/recording"; printf 'webm' > "$6"; printf 'OK\r\n' ;;
  "emu screenrecord stop")
    if [ -f "$here/slow-stop" ]; then sleep 1; fi
    if [ -f "$here/recording" ]; then printf ' whole' >> "$(cat "$here/recording")"; rm "$here/recording"
    else printf 'OK: recording is already stopped.\r\n'; fi
    printf 'OK\r\n' ;;
  "emu event send "*) echo "$*" >> "$here/fingers"; printf 'OK\r\n' ;;
  "emu avd name") cat "$here/avd-name"; printf 'OK\r\n' ;;
  "emu kill") echo 'OK: killing emulator, bye bye'; kill "$(cat "$here/pid")" ;;
  *) echo "adb: unknown: $*" >&2; exit 1 ;;
esac
"#;

const EMULATOR: &str = r#"#!/bin/sh
here=$(cd "$(dirname "$0")/../.." && pwd)
echo "$ANDROID_ADB_SERVER_PORT $ADB_USB $*" >> "$here/emulator-calls"
if [ -f "$here/fails" ]; then cat "$here/fails"; exit 1; fi
printf '%s\r\n' "$2" > "$here/avd-name"
echo $$ > "$here/pid"
touch "$here/server-knows"
echo 'INFO         | Android emulator version 36.3.10.0'
exec sleep 600
"#;

/// Android's own programs, as far as a reading of the screen asks them. A file
/// says what each answers; `lock-later` is the lock from the second question on.
const ANDROID: &str = r#"
dumpsys() { case "$1 $2" in
  "window policy")
    if [ -f "$here/asked" ] && [ -f "$here/lock-later" ]; then cat "$here/lock-later"
    else cat "$here/lock"; fi
    touch "$here/asked" ;;
  "window displays") echo "mCurrentRotation=ROTATION_$(cat "$here/turned" 2>/dev/null || echo 0)" ;;
  "trust "*) echo ' User "Owner" (id=0, flags=0x4c13) (current): trusted=0, deviceLocked=0' ;;
  "input "*) cat "$here/windows" ;;
esac; }
uiautomator() {
  if [ -f "$here/slow" ]; then touch "$here/reading"; while [ -f "$here/slow" ]; do sleep 0.05; done; fi
  cat "$here/says" 2>/dev/null
  [ ! -f "$here/xml" ] || cp "$here/xml" "$2"
}
wm() { [ ! -f "$here/cut-off" ] || exit 1; echo 'Physical size: 1080x2400'; }
input() { echo "input $*" >> "$here/typed"; }
"#;

pub struct Sdk {
    pub dir: tempfile::TempDir,
    pub adb_port: u16,
    pub emulators: Arc<Emulators>,
}

/// Write a program by way of another process: written by this one, it is "busy"
/// while a program that another test starts at that moment still holds the file.
fn write_program(path: &Path, text: &str) {
    let mut writer = std::process::Command::new("sh")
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

impl Sdk {
    /// Two devices, tools that work, and a worker over them.
    pub fn new() -> Self {
        Self::with_server(None)
    }

    pub fn with_server(port: Option<u16>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let sdk = dir.path().join("sdk");
        for (path, script) in [("platform-tools/adb", ADB), ("emulator/emulator", EMULATOR)] {
            let path = sdk.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            write_program(&path, script);
        }
        let about = sdk.join("platform-tools/source.properties");
        std::fs::write(about, "Pkg.Revision=36.0.0\n").unwrap();
        let image = "system-images/android-35/google_apis/arm64-v8a/";
        std::fs::create_dir_all(sdk.join(image)).unwrap();
        for id in ["Pixel_7", "Tablet"] {
            let folder = dir.path().join(format!("avd/{id}.avd"));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(
                folder.join("config.ini"),
                format!("image.sysdir.1={image}\n"),
            )
            .unwrap();
            std::fs::write(
                dir.path().join(format!("avd/{id}.ini")),
                "target=android-35\n",
            )
            .unwrap();
        }
        write_program(&dir.path().join("android.sh"), ANDROID);
        let adb_port = port.unwrap_or_else(|| server(dir.path().join("server-knows")));
        let emulators = worker(dir.path().to_path_buf(), adb_port);
        Self {
            dir,
            adb_port,
            emulators,
        }
    }

    /// The worker again, as after a restart.
    pub fn restarted(&self) -> Arc<Emulators> {
        worker(self.dir.path().to_path_buf(), self.adb_port)
    }

    /// What a file of the stand-ins holds; empty when nothing wrote it.
    pub fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(file)).unwrap_or_default()
    }

    pub fn write(&self, file: &str, bytes: impl AsRef<[u8]>) {
        std::fs::write(self.dir.path().join(file), bytes).unwrap();
    }

    /// From now on Android runs on whatever starts.
    pub fn android_comes_up(&self) {
        self.write("up", "1\npackage:/system/framework/framework-res.apk\n");
    }

    /// The lines typed into the emulator's shell, without what the worker adds.
    pub fn typed(&self) -> Vec<String> {
        self.read("typed")
            .lines()
            .map(|l| l.split(" </dev/null").next().unwrap().to_string())
            .collect()
    }
}

impl Drop for Sdk {
    fn drop(&mut self) {
        // The stand-in emulator outlives the worker, as a real one does.
        if let Ok(pid) = self.read("pid").trim().parse::<i32>() {
            // SAFETY: plain kill(2) on the process this test started.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

/// adb's server, as far as an emulator is made known to it.
fn server(knows: PathBuf) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let Ok(mut client) = client else { continue };
            let mut words = [0; 22];
            if client.read_exact(&mut words).is_ok() && words.starts_with(b"0012host:emulator:5") {
                let _ = std::fs::write(&knows, "");
            }
        }
    });
    port
}

fn worker(dir: PathBuf, adb_port: u16) -> Arc<Emulators> {
    let config = WorkerConfig {
        data_dir: dir.join("data").to_string_lossy().into_owned(),
        sdk_dir: dir.join("sdk").to_string_lossy().into_owned(),
        adb_port,
        // What this machine has free is not what these tests are about.
        memory_per_device_mb: 0,
        min_free_disk_gb: 0,
        ..WorkerConfig::default()
    };
    // No engine: nobody observes, so no event is ever sent.
    let iii = Arc::new(register_worker("ws://127.0.0.1:9", InitOptions::default()));
    Emulators::new(
        config.into_shared(),
        Some(dir.join("avd")),
        Events::register(&iii),
        Chats::new(iii.clone()),
    )
}

/// What the agent of `chat` does on a device.
pub fn act_of(chat: &str, emulators: &Emulators, udid: &str) -> Result<Act, String> {
    let chat = Chat {
        id: chat.into(),
        name: Some(format!("Chat {chat}")),
        certain: true,
    };
    let agent = Caller {
        chat: Some(&chat),
        holder: None,
    };
    let key = Emulators::key(udid);
    emulators.controls.begin(&key, agent, Doing::Using)
}

pub fn act(emulators: &Emulators, udid: &str) -> Act {
    act_of("1", emulators, udid).unwrap()
}

pub async fn until(what: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// A screen as `screencap` writes it: size, RGBA_8888, sRGB, pixels.
pub fn screencap(width: u32, height: u32, shade: u8) -> Vec<u8> {
    let mut raw: Vec<u8> = [width, height, 1, 1]
        .iter()
        .flat_map(|word: &u32| word.to_le_bytes())
        .collect();
    raw.resize(16 + (width * height * 4) as usize, shade);
    raw
}
