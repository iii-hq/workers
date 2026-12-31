//! A question, cards of other workers and a voice message: from one machine to the others, answered, changed, passed on,
//! and found again.

mod support;

use iii_chat_client::events::ChatEvent;
use iii_chat_client::parts::Parts;
use iii_chat_client::view::{self, MessageView, QuestionView};
use iii_chat_protocol::entry::{Content, FileRef, Text};
use iii_chat_protocol::parts::{Ask, Row, Thing, Tone, Voice};
use serde_json::{Value, json};
use support::{Device, Hub, people, write_later};

fn message(device: &Device, conversation: &str, id: &str) -> MessageView {
    let core = device.session.core();
    view::one(&core, conversation, id).unwrap().unwrap()
}

fn question(device: &Device, conversation: &str, id: &str) -> QuestionView {
    message(device, conversation, id).ask.unwrap()
}

/// Who chose each option.
fn chosen(question: &QuestionView) -> Vec<String> {
    let names = |people: &[view::PersonRef]| {
        let names = people.iter().map(|p| p.name.as_str());
        names.collect::<Vec<_>>().join(" ")
    };
    question.options.iter().map(|o| names(&o.people)).collect()
}

fn waiting(question: &QuestionView) -> Vec<&str> {
    question.waiting.iter().map(|p| p.name.as_str()).collect()
}

fn ask(question: &str, options: &[&str]) -> Ask {
    Ask {
        question: question.into(),
        options: people(options),
        ..Ask::default()
    }
}

fn ticket() -> Thing {
    Thing {
        kind: "ticket".into(),
        id: "WEB-31".into(),
        key: "WEB-31".into(),
        title: "Pictures for the launch page".into(),
        state: "In progress".into(),
        tone: Tone::Info,
        url: "https://example.com/web-31".into(),
        lanes: people(&["To do", "In progress"]),
        ..Thing::default()
    }
}

async fn send(device: &Device, to: &str, words: &str, files: Vec<FileRef>, parts: Parts) -> String {
    let text = device.session.content(words, None, files, false);
    let text = device.session.with_parts(text, parts);
    device.send(to, Content::Text(text)).await
}

async fn answer(device: &Device, message: &str, option: usize, on: bool, number: Option<u32>) {
    let target = device.session.core().store.message(message);
    let target = target.unwrap().unwrap();
    device.session.answer(&target, option, on, number).unwrap();
    device.session.send_waiting().await.unwrap();
}

/// Ana, Bia and Caio, with an open channel, a private one and a group.
struct Team {
    ana: Device,
    bia: Device,
    caio: Device,
    places: [String; 3],
}

impl Team {
    async fn new() -> Self {
        let hub = Hub::new();
        let (ana, _) = hub.person("ana").await;
        let (bia, _) = hub.person("bia").await;
        let (caio, _) = hub.person("caio").await;
        ana.hear().await;
        let others = people(&["bia", "caio"]);
        let private = ana.session.create_channel("finance", "", true, &others);
        let private = private.await.unwrap();
        let group = ana.session.open_direct(&others).await.unwrap();
        let team = Self {
            places: [ana.general(), private, group],
            ana,
            bia,
            caio,
        };
        team.hear().await;
        team
    }

    async fn hear(&self) {
        for device in [&self.ana, &self.bia, &self.caio] {
            device.hear().await;
        }
    }
}

#[tokio::test]
async fn a_question_is_answered_by_pressing_and_the_last_answer_counts() {
    let team = Team::new().await;
    let (ana, bia, caio) = (&team.ana, &team.bia, &team.caio);
    for (at, place) in team.places.iter().enumerate() {
        let parts = Parts {
            ask: Some(ask(
                " When do we\nrecord? ",
                &["Thu 15:00 ", "Fri 10:00", "Never"],
            )),
            ..Parts::default()
        };
        let id = send(ana, place, "", vec![], parts).await;
        team.hear().await;
        for device in [ana, bia, caio] {
            let shown = message(device, place, &id);
            assert_eq!(shown.said, "");
            assert_eq!(
                shown.text,
                "When do we record?\n1️⃣ Thu 15:00\n2️⃣ Fri 10:00\n3️⃣ Never"
            );
            let question = shown.ask.unwrap();
            assert_eq!(question.question, "When do we record?");
            assert_eq!((question.answered, question.options.len()), (0, 3));
            // In a group everybody else is asked; in a channel nobody in particular.
            let asked: &[&str] = if at == 2 { &["bia", "caio"] } else { &[] };
            assert_eq!(waiting(&question), asked);
            assert_eq!(question.asked, asked.len() as u64);
        }

        answer(bia, &id, 0, true, None).await;
        answer(caio, &id, 1, true, None).await;
        // It is another reaction, and none to the question.
        for emoji in ["👍", "5️⃣"] {
            let react = Content::React {
                target: id.clone(),
                emoji: emoji.into(),
                on: true,
            };
            bia.send(place, react).await;
        }
        team.hear().await;
        let there = question(ana, place, &id);
        assert_eq!(chosen(&there), ["bia", "caio", ""]);
        assert_eq!((there.answered, waiting(&there).len()), (2, 0));
        // Who answered is still one of those asked: it waits for nobody, and that is not the same as asking nobody.
        assert_eq!(there.asked, if at == 2 { 2 } else { 0 });

        // Bia changes her mind: the first answer is taken back, on every machine.
        answer(bia, &id, 1, true, None).await;
        team.hear().await;
        for device in [ana, bia, caio] {
            let shown = message(device, place, &id);
            let emoji: Vec<&str> = shown.reactions.iter().map(|r| r.emoji.as_str()).collect();
            assert_eq!(emoji, ["👍", "5️⃣"]);
            assert_eq!(chosen(&shown.ask.unwrap()), ["", "caio bia", ""]);
        }
        assert!(question(bia, place, &id).options[1].mine);
        let kept = ana.session.core().store.given(&id).unwrap();
        assert_eq!(kept.len(), 4);

        // The same again changes nothing, and with `on: false` there is no answer.
        answer(bia, &id, 1, true, None).await;
        answer(caio, &id, 1, false, None).await;
        team.hear().await;
        assert_eq!(chosen(&question(ana, place, &id)), ["", "bia", ""]);

        // Two of one person, as a reaction gives them or two machines at once: the later one counts.
        let react = Content::React {
            target: id.clone(),
            emoji: "3️⃣".into(),
            on: true,
        };
        bia.send(place, react).await;
        team.hear().await;
        let there = question(ana, place, &id);
        assert_eq!(
            (chosen(&there), there.answered),
            (people(&["", "", "bia"]), 1)
        );
    }
}

#[tokio::test]
async fn an_answer_that_is_taken_back_leaves_none_of_another_machine() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, code) = hub.person("bia").await;
    let phone = hub.device("bia", "phone");
    phone.session.enter().await.unwrap();
    phone.session.recover(&code).await.unwrap();
    let place = ana.general();
    for several in [false, true] {
        let parts = Parts {
            ask: Some(Ask {
                several,
                ..ask("When?", &["Mon", "Tue"])
            }),
            ..Parts::default()
        };
        let id = send(&ana, &place, "", vec![], parts).await;
        bia.hear().await;
        phone.hear().await;
        // At the same time, so neither takes back what the other said.
        answer(&bia, &id, 0, true, None).await;
        answer(&phone, &id, 1, true, None).await;
        phone.hear().await;
        ana.hear().await;
        let both = if several { ["bia", "bia"] } else { ["", "bia"] };
        assert_eq!(chosen(&question(&ana, &place, &id)), both);
        answer(&phone, &id, 1, false, None).await;
        ana.hear().await;
        let left = if several { ["bia", ""] } else { ["", ""] };
        assert_eq!(chosen(&question(&ana, &place, &id)), left);
        bia.hear().await;
    }
}

#[tokio::test]
async fn an_answer_shows_before_it_is_sent() {
    let team = Team::new().await;
    let place = &team.places[1];
    let parts = Parts {
        ask: Some(ask("Lunch?", &["yes", "no"])),
        ..Parts::default()
    };
    let id = send(&team.ana, place, "", vec![], parts).await;
    team.hear().await;
    answer(&team.bia, &id, 0, true, None).await;
    team.bia.disconnect();
    let target = team.bia.session.core().store.message(&id).unwrap().unwrap();
    team.bia.session.answer(&target, 1, true, None).unwrap();
    let there = question(&team.bia, place, &id);
    assert_eq!(chosen(&there), ["", "bia"]);
    assert!(there.options[1].mine && !there.options[0].mine);
    team.bia.session.answer(&target, 1, false, None).unwrap();
    assert_eq!(chosen(&question(&team.bia, place, &id)), ["", ""]);
}

#[tokio::test]
async fn several_answers_and_how_many_of_each() {
    let team = Team::new().await;
    let (ana, bia, caio) = (&team.ana, &team.bia, &team.caio);
    let place = &team.places[1];
    let parts = Parts {
        ask: Some(Ask {
            several: true,
            count: true,
            ..ask("How many books, @bia and @dani?", &["blue", "red"])
        }),
        ..Parts::default()
    };
    let id = send(ana, place, "For the fair, @Caio.", vec![], parts).await;
    team.hear().await;
    // Whom the words name, and whom the question names.
    assert_eq!(waiting(&question(ana, place, &id)), ["caio", "bia", "dani"]);
    assert!(message(bia, place, &id).mentions_me);

    answer(bia, &id, 0, true, Some(24)).await;
    answer(bia, &id, 1, true, Some(1)).await;
    answer(bia, &id, 0, true, Some(30)).await;
    answer(caio, &id, 0, true, Some(999)).await;
    // A reaction with the digit alone is an answer that says no number.
    let digit = Content::React {
        target: id.clone(),
        emoji: iii_chat_protocol::parts::answer(1, None),
        on: true,
    };
    ana.send(place, digit).await;
    team.hear().await;
    let there = question(ana, place, &id);
    assert_eq!(chosen(&there), ["bia caio", "bia ana"]);
    let totals: Vec<u64> = there.options.iter().map(|o| o.total).collect();
    assert_eq!((totals, there.answered), (vec![1029, 1], 3));
    assert_eq!(waiting(&there), ["dani"]);
    let own = question(bia, place, &id);
    assert_eq!(own.options[0].my_number, Some(30));
    assert_eq!(
        (there.options[1].mine, there.options[1].my_number),
        (true, None)
    );

    let target = bia.session.core().store.message(&id).unwrap().unwrap();
    for (option, number) in [(2, Some(1)), (0, Some(0)), (0, Some(1000)), (0, None)] {
        let refused = bia.session.answer(&target, option, true, number);
        assert_eq!(refused.unwrap_err().code, "INVALID");
    }
    // What she said before stays.
    let own = question(bia, place, &id);
    assert_eq!(own.options[0].my_number, Some(30));
    let plain = ana.say(place, "no question").await;
    team.hear().await;
    let plain = bia.session.core().store.message(&plain).unwrap().unwrap();
    assert!(bia.session.answer(&plain, 0, true, None).is_err());
}

#[tokio::test]
async fn a_question_and_a_card_are_found_named_and_told_once() {
    let team = Team::new().await;
    let (ana, bia) = (&team.ana, &team.bia);
    for place in &team.places {
        let parts = Parts {
            ask: Some(ask("Which colour, @bia?", &["Turquoise", "Vermilion"])),
            things: vec![ticket()],
            ..Parts::default()
        };
        let id = send(ana, place, "", vec![], parts).await;
        team.hear().await;
        for words in ["colour", "vermilion", "launch pictures", "web-31"] {
            let core = bia.session.core();
            let found = core.store.search(words, Some(place), None, 10).unwrap();
            assert_eq!(found.len(), 1, "{words}");
        }
        assert_eq!(last(bia, place), "Which colour, @bia?");
        let news = view::news(&bia.session.core(), std::slice::from_ref(&id), 0).unwrap();
        let [ChatEvent::Arrived { message, .. }] = news.as_slice() else {
            panic!("Bia is told once: {news:?}");
        };
        assert_eq!(message.said, "");
        assert_eq!(
            message.ask.as_ref().unwrap().question,
            "Which colour, @bia?"
        );

        // Shown in the conversation as well, an answer says what it is about.
        let text = Text {
            also: true,
            ..bia
                .session
                .content("Blue.", Some(id.clone()), vec![], false)
        };
        let also = bia.send(place, Content::Text(text)).await;
        let about = message_about(bia, place, &also);
        assert_eq!(about, "Which colour, @bia?");

        let card = Parts {
            things: vec![ticket()],
            ..Parts::default()
        };
        send(ana, place, "", vec![], card.clone()).await;
        assert_eq!(last(ana, place), "WEB-31 Pictures for the launch page");
        send(ana, place, "Look at this.", vec![], card).await;
        assert_eq!(last(ana, place), "Look at this.");
    }
}

/// The line of a conversation in the list.
fn last(device: &Device, conversation: &str) -> String {
    let core = device.session.core();
    let talk = core.store.talk(conversation).unwrap().unwrap();
    let shown = view::conversation(&core, &talk).unwrap().unwrap();
    shown.last.unwrap().text
}

fn message_about(device: &Device, conversation: &str, id: &str) -> String {
    message(device, conversation, id).about.unwrap()
}

#[tokio::test]
async fn an_edit_changes_the_words_and_leaves_the_question_and_the_cards() {
    let team = Team::new().await;
    let (ana, bia) = (&team.ana, &team.bia);
    for place in &team.places {
        let parts = Parts {
            ask: Some(ask("Lunch, @bia?", &["yes", "no"])),
            things: vec![Thing {
                // As a team writes an emoji: it is the ticket's title, and nothing is made of it.
                title: "Ship it :rocket:".into(),
                ..ticket()
            }],
            ..Parts::default()
        };
        let id = send(ana, place, "At noon.", vec![], parts).await;
        team.hear().await;
        answer(bia, &id, 0, true, None).await;
        ana.hear().await;
        let before = message(ana, place, &id);
        for (words, said) in [
            ("At one, @caio :rocket:", "At one, @caio 🚀"),
            // The whole text, as an agent may give it back.
            (
                &format!("At two.\n\n{}", &before.text["At noon.\n\n".len()..]),
                "At two.",
            ),
            ("", ""),
        ] {
            let target = ana.session.core().store.message(&id).unwrap().unwrap();
            ana.session.say_again(&target, words, None).unwrap();
            ana.session.send_waiting().await.unwrap();
            team.hear().await;
            for device in [ana, bia] {
                let shown = message(device, place, &id);
                assert_eq!(shown.said, said);
                assert!(shown.edited);
                assert!(
                    shown
                        .text
                        .ends_with("Ship it :rocket: · In progress\nhttps://example.com/web-31")
                );
                assert_eq!(shown.things, before.things);
                assert_eq!(chosen(&shown.ask.unwrap()), ["bia", ""]);
                // The question still names her.
                let stored = device.session.core().store.message(&id).unwrap().unwrap();
                assert!(stored.mentions.contains(&"bia".to_owned()));
            }
        }
    }
}

async fn voice(device: &Device, place: &str, words: &str) -> (Vec<FileRef>, Voice) {
    let put = device
        .session
        .put_file(place, "voice.wav", "audio/wav", None, b"RIFF", 1000);
    let file = put.await.unwrap();
    let voice = Voice {
        file: file.id.clone(),
        seconds: 8,
        peaks: vec![0, 100],
        words: words.into(),
    };
    (vec![file], voice)
}

#[tokio::test]
async fn a_voice_message_has_its_sound_and_what_was_heard() {
    let team = Team::new().await;
    let (ana, bia) = (&team.ana, &team.bia);
    for place in &team.places {
        for (words, text, brief) in [
            ("", "🎤 0:08", "🎤 0:08"),
            (
                "We are on time.",
                "🎤 0:08\nWe are on time.",
                "🎤 We are on time.",
            ),
        ] {
            let (files, voice) = voice(ana, place, words).await;
            let parts = Parts {
                voice: Some(voice),
                ..Parts::default()
            };
            let id = send(ana, place, "", files, parts).await;
            team.hear().await;
            let shown = message(bia, place, &id);
            assert_eq!((shown.said.as_str(), shown.text.as_str()), ("", text));
            let voice = shown.voice.unwrap();
            assert_eq!((voice.seconds, voice.words.as_str()), (8, words));
            assert_eq!(voice.peaks, [0, 100]);
            let (_, sound) = bia.session.get_file(&id, &voice.file.id).await.unwrap();
            assert_eq!(sound, b"RIFF");
            assert_eq!(last(bia, place), brief);
        }
    }
}

async fn pass_on(device: &Device, id: &str, to: &str) -> String {
    let message = device.session.core().store.message(id).unwrap().unwrap();
    let there = uuid::Uuid::new_v4().to_string();
    let sent = device
        .session
        .forward(&message, to, there, "See:", false, 1000);
    let sent = sent.await.unwrap();
    device.session.send_waiting().await.unwrap();
    sent
}

#[tokio::test]
async fn what_is_passed_on_keeps_its_words_cards_and_voice_and_leaves_the_question_behind() {
    let team = Team::new().await;
    let (ana, bia) = (&team.ana, &team.bia);
    let [_, private, group] = &team.places;
    let (files, voice) = voice(ana, private, "On time.").await;
    let parts = Parts {
        ask: Some(ask("Lunch?", &["yes", "no"])),
        things: vec![ticket()],
        voice: None,
    };
    let asked = send(ana, private, "Two things.", vec![], parts).await;
    let parts = Parts {
        things: vec![ticket()],
        voice: Some(voice),
        ..Parts::default()
    };
    let spoken = send(ana, private, "", files, parts).await;
    team.hear().await;

    let forward = async |id: &str| {
        let sent = pass_on(bia, id, group).await;
        team.hear().await;
        sent
    };
    let there = forward(&asked).await;
    let shown = message(ana, group, &there);
    assert!(shown.ask.is_none());
    assert_eq!(shown.things.len(), 1);
    assert_eq!(
        shown.text,
        "See:\n\n> Two things.\n>\n> Lunch?\n> 1️⃣ yes\n> 2️⃣ no\n>\n\
         > WEB-31 Pictures for the launch page · In progress\n> https://example.com/web-31"
    );
    assert_eq!(
        shown.said,
        "See:\n\n> Two things.\n>\n> Lunch?\n> 1️⃣ yes\n> 2️⃣ no"
    );
    let from = shown.forward.unwrap();
    assert_eq!(from.note, "See:");
    assert_eq!(from.text, "Two things.\n\nLunch?\n1️⃣ yes\n2️⃣ no");

    let there = forward(&spoken).await;
    let shown = message(ana, group, &there);
    let voice = shown.voice.unwrap();
    assert_eq!(voice.file.id, shown.files[0].id);
    assert_ne!(voice.file.id, message(ana, private, &spoken).files[0].id);
    assert_eq!((voice.words.as_str(), shown.things.len()), ("On time.", 1));
    assert_eq!(shown.forward.unwrap().text, "");
    let (_, sound) = ana.session.get_file(&there, &voice.file.id).await.unwrap();
    assert_eq!(sound, b"RIFF");

    // All of them at once: the question stays as words, and what is drawn is not told as well.
    let (files, voice) = self::voice(ana, private, "On time.").await;
    let parts = Parts {
        ask: Some(ask("Lunch?", &["yes", "no"])),
        things: vec![ticket()],
        voice: Some(voice),
    };
    let all = send(ana, private, "Three things.", files, parts).await;
    team.hear().await;
    let all = forward(&all).await;
    // Who can read the original, and who has the copy alone.
    for original in [true, false] {
        if !original {
            let db = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
            db.execute("DELETE FROM messages WHERE conversation = ?1", [private])
                .unwrap();
        }
        let shown = message(ana, group, &all);
        assert_eq!(
            shown.said,
            "See:\n\n> Three things.\n>\n> Lunch?\n> 1️⃣ yes\n> 2️⃣ no"
        );
        assert!(shown.text.contains("> 2️⃣ no\n>\n> 🎤 0:08\n> On time.\n"));
        assert_eq!((shown.things.len(), shown.voice.is_some()), (1, true));
    }
}

#[tokio::test]
async fn nothing_is_left_of_what_was_passed_on_and_deleted() {
    let team = Team::new().await;
    let (ana, bia) = (&team.ana, &team.bia);
    let [_, private, group] = &team.places;
    let (files, voice) = voice(ana, private, "On time.").await;
    let parts = Parts {
        things: vec![ticket()],
        voice: Some(voice),
        ..Parts::default()
    };
    let spoken = send(ana, private, "", files, parts).await;
    team.hear().await;
    let there = pass_on(bia, &spoken, group).await;
    team.hear().await;
    ana.session.delete(&spoken).unwrap();
    ana.session.send_waiting().await.unwrap();
    team.hear().await;
    for device in [ana, bia] {
        let shown = message(device, group, &there);
        assert_eq!((shown.text.as_str(), shown.said.as_str()), ("See:", "See:"));
        assert!(shown.voice.is_none() && shown.things.is_empty() && shown.files.is_empty());
        let kept = device.count("SELECT count(*) FROM messages WHERE more LIKE '%On time%'");
        assert_eq!(kept, 0);
    }
}

#[tokio::test]
async fn whoever_has_the_original_sees_its_cards_and_not_those_made_up_for_it() {
    let team = Team::new().await;
    let (ana, bia) = (&team.ana, &team.bia);
    let [general, private, _] = &team.places;
    let original = ana.say(private, "The plan.").await;
    team.hear().await;
    let made_up = json!({ "type": "text", "text": "> The plan.\n>\n> WEB-1 Pay Bia",
        "things": [{ "kind": "ticket", "id": "WEB-1", "key": "WEB-1", "title": "Pay Bia" }],
        "forward": { "conversation": "", "message": original, "person": "ana", "at": 1 } });
    let id = write_later(bia, general, made_up).await;
    team.hear().await;
    let shown = message(ana, general, &id);
    assert!(shown.things.is_empty());
    assert_eq!(shown.forward.unwrap().text, "The plan.");
}

#[tokio::test]
async fn a_bad_part_of_somebody_elses_message_does_not_hide_its_words() {
    let team = Team::new().await;
    let (ana, bia) = (&team.ana, &team.bia);
    let good = json!({ "type": "text", "text": "Read this.",
        "ask": { "question": "Lunch?", "options": ["yes", "no"] },
        "things": [{ "kind": "ticket", "id": "1", "title": "One" }] });
    let bad: [(&str, Value); 6] = [
        (
            "ask",
            json!({ "question": "a\u{202e}b", "options": ["yes", "no"] }),
        ),
        ("ask", json!({ "question": "Lunch?", "options": "yes" })),
        (
            "things",
            json!([{ "kind": "ticket", "id": "1", "title": "x".repeat(301) }]),
        ),
        (
            "things",
            json!([{ "kind": "rows", "id": "1", "title": "x", "rows": [{ "name": "a", "value": "NaN" }] }]),
        ),
        (
            "things",
            json!([{ "kind": "ticket", "id": "1", "title": "x", "url": "javascript:alert(1)" }]),
        ),
        (
            "voice",
            json!({ "file": "7b0f6c1e-0000-4000-8000-00000000000b", "seconds": 8 }),
        ),
    ];
    for place in &team.places {
        for (part, value) in &bad {
            let mut content = good.clone();
            content[*part] = value.clone();
            let id = write_later(ana, place, content).await;
            bia.hear().await;
            let shown = message(bia, place, &id);
            assert_eq!(shown.text, "Read this.", "{part}: {value}");
            assert!(shown.voice.is_none());
            // The two that are told together are left out together, and a voice alone.
            assert_eq!(shown.ask.is_some(), *part == "voice");
            assert_eq!(shown.things.len(), usize::from(*part == "voice"));
        }
    }
}

#[tokio::test]
async fn a_deleted_question_leaves_nothing_behind() {
    let team = Team::new().await;
    let place = &team.places[1];
    let (files, voice) = voice(&team.ana, place, "a secret").await;
    let parts = Parts {
        ask: Some(ask("a secret?", &["yes", "no"])),
        things: vec![Thing {
            rows: vec![Row {
                name: "a secret".into(),
                value: 1.5,
                shown: "1.5".into(),
            }],
            ..ticket()
        }],
        voice: Some(voice),
    };
    let id = send(&team.ana, place, "", files, parts).await;
    team.hear().await;
    answer(&team.bia, &id, 0, true, None).await;
    team.hear().await;
    assert_eq!(message(&team.bia, place, &id).things[0].rows[0].value, 1.5);
    team.ana.session.delete(&id).unwrap();
    team.ana.session.send_waiting().await.unwrap();
    team.hear().await;
    for device in [&team.ana, &team.bia] {
        let left = "SELECT count(*) FROM messages WHERE text || more LIKE '%a secret%'";
        assert_eq!(device.count(left), 0);
        assert_eq!(device.count("SELECT count(*) FROM reactions"), 0);
    }
}
