//! What an agent writes waits for the person, who sends it. The agent never does.

mod support;

use iii_chat_client::agents;
use iii_chat_client::offers::{Given, Held};
use iii_chat_protocol::ChatError;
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
