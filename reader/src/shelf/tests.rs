use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::contract::Account;
use crate::read::Read;

const KEEP: Duration = Duration::from_secs(600);

fn key(url: &str) -> Key {
    key_of(url, &BTreeMap::new())
}

fn text(markdown: String) -> Outcome {
    Ok(Found::Text(Arc::new(Read {
        markdown,
        status: 200,
        status_text: "OK".to_owned(),
        redirect_chain: Vec::new(),
        final_url: None,
        account: Account {
            kind: "pdf",
            complete: true,
            warnings: Vec::new(),
        },
    })))
}

fn words(outcome: Outcome) -> String {
    match outcome {
        Ok(Found::Text(read)) => read.markdown.clone(),
        Ok(Found::Pass) => "pass".to_owned(),
        Err(failure) => failure.code.to_owned(),
    }
}

/// Counts its reads; each takes `seconds` and answers its number, or fails.
#[derive(Default)]
struct Reads {
    count: Arc<AtomicU32>,
    seconds: u64,
    fail: bool,
}

impl Reads {
    fn ask(&self, shelf: &Arc<Shelf>, url: &str, fresh: bool) -> Asked {
        let (count, fail) = (self.count.clone(), self.fail);
        let time = Duration::from_secs(self.seconds);
        shelf.ask(key(url), fresh, KEEP, || async move {
            let number = count.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::time::sleep(time).await;
            if fail {
                return Err(Failure::new("broke", ""));
            }
            text(number.to_string())
        })
    }

    async fn get(&self, shelf: &Arc<Shelf>, url: &str, fresh: bool) -> String {
        let asked = self.ask(shelf, url, fresh);
        let outcome = asked.outcome.clone().await;
        shelf.handed_out(&asked);
        words(outcome)
    }

    fn so_far(&self) -> u32 {
        self.count.load(Ordering::SeqCst)
    }
}

#[tokio::test(start_paused = true)]
async fn r8_everybody_who_asks_meanwhile_joins_one_read() {
    let (shelf, reads) = (
        Arc::new(Shelf::default()),
        Reads {
            seconds: 5,
            ..Reads::default()
        },
    );
    let (a, b, c) = tokio::join!(
        reads.get(&shelf, "a", false),
        reads.get(&shelf, "a", true),
        reads.get(&shelf, "b", false),
    );
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert_eq!(reads.so_far(), 2);
}

#[tokio::test(start_paused = true)]
async fn r8_a_read_goes_on_without_anybody_and_a_fresh_call_takes_it_once() {
    let (shelf, reads) = (
        Arc::new(Shelf::default()),
        Reads {
            seconds: 60,
            ..Reads::default()
        },
    );
    drop(reads.ask(&shelf, "a", true));
    tokio::time::sleep(Duration::from_secs(70)).await;
    assert_eq!(reads.get(&shelf, "a", true).await, "1", "news");
    assert_eq!(reads.get(&shelf, "a", false).await, "1");
    assert_eq!(
        reads.get(&shelf, "a", true).await,
        "2",
        "somebody had the first"
    );
}

#[tokio::test(start_paused = true)]
async fn r16_a_failure_is_told_once_and_the_next_call_starts_anew() {
    let (shelf, reads) = (
        Arc::new(Shelf::default()),
        Reads {
            seconds: 60,
            fail: true,
            ..Reads::default()
        },
    );
    drop(reads.ask(&shelf, "a", false));
    tokio::time::sleep(Duration::from_secs(70)).await;
    assert_eq!(reads.get(&shelf, "a", false).await, "broke");
    assert_eq!(reads.so_far(), 1, "the one nobody waited for");
    assert_eq!(reads.get(&shelf, "a", false).await, "broke");
    assert_eq!(reads.so_far(), 2);
}

async fn breaks() -> Outcome {
    panic!("made up")
}

#[tokio::test]
async fn r16_a_read_that_panics_is_a_failure() {
    let shelf = Arc::new(Shelf::default());
    let asked = shelf.ask(key("a"), false, KEEP, breaks);
    let outcome = asked.outcome.clone().await;
    shelf.handed_out(&asked);
    assert_eq!(words(outcome), "internal");
    assert_eq!(Reads::default().get(&shelf, "a", false).await, "1");
}

#[tokio::test(start_paused = true)]
async fn r13_a_text_goes_when_its_time_is_up_without_anybody_asking() {
    let (shelf, reads) = (Arc::new(Shelf::default()), Reads::default());
    reads.get(&shelf, "a", false).await;
    tokio::time::sleep(KEEP - Duration::from_secs(1)).await;
    assert_eq!(shelf.lock().entries.len(), 1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(shelf.lock().entries.is_empty());
}

#[tokio::test(start_paused = true)]
async fn r13_the_oldest_texts_go_first_when_the_shelf_is_full() {
    let shelf = Arc::new(Shelf::with_room(3 * (ENTRY + 1000)));
    for url in ["a", "b", "c", "d"] {
        let asked = shelf.ask(key(url), false, KEEP, || async { text("x".repeat(1000)) });
        asked.outcome.clone().await.unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let inner = shelf.lock();
    assert!(!inner.entries.contains_key(&key("a")));
    assert!(
        ["b", "c", "d"]
            .iter()
            .all(|url| inner.entries.contains_key(&key(url)))
    );
}

#[test]
fn r13_a_link_is_kept_as_a_hash() {
    let hash = key("https://example.org/a?token=secret");
    assert_ne!(hash, key("https://example.org/a"));
    assert_eq!(hash.len(), 32);
    let german = BTreeMap::from([("Accept-Language".to_owned(), "de".to_owned())]);
    assert_ne!(
        key("https://example.org/a"),
        key_of("https://example.org/a", &german)
    );
}

#[tokio::test(start_paused = true)]
async fn a_pass_is_kept_for_a_short_time_only() {
    let shelf = Arc::new(Shelf::default());
    let asked = shelf.ask(key("a"), false, KEEP, || async { Ok(Found::Pass) });
    assert_eq!(words(asked.outcome.clone().await), "pass");
    shelf.handed_out(&asked);
    tokio::time::sleep(NEWS + Duration::from_secs(1)).await;
    let asked = shelf.ask(key("a"), false, KEEP, || async {
        text("a file".to_owned())
    });
    assert_eq!(words(asked.outcome.clone().await), "a file");
}
