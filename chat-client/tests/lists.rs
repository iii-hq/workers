//! What a person makes of their list: starred ones, sections of their own, and the channels they find. And the links
//! that stand over a conversation, which are everybody's.

mod support;

use std::sync::Arc;

use iii_chat_client::browse::{ChannelView, channels};
use iii_chat_client::now_ms;
use iii_chat_client::personal::{Level, PREFS, SECTION, Section};
use iii_chat_client::sections::{Change, MAX_SECTIONS};
use iii_chat_client::unreads;
use iii_chat_client::view::{self, ConversationView};
use iii_chat_protocol::conversation::Op;
use iii_chat_protocol::entry::Bookmark;
use support::{Device, Hub, pair, people};

async fn send(device: &Device) {
    let soon = now_ms() + 2_000;
    device.session.personal().send(soon).await.unwrap();
}

async fn two_machines(hub: &Arc<Hub>) -> (Device, Device) {
    let (ana, _) = hub.person("ana").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    desktop.hear().await;
    (ana, desktop)
}

/// Both send what they have and hear the other.
async fn meet(one: &Device, other: &Device) {
    for _ in 0..2 {
        for device in [one, other] {
            send(device).await;
            device.hear().await;
        }
    }
}

async fn away(device: &Device) {
    device.disconnect();
}

async fn back(device: &Device) {
    device.connect();
    device.session.enter().await.unwrap();
    device.session.sync().await.unwrap();
}

async fn channel(device: &Device, name: &str, topic: &str) -> String {
    let made = device.session.create_channel(name, topic, false, &[]);
    made.await.unwrap()
}

fn listed(device: &Device) -> Vec<ConversationView> {
    view::conversations(&device.session.core()).unwrap()
}

fn seen(device: &Device, id: &str) -> ConversationView {
    let mut all = listed(device).into_iter().filter(|c| c.id == id);
    let found = all.next().unwrap();
    assert!(all.next().is_none(), "it is listed once");
    found
}

/// The name of the section a conversation stands in.
fn stands_in(device: &Device, id: &str) -> Option<String> {
    let section = seen(device, id).section?;
    let all = view::sections(&device.session.core()).unwrap();
    all.into_iter().find(|s| s.id == section).map(|s| s.name)
}

fn sections(device: &Device) -> Vec<String> {
    let all = view::sections(&device.session.core()).unwrap();
    all.into_iter().map(|s| s.name).collect()
}

fn make(device: &Device, name: &str, add: &[&str]) -> String {
    let change = Change {
        name: Some(name.into()),
        add: people(add),
        ..Change::default()
    };
    device.session.set_section(&change).unwrap().unwrap()
}

fn move_to(device: &Device, section: &str, conversation: &str) {
    let change = Change {
        section: Some(section.into()),
        add: people(&[conversation]),
        ..Change::default()
    };
    device.session.set_section(&change).unwrap();
}

fn code<T: std::fmt::Debug>(answer: iii_chat_protocol::Res<T>) -> String {
    answer.unwrap_err().code.clone()
}

#[tokio::test]
async fn two_machines_star_the_same_conversation_at_once() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let general = ana.general();
    ana.session.star(&general, true).unwrap();
    desktop.session.star(&general, true).unwrap();
    meet(&ana, &desktop).await;
    for device in [&ana, &desktop] {
        assert!(seen(device, &general).starred);
    }

    // One takes it away while the other is away and does nothing.
    away(&desktop).await;
    ana.session.star(&general, false).unwrap();
    send(&ana).await;
    assert!(seen(&desktop, &general).starred);
    back(&desktop).await;
    assert!(!seen(&desktop, &general).starred);

    // Away, it is changed all the same, and the other hears of it later.
    away(&desktop).await;
    desktop.session.star(&general, true).unwrap();
    assert!(seen(&desktop, &general).starred);
    back(&desktop).await;
    meet(&desktop, &ana).await;
    assert!(seen(&ana, &general).starred && seen(&desktop, &general).starred);
}

#[tokio::test]
async fn a_conversation_is_in_one_section_and_a_removed_one_gives_it_back() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let general = ana.general();
    let design = channel(&ana, "design", "").await;
    let work = make(&ana, "Work", &[&general]);
    let play = make(&ana, " Diversão\n", &[]);
    assert_eq!(sections(&ana), ["Work", "Diversão"]);
    move_to(&ana, &play, &design);
    move_to(&ana, &play, &general);
    // Twice is once.
    move_to(&ana, &play, &general);
    let inside: Section = {
        let core = ana.session.core();
        core.store
            .personal_as(&format!("{SECTION}{play}"))
            .unwrap()
            .unwrap()
    };
    assert_eq!(inside.conversations, [design.clone(), general.clone()]);
    meet(&ana, &desktop).await;
    for device in [&ana, &desktop] {
        assert_eq!(stands_in(device, &general).as_deref(), Some("Diversão"));
        assert_eq!(stands_in(device, &design).as_deref(), Some("Diversão"));
    }

    // Moved from where the starred ones stand, it is seen where it was put.
    ana.session.star(&general, true).unwrap();
    move_to(&ana, &work, &general);
    let shown = seen(&ana, &general);
    assert!(!shown.starred && shown.section == Some(work.clone()));

    let out = Change {
        take: people(&[&general]),
        ..Change::default()
    };
    assert_eq!(ana.session.set_section(&out).unwrap(), None);
    assert_eq!(stands_in(&ana, &general), None);
    assert_eq!(sections(&ana), ["Work", "Diversão"], "an empty one stays");

    ana.session.remove_section(&play).unwrap();
    meet(&ana, &desktop).await;
    for device in [&ana, &desktop] {
        assert_eq!(sections(device), ["Work"]);
        assert_eq!(stands_in(device, &design), None);
    }
}

#[tokio::test]
async fn sections_have_names_of_their_own_and_an_order() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let first = make(&ana, "Um", &[]);
    make(&ana, "Dois", &[]);
    let third = make(&ana, "Três", &[]);
    let change = |section: Option<&str>, name: Option<&str>, place: Option<usize>| {
        ana.session.set_section(&Change {
            section: section.map(str::to_owned),
            name: name.map(str::to_owned),
            place,
            ..Change::default()
        })
    };
    change(Some(&third), None, Some(0)).unwrap();
    assert_eq!(sections(&ana), ["Três", "Um", "Dois"]);
    change(Some(&third), None, Some(99)).unwrap();
    assert_eq!(sections(&ana), ["Um", "Dois", "Três"]);
    change(Some(&first), Some("Primeiro"), Some(1)).unwrap();
    assert_eq!(sections(&ana), ["Dois", "Primeiro", "Três"]);
    // Its own name in other letters is no other section's.
    change(Some(&first), Some("PRIMEIRO"), None).unwrap();

    for refused in [Some("dois"), Some(" \n "), None] {
        assert_eq!(code(change(None, refused, None)), "INVALID");
    }
    assert_eq!(code(change(Some("gone"), Some("Work"), None)), "NOT_FOUND");
    assert_eq!(sections(&ana), ["Dois", "PRIMEIRO", "Três"]);
    for n in 3..MAX_SECTIONS {
        make(&ana, &format!("n{n}"), &[]);
    }
    assert_eq!(code(change(None, Some("one more"), None)), "INVALID");
}

#[tokio::test]
async fn sections_changed_on_two_machines_at_once_lose_nothing_and_list_nothing_twice() {
    let hub = Hub::new();
    let (ana, desktop) = two_machines(&hub).await;
    let general = ana.general();
    let design = channel(&ana, "design", "").await;
    desktop.hear().await;
    let work = make(&ana, "Work", &[]);
    let play = make(&ana, "Play", &[]);
    meet(&ana, &desktop).await;

    // The same conversation into two of them.
    away(&desktop).await;
    move_to(&ana, &work, &general);
    move_to(&desktop, &play, &general);
    // And one that the other machine knows nothing of.
    let more = make(&desktop, "More", &[&design]);
    send(&ana).await;
    back(&desktop).await;
    meet(&desktop, &ana).await;
    for device in [&ana, &desktop] {
        assert_eq!(stands_in(device, &general).as_deref(), Some("Work"));
        assert_eq!(stands_in(device, &design).as_deref(), Some("More"));
        assert_eq!(sections(device), ["Work", "Play", "More"]);
    }
    // The next move takes it out of both.
    move_to(&ana, &more, &general);
    meet(&ana, &desktop).await;
    let inside = desktop
        .session
        .core()
        .store
        .personals_as::<Section>(SECTION)
        .unwrap();
    let holding = inside
        .values()
        .filter(|s| s.conversations.contains(&general));
    assert_eq!(holding.count(), 1);

    // One removes a section while the other puts something into it: the last one wins, and the row is somewhere.
    away(&desktop).await;
    ana.session.remove_section(&work).unwrap();
    move_to(&desktop, &work, &design);
    send(&ana).await;
    back(&desktop).await;
    meet(&desktop, &ana).await;
    assert_eq!(sections(&ana), sections(&desktop));
    assert_eq!(stands_in(&ana, &design), stands_in(&desktop, &design));
    assert_eq!(listed(&ana).len(), 2);
}

fn bookmark(title: &str, url: &str) -> Bookmark {
    Bookmark {
        title: title.into(),
        url: url.into(),
    }
}

#[tokio::test]
async fn bookmarks_are_everybodys_and_who_changes_an_old_list_is_told() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let plan = bookmark("Plano de lançamento", "https://example.com/plan");
    let board = bookmark("Board", "iii://kanban/1");
    let one = std::slice::from_ref(&plan);
    let set = |device: &Device, items: &[Bookmark], before: &[Bookmark]| {
        device.session.set_bookmarks(&general, items, Some(before))
    };
    let there = |device: &Device| device.session.bookmarks(&general).unwrap();

    set(&ana, one, &[]).unwrap().unwrap();
    // It is here before it is sent.
    assert_eq!(there(&ana), one);
    ana.session.send_waiting().await.unwrap();
    bia.hear().await;
    assert_eq!(there(&bia), one);
    assert_eq!(bia.unread(&general).0, 0, "it is no message");
    // The same again is nothing to send.
    let again = set(&ana, one, one);
    assert_eq!(again.unwrap(), None);

    // Both saw one link. Bia adds hers; Ana, who has not heard of it, takes hers away: the last wins.
    let both = [plan.clone(), board.clone()];
    set(&bia, &both, one).unwrap();
    bia.session.send_waiting().await.unwrap();
    set(&ana, &[], one).unwrap();
    ana.session.send_waiting().await.unwrap();
    ana.hear().await;
    bia.hear().await;
    assert!(there(&ana).is_empty() && there(&bia).is_empty());

    // Who heard of it meanwhile is told, and nothing of the other's is lost.
    set(&bia, std::slice::from_ref(&board), &[]).unwrap();
    bia.session.send_waiting().await.unwrap();
    ana.hear().await;
    let old = set(&ana, one, &[]);
    assert_eq!(code(old), "CHANGED_MEANWHILE");
    assert_eq!(there(&ana), std::slice::from_ref(&board));

    let bad = [
        vec![bookmark("Bad", "javascript:alert(1)")],
        vec![plan.clone(); 21],
    ];
    for items in bad {
        let refused = ana.session.set_bookmarks(&general, &items, None);
        assert_eq!(code(refused), "INVALID");
    }
    assert_eq!(there(&ana), [board]);
}

#[tokio::test]
async fn bookmarks_the_server_refuses_are_told_until_they_are_put_away() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let design = channel(&ana, "design", "").await;
    bia.hear().await;
    bia.session
        .change_conversation(&design, Op::Join)
        .await
        .unwrap();
    ana.hear().await;

    // Offline, it waits; the channel is archived meanwhile.
    away(&ana).await;
    let plan = [bookmark("", "https://example.com/plan")];
    ana.session.set_bookmarks(&design, &plan, None).unwrap();
    let there = |device: &Device| device.session.bookmarks(&design).unwrap();
    assert_eq!(there(&ana)[0].title, "example.com/plan");
    bia.session
        .change_conversation(&design, Op::Archive)
        .await
        .unwrap();
    back(&ana).await;
    ana.session.send_waiting().await.unwrap();
    assert!(there(&ana).is_empty() && there(&bia).is_empty());
    // Nobody waits for the answer any more: it says why, and has the link that was typed.
    let told = |device: &Device| {
        let shown = listed(device).into_iter().find(|c| c.id == design);
        shown.unwrap().bookmarks_refused
    };
    let refused = told(&ana).unwrap();
    assert_eq!(refused.links[0].url, plan[0].url);
    assert!(refused.reason.contains("archived"), "{}", refused.reason);
    assert_eq!(told(&bia), None);
    // The list as it is, set again, puts it away, though nothing can be written there.
    let same = ana.session.set_bookmarks(&design, &[], Some(&[]));
    assert_eq!((same.unwrap(), told(&ana)), (None, None));
    assert_eq!(ana.count("SELECT count(*) FROM outbox"), 0);

    // Who still waits for the answer has it, and only once.
    let old = channel(&ana, "old", "").await;
    bia.hear().await;
    for op in [Op::Join, Op::Archive] {
        bia.session.change_conversation(&old, op).await.unwrap();
    }
    let waits = ana.session.set_bookmarks(&old, &plan, None);
    let waits = waits.unwrap().unwrap();
    ana.session.send_waiting().await.unwrap();
    let refused = ana.session.bookmarks_refused(&waits).unwrap().unwrap();
    assert_eq!(refused.code, "NOT_ALLOWED");
    assert_eq!(ana.count("SELECT count(*) FROM outbox"), 0);
    assert!(ana.session.bookmarks_refused(&waits).unwrap().is_none());
}

fn names(found: &[ChannelView]) -> Vec<&str> {
    found.iter().map(|c| c.name.as_str()).collect()
}

#[tokio::test]
async fn the_channels_of_the_team_are_found_by_name_and_by_what_they_are_for() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let launch = channel(&ana, "lançamento", "Versão 1.4, semana a semana").await;
    channel(&ana, "design", "").await;
    let old = channel(&ana, "old-plans", "").await;
    ana.session
        .change_conversation(&old, Op::Archive)
        .await
        .unwrap();
    let hiring = ana.session.create_channel("hiring", "", true, &[]);
    hiring.await.unwrap();
    bia.hear().await;
    ana.say(&launch, "Bom dia").await;
    bia.hear().await;

    let find = |query: &str, limit: usize| {
        let core = bia.session.core();
        channels(&core, query, limit).unwrap()
    };
    // The one written in last comes first, the archived one at the end; the private one is not told.
    let (all, more) = find("", 100);
    assert_eq!(all[0].name, "lançamento");
    assert_eq!(all.last().unwrap().name, "old-plans");
    assert!(all.last().unwrap().archived);
    assert_eq!((all.len(), more), (4, false));
    let launch = &all[0];
    assert!(!launch.joined && launch.people == 1 && launch.at > 0);
    let general = all.iter().find(|c| c.name == "general").unwrap();
    assert!(general.joined && general.people == 2);

    assert_eq!(names(&find("LANCAMENTO", 100).0), ["lançamento"]);
    assert_eq!(names(&find("#lanç", 100).0), ["lançamento"]);
    assert_eq!(names(&find("semana versao", 100).0), ["lançamento"]);
    assert_eq!(names(&find("pay", 100).0), Vec::<&str>::new());
    let (few, more) = find("", 2);
    assert_eq!((few.len(), more), (2, true));
    let mine = ana.session.core();
    assert_eq!(names(&channels(&mine, "hir", 9).unwrap().0), ["hiring"]);
}

#[tokio::test]
async fn who_made_a_channel_is_told() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let design = channel(&ana, "design", "").await;
    bia.hear().await;
    let shown = seen(&bia, &design);
    assert_eq!(shown.created_by.name, "ana");
    assert!(shown.created_at > 0 && !shown.member);
}

#[tokio::test]
async fn the_list_says_what_a_conversation_without_a_level_does() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let usual = || view::usual_level(&ana.session.core()).unwrap();
    assert_eq!(usual(), Level::Mentions);
    let all = serde_json::json!({ "level": "all" });
    ana.session.personal().set(PREFS, Some(all)).unwrap();
    assert_eq!(usual(), Level::All);
}

#[tokio::test]
async fn joining_twice_at_once_is_joining_once() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let id = channel(&ana, "random", "").await;
    bia.hear().await;
    let (one, other) = tokio::join!(bia.session.join(&id), bia.session.join(&id));
    one.unwrap();
    other.unwrap();
    bia.session.join(&id).await.unwrap();
    let joined = |m: &iii_chat_client::store::Message| m.change == Some(Op::Join);
    assert_eq!(bia.messages(&id).iter().filter(|m| joined(m)).count(), 1);
}

#[tokio::test]
async fn who_is_named_in_a_muted_conversation_finds_that_among_the_unread() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    ana.session.mute(&general, true).await.unwrap();
    bia.say(&general, "just talk").await;
    ana.hear().await;
    let unread = || unreads::list(&ana.session.core(), None, 20).unwrap();
    assert_eq!((unread().messages, unread().conversations.len()), (0, 0));
    bia.say_in(&general, "@ana look", None, &["ana"]).await;
    ana.hear().await;
    let found = unread();
    assert_eq!((found.messages, found.conversations.len()), (1, 1));
    let one = &found.conversations[0];
    assert_eq!((one.messages[0].text.as_str(), one.more), ("@ana look", 0));
}
