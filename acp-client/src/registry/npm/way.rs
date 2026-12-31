//! The one way npm gets out: a proxy on this computer that leads to npm's
//! registry and nowhere else. A package can name any address for what it
//! needs, one inside a private network too, and npm would ask there before
//! anybody could read what it wrote down.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, copy};
use tokio::net::{TcpListener, TcpStream, lookup_host};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

use crate::registry::fetch::all_public;

pub(super) const REGISTRY: &str = "registry.npmjs.org";
const PORT: u16 = 443;

/// To ask for a connection, and to get one.
const LIMIT: Duration = Duration::from_secs(10);
/// For one of the registry's addresses: the next one may answer.
const ONE_ADDRESS: Duration = Duration::from_secs(3);
const MAX_ASK: usize = 8 * 1024;
const MAX_CONNECTIONS: usize = 64;

/// Where a connection to the registry ends.
#[derive(Clone, Copy)]
enum End {
    Registry,
    #[cfg(test)]
    At(SocketAddr),
}

pub(super) struct Way {
    address: SocketAddr,
    /// What came from the registry, in bytes.
    came: Arc<AtomicU64>,
    /// Ends every connection with it.
    task: JoinHandle<()>,
}

impl Way {
    pub(super) async fn open() -> Result<Self, String> {
        Self::open_to(End::Registry).await
    }

    async fn open_to(end: End) -> Result<Self, String> {
        let failed = |e: std::io::Error| format!("Could not open a way to npm's registry: {e}.");
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(failed)?;
        let address = listener.local_addr().map_err(failed)?;
        let came = Arc::new(AtomicU64::new(0));
        let task = tokio::spawn(serve(listener, end, came.clone()));
        Ok(Self {
            address,
            came,
            task,
        })
    }

    pub(super) fn address(&self) -> String {
        format!("http://{}/", self.address)
    }

    pub(super) fn came(&self) -> u64 {
        self.came.load(Ordering::Relaxed)
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(listener: TcpListener, end: End, came: Arc<AtomicU64>) {
    // Dropped with this task, and all connections with it.
    let mut open = JoinSet::new();
    loop {
        let Ok((client, _)) = listener.accept().await else {
            // Out of files, most likely: the next try can go well.
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        while open.try_join_next().is_some() {}
        if open.len() < MAX_CONNECTIONS {
            open.spawn(lead(client, end, came.clone()));
        }
    }
}

/// Leads one connection to the registry, or refuses it.
async fn lead(mut client: TcpStream, end: End, came: Arc<AtomicU64>) {
    let Ok(Some(asked)) = timeout(LIMIT, ask(&mut client)).await else {
        return;
    };
    let answer = match asked {
        false => Err("403 Forbidden"),
        true => match timeout(LIMIT, connect(end)).await {
            Ok(Ok(registry)) => Ok(registry),
            _ => Err("502 Bad Gateway"),
        },
    };
    let mut registry = match answer {
        Ok(registry) => registry,
        Err(status) => {
            let answer = format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n");
            let _ = client.write_all(answer.as_bytes()).await;
            return;
        }
    };
    let open = b"HTTP/1.1 200 Connection Established\r\n\r\n";
    if client.write_all(open).await.is_err() {
        return;
    }
    let (mut from_client, mut to_client) = client.split();
    let (mut from_registry, mut to_registry) = registry.split();
    let up = async {
        let _ = copy(&mut from_client, &mut to_registry).await;
        let _ = to_registry.shutdown().await;
    };
    let down = async {
        let mut chunk = vec![0; 16 * 1024];
        while let Ok(read @ 1..) = from_registry.read(&mut chunk).await {
            came.fetch_add(read as u64, Ordering::Relaxed);
            if to_client.write_all(&chunk[..read]).await.is_err() {
                break;
            }
        }
        let _ = to_client.shutdown().await;
    };
    tokio::join!(up, down);
}

/// Whether the client asks for the registry. None: it asks for nothing.
async fn ask(client: &mut TcpStream) -> Option<bool> {
    let mut asked = Vec::new();
    // It says nothing more before it has its answer, so nothing is lost here.
    while !asked.ends_with(b"\r\n\r\n") {
        let mut chunk = [0; 1024];
        let read = client.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        asked.extend_from_slice(&chunk[..read]);
        if asked.len() > MAX_ASK {
            return None;
        }
    }
    let line = asked.split(|b| *b == b'\r').next().unwrap_or_default();
    let mut words = line.split(|b| *b == b' ');
    let wanted = format!("{REGISTRY}:{PORT}");
    Some(words.next() == Some(b"CONNECT") && words.next() == Some(wanted.as_bytes()))
}

async fn connect(end: End) -> Result<TcpStream, String> {
    let found: Vec<SocketAddr> = match end {
        End::Registry => {
            let found = lookup_host((REGISTRY, PORT)).await;
            all_public(found.map_err(|e| e.to_string())?.collect())?
        }
        #[cfg(test)]
        End::At(address) => vec![address],
    };
    // The checked addresses themselves: the name isn't asked again.
    for address in in_turn(found) {
        if let Ok(Ok(stream)) = timeout(ONE_ADDRESS, TcpStream::connect(address)).await {
            return Ok(stream);
        }
    }
    Err("no address of it answers".into())
}

/// One of each kind after the other: on a computer whose IPv6 leads nowhere,
/// all of that kind first would take too long.
fn in_turn(found: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let (six, four): (Vec<_>, Vec<_>) = found.into_iter().partition(SocketAddr::is_ipv6);
    let most = six.len().max(four.len());
    let nth = |n: usize| [six.get(n).copied(), four.get(n).copied()];
    (0..most).flat_map(nth).flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_of_address_get_their_turn() {
        let at = |address: &str| address.parse::<SocketAddr>().unwrap();
        let six = [
            "[2001:db8::1]:443",
            "[2001:db8::2]:443",
            "[2001:db8::3]:443",
        ]
        .map(at);
        let four = at("192.0.2.1:443");
        let found = [six.as_slice(), &[four]].concat();
        assert_eq!(in_turn(found), [six[0], four, six[1], six[2]]);
        assert_eq!(in_turn(vec![four]), [four]);
    }

    /// Asks the way for `what`, and reads the answer's first line.
    async fn asks(way: &Way, what: &str) -> (TcpStream, String) {
        let mut stream = TcpStream::connect(way.address).await.unwrap();
        stream.write_all(what.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        while !answer.ends_with(b"\r\n\r\n") {
            answer.push(stream.read_u8().await.expect("it answers"));
        }
        let answer = String::from_utf8(answer).unwrap();
        (stream, answer.lines().next().unwrap().to_string())
    }

    #[tokio::test]
    async fn it_leads_to_the_registry_and_counts_what_comes() {
        let registry = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let end = End::At(registry.local_addr().unwrap());
        let way = Way::open_to(end).await.unwrap();
        let served = tokio::spawn(async move {
            let (mut stream, _) = registry.accept().await.unwrap();
            let mut heard = [0; 5];
            stream.read_exact(&mut heard).await.unwrap();
            stream.write_all(b"made up").await.unwrap();
            heard
        });
        let ask = "CONNECT registry.npmjs.org:443 HTTP/1.1\r\nHost: registry.npmjs.org:443\r\n\r\n";
        let (mut stream, answer) = asks(&way, ask).await;
        assert!(answer.contains("200"), "{answer}");
        stream.write_all(b"hello").await.unwrap();
        let mut came = String::new();
        stream.read_to_string(&mut came).await.unwrap();
        assert_eq!((came.as_str(), way.came()), ("made up", 7));
        assert_eq!(&served.await.unwrap(), b"hello");
    }

    #[tokio::test]
    async fn it_leads_nowhere_else() {
        let elsewhere = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let at = elsewhere.local_addr().unwrap();
        // Would lead there, if anything got through.
        let way = Way::open_to(End::At(at)).await.unwrap();
        for ask in [
            format!("CONNECT {at} HTTP/1.1\r\n\r\n"),
            "CONNECT registry.npmjs.org:80 HTTP/1.1\r\n\r\n".into(),
            "CONNECT registry.npmjs.org.example.com:443 HTTP/1.1\r\n\r\n".into(),
            format!("GET http://{at}/ HTTP/1.1\r\n\r\n"),
            "GET http://registry.npmjs.org:443 HTTP/1.1\r\n\r\n".into(),
        ] {
            let (_, answer) = asks(&way, &ask).await;
            assert!(answer.contains("403"), "{ask}: {answer}");
        }
        let nobody = timeout(Duration::from_millis(50), elsewhere.accept()).await;
        assert!(nobody.is_err(), "nothing came through");
    }

    #[tokio::test]
    async fn it_closes_with_what_it_was_for() {
        let way = Way::open().await.unwrap();
        let address = way.address;
        drop(way);
        for _ in 0..100 {
            if TcpStream::connect(address).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("it is still open");
    }
}
