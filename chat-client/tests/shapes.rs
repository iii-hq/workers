//! What a message and a conversation have beside words: pins, bookmarks, previews, where it was passed on from.

mod support;

use iii_chat_client::store::Item;
use iii_chat_client::view::{self, ConversationView, MessageView};
use iii_chat_protocol::entry::{App, Bookmark, Content, FileRef, Forward, Preview, Text};
use support::{Device, Hub, people};

fn message(device: &Device, conversation: &str, id: &str) -> MessageView {
    let core = device.session.core();
    view::one(&core, conversation, id).unwrap().unwrap()
}

fn conversation(device: &Device, id: &str) -> ConversationView {
    let core = device.session.core();
    let talk = core.store.talk(id).unwrap().unwrap();
    view::conversation(&core, &talk).unwrap().unwrap()
}

fn pin(target: &str, on: bool) -> Content {
    Content::Pin {
        target: target.into(),
        on,
    }
}

fn bookmarks(titles: &[&str]) -> Content {
    let items = titles.iter().map(|title| Bookmark {
        title: title.to_string(),
        url: "https://iii.dev".into(),
    });
    Content::Bookmarks {
        items: items.collect(),
    }
}

#[tokio::test]
async fn a_pin_and_the_bookmarks_are_everybodys_and_the_last_one_counts() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    for id in [&general, &direct] {
        let first = ana.say(id, "read this first").await;
        bia.hear().await;
        let before = (bia.unread(id), bia.messages(id).len());
        ana.send(id, pin(&first, true)).await;
        ana.send(id, bookmarks(&["Plan", "Design"])).await;
        bia.hear().await;
        let by = |device: &Device| message(device, id, &first).pinned.map(|p| p.name);
        assert_eq!(by(&bia).as_deref(), Some("ana"));
        // It is no message.
        assert_eq!((bia.unread(id), bia.messages(id).len()), before);
        let shown = conversation(&bia, id);
        assert_eq!((shown.pins, shown.bookmarks.len()), (1, 2));

        bia.send(id, pin(&first, false)).await;
        bia.send(id, bookmarks(&["Design"])).await;
        ana.hear().await;
        assert_eq!(by(&ana), None);
        let shown = conversation(&ana, id);
        assert_eq!((shown.pins, shown.bookmarks.len()), (0, 1));
        bia.send(id, pin(&first, true)).await;
        ana.hear().await;
        assert_eq!(by(&ana).as_deref(), Some("bia"));

        // Without the server it is so here at once, and says nothing of the message.
        ana.disconnect();
        let away = |content| {
            ana.session.queue(id, Item::Content { content }).unwrap();
        };
        away(pin(&first, false));
        away(bookmarks(&[]));
        let mine = message(&ana, id, &first);
        assert!(mine.pinned.is_none() && mine.sending.is_none());
        let shown = conversation(&ana, id);
        assert_eq!((shown.pins, shown.bookmarks.len()), (0, 0));
        ana.connect();
        ana.session.enter().await.unwrap();
        bia.hear().await;
        assert_eq!(conversation(&bia, id).pins, 0);

        // What is deleted is not pinned any more.
        ana.send(id, pin(&first, true)).await;
        ana.session.delete(&first).unwrap();
        ana.session.send_waiting().await.unwrap();
        bia.hear().await;
        assert_eq!(conversation(&bia, id).pins, 0);
    }
    // Nor is there anything to pin where it is not.
    let there = ana.say(&direct, "in private").await;
    ana.send(&general, pin(&there, true)).await;
    assert_eq!(conversation(&ana, &general).pins, 0);
    assert!(message(&ana, &direct, &there).pinned.is_none());
}

#[tokio::test]
async fn the_teams_emoji_are_in_the_channel_everyone_is_in() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let max = 1024 * 1024;
    let file = ana
        .session
        .put_file(&general, "party.png", "image/png", None, b"a picture", max)
        .await
        .unwrap();
    let emoji = |file: Option<&FileRef>| Content::Emoji {
        name: "party".into(),
        file: file.cloned(),
    };
    ana.send(&general, emoji(Some(&file))).await;
    let elsewhere = Item::Content {
        content: emoji(Some(&file)),
    };
    assert!(ana.session.queue(&direct, elsewhere).is_err());
    bia.hear().await;
    let known = |device: &Device| device.session.core().store.emoji().unwrap();
    let (name, picture, by) = known(&bia).pop().unwrap();
    assert_eq!((name.as_str(), by.as_str()), ("party", "ana"));
    let data = bia.session.fetch(&general, &picture).await.unwrap();
    assert_eq!(data, b"a picture");
    ana.send(&general, emoji(None)).await;
    bia.hear().await;
    assert!(known(&bia).is_empty());
}

#[tokio::test]
async fn a_message_brings_more_than_words() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let general = ana.general();
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let said = ana.say(&direct, "it is done").await;
    let max = 1024 * 1024;
    let image = ana
        .session
        .put_file(&general, "page.png", "image/png", None, b"a picture", max)
        .await
        .unwrap();
    let preview = |title: &str, image: Option<&FileRef>| Preview {
        url: "https://iii.dev".into(),
        title: title.into(),
        image: image.cloned(),
        ..Preview::default()
    };
    let content = Content::Text(Text {
        text: "it is done https://iii.dev".into(),
        me: true,
        previews: vec![preview("iii", Some(&image))],
        // Out of a private conversation it does not say which: that id tells who is in it to whoever tries the names.
        forward: Some(Forward {
            conversation: String::new(),
            message: said.clone(),
            person: "caio".into(),
            at: 7,
        }),
        app: Some(App {
            name: "Deploys".into(),
            icon: "🚀".into(),
        }),
        ..Text::default()
    });
    let id = ana.send(&general, content).await;
    bia.hear().await;
    caio.hear().await;
    let shown = message(&bia, &general, &id);
    assert!(shown.me && !shown.also);
    assert_eq!(shown.app.unwrap().name, "Deploys");
    let from = shown.forward.unwrap();
    assert_eq!((from.title.as_deref(), from.can_open), (Some("Ana"), true));
    // Bia has the original, so another name on it does not hold.
    assert_eq!(
        (from.conversation, from.person.name.as_str()),
        (direct, "ana")
    );
    // Caio is not in the conversation it comes from, and is told no more than what the message says.
    let from = message(&caio, &general, &id).forward.unwrap();
    assert_eq!((from.title, from.can_open, from.at), (None, false, 7));
    assert!(from.conversation.is_empty());

    let picture = shown.previews[0].image.as_ref().unwrap().id.clone();
    let (_, data) = bia.session.get_file(&id, &picture).await.unwrap();
    assert_eq!(data, b"a picture");

    // To take a preview away is not to edit what was written.
    let edit = |text: &str, previews: Option<Vec<Preview>>| Content::Edit {
        target: id.clone(),
        text: text.into(),
        mentions: vec![],
        previews,
    };
    ana.send(&general, edit("it is done https://iii.dev", Some(vec![])))
        .await;
    bia.hear().await;
    let shown = message(&bia, &general, &id);
    assert!(shown.previews.is_empty() && !shown.edited);
    let back = Some(vec![preview("iii", Some(&image))]);
    ana.send(&general, edit("it is done https://iii.dev", back))
        .await;
    ana.send(&general, edit("it was done", None)).await;
    bia.hear().await;
    let shown = message(&bia, &general, &id);
    assert_eq!((shown.previews.len(), shown.edited), (1, true));

    // With the message goes its picture, here and on the server.
    let path = bia.session.core().store.file_path(&picture).unwrap();
    bia.session.get_file(&id, &picture).await.unwrap();
    assert!(path.exists());
    ana.session.delete(&id).unwrap();
    ana.session.send_waiting().await.unwrap();
    bia.hear().await;
    assert!(!path.exists());
    assert!(caio.session.fetch(&general, &image).await.is_err());
}
