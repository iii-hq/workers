//! The listener for a server without `IDLE`, against the IMAP stand-in: it
//! announces new mail on the interval, asks the server nothing while nothing
//! observes, passes over the mail of that time and no other, and resumes after
//! a dropped connection. The catch-up is off, as it is by default, unless a
//! test turns it on.

#[path = "common/imap.rs"]
mod imap;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use email::events::Event;
use email::events::dispatcher::{Delivery, EventDispatcher};
use email::provider::imap::connection::has_idle;
use email::provider::imap::idle::Feed;
use email::provider::imap::lost_fetches::LostFetches;
use email::provider::imap::poll::{self, Seen};
use email::provider::imap::resume::{Mark, MarkStore, Place, Stored};
use imap::{Mail, Server};

const INTERVAL_MS: u64 = 60_000;

/// The engine as the listener sees it, and its mark store.
#[derive(Default)]
struct World {
    observed: AtomicBool,
    /// The engine reports an observer only once somebody waits for it.
    reported_late: AtomicBool,
    /// The observer takes one event and is gone.
    takes_one: AtomicBool,
    announced: Mutex<Vec<u32>>,
    mark: Mutex<Option<Mark>>,
    interval_ms: AtomicU64,
    /// `limits.max_catch_up_messages`; off unless a test sets it.
    max_catch_up: Arc<AtomicUsize>,
    /// The login the account's credential signs in with.
    login: Mutex<String>,
}

#[async_trait]
impl EventDispatcher for World {
    fn observed(&self) -> bool {
        self.observed.load(Ordering::SeqCst)
    }
    async fn observers_known(&self) {
        if self.reported_late.load(Ordering::SeqCst) {
            self.observed.store(true, Ordering::SeqCst);
        }
    }
    async fn dispatch(&self, event: Event) -> Delivery {
        if !self.observed() {
            return Delivery::Unobserved;
        }
        self.announced.lock().unwrap().push(event.uid);
        if self.takes_one.load(Ordering::SeqCst) {
            self.observe(false);
        }
        Delivery::Sent
    }
}

#[async_trait]
impl MarkStore for World {
    async fn load(&self, _place: &Place, _uid_validity: u32) -> Stored {
        self.mark
            .lock()
            .unwrap()
            .map_or(Stored::Nothing, Stored::Mark)
    }
    async fn save(&self, _place: &Place, mark: Mark) {
        *self.mark.lock().unwrap() = Some(mark);
    }
}

impl World {
    fn new(observed: bool) -> Arc<Self> {
        Arc::new(Self {
            observed: AtomicBool::new(observed),
            interval_ms: AtomicU64::new(INTERVAL_MS),
            ..Self::default()
        })
    }
    fn observe(&self, observed: bool) {
        self.observed.store(observed, Ordering::SeqCst);
    }
    fn announced(&self) -> Vec<u32> {
        self.announced.lock().unwrap().clone()
    }
}

fn mail(uid: u32) -> Mail {
    Mail::new(uid, "sender@example.com", "Ticket", &[])
}

/// Connects anew whenever the listener's session ends, as its supervisor does.
fn listen(server: &Server, world: &Arc<World>) -> tokio::task::JoinHandle<()> {
    listen_by(SystemTime::now, server, world)
}

/// [`listen`], by this wall clock.
fn listen_by(
    wall_clock: fn() -> SystemTime,
    server: &Server,
    world: &Arc<World>,
) -> tokio::task::JoinHandle<()> {
    let (server, world) = (server.clone(), world.clone());
    tokio::spawn(async move {
        let mut seen = Seen::by(wall_clock);
        let lost_fetches = Arc::new(LostFetches::default());
        loop {
            let (client, stream) = tokio::io::duplex(64 * 1024);
            let serving = server.clone();
            tokio::spawn(async move { serving.serve(stream).await });
            if let Ok(session) = async_imap::Client::new(client).login("user", "pass").await {
                let feed = Feed {
                    dispatcher: world.clone(),
                    marks: world.clone(),
                    place: Place {
                        account: "support".into(),
                        host: "imap.example.com".into(),
                        port: 993,
                        login: world.login.lock().unwrap().clone(),
                        folder: "INBOX".into(),
                    },
                    max_catch_up: world.max_catch_up.clone(),
                    lost_fetches: lost_fetches.clone(),
                };
                let _ = poll::run(session, feed, &world.interval_ms, &mut seen).await;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
}

/// Lets `ms` of the paused clock pass.
async fn pass(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

#[tokio::test(start_paused = true)]
async fn new_mail_is_announced_on_the_interval_while_observed() {
    let (server, world) = (Server::new(false), World::new(true));
    server.deliver(mail(1));
    let listener = listen(&server, &world);
    pass(5_000).await;
    assert!(world.announced().is_empty(), "mail from before is not news");

    server.deliver(mail(2));
    server.deliver(mail(3));
    pass(INTERVAL_MS / 2).await;
    assert!(world.announced().is_empty(), "not before the interval");
    pass(INTERVAL_MS).await;
    assert_eq!(world.announced(), vec![2, 3]);
    pass(3 * INTERVAL_MS).await;
    assert_eq!(world.announced(), vec![2, 3], "once each");
    assert_eq!(server.asked("IDLE"), 0);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn nothing_is_asked_while_nothing_observes_and_that_mail_is_passed_over() {
    let (server, world) = (Server::new(false), World::new(false));
    let listener = listen(&server, &world);
    pass(5_000).await;
    let asked = server.asked("");
    server.deliver(mail(1));
    pass(10 * INTERVAL_MS).await;
    assert_eq!(server.asked(""), asked, "the server is left alone");

    world.observe(true);
    pass(5_000).await;
    assert!(world.announced().is_empty(), "nothing is replayed");
    server.deliver(mail(2));
    pass(INTERVAL_MS + 5_000).await;
    assert_eq!(world.announced(), vec![2]);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_ends_while_nothing_observes_replays_nothing() {
    let (server, world) = (Server::new(false), World::new(false));
    let listener = listen(&server, &world);
    pass(5_000).await;
    server.deliver(mail(1));
    server.folder().down = true;
    world.observe(true);
    pass(5_000).await;
    server.folder().down = false;
    pass(5_000).await;
    assert!(world.announced().is_empty(), "{:?}", world.announced());
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn mail_that_arrives_while_the_server_is_down_is_announced_after() {
    let (server, world) = (Server::new(false), World::new(true));
    let listener = listen(&server, &world);
    pass(5_000).await;
    server.folder().down = true;
    server.deliver(mail(1));
    pass(2 * INTERVAL_MS).await;
    assert!(world.announced().is_empty());
    server.folder().down = false;
    pass(INTERVAL_MS).await;
    assert_eq!(world.announced(), vec![1]);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_ends_at_any_command_replays_and_loses_nothing() {
    for ends_at in 1..=8 {
        let (server, world) = (Server::new(false), World::new(false));
        let listener = listen(&server, &world);
        pass(5_000).await;
        server.deliver(mail(1));
        server.folder().ends_at = Some(ends_at);
        world.observe(true);
        pass(INTERVAL_MS / 2).await;
        server.deliver(mail(2));
        pass(3 * INTERVAL_MS).await;
        assert_eq!(world.announced(), vec![2], "ended at command {ends_at}");
        assert_eq!(server.folder().ends_at, None, "it did end");
        listener.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn a_start_catches_up_before_the_engine_has_reported_the_observers() {
    let (server, world) = (Server::new(false), World::new(false));
    *world.mark.lock().unwrap() = Some(Mark {
        uid_validity: 7,
        uid: 1,
    });
    world.reported_late.store(true, Ordering::SeqCst);
    world.max_catch_up.store(100, Ordering::SeqCst);
    server.deliver(mail(1));
    server.deliver(mail(2));
    let listener = listen(&server, &world);
    pass(5_000).await;
    assert_eq!(world.announced(), vec![2]);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn mail_from_before_the_observer_left_is_announced_when_one_is_back() {
    // `0`: the connection never ends.
    for ends_at in 0..=8 {
        let (server, world) = (Server::new(false), World::new(true));
        let listener = listen(&server, &world);
        pass(5_000).await;
        server.deliver(mail(1));
        pass(10_000).await;
        server.folder().ends_at = (ends_at > 0).then_some(ends_at);
        world.observe(false);
        pass(5_000).await;
        server.deliver(mail(2));
        pass(INTERVAL_MS).await;
        assert!(world.announced().is_empty(), "nobody is there");

        world.observe(true);
        pass(5_000).await;
        assert_eq!(world.announced(), vec![1], "ended at command {ends_at}");
        server.deliver(mail(3));
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(world.announced(), vec![1, 3], "ended at command {ends_at}");
        assert_eq!(server.folder().ends_at, None, "it did end");
        listener.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn an_observer_that_takes_one_mail_of_a_look_gets_the_others_later() {
    let (server, world) = (Server::new(false), World::new(true));
    world.takes_one.store(true, Ordering::SeqCst);
    let listener = listen(&server, &world);
    pass(5_000).await;
    for uid in 1..=3 {
        server.deliver(mail(uid));
    }
    pass(INTERVAL_MS + 5_000).await;
    assert_eq!(world.announced(), vec![1]);
    server.deliver(mail(4));
    pass(INTERVAL_MS).await;

    world.observe(true);
    pass(5_000).await;
    assert_eq!(world.announced(), vec![1, 2]);
    server.deliver(mail(5));
    pass(INTERVAL_MS).await;
    world.observe(true);
    pass(5_000).await;
    assert_eq!(world.announced(), vec![1, 2, 3]);

    // The mail of both times in between is passed over.
    world.takes_one.store(false, Ordering::SeqCst);
    world.observe(true);
    pass(5_000).await;
    assert_eq!(world.announced(), vec![1, 2, 3]);
    server.deliver(mail(6));
    pass(INTERVAL_MS + 5_000).await;
    assert_eq!(world.announced(), vec![1, 2, 3, 6]);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_that_ends_at_select_replays_nothing() {
    let (server, world) = (Server::new(false), World::new(false));
    let listener = listen(&server, &world);
    pass(5_000).await;
    server.deliver(mail(1));
    // The silent connection is gone; the next one ends after its login.
    server.folder().ends_at = Some(1);
    server.folder().then_ends_at = Some(2);
    world.observe(true);
    pass(INTERVAL_MS / 2).await;
    assert_eq!(server.folder().ends_at, None, "both did end");
    assert!(world.announced().is_empty(), "{:?}", world.announced());
    server.deliver(mail(2));
    pass(INTERVAL_MS + 5_000).await;
    assert_eq!(world.announced(), vec![2]);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn a_look_over_a_new_connection_still_finds_live_mail() {
    // A server that ends every silent connection before the next look.
    let (server, world) = (Server::new(false), World::new(true));
    let listener = listen(&server, &world);
    pass(5_000).await;
    for uid in 1..=5 {
        server.deliver(mail(uid));
        server.folder().ends_at = Some(1);
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(server.folder().ends_at, None, "it did end");
        assert_eq!(world.announced(), Vec::from_iter(1..=uid));
    }
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn a_long_outage_is_caught_up_on_as_the_limit_says() {
    for (max_catch_up, expected) in [(0, vec![]), (2, vec![2, 3])] {
        let (server, world) = (Server::new(false), World::new(true));
        world.max_catch_up.store(max_catch_up, Ordering::SeqCst);
        let listener = listen(&server, &world);
        pass(5_000).await;
        server.folder().down = true;
        for uid in 1..=3 {
            server.deliver(mail(uid));
        }
        pass(15 * 60_000).await;
        server.folder().down = false;
        pass(5_000).await;
        assert_eq!(world.announced(), expected, "at most {max_catch_up}");

        server.deliver(mail(4));
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(world.announced(), [expected, vec![4]].concat());
        listener.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn mail_that_waits_for_an_observer_is_no_catch_up_until_a_restart() {
    // What is told of 2, which waits, and 3, which came while nothing observed.
    for (restarts, max_catch_up, expected) in [
        (false, 0, vec![1, 2]),
        (true, 0, vec![1]),
        (true, 100, vec![1, 2, 3]),
    ] {
        let (server, world) = (Server::new(false), World::new(true));
        world.max_catch_up.store(max_catch_up, Ordering::SeqCst);
        world.takes_one.store(true, Ordering::SeqCst);
        let mut listener = listen(&server, &world);
        pass(5_000).await;
        server.deliver(mail(1));
        server.deliver(mail(2));
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(world.announced(), vec![1]);
        server.deliver(mail(3));
        world.takes_one.store(false, Ordering::SeqCst);
        if restarts {
            listener.abort();
            world.observe(true);
            listener = listen(&server, &world);
        } else {
            // Hours later, and the silent connection is gone.
            pass(3 * 60 * 60_000).await;
            server.folder().ends_at = Some(1);
            world.observe(true);
        }
        pass(5_000).await;
        assert_eq!(world.announced(), expected, "restarts: {restarts}");
        server.deliver(mail(4));
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(world.announced(), [expected, vec![4]].concat());
        listener.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_that_ends_every_session_does_not_take_the_next_with_it() {
    let (server, world) = (Server::new(false), World::new(true));
    let listener = listen(&server, &world);
    pass(5_000).await;
    server.folder().close_on_fetch = Some(1);
    server.deliver(mail(1));
    server.deliver(mail(2));
    pass(INTERVAL_MS + 20_000).await;
    assert_eq!(world.announced(), vec![2]);
    assert_eq!(server.asked("UID FETCH 1 "), 3);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn another_mailbox_starts_with_a_catch_up() {
    let (server, world) = (Server::new(false), World::new(true));
    let listener = listen(&server, &world);
    pass(5_000).await;
    *world.login.lock().unwrap() = "sales".into();
    server.deliver(mail(1));
    server.folder().ends_at = Some(1);
    pass(INTERVAL_MS + 5_000).await;
    assert!(world.announced().is_empty(), "{:?}", world.announced());
    server.deliver(mail(2));
    pass(INTERVAL_MS + 5_000).await;
    assert_eq!(world.announced(), vec![2]);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn a_silent_connection_costs_a_returning_observer_only_seconds() {
    // Mail 1 comes before the observer leaves and waits for one, mail 2 while
    // nothing observes, mail 3 some seconds after the return.
    for (max_catch_up, after, expected) in [
        (0, 15_000, vec![1, 3]),
        // Before the server answers: nobody knows which side it is on.
        (0, 5_000, vec![1]),
        (100, 5_000, vec![1, 2, 3]),
    ] {
        let (server, world) = (Server::new(false), World::new(true));
        world.max_catch_up.store(max_catch_up, Ordering::SeqCst);
        let listener = listen(&server, &world);
        pass(5_000).await;
        server.deliver(mail(1));
        world.observe(false);
        pass(5_000).await;
        server.deliver(mail(2));
        pass(3 * 60 * 60_000).await;
        server.folder().goes_silent = true;
        world.observe(true);
        pass(after).await;
        server.deliver(mail(3));
        pass(INTERVAL_MS + 5_000).await;
        assert!(!server.folder().goes_silent, "it did");
        let case = format!("at most {max_catch_up}, after {after} ms");
        assert_eq!(world.announced(), expected, "{case}");

        server.deliver(mail(4));
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(world.announced(), [expected, vec![4]].concat(), "{case}");
        listener.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn an_observer_back_during_an_outage_gets_what_the_limit_says() {
    for (max_catch_up, expected) in [(0, vec![]), (1, vec![2]), (100, vec![1, 2])] {
        let (server, world) = (Server::new(false), World::new(false));
        world.max_catch_up.store(max_catch_up, Ordering::SeqCst);
        let listener = listen(&server, &world);
        pass(5_000).await;
        server.deliver(mail(1));
        server.folder().down = true;
        world.observe(true);
        pass(5_000).await;
        server.deliver(mail(2));
        pass(15 * 60_000).await;
        assert!(world.announced().is_empty(), "the server is away");
        server.folder().down = false;
        pass(5_000).await;
        assert_eq!(world.announced(), expected, "at most {max_catch_up}");

        server.deliver(mail(3));
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(world.announced(), [expected, vec![3]].concat());
        listener.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn mail_from_while_the_machine_slept_is_a_catch_up() {
    static SLEPT_SECS: AtomicU64 = AtomicU64::new(0);
    fn wall_clock() -> SystemTime {
        SystemTime::now() + Duration::from_secs(SLEPT_SECS.load(Ordering::SeqCst))
    }
    for (max_catch_up, expected) in [(0, vec![]), (2, vec![2, 3])] {
        let (server, world) = (Server::new(false), World::new(true));
        world.max_catch_up.store(max_catch_up, Ordering::SeqCst);
        let listener = listen_by(wall_clock, &server, &world);
        pass(5_000).await;
        for uid in 1..=3 {
            server.deliver(mail(uid));
        }
        // Eight hours on the wall, none on the clock the listener waits by.
        SLEPT_SECS.fetch_add(8 * 60 * 60, Ordering::SeqCst);
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(world.announced(), expected, "at most {max_catch_up}");

        server.deliver(mail(4));
        pass(INTERVAL_MS + 5_000).await;
        assert_eq!(world.announced(), [expected, vec![4]].concat());
        listener.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn a_renumbered_folder_forgets_the_times_nothing_observed() {
    let (server, world) = (Server::new(false), World::new(true));
    world.takes_one.store(true, Ordering::SeqCst);
    let listener = listen(&server, &world);
    pass(5_000).await;
    for uid in 101..=103 {
        server.deliver(mail(uid));
    }
    pass(INTERVAL_MS + 5_000).await;
    server.deliver(mail(104));
    server.deliver(mail(105));
    pass(INTERVAL_MS).await;
    // 103 still waits, so the time of 104 and 105 is remembered.
    world.observe(true);
    pass(5_000).await;
    assert_eq!(world.announced(), vec![101, 102]);

    {
        let mut folder = server.folder();
        folder.uid_validity = 8;
        folder.mails = vec![mail(1)];
        folder.uid_next = 104;
        folder.ends_at = Some(1);
    }
    world.takes_one.store(false, Ordering::SeqCst);
    world.observe(true);
    pass(5_000).await;
    assert_eq!(world.announced(), vec![101, 102], "it starts at the newest");
    // Another message than the 104 of before.
    server.deliver(mail(104));
    pass(INTERVAL_MS + 5_000).await;
    assert_eq!(world.announced(), vec![101, 102, 104]);
    listener.abort();
}

#[tokio::test(start_paused = true)]
async fn a_shorter_interval_applies_to_the_wait_that_runs() {
    let (server, world) = (Server::new(false), World::new(true));
    let listener = listen(&server, &world);
    pass(5_000).await;
    server.deliver(mail(1));
    world.interval_ms.store(10_000, Ordering::SeqCst);
    pass(10_000).await;
    assert_eq!(world.announced(), vec![1]);
    listener.abort();
}

#[tokio::test]
async fn a_connection_that_ends_at_capability_is_not_a_server_without_idle() {
    let asked = |server: Server| async move {
        let (client, stream) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move { server.serve(stream).await });
        let client = async_imap::Client::new(client);
        let Ok(mut session) = client.login("user", "pass").await else {
            panic!("no login");
        };
        has_idle(&mut session, Duration::from_secs(5)).await
    };
    assert!(asked(Server::new(true)).await.unwrap());
    assert!(!asked(Server::new(false)).await.unwrap());
    let ending = Server::new(false);
    // The login is the first command.
    ending.folder().ends_at = Some(2);
    let error = asked(ending).await.unwrap_err().to_string();
    assert!(error.contains("E614"), "{error}");
}
