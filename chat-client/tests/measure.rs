//! How long the looks across all conversations take on a machine with much in it.
//!
//! `cargo test --test measure -- --ignored --nocapture`

mod support;

use std::time::Instant;

use iii_chat_client::activity::{self, Which};
use iii_chat_client::now_ms;
use iii_chat_client::personal::{ACTIVITY_SEEN, PREFS, Prefs, REMIND, Reminder};
use iii_chat_client::search::{self, FileKind, Wanted};
use iii_chat_client::store::{Message, Store};
use iii_chat_client::when::Clock;
use iii_chat_client::{query, saved, unreads, view};
use iii_chat_protocol::entry::FileRef;
use support::{Hub, people};

const MESSAGES: u32 = 100_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

#[tokio::test]
#[ignore = "a measure, not a test"]
async fn a_hundred_thousand_messages() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let mut channels = vec![ana.general()];
    for n in 0..39 {
        let name = format!("channel-{n}");
        channels.push(
            ana.session
                .create_channel(&name, "", true, &[])
                .await
                .unwrap(),
        );
    }
    let personal = ana.session.personal();
    let prefs = Prefs {
        keywords: people(&["word77", "press kit", "invoice"]),
        ..Prefs::default()
    };
    personal.put(PREFS, &prefs).unwrap();
    let now = now_ms();
    for n in 0..500 {
        let reminder = Reminder {
            text: Some("words".into()),
            at: now + n * DAY,
            done: n % 5 != 0,
            ..Reminder::default()
        };
        personal.put(&format!("{REMIND}{n}"), &reminder).unwrap();
    }
    let core = ana.session.core();
    fill(&core.store, &channels, now);
    let time = |what: &str, run: &dyn Fn() -> usize| {
        run();
        let start = Instant::now();
        let found = run();
        let took = start.elapsed().as_secs_f64() * 1e3;
        eprintln!("{what:<46} {found:>5} in {took:>6.1} ms");
    };
    let clock = Clock::new(now, "America/Sao_Paulo", false).unwrap();
    let ask = |text: &str| search::understand(&core, query::parse(text), &clock).unwrap();
    for text in [
        "the",
        "t",
        "word77",
        "the word77",
        "nothinglikeit",
        "\"the word7\"",
        "the -word7",
        "from:@bia",
        "from:@dani",
        "the from:@dani",
        "has:file",
        "has:link",
        "has:pin",
        "is:saved",
        "in:#channel-38",
        "the before:2020-01-01",
        "the after:yesterday",
    ] {
        time(text, &|| {
            search::messages(&core, ask(text), None, 30)
                .unwrap()
                .hits
                .len()
        });
    }
    let next = search::messages(&core, ask("the"), None, 30)
        .unwrap()
        .next
        .unwrap();
    let next = search::Place::read(&next);
    time("the, second page", &|| {
        search::messages(&core, ask("the"), next, 30)
            .unwrap()
            .hits
            .len()
    });
    let files = |text: &str, kind| {
        search::files(&core, ask(text).0, kind, None, 30)
            .unwrap()
            .files
            .len()
    };
    time("files: all", &|| files("", None));
    time("files: links", &|| files("", Some(FileKind::Links)));
    time("files: by a name", &|| files("file-99980", None));
    time("files: by a name that is not there", &|| {
        files("no such file", None)
    });
    let of_one = Wanted {
        conversations: vec![channels[38].clone()],
        ..Wanted::default()
    };
    time("files: of a conversation", &|| {
        search::files(&core, Some(of_one.clone()), None, None, 30)
            .unwrap()
            .files
            .len()
    });
    for which in [Which::All, Which::Mentions, Which::Reactions] {
        time(&format!("activity: {which:?}"), &|| {
            activity::list(&core, now, which, None, 30)
                .unwrap()
                .items
                .len()
        });
    }
    let db = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
    for days in [0, 1, 7, 40] {
        let seen = (now - days * DAY).to_string();
        db.execute(
            "INSERT OR REPLACE INTO personal (key, value) VALUES (?1, ?2)",
            [ACTIVITY_SEEN, seen.as_str()],
        )
        .unwrap();
        time(&format!("activity: count, looked {days} days ago"), &|| {
            activity::count(&core, now).unwrap() as usize
        });
    }
    time("reminders: count of 500", &|| {
        saved::due(&core, now).unwrap() as usize
    });
    time("later: list", &|| {
        saved::list(&core, &clock, false, None, 50)
            .unwrap()
            .items
            .len()
    });
    time("unreads: list", &|| {
        unreads::list(&core, None, 20).unwrap().conversations.len()
    });
    time("conversations, as before", &|| {
        view::conversations(&core).unwrap().len()
    });
}

/// Messages of 20 people in the conversations over 200 days, one conversation after the other, as a machine reads
/// them: every 20th has a file, every 10th a link, every 50th names Ana, every 25th answers a thread.
fn fill(store: &Store, channels: &[String], now: i64) {
    let file = |n: u32| FileRef {
        id: format!("f{n}"),
        name: format!("file-{n}.pdf"),
        mime: "application/pdf".into(),
        size: 1,
        sha256: String::new(),
        key: None,
        width: None,
        height: None,
    };
    let write = || {
        for n in 0..MESSAGES {
            let channel = &channels[(n as usize * channels.len()) / MESSAGES as usize];
            let link = if n % 10 == 0 {
                "https://example.com/a"
            } else {
                ""
            };
            let person = ["ana", "bia", "caio"].get(n as usize % 20).copied();
            let message = Message {
                id: format!("m{n}"),
                conversation: channel.clone(),
                seq: u64::from(n) + 10,
                person: person.map_or_else(|| format!("p{}", n % 20), str::to_owned),
                at: now
                    - i64::from(n.wrapping_mul(7919) % MESSAGES)
                        * (200 * DAY / i64::from(MESSAGES)),
                text: format!(
                    "the word{} of message{n} is about word{} and something else that people write in a chat {link}",
                    n % 1_000,
                    n % 97,
                ),
                thread: (n % 25 == 24).then(|| format!("m{}", n - 1 - n % 5)),
                files: if n % 20 == 0 { vec![file(n)] } else { vec![] },
                mentions: if n % 50 == 1 {
                    vec!["ana".into()]
                } else {
                    vec![]
                },
                agent: false,
                edited: None,
                deleted: false,
                change: None,
                doubt: None,
                edits: Vec::new(),
                also: false,
                previews: Vec::new(),
                more: Default::default(),
            };
            store.add_message(&message)?;
            if n % 10 == 0 {
                store.react(&message.id, "👍", "bia", true, (u64::from(n), message.at))?;
            }
        }
        Ok(())
    };
    store.atomic(write).unwrap();
}
