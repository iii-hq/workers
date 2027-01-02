//! Creating and booting for real, but for `xcrun`: a stand-in on the `PATH`
//! keeps its simulators as files, so this runs without Xcode.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use iii_device_control::{Caller, Chats, Doing};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use ios_simulator::bridge::Bridges;
use ios_simulator::config::WorkerConfig;
use ios_simulator::events::{Events, ON_DEVICE_CHANGED_FN};
use ios_simulator::functions::register_all;
use ios_simulator::sim::Sim;
use opentelemetry::baggage::BaggageExt;
use opentelemetry::{Context, KeyValue};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

mod support;
use support::engine;

/// Longer than anything here takes, also on a slow machine.
const PATIENCE: Duration = Duration::from_secs(60);

/// `set/<udid>` holds a simulator's state. `refuse` makes the next boot fail
/// with its text; `xcode-first` lets Xcode boot it a moment before; `keep` makes
/// deleting fail. A recording that is to end goes on while there is `uncut`, and
/// one that starts waits while there is `slow`.
const XCRUN: &str = r#"#!/bin/sh
cd "$DEVELOPER_DIR" && shift || exit 1
case "$1" in
list)
  printf '{"devices":{"iOS-26-5":['; sep=
  for f in set/*; do
    [ -e "$f" ] || continue
    printf '%s{"udid":"%s","name":"iPhone","state":"%s","isAvailable":true}' "$sep" "${f#set/}" "$(cat "$f")"; sep=,
  done
  printf ']}}' ;;
create)
  n=$(cat made 2>/dev/null || echo 0); n=$((n + 1)); echo $n > made
  udid=$(printf 'AAAAAAAA-0000-4000-8000-%012d' $n); echo Shutdown > "set/$udid"; echo "$udid" ;;
boot)
  if [ -e refuse ]; then cat refuse >&2; rm refuse; exit 1; fi
  if [ -e xcode-first ]; then
    rm xcode-first; echo Booted > "set/$2"
    echo 'Unable to boot device in current state: Booted' >&2; exit 149
  fi
  echo Booted > "set/$2" ;;
shutdown) echo Shutdown > "set/$2" ;;
delete)
  if [ -e keep ]; then echo 'can not delete it' >&2; exit 1; fi
  rm "set/$2" ;;
erase) : > erased ;;
pbcopy) cat > pasteboard ;;
io)
  for film; do :; done
  echo film > "$film"
  : > filming
  while [ -e slow ]; do sleep 0.1; done
  trap 'while [ -e uncut ]; do sleep 0.1; done; exit' INT
  echo 'Recording started' >&2
  while :; do sleep 0.1; done ;;
-O) cp ../bridge "$5"; chmod +x "$5" ;;
esac
"#;

/// Stands in for the compiled `simbridge`: `sent` holds what reached it.
const BRIDGE: &str = r#"#!/bin/sh
echo '{"type":"ready","width":100,"height":200}'
while read -r line; do
  printf '%s\n' "$line" >> "$4/sent"
  id=${line#*\"id\":}
  [ "$id" = "$line" ] && continue
  id=${id%%,*}; id=${id%%\}*}
  printf '{"type":"done","id":%s}\n' "$id"
done
"#;

static FOLDER: LazyLock<PathBuf> = LazyLock::new(|| {
    let dir = std::env::temp_dir().join(format!("ios-simulator-simctl-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("xcrun"), XCRUN).unwrap();
    fs::write(dir.join("bridge"), BRIDGE).unwrap();
    fs::set_permissions(dir.join("xcrun"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    // SAFETY: every test comes here before it does anything else, and only
    // std, which has a lock for it, reads the environment.
    unsafe { std::env::set_var("PATH", path) };
    dir
});

/// A person without control, or a script.
const SOMEBODY: Caller<'static> = Caller {
    chat: None,
    holder: None,
};

/// The udid of one of a Mac's own simulators.
fn xcodes_own(n: u32) -> String {
    format!("BBBBBBBB-0000-4000-8000-{n:012}")
}

/// Come back once `done`.
async fn until(done: impl AsyncFn() -> bool) {
    let since = std::time::Instant::now();
    while !done().await {
        assert!(since.elapsed() < PATIENCE, "it doesn't happen");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

struct Mac {
    sim: Arc<Sim>,
    dir: PathBuf,
    iii: Arc<IIIClient>,
    captured: UnboundedReceiver<Value>,
    /// The engine hangs up without it.
    _wire: UnboundedSender<Value>,
}

impl Mac {
    /// A Mac with `xcodes` simulators of its own, and a cap of two.
    async fn new(xcodes: u32) -> Self {
        static MACS: AtomicU32 = AtomicU32::new(0);
        let dir = FOLDER.join(format!("mac-{}", MACS.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(dir.join("set")).unwrap();
        for n in 0..xcodes {
            fs::write(dir.join("set").join(xcodes_own(n)), "Shutdown").unwrap();
        }
        let (address, wire, captured) = engine().await;
        let iii = Arc::new(register_worker(&address, InitOptions::default()));
        let events = Events::register(&iii);
        wire.send(json!({
            "type": "observeradded", "function_id": ON_DEVICE_CHANGED_FN, "revision": 1,
            "observer": { "id": "previews", "args": {}, "filters": {}, "target": "viewer::devices" },
        }))
        .unwrap();
        let config = WorkerConfig {
            data_dir: dir.join("data").to_string_lossy().into_owned(),
            max_devices_per_tenant: 2,
            // Whatever room the machine has that runs this.
            min_free_disk_gb: 0,
            ..WorkerConfig::default()
        };
        let bridges = Bridges::new(events.clone());
        let chats = Chats::new(iii.clone());
        let sim = Sim::new(config.into_shared(), dir.clone(), bridges, events, chats);
        tokio::time::timeout(PATIENCE, async {
            while !iii.is_observed(ON_DEVICE_CHANGED_FN) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("somebody observes the simulators");
        Self {
            sim,
            dir,
            iii,
            captured,
            _wire: wire,
        }
    }

    async fn create(&self) -> Result<String, String> {
        let tenant = self.sim.tenant(None)?;
        let made = self.sim.create(&tenant, "Try", "iPhone-17", None).await?;
        Ok(made.udid)
    }

    async fn boot(&self, udid: &str, preview: bool) -> Result<String, String> {
        let tenant = self.sim.tenant(None)?;
        let key = tenant.key(udid);
        let act = self.sim.controls.begin(&key, SOMEBODY, Doing::Using)?;
        let device = self.sim.boot(&tenant, udid, preview, true, &act).await?;
        Ok(device.state)
    }

    fn state(&self, udid: &str) -> String {
        let state = fs::read_to_string(self.dir.join("set").join(udid)).unwrap();
        state.trim().to_string()
    }

    fn simulators(&self) -> usize {
        fs::read_dir(self.dir.join("set")).unwrap().count()
    }

    /// Where the worker keeps the default tenant's files.
    fn data(&self) -> PathBuf {
        let dir = self.dir.join("data/tenants/default");
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What the worker tells the next time `udid` is in `state`.
    async fn told(&mut self, udid: &str, state: &str) -> Value {
        let event = async {
            loop {
                let mut frame = self.captured.recv().await.unwrap();
                let event = &frame["data"];
                if frame["function_id"] == ON_DEVICE_CHANGED_FN
                    && event["udid"] == udid
                    && event["state"] == state
                {
                    break frame["data"].take();
                }
            }
        };
        tokio::time::timeout(PATIENCE, event)
            .await
            .unwrap_or_else(|_| panic!("nobody told that {udid} is {state}"))
    }

    /// Something outside this worker, such as Xcode, changes a simulator. Comes
    /// back once the worker has seen it, with what it told.
    async fn outside(&mut self, udid: &str, state: &str) -> Value {
        fs::write(self.dir.join("set").join(udid), state).unwrap();
        self.told(udid, state).await
    }

    /// Watch the simulators. The first look only records what is there, so this
    /// changes one until the worker tells of it.
    async fn watch(&mut self) -> JoinHandle<()> {
        let watching = tokio::spawn(self.sim.clone().watch_loop());
        let udid = "CCCCCCCC-0000-4000-8000-000000000000";
        let changes = async {
            for state in ["Creating", "Shutdown"].iter().cycle() {
                fs::write(self.dir.join("set").join(udid), state).unwrap();
                let told = self.told(udid, state);
                if tokio::time::timeout(Duration::from_secs(3), told)
                    .await
                    .is_ok()
                {
                    break;
                }
            }
        };
        tokio::time::timeout(PATIENCE, changes)
            .await
            .expect("the worker watches");
        watching
    }

    async fn end(self) {
        self.iii.shutdown_async().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_simulators_the_worker_created_use_up_the_quota() {
    LazyLock::force(&FOLDER);
    let mac = Mac::new(12).await;
    let first = mac.create().await.unwrap();
    mac.create().await.unwrap();
    assert!(mac.create().await.unwrap_err().contains("already owns 2"));
    // A deleted one makes room again.
    fs::remove_file(mac.dir.join("set").join(first)).unwrap();
    mac.create().await.unwrap();
    assert_eq!(mac.simulators(), 12 + 2);
    mac.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_simulator_that_can_not_be_noted_is_not_kept_or_counts() {
    LazyLock::force(&FOLDER);
    let mac = Mac::new(1).await;
    // The list can't be read.
    let list = mac.data().join("created.txt");
    fs::create_dir(&list).unwrap();
    let refused = mac.create().await.unwrap_err();
    assert!(refused.contains("created.txt"), "{refused}");
    assert_eq!(mac.simulators(), 1);
    fs::remove_dir(&list).unwrap();
    // It can't be written.
    let partial = mac.data().join("created.tmp");
    fs::create_dir(&partial).unwrap();
    let refused = mac.create().await.unwrap_err();
    assert!(refused.contains("deleted again"), "{refused}");
    assert_eq!(mac.simulators(), 1);
    // Nor deleted again: then it counts, with the one after it.
    fs::write(mac.dir.join("keep"), "").unwrap();
    let refused = mac.create().await.unwrap_err();
    assert!(refused.contains("failed too"), "{refused}");
    assert_eq!(mac.simulators(), 2);
    fs::remove_dir(&partial).unwrap();
    mac.create().await.unwrap();
    assert!(mac.create().await.unwrap_err().contains("already owns 2"));
    mac.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_boot_that_was_not_the_pages_hides_no_later_one() {
    LazyLock::force(&FOLDER);
    let mut mac = Mac::new(0).await;
    let udid = mac.create().await.unwrap();
    let watching = mac.watch().await;

    // The page shows the simulator it boots.
    assert_eq!(mac.boot(&udid, false).await.unwrap(), "Booted");
    assert_eq!(mac.told(&udid, "Booted").await["preview"], false);

    // Its next boot fails; then somebody boots it in Xcode.
    mac.outside(&udid, "Shutdown").await;
    fs::write(mac.dir.join("refuse"), "no room for it").unwrap();
    assert_eq!(mac.boot(&udid, false).await.unwrap_err(), "no room for it");
    assert_eq!(mac.outside(&udid, "Booted").await["preview"], true);

    // Xcode boots it a moment before the page: whoever that one belongs to,
    // it leaves nothing for the one after.
    mac.outside(&udid, "Shutdown").await;
    fs::write(mac.dir.join("xcode-first"), "").unwrap();
    assert_eq!(mac.boot(&udid, false).await.unwrap(), "Booted");
    mac.told(&udid, "Booted").await;
    mac.outside(&udid, "Shutdown").await;
    assert_eq!(mac.outside(&udid, "Booted").await["preview"], true);

    watching.abort();
    mac.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_began_before_a_takeover_does_nothing_after_it() {
    LazyLock::force(&FOLDER);
    let mac = Mac::new(2).await;
    let sim = &mac.sim;
    let tenant = sim.tenant(None).unwrap();
    let (on, off) = (xcodes_own(0), xcodes_own(1));
    mac.boot(&on, true).await.unwrap();
    // A person took control after it began, and left again.
    let begun = |udid: &str| {
        let key = tenant.key(udid);
        let act = sim.controls.begin(&key, SOMEBODY, Doing::Using).unwrap();
        assert!(sim.controls.ask(&key, "window", 60, false).changed);
        assert!(sim.controls.ask(&key, "window", 0, false).changed);
        act
    };
    let (act, off_act) = (begun(&on), begun(&off));
    let ended = [
        ("boot", sim.boot(&tenant, &on, true, true, &act).await.err()),
        ("type", sim.type_text(&tenant, &on, "é", &act).await.err()),
        (
            "record",
            sim.recording_start(&tenant, &on, &act).await.err(),
        ),
        ("shutdown", sim.shutdown(&tenant, &on, &act).await.err()),
        ("delete", sim.delete(&tenant, &on, &act).await.err()),
        ("erase", sim.erase(&tenant, &off, &off_act).await.err()),
    ];
    for (what, error) in ended {
        let error = error.unwrap_or_else(|| panic!("{what} went on"));
        assert!(error.starts_with("stopped: "), "{what}: {error}");
    }
    assert_eq!(mac.state(&on), "Booted");
    for trace in ["pasteboard", "filming", "erased"] {
        assert!(!mac.dir.join(trace).exists(), "{trace}");
    }
    mac.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_gets_control_of_a_simulator_that_is_about_to_go() {
    LazyLock::force(&FOLDER);
    let mac = Mac::new(2).await;
    let tenant = mac.sim.tenant(None).unwrap();
    for (n, deletes) in [(0, false), (1, true)] {
        let udid = xcodes_own(n);
        let key = tenant.key(&udid);
        mac.boot(&udid, true).await.unwrap();
        let act = mac.sim.controls.begin(&key, SOMEBODY, Doing::Using);
        mac.sim
            .recording_start(&tenant, &udid, &act.unwrap())
            .await
            .unwrap();
        // Its movie takes a while to be finished.
        fs::write(mac.dir.join("uncut"), "").unwrap();
        let going = tokio::spawn({
            let (sim, tenant, udid) = (mac.sim.clone(), tenant.clone(), udid.clone());
            async move {
                let key = tenant.key(&udid);
                let act = sim.controls.begin(&key, SOMEBODY, Doing::Using)?;
                if deletes {
                    sim.delete(&tenant, &udid, &act).await
                } else {
                    sim.shutdown(&tenant, &udid, &act).await.map(drop)
                }
            }
        });
        until(async || !mac.sim.is_recording(&tenant.name, &udid).await).await;
        let asked = mac.sim.control(&tenant, &udid, "window", 60, false).await;
        assert!(asked.unwrap_err().contains("being shut down"));
        assert!(mac.sim.controls.told(&key, None).is_none());
        assert_eq!(mac.state(&udid), "Booted");

        fs::remove_file(mac.dir.join("uncut")).unwrap();
        going.await.unwrap().unwrap();
        if !deletes {
            assert_eq!(mac.state(&udid), "Shutdown");
            let asked = mac.sim.control(&tenant, &udid, "window", 60, false).await;
            assert!(asked.unwrap().changed);
        }
    }
    assert_eq!(mac.simulators(), 1);
    mac.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_simulators_that_are_gone_left_is_told_and_deleted() {
    LazyLock::force(&FOLDER);
    let mac = Mac::new(1).await;
    let tenant = mac.sim.tenant(None).unwrap();
    let media = tenant.root.join("media");
    let (there, gone) = (xcodes_own(0), "0DEAD000-0000-4000-8000-000000000001");
    for (udid, file, size) in [
        (there.as_str(), "screenshot-1.png", 5),
        (gone, "screenshot-2.png", 7),
        (gone, "recording-3.mov", 11),
        // Nothing this worker made: never told, never deleted.
        (gone, "notes.txt", 100),
    ] {
        fs::create_dir_all(media.join(udid)).unwrap();
        fs::write(media.join(udid).join(file), vec![0; size]).unwrap();
    }
    let left = async || {
        let storage = mac.sim.storage(&tenant).await.unwrap();
        (storage.left_over.count, storage.left_over.bytes)
    };
    assert_eq!(left().await, (2, 18));
    let deleted = mac.sim.delete_left_over(&tenant).await.unwrap();
    assert_eq!((deleted.count, deleted.bytes), (2, 18));
    assert_eq!(left().await, (0, 0));
    let kept = mac.sim.media_list(&tenant, None).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].udid, there);
    assert!(media.join(gone).join("notes.txt").exists());
    mac.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_stopped_while_it_starts_leaves_no_movie() {
    LazyLock::force(&FOLDER);
    let mac = Mac::new(1).await;
    let tenant = mac.sim.tenant(None).unwrap();
    let udid = xcodes_own(0);
    let key = tenant.key(&udid);
    mac.boot(&udid, true).await.unwrap();
    fs::write(mac.dir.join("slow"), "").unwrap();
    let act = mac.sim.controls.begin(&key, SOMEBODY, Doing::Using);
    let starting = tokio::spawn({
        let (sim, tenant, udid) = (mac.sim.clone(), tenant.clone(), udid.clone());
        async move { sim.recording_start(&tenant, &udid, &act.unwrap()).await }
    });
    until(async || mac.dir.join("filming").exists()).await;
    assert!(mac.sim.controls.ask(&key, "window", 60, false).changed);
    fs::remove_file(mac.dir.join("slow")).unwrap();
    let stopped = starting.await.unwrap().unwrap_err();
    assert!(stopped.starts_with("stopped: "), "{stopped}");
    assert!(!mac.sim.is_recording(&tenant.name, &udid).await);
    let left = mac.sim.media_list(&tenant, None).await.unwrap();
    assert!(left.is_empty(), "{left:?}");
    mac.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn control_that_ran_out_lifts_nothing_of_whoever_comes_next() {
    LazyLock::force(&FOLDER);
    let mac = Mac::new(1).await;
    let tenant = mac.sim.tenant(None).unwrap();
    let udid = xcodes_own(0);
    let key = tenant.key(&udid);
    mac.boot(&udid, true).await.unwrap();
    let bridge = mac.sim.bridge(&tenant, &udid).await.unwrap();
    let down = async |who: Caller<'_>, cmd: Value| {
        let act = mac.sim.controls.begin(&key, who, Doing::Using).unwrap();
        bridge.send(cmd, &act).await.unwrap();
    };
    assert!(mac.sim.controls.ask(&key, "window", 1, false).changed);
    let window = Caller {
        holder: Some("window"),
        ..SOMEBODY
    };
    let button = json!({ "op": "button", "button": "home", "phase": "down" });
    down(window, button).await;
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let finger = json!({ "op": "touch", "phase": "down", "x": 1, "y": 1 });
    down(SOMEBODY, finger).await;

    let sweeping = tokio::spawn(mac.sim.clone().sweep_loop());
    let sent = || fs::read_to_string(mac.dir.join("sent")).unwrap_or_default();
    until(async || sent().contains(r#""phase":"up""#)).await;
    let sent = sent();
    let lifted: Vec<&str> = sent.lines().filter(|l| l.contains("up")).collect();
    assert_eq!(lifted.len(), 1, "{sent}");
    assert!(lifted[0].contains("button"), "{sent}");
    sweeping.abort();
    mac.end().await;
}

/// A real engine and the real session-manager, both in a folder of their own.
struct Real {
    programs: Vec<Child>,
    url: String,
}

impl Real {
    fn start(dir: &Path) -> Self {
        let program = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        let url = format!("ws://127.0.0.1:{port}");
        let config = json!({ "workers": [
            { "name": "iii-worker-manager", "config": { "host": "127.0.0.1", "port": port } },
            { "name": "configuration", "config": { "adapter": {
                "name": "fs", "config": { "directory": dir.join("config") },
            } } },
        ] });
        fs::write(dir.join("engine.yaml"), config.to_string()).unwrap();
        let start = |mut command: Command| {
            command
                .current_dir(dir)
                .env("III_TELEMETRY_ENABLED", "false")
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            command.spawn().unwrap()
        };
        let mut engine = Command::new(program("III_ENGINE_BIN"));
        engine.args(["--no-update-check", "--config", "engine.yaml"]);
        let mut sessions = Command::new(program("III_SESSION_MANAGER_BIN"));
        sessions.args(["--url", &url]);
        Self {
            programs: vec![start(engine), start(sessions)],
            url,
        }
    }
}

/// A connection of its own to the engine: two of the same name are one worker.
fn connect(url: &str, name: &str) -> IIIClient {
    let metadata = WorkerMetadata {
        name: name.to_string(),
        ..WorkerMetadata::default()
    };
    register_worker(
        url,
        InitOptions {
            metadata: Some(metadata),
            ..InitOptions::default()
        },
    )
}

impl Drop for Real {
    fn drop(&mut self) {
        for program in &mut self.programs {
            let _ = program.kill();
            let _ = program.wait();
        }
    }
}

/// Call `id` as an agent of `session`, named the way the harness does it, or as
/// a person.
async fn call(
    iii: &IIIClient,
    session: Option<&str>,
    id: &str,
    input: Value,
) -> Result<Value, String> {
    let request = CallRequest::new(id, input);
    let answer = match session {
        Some(session) => {
            let named = json!({ "__harness_session": session });
            iii.call(request.metadata(named)).await
        }
        None => iii.call(request).await,
    };
    answer.map_err(|e| e.to_string())
}

/// Call `id` in a turn of `session`: named only in the turn's baggage, as for
/// what a harness's own programs call.
async fn call_in_turn(
    iii: &IIIClient,
    session: &str,
    id: &str,
    input: Value,
) -> Result<Value, String> {
    let named = KeyValue::new("iii.session.id", session.to_string());
    let _turn = Context::current_with_baggage([named]).attach();
    call(iii, None, id, input).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs programs: III_ENGINE_BIN and III_SESSION_MANAGER_BIN"]
async fn two_chats_a_sub_agent_and_a_person_on_one_simulator() {
    LazyLock::force(&FOLDER);
    let dir = FOLDER.join("two-chats");
    fs::create_dir_all(dir.join("set")).unwrap();
    let udid = "BBBBBBBB-0000-4000-8000-000000000000";
    fs::write(dir.join("set").join(udid), "Shutdown").unwrap();
    let real = Real::start(&dir);

    let iii = Arc::new(connect(&real.url, "ios-simulator"));
    let config = WorkerConfig {
        data_dir: dir.join("data").to_string_lossy().into_owned(),
        memory_per_device_mb: 0,
        min_free_disk_gb: 0,
        ..WorkerConfig::default()
    };
    let shared = config.clone().into_shared();
    let events = Events::register(&iii);
    let bridges = Bridges::new(events.clone());
    let chats = Chats::new(iii.clone());
    let sim = Sim::new(shared.clone(), dir.clone(), bridges, events, chats);
    register_all(&iii, &sim);

    let harness = connect(&real.url, "harness");
    // A page of the console: what the harness calls without a chat is no person's.
    let page = connect(&real.url, "browser:0a1b2c3d");
    let since = std::time::Instant::now();
    for id in ["session::list", "ios-simulator::devices::list"] {
        while let Err(e) = call(&harness, None, id, json!({})).await {
            assert!(since.elapsed() < PATIENCE, "{id} doesn't answer: {e}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    let session = async |title: &str, metadata: Value| {
        let input = json!({ "title": title, "metadata": metadata });
        let made = call(&harness, None, "session::create", input)
            .await
            .unwrap();
        made["session_id"].as_str().unwrap().to_string()
    };
    let login = session("Fix the login", json!({})).await;
    let part = session("Look at the form", json!({ "parent_session_id": login })).await;
    let other = session("Try the shop", json!({})).await;

    let boot = json!({ "udid": udid });
    call(&harness, Some(&login), "ios-simulator::devices::boot", boot)
        .await
        .unwrap();
    let open = async |who: Option<&str>| {
        let input = json!({ "udid": udid, "url": "https://example.com" });
        let from = if who.is_some() { &harness } else { &page };
        call(from, who, "ios-simulator::open-url", input).await
    };
    // Its sub-agent goes on, another chat waits and reads for whom, and a
    // person never waits.
    open(Some(&part)).await.unwrap();
    let refused = open(Some(&other)).await.unwrap_err();
    assert!(
        refused.contains("in use: the chat 'Fix the login'"),
        "{refused}"
    );
    // So does an agent whose chat nobody can tell.
    let refused = open(Some("s-nobody-knows")).await.unwrap_err();
    assert!(refused.contains("couldn't be looked up"), "{refused}");
    open(None).await.unwrap();
    let list = call(
        &harness,
        Some(&other),
        "ios-simulator::devices::list",
        json!({}),
    );
    let used_by = &list.await.unwrap()["devices"][0]["used_by"];
    assert_eq!(used_by["chat"]["id"], login.as_str(), "{used_by}");

    // While a person has control every agent waits, however it is named and
    // also when it says the person's word.
    const OPEN_URL: &str = "ios-simulator::open-url";
    let control = async |seconds: u64| {
        let input = json!({ "udid": udid, "holder": "window-a", "seconds": seconds });
        call(&page, None, "ios-simulator::control", input).await
    };
    let input = json!({ "udid": udid, "url": "https://example.com", "holder": "window-a" });
    let as_agent = async || {
        [
            call(&harness, Some(&login), OPEN_URL, input.clone()).await,
            call_in_turn(&harness, &login, OPEN_URL, input.clone()).await,
        ]
    };
    control(60).await.unwrap();
    for refused in as_agent().await {
        let refused = refused.unwrap_err();
        assert!(refused.contains("a person has control"), "{refused}");
    }
    call(&page, None, OPEN_URL, input.clone()).await.unwrap();
    control(0).await.unwrap();
    for allowed in as_agent().await {
        allowed.unwrap();
    }
    let refused = call_in_turn(&harness, &other, OPEN_URL, input.clone()).await;
    let refused = refused.unwrap_err();
    assert!(refused.contains("in use: the chat"), "{refused}");

    // Without the hold nobody waits.
    shared.store(Arc::new(WorkerConfig {
        chat_hold_minutes: 0,
        ..config
    }));
    open(Some(&other)).await.unwrap();
    open(Some(&login)).await.unwrap();

    page.shutdown_async().await;
    harness.shutdown_async().await;
    iii.shutdown_async().await;
}
