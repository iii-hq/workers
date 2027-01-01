//! Carries a SOCKS5 client's connection to a route's daemon, and asks the daemon a second time
//! when the first gets no answer within a second.
//!
//! An exit node with a userspace network stack drops a new connection without a word when it
//! repeats one, from the same port to the same destination, that the destination closed first less
//! than a minute ago (<https://github.com/tailscale/tailscale/issues/22083>). The daemon picks that
//! port at random, so now and then a connection to a healthy destination hangs until the daemon's
//! proxy gives up after five seconds. Another connection gets another port.
//!
//! What a caller can rely on:
//! - Nothing it sends after its request is read before one connection stands, so all of it goes
//!   over that one. The other is closed without having carried a byte of it. After a failure it is
//!   thrown away.
//! - Both go to the same daemon, and the second starts only while the route's gate is open.
//! - A route that names what may be asked for ([`Only`]) has every request read first. One that is
//!   not allowed is refused here, and the daemon never sees it.
//! - A failure of the first ends the wait. A destination that cannot be reached is reported as
//!   soon as without the second.
//!
//! Closing a connection does not stop the daemon from dialling for it, up to five seconds long. So
//! the destination may see the other one open and close without a byte, and what the gate cannot
//! prevent for one connection when the route's node stops (see [`super::gate`]) holds for both.

use std::io;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::TcpStream;
use tokio::time::timeout;

use super::confine::Only;

/// How long the first connection goes unanswered before the second starts: usually longer than an
/// exit node far away takes, and early enough for the second to stand before the first gives up.
pub const SECOND_AFTER: Duration = Duration::from_secs(1);

/// How long what a client sent too early is read away after a failure, so that closing the
/// connection does not take the answer with it.
const DRAIN: Duration = Duration::from_secs(1);

/// Accepts this side without authentication, which is what the daemon's proxy does.
const ACCEPTED: [u8; 2] = [5, 0];

/// "Connection not allowed by ruleset" and "Command not supported" (RFC 1928, section 6).
const NOT_ALLOWED: u8 = 2;
const NOT_SUPPORTED: u8 = 7;

/// Carries `client` to the daemon's SOCKS5 proxy at `inner_port` until either ends. `open` says
/// whether the route's gate is open. Whatever is not a plain `CONNECT` is passed on as it comes,
/// unless the route says what `only` may be asked for: then it is refused.
pub async fn carry(
    mut client: TcpStream,
    inner_port: u16,
    after: Duration,
    only: &Only,
    open: impl Fn() -> bool,
) -> io::Result<()> {
    let client = &mut client;
    let mut first = TcpStream::connect(("127.0.0.1", inner_port)).await?;
    // Closed while connecting: nothing is passed on.
    if !open() {
        return Ok(());
    }
    let mut greeting = vec![0; 2];
    client.read_exact(&mut greeting).await?;
    if greeting[0] != 5 && only.strict() {
        return Ok(());
    }
    let methods = usize::from(greeting[1]);
    if greeting[0] == 5 {
        extend(client, &mut greeting, methods).await?;
    }
    first.write_all(&greeting).await?;
    if greeting[0] != 5 {
        return pass_on(client, &mut first).await;
    }
    let mut method = [0; 2];
    first.read_exact(&mut method).await?;
    client.write_all(&method).await?;
    if method != ACCEPTED {
        if only.strict() {
            return Ok(());
        }
        return pass_on(client, &mut first).await;
    }
    let (request, plain) = read_request(client).await?;
    if let Some(refusal) = refusal(&request, plain, only) {
        return fail(client, &[5, refusal, 0, 1, 0, 0, 0, 0, 0, 0]).await;
    }
    // The gate has closed with it: the client sees what it sees at any closed gate.
    if !only.stands() {
        return Ok(());
    }
    first.write_all(&request).await?;
    if !plain {
        return pass_on(client, &mut first).await;
    }
    let (reply, mut inner) = {
        let first = async {
            let reply = read_reply(&mut first).await?;
            Ok::<_, io::Error>((reply, first))
        };
        let second = async {
            tokio::time::sleep(after).await;
            if gone(client).await {
                return None;
            }
            connect(inner_port, &greeting, &request, &open).await
        };
        tokio::select! {
            // A second that stands wins over a first that failed at the same moment.
            biased;
            Some(second) = second => {
                tracing::info!("an egress route's second connection stood before its first");
                second
            }
            first = first => first?,
        }
    };
    if reply[1] != 0 {
        return fail(client, &reply).await;
    }
    client.write_all(&reply).await?;
    pass_on(client, &mut inner).await
}

/// Why a request may not be passed on, as the answer to it says it; `None`: it may. A `plain` one
/// is a `CONNECT` read to its end, which its port ends.
fn refusal(request: &[u8], plain: bool, only: &Only) -> Option<u8> {
    if !only.strict() {
        return None;
    }
    match request {
        [.., high, low] if plain => {
            (!only.allows(u16::from_be_bytes([*high, *low]))).then_some(NOT_ALLOWED)
        }
        _ => Some(NOT_SUPPORTED),
    }
}

/// Gives the client an answer that ends its connection.
async fn fail(client: &mut TcpStream, reply: &[u8]) -> io::Result<()> {
    client.write_all(reply).await?;
    client.shutdown().await?;
    let _ = timeout(DRAIN, tokio::io::copy(client, &mut tokio::io::sink())).await;
    Ok(())
}

async fn pass_on(client: &mut TcpStream, inner: &mut TcpStream) -> io::Result<()> {
    copy_bidirectional(client, inner).await.map(|_| ())
}

/// Asks the daemon for `request` over a connection of its own. `None` unless it stands.
async fn connect(
    inner_port: u16,
    greeting: &[u8],
    request: &[u8],
    open: &impl Fn() -> bool,
) -> Option<(Vec<u8>, TcpStream)> {
    if !open() {
        return None;
    }
    let mut inner = TcpStream::connect(("127.0.0.1", inner_port)).await.ok()?;
    if !open() {
        return None;
    }
    inner.write_all(greeting).await.ok()?;
    let mut method = [0; 2];
    inner.read_exact(&mut method).await.ok()?;
    // The gate may have closed since. Its watcher ends this task, but not before it runs again.
    if method != ACCEPTED || !open() {
        return None;
    }
    inner.write_all(request).await.ok()?;
    let reply = read_reply(&mut inner).await.ok()?;
    (reply[1] == 0).then_some((reply, inner))
}

/// Whether the client has ended its side, as far as can be told without waiting or taking what it
/// sent: one that sent something first still counts as there.
async fn gone(client: &TcpStream) -> bool {
    let mut byte = [0; 1];
    tokio::select! {
        biased;
        peeked = client.peek(&mut byte) => !matches!(peeked, Ok(1..)),
        () = std::future::ready(()) => false,
    }
}

/// A request as the client sent it, and whether it is a `CONNECT`. One this side cannot read to its
/// end is no `CONNECT`, and only its start is read.
async fn read_request(client: &mut TcpStream) -> io::Result<(Vec<u8>, bool)> {
    let mut request = vec![0; 4];
    client.read_exact(&mut request).await?;
    let whole = request[0] == 5 && read_address(client, &mut request).await?;
    let connect = whole && request[1] == 1;
    Ok((request, connect))
}

/// The daemon's answer to a request, to its last byte and no further.
async fn read_reply(inner: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut reply = vec![0; 4];
    inner.read_exact(&mut reply).await?;
    if reply[0] != 5 || !read_address(inner, &mut reply).await? {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(reply)
}

/// Reads the address and port that follow the four bytes in `message`. `false`, with nothing read,
/// for a kind of address this side does not know.
async fn read_address(from: &mut TcpStream, message: &mut Vec<u8>) -> io::Result<bool> {
    let length = match message[3] {
        1 => 4,
        3 => {
            extend(from, message, 1).await?;
            usize::from(message[4])
        }
        4 => 16,
        _ => return Ok(false),
    };
    extend(from, message, length + 2).await?;
    Ok(true)
}

async fn extend(from: &mut TcpStream, message: &mut Vec<u8>, more: usize) -> io::Result<()> {
    let start = message.len();
    message.resize(start + more, 0);
    from.read_exact(&mut message[start..]).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use tokio::net::TcpListener;

    use super::*;

    const SOON: Duration = Duration::from_millis(400);
    const REQUEST: &[u8] = b"\x05\x01\x00\x03\x0bexample.com\x01\xbb";
    const STANDS: &[u8] = &[5, 0, 0, 1, 127, 0, 0, 1, 0, 80];
    const FAILED: &[u8] = &[5, 1, 0, 1, 0, 0, 0, 0, 0, 0];

    /// When the stand-in daemon answers a connection's request.
    #[derive(Clone, Copy, PartialEq)]
    enum When {
        AtOnce,
        /// Once the second connection has sent its request.
        AfterSecond,
        Never,
    }
    use When::{AfterSecond, AtOnce, Never};

    type Answer = (When, &'static [u8]);

    /// What each connection to the daemon sent after its greeting, and whether it has ended.
    type Sent = Vec<(Vec<u8>, bool)>;

    #[derive(Clone, Default)]
    struct Seen(Arc<Mutex<Sent>>);

    impl Seen {
        fn all(&self) -> Sent {
            self.0.lock().unwrap().clone()
        }

        async fn until(&self, done: impl Fn(&Sent) -> bool) -> Sent {
            timeout(Duration::from_secs(5), async {
                while !done(&self.all()) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("the daemon saw {:?}", self.all()));
            self.all()
        }
    }

    /// A daemon's proxy that gives its first connection the first of `answers`, and so on.
    async fn daemon(answers: &'static [Answer]) -> (u16, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Seen::default();
        let all = seen.clone();
        tokio::spawn(async move {
            for (index, (when, answer)) in answers.iter().enumerate() {
                let (mut stream, _) = listener.accept().await.unwrap();
                all.0.lock().unwrap().push((Vec::new(), false));
                let all = all.clone();
                tokio::spawn(async move {
                    let mut greeting = [0; 3];
                    let _ = stream.read_exact(&mut greeting).await;
                    let _ = stream.write_all(&ACCEPTED).await;
                    let (mut from, mut to) = stream.into_split();
                    let others = all.clone();
                    tokio::spawn(async move {
                        while *when == Never
                            || (*when == AfterSecond
                                && !others.all().get(1).is_some_and(|(sent, _)| sent == REQUEST))
                        {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        let _ = to.write_all(answer).await;
                        // Kept open: only the other side ends a connection here.
                        std::future::pending::<()>().await;
                    });
                    let mut chunk = [0; 1024];
                    while let Ok(read @ 1..) = from.read(&mut chunk).await {
                        all.0.lock().unwrap()[index]
                            .0
                            .extend_from_slice(&chunk[..read]);
                    }
                    all.0.lock().unwrap()[index].1 = true;
                });
            }
        });
        (port, seen)
    }

    /// A client whose connection is carried to the daemon at `inner_port` while `open`.
    async fn client(inner_port: u16, open: impl Fn() -> bool + Send + Sync + 'static) -> TcpStream {
        client_of(inner_port, Only::default(), open).await
    }

    /// The same, on a route whose callers may ask for `only` this.
    async fn client_of(
        inner_port: u16,
        only: Only,
        open: impl Fn() -> bool + Send + Sync + 'static,
    ) -> TcpStream {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (served, _) = listener.accept().await.unwrap();
        tokio::spawn(async move {
            let _ = carry(served, inner_port, SOON, &only, open).await;
        });
        client
    }

    async fn asked(inner_port: u16) -> TcpStream {
        let mut client = client(inner_port, || true).await;
        greet(&mut client).await;
        client.write_all(REQUEST).await.unwrap();
        client
    }

    /// A route that lets its callers ask for port 443, over TCP.
    fn https() -> Only {
        let route = crate::egress::config::RouteConfig {
            ports: vec![443],
            ..Default::default()
        };
        Only::of(&route, None)
    }

    #[tokio::test]
    async fn what_a_route_does_not_allow_never_reaches_the_daemon() {
        let refused: [(&[u8], u8); 4] = [
            // Another port, by name and by address.
            (b"\x05\x01\x00\x03\x0bexample.com\x00\x50", NOT_ALLOWED),
            (&[5, 1, 0, 1, 192, 0, 2, 1, 0, 80], NOT_ALLOWED),
            // UDP, to the port it allows for TCP.
            (&[5, 3, 0, 1, 0, 0, 0, 0, 1, 0xbb], NOT_SUPPORTED),
            (&[5, 2, 0, 1, 192, 0, 2, 1, 1, 0xbb], NOT_SUPPORTED),
        ];
        for (request, code) in refused {
            let (port, seen) = daemon(&[(AtOnce, STANDS)]).await;
            let mut client = client_of(port, https(), || true).await;
            greet(&mut client).await;
            client.write_all(request).await.unwrap();
            assert_eq!(reply(&mut client).await[..2], [5, code], "{request:?}");
            drop(client);
            let sent = seen.until(|sent| sent.first().is_some_and(|(_, ended)| *ended));
            assert_eq!(sent.await, [(Vec::new(), true)], "{request:?}");
        }
    }

    #[tokio::test]
    async fn what_a_route_allows_is_carried_as_ever() {
        let (port, seen) = daemon(&[(AtOnce, STANDS)]).await;
        let mut client = client_of(port, https(), || true).await;
        greet(&mut client).await;
        client.write_all(REQUEST).await.unwrap();
        assert_eq!(reply(&mut client).await, STANDS);
        seen.until(|sent| sent[0].0 == REQUEST).await;
    }

    async fn greet(client: &mut TcpStream) {
        client.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0; 2];
        client.read_exact(&mut method).await.unwrap();
        assert_eq!(method, ACCEPTED);
    }

    async fn reply(client: &mut TcpStream) -> Vec<u8> {
        let mut reply = vec![0; 10];
        timeout(Duration::from_secs(5), client.read_exact(&mut reply))
            .await
            .expect("an answer")
            .unwrap();
        reply
    }

    #[tokio::test]
    async fn a_second_connection_carries_what_the_first_left_unanswered_and_only_it() {
        let (port, seen) = daemon(&[(Never, STANDS), (AtOnce, STANDS), (AtOnce, STANDS)]).await;
        let mut client = asked(port).await;
        // Sent before any answer, as a client may.
        client.write_all(b"once").await.unwrap();
        assert_eq!(reply(&mut client).await, STANDS);
        client.write_all(b" and more").await.unwrap();
        let whole = [REQUEST, b"once and more"].concat();
        let all = seen
            .until(|all| all.len() == 2 && all[0].1 && all[1].0 == whole)
            .await;
        assert_eq!(all[0].0, REQUEST, "the first carried nothing of it");
        assert!(!all[1].1);
    }

    #[tokio::test]
    async fn a_first_that_answers_in_time_stays_alone() {
        let (port, seen) = daemon(&[(AtOnce, STANDS), (AtOnce, STANDS)]).await;
        let mut client = asked(port).await;
        assert_eq!(reply(&mut client).await, STANDS);
        tokio::time::sleep(SOON * 2).await;
        assert_eq!(seen.all().len(), 1);
    }

    #[tokio::test]
    async fn a_first_that_stands_late_is_used_and_the_second_closed_unused() {
        let (port, seen) = daemon(&[(AfterSecond, STANDS), (Never, STANDS)]).await;
        let mut client = asked(port).await;
        assert_eq!(reply(&mut client).await, STANDS);
        client.write_all(b"once").await.unwrap();
        let whole = [REQUEST, b"once"].concat();
        let all = seen
            .until(|all| all.len() == 2 && all[1].1 && all[0].0 == whole)
            .await;
        assert_eq!(all[1].0, REQUEST);
    }

    #[tokio::test]
    async fn a_refusal_is_passed_on_at_once_without_a_second() {
        let (port, seen) = daemon(&[(AtOnce, FAILED), (AtOnce, STANDS)]).await;
        let mut client = asked(port).await;
        assert_eq!(reply(&mut client).await, FAILED);
        assert_eq!(client.read(&mut [0; 1]).await.unwrap(), 0, "and closed");
        tokio::time::sleep(SOON * 2).await;
        assert_eq!(seen.all().len(), 1);
    }

    #[tokio::test]
    async fn a_destination_that_is_away_is_reported_when_the_first_says_so() {
        // The second never says anything, so an answer can only be the first's.
        let (port, seen) = daemon(&[(AfterSecond, FAILED), (Never, STANDS)]).await;
        let mut client = asked(port).await;
        assert_eq!(reply(&mut client).await, FAILED);
        seen.until(|all| all.len() == 2 && all.iter().all(|(_, ended)| *ended))
            .await;
    }

    #[tokio::test]
    async fn a_second_that_is_refused_leaves_the_first_to_answer() {
        let (port, seen) = daemon(&[(AfterSecond, STANDS), (AtOnce, FAILED)]).await;
        let mut client = asked(port).await;
        assert_eq!(reply(&mut client).await, STANDS);
        assert_eq!(seen.all().len(), 2);
    }

    #[tokio::test]
    async fn a_second_asks_for_nothing_once_the_gate_is_closed() {
        // The gate is asked after the first connect, before and after the second, and once more
        // after the second's greeting.
        for (open_for, connections) in [(1, 1), (2, 2), (3, 2)] {
            let (port, seen) = daemon(&[(Never, STANDS), (AtOnce, STANDS)]).await;
            let asks = AtomicUsize::new(0);
            let mut client =
                client(port, move || asks.fetch_add(1, Ordering::SeqCst) < open_for).await;
            greet(&mut client).await;
            client.write_all(REQUEST).await.unwrap();
            if connections == 1 {
                tokio::time::sleep(SOON * 3).await;
                assert_eq!(seen.all().len(), 1, "open for {open_for}");
                continue;
            }
            // It has ended, so nothing can follow what it sent.
            let all = seen.until(|all| all.len() == 2 && all[1].1).await;
            assert!(all[1].0.is_empty(), "open for {open_for}");
        }
    }

    #[tokio::test]
    async fn no_second_starts_for_a_client_that_hung_up() {
        let (port, seen) = daemon(&[(Never, STANDS), (AtOnce, STANDS)]).await;
        let client = asked(port).await;
        seen.until(|all| all.len() == 1 && all[0].0 == REQUEST)
            .await;
        drop(client);
        tokio::time::sleep(SOON * 3).await;
        assert_eq!(seen.all().len(), 1);
    }

    #[tokio::test]
    async fn anything_but_a_connect_is_passed_on_as_it_comes_and_never_repeated() {
        // UDP ASSOCIATE, and a kind of address nobody knows.
        for request in [
            &b"\x05\x03\x00\x01\0\0\0\0\0\0rest"[..],
            b"\x05\x01\x00\x09rest",
        ] {
            let (port, seen) = daemon(&[(Never, STANDS), (AtOnce, STANDS)]).await;
            let mut client = client(port, || true).await;
            greet(&mut client).await;
            client.write_all(request).await.unwrap();
            tokio::time::sleep(SOON * 2).await;
            assert_eq!(seen.all(), [(request.to_vec(), false)]);
        }
    }

    #[tokio::test]
    async fn a_client_still_sending_when_a_failure_comes_can_end_and_read_it() {
        let (port, _) = daemon(&[(AtOnce, FAILED)]).await;
        let mut client = client(port, || true).await;
        greet(&mut client).await;
        // More than the sockets hold, so it only gets through if it is read.
        let early = vec![7; 16 << 20];
        let mut all = Vec::new();
        timeout(Duration::from_secs(10), async {
            client.write_all(REQUEST).await.unwrap();
            client.write_all(&early).await.unwrap();
            client.read_to_end(&mut all).await.unwrap();
        })
        .await
        .unwrap();
        assert_eq!(all, FAILED);
    }

    #[tokio::test]
    async fn a_request_in_pieces_and_other_addresses_are_read_whole() {
        const V6: &[u8] = b"\x05\x01\x00\x04\x20\x01\x0d\xb8\0\0\0\0\0\0\0\0\0\0\0\x01\x01\xbb";
        const V4: &[u8] = b"\x05\x01\x00\x01\xcb\x00\x71\x0a\x01\xbb";
        const V6_STANDS: &[u8] = b"\x05\x00\x00\x04\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x01\x00\x50";
        for request in [V6, V4] {
            let (port, seen) = daemon(&[(Never, STANDS), (AtOnce, V6_STANDS)]).await;
            let mut client = client(port, || true).await;
            greet(&mut client).await;
            for byte in request {
                client.write_all(&[*byte]).await.unwrap();
                tokio::task::yield_now().await;
            }
            let mut reply = vec![0; V6_STANDS.len()];
            timeout(Duration::from_secs(5), client.read_exact(&mut reply))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(reply, V6_STANDS);
            client.write_all(b"once").await.unwrap();
            let whole = [request, b"once"].concat();
            seen.until(|all| all.len() == 2 && all[0].0 == request && all[1].0 == whole)
                .await;
        }
    }

    #[tokio::test]
    async fn a_client_the_daemon_does_not_accept_is_passed_on() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut client = client(port, || true).await;
        client.write_all(&[5, 1, 2]).await.unwrap();
        let (mut daemon, _) = listener.accept().await.unwrap();
        let mut greeting = [0; 3];
        daemon.read_exact(&mut greeting).await.unwrap();
        daemon.write_all(&[5, 0xff]).await.unwrap();
        let mut method = [0; 2];
        client.read_exact(&mut method).await.unwrap();
        assert_eq!((greeting, method), ([5, 1, 2], [5, 0xff]));
        client.write_all(b"more").await.unwrap();
        let mut more = [0; 4];
        daemon.read_exact(&mut more).await.unwrap();
        assert_eq!(&more, b"more");
    }
}
