//! A page that the person keeps on the Dashboard: who says that it is there, what
//! runs there, and how it goes.

use crate::support::{Bench, TALK, bench, done, ids, payload, source, writing};
use cockpit::widgets::broker::{Asked, At};
use cockpit::widgets::error::codes;
use cockpit::widgets::others::{Called, Outcome};
use cockpit::widgets::worker::{Open, These, Writing};

const READS: &str = "orders::by-day";
const CHANGES: &str = "photos::pause";
const TELLS: &str = "kanban::on-change";
/// The view of the Dashboard that the page fills.
const SALE: &str = "sale";

struct Kept {
    bench: Bench,
    id: String,
}

/// A page on the Dashboard, where the person saw that it may do `calls`.
async fn kept(calls: &[&str]) -> Kept {
    let bench = bench();
    let id = write(&bench, writing(calls)).await;
    bench.fake.keep(SALE, &id, calls, &[]);
    Kept { bench, id }
}

async fn write(bench: &Bench, writing: Writing) -> String {
    let written = bench.worker.write(writing).await;
    written
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .widget
        .id
}

impl Kept {
    async fn open(&self, at: At) -> Result<Open, &'static str> {
        let opened = self.bench.worker.open(self.id.clone(), at).await;
        opened.map_err(|refusal| refusal.code)
    }

    async fn pass(&self, at: At) -> String {
        let opened = self.open(at).await;
        opened.unwrap_or_else(|code| panic!("{code}")).pass
    }

    async fn call(&self, pass: &str, id: &str, tap: Option<&str>) -> Called {
        let asked = Asked {
            pass: pass.to_string(),
            function_id: id.to_string(),
            payload: payload(),
            tap: tap.map(str::to_string),
            yes: None,
        };
        let called = self.bench.worker.call(asked).await;
        called.unwrap_or_else(|refusal| panic!("{refusal}"))
    }

    /// The agent writes it again, and it calls `calls` and observes `observes`.
    async fn write_again(&self, version: u32, calls: &[&str], observes: &[&str]) {
        let again = Writing {
            widget_id: Some(self.id.clone()),
            version: Some(version),
            source: source(calls),
            observes: ids(observes),
            ..writing(calls)
        };
        write(&self.bench, again).await;
    }

    async fn there(&self) -> bool {
        self.open(At::Chat).await.is_ok()
    }
}

#[track_caller]
fn refused(called: &Called, code: &str) {
    assert_eq!(called.outcome, Outcome::Refused, "{called:?}");
    assert_eq!(called.code.as_deref(), Some(code), "{called:?}");
}

#[tokio::test]
async fn what_an_app_says_keeps_nothing_there() {
    let kept = kept(&[READS]).await;
    kept.bench.fake.take_off(SALE);
    assert_eq!(kept.open(At::Dashboard).await.err(), Some(codes::NOT_KEPT));
    assert!(kept.there().await);

    // The person put it there a moment ago, and nobody has told this worker yet.
    kept.bench.fake.keep(SALE, &kept.id, &[READS], &[]);
    let pass = kept.pass(At::Dashboard).await;
    assert_eq!(kept.call(&pass, READS, None).await, done(payload()));

    // They took it off: the pass of the Dashboard is worth nothing more.
    let chat = kept.pass(At::Chat).await;
    kept.bench.fake.take_off(SALE);
    kept.bench.worker.learn().await.unwrap();
    refused(&kept.call(&pass, READS, None).await, "not_kept");
    assert_eq!(kept.call(&chat, READS, None).await.outcome, Outcome::Done);
}

#[tokio::test]
async fn in_an_archived_conversation_only_the_page_on_the_dashboard_reads() {
    let kept = kept(&[READS, CHANGES]).await;
    let chat = kept.pass(At::Chat).await;
    let opened = kept.open(At::Dashboard).await.ok().unwrap();
    assert_eq!(opened.archived, None);
    let pass = opened.pass;
    let touched = kept.call(&pass, CHANGES, Some("tap-1")).await;
    assert_eq!(touched.outcome, Outcome::Done);

    kept.bench.fake.talk(false, true);
    let made = kept.bench.fake.made().len();
    assert_eq!(kept.call(&pass, READS, None).await, done(payload()));
    refused(&kept.call(&pass, CHANGES, Some("tap-2")).await, "archived");
    // In the conversation nothing runs, kept or not.
    refused(&kept.call(&chat, READS, None).await, "archived");
    assert_eq!(kept.bench.fake.made().len(), made + 1);
    let opened = kept.open(At::Dashboard).await.ok().unwrap();
    assert_eq!(opened.archived.as_deref(), Some(TALK));
    kept.bench.fake.talk_under("session-above", true);
    let opened = kept.open(At::Dashboard).await.ok().unwrap();
    assert_eq!(opened.archived.as_deref(), Some("session-above"));

    kept.bench.fake.talk(false, false);
    let touched = kept.call(&pass, CHANGES, Some("tap-3")).await;
    assert_eq!(touched.outcome, Outcome::Done);
}

#[tokio::test]
async fn a_version_that_does_more_waits_for_the_person_there() {
    let kept = kept(&[READS]).await;
    kept.write_again(1, &[READS, CHANGES], &[TELLS]).await;
    let new = |opened: &Open| {
        let new = opened.can.iter().filter(|can| can.new);
        new.map(|can| can.function_id.clone()).collect::<Vec<_>>()
    };

    let opened = kept.open(At::Dashboard).await.ok().unwrap();
    assert_eq!(new(&opened), [TELLS, CHANGES]);
    // What it read it goes on reading. What is new isn't done, touched or not.
    let read = kept.call(&opened.pass, READS, None).await;
    assert_eq!(read.outcome, Outcome::Done);
    for tap in [None, Some("tap-1")] {
        refused(&kept.call(&opened.pass, CHANGES, tap).await, "not_seen");
    }
    // In the conversation, where the person reads what it was written for, it is.
    let chat = kept.open(At::Chat).await.ok().unwrap();
    assert!(new(&chat).is_empty());
    let touched = kept.call(&chat.pass, CHANGES, Some("tap-1")).await;
    assert_eq!(touched.outcome, Outcome::Done);

    let all = [READS, CHANGES];
    kept.bench.fake.keep(SALE, &kept.id, &all, &[TELLS]);
    let opened = kept.open(At::Dashboard).await.ok().unwrap();
    assert!(new(&opened).is_empty());
    let touched = kept.call(&opened.pass, CHANGES, Some("tap-2")).await;
    assert_eq!(touched.outcome, Outcome::Done);
}

/// To hear of each call of a function is not to call it.
#[tokio::test]
async fn what_the_person_saw_it_observe_it_may_not_call() {
    let kept = kept(&[READS]).await;
    kept.bench.fake.keep(SALE, &kept.id, &[READS], &[CHANGES]);
    kept.write_again(1, &[READS, CHANGES], &[]).await;
    let pass = kept.pass(At::Dashboard).await;
    refused(&kept.call(&pass, CHANGES, Some("tap-1")).await, "not_seen");
}

#[tokio::test]
async fn in_two_views_it_is_one_page() {
    let kept = kept(&[READS, CHANGES]).await;
    kept.bench.fake.keep(SALE, &kept.id, &[READS], &[]);
    kept.bench.fake.keep("other", &kept.id, &[CHANGES], &[]);
    let pass = kept.pass(At::Dashboard).await;
    // A yes in either is one.
    for (id, tap) in [(READS, None), (CHANGES, Some("tap-1"))] {
        assert_eq!(kept.call(&pass, id, tap).await.outcome, Outcome::Done);
    }
    kept.bench.fake.take_off("other");
    kept.bench.worker.learn().await.unwrap();
    assert_eq!(kept.call(&pass, READS, None).await.outcome, Outcome::Done);
    kept.bench.worker.forget(TALK.to_string()).await.unwrap();
    assert!(kept.bench.fake.views().is_empty());
}

#[tokio::test]
async fn it_goes_with_its_conversation_from_the_dashboard_too() {
    let kept = kept(&[READS]).await;
    let other = Writing {
        session_id: "session-b".to_string(),
        ..writing(&[])
    };
    kept.bench.fake.say(|said| {
        let talks = said.talks.as_mut().unwrap();
        talks.insert("session-b".to_string(), talks[TALK].clone());
    });
    let other = write(&kept.bench, other).await;
    kept.bench.fake.keep("other", &other, &[], &[]);

    // Nobody told this worker that the person keeps it.
    kept.bench.worker.forget(TALK.to_string()).await.unwrap();
    assert!(!kept.there().await);
    assert_eq!(kept.bench.fake.views(), ["other"]);
    // Whoever takes that back has an empty view, and it stays.
    kept.bench.fake.keep(SALE, &kept.id, &[READS], &[]);
    kept.bench.worker.learn().await.unwrap();
    assert_eq!(kept.bench.fake.views(), ["other", SALE]);
    assert_eq!(kept.open(At::Dashboard).await.err(), Some(codes::NOT_FOUND));
}

#[tokio::test]
async fn what_the_dashboard_still_shows_goes_when_it_can() {
    let kept = kept(&[READS]).await;
    kept.bench.worker.learn().await.unwrap();
    let dashboard = kept.bench.fake.say(|said| said.dashboard.take());
    // What was known holds while the board is away.
    let pass = kept.pass(At::Dashboard).await;
    assert_eq!(kept.call(&pass, READS, None).await.outcome, Outcome::Done);
    kept.bench.worker.forget(TALK.to_string()).await.unwrap();
    assert!(!kept.there().await);

    // Both have started again since, and it is the last view that the Dashboard
    // has.
    kept.bench.fake.say(|said| {
        said.dashboard = dashboard;
        said.last_view = true;
    });
    let worker = kept.bench.again();
    worker.learn().await.unwrap();
    assert_eq!(kept.bench.fake.views(), [SALE]);
    kept.bench.fake.say(|said| said.last_view = false);
    worker.learn().await.unwrap();
    assert!(kept.bench.fake.views().is_empty());
}

#[tokio::test]
async fn while_nobody_can_say_what_is_there_nothing_opens_there() {
    let kept = kept(&[READS]).await;
    kept.bench.fake.say(|said| said.dashboard = None);
    assert_eq!(kept.open(At::Dashboard).await.err(), Some(codes::OFFLINE));
}

#[tokio::test]
async fn the_question_before_a_deletion_has_the_pages_of_those_conversations() {
    let kept = kept(&[READS]).await;
    let plain = write(&kept.bench, writing(&[])).await;
    let of = async |sessions: &[&str]| {
        let sessions = sessions.iter().map(ToString::to_string).collect();
        let these = These::Named(sessions);
        let widgets = kept.bench.worker.on_dashboard(these).await.unwrap();
        let ids = widgets.into_iter().map(|widget| widget.id);
        ids.collect::<Vec<_>>()
    };
    let in_the_archive = async || {
        let widgets = kept.bench.worker.on_dashboard(These::Archived).await;
        widgets.unwrap().len()
    };
    assert_eq!(of(&[TALK, "session-b"]).await, [kept.id.as_str()]);
    assert!(of(&["session-b"]).await.is_empty() && of(&[]).await.is_empty());
    assert_eq!(in_the_archive().await, 0);
    // A conversation goes with the one that it was started from.
    kept.bench.fake.talk_under("session-above", true);
    assert_eq!(of(&["session-above"]).await, [kept.id.as_str()]);
    assert_eq!(of(&[TALK]).await, [kept.id.as_str()]);
    assert_eq!(in_the_archive().await, 1);
    kept.bench.fake.keep("plain", &plain, &[], &[]);
    assert_eq!(of(&[TALK]).await.len(), 2);
    // As it was known, while the board is away.
    kept.bench.fake.say(|said| said.dashboard = None);
    assert_eq!(of(&[TALK]).await.len(), 2);
    // And by itself, while nobody says where it was started from.
    kept.bench.fake.say(|said| said.talks = None);
    assert_eq!(of(&[TALK]).await.len(), 2);
}
