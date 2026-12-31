//! Finding messages and files, with the filters that a person types.

mod support;

use chrono::{NaiveDate, NaiveDateTime};
use iii_chat_client::now_ms;
use iii_chat_client::personal::{Reminder, SAVED, Saved};
use iii_chat_client::search::{self, FileKind, FilterView, Hits, Place, Sent, Wanted};
use iii_chat_client::session::text;
use iii_chat_client::store::Message;
use iii_chat_client::when::Clock;
use iii_chat_protocol::api::Member;
use iii_chat_protocol::entry::{Content, Preview, Text};
use support::{Device, Hub, pair, people};

const ZONE: &str = "America/Sao_Paulo";

fn clock() -> Clock {
    Clock::new(iii_chat_client::now_ms(), ZONE, false).unwrap()
}

fn understood(device: &Device, query: &str) -> (Option<Wanted>, Vec<FilterView>) {
    search::understand(&device.session.core(), query, &clock()).unwrap()
}

fn page(device: &Device, query: &str, before: Option<&str>, limit: u32) -> Hits {
    let asked = understood(device, query);
    let before = before.map(|b| Place::read(b).unwrap());
    search::messages(&device.session.core(), asked, before, limit).unwrap()
}

fn found(device: &Device, query: &str) -> Vec<String> {
    let hits = page(device, query, None, 50).hits.into_iter();
    hits.map(|hit| hit.message.text).collect()
}

fn files(device: &Device, query: &str, kind: Option<FileKind>) -> Vec<String> {
    let (wanted, _) = understood(device, query);
    let sent = search::files(&device.session.core(), wanted, kind, None, 50).unwrap();
    sent.files.into_iter().map(|f| f.name).collect()
}

fn problem(device: &Device, query: &str) -> Option<String> {
    let (wanted, filters) = understood(device, query);
    let problem = filters.into_iter().find_map(|f| f.problem);
    assert_eq!(wanted.is_none(), problem.is_some());
    problem
}

#[tokio::test]
async fn words_and_filters() {
    let hub = Hub::new();
    let member = |name: &str, shown: &str| Member {
        name: name.into(),
        display_name: shown.into(),
        active: true,
        ..Member::default()
        joined_at: None,
    };
    let team = [
        member("ana", "Ana Souza"),
        member("bia", "Bia Ramos"),
        member("joao", "João Ramos"),
        member("bianca", "Bianca Lima"),
    ];
    hub.service.set_team(team.to_vec()).unwrap();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (joao, _) = hub.person("joao").await;
    ana.hear().await;
    bia.hear().await;
    let general = ana.general();
    let launch = ana
        .session
        .create_channel("lançamento", "", true, &people(&["bia"]))
        .await
        .unwrap();
    bia.hear().await;
    ana.say(&general, "the release is on friday").await;
    bia.say(
        &general,
        "I read the release notes: https://example.com/notes",
    )
    .await;
    joao.hear().await;
    joao.say(&general, "from:@ana is how one looks for it")
        .await;
    bia.say(&launch, "Release, on a private channel").await;
    let direct = bia.session.open_direct(&people(&["ana"])).await.unwrap();
    bia.say(&direct, "a release for you alone").await;
    for device in [&ana, &bia] {
        device.hear().await;
    }

    assert_eq!(found(&ana, "release").len(), 4);
    assert_eq!(
        found(&ana, "release from:@ana"),
        ["the release is on friday"]
    );
    // As people write a name: with or without accents, a first name when it is of one alone.
    for name in ["@joao", "João", "joão", "\"joao ramos\"", "\"João Ramos\""] {
        assert_eq!(found(&ana, &format!("from:{name}")).len(), 1, "{name}");
    }
    assert_eq!(found(&ana, "from:@bia from:@joao").len(), 5 - 1);
    assert_eq!(found(&ana, "from:me").len(), 1);
    assert_eq!(
        found(&ana, "release in:#lancamento"),
        ["Release, on a private channel"]
    );
    assert_eq!(found(&ana, "from:João Ramos").len(), 1);
    assert_eq!(found(&ana, "from:Bia Ramos in:lancamento release").len(), 1);
    for name in ["@bia", "bia", "Bia Ramos", "@bia ramos"] {
        let query = format!("in:{name}");
        assert_eq!(found(&ana, &query), ["a release for you alone"], "{name}");
    }
    assert_eq!(found(&ana, &format!("in:{direct}")).len(), 1);
    assert_eq!(
        found(&ana, "has:link"),
        ["I read the release notes: https://example.com/notes"]
    );
    // What is in quotes are words, a filter too.
    assert_eq!(
        found(&ana, "\"from:@ana\""),
        ["from:@ana is how one looks for it"]
    );
    assert_eq!(found(&ana, "\"release is\""), ["the release is on friday"]);
    assert_eq!(found(&ana, "\"is release\""), Vec::<String>::new());
    assert_eq!(found(&ana, "release -notes -\"on friday\"").len(), 2);
    assert_eq!(found(&ana, "-release from:@bia").len(), 0);
    // Nobody asked for anything.
    assert_eq!(page(&ana, " ", None, 10).total, Some(0));

    assert_eq!(
        problem(&ana, "from:@bia in:#general has:pin on:today"),
        None
    );
    let nobody = problem(&ana, "release from:@zoe").unwrap();
    assert_eq!(nobody, "Nobody on the team is called “@zoe”.");
    assert_eq!(found(&ana, "release from:@zoe"), Vec::<String>::new());
    for wrong in ["in:#nowhere", "has:fun", "is:odd", "after:soon", "in:@joao"] {
        assert!(problem(&ana, wrong).is_some(), "{wrong}");
    }
    // Two are called Ramos, and nobody is called so alone.
    assert!(problem(&ana, "from:ramos").is_some());

    let (_, filters) = understood(&ana, "invoice from:@bia has:file in:lancamento");
    let says: Vec<_> = filters.iter().map(|f| f.says.as_str()).collect();
    assert_eq!(says, ["from Bia", "with a file", "in #lançamento"]);

    // Saved and pinned.
    let id = bia.say(&general, "keep this").await;
    ana.hear().await;
    let saved = Saved {
        conversation: general.clone(),
        ..Saved::default()
    };
    ana.session
        .personal()
        .put(&format!("{SAVED}{id}"), &saved)
        .unwrap();
    assert_eq!(found(&ana, "is:saved"), ["keep this"]);
    assert_eq!(found(&bia, "is:saved"), Vec::<String>::new());
    // One to be reminded of stands in Later, too.
    let last = |device: &Device| device.session.core().store.last(&general).unwrap();
    let keep = last(&bia).unwrap();
    let reminder = Reminder {
        message: Some(keep.id.clone()),
        at: now_ms() + 60_000,
        ..Reminder::default()
    };
    bia.session.remind(reminder, None).unwrap();
    assert_eq!(found(&bia, "is:saved"), [keep.text]);
    let pin = Content::Pin {
        target: id,
        on: true,
    };
    ana.send(&general, pin).await;
    assert_eq!(found(&ana, "has:pin keep"), ["keep this"]);
}

/// Days are those of the person who asks, also when the clock is set in between.
#[tokio::test]
async fn days_are_those_of_the_person() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    let add = |id: &str, at: i64| {
        let message = Message {
            at,
            ..blank(id, &general, "ana", id)
        };
        assert!(ana.session.core().store.add_message(&message).unwrap());
    };
    // Clocks went back in Lisbon on 25 October 2026 at 2:00: that day has 25 hours.
    let lisbon = Clock::new(iii_chat_client::now_ms(), "Europe/Lisbon", false).unwrap();
    let at = |text: &str| lisbon.at(NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap());
    add("before", at("2026-10-24 23:59"));
    add("first", at("2026-10-25 00:00"));
    add("last", at("2026-10-26 00:00") - 1);
    add("after", at("2026-10-26 00:00"));
    let found = |query: &str, clock: &Clock| {
        let core = ana.session.core();
        let asked = search::understand(&core, query, clock).unwrap();
        let hits = search::messages(&core, asked, None, 50).unwrap().hits;
        hits.into_iter().map(|h| h.message.text).collect::<Vec<_>>()
    };
    assert_eq!(found("on:2026-10-25", &lisbon), ["last", "first"]);
    assert_eq!(found("after:2026-10-25", &lisbon), ["after"]);
    assert_eq!(found("before:2026-10-25", &lisbon), ["before"]);
    assert_eq!(
        found("after:2026-10-24 before:2026-10-26", &lisbon).len(),
        2
    );
    // In São Paulo it was still the day before.
    let there = Clock::new(iii_chat_client::now_ms(), ZONE, false).unwrap();
    assert_eq!(found("on:2026-10-25", &there), ["after", "last"]);
    assert_eq!(
        lisbon.date(NaiveDate::from_ymd_opt(2020, 1, 2).unwrap()),
        "2 January 2020"
    );
}

#[tokio::test]
async fn page_after_page_and_what_is_missing() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    // Many of one moment: none is left out or shown twice.
    for n in 0..25 {
        let message = Message {
            at: 1_000 + i64::from(n / 10),
            ..blank(&format!("m{n}"), &general, "ana", "same words")
        };
        assert!(ana.session.core().store.add_message(&message).unwrap());
    }
    let first = page(&ana, "same", None, 10);
    assert_eq!((first.hits.len(), first.total), (10, Some(25)));
    let mut ids: Vec<String> = first.hits.iter().map(|h| h.message.id.clone()).collect();
    let mut next = first.next;
    while let Some(before) = next {
        let more = page(&ana, "same", Some(&before), 10);
        assert_eq!(more.total, None);
        ids.extend(more.hits.iter().map(|h| h.message.id.clone()));
        next = more.next;
    }
    assert_eq!(ids.len(), 25);
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 25);
    assert!(!page(&ana, "same", None, 10).incomplete);

    // A second machine that reads the open channels only knows that there is more.
    ana.session
        .create_channel("own", "", true, &[])
        .await
        .unwrap();
    let desktop = hub.device("ana", "desktop");
    desktop.session.enter().await.unwrap();
    ana.hear().await;
    pair(&desktop, &ana).await;
    assert!(!page(&desktop, "same", None, 10).incomplete);
}

#[tokio::test]
async fn files_and_links() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let send = async |device: &Device, name: &str, mime: &str, words: &str| {
        let file = device
            .session
            .put_file(&general, name, mime, None, b"some bytes", 1024)
            .await
            .unwrap();
        let content = text(words, None, vec![file], vec![], false);
        device.send(&general, content).await
    };
    send(&ana, "launch-page.png", "image/png", "look").await;
    send(&bia, "Orçamento.pdf", "application/pdf", "").await;
    // A picture that can carry a program is a document.
    let svg = send(&bia, "logo.svg", "image/svg+xml", "").await;
    let content = Content::Text(Text {
        text: "https://docs.example.com/plan and https://example.com/other".into(),
        previews: vec![Preview {
            url: "https://docs.example.com/plan".into(),
            title: "January launch, first look".into(),
            ..Preview::default()
        }],
        ..Text::default()
    });
    bia.send(&general, content).await;
    ana.hear().await;
    assert_eq!(
        files(&ana, "", None),
        [
            "January launch, first look",
            "example.com/other",
            "logo.svg",
            "Orçamento.pdf",
            "launch-page.png",
        ]
    );
    assert_eq!(files(&ana, "", Some(FileKind::Images)), ["launch-page.png"]);
    assert_eq!(files(&ana, "", Some(FileKind::Documents)).len(), 2);
    assert_eq!(files(&ana, "orcamento", None), ["Orçamento.pdf"]);
    assert_eq!(files(&ana, "launch", None).len(), 2);
    assert_eq!(files(&ana, "docs.example", Some(FileKind::Links)).len(), 1);
    // The words of a message are not the name of its file.
    assert_eq!(files(&ana, "look from:@ana", None), Vec::<String>::new());
    assert_eq!(files(&ana, "from:@ana", None), ["launch-page.png"]);
    assert_eq!(files(&ana, "from:@zoe", None), Vec::<String>::new());
    // Its names are found with the messages, too.
    assert_eq!(found(&ana, "launch-page"), ["look"]);

    bia.session.delete(&svg).unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
    assert_eq!(files(&ana, "logo", None), Vec::<String>::new());

    // A page at a time, and what came with one message stays together.
    let core = ana.session.core();
    let page = |before: Option<&str>| -> Sent {
        let before = before.map(|b| Place::read(b).unwrap());
        search::files(&core, Some(Wanted::default()), None, before, 1).unwrap()
    };
    let first = page(None);
    assert_eq!((first.files.len(), first.total), (2, Some(4)));
    let second = page(first.next.as_deref());
    assert_eq!(
        (second.files[0].name.as_str(), second.total),
        ("Orçamento.pdf", None)
    );
    let last = page(second.next.as_deref());
    assert_eq!((last.files.len(), last.next), (1, None));
}

fn blank(id: &str, conversation: &str, person: &str, words: &str) -> Message {
    Message {
        id: id.to_owned(),
        conversation: conversation.to_owned(),
        seq: 9,
        person: person.to_owned(),
        at: 0,
        text: words.to_owned(),
        thread: None,
        files: Vec::new(),
        mentions: Vec::new(),
        agent: false,
        edited: None,
        deleted: false,
        change: None,
        doubt: None,
        edits: Vec::new(),
        also: false,
        previews: Vec::new(),
        more: Default::default(),
    }
}

/// Whom a text tells is who the page marks in it: tests/parse.test.ts of the page has the same names.
#[tokio::test]
async fn a_name_typed_in_full_is_of_one_person() {
    let hub = Hub::new();
    let team = [
        ("ana", "Ana Souza"),
        ("anas", "Ana Souza Lima"),
        ("caio", "Caio de Sá"),
    ];
    let team = team.map(|(name, shown)| Member {
        name: name.into(),
        display_name: shown.into(),
        active: true,
        ..Member::default()
        joined_at: None,
    });
    hub.service.set_team(team.to_vec()).unwrap();
    let (ana, _) = hub.person("ana").await;
    ana.hear().await;
    let core = ana.session.core();
    for (text, named) in [
        ("@Ana Souza, look", &["ana"][..]),
        ("@ana souza lima and @Caio de Sá.", &["anas", "caio"]),
        ("@Ana Souzada", &[]),
        ("@ana Silva", &["ana"]),
    ] {
        assert_eq!(
            iii_chat_client::view::mentions(&core, text),
            named,
            "{text}"
        );
    }
}
