//! A dev server that isn't up yet. Somebody opens `localhost:5173`, nothing
//! listens there, and Chromium shows its error page. The tab then waits: it
//! opens the address by itself as soon as something listens, for
//! [`PATIENCE`].
//!
//! The worker does this and not the page that shows the tab: a tab has any
//! number of viewers or none, and is to be opened once.
//!
//! Only a refused connection is waited on, only on a loopback address that
//! somebody told this tab to open, and only where `localhost` is this worker's
//! own (`Tab::shares_localhost`). A look at the port is a connection that is
//! closed again, no request.

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Serialize;
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep, timeout};

use crate::config::{WorkerConfig, origin_policy_for};
use crate::functions::sessions::check_scheme;
use crate::session::{Session, Sessions, Tab};

/// How long a tab waits for its server.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
/// Between two looks at the port.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// A loopback connection takes no time; one that does is not answered.
const LOOK_TIMEOUT: Duration = Duration::from_millis(500);
/// Each load that is refused although something listens doubles the pause
/// before the next, this often at most.
const MAX_DOUBLINGS: u32 = 4;
/// Chromium's word for a port where nothing listens.
const REFUSED: &str = "net::ERR_CONNECTION_REFUSED";

/// The server a tab waits for, as `browser::sessions::list` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AwaitedServer {
    /// The address that didn't answer.
    pub url: String,
    /// True while the tab opens it by itself as soon as something listens
    /// there; false once it has given up, after 5 minutes, and with
    /// `form_sent`.
    pub trying: bool,
    /// The page was sent a form. It is not opened by itself: that would load
    /// it without the form, or send the form twice.
    pub form_sent: bool,
}

/// A loopback address and port.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Server {
    addresses: Vec<SocketAddr>,
}

impl Server {
    fn of(url: &str) -> Option<Self> {
        let url = url::Url::parse(url).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let port = url.port_or_known_default()?;
        let hosts: Vec<IpAddr> = match url.host()? {
            // Chromium takes these for loopback itself, whatever the system's
            // resolver says, and tries both.
            url::Host::Domain(name) if is_localhost(name) => {
                vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]
            }
            url::Host::Domain(_) => return None,
            url::Host::Ipv4(ip) => vec![loopback(ip.into())?],
            url::Host::Ipv6(ip) => vec![loopback(ip.to_canonical())?],
        };
        Some(Self {
            addresses: hosts.into_iter().map(|ip| (ip, port).into()).collect(),
        })
    }

    async fn listens(&self) -> bool {
        for address in &self.addresses {
            if let Ok(Ok(stream)) = timeout(LOOK_TIMEOUT, TcpStream::connect(address)).await {
                // A connection to a free port of the range the system hands
                // out can get that very port and reach itself.
                if stream.local_addr().ok() != stream.peer_addr().ok() {
                    return true;
                }
            }
        }
        false
    }
}

fn is_localhost(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name);
    name == "localhost" || name.ends_with(".localhost")
}

/// Where `ip` leads if that is this machine; "any address" leads there too.
fn loopback(ip: IpAddr) -> Option<IpAddr> {
    match ip {
        IpAddr::V4(any) if any.is_unspecified() => Some(Ipv4Addr::LOCALHOST.into()),
        IpAddr::V6(any) if any.is_unspecified() => Some(Ipv6Addr::LOCALHOST.into()),
        ip => ip.is_loopback().then_some(ip),
    }
}

/// The request for a tab's top document. The events come in this order: the
/// request, its failure, and the error page, under the same id.
#[derive(Debug, Default)]
pub struct DocumentRequest {
    id: String,
    form: bool,
    refused: bool,
}

/// A load that found nobody listening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    form: bool,
}

impl DocumentRequest {
    /// Also for each redirect, which may turn a form into a plain request.
    pub fn started(&mut self, id: &str, method: &str) {
        *self = Self {
            id: id.to_string(),
            form: method != "GET",
            refused: false,
        };
    }

    pub fn failed(&mut self, id: &str, error: &str) {
        if self.id == id {
            self.refused = error == REFUSED;
        }
    }

    /// Whether the error page that arrives for request `id` is there because
    /// nothing listened.
    pub fn refusal(&self, id: &str) -> Option<Refusal> {
        (self.refused && self.id == id).then_some(Refusal { form: self.form })
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Look(String, Server),
    /// Its time is up, just now.
    GiveUp,
    /// The tab went elsewhere, sleeps or closed.
    Stop,
}

#[derive(Debug)]
struct Waiting {
    url: String,
    server: Server,
    until: Instant,
    trying: bool,
    form: bool,
}

/// What one tab was told to open, and what it waits for.
#[derive(Debug, Default)]
struct State {
    asked: Option<Server>,
    /// An agent's wait ends when a person takes the page, even briefly.
    holds: Option<u64>,
    /// Goes up whenever a wait begins or is called off; whoever tries for an
    /// earlier one stops.
    turn: u64,
    waiting: Option<Waiting>,
}

impl State {
    fn ask(&mut self, server: Option<Server>) {
        self.asked = server;
        self.turn += 1;
        self.waiting = None;
    }

    /// Returns the turn to try for when a wait begins.
    fn arrive(&mut self, url: &str, refusal: Option<Refusal>, now: Instant) -> Option<u64> {
        let refused = refusal.zip(Server::of(url));
        let Some((Refusal { form }, server)) =
            refused.filter(|(_, server)| self.asked.as_ref() == Some(server))
        else {
            self.turn += 1;
            self.waiting = None;
            return None;
        };
        // Refused again: whoever tries goes on with the time that is left,
        // and a tab that gave up stays so until somebody asks it.
        if !form && let Some(waiting) = self.waiting.as_mut().filter(|w| !w.form) {
            waiting.url = url.to_string();
            return None;
        }
        self.turn += 1;
        self.waiting = Some(Waiting {
            url: url.to_string(),
            server,
            until: now + PATIENCE,
            trying: !form,
            form,
        });
        (!form).then_some(self.turn)
    }

    fn next(&mut self, turn: u64, now: Instant) -> Next {
        match &mut self.waiting {
            Some(waiting) if self.turn == turn && waiting.trying => {
                if now < waiting.until {
                    return Next::Look(waiting.url.clone(), waiting.server.clone());
                }
                waiting.trying = false;
                Next::GiveUp
            }
            _ => Next::Stop,
        }
    }

    fn due(&self, turn: u64, now: Instant) -> bool {
        self.turn == turn
            && self
                .waiting
                .as_ref()
                .is_some_and(|waiting| waiting.trying && now < waiting.until)
    }

    /// There is nothing to wait for any more. Whether that is news.
    fn end(&mut self, turn: u64) -> bool {
        self.turn == turn && self.waiting.take().is_some()
    }
}

/// What every tab waits for, by session id.
#[derive(Debug, Default)]
pub struct AwaitedServers(Mutex<HashMap<String, State>>);

impl Sessions {
    pub(crate) fn await_server(&self, tab: &Tab, url: &str, by_person: bool) {
        let server = Server::of(url).filter(|_| tab.shares_localhost());
        let holds = (!by_person).then(|| self.read_holds(|h| h.times_for(&tab.id)));
        let mut tabs = self.awaited.lock();
        let state = tabs.entry(tab.id.clone()).or_default();
        state.ask(server);
        state.holds = holds;
    }

    pub(crate) fn may_retry(&self, id: &str) -> bool {
        let holds = self.awaited.lock().get(id).and_then(|state| state.holds);
        holds.is_none_or(|times| {
            self.read_holds(|h| !h.is_held(id) && !h.came_since(Some(id), times))
        })
    }
}

impl AwaitedServers {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, State>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The tab's top document is now at `url`, or was refused there. When a
    /// wait begins, the turn it returns goes to [`wait_for`].
    pub fn arrived(&self, session_id: &str, url: &str, refusal: Option<Refusal>) -> Option<u64> {
        // The blank page a tab starts with; nobody goes there from another.
        if url == "about:blank" {
            return None;
        }
        self.lock()
            .get_mut(session_id)?
            .arrive(url, refusal, Instant::now())
    }

    /// The tab's page is gone: it goes to sleep, or its browser was lost.
    pub fn stop(&self, session_id: &str) {
        if let Some(state) = self.lock().get_mut(session_id) {
            state.ask(None);
        }
    }

    /// The tab closed.
    pub fn forget(&self, session_id: &str) {
        self.lock().remove(session_id);
    }

    pub fn of(&self, session_id: &str) -> Option<AwaitedServer> {
        let tabs = self.lock();
        let waiting = tabs.get(session_id)?.waiting.as_ref()?;
        Some(AwaitedServer {
            url: waiting.url.clone(),
            trying: waiting.trying,
            form_sent: waiting.form,
        })
    }

    fn next(&self, session_id: &str, turn: u64) -> Next {
        self.lock()
            .get_mut(session_id)
            .map_or(Next::Stop, |state| state.next(turn, Instant::now()))
    }

    fn due(&self, session_id: &str, turn: u64) -> bool {
        self.lock()
            .get(session_id)
            .is_some_and(|state| state.due(turn, Instant::now()))
    }

    fn end(&self, session_id: &str, turn: u64) -> bool {
        self.lock()
            .get_mut(session_id)
            .is_some_and(|state| state.end(turn))
    }
}

/// How a load ended that the tab started by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opened {
    /// Nobody listened after all.
    Refused,
    /// Anything else, good or bad: a page, a file, an error, no answer in time.
    Over,
}

/// The tab that waits. The tests have one of their own.
trait WaitingTab {
    /// Scheme and origin policy let it open `url`, as they are now.
    fn allowed(&self, url: &str) -> bool;
    fn listens(&self, server: &Server) -> impl Future<Output = bool> + Send;
    fn open(&self, url: &str) -> impl Future<Output = Opened> + Send;
    /// What the list says of the tab has changed.
    fn tell(&self) -> impl Future<Output = ()> + Send;
}

/// Look, open, and go on until the wait has ended one way or another. However
/// it ends, the list no longer says that the tab is trying.
async fn follow(awaited: &AwaitedServers, session_id: &str, turn: u64, tab: &impl WaitingTab) {
    tab.tell().await;
    let mut refusals = 0;
    // At once: the server may have come up since the page was refused.
    let mut pause = Duration::ZERO;
    loop {
        sleep(pause).await;
        let (url, server) = match awaited.next(session_id, turn) {
            Next::Look(url, server) => (url, server),
            Next::GiveUp => return tab.tell().await,
            Next::Stop => return,
        };
        if !tab.allowed(&url) {
            break;
        }
        if !tab.listens(&server).await {
            refusals = 0;
            pause = LOOK_EVERY;
            continue;
        }
        if tab.open(&url).await == Opened::Over {
            break;
        }
        pause = LOOK_EVERY * (1 << refusals);
        refusals = MAX_DOUBLINGS.min(refusals + 1);
    }
    if awaited.end(session_id, turn) {
        tab.tell().await;
    }
}

struct LiveTab {
    sessions: Arc<Sessions>,
    session: Arc<Session>,
    turn: u64,
}

impl WaitingTab for LiveTab {
    fn allowed(&self, url: &str) -> bool {
        self.sessions.may_retry(&self.session.id) && allowed(&self.sessions.config.load(), url)
    }

    async fn listens(&self, server: &Server) -> bool {
        server.listens().await
    }

    async fn open(&self, url: &str) -> Opened {
        let session = &self.session;
        let _navigation = session.navigation_lock.lock().await;
        // Somebody else had the tab meanwhile: `follow` sees what is left.
        if !self.sessions.awaited.due(&session.id, self.turn) {
            return Opened::Refused;
        }
        let config = self.sessions.config.load_full();
        if !self.allowed(url) || session.asks().count() != 0 {
            return Opened::Over;
        }
        let allow_http = config.allowed_schemes.iter().any(|s| s == "http");
        let budget = Duration::from_millis(config.default_timeout_ms);
        session.clear_navigation_error();
        let outcome = session
            .navigate_like_a_browser(url, allow_http, budget)
            .await;
        let denied = session.take_navigation_error().is_some();
        match outcome {
            Ok(outcome) if !denied && outcome.error.as_deref() == Some(REFUSED) => Opened::Refused,
            _ => Opened::Over,
        }
    }

    async fn tell(&self) {
        self.sessions.emit_updated(&self.session.tab).await;
    }
}

fn allowed(config: &WorkerConfig, url: &str) -> bool {
    check_scheme(config, url).is_ok() && origin_policy_for(config, url).access
}

/// Wait for the server of a load that was refused, and open its address once
/// it is up. Returns when there is nothing left to try.
pub async fn wait_for(sessions: Arc<Sessions>, session: Arc<Session>, turn: u64) {
    let tab = LiveTab {
        sessions,
        session,
        turn,
    };
    follow(&tab.sessions.awaited, &tab.session.id, turn, &tab).await;
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    const DEV: &str = "http://localhost:5173/";
    const PEARS: &str = "https://pears.example/";
    const PLAIN: Option<Refusal> = Some(Refusal { form: false });

    fn at(address: &str) -> SocketAddr {
        address.parse().unwrap()
    }

    fn asked(url: &str) -> State {
        let mut state = State::default();
        state.ask(Server::of(url));
        state
    }

    /// A tab that was told to open `DEV` and found nothing there.
    fn waiting(now: Instant) -> (State, u64) {
        let mut state = asked(DEV);
        let turn = state.arrive(DEV, PLAIN, now).expect("a wait begins");
        (state, turn)
    }

    fn looks(state: &mut State, turn: u64, now: Instant) -> bool {
        matches!(state.next(turn, now), Next::Look(..))
    }

    #[test]
    fn only_loopback_addresses_are_waited_for() {
        let both = Server::of(DEV).unwrap();
        assert_eq!(both.addresses, [at("127.0.0.1:5173"), at("[::1]:5173")]);
        for url in [
            "http://app.localhost:5173/a",
            "http://localhost.:5173/",
            "http://APP.LOCALHOST.:5173/",
        ] {
            assert_eq!(Server::of(url), Some(both.clone()), "{url}");
        }
        for (url, address) in [
            ("http://127.0.0.1:8080/x", "127.0.0.1:8080"),
            ("http://127.1.2.3:8080", "127.1.2.3:8080"),
            ("http://0.0.0.0:3000/", "127.0.0.1:3000"),
            ("http://[::1]:4321/", "[::1]:4321"),
            ("http://[::]:4321/", "[::1]:4321"),
            ("http://[::ffff:127.0.0.1]:4321/", "127.0.0.1:4321"),
            ("https://127.0.0.1/", "127.0.0.1:443"),
        ] {
            let server = Server::of(url).expect(url);
            assert_eq!(server.addresses, [at(address)], "{url}");
        }
        for url in [
            "http://192.168.1.4:3000/",
            "http://[::ffff:192.168.1.4]:3000/",
            "http://[fe80::1]:3000/",
            PEARS,
            "http://localhost.example/",
            "http://notlocalhost:80/",
            "file:///tmp/a.html",
            "about:blank",
            "",
        ] {
            assert_eq!(Server::of(url), None, "{url}");
        }
    }

    #[test]
    fn only_a_refused_connection_is_a_refusal() {
        let ended = |error: Option<&str>| {
            let mut request = DocumentRequest::default();
            request.started("1", "GET");
            if let Some(error) = error {
                request.failed("1", error);
            }
            request.refusal("1")
        };
        assert_eq!(ended(Some(REFUSED)), PLAIN);
        for error in [
            // A port that no page may be loaded from, 6000 for one.
            "net::ERR_UNSAFE_PORT",
            "net::ERR_BLOCKED_BY_CLIENT",
            "net::ERR_EMPTY_RESPONSE",
            "net::ERR_ABORTED",
        ] {
            assert_eq!(ended(Some(error)), None, "{error}");
        }
        assert_eq!(ended(None), None);
    }

    #[test]
    fn a_refusal_is_that_of_the_page_that_arrives() {
        let mut request = DocumentRequest::default();
        request.started("1", "GET");
        request.failed("1", REFUSED);
        assert_eq!(request.refusal("2"), None);
        request.started("2", "GET");
        assert_eq!(request.refusal("2"), None);
        request.failed("1", REFUSED);
        assert_eq!(request.refusal("2"), None);
        // A form, and one whose answer led on to a page.
        request.started("3", "POST");
        request.failed("3", REFUSED);
        assert_eq!(request.refusal("3"), Some(Refusal { form: true }));
        request.started("3", "GET");
        request.failed("3", REFUSED);
        assert_eq!(request.refusal("3"), PLAIN);
    }

    #[test]
    fn a_page_waits_only_for_the_server_somebody_asked_for() {
        let now = Instant::now();
        assert!(asked(PEARS).arrive(DEV, PLAIN, now).is_none());
        let mut other_port = asked("http://localhost:3000/");
        assert!(other_port.arrive(DEV, PLAIN, now).is_none());
        let mut state = asked(DEV);
        assert!(state.arrive(DEV, None, now).is_none());
        assert!(state.waiting.is_none());
        // Another page of the same server, which its own page went to.
        let cart = "http://localhost:5173/a#b";
        assert!(state.arrive(cart, PLAIN, now).is_some());
        assert_eq!(state.waiting.unwrap().url, cart);
    }

    #[test]
    fn it_looks_until_its_time_is_up_and_stays_so_until_asked() {
        let now = Instant::now();
        let (mut state, turn) = waiting(now);
        assert!(looks(&mut state, turn, now));
        let late = now + PATIENCE;
        assert!(!state.due(turn, late));
        assert_eq!(state.next(turn, late), Next::GiveUp);
        assert!(!state.waiting.as_ref().unwrap().trying);
        assert_eq!(state.next(turn, late), Next::Stop);
        // A page that reloads itself is no question.
        assert!(state.arrive(DEV, PLAIN, late).is_none());
        assert!(!state.waiting.as_ref().unwrap().trying);

        state.ask(Server::of(DEV));
        let turn = state.arrive(DEV, PLAIN, late).unwrap();
        assert!(looks(&mut state, turn, late));
    }

    #[test]
    fn it_stops_when_the_tab_goes_elsewhere() {
        let now = Instant::now();
        // As soon as somebody says so, however long that page takes.
        let (mut state, turn) = waiting(now);
        state.ask(Server::of(PEARS));
        assert_eq!(state.next(turn, now), Next::Stop);
        assert!(state.waiting.is_none());

        // And when the tab arrives there by itself.
        let (mut state, turn) = waiting(now);
        assert!(state.arrive(PEARS, None, now).is_none());
        assert_eq!(state.next(turn, now), Next::Stop);
        assert!(state.waiting.is_none());
    }

    #[test]
    fn a_refusal_in_between_gives_no_more_time() {
        let now = Instant::now();
        let (mut state, turn) = waiting(now);
        let later = now + Duration::from_secs(60);
        assert!(state.arrive(DEV, PLAIN, later).is_none(), "one tries");
        assert!(looks(&mut state, turn, later));
        assert_eq!(state.next(turn, now + PATIENCE), Next::GiveUp);
    }

    #[test]
    fn a_form_is_offered_and_not_opened() {
        let now = Instant::now();
        let form = Some(Refusal { form: true });
        let (mut state, turn) = waiting(now);
        assert!(state.arrive(DEV, form, now).is_none());
        assert_eq!(state.next(turn, now), Next::Stop);
        let waiting = state.waiting.as_ref().unwrap();
        assert!(waiting.form && !waiting.trying);
        // Loaded again without the form, it is a page like any other.
        assert!(state.arrive(DEV, PLAIN, now).is_some());
    }

    /// A tab whose looks and loads end as written; past that nobody listens.
    #[derive(Default)]
    struct Script {
        listens: Mutex<VecDeque<bool>>,
        opens: Mutex<VecDeque<Opened>>,
        denied: bool,
        /// What was done, and what the list said whenever it was told.
        log: Mutex<Vec<String>>,
        awaited: AwaitedServers,
        /// Runs when the port is looked at.
        meanwhile: Option<fn(&AwaitedServers)>,
    }

    impl WaitingTab for Script {
        fn allowed(&self, _: &str) -> bool {
            !self.denied
        }
        async fn listens(&self, _: &Server) -> bool {
            if let Some(meanwhile) = self.meanwhile {
                meanwhile(&self.awaited);
            }
            self.listens.lock().unwrap().pop_front().unwrap_or(false)
        }
        async fn open(&self, url: &str) -> Opened {
            self.log.lock().unwrap().push(format!("open {url}"));
            self.opens.lock().unwrap().pop_front().unwrap()
        }
        async fn tell(&self) {
            let said = match self.awaited.of("b1") {
                Some(awaited) if awaited.trying => "trying",
                Some(_) => "gave up",
                None => "nothing",
            };
            self.log.lock().unwrap().push(said.to_string());
        }
    }

    /// What happens after `DEV` was refused, and how long it takes.
    async fn play(script: Script) -> (Vec<String>, Duration) {
        let start = Instant::now();
        let mut state = asked(DEV);
        let turn = state.arrive(DEV, PLAIN, start).unwrap();
        script.awaited.lock().insert("b1".to_string(), state);
        follow(&script.awaited, "b1", turn, &script).await;
        let trying = script.awaited.of("b1").is_some_and(|a| a.trying);
        assert!(!trying, "nobody tries any more");
        (script.log.into_inner().unwrap(), start.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_is_up_by_now_is_opened_at_once() {
        let (log, took) = play(Script {
            listens: Mutex::new([true].into()),
            opens: Mutex::new([Opened::Over].into()),
            ..Script::default()
        })
        .await;
        assert_eq!(log, ["trying", format!("open {DEV}").as_str(), "nothing"]);
        assert!(took < LOOK_EVERY);
    }

    /// A timeout, a file, an answer without a page and a dead browser all come
    /// back as `Over`: whether a page arrived or not, the wait has ended.
    #[tokio::test(start_paused = true)]
    async fn one_load_that_is_not_refused_ends_the_wait_and_says_so() {
        let (log, _) = play(Script {
            listens: Mutex::new([false, false, true, true].into()),
            opens: Mutex::new([Opened::Over].into()),
            ..Script::default()
        })
        .await;
        assert_eq!(log, ["trying", format!("open {DEV}").as_str(), "nothing"]);
    }

    #[tokio::test(start_paused = true)]
    async fn it_says_so_when_its_time_is_up() {
        let (log, took) = play(Script::default()).await;
        assert_eq!(log, ["trying", "gave up"]);
        assert!(took >= PATIENCE && took < PATIENCE + LOOK_EVERY * 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_port_that_listens_and_refuses_is_not_hammered() {
        let (log, _) = play(Script {
            listens: Mutex::new(vec![true; 1_000].into()),
            opens: Mutex::new(vec![Opened::Refused; 1_000].into()),
            ..Script::default()
        })
        .await;
        let opens = log.iter().filter(|line| line.starts_with("open")).count();
        assert!((10..50).contains(&opens), "{opens}");
        assert_eq!(log.last().unwrap(), "gave up");
    }

    #[tokio::test(start_paused = true)]
    async fn a_denied_address_is_neither_looked_at_nor_opened() {
        let (log, _) = play(Script {
            denied: true,
            listens: Mutex::new([true].into()),
            ..Script::default()
        })
        .await;
        assert_eq!(log, ["trying", "nothing"]);
    }

    /// Sleep and a lost browser (`stop`), close (`forget`). Whoever does it
    /// tells it.
    #[tokio::test(start_paused = true)]
    async fn it_ends_with_the_tabs_page() {
        let ends: [fn(&AwaitedServers); 2] = [|tabs| tabs.stop("b1"), |tabs| tabs.forget("b1")];
        for meanwhile in ends {
            let (log, took) = play(Script {
                meanwhile: Some(meanwhile),
                ..Script::default()
            })
            .await;
            assert_eq!(log, ["trying"]);
            assert!(took < PATIENCE);
        }
    }

    #[test]
    fn scheme_and_origin_policy_are_asked() {
        assert!(allowed(&WorkerConfig::default(), DEV));
        let https_only = WorkerConfig {
            allowed_schemes: vec!["https".to_string()],
            ..WorkerConfig::default()
        };
        assert!(!allowed(&https_only, DEV));
        let deny = serde_json::json!({ "access": "deny" });
        let denied = WorkerConfig {
            default_origin_policy: Some(serde_json::from_value(deny).unwrap()),
            ..WorkerConfig::default()
        };
        assert!(!allowed(&denied, DEV));
    }

    #[tokio::test]
    async fn a_look_finds_who_listens_on_either_address() {
        for host in ["127.0.0.1", "[::1]"] {
            // A machine without IPv6 has nothing to find there.
            let Ok(listener) = tokio::net::TcpListener::bind(format!("{host}:0")).await else {
                continue;
            };
            let port = listener.local_addr().unwrap().port();
            let server = Server::of(&format!("http://localhost:{port}/")).unwrap();
            assert!(server.listens().await, "{host}");
            drop(listener);
            assert!(!server.listens().await, "{host}");
        }
    }
}
