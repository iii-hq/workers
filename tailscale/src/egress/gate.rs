//! A route's gate: the loopback port callers use. It forwards to the route's daemon only while
//! the route is up, and cuts what it forwarded when the route goes down.
//!
//! Three things keep it closed when it must be:
//! - A pass over the routes opens it only on what it read, and only for a lease: if passes stop
//!   (the loop is stuck or gone), the gate closes by itself.
//! - A watch on the daemon's IPN bus closes it as soon as the node leaves `Running`, its exit node
//!   changes, or that exit node withdraws its routes, instead of at the next pass. In each case
//!   the daemon's proxy may dial directly from then on; what remains is the time its report takes
//!   to reach the worker.
//! - Each close by the watch is counted, and a pass opens the gate only if none happened since
//!   it began reading the daemon, checked and opened in one step.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::Instant;

use super::confine::Only;
use super::connect;
use super::listeners::Kind;

/// `ipn.Running`.
const RUNNING: i64 = 6;
/// `NotifyInitialState | NotifyInitialPrefs`: the first message carries the state and prefs;
/// `NotifyNoNetMap`: no network maps, which on a big tailnet could make the watch lag and be cut;
/// `NotifyPeerChanges | NotifyPeerPatches`: peers replaced or removed, with routine updates
/// (online, endpoints) kept apart as patches this watch ignores. A `tailscaled` older than these
/// two ignores them and sends whole network maps.
const MASK: u32 = 2 | 4 | 1 << 13 | 1 << 12 | 1 << 15;

/// Whether a peer, as the bus sends it, can still be an exit node: it carries the routes for it,
/// and its key has not expired. An expired peer keeps its routes in what the daemon reports, while
/// the daemon no longer sends anything through it.
fn offers_exit(node: &Value) -> bool {
    if node.get("Expired").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    let allowed: Vec<&str> = node
        .get("AllowedIPs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    allowed.contains(&"0.0.0.0/0") && allowed.contains(&"::/0")
}

/// Whether `notify` says the exit node with the stable id `exit` no longer offers its routes
/// (unapproved, turned off, expired): as a changed peer, as missing from a whole list of peers,
/// which some releases send together with the node itself (`SelfChange`), or, from an older
/// daemon, as a network map without it.
fn withdrawn(notify: &Value, exit: &str) -> bool {
    let find = |peers: Option<&'_ Value>| {
        peers
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|node| node.get("StableID").and_then(Value::as_str) == Some(exit))
            .map(offers_exit)
    };
    let map = notify.get("NetMap").filter(|map| map.is_object());
    let changed = notify.get("PeersChanged").filter(|peers| peers.is_array());
    let whole = changed.is_some() && notify.get("SelfChange").is_some_and(Value::is_object);
    !exit.is_empty()
        && (find(changed) == Some(false)
            || (whole && find(changed).is_none())
            || map.is_some_and(|map| find(map.get("Peers")) != Some(true)))
}

/// The numbers in a list of them.
fn numbers(list: Option<&Value>) -> Vec<i64> {
    let list = list.and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect()
}

/// Takes the peers that `notify` brings as changed out of the `removed`, and says whether the exit
/// node with the stable id `exit` was among them: it is back.
fn back(notify: &Value, exit: &str, removed: &mut HashSet<i64>) -> bool {
    let changed = notify.get("PeersChanged").and_then(Value::as_array);
    let mut back = false;
    for node in changed.into_iter().flatten() {
        let was_removed = node
            .get("ID")
            .and_then(Value::as_i64)
            .is_some_and(|id| removed.remove(&id));
        back |= was_removed && node.get("StableID").and_then(Value::as_str) == Some(exit);
    }
    back
}

/// How long an up verdict holds the gate open unless a pass renews it: long enough for a pass
/// over `routes` routes each slow to answer, short enough that a loop that stopped closes it.
pub fn lease(check_seconds: u64, routes: usize) -> Duration {
    Duration::from_secs(60 + 4 * check_seconds + 60 * routes as u64)
}

/// What a gate's watchers see.
#[derive(Clone, Copy)]
struct Opening {
    /// Open until this instant; `None` is closed.
    until: Option<Instant>,
    /// How many times it has been closed, for any reason.
    closings: u64,
}

impl Opening {
    fn is_open(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() < until)
    }

    fn close(&mut self) {
        self.until = None;
        self.closings += 1;
    }
}

/// A connection's leave to pass, from a gate that was open when it came. It ends when the gate
/// closes, for good: an opening after that lets only new connections through.
#[derive(Clone)]
pub struct Admission {
    gate: watch::Receiver<Opening>,
    closings: u64,
}

impl Admission {
    /// Whether the gate has stayed open since.
    pub fn holds(&self) -> bool {
        self.lets_through(&self.gate.borrow())
    }

    fn lets_through(&self, now: &Opening) -> bool {
        now.is_open() && now.closings == self.closings
    }

    /// Resolves once it ends: the gate is closed, its lease runs out, or it is gone.
    pub async fn ended(mut self) {
        loop {
            let now = *self.gate.borrow_and_update();
            let Some(until) = now.until.filter(|_| self.lets_through(&now)) else {
                return;
            };
            tokio::select! {
                changed = self.gate.changed() => if changed.is_err() { return },
                _ = tokio::time::sleep_until(until) => {}
            }
        }
    }
}

pub struct Gate {
    open: watch::Sender<Opening>,
    /// How many times the bus watch has closed the gate.
    closes: AtomicU64,
    /// The bus watch is connected and the node is running.
    running: AtomicBool,
    /// The gate has been open since the daemon started: a caller may have got through to it.
    opened: AtomicBool,
    /// The daemon may have dialled directly for a caller since it started ([`Gate::cut`]).
    dialled: AtomicBool,
}

impl Gate {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            open: watch::channel(Opening {
                until: None,
                closings: 0,
            })
            .0,
            closes: AtomicU64::new(0),
            running: AtomicBool::new(false),
            opened: AtomicBool::new(false),
            dialled: AtomicBool::new(false),
        })
    }

    /// Taken before a pass reads the daemon; see [`Gate::open_if`].
    pub fn epoch(&self) -> u64 {
        self.closes.load(Ordering::SeqCst)
    }

    /// Whether the bus watch follows the daemon and says its node runs.
    pub fn watching(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Opens the gate for `lease` for a pass that took `epoch` before reading the daemon, if
    /// the bus watch says the node runs and has closed nothing since. The check and the opening
    /// happen under the gate's lock, which [`Gate::close`] takes too. Returns how often the gate
    /// has been closed so far, a lease that ran out before this renewal included; `None` when it
    /// did not open.
    pub fn open_if(&self, epoch: u64, lease: Duration) -> Option<u64> {
        let mut closings = None;
        self.open.send_if_modified(|open| {
            if !self.running.load(Ordering::SeqCst) || self.epoch() != epoch {
                return false;
            }
            self.opened.store(true, Ordering::SeqCst);
            if open.until.is_some() && !open.is_open() {
                open.close();
            }
            open.until = Some(Instant::now() + lease);
            closings = Some(open.closings);
            true
        });
        closings
    }

    /// Closes the gate on a change after which the daemon may dial directly until its report of
    /// it got here.
    fn cut(&self) {
        self.open.send_modify(|open| {
            // Under the gate's lock, so that no pass opens it between the mark and the close; and
            // first, so that no pass opens it again without seeing the mark.
            self.may_have_dialled();
            self.count_and_close(open);
        });
    }

    /// Closes the gate after the daemon's exit node changed. The worker changes it with the gate
    /// closed; anyone else does not, and then the daemon may have dialled directly.
    fn exit_node_changed(&self) {
        self.open.send_modify(|open| {
            // Under the gate's lock, so that no pass opens it between the look and the close.
            if open.is_open() {
                self.may_have_dialled();
            }
            self.count_and_close(open);
        });
    }

    /// Notes that the daemon may have dialled directly, if a caller could have got through to it.
    pub fn may_have_dialled(&self) {
        if self.opened.load(Ordering::SeqCst) {
            self.dialled.store(true, Ordering::SeqCst);
        }
    }

    /// Whether the daemon may have dialled directly for a caller since it started.
    pub fn dialled(&self) -> bool {
        self.dialled.load(Ordering::SeqCst)
    }

    /// Starts over for a new daemon, which has dialled nothing. The gate is closed meanwhile.
    pub fn new_daemon(&self) {
        self.opened.store(false, Ordering::SeqCst);
        self.dialled.store(false, Ordering::SeqCst);
    }

    /// Closes the gate after a pass found the route down.
    pub fn shut(&self) {
        self.open.send_modify(Opening::close);
    }

    /// Lets a connection through, if the gate is open now.
    pub fn admit(&self) -> Option<Admission> {
        let gate = self.open.subscribe();
        let now = *gate.borrow();
        now.is_open().then_some(Admission {
            gate,
            closings: now.closings,
        })
    }

    /// Whether the gate is open now.
    pub fn is_open(&self) -> bool {
        self.open.borrow().is_open()
    }

    /// Closes the gate, and keeps any pass under way from opening it again.
    pub fn close(&self) {
        self.open.send_modify(|open| self.count_and_close(open));
    }

    fn count_and_close(&self, open: &mut Opening) {
        self.closes.fetch_add(1, Ordering::SeqCst);
        open.close();
    }
}

/// Where a connection to a route's port goes: its leave to pass the route's gate, the daemon's
/// own proxy port behind it, and what may be asked for there. `None` while the gate is closed or
/// the route has no daemon.
pub type Upstream = Arc<dyn Fn() -> Option<(Admission, u16, Only)> + Send + Sync>;

/// Forwards each connection to the daemon's own proxy while the route's gate is open; refuses
/// it otherwise (no daemon yet, or the route down), and cuts it when the gate closes. The
/// listener is bound as soon as the route is defined, so the port is the worker's before the
/// route ever comes up.
pub async fn serve(listener: TcpListener, kind: Kind, upstream: Upstream) {
    // Every connection it passes on is its own task's: when this one is stopped (its route
    // removed, its port changed), they all end with it.
    let mut connections = tokio::task::JoinSet::new();
    loop {
        while connections.try_join_next().is_some() {}
        let client = match listener.accept().await {
            Ok((client, _)) => client,
            Err(error) => {
                // Out of file descriptors and the like: wait instead of spinning.
                tracing::warn!(%error, "an egress gate could not accept a connection");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let Some((admission, inner_port, only)) = upstream() else {
            drop(client);
            continue;
        };
        connections.spawn(forward(client, kind, inner_port, only, admission));
    }
}

/// Passes one connection on to the daemon's proxy at `inner_port` while its `admission` holds,
/// and cuts it when that ends. A SOCKS5 connection the daemon leaves unanswered gets a second one
/// ([`connect::carry`]).
async fn forward(client: TcpStream, kind: Kind, inner_port: u16, only: Only, admission: Admission) {
    let still = admission.clone();
    let carried = async move {
        match kind {
            Kind::Socks5 => {
                // A confined route's daemon is asked nothing once its confinement no longer holds.
                let open = || still.holds() && only.stands();
                connect::carry(client, inner_port, connect::SECOND_AFTER, &only, open).await
            }
            // What it is asked for is not read, so nothing passes where that has to be.
            Kind::Http if only.strict() => Ok(()),
            Kind::Http => pipe(client, inner_port, &still).await,
        }
    };
    tokio::select! {
        // A close wins over bytes waiting to be passed on.
        biased;
        _ = admission.ended() => {}
        _ = carried => {}
    }
}

/// Passes `client` on as it comes.
async fn pipe(
    mut client: TcpStream,
    inner_port: u16,
    admission: &Admission,
) -> std::io::Result<()> {
    let mut inner = TcpStream::connect(("127.0.0.1", inner_port)).await?;
    // Closed while connecting: nothing is passed on.
    if admission.holds() {
        tokio::io::copy_bidirectional(&mut client, &mut inner).await?;
    }
    Ok(())
}

/// Follows the daemon's IPN bus at `socket` for as long as the route runs. While it cannot,
/// the node counts as not running.
pub async fn watch_bus(socket: PathBuf, gate: Arc<Gate>) {
    loop {
        if let Err(error) = follow(&socket, &gate).await {
            tracing::debug!(%error, socket = %socket.display(), "egress route's bus watch stopped");
        }
        if gate.running.swap(false, Ordering::SeqCst) {
            // Whatever the node did until the next watch begins goes unseen.
            gate.cut();
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// The daemon's LocalAPI socket.
#[cfg(unix)]
async fn connect(socket: &std::path::Path) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(socket).await
}

/// Off Unix there is no socket to follow, so the node never counts as running and the gate
/// stays closed.
#[cfg(not(unix))]
async fn connect(_socket: &std::path::Path) -> std::io::Result<TcpStream> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "following a route daemon's bus needs a Unix socket",
    ))
}

async fn follow(socket: &std::path::Path, gate: &Gate) -> Result<(), String> {
    let mut stream = connect(socket).await.map_err(|e| e.to_string())?;
    let request = format!(
        "GET /localapi/v0/watch-ipn-bus?mask={MASK} HTTP/1.0\r\nHost: local-tailscaled.sock\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(stream).lines();
    let status = lines
        .next_line()
        .await
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if status.split_whitespace().nth(1) != Some("200") {
        return Err(format!("the bus answered `{status}`"));
    }
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        if line.trim().is_empty() {
            break;
        }
    }
    // A pass that read the daemon before this watch began cannot open the gate on that.
    gate.close();
    let mut exit_node: Option<String> = None;
    // The peers removed since, by the number a removal names them with.
    let mut removed = HashSet::new();
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        let Ok(notify) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(state) = notify.get("State").and_then(Value::as_i64) {
            let running = state == RUNNING;
            if gate.running.swap(running, Ordering::SeqCst) && !running {
                gate.cut();
            }
        }
        if withdrawn(&notify, exit_node.as_deref().unwrap_or_default()) {
            gate.cut();
        }
        // A removal names a peer by a number this watch cannot tie to the exit node yet: any
        // removal closes the gate, and the next pass opens it again if the exit node is still
        // there.
        let gone = numbers(notify.get("PeersRemoved"));
        if !gone.is_empty() {
            removed.extend(gone);
            gate.close();
        }
        // The exit node is back after a removal: in between it was no peer at all. If no pass ran
        // then, nothing else tells.
        if back(
            &notify,
            exit_node.as_deref().unwrap_or_default(),
            &mut removed,
        ) {
            gate.cut();
        }
        if let Some(prefs) = notify.get("Prefs").filter(|p| p.is_object()) {
            let id = prefs
                .get("ExitNodeID")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if exit_node.as_ref().is_some_and(|seen| *seen != id) {
                gate.exit_node_changed();
            }
            exit_node = Some(id);
        }
    }
    Err("the daemon closed its bus".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exit_node_withdraws_its_routes_in_a_change_or_in_a_whole_map() {
        use serde_json::json;
        let node = |id: &str, routes: &[&str]| json!({"StableID": id, "AllowedIPs": routes});
        let offers = node("exit", &["100.64.0.1/32", "0.0.0.0/0", "::/0"]);
        let stopped = node("exit", &["100.64.0.1/32"]);
        let other = node("other", &["100.64.0.2/32"]);
        let mut expired = offers.clone();
        expired["Expired"] = json!(true);
        let me = node("me", &["100.64.0.3/32"]);
        for (notify, expected) in [
            (json!({"PeersChanged": [offers, other]}), false),
            (json!({"PeersChanged": [other]}), false),
            (json!({"PeersChanged": [other, stopped]}), true),
            (json!({"PeersChanged": [expired]}), true),
            (
                json!({"SelfChange": me, "PeersChanged": [other, offers]}),
                false,
            ),
            (json!({"SelfChange": me, "PeersChanged": [other]}), true),
            (json!({"SelfChange": me}), false),
            (json!({"NetMap": {"Peers": [expired]}}), true),
            (json!({"NetMap": {"Peers": [other, offers]}}), false),
            (json!({"NetMap": {"Peers": [other, stopped]}}), true),
            (json!({"NetMap": {"Peers": [other]}}), true),
            (json!({"NetMap": null, "State": 6}), false),
        ] {
            assert_eq!(withdrawn(&notify, "exit"), expected, "{notify}");
            assert!(!withdrawn(&notify, ""), "no exit node is in use");
        }
    }

    /// A daemon's bus that sends `before`, waits until the gate has been opened, sends `after`
    /// and ends. Returns the gate then, after `watch` has seen it all.
    #[cfg(unix)]
    async fn after_the_bus_said(name: &str, before: &[Value], after: &[Value]) -> Arc<Gate> {
        let socket =
            std::env::temp_dir().join(format!("ts-bus-{name}-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let gate = Gate::new();
        let watch = tokio::spawn(watch_bus(socket.clone(), gate.clone()));
        let (mut bus, _) = listener.accept().await.unwrap();
        let lines = |messages: &[Value]| -> String {
            messages
                .iter()
                .map(|message| format!("{message}\n"))
                .collect()
        };
        let start = format!("HTTP/1.0 200 OK\r\n\r\n{}", lines(before));
        bus.write_all(start.as_bytes()).await.unwrap();
        let wait = async |done: &dyn Fn() -> bool| {
            for _ in 0..500 {
                if done() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the watch never got there");
        };
        wait(&|| gate.watching()).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        gate.open_if(gate.epoch(), Duration::from_secs(60)).unwrap();
        bus.write_all(lines(after).as_bytes()).await.unwrap();
        if after.is_empty() {
            drop(bus);
            wait(&|| !gate.watching()).await;
        } else {
            wait(&|| !gate.is_open()).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        watch.abort();
        let _ = std::fs::remove_file(socket);
        gate
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_exit_node_that_went_and_came_back_may_have_been_dialled_past() {
        use serde_json::json;
        let start = [json!({"State": RUNNING, "Prefs": {"ExitNodeID": "exit"}})];
        let exit = json!({"ID": 7, "StableID": "exit", "AllowedIPs": ["0.0.0.0/0", "::/0"]});
        let changed = json!({"PeersChanged": [exit]});
        let gone = |id: i64| json!({"PeersRemoved": [id]});
        let mut removed = HashSet::from([7, 9]);
        assert!(back(&changed, "exit", &mut removed));
        assert!(!back(&changed, "exit", &mut removed), "once");
        // Back while another exit node was in use: that is over when it is the exit node again.
        removed.insert(7);
        assert!(!back(&changed, "other", &mut removed));
        assert!(!back(&changed, "exit", &mut removed));
        assert_eq!(removed, HashSet::from([9]));

        let gate = after_the_bus_said("back", &start, &[gone(7), changed.clone()]).await;
        assert!(!gate.is_open() && gate.dialled());
        // Another peer's removal closes the gate, and says nothing about the exit node.
        let gate = after_the_bus_said("other", &start, &[gone(8), changed]).await;
        assert!(!gate.is_open() && !gate.dialled());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn what_a_lost_bus_did_not_tell_counts_as_dialled() {
        use serde_json::json;
        let start = [json!({"State": RUNNING, "Prefs": {"ExitNodeID": "exit"}})];
        let gate = after_the_bus_said("lost", &start, &[]).await;
        assert!(!gate.is_open() && gate.dialled());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_connection_still_waiting_for_the_daemon_ends_with_the_close() {
        // A daemon that accepts nothing, with its queue of connections full.
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(([127, 0, 0, 1], 0).into()).unwrap();
        let daemon = socket.listen(1).unwrap();
        let address = daemon.local_addr().unwrap();
        let mut queued = Vec::new();
        let short = Duration::from_millis(200);
        while let Ok(connected) = tokio::time::timeout(short, TcpStream::connect(address)).await {
            queued.push(connected.unwrap());
        }

        let gate = Gate::new();
        gate.running.store(true, Ordering::SeqCst);
        gate.open_if(gate.epoch(), Duration::from_secs(60)).unwrap();
        let route = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let _caller = TcpStream::connect(route.local_addr().unwrap())
            .await
            .unwrap();
        let (client, _) = route.accept().await.unwrap();
        let forwarding = tokio::spawn(forward(
            client,
            Kind::Http,
            address.port(),
            Only::default(),
            gate.admit().unwrap(),
        ));
        tokio::time::sleep(short).await;
        assert!(!forwarding.is_finished(), "it waits for the daemon");
        gate.shut();
        // Well before the connection itself could be tried again or given up.
        tokio::time::timeout(Duration::from_millis(500), forwarding)
            .await
            .expect("it ends with the close")
            .unwrap();
    }

    #[test]
    fn a_daemon_may_have_dialled_only_once_a_caller_could_reach_it() {
        let gate = Gate::new();
        gate.running.store(true, Ordering::SeqCst);
        gate.cut();
        assert!(!gate.dialled(), "nothing has got through yet");
        assert!(
            gate.open_if(gate.epoch(), Duration::from_secs(60))
                .is_some()
        );
        gate.close();
        assert!(!gate.dialled());
        gate.may_have_dialled();
        assert!(
            gate.dialled(),
            "also when it is found out after the gate closed"
        );
        gate.new_daemon();
        gate.cut();
        assert!(!gate.dialled(), "the next daemon starts over");
    }

    #[test]
    fn an_exit_node_changed_behind_a_closed_gate_leaves_no_mark() {
        let gate = Gate::new();
        gate.running.store(true, Ordering::SeqCst);
        let open = |gate: &Gate| {
            gate.open_if(gate.epoch(), Duration::from_secs(60))
                .is_some()
        };
        assert!(open(&gate));
        gate.shut();
        gate.exit_node_changed();
        assert!(!gate.dialled(), "the worker's own switch");
        assert!(open(&gate));
        gate.exit_node_changed();
        assert!(!gate.is_open() && gate.dialled(), "somebody else's");
    }

    #[test]
    fn a_pass_that_opens_the_gate_while_it_is_cut_leaves_the_mark() {
        for close in [Gate::cut, Gate::exit_node_changed].repeat(1_000) {
            let gate = Gate::new();
            gate.running.store(true, Ordering::SeqCst);
            let epoch = gate.epoch();
            let start = std::sync::Barrier::new(2);
            let opened = std::thread::scope(|scope| {
                let pass = scope.spawn(|| {
                    start.wait();
                    gate.open_if(epoch, Duration::from_secs(60)).is_some()
                });
                start.wait();
                close(&gate);
                pass.join().unwrap()
            });
            assert!(!gate.is_open());
            assert_eq!(gate.dialled(), opened);
        }
    }

    #[tokio::test]
    async fn an_unrenewed_lease_closes_the_gate() {
        let gate = Gate::new();
        gate.running.store(true, Ordering::SeqCst);
        let lease = Duration::from_millis(300);
        let first = gate.open_if(gate.epoch(), lease).unwrap();
        let admission = gate.admit().unwrap();
        tokio::time::timeout(Duration::from_secs(2), admission.ended())
            .await
            .expect("closed when the lease ran out");
        assert!(gate.admit().is_none());

        // Opened again, that counts as a close; a renewal in time does not.
        let long = Duration::from_secs(60);
        let again = gate.open_if(gate.epoch(), long).unwrap();
        assert_ne!(again, first);
        let admission = gate.admit().unwrap();
        assert_eq!(gate.open_if(gate.epoch(), long), Some(again));
        assert!(admission.holds());
    }

    #[tokio::test]
    async fn a_connection_ends_with_a_close_even_when_the_gate_opens_again_at_once() {
        let gate = Gate::new();
        gate.running.store(true, Ordering::SeqCst);
        let lease = Duration::from_secs(60);
        for close in [Gate::shut, Gate::close] {
            gate.open_if(gate.epoch(), lease).unwrap();
            let before = gate.admit().unwrap();
            // Nothing that forwards has run in between.
            close(&gate);
            gate.open_if(gate.epoch(), lease).unwrap();
            assert!(!before.holds());
            tokio::time::timeout(Duration::from_secs(2), before.ended())
                .await
                .expect("a connection from before the close is cut");
            assert!(gate.admit().unwrap().holds(), "a new one goes through");
        }
    }

    #[tokio::test]
    async fn no_second_connection_starts_for_a_client_from_before_a_close() {
        use tokio::io::AsyncReadExt;
        let gate = Gate::new();
        gate.running.store(true, Ordering::SeqCst);
        let lease = Duration::from_secs(60);
        gate.open_if(gate.epoch(), lease).unwrap();
        let admission = gate.admit().unwrap();

        // A daemon that accepts and never answers a request.
        let daemon = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = daemon.local_addr().unwrap().port();
        let connections = Arc::new(AtomicU64::new(0));
        let seen = connections.clone();
        tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                let (mut inner, _) = daemon.accept().await.unwrap();
                seen.fetch_add(1, Ordering::SeqCst);
                inner.read_exact(&mut [0; 3]).await.unwrap();
                inner.write_all(&[5, 0]).await.unwrap();
                held.push(inner);
            }
        });
        let route = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut caller = TcpStream::connect(route.local_addr().unwrap())
            .await
            .unwrap();
        let (client, _) = route.accept().await.unwrap();
        // Without what cuts the connection, which may run too late.
        let after = Duration::from_millis(500);
        let carried = tokio::spawn(async move {
            let only = Only::default();
            connect::carry(client, port, after, &only, || admission.holds()).await
        });
        caller.write_all(&[5, 1, 0]).await.unwrap();
        caller.read_exact(&mut [0; 2]).await.unwrap();
        caller
            .write_all(&[5, 1, 0, 1, 192, 0, 2, 1, 0, 80])
            .await
            .unwrap();

        // Closed and open again before the second connection is due.
        gate.shut();
        gate.open_if(gate.epoch(), lease).unwrap();
        tokio::time::sleep(after * 3).await;
        assert_eq!(connections.load(Ordering::SeqCst), 1);
        assert!(!carried.is_finished(), "the first is still waited for");
        carried.abort();
    }

    #[tokio::test]
    async fn a_close_by_the_bus_stops_a_pass_from_opening_the_gate() {
        let gate = Gate::new();
        let lease = Duration::from_secs(60);
        assert!(
            gate.open_if(gate.epoch(), lease).is_none(),
            "not while the bus is not followed"
        );
        gate.running.store(true, Ordering::SeqCst);
        let epoch = gate.epoch();
        gate.close();
        assert!(
            gate.open_if(epoch, lease).is_none(),
            "what that pass read may be stale"
        );
        assert!(!gate.is_open());
        assert!(gate.open_if(gate.epoch(), lease).is_some());
        assert!(gate.is_open());
    }
}
