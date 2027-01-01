//! Egress routes end to end against stand-ins: a `tailscaled` that serves a SOCKS5 proxy
//! (`tests/egress_fakes/tailscaled`), a CLI that answers from a status file the test writes
//! (`tests/egress_fakes/tailscale`), the engine's secrets in memory, and the check page on
//! loopback. The gate between caller and daemon is the real one.
//!
//! Unix only: the stand-ins are scripts, and the gate follows the daemon over a Unix socket.

#![cfg(unix)]

mod daemon_gone;
mod stand_in;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::json;
use stand_in::route_port;
use tailscale::config::WorkerConfig;
use tailscale::egress::config::{OnDown, RouteConfig};
use tailscale::egress::exit_address::ExpectedBy;
use tailscale::egress::functions::{self, RouteInput};
use tailscale::egress::{Egress, RouteChanged, RouteState};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fakes() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/egress_fakes")
}

/// Waits up to five seconds for a stand-in to write `file`, then reads it.
async fn read_when_written(file: PathBuf) -> String {
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&file) {
            return text;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("{} was never written", file.display());
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Rig {
    egress: Arc<Egress>,
    config: tailscale::config::SharedConfig,
    events: Arc<Mutex<Vec<RouteState>>>,
    dir: PathBuf,
    root: PathBuf,
    port: u16,
    engine: stand_in::Shared,
    check: MockServer,
}

async fn rig(on_down: OnDown, exit_nodes: &[&str]) -> Rig {
    rig_with(on_down, exit_nodes, |_| {}).await
}

async fn rig_with(
    on_down: OnDown,
    exit_nodes: &[&str],
    configure: impl FnOnce(&mut RouteConfig),
) -> Rig {
    stand_in::allow_loopback();
    let check = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/ip"))
        .respond_with(ResponseTemplate::new(200).set_body_string("198.51.100.7\n"))
        .mount(&check)
        .await;
    // A folder per rig: a port number freed by one test can be handed to the next.
    static RIGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let rig_number = RIGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("ts-egress-{}-{rig_number}", std::process::id()));
    let port = route_port();
    let mut config = WorkerConfig {
        tailscale_binary: fakes().join("tailscale").display().to_string(),
        ..WorkerConfig::default()
    };
    config.egress.tailscaled_binary = fakes().join("tailscaled").display().to_string();
    config.egress.state_dir = root.display().to_string();
    config.egress.check_url = format!("{}/ip", check.uri());
    let mut route = RouteConfig {
        exit_nodes: exit_nodes.iter().map(|n| n.to_string()).collect(),
        on_down,
        socks5_port: port,
        auth_key: "secret://HOME_EGRESS_KEY".into(),
        ..RouteConfig::default()
    };
    configure(&mut route);
    config.egress.routes.insert("home".into(), route);
    config.validate().unwrap();
    let engine: stand_in::Shared = Arc::new(Mutex::new(stand_in::Engine::default()));
    engine.lock().unwrap().secrets.insert(
        "HOME_EGRESS_KEY".into(),
        ("tskey-auth-home-SECRET".into(), vec!["tailscale".into()]),
    );
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let shared = config.into_shared();
    let egress = Arc::new(Egress::new(
        shared.clone(),
        stand_in::engine(engine.clone()),
        Arc::new(move |event| sink.lock().unwrap().push(event.state)),
    ));
    Rig {
        egress,
        config: shared,
        events,
        dir: root.join("home"),
        root,
        port,
        engine,
        check,
    }
}

/// Writes what the route's daemon reports, then gives its bus a moment to tell the worker.
async fn write_status(dir: &Path, peers: &[(&str, bool, bool)]) {
    let mut map = serde_json::Map::new();
    for (i, (name, online, in_use)) in peers.iter().enumerate() {
        map.insert(
            format!("nodekey:{i}"),
            json!({"HostName": name, "DNSName": format!("{name}.example.ts.net."),
                   "TailscaleIPs": [format!("100.64.0.{}", i + 1)],
                   "Online": online, "ExitNodeOption": true, "ExitNode": in_use}),
        );
    }
    write_state(dir, json!({"BackendState": "Running", "Peer": map}));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
}

/// Replaces `status.json` in one step, so no reader sees half of it.
fn write_state(dir: &Path, state: serde_json::Value) {
    let next = dir.join("status.json.next");
    std::fs::write(&next, state.to_string()).unwrap();
    std::fs::rename(next, dir.join("status.json")).unwrap();
}

/// Whether the route's port carried a SOCKS5 greeting through to the daemon's proxy.
async fn gate_forwards(port: u16) -> bool {
    let Ok(mut stream) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await else {
        return false;
    };
    if stream.write_all(&[5, 1, 0]).await.is_err() {
        return false;
    }
    let mut reply = [0u8; 2];
    matches!(
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            stream.read_exact(&mut reply)
        )
        .await,
        Ok(Ok(_))
    ) && reply == [5, 0]
}

fn status(rig: &Rig) -> RouteState {
    functions::status(
        &rig.egress,
        RouteInput {
            route: "home".into(),
        },
    )
    .unwrap()
}

#[tokio::test]
async fn a_route_signs_in_takes_its_exit_node_and_only_then_carries_traffic() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;

    // First pass: the daemon starts, its node is not signed in, the key goes in by file.
    let args = start(&rig).await;
    assert!(args.contains("--tun=userspace-networking"), "{args}");
    assert!(
        !args.contains(&format!("127.0.0.1:{}", rig.port)),
        "the daemon's proxy is not the route's port"
    );
    let up = std::fs::read_to_string(rig.dir.join("up.args")).unwrap();
    assert!(
        up.contains("--auth-key=file:") && !up.contains("SECRET"),
        "{up}"
    );
    assert_eq!(
        std::fs::read_to_string(rig.dir.join("up.key")).unwrap(),
        "tskey-auth-home-SECRET"
    );
    assert!(
        !rig.dir.join("auth-key").exists(),
        "the key file is removed"
    );
    assert!(!status(&rig).up);
    assert!(
        !gate_forwards(rig.port).await,
        "refused while not signed in"
    );

    // Signed in, the exit node is a peer but not in use yet: the route asks for it, still down.
    write_status(&rig.dir, &[("home", true, false)]).await;
    rig.egress.tick().await;
    let set = std::fs::read_to_string(rig.dir.join("set.args")).unwrap();
    assert!(set.contains("--exit-node=100.64.0.1"), "{set}");
    let state = status(&rig);
    assert!(!state.up);
    assert_eq!(
        state.reason.as_deref(),
        Some("exit node `home` is not in use yet")
    );
    assert!(
        !gate_forwards(rig.port).await,
        "refused until the exit node is in use"
    );

    // In use and online: up, and the gate forwards.
    report(&rig, &[("home", true, true)]).await;
    let state = status(&rig);
    assert!(state.up, "{state:?}");
    assert_eq!(state.proxy, format!("socks5h://127.0.0.1:{}", rig.port));
    assert!(gate_forwards(rig.port).await);

    let verified = verify_seeing(&rig, "198.51.100.7").await;
    // No expected addresses, and the stand-in shows no endpoint for the exit node: the address
    // is seen, and proves nothing.
    assert!(!verified.ok, "{verified:?}");
    assert_eq!(verified.address_seen.as_deref(), Some("198.51.100.7"));
    assert_eq!(verified.expected_by, None);
    assert_eq!(
        verified.reason.as_deref(),
        Some(
            "cannot prove the exit address: no expected addresses and the tailnet shows no public endpoint for `home`"
        )
    );

    // The exit node goes offline: down, and the gate refuses. Nothing is sent directly.
    write_status(&rig.dir, &[("home", false, true)]).await;
    rig.egress.tick().await;
    let state = status(&rig);
    assert!(!state.up);
    assert_eq!(state.reason.as_deref(), Some("exit node `home` is offline"));
    assert!(!gate_forwards(rig.port).await);
    let verified = functions::verify(
        &rig.egress,
        RouteInput {
            route: "home".into(),
        },
    )
    .await
    .unwrap();
    assert!(!verified.ok);

    // Every change was published, each once.
    let ups: Vec<bool> = rig.events.lock().unwrap().iter().map(|s| s.up).collect();
    assert_eq!(ups.first(), Some(&false));
    assert!(ups.contains(&true));
    assert_eq!(ups.last(), Some(&false));
}

#[tokio::test]
async fn a_backup_going_offline_and_back_changes_only_the_list_once_each_time() {
    let names = ["home", "Hub", "100.64.0.2", "missing", "twin"];
    let rig = rig(OnDown::FailOver, &names).await;
    let peers = |online| {
        [
            ("home", true, true),
            ("hub", online, false),
            ("twin", true, false),
            ("twin", false, false),
        ]
    };
    bring_up(&rig, &peers(true)).await;
    let before = status(&rig);
    assert!(before.up);
    assert_eq!(
        json!(before.exit_nodes),
        json!([
            {"name": "home", "online": true},
            {"name": "Hub", "online": true},
            {"name": "100.64.0.2", "online": true},
            {"name": "missing", "online": null},
            {"name": "twin", "online": null}
        ])
    );
    let mut offline = before.clone();
    offline.exit_nodes[1].online = Some(false);
    offline.exit_nodes[2].online = Some(false);

    let published = rig.events.lock().unwrap().len();
    for online in [false, true] {
        write_status(&rig.dir, &peers(online)).await;
        rig.egress.tick().await;
        rig.egress.tick().await;
    }
    assert_eq!(status(&rig), before);
    let events = rig.events.lock().unwrap();
    assert_eq!(&events[published..], &[offline, before]);
}

#[tokio::test]
async fn a_repeated_state_gets_a_new_id_but_a_repeated_delivery_keeps_it() {
    let mut config = WorkerConfig::default();
    let mut route = RouteConfig {
        exit_nodes: vec!["home".into()],
        socks5_port: route_port(),
        ..RouteConfig::default()
    };
    // An unknown setting changes the reason while the route stays down, keeping `since`.
    route.others.insert("first".into(), json!(true));
    config.egress.routes.insert("home".into(), route);
    let shared = config.into_shared();
    let (send, events) = std::sync::mpsc::channel();
    let worker = || {
        let send = send.clone();
        Egress::new(
            shared.clone(),
            stand_in::engine(Default::default()),
            Arc::new(move |event| send.send(event).unwrap()),
        )
    };
    let egress = worker();
    egress.tick().await;
    let first = events.try_recv().unwrap();
    let mut state = json!(egress.state("home").unwrap());
    assert!(state.get("event_id").is_none());
    assert!(!first.event_id.is_empty());
    state["event_id"] = json!(first.event_id);
    assert_eq!(json!(first), state);
    let delivered: RouteChanged = serde_json::from_value(state.clone()).unwrap();
    assert_eq!(json!(delivered), state);

    let original = shared.load_full();
    let mut changed = (*original).clone();
    let route = changed.egress.routes.get_mut("home").unwrap();
    route.others = [("second".into(), json!(true))].into();
    shared.store(Arc::new(changed));
    egress.tick().await;
    let second = events.try_recv().unwrap();
    shared.store(original);
    egress.tick().await;
    let third = events.try_recv().unwrap();
    assert_eq!(first.state, third.state);
    assert_ne!(first.event_id, second.event_id);
    assert_ne!(second.event_id, third.event_id);
    assert_ne!(first.event_id, third.event_id);

    egress.shutdown().await;
    let restarted = worker();
    restarted.tick().await;
    let next = events.try_recv().unwrap();
    assert_ne!(first.event_id, next.event_id);
    restarted.shutdown().await;
}

#[tokio::test]
async fn fail_over_moves_to_the_next_exit_node() {
    let rig = rig(OnDown::FailOver, &["home", "hub"]).await;
    start(&rig).await;
    write_status(&rig.dir, &[("home", false, true), ("hub", true, false)]).await;
    rig.egress.tick().await;
    let set = std::fs::read_to_string(rig.dir.join("set.args")).unwrap();
    assert!(set.contains("--exit-node=100.64.0.2"), "{set}");
    report(&rig, &[("home", false, false), ("hub", true, true)]).await;
    let state = status(&rig);
    assert!(state.up);
    assert_eq!(state.exit_node.name, "hub");
}

/// The daemon's answer to a `CONNECT` through the route's port to `to` on this machine; `None`
/// when the connection ends without one. The stand-in daemon dials it straight from here, as a real
/// one does when it has no exit node.
#[cfg(target_os = "linux")]
async fn dialled(route: u16, to: u16) -> Option<u8> {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", route))
        .await
        .unwrap();
    stream.write_all(&[5, 1, 0]).await.unwrap();
    stream.read_exact(&mut [0; 2]).await.unwrap();
    let [high, low] = to.to_be_bytes();
    let request = [5, 1, 0, 1, 127, 0, 0, 1, high, low];
    stream.write_all(&request).await.unwrap();
    let mut reply = [0; 10];
    let answered = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        stream.read_exact(&mut reply),
    );
    answered.await.expect("an end").ok().map(|_| reply[1])
}

/// Whether this machine can confine a route: says why where it cannot, as the route does.
#[cfg(target_os = "linux")]
async fn can_confine() -> bool {
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| route.confined = true).await;
    let state = first_pass(&rig).await;
    let reason = state.reason.unwrap_or_default();
    // No Landlock here, a proxy it would need, or a name server of its own. Anything else that keeps
    // the route down is ours.
    let cannot = [
        "a confined route needs Linux",
        "through no other proxy",
        "listens on this machine, on",
        "leads to a name server",
    ]
    .iter()
    .any(|why| reason.contains(why));
    if cannot {
        eprintln!("skipped: {reason}");
    }
    !cannot
}

/// Off Linux, as on a kernel without Landlock's rules for TCP.
#[cfg(not(target_os = "linux"))]
#[tokio::test]
async fn a_confined_route_stays_down_where_nothing_can_confine_it() {
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| route.confined = true).await;
    let state = first_pass(&rig).await;
    assert!(!state.up && !state.daemon && !state.confined, "{state:?}");
    let reason = state.reason.unwrap_or_default();
    assert!(
        reason.contains("a confined route needs Linux 6.7 or newer"),
        "{reason}"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_confined_routes_daemon_cannot_dial_from_this_machine() {
    if !can_confine().await {
        return;
    }
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = server.local_addr().unwrap().port();
    for (confined, answer) in [(false, Some(0)), (true, None)] {
        let rig = rig_with(OnDown::FailClosed, &["home"], |route| {
            route.confined = confined
        })
        .await;
        let args = start(&rig).await;
        assert_eq!(args.contains("--no-logs-no-support"), confined, "{args}");
        report(&rig, &[("home", true, true)]).await;
        let state = status(&rig);
        assert!(state.up && state.confined == confined, "{state:?}");
        assert_eq!(dialled(rig.port, to).await, answer, "confined: {confined}");
    }
    let refused = std::time::Duration::from_millis(200);
    server.accept().await.expect("the one that is not confined");
    assert!(
        tokio::time::timeout(refused, server.accept())
            .await
            .is_err(),
        "nothing from the confined one"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_confined_route_is_confined_again_with_each_daemon() {
    if !can_confine().await {
        return;
    }
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = server.local_addr().unwrap().port();
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| route.confined = true).await;
    start(&rig).await;
    report(&rig, &[("home", true, true)]).await;
    let pid = std::fs::read_to_string(rig.dir.join("tailscaled.pid")).unwrap();
    let first: libc::pid_t = pid.trim().parse().unwrap();
    // SAFETY: kill(2) on the daemon this rig started, which its worker has not reaped.
    unsafe { libc::kill(first, libc::SIGKILL) };
    tick_until(&rig, 100, |state| !state.up).await;
    tick_until(&rig, 100, |state| state.up).await;
    let pid = std::fs::read_to_string(rig.dir.join("tailscaled.pid")).unwrap();
    assert_ne!(pid.trim().parse(), Ok(first));
    assert_eq!(dialled(rig.port, to).await, None);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_confined_route_says_when_the_tailnet_requires_logs_and_comes_back_after() {
    if !can_confine().await {
        return;
    }
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| route.confined = true).await;
    start(&rig).await;
    report(&rig, &[("home", true, true)]).await;
    let running = std::fs::read_to_string(rig.dir.join("status.json")).unwrap();
    let mut asked: serde_json::Value = serde_json::from_str(&running).unwrap();
    asked["Self"]["CapMap"] = json!({"https://tailscale.com/cap/data-plane-audit-logs": null});
    write_state(&rig.dir, asked.clone());
    let state = tick_until(&rig, 50, |state| !state.up).await;
    assert_eq!(
        state.exit_nodes[0].online,
        Some(true),
        "the node still sees it"
    );
    let reason = state.reason.unwrap();
    assert!(reason.contains("network flow logs"), "{reason}");
    assert!(!gate_forwards(rig.port).await);

    // The node stops, as the daemon was told to, and then hears no more of the tailnet: it goes on
    // reporting what it last heard. Only starting it tells whether that still holds.
    let up_args = rig.dir.join("up.args");
    std::fs::remove_file(&up_args).unwrap();
    asked["BackendState"] = "Stopped".into();
    write_state(&rig.dir, asked);
    rig.egress.tick().await;
    let up = std::fs::read_to_string(&up_args).unwrap();
    assert!(up.contains("--shields-up"), "{up}");
    assert!(!up.contains("--auth-key"), "{up}");
    let state = status(&rig);
    assert!(!state.up && state.reason.unwrap().contains("network flow logs"));
    write_state(&rig.dir, serde_json::from_str(&running).unwrap());
    tick_until(&rig, 50, |state| state.up).await;

    // One that somebody stops by hand stays stopped.
    std::fs::remove_file(&up_args).unwrap();
    write_state(&rig.dir, json!({"BackendState": "Stopped"}));
    let state = tick_until(&rig, 50, |state| !state.up).await;
    assert_eq!(state.reason.as_deref(), Some("the route's node is Stopped"));
    rig.egress.tick().await;
    assert!(!up_args.exists());
}

#[tokio::test]
async fn a_daemons_log_is_moved_aside_when_it_has_grown_long() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    start(&rig).await;
    let (log, older) = ["tailscaled.log", "tailscaled.log.old"]
        .map(|name| rig.dir.join(name))
        .into();
    let long = vec![b'x'; 10 * 1024 * 1024 + 1];
    std::fs::write(&log, &long).unwrap();
    rig.egress.tick().await;
    assert_eq!(std::fs::metadata(&older).unwrap().len(), long.len() as u64);
    assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
    // A short one stays.
    std::fs::write(&log, "short").unwrap();
    rig.egress.tick().await;
    assert_eq!(std::fs::read(&log).unwrap(), b"short");
}

#[test]
fn a_confined_route_has_no_http_proxy_and_its_ports_hold_the_check_pages() {
    let refused = |change: fn(&mut RouteConfig)| {
        let mut config = WorkerConfig::default();
        let mut route = RouteConfig {
            exit_nodes: vec!["home".into()],
            socks5_port: 1055,
            ..RouteConfig::default()
        };
        change(&mut route);
        config.egress.routes.insert("home".into(), route);
        config.validate().err()
    };
    assert_eq!(refused(|route| route.confined = true), None);
    assert_eq!(refused(|route| route.ports = vec![443, 8443]), None);
    type Change = fn(&mut RouteConfig);
    let cases: [(Change, &str); 4] = [
        (
            |route| (route.confined, route.http_port) = (true, 1056),
            "http_port must be 0",
        ),
        (
            |route| (route.ports, route.http_port) = (vec![443], 1056),
            "http_port must be 0",
        ),
        (|route| route.ports = vec![8443], "ports must hold 443"),
        (
            |route| route.ports = vec![443, 0],
            "ports must be 1 to 65535",
        ),
    ];
    for (change, reason) in cases {
        let error = refused(change).expect(reason);
        assert!(error.contains(reason), "{error}");
    }
}

#[tokio::test]
async fn an_unknown_route_says_which_exist() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    let error = functions::status(
        &rig.egress,
        RouteInput {
            route: "office".into(),
        },
    )
    .unwrap_err();
    assert!(
        error.starts_with("unknown_route:") && error.contains("home"),
        "{error}"
    );
}

use tailscale::egress::Cause;
use tailscale::egress::functions::UseInput;

/// Ticks until the route's state passes `done`, for up to ten seconds.
async fn tick_until(rig: &Rig, pause_ms: u64, done: impl Fn(&RouteState) -> bool) -> RouteState {
    for _ in 0..(10_000 / pause_ms) {
        rig.egress.tick().await;
        if let Some(state) = rig.egress.state("home")
            && done(&state)
        {
            return state;
        }
        tokio::time::sleep(std::time::Duration::from_millis(pause_ms)).await;
    }
    panic!(
        "the route never reached the state: {:?}",
        rig.egress.state("home")
    );
}

/// The first pass that has the route's ports: something else on the machine can hold one of them
/// for a moment, and a later pass takes it then.
async fn first_pass(rig: &Rig) -> RouteState {
    tick_until(rig, 50, |state| {
        state.listening.socks && state.listening.http != Some(false)
    })
    .await
}

#[tokio::test]
async fn a_setting_a_route_does_not_have_keeps_that_route_down_and_is_named() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    let right = rig.config.load_full();
    let port = right.egress.routes["home"].socks5_port;

    let mut stored = right.to_json();
    stored["egress"]["routes"]["home"]["loked"] = json!(true);
    let wrong = WorkerConfig::from_json(&stored).expect("the rest of the settings holds");
    rig.config.store(Arc::new(wrong));
    rig.egress.tick().await;
    let state = status(&rig);
    assert!(!state.up && !state.daemon, "{state:?}");
    let reason = state.reason.unwrap();
    assert!(reason.contains("`loked`"), "{reason}");
    assert!(!gate_forwards(port).await);

    rig.config.store(right);
    tick_until(&rig, 50, |state| state.up).await;
}

/// Signs the route in, with its daemon reporting `peers`; up once this returns when one of them is
/// an exit node online and in use.
async fn bring_up(rig: &Rig, peers: &[(&str, bool, bool)]) {
    start(rig).await;
    report(rig, peers).await;
}

/// Has the daemon report `peers`, and passes until the worker has taken that in: up when one of
/// them is online and in use.
async fn report(rig: &Rig, peers: &[(&str, bool, bool)]) {
    write_status(&rig.dir, peers).await;
    if peers.iter().any(|(_, online, in_use)| *online && *in_use) {
        // The bus may tell the worker of the change after a pass has read it.
        tick_until(rig, 50, |state| state.up).await;
    } else {
        rig.egress.tick().await;
    }
}

/// Passes until the route's daemon has started, and returns its arguments. A pass that could
/// not start it is retried by the next, as the worker does: on macOS a process another test
/// starts at that moment can inherit a just-closed listener for a while.
async fn start(rig: &Rig) -> String {
    let started = rig.dir.join("tailscaled.args");
    // Started, and the worker follows its bus (a watch that begins closes the gate once).
    let watched = rig.dir.join("bus.connected");
    for _ in 0..100 {
        rig.egress.tick().await;
        for _ in 0..25 {
            if watched.exists()
                && let Ok(args) = std::fs::read_to_string(&started)
            {
                return args;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
    panic!("the daemon never started: {:?}", rig.egress.state("home"));
}

#[tokio::test]
async fn with_probes_on_a_route_is_up_only_after_one_passes_and_a_dead_node_is_left() {
    let rig = rig_with(OnDown::FailOver, &["home", "hub"], |r| {
        r.probe_seconds = 1;
        r.probe_failures = 2;
    })
    .await;
    bring_up(&rig, &[("home", true, true), ("hub", true, false)]).await;
    // Up once a probe through home has passed (the stand-in's proxy may still be starting).
    tick_until(&rig, 100, |s| s.up).await;

    // home still looks online, but the check page stops answering through it.
    rig.check.reset().await;
    Mock::given(method("GET"))
        .and(path("/ip"))
        .respond_with(ResponseTemplate::new(502))
        .mount(&rig.check)
        .await;
    let state = tick_until(&rig, 1100, |s| s.cause == Cause::ProbeFailed).await;
    assert!(!state.up);

    // The next pass moves to hub.
    rig.egress.tick().await;
    let set = std::fs::read_to_string(rig.dir.join("set.args")).unwrap();
    assert!(
        set.lines()
            .last()
            .unwrap()
            .contains("--exit-node=100.64.0.2"),
        "{set}"
    );
    assert_eq!(status(&rig).cause, Cause::SwitchedOver);
}

#[tokio::test]
async fn a_change_made_outside_the_worker_is_reported_and_put_back() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, false)]).await;
    report(&rig, &[("home", true, true), ("hub", true, false)]).await;
    assert!(status(&rig).up);

    // Someone points the route's daemon at hub.
    write_status(&rig.dir, &[("home", true, false), ("hub", true, true)]).await;
    rig.egress.tick().await;
    let state = status(&rig);
    assert!(!state.up);
    assert_eq!(state.cause, Cause::Outside);
    let set = std::fs::read_to_string(rig.dir.join("set.args")).unwrap();
    assert!(
        set.lines()
            .last()
            .unwrap()
            .contains("--exit-node=100.64.0.1"),
        "put back: {set}"
    );
}

#[tokio::test]
async fn an_exit_node_chosen_by_hand_holds_and_can_be_released() {
    let rig = rig(OnDown::FailClosed, &["home", "hub"]).await;
    bring_up(&rig, &[("home", true, true), ("hub", true, false)]).await;
    assert!(status(&rig).up);

    let refused = functions::use_exit_node(
        &rig.egress,
        UseInput {
            route: "home".into(),
            exit_node: Some("office".into()),
            hold_minutes: None,
        },
    )
    .await
    .unwrap_err();
    assert!(refused.starts_with("invalid_request:"), "{refused}");

    let state = functions::use_exit_node(
        &rig.egress,
        UseInput {
            route: "home".into(),
            exit_node: Some("hub".into()),
            hold_minutes: Some(30),
        },
    )
    .await
    .unwrap();
    assert_eq!(state.exit_node.name, "hub");
    assert_eq!(state.cause, Cause::ByHand);
    let set = std::fs::read_to_string(rig.dir.join("set.args")).unwrap();
    assert!(
        set.lines()
            .last()
            .unwrap()
            .contains("--exit-node=100.64.0.2"),
        "{set}"
    );

    // It holds although `home` is first in the list and online; released, the route goes back.
    report(&rig, &[("home", true, false), ("hub", true, true)]).await;
    assert_eq!(status(&rig).exit_node.name, "hub");
    let state = functions::use_exit_node(
        &rig.egress,
        UseInput {
            route: "home".into(),
            exit_node: None,
            hold_minutes: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(state.exit_node.name, "home", "{state:?}");
}

#[tokio::test]
async fn a_route_can_have_an_http_proxy_behind_the_same_gate() {
    let http_port = route_port();
    let rig = rig_with(OnDown::FailClosed, &["home"], |r| r.http_port = http_port).await;
    let args = start(&rig).await;
    assert!(
        args.contains("--outbound-http-proxy-listen=127.0.0.1:"),
        "{args}"
    );
    assert!(!gate_forwards(http_port).await, "refused while down");
    report(&rig, &[("home", true, true)]).await;
    let state = status(&rig);
    assert_eq!(
        state.http_proxy,
        Some(format!("http://127.0.0.1:{http_port}"))
    );
    assert!(gate_forwards(http_port).await);
    assert!(state.up);

    // The worker no longer holds the route's HTTP port (here: the settings name another one, not
    // bound yet): programs may send through it, so the route is not up.
    let mut settings = (**rig.config.load()).clone();
    settings.egress.routes.get_mut("home").unwrap().http_port = route_port();
    rig.config.store(Arc::new(settings));
    let state = status(&rig);
    assert_eq!(state.listening.http, Some(false));
    assert!(!state.up, "{state:?}");
    assert_eq!(
        state.reason.as_deref(),
        Some("the worker does not hold the route's ports now")
    );
}

#[tokio::test]
async fn a_route_without_its_key_starts_nothing_and_asks_once_a_minute() {
    let rig = rig_with(OnDown::FailClosed, &["home"], |r| {
        r.auth_key = "secret://NOT_THERE".into();
    })
    .await;
    first_pass(&rig).await;
    rig.egress.tick().await;
    let state = status(&rig);
    assert!(!state.up);
    assert!(!state.daemon, "no daemon runs");
    assert!(
        state
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("nothing is started"),
        "{state:?}"
    );
    assert!(
        !rig.dir.join("tailscaled.args").exists(),
        "no daemon was started"
    );
    // Its port is the worker's already, and refuses.
    assert!(state.listening.socks, "{state:?}");
    assert_eq!(state.listening.http, None, "the route has no HTTP gate");
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", rig.port)).is_err(),
        "no other process can take the route's port"
    );
    assert!(!gate_forwards(rig.port).await, "refused");
    let asked = rig
        .engine
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(f, _)| f == "secrets::resolve")
        .count();
    assert_eq!(asked, 1, "the key is looked for once, not on every pass");
}

#[tokio::test]
async fn a_route_whose_settings_change_goes_down_before_it_comes_back() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    assert!(status(&rig).up);

    let mut changed = (**rig.config.load()).clone();
    let route = changed.egress.routes.get_mut("home").unwrap();
    route.exit_nodes.push("hub".into());
    rig.config.store(Arc::new(changed));
    let restarting = json!([{"name": "home", "online": null}, {"name": "hub", "online": null}]);
    assert_eq!(json!(status(&rig).exit_nodes), restarting);
    rig.egress.tick().await;

    let events = rig.events.lock().unwrap();
    let reason = "the route's settings changed; it is starting again";
    let restarted = events
        .iter()
        .find(|e| !e.up && e.reason.as_deref() == Some(reason))
        .expect("the restart is published as down first");
    assert_eq!(json!(restarted.exit_nodes), restarting);
}

#[tokio::test]
async fn a_daemon_left_by_a_killed_worker_is_stopped_before_the_next_start() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    std::fs::create_dir_all(&rig.dir).unwrap();
    let mut stale = std::process::Command::new(fakes().join("tailscaled"))
        .arg(format!("--statedir={}", rig.dir.display()))
        .arg(format!("--socks5-server=127.0.0.1:{}", free_port()))
        .spawn()
        .unwrap();
    std::fs::write(rig.dir.join("tailscaled.pid"), stale.id().to_string()).unwrap();
    read_when_written(rig.dir.join("tailscaled.args")).await;
    std::fs::remove_file(rig.dir.join("tailscaled.args")).unwrap();

    first_pass(&rig).await;
    let mut stopped = false;
    for _ in 0..40 {
        if stale.try_wait().unwrap().is_some() {
            stopped = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(stopped, "the stale daemon was stopped");
    let pid = std::fs::read_to_string(rig.dir.join("tailscaled.pid")).unwrap();
    assert_ne!(
        pid.trim(),
        stale.id().to_string(),
        "the new daemon's pid is recorded"
    );
}

#[tokio::test]
async fn shutdown_stops_the_daemon_frees_every_port_and_starts_nothing_after() {
    let http = route_port();
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| {
        route.http_port = http;
    })
    .await;
    start(&rig).await;
    let pid = daemon_gone::pid(&rig.dir).expect("the daemon's pid is kept");
    let inner = daemon_gone::ports(&rig.dir);
    assert_eq!(inner.len(), 2, "the daemon's SOCKS5 and HTTP proxies");
    assert!(daemon_gone::alive(pid));
    for port in [rig.port, http] {
        assert!(daemon_gone::listened_on(port), "the worker holds {port}");
    }

    rig.egress.shutdown().await;
    assert!(rig.egress.stopping());
    assert!(!daemon_gone::alive(pid), "the daemon is stopped and reaped");
    assert!(
        !rig.dir.join("tailscaled.pid").exists(),
        "its pidfile goes, so the next start has nothing to stop"
    );
    for port in inner {
        daemon_gone::assert_free(port);
    }
    for port in [rig.port, http] {
        daemon_gone::assert_free(port);
    }

    // A second call does nothing, and a pass after it starts no daemon and binds no port.
    std::fs::remove_file(rig.dir.join("tailscaled.args")).unwrap();
    rig.egress.shutdown().await;
    rig.egress.tick().await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        !rig.dir.join("tailscaled.args").exists(),
        "no daemon started"
    );
    assert!(!rig.dir.join("tailscaled.pid").exists());
    assert!(!daemon_gone::listened_on(rig.port), "no gate port bound");
    assert!(!status(&rig).up);
}

/// From now on the route's CLI takes 30 seconds over every `command`, and says when one has begun
/// (`<command>.waiting`), as a CLI whose daemon does not answer would.
fn slow_cli(rig: &Rig, command: &str) {
    std::fs::create_dir_all(&rig.root).unwrap();
    let script = rig.root.join(format!("slow-{command}"));
    std::os::unix::fs::symlink(fakes().join("tailscale"), &script).unwrap();
    let mut settings = (*rig.config.load_full()).clone();
    settings.tailscale_binary = script.display().to_string();
    rig.config.store(Arc::new(settings));
}

#[tokio::test]
async fn shutdown_cuts_short_a_pass_a_function_started() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    let pid = daemon_gone::pid(&rig.dir).expect("the daemon's pid is kept");
    // A pass `egress::use` starts, held up by a CLI call longer than a supervisor waits.
    slow_cli(&rig, "status");
    let egress = rig.egress.clone();
    let using = tokio::spawn(async move {
        functions::use_exit_node(
            &egress,
            UseInput {
                route: "home".into(),
                exit_node: None,
                hold_minutes: None,
            },
        )
        .await
    });
    read_when_written(rig.dir.join("status.waiting")).await;

    let began = std::time::Instant::now();
    rig.egress.shutdown().await;
    let took = began.elapsed();
    assert!(
        took < std::time::Duration::from_secs(5),
        "the shutdown waited on the function's pass: {took:?}"
    );
    tokio::time::timeout(std::time::Duration::from_secs(1), using)
        .await
        .expect("the function's call returns once its pass is cut short")
        .unwrap()
        .unwrap();
    assert!(!daemon_gone::alive(pid), "the daemon is stopped and reaped");
    assert!(!rig.dir.join("tailscaled.pid").exists());
    daemon_gone::assert_free(rig.port);
}

/// Opens a connection through the route's gate and has the daemon's proxy greet it.
async fn open_through_gate(port: u16) -> tokio::net::TcpStream {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    stream.write_all(&[5, 1, 0]).await.unwrap();
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply, [5, 0], "the gate forwarded the greeting");
    stream
}

/// Whether the far end closed `stream` within two seconds.
async fn closed(stream: &mut tokio::net::TcpStream) -> bool {
    let mut byte = [0u8; 1];
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(2), stream.read(&mut byte)).await,
        Ok(Ok(0)) | Ok(Err(_))
    )
}

#[tokio::test]
async fn a_connection_already_open_is_cut_when_the_route_goes_down() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    assert!(status(&rig).up);
    let mut open = open_through_gate(rig.port).await;

    // The exit node goes offline: the connection made while it was up must not go on.
    write_status(&rig.dir, &[("home", false, true)]).await;
    rig.egress.tick().await;
    assert!(!status(&rig).up);
    assert!(closed(&mut open).await, "the open connection was cut");
    assert!(!gate_forwards(rig.port).await);
}

#[tokio::test]
async fn a_node_that_must_sign_in_again_is_down_before_it_does() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    assert!(status(&rig).up);
    let mut open = open_through_gate(rig.port).await;

    // Its key expired, or its device was removed: the node needs to sign in again.
    write_state(&rig.dir, json!({"BackendState": "NeedsLogin"}));
    // The bus closes the gate at once, before any pass reads the daemon.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(
        closed(&mut open).await,
        "the open connection was cut by the bus"
    );
    rig.egress.tick().await;
    let state = status(&rig);
    assert!(!state.up);
    assert_eq!(state.exit_node.name, "home", "still the route's exit node");
    assert_eq!(state.exit_nodes[0].online, None);
    assert!(closed(&mut open).await, "the open connection was cut");
    assert!(!gate_forwards(rig.port).await);
}

#[tokio::test]
async fn an_outside_switch_to_another_of_the_routes_nodes_is_put_back() {
    let rig = rig(OnDown::FailOver, &["home", "hub"]).await;
    bring_up(&rig, &[("home", true, false), ("hub", true, false)]).await;
    report(&rig, &[("home", true, true), ("hub", true, false)]).await;
    assert!(status(&rig).up, "{:?}", status(&rig));

    // Someone points the route's daemon at hub, which is in the route's own list.
    write_status(&rig.dir, &[("home", true, false), ("hub", true, true)]).await;
    rig.egress.tick().await;
    let state = status(&rig);
    assert!(!state.up, "not up on a choice the worker did not make");
    assert_eq!(state.cause, Cause::Outside);
    let set = std::fs::read_to_string(rig.dir.join("set.args")).unwrap();
    assert!(
        set.lines()
            .last()
            .unwrap()
            .contains("--exit-node=100.64.0.1"),
        "put back: {set}"
    );
}

#[tokio::test]
async fn an_exit_node_change_cuts_connections_before_the_next_pass() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    assert!(status(&rig).up);
    let mut open = open_through_gate(rig.port).await;

    // Something points the route's daemon elsewhere; no pass runs.
    write_status(&rig.dir, &[("home", true, false), ("hub", true, true)]).await;
    assert!(closed(&mut open).await, "cut on the daemon's word alone");
    assert!(!gate_forwards(rig.port).await);
}

#[tokio::test]
async fn a_changed_state_folder_restarts_the_route_there() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    assert!(status(&rig).up);

    let moved = rig.root.join("moved");
    let mut next = (*rig.config.load_full()).clone();
    next.egress.state_dir = moved.display().to_string();
    rig.config.store(Arc::new(next));
    rig.egress.tick().await;
    assert!(!status(&rig).up, "down until the new daemon is up");
    let args = moved.join("home").join("tailscaled.args");
    // As the worker does, later passes retry a start that found its port held: on macOS a
    // process another test starts at that moment can inherit the old listener for a while.
    for _ in 0..100 {
        if args.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        rig.egress.tick().await;
    }
    assert!(args.exists(), "not restarted: {:?}", status(&rig));
}

#[tokio::test]
async fn an_exit_node_that_stops_offering_its_routes_closes_the_gate_at_once() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    assert!(status(&rig).up);
    let mut open = open_through_gate(rig.port).await;

    // Still in use and online, but its exit routes are gone (unapproved, or turned off): the
    // daemon would dial directly. No pass runs.
    write_state(
        &rig.dir,
        json!({"BackendState": "Running", "Peer": {"nodekey:0": {
            "HostName": "home", "DNSName": "home.example.ts.net.", "TailscaleIPs": ["100.64.0.1"],
            "Online": true, "ExitNodeOption": false, "ExitNode": true}}}),
    );
    assert!(closed(&mut open).await, "cut on the bus's word");
    assert!(!gate_forwards(rig.port).await);
    rig.egress.tick().await;
    assert!(!status(&rig).up, "and a pass keeps it down");
}

#[tokio::test]
async fn an_exit_node_named_by_its_host_name_is_set_by_its_address() {
    let rig = rig(OnDown::FailClosed, &["raspberrypi"]).await;
    start(&rig).await;
    // Renamed in the admin console: its MagicDNS name is not its OS host name, and the CLI
    // knows it only by the MagicDNS name or an address.
    write_state(
        &rig.dir,
        json!({"BackendState": "Running", "Peer": {"nodekey:0": {
            "HostName": "raspberrypi", "DNSName": "home-router.example.ts.net.",
            "TailscaleIPs": ["100.64.0.9", "fd7a:115c:a1e0::9"],
            "Online": true, "ExitNodeOption": true, "ExitNode": false}}}),
    );
    rig.egress.tick().await;
    let set = std::fs::read_to_string(rig.dir.join("set.args")).unwrap();
    assert!(
        set.lines()
            .last()
            .unwrap()
            .contains("--exit-node=100.64.0.9"),
        "{set}"
    );
}

#[tokio::test]
async fn a_route_daemon_takes_the_wireguard_port_it_was_given_and_says_it_runs() {
    let rig = rig_with(OnDown::FailClosed, &["home"], |r| r.wireguard_port = 41642).await;
    let args = start(&rig).await;
    assert!(args.contains("--port=41642"), "{args}");
    rig.egress.tick().await;
    assert!(status(&rig).daemon, "the route's daemon runs");
}

#[tokio::test]
async fn a_route_whose_port_another_process_holds_never_opens_until_it_is_freed() {
    let http_port = route_port();
    let rig = rig_with(OnDown::FailClosed, &["home"], |r| r.http_port = http_port).await;
    let squatter = take(http_port).await;
    let state = tick_until(&rig, 50, |state| state.listening.socks).await;
    assert!(!state.up && !state.daemon, "{state:?}");
    assert_eq!(
        state.reason,
        Some(format!("port {http_port} is held by another process"))
    );
    assert!(state.listening.socks, "the free port is held all the same");
    assert_eq!(state.listening.http, Some(false));
    assert!(!rig.dir.join("tailscaled.args").exists(), "no daemon");

    // Freed: a later pass takes it, and the route starts.
    drop(squatter);
    start(&rig).await;
    report(&rig, &[("home", true, true)]).await;
    let state = status(&rig);
    assert!(state.up, "{state:?}");
    assert_eq!(state.listening.http, Some(true));
    assert!(gate_forwards(http_port).await);
}

#[tokio::test]
async fn a_route_whose_port_changes_lets_go_of_the_old_one() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    assert!(status(&rig).up);
    let old = rig.port;
    let moved = route_port();
    let mut next = (*rig.config.load_full()).clone();
    next.egress.routes.get_mut("home").unwrap().socks5_port = moved;
    rig.config.store(Arc::new(next));
    let state = tick_until(&rig, 50, |state| state.listening.socks).await;
    assert!(!state.up, "down until the new daemon is up");
    assert_eq!(state.proxy, format!("socks5h://127.0.0.1:{moved}"));
    // As in `a_changed_state_folder_restarts_the_route_there`: a process another test starts
    // at that moment can inherit the old listener for a while.
    let mut free = false;
    for _ in 0..100 {
        if std::net::TcpListener::bind(("127.0.0.1", old)).is_ok() {
            free = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(free, "the old port is free");
}

/// This machine's own public address, as the check page answers a fetch without the route.
const OWN_ADDRESS: &str = "192.0.2.200";

/// What `verify` says for the route, with the check page answering `address` through the route
/// and [`OWN_ADDRESS`] straight from this machine.
async fn verify_seeing(rig: &Rig, address: &str) -> functions::VerifyOutput {
    verify_seeing_direct(rig, address, Some(OWN_ADDRESS)).await
}

/// What `verify` says when the check page answers `address` to the fetch through the route (it
/// comes first) and `direct` to the fetch straight from this machine (`None`: it fails).
async fn verify_seeing_direct(
    rig: &Rig,
    address: &str,
    direct: Option<&str>,
) -> functions::VerifyOutput {
    rig.check.reset().await;
    Mock::given(method("GET"))
        .and(path("/ip"))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!("{address}\n")))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&rig.check)
        .await;
    let then = match direct {
        Some(direct) => ResponseTemplate::new(200).set_body_string(format!("{direct}\n")),
        None => ResponseTemplate::new(503),
    };
    Mock::given(method("GET"))
        .and(path("/ip"))
        .respond_with(then)
        .mount(&rig.check)
        .await;
    functions::verify(
        &rig.egress,
        RouteInput {
            route: "home".into(),
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn verify_holds_the_seen_address_against_the_routes_list() {
    let rig = rig_with(OnDown::FailClosed, &["home"], |r| {
        r.expect_addresses = vec!["198.51.100.7".into(), "198.51.100.9".into()];
    })
    .await;
    bring_up(&rig, &[("home", true, true)]).await;
    assert!(status(&rig).up);

    let verified = verify_seeing(&rig, "198.51.100.7").await;
    assert!(verified.ok, "{verified:?}");
    assert_eq!(verified.expected_by, Some(ExpectedBy::List));
    assert_eq!(verified.reason, None);
    assert_eq!(verified.direct_address.as_deref(), Some(OWN_ADDRESS));

    // The exit node leaves from this machine's own address: listed, and still not proven.
    let verified = verify_seeing_direct(&rig, "198.51.100.7", Some("198.51.100.7")).await;
    assert!(!verified.ok, "{verified:?}");
    assert_eq!(verified.direct_address.as_deref(), Some("198.51.100.7"));
    assert_eq!(
        verified.reason.as_deref(),
        Some(functions::SAME_AS_DIRECT),
        "the exit node cannot be told apart"
    );

    // The fetch without the route fails: an address the route's list names still passes, and the
    // answer says so.
    let verified = verify_seeing_direct(&rig, "198.51.100.7", None).await;
    assert!(verified.ok, "{verified:?}");
    assert_eq!(verified.direct_address, None);
    assert!(
        verified
            .direct_note
            .as_deref()
            .is_some_and(|note| note.contains("could not be fetched straight")),
        "{verified:?}"
    );

    // An IPv6 address through the route is never held against this machine's IPv4 one: the
    // check page here has only an IPv4 address, so there is nothing to compare.
    let verified = verify_seeing(&rig, "2001:db8::7").await;
    assert_eq!(verified.direct_address, None, "{verified:?}");
    assert_eq!(
        verified.direct_note.as_deref(),
        Some(
            "the route's address is IPv6 and check_url has no IPv6 address to fetch it over from this machine, so the two cannot be compared"
        )
    );

    // Written another way, it is the same address.
    let verified = verify_seeing(&rig, "::ffff:198.51.100.7").await;
    assert!(verified.ok, "{verified:?}");

    // A page that answers something else proves nothing.
    let verified = verify_seeing(&rig, "<html>").await;
    assert!(
        !verified.ok && verified.address_seen.is_none(),
        "{verified:?}"
    );

    let verified = verify_seeing(&rig, "198.51.100.8").await;
    assert!(!verified.ok);
    assert_eq!(verified.expected_by, Some(ExpectedBy::List));
    assert_eq!(verified.address_seen.as_deref(), Some("198.51.100.8"));
    assert_eq!(
        verified.reason.as_deref(),
        Some(
            "`198.51.100.8` is not one of the addresses this route expects (198.51.100.7, 198.51.100.9)"
        )
    );
}

#[tokio::test]
async fn without_a_list_verify_holds_the_seen_address_against_the_exit_nodes_endpoints() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    start(&rig).await;
    // The exit node in use, as the route's own node sees it: a public endpoint among private
    // and Tailscale ones.
    write_state(
        &rig.dir,
        json!({"BackendState": "Running", "Peer": {"nodekey:0": {
            "HostName": "home", "DNSName": "home.example.ts.net.", "TailscaleIPs": ["100.64.0.1"],
            "Online": true, "ExitNodeOption": true, "ExitNode": true,
            "CurAddr": "1.2.3.4:41641",
            "Addrs": ["192.168.1.20:41641", "1.2.3.4:41641", "[fd7a:115c:a1e0::1]:41641"]}}}),
    );
    tick_until(&rig, 50, |state| state.up).await;

    let verified = verify_seeing(&rig, "1.2.3.4").await;
    assert!(verified.ok, "{verified:?}");
    assert_eq!(verified.expected_by, Some(ExpectedBy::Tailnet));

    // This machine and the exit node share one public address: the tailnet's endpoint matches, and
    // proves nothing.
    let verified = verify_seeing_direct(&rig, "1.2.3.4", Some("::ffff:1.2.3.4")).await;
    assert!(!verified.ok, "{verified:?}");
    assert_eq!(verified.reason.as_deref(), Some(functions::SAME_AS_DIRECT));

    // Whether they do cannot be told when the fetch without the route fails: not proven.
    let verified = verify_seeing_direct(&rig, "1.2.3.4", None).await;
    assert!(
        !verified.ok && verified.direct_note.is_some(),
        "{verified:?}"
    );
    assert_eq!(verified.reason.as_deref(), Some(functions::NOT_COMPARED));

    let verified = verify_seeing(&rig, "5.6.7.8").await;
    assert!(!verified.ok);
    assert_eq!(verified.expected_by, Some(ExpectedBy::Tailnet));
    assert_eq!(
        verified.reason.as_deref(),
        Some("`5.6.7.8` is not a public endpoint the tailnet shows for `home` (1.2.3.4)")
    );

    // A private endpoint of the exit node proves nothing.
    let verified = verify_seeing(&rig, "192.168.1.20").await;
    assert!(!verified.ok, "{verified:?}");
}

#[tokio::test]
async fn a_relayed_exit_node_is_proven_by_the_network_map() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    start(&rig).await;
    let connected_at = |address: &str| {
        write_state(
            &rig.dir,
            json!({"BackendState": "Running", "Peer": {"nodekey:0": {
                "ID": "nExit", "HostName": "home", "DNSName": "home.example.ts.net.",
                "TailscaleIPs": ["100.64.0.1"], "Online": true, "ExitNodeOption": true,
                "ExitNode": true, "CurAddr": address}}}),
        );
    };
    let map = |id: &str| {
        let map = json!({"Peers": [{"StableID": id, "Endpoints": ["1.2.3.4:41641"]}]});
        std::fs::write(rig.dir.join("netmap.json"), map.to_string()).unwrap();
    };
    connected_at("");
    tick_until(&rig, 50, |state| state.up).await;

    let verified = verify_seeing(&rig, "1.2.3.4").await;
    assert!(
        !verified.ok && verified.expected_by.is_none(),
        "{verified:?}"
    );
    map("nOther");
    assert!(!verify_seeing(&rig, "1.2.3.4").await.ok);
    map("nExit");
    let verified = verify_seeing(&rig, "1.2.3.4").await;
    assert!(verified.ok, "{verified:?}");
    // The connection shows another address: the map's proves nothing.
    connected_at("5.6.7.8:41641");
    assert!(!verify_seeing(&rig, "1.2.3.4").await.ok);
}

#[tokio::test]
async fn verify_fails_when_the_route_changes_during_the_check() {
    let rig = rig_with(OnDown::FailOver, &["home", "office"], |route| {
        route.expect_addresses = vec!["198.51.100.7".into()];
    })
    .await;
    bring_up(&rig, &[("home", true, true), ("office", true, false)]).await;
    assert!(status(&rig).up);
    rig.check.reset().await;
    Mock::given(method("GET"))
        .and(path("/ip"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("198.51.100.7")
                .set_delay(std::time::Duration::from_millis(500)),
        )
        .mount(&rig.check)
        .await;
    let egress = rig.egress.clone();
    let check = tokio::spawn(async move {
        let route = "home".into();
        functions::verify(&egress, RouteInput { route }).await
    });
    let asked = async {
        while rig.check.received_requests().await.unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), asked)
        .await
        .expect("the page is asked through the route");
    // The gate closes for the change, which cuts the fetch or fails the check after it.
    write_status(&rig.dir, &[("home", true, false), ("office", true, true)]).await;
    let verified = check.await.unwrap().unwrap();
    assert!(!verified.ok, "{verified:?}");
}

#[tokio::test]
async fn verify_fails_when_the_route_goes_down_during_the_fetch_without_it() {
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| {
        route.expect_addresses = vec!["198.51.100.7".into()];
    })
    .await;
    bring_up(&rig, &[("home", true, true)]).await;
    rig.check.reset().await;
    let page = |address: &str| ResponseTemplate::new(200).set_body_string(address);
    Mock::given(method("GET"))
        .and(path("/ip"))
        .respond_with(page("198.51.100.7"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&rig.check)
        .await;
    Mock::given(method("GET"))
        .and(path("/ip"))
        .respond_with(page(OWN_ADDRESS).set_delay(std::time::Duration::from_millis(3000)))
        .mount(&rig.check)
        .await;
    let egress = rig.egress.clone();
    let check = tokio::spawn(async move {
        let route = "home".into();
        functions::verify(&egress, RouteInput { route }).await
    });
    let asked_twice = async {
        while rig.check.received_requests().await.unwrap().len() < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), asked_twice)
        .await
        .expect("the page is asked without the route");
    write_status(&rig.dir, &[("home", false, true)]).await;
    rig.egress.tick().await;
    assert!(!status(&rig).up);
    assert!(!check.is_finished(), "the route went down during the fetch");
    let verified = check.await.unwrap().unwrap();
    assert!(!verified.ok, "{verified:?}");
}

#[tokio::test]
async fn the_gate_is_closed_while_the_worker_switches_exit_nodes() {
    let rig = rig(OnDown::FailOver, &["home", "hub"]).await;
    bring_up(&rig, &[("home", true, true), ("hub", true, false)]).await;
    let mut open = open_through_gate(rig.port).await;
    slow_cli(&rig, "set");
    let egress = rig.egress.clone();
    let using = tokio::spawn(async move {
        let input = UseInput {
            route: "home".into(),
            exit_node: Some("hub".into()),
            hold_minutes: None,
        };
        functions::use_exit_node(&egress, input).await
    });
    // The daemon has not changed anything yet, so nothing but the worker closes the gate.
    read_when_written(rig.dir.join("set.waiting")).await;
    assert!(!status(&rig).up);
    assert!(closed(&mut open).await, "the open connection was cut");
    assert!(!gate_forwards(rig.port).await);
    rig.egress.shutdown().await;
    using.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_sign_in_cut_short_leaves_no_key_behind() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    // One left by a worker that was killed during a sign-in.
    std::fs::create_dir_all(&rig.dir).unwrap();
    std::fs::write(rig.dir.join("auth-key"), "tskey-auth-old").unwrap();
    slow_cli(&rig, "up");
    let egress = rig.egress.clone();
    // More than one, should the route's port be taken at first.
    let passes = tokio::spawn(async move {
        while !egress.stopping() {
            egress.tick().await;
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });
    read_when_written(rig.dir.join("up.waiting")).await;
    let key = std::fs::read_to_string(rig.dir.join("auth-key")).unwrap();
    assert_eq!(key, "tskey-auth-home-SECRET", "handed over as a file");
    rig.egress.shutdown().await;
    passes.await.unwrap();
    assert!(!rig.dir.join("auth-key").exists());
}

/// Holds `port`, waiting for it for five seconds at most: a process another test starts at that
/// moment can keep a listener just closed for a while.
async fn take(port: u16) -> std::net::TcpListener {
    for _ in 0..100 {
        if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", port)) {
            return listener;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("port {port} is never free");
}

#[tokio::test]
async fn a_crashed_daemon_takes_the_route_down_and_is_started_again() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    let mut open = open_through_gate(rig.port).await;
    let pid = daemon_gone::pid(&rig.dir).unwrap();
    // SAFETY: kill(2) on the route's own daemon, a child of this process not yet reaped.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    assert!(closed(&mut open).await, "the open connection was cut");
    // Another process takes the port its proxy had; the next daemon gets one of its own.
    let port = daemon_gone::ports(&rig.dir)[0];
    daemon_gone::assert_free(port);
    let _taken = take(port).await;
    let down = tick_until(&rig, 50, |state| !state.up && !state.daemon).await;
    assert!(down.reason.unwrap().contains("the route's daemon"));
    assert_eq!(down.exit_nodes[0].online, None);
    // It still reports the node running and its exit node in use, so the route comes back.
    tick_until(&rig, 50, |state| state.up).await;
    assert_ne!(daemon_gone::pid(&rig.dir).unwrap(), pid);
}

#[tokio::test]
async fn a_removed_route_stops_its_daemon_and_frees_its_port() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    let pid = daemon_gone::pid(&rig.dir).unwrap();
    let mut settings = (*rig.config.load_full()).clone();
    settings.egress.routes.clear();
    rig.config.store(Arc::new(settings));
    rig.egress.tick().await;
    assert!(!daemon_gone::alive(pid));
    daemon_gone::assert_free(rig.port);
    assert!(rig.egress.state("home").is_none());
    let events = rig.events.lock().unwrap();
    let last = events.last().unwrap();
    assert!(
        !last.up && !last.daemon && !last.listening.socks,
        "{last:?}"
    );
    assert_eq!(last.reason.as_deref(), Some("the route was removed"));
    assert_eq!(
        json!(last.exit_nodes),
        json!([{"name": "home", "online": null}])
    );
}

#[tokio::test]
async fn a_route_has_joined_once_its_node_ran_and_not_before() {
    use tailscale::egress::routes::{self, ListInput};
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    start(&rig).await;
    // As tailscaled writes it when it starts, signed in or not.
    std::fs::write(rig.dir.join("tailscaled.state"), "{}").unwrap();
    rig.egress.tick().await;
    assert!(!routes::list(&rig.egress, ListInput {}).routes[0].joined);
    report(&rig, &[("home", true, true)]).await;
    let routes = routes::list(&rig.egress, ListInput {}).routes;
    assert!(routes[0].joined);
    assert_eq!(
        routes[0].state.as_ref().unwrap().exit_nodes,
        status(&rig).exit_nodes
    );
}

#[tokio::test]
async fn a_key_named_anew_is_looked_for_at_once() {
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| {
        route.auth_key = "secret://NOT_THERE".into();
    })
    .await;
    let reason = first_pass(&rig).await.reason.unwrap();
    assert!(reason.contains("NOT_THERE"), "{reason}");
    let mut settings = (*rig.config.load_full()).clone();
    settings.egress.routes.get_mut("home").unwrap().auth_key = "secret://HOME_EGRESS_KEY".into();
    rig.config.store(Arc::new(settings));
    start(&rig).await;
}

#[tokio::test]
async fn a_failed_sign_in_keeps_its_reason_and_is_published_once() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    start(&rig).await;
    // The next sign-in is refused, as by an expired key.
    std::fs::write(rig.dir.join("up.refuse"), "").unwrap();
    let mut settings = (*rig.config.load_full()).clone();
    settings.egress.routes.get_mut("home").unwrap().hostname = "again".into();
    rig.config.store(Arc::new(settings));
    let refused = |state: &RouteState| {
        state
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("invalid key"))
    };
    tick_until(&rig, 50, refused).await;
    let published = rig.events.lock().unwrap().len();
    for _ in 0..3 {
        rig.egress.tick().await;
        assert!(refused(&status(&rig)), "{:?}", status(&rig));
    }
    assert_eq!(rig.events.lock().unwrap().len(), published);
}

#[tokio::test]
async fn a_route_with_one_exit_node_is_back_once_a_probe_passes_again() {
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| {
        route.probe_seconds = 1;
        route.probe_failures = 1;
    })
    .await;
    bring_up(&rig, &[("home", true, true)]).await;
    let answers = async |code: u16| {
        rig.check.reset().await;
        Mock::given(method("GET"))
            .and(path("/ip"))
            .respond_with(ResponseTemplate::new(code))
            .mount(&rig.check)
            .await;
    };
    answers(502).await;
    let state = tick_until(&rig, 200, |state| !state.up).await;
    assert_eq!(state.cause, Cause::ProbeFailed);
    rig.egress.tick().await;
    assert!(status(&rig).reason.unwrap().contains("passes no traffic"));
    // Well within switch_back_minutes, which is for moving between exit nodes.
    answers(200).await;
    tick_until(&rig, 50, |state| state.up).await;
}

#[tokio::test]
async fn a_state_folder_too_deep_for_a_socket_says_so() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    let mut settings = (*rig.config.load_full()).clone();
    settings.egress.state_dir = rig.root.join("deep".repeat(30)).display().to_string();
    rig.config.store(Arc::new(settings));
    let state = first_pass(&rig).await;
    assert!(!state.up && !state.daemon);
    let reason = state.reason.unwrap();
    assert!(reason.contains("egress.state_dir"), "{reason}");
}

#[tokio::test]
async fn a_daemon_whose_http_proxy_may_have_dialled_directly_is_replaced() {
    let http = route_port();
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| {
        route.http_port = http
    })
    .await;
    bring_up(&rig, &[("home", true, true)]).await;
    let first = daemon_gone::pid(&rig.dir).unwrap();
    let mut open = open_through_gate(http).await;
    // The exit node withdraws its routes, and offers them again.
    write_state(
        &rig.dir,
        json!({"BackendState": "Running", "Peer": {"nodekey:0": {
            "HostName": "home", "DNSName": "home.example.ts.net.", "TailscaleIPs": ["100.64.0.1"],
            "Online": true, "ExitNodeOption": false, "ExitNode": true}}}),
    );
    assert!(closed(&mut open).await);
    report(&rig, &[("home", true, true)]).await;
    let second = daemon_gone::pid(&rig.dir).unwrap();
    assert_ne!(first, second);
    assert!(!daemon_gone::alive(first));
    // Once is enough.
    rig.egress.tick().await;
    assert!(status(&rig).up);
    assert_eq!(daemon_gone::pid(&rig.dir).unwrap(), second);
}

#[tokio::test]
async fn an_exit_node_cleared_from_outside_replaces_the_daemon_when_only_a_pass_sees_it() {
    let http = route_port();
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| {
        route.http_port = http
    })
    .await;
    bring_up(&rig, &[("home", true, true)]).await;
    let first = daemon_gone::pid(&rig.dir).unwrap();
    // The bus is slow to tell the watch: the pass that reads it comes first.
    std::fs::write(rig.dir.join("bus.hold"), "").unwrap();
    write_state(
        &rig.dir,
        json!({"BackendState": "Running", "Peer": {"nodekey:0": {
            "HostName": "home", "DNSName": "home.example.ts.net.", "TailscaleIPs": ["100.64.0.1"],
            "Online": true, "ExitNodeOption": true, "ExitNode": false}}}),
    );
    rig.egress.tick().await;
    assert!(!status(&rig).up);
    report(&rig, &[("home", true, true)]).await;
    assert_ne!(daemon_gone::pid(&rig.dir).unwrap(), first);
}

async fn exit_nodes(rig: &Rig) -> functions::ExitNodesOutput {
    let route = "home".into();
    functions::exit_nodes(&rig.egress, RouteInput { route })
        .await
        .unwrap()
}

#[tokio::test]
async fn a_route_lists_the_exit_nodes_its_own_node_sees() {
    let rig = rig(OnDown::FailOver, &["home", "twin", "twin.example.ts.net"]).await;
    let before = exit_nodes(&rig).await;
    assert!(before.exit_nodes.is_empty());
    assert_eq!(
        before.reason.as_deref(),
        Some("the route's node does not run")
    );

    start(&rig).await;
    let signed_out = exit_nodes(&rig).await;
    assert_eq!(
        signed_out.reason.as_deref(),
        Some("the route's node is not connected to its tailnet")
    );

    let peer = |host: &str, dns: &str, ip: &str, online: bool, offers: bool, in_use: bool| {
        json!({"HostName": host, "DNSName": format!("{dns}.example.ts.net."), "TailscaleIPs": [ip],
               "Online": online, "ExitNodeOption": offers, "ExitNode": in_use})
    };
    write_state(
        &rig.dir,
        json!({"BackendState": "Running", "Peer": {
            "nodekey:1": peer("twin", "twin-1", "100.64.0.4", true, true, false),
            "nodekey:2": peer("home", "home", "100.64.0.1", true, true, true),
            "nodekey:3": peer("laptop", "laptop", "100.64.0.2", true, false, false),
            "nodekey:4": peer("twin", "twin", "100.64.0.3", false, true, false),
        }}),
    );
    let seen = exit_nodes(&rig).await;
    assert_eq!(seen.reason, None);
    // Without the laptop, which offers nothing. `twin` alone names two devices, so it lists none.
    let seen: Vec<_> = seen
        .exit_nodes
        .iter()
        .map(|n| {
            let dns = n.dns_name.as_str();
            (dns, n.online, n.in_use, n.listed_as.as_deref())
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("home.example.ts.net", true, true, Some("home")),
            ("twin-1.example.ts.net", true, false, None),
            (
                "twin.example.ts.net",
                false,
                false,
                Some("twin.example.ts.net")
            ),
        ]
    );

    // The node answers, and no device offers itself.
    write_status(&rig.dir, &[]).await;
    let none = exit_nodes(&rig).await;
    assert!(none.exit_nodes.is_empty() && none.reason.is_none());

    // The node runs, and the CLI that asks it cannot.
    let mut settings = (*rig.config.load_full()).clone();
    settings.tailscale_binary = rig.root.join("missing").display().to_string();
    rig.config.store(Arc::new(settings));
    let reason = exit_nodes(&rig).await.reason.unwrap();
    assert!(
        reason.starts_with("could not run the Tailscale CLI:"),
        "{reason}"
    );

    let route = "office".into();
    let error = functions::exit_nodes(&rig.egress, RouteInput { route }).await;
    assert!(error.unwrap_err().starts_with("unknown_route:"));
}

/// How many exit node changes the daemon's bus has told the worker of.
fn bus_changes(rig: &Rig) -> usize {
    std::fs::read_to_string(rig.dir.join("bus.changes")).map_or(0, |told| told.lines().count())
}

/// Waits until the bus has told of `count` changes, and the worker has had time to read that.
async fn bus_told(rig: &Rig, count: usize) {
    for _ in 0..500 {
        if bus_changes(rig) >= count {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the bus told of {} changes, not {count}", bus_changes(rig));
}

/// Every published state's `up`, from the `from`th on.
fn ups_since(rig: &Rig, from: usize) -> Vec<bool> {
    let events = rig.events.lock().unwrap();
    events[from..].iter().map(|state| state.up).collect()
}

#[tokio::test]
async fn a_gate_closed_and_opened_between_two_passes_is_published_as_down_then_up() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    bring_up(&rig, &[("home", true, true)]).await;
    let published = rig.events.lock().unwrap().len();
    let told = bus_changes(&rig);
    let mut open = open_through_gate(rig.port).await;

    // The route's node leaves its exit node and is back on it before the next pass.
    write_status(&rig.dir, &[("home", true, false)]).await;
    assert!(closed(&mut open).await, "what went through it was cut");
    bus_told(&rig, told + 1).await;
    write_status(&rig.dir, &[("home", true, true)]).await;
    bus_told(&rig, told + 2).await;
    assert!(!status(&rig).up);
    assert_eq!(status(&rig).exit_nodes[0].online, Some(true));
    assert_eq!(rig.events.lock().unwrap().len(), published);
    rig.egress.tick().await;
    rig.egress.tick().await;
    assert!(status(&rig).up, "{:?}", status(&rig));

    assert_eq!(ups_since(&rig, published), [false, true]);
    let events = rig.events.lock().unwrap();
    let down = &events[published];
    assert_eq!(down.exit_nodes[0].online, Some(true));
    assert_eq!(down.exit_nodes, events[published + 1].exit_nodes);
    assert!(
        down.reason.as_deref().unwrap().contains("gate is closed"),
        "{down:?}"
    );
    assert_eq!(events[published + 1].cause, Cause::ExitNodeBack);
}

#[tokio::test]
async fn another_name_of_the_exit_node_in_use_does_not_interrupt_the_route() {
    another_name_goes_on(0).await;
}

#[tokio::test]
async fn another_name_of_the_exit_node_in_use_needs_no_probe_of_its_own() {
    another_name_goes_on(600).await;
}

async fn another_name_goes_on(probe_seconds: u64) {
    let rig = rig_with(OnDown::FailClosed, &["home", "100.64.0.1"], |route| {
        route.probe_seconds = probe_seconds;
    })
    .await;
    bring_up(&rig, &[("home", true, true)]).await;
    // A probe now would fail.
    rig.check.reset().await;
    let published = rig.events.lock().unwrap().len();
    let mut open = open_through_gate(rig.port).await;

    let state = functions::use_exit_node(
        &rig.egress,
        UseInput {
            route: "home".into(),
            exit_node: Some("100.64.0.1".into()),
            hold_minutes: Some(30),
        },
    )
    .await
    .unwrap();
    assert!(state.up, "{state:?}");
    assert_eq!(state.exit_node.name, "100.64.0.1");
    assert_eq!(
        json!(state.exit_nodes),
        json!([
            {"name": "home", "online": true},
            {"name": "100.64.0.1", "online": true}
        ])
    );
    for _ in 0..3 {
        rig.egress.tick().await;
        assert!(status(&rig).up, "{:?}", status(&rig));
    }

    assert!(!rig.dir.join("set.args").exists(), "nothing to switch");
    assert_eq!(ups_since(&rig, published), [true], "only the name changed");
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(std::time::Duration::from_millis(200), open.read(&mut byte));
    assert!(read.await.is_err(), "the open connection goes on");
}

#[tokio::test]
async fn a_probe_during_which_the_exit_node_changed_does_not_count() {
    let rig = rig_with(OnDown::FailClosed, &["home"], |route| {
        route.probe_seconds = 600;
        route.probe_failures = 1;
    })
    .await;
    let answers = async |code: u16, delay_ms: u64| {
        rig.check.reset().await;
        Mock::given(method("GET"))
            .and(path("/ip"))
            .respond_with(
                ResponseTemplate::new(code).set_delay(std::time::Duration::from_millis(delay_ms)),
            )
            .mount(&rig.check)
            .await;
    };
    // The node uses another exit node for a moment, and the worker hears of both changes.
    let away_and_back = async || {
        let told = bus_changes(&rig);
        write_status(&rig.dir, &[("home", true, false), ("hub", true, true)]).await;
        bus_told(&rig, told + 1).await;
        write_status(&rig.dir, &[("home", true, true), ("hub", true, false)]).await;
        bus_told(&rig, told + 2).await;
    };
    // Meanwhile a probe is under way, and `code` is its answer.
    let probe_across_a_change = async |code: u16| {
        answers(code, 2500).await;
        let egress = rig.egress.clone();
        let pass = tokio::spawn(async move { egress.tick().await });
        for _ in 0..200 {
            if !rig.check.received_requests().await.unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!pass.is_finished(), "the probe is under way");
        away_and_back().await;
        assert!(!pass.is_finished(), "the change came during the probe");
        pass.await.unwrap();
    };
    let args = start(&rig).await;
    let told = bus_changes(&rig);
    write_status(&rig.dir, &[("home", true, true), ("hub", true, false)]).await;
    bus_told(&rig, told + 1).await;
    // The daemon's own proxy answers, so the first probe reaches the check page.
    let proxy = args
        .split_whitespace()
        .find_map(|arg| arg.strip_prefix("--socks5-server="))
        .unwrap();
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(proxy).await.is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    // It passed, perhaps through hub: the route is not up on it, now or at the next pass.
    probe_across_a_change(200).await;
    assert!(!status(&rig).up);
    answers(502, 0).await;
    rig.egress.tick().await;
    let state = status(&rig);
    assert!(!state.up, "home itself has passed nothing: {state:?}");

    // It failed, perhaps through hub: home does not count as down for it.
    answers(200, 0).await;
    tick_until(&rig, 50, |state| state.up).await;
    away_and_back().await;
    let published = rig.events.lock().unwrap().len();
    probe_across_a_change(502).await;
    let events = rig.events.lock().unwrap();
    assert!(
        events[published..]
            .iter()
            .all(|state| state.cause != Cause::ProbeFailed),
        "{:?}",
        &events[published..]
    );
}

#[tokio::test]
async fn failed_probes_of_one_exit_node_do_not_count_for_the_next() {
    let rig = rig_with(OnDown::FailOver, &["home", "hub"], |route| {
        route.probe_seconds = 1;
        route.probe_failures = 2;
    })
    .await;
    bring_up(&rig, &[("home", true, true), ("hub", true, false)]).await;
    rig.check.reset().await;
    Mock::given(method("GET"))
        .and(path("/ip"))
        .respond_with(ResponseTemplate::new(502))
        .mount(&rig.check)
        .await;
    // One probe through home fails: not enough to give it up.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    rig.egress.tick().await;
    assert_eq!(rig.check.received_requests().await.unwrap().len(), 1);
    assert!(status(&rig).up, "{:?}", status(&rig));

    // home goes offline, and the route moves to hub, whose first probe fails too.
    write_status(&rig.dir, &[("home", false, true), ("hub", true, false)]).await;
    rig.egress.tick().await;
    let told = bus_changes(&rig);
    write_status(&rig.dir, &[("home", false, false), ("hub", true, true)]).await;
    bus_told(&rig, told + 1).await;
    rig.egress.tick().await;
    assert_eq!(rig.check.received_requests().await.unwrap().len(), 2);
    let state = status(&rig);
    assert_eq!(state.exit_node.name, "hub");
    assert_eq!(
        state.reason.as_deref(),
        Some("waiting for a probe through `hub` to pass"),
        "hub has failed one probe, not two"
    );
}

#[tokio::test]
async fn an_exit_node_chosen_by_hand_is_held_from_when_it_takes_effect() {
    let rig = rig(OnDown::FailClosed, &["home", "hub"]).await;
    bring_up(&rig, &[("home", true, true), ("hub", true, false)]).await;
    let hold = std::time::Duration::from_millis(1000);
    let longer = hold + std::time::Duration::from_millis(500);
    rig.egress
        .set_by_hand("home", Some(("hub".into(), hold)))
        .await
        .unwrap();
    // The next pass comes late, held up by other routes.
    tokio::time::sleep(longer).await;
    rig.egress.tick().await;
    assert_eq!(status(&rig).exit_node.name, "hub");
    tokio::time::sleep(longer).await;
    rig.egress.tick().await;
    assert_eq!(status(&rig).exit_node.name, "home", "the hold is over");
}

#[tokio::test]
async fn a_node_that_was_signed_in_already_takes_the_name_its_route_gives_it() {
    let rig = rig(OnDown::FailClosed, &["home"]).await;
    start(&rig).await;
    let named = |hostname: &str| {
        write_state(
            &rig.dir,
            json!({"BackendState": "Running", "Self": {"HostName": hostname}, "Peer": {
                "nodekey:0": {"HostName": "home", "DNSName": "home.example.ts.net.",
                    "TailscaleIPs": ["100.64.0.1"], "Online": true, "ExitNodeOption": true,
                    "ExitNode": true}}}),
        );
    };
    let set = || std::fs::read_to_string(rig.dir.join("set.args")).unwrap_or_default();
    named("its-old-name");
    tick_until(&rig, 50, |state| state.up).await;
    assert_eq!(set(), "set --hostname=iii-egress-home\n");
    // Once is enough, however long the daemon takes to say so.
    rig.egress.tick().await;
    assert_eq!(set().lines().count(), 1);
}
