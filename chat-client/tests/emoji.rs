//! The emoji that the team added.

mod support;

use iii_chat_client::emoji;
use iii_chat_client::session::Note;
use iii_chat_client::view::EmojiView;
use iii_chat_protocol::api::Member;
use iii_chat_protocol::entry::Content;
use support::{Device, Hub};

/// The beginning of a picture that is this wide and tall.
fn picture(side: u8) -> Vec<u8> {
    let head = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    [&head[..], &[0, 0, 0, side, 0, 0, 0, side]].concat()
}

fn known(device: &Device) -> Vec<EmojiView> {
    emoji::list(&device.session.core()).unwrap()
}

fn names(device: &Device) -> Vec<String> {
    known(device).into_iter().map(|e| e.name).collect()
}

fn notes(device: &Device) -> Vec<Note> {
    let mut notes = device.notes.lock().unwrap();
    std::iter::from_fn(|| notes.try_recv().ok()).collect()
}

fn with_admin(admin: &str) -> Vec<Member> {
    let member = |name: &str| Member {
        name: name.into(),
        display_name: name.into(),
        active: true,
        admin: name == admin,
        ..Member::default()
        joined_at: None,
    };
    ["ana", "bia", "caio", "dani"].map(member).to_vec()
}

#[tokio::test]
async fn everyone_has_it_and_who_added_it_or_an_admin_takes_it_away() {
    let hub = Hub::new();
    hub.service.set_team(with_admin("caio")).unwrap();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    bia.hear().await;
    notes(&bia);
    ana.session
        .add_emoji(":ship_day:", &picture(128))
        .await
        .unwrap();
    bia.hear().await;
    // The pages read the emoji again, and no list.
    let told = notes(&bia);
    assert!(told.contains(&Note::Emoji) && !told.contains(&Note::Lists));

    let shown = known(&bia).pop().unwrap();
    assert_eq!(
        (shown.name.as_str(), shown.person.name.as_str()),
        ("ship_day", "ana")
    );
    assert_eq!((shown.file.width, shown.can_remove), (Some(128), false));
    let (file, data) = bia.session.get_file("", &shown.file.id).await.unwrap();
    assert_eq!((file.mime.as_str(), data), ("image/png", picture(128)));

    let taken = bia.session.add_emoji("ship_day", &picture(64)).await;
    assert_eq!(taken.unwrap_err().code, "NAME_TAKEN");
    // Of an emoji that everybody has, the name would mean two things.
    let usual = bia.session.add_emoji("tada", &picture(64)).await;
    assert_eq!(usual.unwrap_err().code, "NAME_TAKEN");
    let not_hers = bia.session.remove_emoji("ship_day").await;
    assert_eq!(not_hers.unwrap_err().code, "NOT_ALLOWED");

    // What names it is a message and a reaction like any other, before and after.
    let general = ana.general();
    let said = ana.say(&general, "today is :ship_day:").await;
    caio.hear().await;
    assert!(known(&caio)[0].can_remove && !known(&caio)[0].mine);
    caio.session.remove_emoji("ship_day").await.unwrap();
    for device in [&ana, &bia, &caio] {
        device.hear().await;
        assert!(names(device).is_empty());
        assert!(device.messages(&general).iter().any(|m| m.id == said));
    }
    let gone = bia.session.get_file("", &shown.file.id).await;
    assert_eq!(gone.unwrap_err().code, "NOT_FOUND");
    // Its name is free again.
    bia.session
        .add_emoji("ship_day", &picture(64))
        .await
        .unwrap();
    assert_eq!(names(&bia), ["ship_day"]);
}

#[tokio::test]
async fn what_is_none_is_refused_and_nothing_of_it_stays() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    for (name, data) in [
        ("Ship Day", picture(128)),
        ("", picture(128)),
        (&"a".repeat(33), picture(128)),
        ("page", b"<svg onload=\"alert(1)\"/>".to_vec()),
        ("large", [picture(128), vec![0; 256 * 1024]].concat()),
    ] {
        let refused = ana.session.add_emoji(name, &data).await;
        assert_eq!(refused.unwrap_err().code, "INVALID", "{name}");
    }

    // Bia has not heard yet that Ana took the name: the server says it.
    ana.session.add_emoji("party", &picture(128)).await.unwrap();
    let refused = bia.session.add_emoji("party", &picture(64)).await;
    assert_eq!(
        refused.unwrap_err().message,
        "There is an emoji :party: already."
    );
    assert!(bia.session.core().store.outbox().unwrap().is_empty());
    bia.hear().await;
    assert_eq!(known(&bia)[0].person.name, "ana");

    // Without the server it says so, and does not come by itself later.
    ana.disconnect();
    assert!(ana.session.add_emoji("later", &picture(64)).await.is_err());
    assert!(ana.session.remove_emoji("party").await.is_err());
    ana.connect();
    ana.session.enter().await.unwrap();
    assert_eq!(names(&ana), ["party"]);

    // A server of the first release takes none.
    ana.session.set_features(&[]).unwrap();
    let old = ana.session.add_emoji("other", &picture(64)).await;
    assert_eq!(old.unwrap_err().code, "SERVER_OLD");
}

#[tokio::test]
async fn a_name_becomes_the_emoji_in_what_is_sent_and_in_what_is_changed() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    ana.session
        .add_emoji("ship_day", &picture(64))
        .await
        .unwrap();
    let general = ana.general();
    let words = ana
        .session
        .content(":tada: `:tada:` :ship_day:", None, vec![], false);
    let id = ana.send(&general, Content::Text(words)).await;
    bia.hear().await;
    let text = |device: &Device| {
        let message = device.session.core().store.message(&id).unwrap();
        message.unwrap().text
    };
    assert_eq!(text(&bia), "🎉 `:tada:` :ship_day:");

    let mine = ana.session.core().store.message(&id).unwrap().unwrap();
    ana.session.say_again(&mine, "out :rocket:", None).unwrap();
    ana.session.send_waiting().await.unwrap();
    bia.hear().await;
    assert_eq!((text(&ana), text(&bia)), ("out 🚀".into(), "out 🚀".into()));
}
