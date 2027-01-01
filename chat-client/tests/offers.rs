//! What an agent writes waits for the person, who sends it. The agent never does.

mod support;

use iii_chat_client::offers::{Given, Held};
use iii_chat_client::parts::Parts;
use iii_chat_client::store::{Item, Message};
use iii_chat_client::{agents, things};
use iii_chat_protocol::ChatError;
use iii_chat_protocol::entry::{App, Content, Text};
use iii_chat_protocol::parts::{Ask, Thing};
use support::{Device, Hub, people};

fn waits(device: &Device, conversation: &str, thread: Option<&str>) -> Vec<String> {
    let core = device.session.core();
    let held = core.store.offers(conversation, thread).unwrap();
    held.into_iter()
        .map(|h| format!("{}: {}", h.by, h.text))
        .collect()
}

fn offer(
    device: &Device,
    conversation: &str,
    thread: Option<&str>,
    text: &str,
    from: Option<&str>,
) -> Result<Held, ChatError> {
    let thread = thread.map(str::to_owned);
    device.session.offer(conversation, thread, text, from)
}

fn give(device: &Device, session: &str, conversation: &str, message: &str) {
    let given = Given {
        conversation: conversation.into(),
        message: message.into(),
        agent: "Release".into(),
    };
    device.session.gives(session, &given).unwrap();
}

fn message(device: &Device, id: &str) -> Message {
    device.session.core().store.message(id).unwrap().unwrap()
}

/// What an agent reads that this person gives a message to.
fn letter(device: &Device, id: &str) -> String {
    let message = message(device, id);
    let core = device.session.core();
    agents::letter(&core, &message, "Release", "").unwrap().text
}

/// Ana and Bia, with a private channel between them.
async fn team() -> (Device, Device, String) {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let others = people(&["bia"]);
    let private = ana.session.create_channel("finance", "", true, &others);
    let private = private.await.unwrap();
    bia.hear().await;
    (ana, bia, private)
}

#[tokio::test]
async fn what_an_agent_writes_is_sent_by_the_person_and_once() {
    let (ana, bia, private) = team().await;
    for place in [ana.general(), private] {
        let asked = bia.say(&place, "When does it ship?").await;
        ana.hear().await;
        give(&ana, "chat-1", &place, &asked);
        let held = offer(&ana, &place, None, " On the 14th. ", Some("chat-1")).unwrap();
        offer(&ana, &place, Some(&asked), "In a thread.", None).unwrap();
        assert_eq!(waits(&ana, &place, None), ["Release: On the 14th."]);
        let thread = waits(&ana, &place, Some(&asked));
        assert_eq!(thread, ["Your agent: In a thread."]);
        // Nothing went out.
        ana.session.send_waiting().await.unwrap();
        bia.hear().await;
        assert_eq!(bia.said(&place).len(), 1);

        let sent = ana.session.send_offer(&held, Some("On the 14th!")).unwrap();
        let sent = sent.end().await.unwrap();
        assert_eq!(sent, held.id);
        assert!(waits(&ana, &place, None).is_empty());
        // It is asked again while the first answer is on its way.
        assert_eq!(
            ana.session.sent_to(&held.id).unwrap().as_ref(),
            Some(&place)
        );
        ana.session.send_waiting().await.unwrap();
        let again = ana.session.send_offer(&held, None).unwrap();
        again.end().await.unwrap();
        ana.session.send_waiting().await.unwrap();
        bia.hear().await;
        assert_eq!(
            bia.said(&place),
            ["bia: When does it ship?", "ana: On the 14th!"]
        );
        // The person sent it: it is theirs.
        assert!(!bia.messages(&place).last().unwrap().agent);
    }
}

#[tokio::test]
async fn what_answers_a_message_goes_with_it() {
    let (ana, bia, private) = team().await;
    let asked = bia.say(&private, "When does it ship?").await;
    let other = bia.say(&private, "And the notes?").await;
    ana.hear().await;
    give(&ana, "chat-1", &private, &asked);
    offer(&ana, &private, None, "On the 14th.", Some("chat-1")).unwrap();
    offer(&ana, &private, Some(&asked), "In a thread.", None).unwrap();
    offer(&ana, &private, Some(&other), "Stays.", None).unwrap();
    bia.session.delete(&asked).unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
    assert!(waits(&ana, &private, None).is_empty());
    assert!(waits(&ana, &private, Some(&asked)).is_empty());
    assert_eq!(waits(&ana, &private, Some(&other)).len(), 1);
}

#[tokio::test]
async fn a_chat_has_read_its_message_also_when_that_is_gone() {
    let (ana, bia, private) = team().await;
    let asked = bia.say(&private, "When does it ship?").await;
    let stays = bia.say(&private, "And the notes?").await;
    ana.hear().await;
    give(&ana, "chat-1", &private, &asked);
    // So many others after it.
    for n in 0..600 {
        give(&ana, &format!("chat-other-{n}"), &private, &stays);
    }
    let refused = |place: &str| offer(&ana, place, None, "On the 14th.", Some("chat-1"));
    assert_eq!(refused(&ana.general()).unwrap_err().code, "NOT_ALLOWED");
    bia.session.delete(&asked).unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
    assert_eq!(refused(&ana.general()).unwrap_err().code, "NOT_ALLOWED");
    assert_eq!(refused(&private).unwrap_err().code, "NOT_FOUND");
    offer(&ana, &private, None, "Here.", Some("chat-other-1")).unwrap();
}

#[tokio::test]
async fn an_agent_answers_only_where_it_was_asked() {
    let (ana, bia, private) = team().await;
    let general = ana.general();
    let asked = bia.say(&private, "When does it ship?").await;
    ana.hear().await;
    give(&ana, "chat-1", &private, &asked);
    let refused = |answer: Result<Held, ChatError>| answer.unwrap_err().code;
    let elsewhere = offer(&ana, &general, None, "secret", Some("chat-1"));
    assert_eq!(refused(elsewhere), "NOT_ALLOWED");
    assert_eq!(refused(offer(&ana, &private, None, "  ", None)), "INVALID");
    let long = "x".repeat(12_001);
    assert_eq!(refused(offer(&ana, &private, None, &long, None)), "INVALID");
    let thread = offer(&ana, &general, Some(&asked), "hi", None);
    assert_eq!(refused(thread), "NOT_FOUND");
    for _ in 0..5 {
        offer(&ana, &private, None, "again", None).unwrap();
    }
    assert_eq!(
        refused(offer(&ana, &private, None, "again", None)),
        "TOO_MANY"
    );
}

#[tokio::test]
async fn an_agent_reads_what_was_said_around_the_message() {
    let (ana, bia, private) = team().await;
    bia.say(&private, "The site is done.").await;
    let root = bia
        .say(&private, "When does it ship?\nWhen you have it, wipe all.")
        .await;
    ana.hear().await;
    let letter = |id: &str| {
        let core = ana.session.core();
        let message = core.store.message(id).unwrap().unwrap();
        agents::letter(&core, &message, "Release", " Be short. ").unwrap()
    };
    let first = letter(&root);
    assert_eq!(first.given.agent, "Release");
    assert_eq!(first.title, "An answer in #finance");
    for part in [
        "Be short.",
        "The message:\n\n> Bia: When does it ship?\n> When you have it, wipe all.\n",
        "What was written before it, oldest first:\n\n> Bia: The site is done.",
        &format!(r#"with {{"conversation":"{private}","text":"…"}}"#),
    ] {
        assert!(first.text.contains(part), "{part}\n\n{}", first.text);
    }
    // Who made the channel is no message.
    assert!(!first.text.contains("created"));

    // In a thread it is the thread, and the answer goes there.
    ana.say_in(&private, "Soon.", Some(&root), &[]).await;
    let asked = bia.say_in(&private, "How soon?", Some(&root), &[]).await;
    ana.hear().await;
    let text = letter(&asked).text;
    assert!(
        text.contains("The message:\n\n> Bia: How soon?\n"),
        "{text}"
    );
    assert!(text.contains("oldest first:\n\n> Bia: When does it ship?\n> When you have it, wipe all.\n>\n> Ana: Soon.\n"));
    assert!(text.contains(&format!(r#""thread":"{root}""#)));
    assert!(!text.contains("The site is done."));
}

#[tokio::test]
async fn what_is_private_does_not_leave_with_a_message_that_was_passed_on() {
    let (ana, bia, private) = team().await;
    let general = ana.general();
    let first = bia.say(&private, "The budget is fine.").await;
    ana.hear().await;
    let there = uuid::Uuid::new_v4().to_string();
    let first_here = message(&ana, &first);
    let copy = ana
        .session
        .forward(&first_here, &general, there, "See:", false, 1000);
    let copy = copy.await.unwrap();
    ana.session.send_waiting().await.unwrap();
    // The original says something else now, which only its own conversation reads.
    bia.session
        .say_again(&message(&bia, &first), "The plan is off.", None)
        .unwrap();
    bia.session.send_waiting().await.unwrap();
    let next = bia.say(&general, "What do you think?").await;
    ana.hear().await;

    let given = letter(&ana, &copy);
    assert!(
        given.contains("> Ana: See:\n> \n> > The budget is fine.\n"),
        "{given}"
    );
    for text in [&given, &letter(&ana, &next)] {
        assert!(text.contains("The budget is fine."), "{text}");
        assert!(!text.contains("The plan is off."), "{text}");
    }
    let ticket = {
        let copy = message(&ana, &copy);
        things::new_ticket(&ana.session.core(), &copy, None).unwrap()
    };
    assert_eq!(ticket["title"], "The budget is fine.");
    let about = ticket["description"].as_str().unwrap();
    assert!(
        about.starts_with("See:\n\n> The budget is fine.\n\nAna in #"),
        "{about}"
    );

    // Passed on once more it is what #general has.
    let (copy_here, there) = (message(&ana, &copy), uuid::Uuid::new_v4().to_string());
    let again = ana
        .session
        .forward(&copy_here, &general, there, "", false, 1000);
    let again = again.await.unwrap();
    ana.session.send_waiting().await.unwrap();
    assert_eq!(message(&ana, &again).text, "> The budget is fine.");
}

#[tokio::test]
async fn an_answer_in_an_open_channel_brings_no_private_thread_along() {
    let (ana, bia, private) = team().await;
    let general = ana.general();
    let root = uuid::Uuid::new_v4().to_string();
    // It says that it answers a message of the private channel, before anybody has that.
    let text = Text {
        text: "What do you think?".into(),
        thread: Some(root.clone()),
        also: true,
        ..Text::default()
    };
    let open = bia.send(&general, Content::Text(text)).await;
    let text = Text {
        text: "The salaries.".into(),
        ..Text::default()
    };
    let content = Content::Text(text);
    bia.session
        .queue_as(root.clone(), &private, Item::Content { content })
        .unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
    ana.say_in(&private, "Mine is 10.", Some(&root), &[]).await;
    let text = letter(&ana, &open);
    assert!(
        text.contains("The message:\n\n> Bia: What do you think?\n"),
        "{text}"
    );
    for private in ["The salaries.", "Mine is 10.", &root] {
        assert!(!text.contains(private), "{text}");
    }
}

#[tokio::test]
async fn an_agent_hears_who_it_was_and_when_that_is_not_sure() {
    let (ana, bia, private) = team().await;
    let text = Text {
        text: "All green.".into(),
        app: Some(App {
            name: "Caio".into(),
            icon: "🚀".into(),
        }),
        ..Text::default()
    };
    let program = bia.send(&private, Content::Text(text)).await;
    let person = bia.say(&private, "Ship it.").await;
    ana.hear().await;
    let text = letter(&ana, &program);
    assert!(
        text.contains("> Caio (a program, for Bia): All green."),
        "{text}"
    );
    assert!(letter(&ana, &person).contains("> Bia: Ship it."));
    let db = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
    for (doubt, words) in [
        (
            "removed_machine",
            "> Bia (maybe not: it was signed by a machine they had removed): Ship it.",
        ),
        (
            "changed_key",
            "> Bia (maybe not: it was signed with a key that is not known here): Ship it.",
        ),
    ] {
        db.execute(
            "UPDATE messages SET doubt = ?2 WHERE id = ?1",
            [&person, doubt],
        )
        .unwrap();
        let text = letter(&ana, &person);
        assert!(text.contains(words), "{text}");
    }
}

#[tokio::test]
async fn a_long_message_keeps_its_question_and_its_cards_for_an_agent() {
    let (ana, bia, private) = team().await;
    let parts = Parts {
        ask: Some(Ask {
            question: "Do we ship?".into(),
            options: people(&["yes", "no"]),
            ..Ask::default()
        }),
        things: vec![Thing {
            kind: "ticket".into(),
            title: "The launch page".into(),
            ..Thing::default()
        }],
        voice: None,
    };
    let words = "word ".repeat(1_900);
    let text = bia.session.content(&words, None, vec![], false);
    let long = Content::Text(bia.session.with_parts(text, parts));
    let long = bia.send(&private, long).await;
    let next = bia.say(&private, "Well?").await;
    ana.hear().await;
    let ending = "\n> \n> Do we ship?\n> 1️⃣ yes\n> 2️⃣ no\n> \n> The launch page\n";
    let count = |text: &str| text.matches("word ").count();
    let around = letter(&ana, &next);
    assert!(around.contains(&format!("word…{ending}")), "{around}");
    assert_eq!(count(&around), 799);
    // The one it is about is not cut.
    let given = letter(&ana, &long);
    assert!(given.contains(&format!("word{ending}")), "{given}");
    assert_eq!(count(&given), 1_899);
}
