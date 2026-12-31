//! What is done with a message: pinned, linked, passed on, and answered where everybody sees it.

mod support;

use iii_chat_client::activity::{self, Which};
use iii_chat_client::forward::quoted;
use iii_chat_client::store::Item;
use iii_chat_client::view::{self, ForwardView, MessageView};
use iii_chat_client::when::Clock;
use iii_chat_client::{now_ms, query, search};
use iii_chat_protocol::conversation::Op;
use iii_chat_protocol::entry::{Content, Forward, Preview, Text};
use serde_json::json;
use support::{Device, Hub, pair, people};

const MAX: u64 = 1024 * 1024;

fn shown(device: &Device, id: &str) -> MessageView {
    let core = device.session.core();
    let of = core.store.message(id).unwrap().map(|m| m.conversation);
    view::one(&core, &of.unwrap(), id).unwrap().unwrap()
}

/// An id as it stands in a link.
fn encoded(id: &str) -> String {
    id.replace('-', "%2D").replace('_', "%5F")
}

fn pin(target: &str, on: bool) -> Content {
    Content::Pin {
        target: target.into(),
        on,
    }
}

fn pins(device: &Device, conversation: &str) -> Vec<(String, String)> {
    let core = device.session.core();
    let pins = view::pins(&core, conversation, 100).unwrap();
    let by = |m: MessageView| (m.text, m.pinned.unwrap().display_name);
    pins.into_iter().map(by).collect()
}

fn pair_of(text: &str, by: &str) -> (String, String) {
    (text.into(), by.into())
}

/// An answer in a thread that stands in the conversation, too.
async fn answers(device: &Device, conversation: &str, root: &str, words: &str) -> String {
    let content = Content::Text(Text {
        text: words.into(),
        thread: Some(root.into()),
        also: true,
        ..Text::default()
    });
    device.send(conversation, content).await
}

/// How many answers of a thread this person did not read.
fn new_in(device: &Device, root: &str) -> u64 {
    let core = device.session.core();
    let replies = core.store.replies(root, &core.me).unwrap();
    replies.map_or(0, |r| r.unread)
}

async fn passes_on(device: &Device, message: &str, to: &str, note: &str) -> String {
    let message = device.session.core().store.message(message).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let sent = device
        .session
        .forward(&message.unwrap(), to, id, note, false, MAX)
        .await
        .unwrap();
    device.session.send_waiting().await.unwrap();
    sent
}

fn from(device: &Device, id: &str) -> ForwardView {
    shown(device, id).forward.unwrap()
}

#[tokio::test]
async fn pins_stay_when_who_pinned_them_goes_and_the_last_change_counts() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let with = people(&["bia"]);
    let made = ana.session.create_channel("launch", "", true, &with);
    let launch = made.await.unwrap();
    bia.hear().await;
    let first = ana.say(&launch, "first").await;
    let second = ana.say(&launch, "second").await;
    bia.hear().await;
    bia.send(&launch, pin(&first, true)).await;
    bia.send(&launch, pin(&second, true)).await;
    ana.hear().await;
    let both = [pair_of("second", "Bia"), pair_of("first", "Bia")];
    assert_eq!(pins(&ana, &launch), both);

    // Down and up again is a new pin, by who did it last, and it stands first.
    ana.send(&launch, pin(&first, false)).await;
    ana.send(&launch, pin(&first, true)).await;
    let now = [pair_of("first", "Ana"), pair_of("second", "Bia")];
    assert_eq!(pins(&ana, &launch), now);

    bia.hear().await;
    bia.session
        .change_conversation(&launch, Op::Leave)
        .await
        .unwrap();
    ana.hear().await;
    assert_eq!(pins(&ana, &launch), now);
    // Who left may not take it down.
    let gone = Item::Content {
        content: pin(&first, false),
    };
    assert!(bia.session.queue(&launch, gone).is_err());
}

#[tokio::test]
async fn two_machines_pin_at_once_and_agree() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    let general = ana.general();
    let one = ana.say(&general, "one").await;
    let two = ana.say(&general, "two").await;
    desktop.hear().await;

    // Both without a connection: each shows what it did.
    ana.disconnect();
    desktop.disconnect();
    let queue = |device: &Device, content| {
        device
            .session
            .queue(&general, Item::Content { content })
            .unwrap();
    };
    queue(&ana, pin(&one, true));
    queue(&ana, pin(&two, true));
    queue(&desktop, pin(&one, true));
    queue(&desktop, pin(&one, false));
    assert_eq!(pins(&ana, &general).len(), 2);
    assert!(pins(&desktop, &general).is_empty());
    for device in [&ana, &desktop] {
        device.connect();
        device.session.enter().await.unwrap();
    }
    ana.hear().await;
    for device in [&ana, &desktop] {
        assert_eq!(pins(device, &general), [pair_of("two", "Ana")]);
    }
}

#[tokio::test]
async fn an_answer_that_is_also_in_the_channel_is_read_once() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    bia.hear().await;
    let general = ana.general();
    let root = ana.say(&general, "when do we start?").await;
    bia.hear().await;

    let answer = answers(&bia, &general, &root, "at ten").await;
    ana.hear().await;
    desktop.hear().await;
    // It stands in both, and counts in both.
    assert_eq!(
        ana.said(&general),
        ["ana: when do we start?", "bia: at ten"]
    );
    let there = shown(&ana, &answer);
    assert_eq!(
        (there.also, there.about.as_deref()),
        (true, Some("when do we start?"))
    );
    let to = ana.session.core().link_to_message(&answer).unwrap();
    assert_eq!(to.thread, None, "it is found in the channel");
    for device in [&ana, &desktop] {
        assert_eq!((device.unread(&general).0, new_in(device, &root)), (1, 1));
    }
    // Read in the channel, it is read in the thread, on each machine.
    let seq = shown(&ana, &answer).seq;
    ana.session.mark_read(&general, seq).unwrap();
    ana.session.tell_read_marks().await.unwrap();
    desktop.hear().await;
    for device in [&ana, &desktop] {
        assert_eq!((device.unread(&general).0, new_in(device, &root)), (0, 0));
    }

    // The other way: read in the thread, it is read in the channel.
    answers(&bia, &general, &root, "or at eleven").await;
    ana.hear().await;
    desktop.hear().await;
    assert_eq!((ana.unread(&general).0, new_in(&ana, &root)), (1, 1));
    ana.session.mark_thread_read(&root).unwrap();
    ana.session.tell_read_marks().await.unwrap();
    desktop.hear().await;
    for device in [&ana, &desktop] {
        assert_eq!((device.unread(&general).0, new_in(device, &root)), (0, 0));
    }

    // What only the thread has stays new there, whatever is read in the channel around it.
    bia.say_in(&general, "only here", Some(&root), &[]).await;
    let last = answers(&bia, &general, &root, "everybody").await;
    ana.hear().await;
    assert_eq!((ana.unread(&general).0, new_in(&ana, &root)), (1, 2));
    ana.session
        .mark_read(&general, shown(&ana, &last).seq)
        .unwrap();
    assert_eq!((ana.unread(&general).0, new_in(&ana, &root)), (0, 1));
    // Unread from there on is unread in both again.
    ana.session.mark_read(&general, seq).unwrap();
    assert_eq!((ana.unread(&general).0, new_in(&ana, &root)), (1, 2));

    // Who answers in the thread has read what stands above, in the channel as well.
    ana.say_in(&general, "fine", Some(&root), &[]).await;
    assert_eq!((ana.unread(&general).0, new_in(&ana, &root)), (0, 0));
    // Taken back, it is in neither.
    bia.session.delete(&last).unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
    assert!(!ana.said(&general).contains(&"bia: everybody".to_owned()));
}

#[tokio::test]
async fn what_waits_to_be_sent_to_both_is_shown_in_both() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    let root = ana.say(&general, "a question").await;
    ana.disconnect();
    let item = |also| Item::Content {
        content: Content::Text(Text {
            text: "an answer".into(),
            thread: Some(root.clone()),
            also,
            ..Text::default()
        }),
    };
    ana.session.queue(&general, item(false)).unwrap();
    let also = ana.session.queue(&general, item(true)).unwrap();
    let core = ana.session.core();
    let page = core.store.page(&general, None, 50).unwrap();
    let page = view::page(&core, &general, page, true).unwrap();
    assert_eq!(page.last().unwrap().id, also);
    assert_eq!(page.iter().filter(|m| m.thread.is_some()).count(), 1);
    let root = core.store.message(&root).unwrap().unwrap();
    assert_eq!(view::thread(&core, &root).unwrap().1.len(), 2);
}

#[tokio::test]
async fn a_link_leads_to_who_can_read_it_and_tells_others_nothing() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let with = people(&["bia"]);
    let made = ana.session.create_channel("plans", "", false, &with);
    let plans = made.await.unwrap();
    let root = ana.say(&plans, "the plan").await;
    let answer = ana.say_in(&plans, "part two", Some(&root), &[]).await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let private = ana.say(&direct, "between us").await;
    for device in [&bia, &caio] {
        device.hear().await;
    }
    let link = |device: &Device, id: &str| device.session.core().link_to_message(id);

    let to = link(&bia, &answer).unwrap();
    assert_eq!(
        (to.title.as_str(), to.thread.as_ref()),
        ("#plans", Some(&root))
    );
    assert_eq!(to.person.unwrap().display_name, "Ana");
    // It has the ids, percent-encoded, and not a word.
    for id in [&answer, &root, &plans] {
        assert!(to.link.contains(&encoded(id)), "{}", to.link);
    }
    assert!(!to.link.contains("plans") && !to.link.contains("ana"));

    // The channel is called otherwise by now: the same link says the new name.
    let rename = Op::Rename {
        name: "roadmap".into(),
    };
    ana.session
        .change_conversation(&plans, rename)
        .await
        .unwrap();
    bia.hear().await;
    let renamed = link(&bia, &answer).unwrap();
    assert_eq!(
        (renamed.link, renamed.title.as_str()),
        (to.link, "#roadmap")
    );

    // Of a direct message, not even the id of the conversation, which says who is in it.
    let to = link(&bia, &private).unwrap();
    assert_eq!((to.title.as_str(), &to.conversation), ("Ana", &direct));
    assert!(!to.link.contains(&encoded(&direct)), "{}", to.link);
    let error = link(&caio, &private).unwrap_err();
    assert_eq!(error.message, "This message is not in your chat.");

    // Deleted, it leads nowhere; what has answers still stands there.
    for id in [&answer, &private] {
        ana.session.delete(id).unwrap();
    }
    ana.session.send_waiting().await.unwrap();
    assert!(link(&ana, &private).is_err() && link(&ana, &answer).is_err());
    ana.say_in(&plans, "part three", Some(&root), &[]).await;
    ana.session.delete(&root).unwrap();
    ana.session.send_waiting().await.unwrap();
    assert_eq!(link(&ana, &root).unwrap().title, "#roadmap");
}

#[tokio::test]
async fn a_message_is_passed_on_with_its_files_and_its_first_author() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    bia.hear().await;
    let general = ana.general();
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    bia.hear().await;
    let put = |name: &'static str, data: &'static [u8]| {
        bia.session
            .put_file(&direct, name, "image/png", Some((4, 3)), data, MAX)
    };
    let file = put("plan.png", b"the secret plan").await.unwrap();
    let picture = put("site.png", b"a small picture").await.unwrap();
    let content = Content::Text(Text {
        text: "@caio we can say yes\n\nto both".into(),
        files: vec![file.clone()],
        mentions: people(&["caio"]),
        previews: vec![Preview {
            url: "https://iii.dev".into(),
            title: "iii".into(),
            image: Some(picture.clone()),
            ..Preview::default()
        }],
        ..Text::default()
    });
    let first = bia.send(&direct, content).await;
    ana.hear().await;
    ana.session.mark_read(&direct, 1).unwrap();
    let unread = ana.unread(&direct);

    let there = passes_on(&ana, &first, &general, "Good news.").await;
    for device in [&bia, &caio] {
        device.hear().await;
    }
    // To whoever is not in it, it says who and when, and not where.
    let to_caio = from(&caio, &there);
    assert_eq!((to_caio.title, to_caio.can_open), (None, false));
    assert_eq!(to_caio.person.name, "bia");
    assert!(to_caio.conversation.is_empty());
    let words = "@caio we can say yes\n\nto both";
    assert_eq!(
        (to_caio.note.as_str(), to_caio.text.as_str()),
        ("Good news.", words)
    );
    assert_eq!(from(&bia, &there).title.as_deref(), Some("Ana"));
    let message = shown(&caio, &there);
    // One of a version that does not know of it reads the words, too.
    assert!(
        message.text.starts_with("Good news.\n\n> @caio we can"),
        "{}",
        message.text
    );
    // The words of another name nobody again.
    assert!(!message.mentions_me);

    // The files are others, with the same in them, and neither the old key nor the old id is given away.
    let core = |device: &Device, id: &str| {
        let message = device.session.core().store.message(id).unwrap();
        message.unwrap()
    };
    let new = core(&caio, &there);
    assert_eq!(
        (new.files[0].name.as_str(), new.files[0].width),
        ("plan.png", Some(4))
    );
    for (old, new) in [&file, &picture].into_iter().zip(new.all_files()) {
        assert_ne!(old.id, new.id);
        assert!(old.key.is_some() && new.key.is_none());
    }
    let (_, data) = caio
        .session
        .get_file(&there, &new.files[0].id)
        .await
        .unwrap();
    assert_eq!(data, b"the secret plan");
    let image = new.previews[0].image.as_ref().unwrap();
    let (_, data) = caio.session.get_file(&there, &image.id).await.unwrap();
    assert_eq!(data, b"a small picture");
    assert_eq!(ana.count("SELECT count(*) FROM uploads"), 0);
    // To pass something on is not to have read the place it goes to, nor the one it comes from.
    assert_eq!(ana.unread(&direct), unread);

    // Passed on again, it is still of who wrote it, and what was said about it stays behind.
    let with_dani = caio.session.open_direct(&people(&["ana"])).await.unwrap();
    let again = passes_on(&caio, &there, &with_dani, "").await;
    ana.hear().await;
    let twice = from(&ana, &again);
    assert_eq!(
        (twice.person.name.as_str(), twice.text.as_str()),
        ("bia", words)
    );
    assert_eq!((twice.note.as_str(), twice.can_open), ("", true));

    // Deleted, its words are nowhere shown, and it goes no further.
    bia.session.delete(&first).unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
    let gone = from(&ana, &there);
    assert!(gone.deleted && gone.text.is_empty() && !gone.can_open);
    let message = core(&ana, &there);
    let id = uuid::Uuid::new_v4().to_string();
    let passed = ana
        .session
        .forward(&message, &with_dani, id, "", false, MAX);
    assert_eq!(
        passed.await.unwrap_err().message,
        "The message was deleted."
    );
}

#[tokio::test]
async fn passing_on_from_an_open_channel_says_which_and_asks_nothing_twice() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let said = bia.say(&general, "the release is out").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    // Without the server it waits, as a message does.
    ana.disconnect();
    let message = ana.session.core().store.message(&said).unwrap().unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    for _ in 0..2 {
        let sent = ana
            .session
            .forward(&message, &direct, id.clone(), "", false, MAX);
        sent.await.unwrap();
    }
    ana.connect();
    ana.session.enter().await.unwrap();
    bia.hear().await;
    assert_eq!(
        bia.messages(&direct)
            .iter()
            .filter(|m| m.change.is_none())
            .count(),
        1
    );
    let there = from(&bia, &id);
    assert_eq!(
        (there.title.as_deref(), there.can_open),
        (Some("#general"), true)
    );
    assert_eq!((there.conversation, there.message), (general.clone(), said));

    // Where one cannot write, nothing is sent for it.
    let archived = ana
        .session
        .create_channel("old", "", false, &[])
        .await
        .unwrap();
    ana.session
        .change_conversation(&archived, Op::Archive)
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let sent = ana.session.forward(&message, &archived, id, "", false, MAX);
    assert_eq!(sent.await.unwrap_err().message, "This channel is archived.");
}

#[tokio::test]
async fn a_quote_is_short_and_leads_to_the_message() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    let id = ana.say(&general, "one\n\n@channel two").await;
    let long = ana.say(&general, &"line\n".repeat(40)).await;
    let quote = |id: &str| {
        let core = ana.session.core();
        let message = core.store.message(id).unwrap().unwrap();
        let link = core.link_to_message(id).unwrap().link;
        (quoted(&message, &link), link)
    };
    let (text, link) = quote(&id);
    assert_eq!(text, format!("> one\n>\n> @channel two\n{link}\n\n"));
    // It names nobody again.
    let named = view::mentions(&ana.session.core(), &format!("{text}@ana look"));
    assert_eq!(named, ["ana"]);
    // Nor does a name with a space cut it short.
    let named = view::mentions(&ana.session.core(), "@Ana, @anabel and x@ana.example");
    assert_eq!(named, ["ana"]);
    let (text, _) = quote(&long);
    assert_eq!(text.lines().filter(|l| l.starts_with('>')).count(), 12);
    // Of a message that passes another on: what this person said of it, for the rest is another's.
    let copy = passes_on(&ana, &id, &general, "Can someone take this?").await;
    assert!(quote(&copy).0.starts_with("> Can someone take this?\nhttp"));
    let bare = passes_on(&ana, &id, &general, "").await;
    assert!(quote(&bare).0.starts_with("> one\n>\n> @channel two\n"));
}

#[tokio::test]
async fn the_list_has_the_last_words_of_the_conversation_itself() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    let root = ana.say(&general, "Who is in?").await;
    ana.say_in(&general, "only in the thread", Some(&root), &[])
        .await;
    let last = || {
        let list = view::conversations(&ana.session.core()).unwrap();
        list[0].last.clone().unwrap().text
    };
    assert_eq!(last(), "Who is in?");
    answers(&ana, &general, &root, "for everybody").await;
    assert_eq!(last(), "for everybody");
}

#[tokio::test]
async fn a_day_is_found_by_its_time() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let general = ana.general();
    let mut said = Vec::new();
    for words in ["one", "two", "three"] {
        said.push(ana.say(&general, words).await);
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let core = ana.session.core();
    let two = core.store.message(&said[1]).unwrap().unwrap();
    let after = |at| {
        let seq = core.store.before(&general, at).unwrap();
        let found = core.store.page_after(&general, seq, 1).unwrap();
        found.first().map(|m| m.text.clone())
    };
    assert_eq!(after(two.at).as_deref(), Some("two"));
    assert_eq!(after(two.at + 1).as_deref(), Some("three"));
    assert_eq!(core.store.before(&general, 0).unwrap(), 0);
    assert_eq!(after(i64::MAX), None);
}

/// Whoever could read a message in its own place has nothing of it left once it is deleted: not in a list, not in a
/// search, not in what happened.
#[tokio::test]
async fn deleted_words_go_from_the_copies_too() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let general = ana.general();
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    bia.hear().await;
    let first = bia.say(&direct, "the salary is 9000").await;
    ana.hear().await;
    let copy = passes_on(&ana, &first, &general, "@bia look").await;
    for device in [&bia, &caio] {
        device.hear().await;
    }
    bia.session.delete(&first).unwrap();
    bia.session.send_waiting().await.unwrap();
    for device in [&ana, &caio] {
        device.hear().await;
    }
    let found = |device: &Device| {
        let core = device.session.core();
        let clock = Clock::new(now_ms(), "UTC", false).unwrap();
        let asked = search::understand(&core, query::parse("salary"), &clock).unwrap();
        let hits = search::messages(&core, asked, None, 10).unwrap();
        hits.hits.len()
    };
    let everything = |device: &Device| {
        let core = device.session.core();
        let lists = view::conversations(&core).unwrap();
        let happened = activity::list(&core, now_ms(), Which::All, None, 50).unwrap();
        let message = view::one(&core, &general, &copy).unwrap();
        serde_json::to_string(&json!([lists, happened, message])).unwrap()
    };
    for device in [&ana, &bia] {
        assert_eq!(found(device), 0, "{}", device.name);
        let all = everything(device);
        assert!(all.contains("look") && !all.contains("9000"), "{all}");
        assert!(shown(device, &copy).forward.unwrap().deleted);
    }
    // Who could not read it there reads what was passed on: that is another message, and of who sent it.
    assert_eq!(found(&caio), 1);
    assert!(everything(&caio).contains("9000"));

    // Whoever changes the note then has nothing of it to send, and a copy that comes later brings nothing.
    let mine = ana.session.core().store.message(&copy).unwrap().unwrap();
    ana.session.say_again(&mine, "never mind", None).unwrap();
    ana.session.send_waiting().await.unwrap();
    caio.hear().await;
    assert!(!everything(&caio).contains("9000"));
    let late = Content::Text(Text {
        text: "> the salary is 9000".into(),
        forward: Some(Forward {
            conversation: String::new(),
            message: first.clone(),
            person: "bia".into(),
            at: 1,
        }),
        ..Text::default()
    });
    ana.send(&general, late).await;
    bia.hear().await;
    assert_eq!((found(&ana), found(&bia), found(&caio)), (0, 0, 0));
}
