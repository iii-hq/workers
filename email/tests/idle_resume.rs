//! The IDLE listener against a scripted IMAP server over an in-memory stream:
//! on start it announces what arrived above the stored mark (oldest first,
//! capped), saves the mark after each event's call, retries a store that
//! does not answer, starts from `UIDNEXT - 1` when the mark is missing,
//! unreadable or its `UIDVALIDITY` is stale, picks up
//! mail that lands while it is busy before it idles, and keeps announcing
//! live `EXISTS` pushes afterwards. On the `state` store, a login that
//! changes between passes has marks of its own, and a `state` with no private
//! namespace, or one that refuses the claim, leaves the marks in memory while
//! mail is still announced. A header fetch keeps only the FETCH response of
//! the UID it asked for.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use email::events::Event;
use email::events::dispatcher::{Delivery, EventDispatcher};
use email::provider::imap::fetch;
use email::provider::imap::idle::{self, Feed};
use email::provider::imap::lost_fetches::{LostFetches, MAX_LOST_FETCHES};
use email::provider::imap::resume::{Mark, MarkStore, Place, Stored};
use email::provider::imap::state_marks::{STATE_SCOPE, StateBus, StateMarks};
use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::sync::{mpsc, watch};

const VALIDITY: u32 = 7;

fn inbox() -> Place {
    Place {
        account: "support".into(),
        host: "imap.example.com".into(),
        port: 993,
        login: "help".into(),
        folder: "INBOX".into(),
    }
}

/// What the listener did, in order: each `email::on-new-mail` call and each
/// mark it saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Call(u32),
    Save(u32),
}

type Journal = Arc<Mutex<Vec<Step>>>;

/// The engine as the listener sees it: a call goes out while something
/// observes `email::on-new-mail`, and nothing happens while nothing does.
struct Announced {
    journal: Journal,
    observed: Arc<AtomicBool>,
    /// A UID whose call fails.
    fails: Option<u32>,
    /// Each wait for the observers, by how many calls had been made then.
    waited: Arc<Mutex<Vec<usize>>>,
}

#[async_trait]
impl EventDispatcher for Announced {
    async fn observers_known(&self) {
        let calls = self
            .journal
            .lock()
            .unwrap()
            .iter()
            .filter(|step| matches!(step, Step::Call(_)))
            .count();
        self.waited.lock().unwrap().push(calls);
    }

    async fn dispatch(&self, event: Event) -> Delivery {
        // Observers dedupe on it together with the UID.
        assert_eq!(event.uid_validity, Some(VALIDITY), "uid {}", event.uid);
        if !self.observed.load(Ordering::SeqCst) {
            return Delivery::Unobserved;
        }
        if self.fails == Some(event.uid) {
            return Delivery::Failed;
        }
        self.journal.lock().unwrap().push(Step::Call(event.uid));
        Delivery::Sent
    }
}

/// An in-memory store: answers `stored` until the first save, then the last
/// mark saved.
struct Marks {
    stored: Mutex<Stored>,
    /// How many loads answer `Unreadable` before the store answers.
    unreadable_first: usize,
    /// What `remember` kept: answered instead of `Unreadable`.
    remembered: Mutex<Option<Mark>>,
    loads: AtomicUsize,
    journal: Journal,
}

impl Marks {
    fn new(stored: Stored) -> Self {
        Self {
            stored: Mutex::new(stored),
            unreadable_first: 0,
            remembered: Mutex::new(None),
            loads: AtomicUsize::new(0),
            journal: Journal::default(),
        }
    }
}

#[async_trait]
impl MarkStore for Marks {
    async fn load(&self, place: &Place, uid_validity: u32) -> Stored {
        assert_eq!(*place, inbox());
        assert_eq!(uid_validity, VALIDITY);
        if self.loads.fetch_add(1, Ordering::SeqCst) < self.unreadable_first {
            return match *self.remembered.lock().unwrap() {
                Some(mark) => Stored::Mark(mark),
                None => Stored::Unreadable,
            };
        }
        *self.stored.lock().unwrap()
    }
    async fn save(&self, place: &Place, mark: Mark) {
        assert_eq!(*place, inbox());
        assert_eq!(mark.uid_validity, VALIDITY, "{mark:?}");
        *self.stored.lock().unwrap() = Stored::Mark(mark);
        self.journal.lock().unwrap().push(Step::Save(mark.uid));
    }
    // As the state store does: answered by later loads while the store
    // cannot be read.
    async fn remember(&self, place: &Place, mark: Mark) {
        assert_eq!(*place, inbox());
        *self.remembered.lock().unwrap() = Some(mark);
    }
}

/// The folder a scripted server holds.
struct Folder {
    uids: Vec<u32>,
    /// Whether `SELECT` reports `UIDNEXT` (RFC 3501 says it must).
    uid_next: bool,
    /// While fetching the first UID, a message with the second lands and the
    /// server reports it as an untagged `EXISTS`, outside IDLE.
    lands_during_fetch: Option<(u32, u32)>,
    /// A UID whose fetch the server answers by closing the connection.
    close_on_fetch: Option<u32>,
    /// A UID whose fetch the server answers by ending its side cleanly, as a
    /// TLS `close_notify` does: what the client still writes is accepted.
    hang_up_on_fetch: Option<u32>,
    /// A UID about which the server sends only flags when it is fetched, and
    /// then ends its side cleanly.
    flags_then_hang_up: Option<u32>,
    /// A UID whose fetch the server never answers, keeping the connection.
    ignore_fetch: Option<u32>,
    /// A UID whose fetch the server answers with a line no client can parse.
    garble_fetch: Option<u32>,
    /// A UID whose first fetch the server refuses with `NO`, keeping the
    /// connection.
    refuse_fetch_once: Option<u32>,
    /// How many searches the server refuses with `NO` before it answers one.
    refuse_searches: usize,
    /// Whether the server answers a search by ending its side cleanly.
    hang_up_on_search: bool,
    /// Whether the server never answers a search.
    ignore_searches: bool,
    /// Around each FETCH it answers, the server also sends unsolicited FETCH
    /// responses about another message (RFC 3501 §7.4.2): a flags update
    /// without a UID, and that message's UID, flags and headers.
    unsolicited_fetches: bool,
    /// What the listener's earlier sessions lost: its supervisor's, not the
    /// server's.
    lost_fetches: Arc<LostFetches>,
}

impl Folder {
    fn new(uids: Vec<u32>) -> Self {
        Self {
            uids,
            uid_next: true,
            lands_during_fetch: None,
            close_on_fetch: None,
            hang_up_on_fetch: None,
            flags_then_hang_up: None,
            ignore_fetch: None,
            garble_fetch: None,
            refuse_fetch_once: None,
            refuse_searches: 0,
            hang_up_on_search: false,
            ignore_searches: false,
            unsolicited_fetches: false,
            lost_fetches: Arc::default(),
        }
    }
}

/// A one-folder IMAP server: answers LOGIN, SELECT, UID SEARCH, UID FETCH and
/// IDLE, reports each IDLE it enters on `idling`, and appends a message and
/// pushes `EXISTS` for every UID sent on `arrive`.
async fn serve(
    stream: DuplexStream,
    folder: Folder,
    idling: mpsc::UnboundedSender<()>,
    mut arrive: watch::Receiver<Option<u32>>,
) {
    let Folder {
        mut uids,
        uid_next,
        mut lands_during_fetch,
        close_on_fetch,
        hang_up_on_fetch,
        flags_then_hang_up,
        ignore_fetch,
        garble_fetch,
        mut refuse_fetch_once,
        mut refuse_searches,
        hang_up_on_search,
        ignore_searches,
        unsolicited_fetches,
        lost_fetches: _,
    } = folder;
    let (read, mut write) = tokio::io::split(stream);
    let mut lines = BufReader::new(read).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let (tag, command) = line.split_once(' ').unwrap();
        let mut out = String::new();
        if command.starts_with("LOGIN") {
            out += &format!("{tag} OK LOGIN completed\r\n");
        } else if command == "NOOP" {
            out += &format!("{tag} OK NOOP completed\r\n");
        } else if command.starts_with("SELECT") {
            out += &format!(
                "* {} EXISTS\r\n* OK [UIDVALIDITY {VALIDITY}] ok\r\n",
                uids.len()
            );
            if uid_next {
                let next = uids.last().copied().unwrap_or(0) + 1;
                out += &format!("* OK [UIDNEXT {next}] ok\r\n");
            }
            out += &format!("{tag} OK [READ-WRITE] SELECT completed\r\n");
        } else if let Some(range) = command.strip_prefix("UID SEARCH UID ") {
            if hang_up_on_search {
                write.write_all(b"* BYE\r\n").await.unwrap();
                write.shutdown().await.unwrap();
                while let Ok(Some(_)) = lines.next_line().await {}
                return;
            }
            if ignore_searches {
                continue;
            }
            if refuse_searches > 0 {
                refuse_searches -= 1;
                write
                    .write_all(format!("{tag} NO try later\r\n").as_bytes())
                    .await
                    .unwrap();
                continue;
            }
            let from: u32 = range.trim_end_matches(":*").parse().unwrap();
            // RFC 3501: `n:*` always matches the highest UID.
            let mut hits: Vec<u32> = uids.iter().copied().filter(|u| *u >= from).collect();
            if hits.is_empty()
                && let Some(last) = uids.last()
            {
                hits.push(*last);
            }
            let hits: Vec<String> = hits.iter().map(u32::to_string).collect();
            out += &format!(
                "* SEARCH {}\r\n{tag} OK SEARCH completed\r\n",
                hits.join(" ")
            );
        } else if let Some(rest) = command.strip_prefix("UID FETCH ") {
            let uid: u32 = rest.split(' ').next().unwrap().parse().unwrap();
            if close_on_fetch == Some(uid) {
                return;
            }
            if hang_up_on_fetch == Some(uid) || flags_then_hang_up == Some(uid) {
                if flags_then_hang_up == Some(uid) {
                    let flags = format!("* 1 FETCH (UID {uid} FLAGS (\\Seen))\r\n");
                    write.write_all(flags.as_bytes()).await.unwrap();
                }
                write.write_all(b"* BYE\r\n").await.unwrap();
                write.shutdown().await.unwrap();
                while let Ok(Some(_)) = lines.next_line().await {}
                return;
            }
            if ignore_fetch == Some(uid) {
                continue;
            }
            if garble_fetch == Some(uid) {
                write
                    .write_all(
                        format!("* 1 FETCH (UID {uid} FLAGS broken)\r\n{tag} OK done\r\n")
                            .as_bytes(),
                    )
                    .await
                    .unwrap();
                continue;
            }
            if refuse_fetch_once == Some(uid) {
                refuse_fetch_once = None;
                write
                    .write_all(format!("{tag} NO fetch failed\r\n").as_bytes())
                    .await
                    .unwrap();
                continue;
            }
            let seq = uids.iter().position(|u| *u == uid).unwrap() + 1;
            if let Some((during, landed)) = lands_during_fetch
                && during == uid
            {
                lands_during_fetch = None;
                uids.push(landed);
                out += &format!("* {} EXISTS\r\n", uids.len());
            }
            let header = format!(
                "Message-ID: <{uid}@mx.example.com>\r\nFrom: sender@example.com\r\nSubject: Ticket #{uid}\r\n\r\n"
            );
            let asked = format!(
                "* {seq} FETCH (UID {uid} FLAGS () RFC822.HEADER {{{}}}\r\n{header})\r\n",
                header.len()
            );
            match uids.iter().position(|u| *u != uid) {
                Some(other_at) if unsolicited_fetches => {
                    let (other, other_seq) = (uids[other_at], other_at + 1);
                    let other_header = format!(
                        "Message-ID: <{other}@mx.example.com>\r\nFrom: other@example.com\r\nSubject: Ticket #{other}\r\n\r\n"
                    );
                    let other_fetch = format!(
                        "* {other_seq} FETCH (UID {other} FLAGS (\\Seen \\Flagged) RFC822.HEADER {{{}}}\r\n{other_header})\r\n",
                        other_header.len()
                    );
                    out += &format!("* {other_seq} FETCH (FLAGS (\\Seen \\Flagged))\r\n");
                    out += &other_fetch;
                    out += &asked;
                    out += &other_fetch;
                }
                _ => out += &asked,
            }
            out += &format!("{tag} OK FETCH completed\r\n");
        } else if command == "IDLE" {
            write.write_all(b"+ idling\r\n").await.unwrap();
            let _ = idling.send(());
            // Wait for a new message to push, or for DONE.
            tokio::select! {
                changed = arrive.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let uid = arrive.borrow_and_update().unwrap();
                    uids.push(uid);
                    write
                        .write_all(format!("* {} EXISTS\r\n", uids.len()).as_bytes())
                        .await
                        .unwrap();
                    let done = lines.next_line().await.unwrap().unwrap();
                    assert_eq!(done, "DONE");
                }
                done = lines.next_line() => {
                    if !matches!(done, Ok(Some(ref d)) if d == "DONE") {
                        return;
                    }
                }
            }
            out += &format!("{tag} OK IDLE terminated\r\n");
        } else {
            out += &format!("{tag} BAD unexpected command\r\n");
        }
        write.write_all(out.as_bytes()).await.unwrap();
    }
}

struct Run {
    journal: Journal,
    observed: Arc<AtomicBool>,
    waited: Arc<Mutex<Vec<usize>>>,
    /// The in-memory store, when the run uses one.
    marks: Option<Arc<Marks>>,
    idling: mpsc::UnboundedReceiver<()>,
    arrive: watch::Sender<Option<u32>>,
    listener: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Run {
    /// Starts a listener on a folder holding `uids`, with `stored` in its mark
    /// store, and waits until it idles.
    async fn start(folder: Folder, stored: Stored, max_catch_up: usize) -> Self {
        Self::start_with(folder, Arc::new(Marks::new(stored)), max_catch_up).await
    }

    async fn start_with(folder: Folder, marks: Arc<Marks>, max_catch_up: usize) -> Self {
        Self::start_observed(folder, marks, max_catch_up, true).await
    }

    async fn start_observed(
        folder: Folder,
        marks: Arc<Marks>,
        max_catch_up: usize,
        observed: bool,
    ) -> Self {
        let mut run = Self::launch(folder, marks, max_catch_up, observed, None).await;
        run.idles(Duration::from_secs(60), "the listener idles")
            .await;
        run
    }

    /// Starts a listener without waiting for it to idle; the call of `fails`
    /// fails.
    async fn launch(
        folder: Folder,
        marks: Arc<Marks>,
        max_catch_up: usize,
        observed: bool,
        fails: Option<u32>,
    ) -> Self {
        let journal = marks.journal.clone();
        let mut run = Self::launch_on(
            folder,
            marks.clone(),
            inbox(),
            journal,
            max_catch_up,
            observed,
            fails,
        )
        .await;
        run.marks = Some(marks);
        run
    }

    /// Starts a listener on `place` with the `state` store and waits until it
    /// idles; the journal holds only its calls.
    async fn on_state(folder: Folder, marks: Arc<StateMarks>, place: Place) -> Self {
        let mut run =
            Self::launch_on(folder, marks, place, Journal::default(), 500, true, None).await;
        run.idles(Duration::from_secs(60), "the listener idles")
            .await;
        run
    }

    async fn launch_on(
        folder: Folder,
        marks: Arc<dyn MarkStore>,
        place: Place,
        journal: Journal,
        max_catch_up: usize,
        observed: bool,
        fails: Option<u32>,
    ) -> Self {
        let observed = Arc::new(AtomicBool::new(observed));
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (idling_tx, idling) = mpsc::unbounded_channel();
        let (arrive, arrive_rx) = watch::channel(None);
        let lost_fetches = folder.lost_fetches.clone();
        tokio::spawn(serve(server, folder, idling_tx, arrive_rx));

        let session = async_imap::Client::new(client)
            .login("user", "password")
            .await
            .map_err(|(e, _)| e)
            .unwrap();
        let waited = Arc::new(Mutex::new(Vec::new()));
        let feed = Feed {
            dispatcher: Arc::new(Announced {
                journal: journal.clone(),
                observed: observed.clone(),
                fails,
                waited: waited.clone(),
            }),
            marks,
            place,
            max_catch_up: Arc::new(AtomicUsize::new(max_catch_up)),
            lost_fetches,
        };
        let listener = tokio::spawn(idle::run(session, feed));
        Self {
            journal,
            observed,
            waited,
            marks: None,
            idling,
            arrive,
            listener,
        }
    }

    /// Each wait for the observers, by how many calls had been made then.
    fn waited(&self) -> Vec<usize> {
        self.waited.lock().unwrap().clone()
    }

    fn steps(&self) -> Vec<Step> {
        self.journal.lock().unwrap().clone()
    }

    fn announced(&self) -> Vec<u32> {
        let steps = self.steps();
        steps
            .iter()
            .filter_map(|s| match s {
                Step::Call(uid) => Some(*uid),
                Step::Save(_) => None,
            })
            .collect()
    }

    fn saved(&self) -> Vec<u32> {
        let steps = self.steps();
        steps
            .iter()
            .filter_map(|s| match s {
                Step::Save(uid) => Some(*uid),
                Step::Call(_) => None,
            })
            .collect()
    }

    fn loads(&self) -> usize {
        let marks = self.marks.as_ref().expect("an in-memory store");
        marks.loads.load(Ordering::SeqCst)
    }

    /// Waits until the server enters IDLE. A listener that ended instead
    /// closes the channel, which is not an answer.
    async fn idles(&mut self, within: Duration, what: &str) {
        let entered = tokio::time::timeout(within, self.idling.recv()).await;
        assert_eq!(entered.expect(what), Some(()), "the listener ended: {what}");
    }

    /// Delivers `uid` while the listener idles and waits until it idles again.
    async fn arrive(&mut self, uid: u32) {
        self.arrive.send(Some(uid)).unwrap();
        self.idles(Duration::from_secs(60), "the listener idles again")
            .await;
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

fn mark(uid_validity: u32, uid: u32) -> Stored {
    Stored::Mark(Mark { uid_validity, uid })
}

#[tokio::test]
async fn resumes_from_the_stored_mark_then_keeps_announcing_live_mail() {
    let mut run = Run::start(
        Folder::new(vec![40, 41, 42, 43, 44, 45]),
        mark(VALIDITY, 41),
        500,
    )
    .await;
    use Step::{Call, Save};
    assert_eq!(
        run.steps(),
        vec![
            Call(42),
            Save(42),
            Call(43),
            Save(43),
            Call(44),
            Save(44),
            Call(45),
            Save(45)
        ],
        "oldest first, each mark saved after its call"
    );

    run.arrive(46).await;
    assert_eq!(run.announced(), vec![42, 43, 44, 45, 46]);
    assert_eq!(run.saved(), vec![42, 43, 44, 45, 46]);
}

#[tokio::test]
async fn a_long_outage_announces_only_the_newest_messages() {
    let run = Run::start(
        Folder::new(vec![40, 41, 42, 43, 44, 45]),
        mark(VALIDITY, 40),
        2,
    )
    .await;
    assert_eq!(run.announced(), vec![44, 45]);
    assert_eq!(
        run.saved(),
        vec![43, 44, 45],
        "skipped ones are passed over first"
    );
}

#[tokio::test]
async fn nothing_to_catch_up_announces_nothing() {
    let run = Run::start(Folder::new(vec![40, 41]), mark(VALIDITY, 41), 500).await;
    assert_eq!(run.announced(), Vec::<u32>::new());
    assert_eq!(run.saved(), Vec::<u32>::new());
}

#[tokio::test]
async fn a_catch_up_waits_for_the_observers_before_its_first_call() {
    let run = Run::start(Folder::new(vec![40, 41, 42]), mark(VALIDITY, 40), 500).await;
    assert_eq!(run.waited(), vec![0], "one wait, before any call");
    assert_eq!(run.announced(), vec![41, 42]);
}

#[tokio::test]
async fn a_start_with_nothing_to_announce_does_not_wait_for_observers() {
    let caught_up = Run::start(Folder::new(vec![40, 41]), mark(VALIDITY, 41), 500).await;
    assert_eq!(
        caught_up.waited(),
        Vec::<usize>::new(),
        "nothing above the mark"
    );
    let primed = Run::start(Folder::new(vec![40, 41]), Stored::Nothing, 500).await;
    assert_eq!(
        primed.waited(),
        Vec::<usize>::new(),
        "no mark: nothing to catch up"
    );
}

#[tokio::test]
async fn a_changed_uidvalidity_starts_from_uidnext() {
    let mut run = Run::start(Folder::new(vec![40, 41, 42]), mark(VALIDITY + 1, 10), 500).await;
    assert_eq!(run.announced(), Vec::<u32>::new());
    assert_eq!(run.saved(), vec![42], "the new UIDVALIDITY is stored");

    run.arrive(43).await;
    assert_eq!(run.announced(), vec![43]);
}

#[tokio::test]
async fn without_a_stored_mark_it_starts_from_uidnext_and_stores_it() {
    let run = Run::start(Folder::new(vec![40, 41, 42]), Stored::Nothing, 500).await;
    assert_eq!(run.announced(), Vec::<u32>::new());
    assert_eq!(run.saved(), vec![42]);
}

#[tokio::test]
async fn mail_landing_during_catch_up_is_announced_before_idling() {
    let mut folder = Folder::new(vec![40, 41, 42, 43]);
    folder.lands_during_fetch = Some((42, 44));
    let run = Run::start(folder, mark(VALIDITY, 41), 500).await;
    assert_eq!(run.announced(), vec![42, 43, 44]);
    assert_eq!(run.saved(), vec![42, 43, 44]);
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_store_starts_from_uidnext() {
    let mut run = Run::start(Folder::new(vec![40, 41, 42]), Stored::Unreadable, 500).await;
    assert_eq!(run.loads(), 8, "read again before giving up");
    assert_eq!(run.announced(), Vec::<u32>::new());
    run.arrive(43).await;
    assert_eq!(run.announced(), vec![43]);
    assert_eq!(
        run.saved(),
        vec![43],
        "the primed mark is not written over one state could not return"
    );
}

#[tokio::test]
async fn without_uidnext_it_starts_from_the_highest_uid() {
    let mut folder = Folder::new(vec![40, 41, 42]);
    folder.uid_next = false;
    let mut run = Run::start(folder, Stored::Nothing, 500).await;
    assert_eq!(run.announced(), Vec::<u32>::new());
    assert_eq!(run.saved(), vec![42]);
    run.arrive(43).await;
    assert_eq!(run.announced(), vec![43]);
}

#[tokio::test(start_paused = true)]
async fn a_store_that_answers_on_a_retry_is_resumed_from() {
    let mut marks = Marks::new(mark(VALIDITY, 41));
    marks.unreadable_first = 2;
    let run = Run::start_with(Folder::new(vec![40, 41, 42, 43]), Arc::new(marks), 500).await;
    assert_eq!(run.loads(), 3);
    assert_eq!(run.announced(), vec![42, 43]);
    assert_eq!(run.saved(), vec![42, 43]);
}

#[tokio::test]
async fn a_reconnect_resumes_from_what_the_last_session_saved() {
    let marks = Arc::new(Marks::new(mark(VALIDITY, 41)));
    let mut first = Run::start_with(Folder::new(vec![40, 41, 42]), marks.clone(), 500).await;
    first.arrive(43).await;
    drop(first);

    // The folder gained 44 and 45 while the listener was away.
    let second = Run::start_with(Folder::new(vec![40, 41, 42, 43, 44, 45]), marks, 500).await;
    assert_eq!(
        second.announced(),
        vec![42, 43, 44, 45],
        "nothing announced twice"
    );
    assert_eq!(second.saved(), vec![42, 43, 44, 45]);
}

#[tokio::test]
async fn without_uidnext_an_empty_folder_starts_from_zero() {
    let mut folder = Folder::new(vec![]);
    folder.uid_next = false;
    let mut run = Run::start(folder, Stored::Nothing, 500).await;
    assert_eq!(run.saved(), vec![0]);
    run.arrive(1).await;
    assert_eq!(run.announced(), vec![1]);
}

#[tokio::test]
async fn live_mail_is_never_capped() {
    // `0` turns catch-up off, not the event.
    let mut run = Run::start(Folder::new(vec![40, 41]), mark(VALIDITY, 41), 0).await;
    run.arrive(42).await;
    run.arrive(43).await;
    assert_eq!(run.announced(), vec![42, 43]);
}

#[tokio::test]
async fn with_catch_up_off_a_restart_announces_nothing_again() {
    // 42 was announced, but the worker stopped before its mark was saved; 43
    // came while it was away.
    let folder = Folder::new(vec![40, 41, 42, 43]);
    let mut run = Run::start(folder, mark(VALIDITY, 41), 0).await;
    assert_eq!(run.announced(), Vec::<u32>::new());
    assert_eq!(run.saved(), vec![43], "passed over");

    run.arrive(44).await;
    assert_eq!(run.announced(), vec![44], "live mail still is");
}

#[tokio::test]
async fn with_catch_up_off_a_live_message_lost_with_the_connection_is_passed_over() {
    let marks = Arc::new(Marks::new(mark(VALIDITY, 41)));
    let folder = Folder {
        close_on_fetch: Some(42),
        ..Folder::new(vec![40, 41])
    };
    let mut lost = Run::start_with(folder, marks.clone(), 0).await;
    lost.arrive.send(Some(42)).unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(60), &mut lost.listener)
        .await
        .expect("the listener ends")
        .unwrap();
    assert!(ended.is_err(), "the fetch ends the session");

    let mut next = Run::start_with(Folder::new(vec![40, 41, 42]), marks, 0).await;
    assert_eq!(next.announced(), Vec::<u32>::new());
    assert_eq!(next.saved(), vec![42], "passed over");
    next.arrive(43).await;
    assert_eq!(next.announced(), vec![43]);
}

#[tokio::test]
async fn a_connection_gone_mid_catch_up_ends_the_listener_to_reconnect() {
    let folder = Folder {
        close_on_fetch: Some(42),
        ..Folder::new(vec![40, 41, 42, 43])
    };
    let run = Run::launch(
        folder,
        Arc::new(Marks::new(mark(VALIDITY, 41))),
        500,
        true,
        None,
    )
    .await;
    let listener = tokio::time::timeout(Duration::from_secs(60), async move {
        let mut run = run;
        (&mut run.listener).await.unwrap()
    })
    .await
    .expect("the listener ends");
    assert!(listener.is_err(), "the supervisor reconnects on an error");
}

/// Runs one session until it ends, which must be with an error: the
/// supervisor reconnects.
async fn ends(folder: Folder, marks: Arc<Marks>) {
    let mut run = Run::launch(folder, marks, 500, true, None).await;
    let ended = tokio::time::timeout(Duration::from_secs(10 * 60), &mut run.listener)
        .await
        .expect("the listener ends")
        .unwrap();
    assert!(ended.is_err(), "the fetch ends the session");
}

#[tokio::test(start_paused = true)]
async fn a_message_that_ends_every_session_is_passed_over_and_later_mail_is_announced() {
    let closes = || Folder {
        close_on_fetch: Some(42),
        ..Folder::new(vec![40, 41, 42, 43])
    };
    let hangs_up = || Folder {
        hang_up_on_fetch: Some(42),
        ..Folder::new(vec![40, 41, 42, 43])
    };
    let ignores = || Folder {
        ignore_fetch: Some(42),
        ..Folder::new(vec![40, 41, 42, 43])
    };
    let garbles = || Folder {
        garble_fetch: Some(42),
        ..Folder::new(vec![40, 41, 42, 43])
    };
    let sends_flags = || Folder {
        flags_then_hang_up: Some(42),
        ..Folder::new(vec![40, 41, 42, 43])
    };
    let servers: [&dyn Fn() -> Folder; 5] = [&closes, &hangs_up, &ignores, &garbles, &sends_flags];
    for server in servers {
        let marks = Arc::new(Marks::new(mark(VALIDITY, 41)));
        let lost_fetches = Arc::new(LostFetches::default());
        let folder = || Folder {
            lost_fetches: lost_fetches.clone(),
            ..server()
        };
        for sessions in 1..=MAX_LOST_FETCHES {
            ends(folder(), marks.clone()).await;
            assert_eq!(lost_fetches.sessions(), sessions);
            assert_eq!(*marks.journal.lock().unwrap(), vec![], "42 is still due");
        }

        let mut run = Run::start_with(folder(), marks, 500).await;
        assert_eq!(run.announced(), vec![43], "the mail after it is announced");
        assert_eq!(run.saved(), vec![42, 43], "the mark moves past it");
        assert_eq!(lost_fetches.sessions(), 0, "a fetch that works clears it");
        run.arrive(44).await;
        assert_eq!(run.announced(), vec![43, 44]);
    }
}

#[tokio::test]
async fn a_refused_catch_up_search_is_tried_again_and_still_capped() {
    let folder = Folder {
        refuse_searches: 1,
        ..Folder::new(vec![40, 41, 42, 43, 44, 45])
    };
    let mut run = Run::start(folder, mark(VALIDITY, 40), 2).await;
    assert_eq!(run.steps(), vec![], "nothing announced or passed over yet");

    run.arrive(46).await;
    assert_eq!(run.announced(), vec![44, 45, 46], "the newest 2, then live");
    assert_eq!(run.saved(), vec![43, 44, 45, 46]);
    assert_eq!(run.waited(), vec![0], "the observers are known first");
}

#[tokio::test(start_paused = true)]
async fn a_refused_search_is_tried_again_after_29_silent_minutes() {
    let folder = Folder {
        refuse_searches: 1,
        ..Folder::new(vec![40, 41, 42])
    };
    let mut run = Run::start(folder, mark(VALIDITY, 40), 500).await;
    assert_eq!(run.steps(), vec![], "nothing announced or passed over yet");

    // Nothing arrives: the clock runs on until the listener idles again.
    let silent = tokio::time::Instant::now();
    run.idles(Duration::from_secs(60 * 60), "the listener idles again")
        .await;
    assert_eq!(silent.elapsed().as_secs() / 60, 29);
    assert_eq!(run.announced(), vec![41, 42]);
}

#[tokio::test]
async fn without_uidnext_a_refused_search_announces_no_old_mail() {
    let folder = Folder {
        uid_next: false,
        refuse_searches: 1,
        ..Folder::new(vec![40, 41, 42])
    };
    let mut run = Run::start(folder, Stored::Nothing, 500).await;
    assert_eq!(run.steps(), vec![], "no mark at 0");

    // The next search says where the folder ends.
    run.arrive(43).await;
    assert_eq!(run.announced(), Vec::<u32>::new());
    assert_eq!(run.saved(), vec![43]);
    run.arrive(44).await;
    assert_eq!(run.announced(), vec![44]);
}

#[tokio::test]
async fn a_connection_that_ends_during_a_search_ends_the_listener_and_stores_nothing() {
    // Resuming, and starting where the search says the folder ends.
    for (uid_next, stored) in [(true, mark(VALIDITY, 41)), (false, Stored::Nothing)] {
        let folder = Folder {
            uid_next,
            hang_up_on_search: true,
            ..Folder::new(vec![40, 41, 42])
        };
        let marks = Arc::new(Marks::new(stored));
        ends(folder, marks.clone()).await;
        assert_eq!(*marks.journal.lock().unwrap(), vec![], "{stored:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_search_the_server_never_answers_ends_the_listener() {
    let folder = Folder {
        ignore_searches: true,
        ..Folder::new(vec![40, 41, 42])
    };
    let marks = Arc::new(Marks::new(mark(VALIDITY, 41)));
    ends(folder, marks.clone()).await;
    assert_eq!(*marks.journal.lock().unwrap(), vec![]);
}

#[tokio::test]
async fn without_uidnext_a_stored_mark_is_still_resumed_from() {
    let folder = Folder {
        uid_next: false,
        ..Folder::new(vec![40, 41, 42, 43, 44])
    };
    let run = Run::start(folder, mark(VALIDITY, 41), 2).await;
    assert_eq!(run.announced(), vec![43, 44], "the newest 2 above the mark");
    assert_eq!(run.saved(), vec![42, 43, 44]);
}

#[tokio::test]
async fn a_message_lost_with_the_connection_is_announced_by_the_next_session() {
    let marks = Arc::new(Marks::new(mark(VALIDITY, 41)));
    let lost_fetches = Arc::new(LostFetches::default());
    let folder = || Folder {
        lost_fetches: lost_fetches.clone(),
        ..Folder::new(vec![40, 41, 42, 43])
    };
    let closes = Folder {
        close_on_fetch: Some(42),
        ..folder()
    };
    ends(closes, marks.clone()).await;
    let run = Run::start_with(folder(), marks, 500).await;
    assert_eq!(run.announced(), vec![42, 43], "nothing passed over");
}

#[tokio::test]
async fn a_refused_fetch_is_retried_on_the_next_pass() {
    // The connection is still there (NOOP answers) and nothing after 42 was
    // announced, so the mark stays at 41 and the search before idling finds
    // 42 again.
    let folder = Folder {
        refuse_fetch_once: Some(42),
        ..Folder::new(vec![40, 41, 42])
    };
    let run = Run::start(folder, mark(VALIDITY, 41), 500).await;
    assert_eq!(run.announced(), vec![42]);
    assert_eq!(run.saved(), vec![42]);
}

#[tokio::test]
async fn a_refused_fetch_is_passed_over_once_a_later_message_is_announced() {
    let folder = Folder {
        refuse_fetch_once: Some(42),
        ..Folder::new(vec![40, 41, 42, 43])
    };
    let mut run = Run::start(folder, mark(VALIDITY, 41), 500).await;
    assert_eq!(run.announced(), vec![43]);
    run.arrive(44).await;
    assert_eq!(run.announced(), vec![43, 44], "42 is passed over");
}

#[tokio::test]
async fn a_call_that_fails_is_passed_over() {
    let mut run = Run::launch(
        Folder::new(vec![40, 41, 42, 43]),
        Arc::new(Marks::new(mark(VALIDITY, 41))),
        500,
        true,
        Some(42),
    )
    .await;
    run.idles(Duration::from_secs(60), "the listener idles")
        .await;
    assert_eq!(run.announced(), vec![43]);
    assert_eq!(run.saved(), vec![42, 43], "the mark moves past it");
}

#[tokio::test(start_paused = true)]
async fn a_start_kept_in_memory_while_state_is_down_is_resumed_from() {
    let marks = Arc::new(Marks {
        unreadable_first: usize::MAX,
        ..Marks::new(Stored::Unreadable)
    });
    let first = Run::start_with(Folder::new(vec![40, 41, 42]), marks.clone(), 500).await;
    assert_eq!(
        first.saved(),
        Vec::<u32>::new(),
        "nothing written to the store"
    );
    drop(first);

    // A reconnect while the store is still down: 43 and 44 arrived meanwhile.
    let second = Run::start_with(Folder::new(vec![40, 41, 42, 43, 44]), marks, 500).await;
    assert_eq!(second.announced(), vec![43, 44]);
}

#[tokio::test]
async fn an_idle_the_server_ends_ends_the_listener_to_reconnect() {
    let mut run = Run::start(Folder::new(vec![40, 41]), mark(VALIDITY, 41), 500).await;
    // The server goes away while the listener idles.
    let (gone, _) = watch::channel(None);
    drop(std::mem::replace(&mut run.arrive, gone));
    let ended = tokio::time::timeout(Duration::from_secs(60), &mut run.listener)
        .await
        .expect("the listener ends")
        .unwrap();
    assert!(ended.is_err(), "the supervisor reconnects on an error");
}

#[tokio::test]
async fn mail_nothing_observes_is_passed_over() {
    let mut run = Run::start_observed(
        Folder::new(vec![40, 41, 42]),
        Arc::new(Marks::new(mark(VALIDITY, 40))),
        500,
        false,
    )
    .await;
    assert_eq!(run.announced(), Vec::<u32>::new());
    assert_eq!(run.saved(), vec![41, 42], "as live mail always was");
    run.observed.store(true, Ordering::SeqCst);
    run.arrive(43).await;
    assert_eq!(run.announced(), vec![43]);
}

fn not_found() -> Error {
    Error::Remote {
        code: "function_not_found".into(),
        message: "function not found".into(),
        stacktrace: None,
    }
}

/// `state` as `StateMarks` reaches it. With `claims`, the stock worker's
/// private namespace (`state/src/functions.rs`): `state::claim-namespace`,
/// then `email::state::get` and `email::state::compare-and-set` on the
/// claimed scope, which the public functions refuse. Without, an older
/// `state` that has only the public functions. With `refuses`, the claim
/// fails with that code, as `state`'s handler fails it (`Error::Handler`,
/// which reaches the caller as `invocation_failed`).
#[derive(Default)]
struct State {
    claims: bool,
    refuses: Option<&'static str>,
    claimed: AtomicBool,
    private: Mutex<HashMap<String, Value>>,
    public_writes: AtomicUsize,
}

impl State {
    fn mark(&self, place: &Place) -> Option<u32> {
        let private = self.private.lock().unwrap();
        let value = private.get(&place.state_key())?;
        Some(serde_json::from_value::<Mark>(value.clone()).unwrap().uid)
    }
}

#[async_trait]
impl StateBus for State {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let claimed = self.claimed.load(Ordering::SeqCst);
        let scope = payload["scope"].as_str().unwrap_or_default();
        let key = payload["key"].as_str().unwrap_or_default().to_string();
        match function_id {
            "state::claim-namespace" if self.claims => {
                if let Some(code) = self.refuses {
                    return Err(Error::Remote {
                        code: "invocation_failed".into(),
                        message: format!("handler error: {code}: refused by the stand-in state"),
                        stacktrace: None,
                    });
                }
                assert_eq!(payload["functions_prefix"], "email");
                assert_eq!(payload["scopes"], json!([STATE_SCOPE]));
                self.claimed.store(true, Ordering::SeqCst);
                Ok(json!({ "claimed": !claimed, "scopes": [STATE_SCOPE] }))
            }
            "state::get" if claimed && scope == STATE_SCOPE => Err(Error::Remote {
                code: "invocation_failed".into(),
                message: "RESERVED_SCOPE".into(),
                stacktrace: None,
            }),
            "state::get" => Ok(Value::Null),
            "state::set" => {
                self.public_writes.fetch_add(1, Ordering::SeqCst);
                Ok(Value::Null)
            }
            "email::state::get" if claimed => {
                assert_eq!(scope, STATE_SCOPE);
                Ok(self
                    .private
                    .lock()
                    .unwrap()
                    .get(&key)
                    .cloned()
                    .unwrap_or(Value::Null))
            }
            "email::state::compare-and-set" if claimed => {
                assert_eq!(scope, STATE_SCOPE);
                let mut private = self.private.lock().unwrap();
                let current = private.get(&key).cloned().unwrap_or(Value::Null);
                if payload.get("expected").cloned().unwrap_or(Value::Null) == current {
                    private.insert(key, payload["value"].clone());
                    Ok(json!({ "swapped": true, "durable": false }))
                } else {
                    Ok(json!({ "swapped": false, "current": current, "durable": false }))
                }
            }
            _ => Err(not_found()),
        }
    }
}

#[tokio::test]
async fn a_new_login_starts_from_the_head_and_leaves_the_old_logins_mark() {
    let state = Arc::new(State {
        claims: true,
        ..State::default()
    });
    let marks = Arc::new(StateMarks::on(state.clone()));
    let help = inbox();
    let mut first = Run::on_state(Folder::new(vec![40, 41, 42]), marks.clone(), help.clone()).await;
    first.arrive(43).await;
    assert_eq!(first.announced(), vec![43]);
    drop(first);
    assert_eq!(state.mark(&help), Some(43));

    // The credential now signs in as another login; 44 and 45 arrived.
    let sales = Place {
        login: "sales".into(),
        ..inbox()
    };
    let folder = || Folder::new((40..=45).collect());
    let second = Run::on_state(folder(), marks.clone(), sales.clone()).await;
    assert_eq!(
        second.announced(),
        Vec::<u32>::new(),
        "starts from the folder's head, not from the other login's mark"
    );
    drop(second);
    assert_eq!(state.mark(&sales), Some(45));
    assert_eq!(
        state.mark(&help),
        Some(43),
        "the old login's mark is untouched"
    );

    // Signed in as the first login again: it resumes from its own mark.
    let third = Run::on_state(folder(), marks, help).await;
    assert_eq!(third.announced(), vec![44, 45]);
    assert_eq!(state.public_writes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn without_a_private_namespace_marks_stay_in_memory_and_mail_is_announced() {
    // An older `state`: no `state::claim-namespace`.
    let state = Arc::new(State::default());
    let marks = Arc::new(StateMarks::on(state.clone()));
    let mut first = Run::on_state(Folder::new(vec![40, 41, 42]), marks.clone(), inbox()).await;
    first.arrive(43).await;
    assert_eq!(first.announced(), vec![43]);
    drop(first);

    // A reconnect: 44 and 45 arrived meanwhile.
    let second = Run::on_state(Folder::new((40..=45).collect()), marks, inbox()).await;
    assert_eq!(second.announced(), vec![44, 45], "resumed from memory");
    assert_eq!(
        state.public_writes.load(Ordering::SeqCst),
        0,
        "nothing written to a public scope"
    );
    assert!(state.private.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_state_that_refuses_the_claim_keeps_marks_in_memory_and_mail_is_announced() {
    // Another namespace owns the scope: `state` refuses the claim for good.
    let state = Arc::new(State {
        claims: true,
        refuses: Some("SCOPE_CONFLICT"),
        ..State::default()
    });
    let marks = Arc::new(StateMarks::on(state.clone()));
    let mut first = Run::on_state(Folder::new(vec![40, 41, 42]), marks.clone(), inbox()).await;
    first.arrive(43).await;
    assert_eq!(first.announced(), vec![43]);
    drop(first);

    // A reconnect: 44 and 45 arrived meanwhile.
    let second = Run::on_state(Folder::new((40..=45).collect()), marks, inbox()).await;
    assert_eq!(second.announced(), vec![44, 45], "resumed from memory");
    assert!(!state.claimed.load(Ordering::SeqCst));
    assert_eq!(
        state.public_writes.load(Ordering::SeqCst),
        0,
        "nothing written to a public scope"
    );
    assert!(state.private.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_header_fetch_ignores_unsolicited_fetch_responses_about_other_messages() {
    let folder = Folder {
        unsolicited_fetches: true,
        ..Folder::new(vec![40, 41, 42])
    };
    let (client, server) = tokio::io::duplex(64 * 1024);
    let (idling, _idling) = mpsc::unbounded_channel();
    let (_arrive, arrive) = watch::channel(None);
    tokio::spawn(serve(server, folder, idling, arrive));
    let mut session = async_imap::Client::new(client)
        .login("user", "password")
        .await
        .map_err(|(e, _)| e)
        .unwrap();
    session.select("INBOX").await.unwrap();

    let summary = fetch::fetched_headers(&mut session, 41)
        .await
        .unwrap()
        .expect("the server sent a FETCH for 41");
    assert_eq!(summary.uid, 41);
    assert_eq!(summary.message_id.as_deref(), Some("41@mx.example.com"));
    assert_eq!(summary.from.as_deref(), Some("sender@example.com"));
    assert_eq!(summary.subject.as_deref(), Some("Ticket #41"));
    assert!(
        !summary.seen && !summary.flagged,
        "another message's flags are not picked up"
    );

    // `email::list` and `email::search` read through the same fetch.
    let summary = fetch::header_summary(&mut session, 42).await.unwrap();
    assert_eq!(summary.subject.as_deref(), Some("Ticket #42"));
    assert!(!summary.seen && !summary.flagged);
}
