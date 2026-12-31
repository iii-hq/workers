//! The one way out a confined daemon has over TCP: an HTTP proxy on loopback that takes `CONNECT`
//! to Tailscale's control server and to the relays that server names, and nothing else.
//!
//! The daemon uses it for what it needs itself. What a caller asks it for never comes this way.
//! Which relays there are is asked of the daemon, by its own socket, each time it wants one, so a
//! new relay needs nothing here. A relay is reached at the address the list gives and looked up
//! only when it gives none, and on port 443 alone. The list is Tailscale's, with what the tailnet's
//! own policy adds to it (`derpMap`): who may change that policy may name another place here.
//!
//! It answers only who has the password, made anew for each daemon and handed to it in its
//! environment. The daemon writes it into its own log, in the route's private folder. A program of
//! the same user can read it in both places. That gives it no way it lacks, since the kernel's
//! rules are on the daemon and not on that program.

use std::io::{self, Read};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

use crate::egress::gate::Gate;

/// Tailscale's control server.
const CONTROL: &str = "controlplane.tailscale.com";
/// The port it, and every relay, is reached on.
const HTTPS: u16 = 443;

/// The most a request may be long.
const LONGEST: usize = 8 * 1024;
/// How long a request, the daemon's list and a lookup may take, each.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long one address may take, so that one that swallows everything leaves time for the next.
const ONE_ADDRESS: Duration = Duration::from_secs(3);
/// More connections at once than a daemon has relays and calls.
const MOST: usize = 64;

pub struct Proxy {
    port: u16,
    password: String,
    task: JoinHandle<()>,
}

/// Closes the route's gate when the proxy ends, however it does.
struct Closes(Arc<Gate>);

impl Drop for Closes {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl Proxy {
    /// Serves on a port of its own, none of `taken`, for the daemon with this `socket`.
    pub async fn start(socket: PathBuf, taken: &[u16], gate: Arc<Gate>) -> io::Result<Self> {
        Self::leading_to(HTTPS, socket, taken, gate).await
    }

    async fn leading_to(
        https: u16,
        socket: PathBuf,
        taken: &[u16],
        gate: Arc<Gate>,
    ) -> io::Result<Self> {
        let password = password()?;
        let mut held = Vec::new();
        let (listener, port) = loop {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let port = listener.local_addr()?.port();
            if !taken.contains(&port) {
                break (listener, port);
            }
            // Kept until another one is found, so that it is not given out again.
            held.push(listener);
        };
        let login = Arc::new(format!(
            "Basic {}",
            BASE64_STANDARD.encode(format!("route:{password}"))
        ));
        let task = tokio::spawn(serve(listener, https, socket, login, Closes(gate)));
        Ok(Self {
            port,
            password,
            task,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Its address, password included.
    pub fn url(&self) -> String {
        format!("http://route:{}@127.0.0.1:{}", self.password, self.port)
    }

    pub fn alive(&self) -> bool {
        !self.task.is_finished()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn password() -> io::Result<String> {
    let mut bytes = [0; 24];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

async fn serve(
    listener: TcpListener,
    https: u16,
    socket: PathBuf,
    login: Arc<String>,
    _closes: Closes,
) {
    // They end with this task.
    let mut connections = JoinSet::new();
    loop {
        while connections.try_join_next().is_some() {}
        match listener.accept().await {
            Ok((client, _)) if connections.len() < MOST => {
                let (socket, login) = (socket.clone(), login.clone());
                connections.spawn(async move { one(client, https, &socket, &login).await });
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "a confined route's proxy could not accept a connection");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn one(mut client: TcpStream, https: u16, socket: &Path, login: &str) -> io::Result<()> {
    let head = timeout(PATIENCE, read_head(&mut client)).await??;
    let request = Request::read(&head);
    if request.login != Some(login) {
        return answer(&mut client, "407 Proxy Authentication Required").await;
    }
    let Some((host, port)) = request.target else {
        return answer(&mut client, "403 Forbidden").await;
    };
    let way = if port == https {
        way(host, port, socket).await
    } else {
        None
    };
    let Some(way) = way else {
        tracing::debug!(
            host,
            port,
            "a confined route's node asked for another place"
        );
        return answer(&mut client, "403 Forbidden").await;
    };
    let addresses = match way {
        Way::At(ips) => ips.into_iter().map(|ip| (ip, port).into()).collect(),
        Way::Name => match timeout(PATIENCE, tokio::net::lookup_host((host, port))).await {
            Ok(Ok(found)) => found.collect(),
            _ => Vec::new(),
        },
    };
    let Some(mut server) = first_of(addresses).await else {
        tracing::warn!(
            host,
            port,
            "a confined route's node cannot reach Tailscale here"
        );
        return answer(&mut client, "502 Bad Gateway").await;
    };
    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?;
    copy_bidirectional(&mut client, &mut server)
        .await
        .map(|_| ())
}

/// A connection to the first of `addresses` that answers, IPv4 before IPv6.
async fn first_of(mut addresses: Vec<SocketAddr>) -> Option<TcpStream> {
    addresses.sort_by_key(SocketAddr::is_ipv6);
    for address in addresses {
        if let Ok(Ok(stream)) = timeout(ONE_ADDRESS, TcpStream::connect(address)).await {
            return Some(stream);
        }
    }
    None
}

async fn answer(client: &mut TcpStream, status: &str) -> io::Result<()> {
    let text = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    client.write_all(text.as_bytes()).await?;
    client.shutdown().await
}

/// A request up to its empty line and no further.
async fn read_head(client: &mut TcpStream) -> io::Result<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() == LONGEST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        head.push(client.read_u8().await?);
    }
    String::from_utf8(head).map_err(|_| io::ErrorKind::InvalidData.into())
}

#[derive(Debug, PartialEq)]
struct Request<'a> {
    /// The host and port of a `CONNECT`.
    target: Option<(&'a str, u16)>,
    login: Option<&'a str>,
}

impl<'a> Request<'a> {
    fn read(head: &'a str) -> Self {
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let target = (first.next() == Some("CONNECT"))
            .then(|| {
                let (host, port) = first.next()?.rsplit_once(':')?;
                Some((host, port.parse().ok()?))
            })
            .flatten();
        let login = lines
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("proxy-authorization"))
            .map(|(_, value)| value.trim());
        Self { target, login }
    }
}

/// How a place the daemon may reach is reached.
#[derive(Debug, PartialEq)]
enum Way {
    Name,
    At(Vec<IpAddr>),
}

async fn way(host: &str, port: u16, socket: &Path) -> Option<Way> {
    if host == CONTROL {
        return Some(Way::Name);
    }
    match timeout(PATIENCE, relays(socket)).await {
        Ok(Ok(relays)) => relay(&relays, host, port),
        _ => None,
    }
}

/// The relays the control server gave the daemon, as the daemon reports them (a `DERPMap`).
#[cfg(unix)]
async fn relays(socket: &Path) -> io::Result<Value> {
    let mut stream = tokio::net::UnixStream::connect(socket).await?;
    stream
        .write_all(b"GET /localapi/v0/derpmap HTTP/1.0\r\nHost: local-tailscaled.sock\r\n\r\n")
        .await?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await?;
    let start = answer
        .windows(4)
        .position(|four| four == b"\r\n\r\n")
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(serde_json::from_slice(&answer[start + 4..])?)
}

#[cfg(not(unix))]
async fn relays(_socket: &Path) -> io::Result<Value> {
    Err(io::ErrorKind::Unsupported.into())
}

/// How the relay `host` is reached at `port`, if `relays` has one there.
fn relay(relays: &Value, host: &str, port: u16) -> Option<Way> {
    let text = |node: &Value, field: &str| {
        node.get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let nodes = relays
        .get("Regions")?
        .as_object()?
        .values()
        .filter_map(|region| region.get("Nodes")?.as_array())
        .flatten();
    let mut found = None;
    for node in nodes {
        let at = match node.get("DERPPort").and_then(Value::as_u64) {
            None | Some(0) => 443,
            Some(at) => at,
        };
        let relays = node.get("STUNOnly").and_then(Value::as_bool) != Some(true);
        if !relays || at != u64::from(port) || !text(node, "HostName").eq_ignore_ascii_case(host) {
            continue;
        }
        let given = [text(node, "IPv4"), text(node, "IPv6")];
        let addresses = given.iter().filter_map(|ip| ip.parse().ok());
        found
            .get_or_insert_with(Vec::new)
            .extend::<Vec<IpAddr>>(addresses.collect());
    }
    // An empty address means "look it up".
    found.map(|addresses| {
        if addresses.is_empty() {
            Way::Name
        } else {
            Way::At(addresses)
        }
    })
}

#[cfg(all(test, unix))]
mod tests {
    use serde_json::json;
    use tokio::net::UnixListener;

    use super::*;

    /// A daemon's socket that answers every question with `relays`.
    fn daemon(name: &str, relays: Value) -> PathBuf {
        let path = std::env::temp_dir().join(format!("ts-confine-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut asked = [0; 1024];
                let _ = stream.read(&mut asked).await;
                let text = format!("HTTP/1.0 200 OK\r\n\r\n{relays}");
                let _ = stream.write_all(text.as_bytes()).await;
            }
        });
        path
    }

    /// The first line `proxy` answers to a `CONNECT` to `target`, and the connection.
    async fn ask(proxy: &Proxy, target: &str, login: Option<&str>) -> (String, TcpStream) {
        let mut stream = TcpStream::connect(("127.0.0.1", proxy.port()))
            .await
            .unwrap();
        let login = login.map_or(String::new(), |login| {
            let login = BASE64_STANDARD.encode(login);
            format!("Proxy-Authorization: Basic {login}\r\n")
        });
        let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{login}\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let head = read_head(&mut stream).await.unwrap();
        (head.lines().next().unwrap().to_string(), stream)
    }

    #[tokio::test]
    async fn it_leads_to_the_relays_the_daemon_names_and_nowhere_else() {
        let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = relay.local_addr().unwrap().port();
        let map = json!({ "Regions": { "1": { "Nodes": [
            { "HostName": "relay.example", "IPv4": "127.0.0.1", "DERPPort": port },
            { "HostName": "elsewhere.example", "IPv4": "127.0.0.1", "DERPPort": port ^ 1 },
        ] } } });
        let gate = Gate::new();
        let socket = daemon("leads", map);
        let proxy = Proxy::leading_to(port, socket, &[], gate).await.unwrap();
        let login = format!("route:{}", proxy.password);
        let target = format!("relay.example:{port}");

        let (status, mut stream) = ask(&proxy, &target, Some(&login)).await;
        assert_eq!(status, "HTTP/1.1 200 OK");
        let (mut arrived, _) = relay.accept().await.unwrap();
        stream.write_all(b"hello").await.unwrap();
        let mut got = [0; 5];
        arrived.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");

        for elsewhere in [
            format!("127.0.0.1:{port}"),
            format!("other.example:{port}"),
            "relay.example:443".to_string(),
            // On its list, at a port that is not the one.
            format!("elsewhere.example:{}", port ^ 1),
            "controlplane.tailscale.com:80".to_string(),
            "x.controlplane.tailscale.com:443".to_string(),
        ] {
            let (status, _) = ask(&proxy, &elsewhere, Some(&login)).await;
            assert_eq!(status, "HTTP/1.1 403 Forbidden", "{elsewhere}");
        }
        for login in [None, Some("route:"), Some("route:guess")] {
            let (status, _) = ask(&proxy, &target, login).await;
            assert_eq!(status, "HTTP/1.1 407 Proxy Authentication Required");
        }
    }

    #[tokio::test]
    async fn a_daemon_that_does_not_answer_has_no_relays() {
        let nowhere = std::env::temp_dir().join("ts-confine-nowhere.sock");
        let proxy = Proxy::start(nowhere, &[], Gate::new()).await.unwrap();
        let login = format!("route:{}", proxy.password);
        let (status, _) = ask(&proxy, "relay.example:443", Some(&login)).await;
        assert_eq!(status, "HTTP/1.1 403 Forbidden");
    }

    #[tokio::test]
    async fn the_gate_closes_when_the_proxy_ends() {
        let gate = Gate::new();
        let before = gate.epoch();
        let proxy = Proxy::start("/nowhere".into(), &[], gate.clone())
            .await
            .unwrap();
        assert!(proxy.alive());
        proxy.task.abort();
        timeout(Duration::from_secs(5), async {
            while proxy.alive() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(gate.epoch() > before);
    }

    #[test]
    fn a_relay_is_reached_where_the_list_says() {
        let map = json!({ "Regions": { "1": { "Nodes": [
            { "HostName": "a.example", "IPv4": "192.0.2.1", "IPv6": "2001:db8::1" },
            { "HostName": "a.example", "IPv4": "192.0.2.2", "IPv6": "none" },
            { "HostName": "b.example" },
            { "HostName": "c.example", "IPv4": "192.0.2.3", "STUNOnly": true },
        ] } } });
        let at = |ips: &[&str]| Way::At(ips.iter().map(|ip| ip.parse().unwrap()).collect());
        assert_eq!(
            relay(&map, "a.example", 443),
            Some(at(&["192.0.2.1", "2001:db8::1", "192.0.2.2"]))
        );
        assert_eq!(relay(&map, "b.example", 443), Some(Way::Name));
        assert_eq!(relay(&map, "b.example", 80), None);
        assert_eq!(relay(&map, "c.example", 443), None);
        assert_eq!(relay(&Value::Null, "a.example", 443), None);
    }

    #[test]
    fn only_a_connect_names_a_place() {
        let read = |head| Request::read(head).target;
        assert_eq!(
            read("CONNECT a.example:443 HTTP/1.1\r\n\r\n"),
            Some(("a.example", 443))
        );
        assert_eq!(read("GET http://a.example/ HTTP/1.1\r\n\r\n"), None);
        assert_eq!(read("CONNECT a.example HTTP/1.1\r\n\r\n"), None);
    }
}
