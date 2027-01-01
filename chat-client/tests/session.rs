//! What people do in the chat, with the real server.

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_chat_client::session::{Fut, Note, Remote, Session, Stage, offline, text};
use iii_chat_client::store::Item;
use iii_chat_client::view;
use iii_chat_protocol::api::{FILE_DROP, STATE};
use iii_chat_protocol::conversation::{Kind, Op};
use iii_chat_protocol::entry::Content;
use iii_chat_protocol::keys::MachineKeys;
use iii_chat_protocol::{ChatError, Res, codes};
use serde_json::Value;
use support::{Device, Hub, Line, pair, people};

#[tokio::test]
async fn whoever_comes_first_finds_general_and_the_others_are_in_it() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    assert_eq!(general, bia.general());
    ana.say(&general, "Bom dia!").await;
    bia.hear().await;
    assert_eq!(bia.said(&general), ["ana: Bom dia!"]);
    assert_eq!(bia.unread(&general), (1, 0));
    // Two people who arrive together end in one channel.
    let general = bia.session.conversation(&general).unwrap();
    assert_eq!(general.members.len(), 2);
}

#[tokio::test]
async fn a_direct_message_opens_on_every_machine_of_both_and_nowhere_else() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "o segredo da empresa").await;

    // A machine that arrives later reads what was said before it.
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    for device in [&ana, &desktop, &bia, &caio] {
        device.hear().await;
    }
    assert_eq!(bia.said(&direct), ["ana: o segredo da empresa"]);
    assert_eq!(desktop.said(&direct), ["ana: o segredo da empresa"]);
    bia.say(&direct, "entendido").await;
    desktop.say(&direct, "do desktop").await;
    for device in [&ana, &desktop, &bia, &caio] {
        device.hear().await;
        if device.name != "caio" {
            assert_eq!(
                device.said(&direct),
                [
                    "ana: o segredo da empresa",
                    "bia: entendido",
                    "ana: do desktop"
                ]
            );
        }
    }
    assert!(caio.session.conversation(&direct).is_err());
    for words in ["o segredo da empresa", "entendido", "do desktop"] {
        assert!(!hub.holds(words), "the server can read: {words}");
    }
    let general = ana.general();
    ana.say(&general, "isto todos leem").await;
    assert!(hub.holds("isto todos leem"), "the search of the disk works");
    // Both opened it: it is one conversation.
    assert_eq!(
        bia.session.open_direct(&people(&["ana"])).await.unwrap(),
        direct
    );
}

#[tokio::test]
async fn a_machine_is_not_let_in_with_another_code() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let other = hub.device("ana", "other");
    assert_eq!(other.session.enter().await.unwrap(), Stage::NewMachine);
    ana.hear().await;
    let id = ana.session.core().asks[0].machine.id.clone();
    let error = ana.session.approve(&id, "AAAA-AAAA").await.unwrap_err();
    assert_eq!(error.code, "WRONG_CODE");
    assert_eq!(other.session.enter().await.unwrap(), Stage::NewMachine);
    ana.session.dismiss(&id).await.unwrap();
    assert!(ana.session.core().asks.is_empty());
    // It hears so, and can neither ask again nor start over as Ana.
    assert_eq!(other.session.enter().await.unwrap(), Stage::Refused);
    let error = other.session.create(true).await.unwrap_err();
    assert_eq!(error.code, "MACHINE_REFUSED");
}

#[tokio::test]
async fn a_new_machine_reads_the_open_channels_until_it_is_let_in() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let general = ana.general();
    ana.hear().await;
    ana.say(&general, "bom dia").await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "só para você").await;
    bia.hear().await;
    bia.say(&general, "oi, @ana").await;

    let new = hub.device("ana", "new");
    assert_eq!(new.session.enter().await.unwrap(), Stage::NewMachine);
    assert_eq!(new.said(&general), ["ana: bom dia", "bia: oi, @ana"]);
    assert_eq!(new.session.locked(), Some(1));
    // Not even with whom.
    assert!(new.session.conversation(&direct).is_err());
    assert_eq!(new.session.core().store.talks().unwrap().len(), 1);
    assert_eq!(new.session.since(), i64::MAX, "it makes no notification");

    // What comes meanwhile is heard as it comes, and only what everybody reads.
    new.line.heard.lock().unwrap().clear();
    bia.say(&direct, "segredo").await;
    assert!(new.line.heard.lock().unwrap().is_empty());
    bia.say(&general, "mais uma").await;
    let events = std::mem::take(&mut *new.line.heard.lock().unwrap());
    assert_eq!(events.len(), 1);
    assert!(new.session.hear(events[0].clone()).unwrap());
    assert_eq!(new.said(&general).len(), 3);
    let words = text("eu", None, vec![], vec![], false);
    let refused = new
        .session
        .queue(&general, Item::Content { content: words });
    assert_eq!(refused.unwrap_err().code, "NOT_READY");
    let shown = |device: &Device| view::conversations(&device.session.core()).unwrap();
    let blocked = shown(&new)[0].blocked.clone();
    assert!(blocked.unwrap().contains("Let this machine in"));

    pair(&new, &ana).await;
    assert!(shown(&new).iter().all(|c| c.blocked.is_none()));
    assert_eq!(new.session.locked(), None);
    assert_eq!(new.said(&direct), ["ana: só para você", "bia: segredo"]);
    assert_eq!(new.said(&general).len(), 3);
    new.say(&general, "daqui também").await;
    assert_eq!(new.said(&general).len(), 4);
}

/// Something happens once, just before the machine reads the state.
struct Before<F> {
    line: Arc<Line>,
    once: Mutex<Option<F>>,
}

impl<F: Future<Output = ()> + Send> Remote for Before<F> {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        Box::pin(async move {
            let first = (function_id == STATE).then(|| self.once.lock().unwrap().take());
            if let Some(first) = first.flatten() {
                first.await;
            }
            self.line.call(function_id, payload).await
        })
    }

    fn prove<'a>(&'a self, keys: &'a MachineKeys) -> Fut<'a, Res<()>> {
        self.line.prove(keys)
    }
}

fn before(device: &Device, what: impl Future<Output = ()> + Send + 'static) {
    device.session.set_remote(Some(Arc::new(Before {
        line: device.line.clone(),
        once: Mutex::new(Some(what)),
    })));
}

async fn lets_in(session: Arc<Session>) {
    session.sync().await.unwrap();
    let (id, code) = {
        let core = session.core();
        let machine = &core.asks[0].machine;
        let code = codes::pairing(&core.own().unwrap().genesis, machine);
        (machine.id.clone(), code)
    };
    session.approve(&id, &code).await.unwrap();
}

#[tokio::test]
async fn a_machine_that_is_let_in_while_it_looks_opens_everything() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "segredo").await;
    let new = hub.device("ana", "new");
    new.session.enter().await.unwrap();
    // The look knows the version that let it in, and nothing newer comes to make it read the keys.
    before(&new, lets_in(ana.session.clone()));
    assert_eq!(new.session.enter().await.unwrap(), Stage::NewMachine);
    assert_eq!(new.session.enter().await.unwrap(), Stage::Ready);
    let shown = view::conversations(&new.session.core()).unwrap();
    assert!(shown.iter().all(|c| c.blocked.is_none()));
    assert_eq!(new.said(&direct), ["ana: segredo"]);
}

#[tokio::test]
async fn the_code_shows_while_there_is_much_to_read() {
    let hub = Hub::new();
    let (_ana, _) = hub.person("ana").await;
    let new = hub.device("ana", "new");
    let go = Arc::new(tokio::sync::Notify::new());
    let (wait, read) = (go.clone(), Arc::new(AtomicBool::new(false)));
    before(&new, async move { wait.notified().await });
    let (session, done) = (new.session.clone(), read.clone());
    let entering = tokio::spawn(async move {
        session.enter().await.unwrap();
        done.store(true, Ordering::SeqCst);
    });
    for _ in 0..100 {
        if new.session.stage() == Stage::NewMachine {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(new.session.pairing_code().is_some());
    assert!(!read.load(Ordering::SeqCst), "it still reads");
    go.notify_one();
    entering.await.unwrap();
    assert_eq!(new.session.locked(), Some(0));
}

#[tokio::test]
async fn a_machine_that_was_taken_out_or_turned_away_does_not_look_in_as_a_new_one() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let old = hub.device("ana", "old");
    pair(&old, &ana).await;
    let general = ana.general();
    ana.hear().await;
    let id = old.session.core().keys.id();
    ana.session.remove_machine(&id).await.unwrap();
    ana.say(&general, "depois").await;
    old.disconnect();
    // The same place on the team, with keys that nobody saw.
    let seed = MachineKeys::generate().to_text().to_string();
    let again = Device::start(&hub, "ana", old.folder.join("again"), seed, false);
    let line = Line {
        hub: hub.clone(),
        name: "ana".into(),
        machine: Default::default(),
        door: old.line.door.clone(),
        heard: Default::default(),
    };
    again.session.set_remote(Some(Arc::new(line)));
    assert_eq!(again.session.enter().await.unwrap(), Stage::NewMachine);
    assert_eq!(again.session.locked(), None);
    assert!(again.session.core().store.talks().unwrap().is_empty());

    let stranger = hub.device("ana", "stranger");
    assert_eq!(stranger.session.enter().await.unwrap(), Stage::NewMachine);
    assert_eq!(stranger.said(&general), ["ana: depois"]);
    let id = stranger.session.core().keys.id();
    ana.hear().await;
    ana.session.dismiss(&id).await.unwrap();
    assert_eq!(stranger.session.enter().await.unwrap(), Stage::Refused);
    let kept = stranger.session.core().store.talks().unwrap();
    assert!(kept.is_empty(), "what it read is gone");
}

fn machines_told(device: &Device) -> Vec<(String, bool)> {
    let mut notes = device.notes.lock().unwrap();
    std::iter::from_fn(|| notes.try_recv().ok())
        .filter_map(|note| match note {
            Note::Machine { name, waiting } => Some((name, waiting)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_machine_that_asks_or_came_in_from_elsewhere_is_told_once() {
    let hub = Hub::new();
    let (ana, code) = hub.person("ana").await;
    assert!(machines_told(&ana).is_empty());
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.session.sync().await.unwrap();
    let asked = ("ana's machine".to_string(), true);
    assert_eq!(machines_told(&ana), [asked]);
    assert!(machines_told(&desktop).is_empty());
    assert!(ana.session.core().new_machines().unwrap().is_empty());

    // With the recovery code nobody was asked: both machines say so until the person has seen the list.
    let third = hub.device("ana", "third");
    third.session.enter().await.unwrap();
    third.session.recover(&code).await.unwrap();
    for device in [&ana, &desktop] {
        device.hear().await;
        device.session.sync().await.unwrap();
        let told = machines_told(device);
        let came_in = ("ana's machine".to_string(), false);
        assert_eq!(told, [came_in]);
        assert_eq!(device.session.core().new_machines().unwrap().len(), 1);
        device.session.machines_seen().unwrap();
        assert!(device.session.core().new_machines().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_removed_machine_reads_nothing_new_and_forgets_what_it_had() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let lost = hub.device("ana", "lost");
    pair(&lost, &ana).await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "antes").await;
    for device in [&lost, &bia] {
        device.hear().await;
        assert_eq!(device.said(&direct), ["ana: antes"]);
    }
    let id = lost.session.core().keys.id();
    ana.session.remove_machine(&id).await.unwrap();
    bia.hear().await;
    bia.say(&direct, "depois").await;
    ana.hear().await;
    assert_eq!(ana.said(&direct), ["ana: antes", "bia: depois"]);
    // The new key was not given to it, whatever it still holds.
    let newest = bia.session.core().keys_of(&direct).last().unwrap().epoch;
    assert_eq!(newest, 2);
    assert_eq!(
        lost.session.core().keys_of(&direct).last().unwrap().epoch,
        1
    );
    assert_eq!(
        lost.session.sync().await.unwrap_err().code,
        "MACHINE_NOT_IN_USE"
    );
    assert_eq!(lost.session.enter().await.unwrap(), Stage::Removed);
    assert!(lost.said(&direct).is_empty());
}

#[tokio::test]
async fn the_recovery_code_brings_everything_back_until_a_newer_one() {
    let hub = Hub::new();
    let (ana, code) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    assert_eq!(
        ana.session.code_not_kept().unwrap(),
        (true, Some(code.clone()))
    );
    // The code is not on the disk: after a restart only the doubt is left, until the person makes another.
    let ana = ana.restart(true);
    ana.session.enter().await.unwrap();
    assert_eq!(ana.session.code_not_kept().unwrap(), (true, None));
    ana.session.code_kept().unwrap();
    assert_eq!(ana.session.code_not_kept().unwrap(), (false, None));
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "guardado").await;
    ana.disconnect();

    let new = hub.device("ana", "new");
    assert_eq!(new.session.enter().await.unwrap(), Stage::NewMachine);
    let wrong = new.session.recover(&codes::recovery()).await.unwrap_err();
    assert_eq!(wrong.code, "WRONG_CODE");
    // As a person types it: lower case, without the dashes.
    let typed = code.to_lowercase().replace('-', " ");
    new.session.recover(&typed).await.unwrap();
    assert_eq!(new.session.stage(), Stage::Ready);
    assert_eq!(new.said(&direct), ["ana: guardado"]);

    let newer = new.session.renew_recovery().await.unwrap();
    bia.hear().await;
    bia.say(&direct, "mais tarde").await;
    let third = hub.device("ana", "third");
    third.session.enter().await.unwrap();
    let old = third.session.recover(&code).await.unwrap_err();
    assert_eq!(old.code, "WRONG_CODE");
    third.session.recover(&newer).await.unwrap();
    assert_eq!(third.said(&direct), ["ana: guardado", "bia: mais tarde"]);
}

#[tokio::test]
async fn who_starts_over_is_checked_before_anything_private_is_said() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "antigo").await;
    bia.hear().await;
    let before = ana.session.core().safety("bia").unwrap();
    assert_eq!(before, bia.session.core().safety("ana").unwrap());

    let new = hub.device("bia", "new");
    assert_eq!(new.session.enter().await.unwrap(), Stage::NewMachine);
    new.session.create(true).await.unwrap();
    assert_eq!(new.session.stage(), Stage::Ready);
    new.hear().await;
    assert!(
        new.session.core().asks.is_empty(),
        "it asked before and is in"
    );
    ana.hear().await;
    assert!(ana.session.core().people["bia"].changed);
    let id = ana.say(&direct, "é você mesma?").await;
    assert!(ana.error_of(&id).unwrap().contains("security key changed"));
    // Open channels go on.
    let general = ana.general();
    let open = ana.say(&general, "bia, confere os números comigo").await;
    assert_eq!(ana.error_of(&open), None);

    assert_ne!(before, ana.session.core().safety("bia").unwrap());
    ana.session.core().trust("bia").unwrap();
    ana.session.retry(&id).unwrap();
    ana.session.send_waiting().await.unwrap();
    assert_eq!(ana.error_of(&id), None);
    new.hear().await;
    assert_eq!(new.said(&direct), ["ana: é você mesma?"]);
    let locked = new.session.core().store.locked(&direct).unwrap();
    assert_eq!(locked, 1, "the old one stays closed");

    // The machine of before is told, and comes in when the person says it was them.
    assert_eq!(bia.session.enter().await.unwrap(), Stage::StartedOver);
    bia.session.accept_start_over().await.unwrap();
    assert_eq!(bia.session.stage(), Stage::NewMachine);
}

#[tokio::test]
async fn what_is_written_without_a_connection_leaves_in_order_once_there_is_one() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let ana = ana.restart(false);
    assert_eq!(
        ana.session.stage(),
        Stage::Ready,
        "it opens without the server"
    );
    for words in ["um", "dois", "três"] {
        let content = text(words, None, vec![], vec![], false);
        ana.session
            .queue(&direct, Item::Content { content })
            .unwrap();
    }
    assert_eq!(ana.session.core().display_name("bia"), "Bia");
    let error = ana.session.send_waiting().await.unwrap_err();
    assert_eq!(error.code, offline().code);
    let ana = ana.restart(true);
    ana.session.enter().await.unwrap();
    ana.session.sync().await.unwrap();
    bia.hear().await;
    let said = ["ana: um", "ana: dois", "ana: três"];
    assert_eq!(bia.said(&direct), said);
    assert_eq!(ana.said(&direct), said);
    assert!(ana.session.core().store.outbox().unwrap().is_empty());
}

#[tokio::test]
async fn threads_edits_reactions_and_what_counts_as_unread() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    let all = [&ana, &bia, &caio];
    for device in all {
        device.hear().await;
    }
    let general = ana.general();
    let root = ana
        .say_in(&general, "Quem revisa, @bia?", None, &["bia"])
        .await;
    for device in all {
        device.hear().await;
    }
    assert_eq!(bia.unread(&general), (1, 1));
    assert_eq!(caio.unread(&general), (1, 0));
    assert_eq!(ana.unread(&general), (0, 0));
    let seq = bia.messages(&general).last().unwrap().seq;
    for device in [&bia, &caio] {
        device.session.mark_read(&general, seq).unwrap();
        device.session.sync().await.unwrap();
        assert_eq!(device.unread(&general), (0, 0));
    }
    let reply = bia
        .say_in(&general, "Eu reviso agora!", Some(&root), &[])
        .await;
    for device in all {
        device.hear().await;
    }
    // A reply is news for who is in the thread, and reading the conversation does not read it.
    let unread = |device: &Device| {
        let core = device.session.core();
        let replies = core.store.replies(&root, &device.name).unwrap().unwrap();
        (replies.count, replies.unread)
    };
    let threads = |device: &Device| {
        let core = device.session.core();
        core.store.threads(&device.name, 10).unwrap().len()
    };
    for device in all {
        assert_eq!(device.unread(&general), (0, 0));
    }
    let last = ana.messages(&general).last().unwrap().clone();
    assert_eq!(last.id, root);
    ana.session.mark_read(&general, last.seq + 1).unwrap();
    assert_eq!((unread(&ana), threads(&ana)), ((1, 1), 1));
    assert_eq!((unread(&bia), threads(&bia)), ((1, 0), 1));
    assert_eq!((unread(&caio), threads(&caio)), ((1, 0), 0));
    assert_eq!(
        ana.session.core().store.thread(&root).unwrap()[0].text,
        "Eu reviso agora!"
    );
    // Whoever answers in a thread did not read the channel by that.
    let news = caio.say(&general, "Outra coisa").await;
    ana.hear().await;
    assert_eq!(ana.unread(&general), (1, 0));
    ana.say_in(&general, "Valeu", Some(&root), &[]).await;
    assert_eq!((ana.unread(&general), unread(&ana)), ((1, 0), (2, 0)));
    ana.session.mark_read(&general, last.seq + 9).unwrap();
    bia.hear().await;
    assert_eq!(unread(&bia), (2, 1));
    let phone = hub.device("bia", "phone");
    pair(&phone, &bia).await;
    assert_eq!(unread(&phone), (2, 1));
    assert!(bia.session.mark_thread_read(&root).unwrap());
    assert!(!bia.session.mark_thread_read(&root).unwrap());
    bia.session.tell_read_marks().await.unwrap();
    phone.hear().await;
    assert_eq!((unread(&bia), unread(&phone)), ((2, 0), (2, 0)));
    caio.session.delete(&news).unwrap();
    caio.session.send_waiting().await.unwrap();
    let thanks = ana.session.core().store.thread(&root).unwrap()[1]
        .id
        .clone();
    ana.session.delete(&thanks).unwrap();
    ana.session.send_waiting().await.unwrap();

    let react = |on| Content::React {
        target: root.clone(),
        emoji: "🎉".into(),
        on,
    };
    bia.send(&general, react(true)).await;
    caio.send(&general, react(true)).await;
    caio.send(&general, react(false)).await;
    let edit = Content::Edit {
        target: root.clone(),
        text: "Quem revisa o PR, @bia?".into(),
        mentions: people(&["bia"]),
        previews: None,
    };
    ana.send(&general, edit).await;
    let edit = Content::Edit {
        target: reply.clone(),
        text: "Eu reviso hoje à tarde".into(),
        mentions: vec![],
        previews: None,
    };
    bia.send(&general, edit).await;
    assert!(hub.holds("Eu reviso agora") && hub.holds("Eu reviso hoje"));
    bia.session.delete(&reply).unwrap();
    bia.session.send_waiting().await.unwrap();
    for device in all {
        device.hear().await;
        let core = device.session.core();
        let message = core.store.message(&root).unwrap().unwrap();
        assert_eq!(message.text, "Quem revisa o PR, @bia?");
        assert!(message.edited.is_some());
        let reactions = core.store.reactions(&root).unwrap();
        assert_eq!(reactions, [("🎉".to_string(), people(&["bia"]))]);
        assert!(core.store.thread(&root).unwrap().is_empty());
    }
    assert!(
        !hub.holds("Eu reviso"),
        "a deleted message leaves the server too"
    );
    // Another's message can not be edited.
    let edit = Content::Edit {
        target: root.clone(),
        text: "mudei".into(),
        mentions: vec![],
        previews: None,
    };
    caio.send(&general, edit).await;
    ana.hear().await;
    assert_eq!(
        ana.messages(&general).last().unwrap().text,
        "Quem revisa o PR, @bia?"
    );
    // A machine that comes later sees the same.
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    assert_eq!(desktop.said(&general), ana.said(&general));
    assert_eq!(desktop.unread(&general), ana.unread(&general));
}

#[tokio::test]
async fn asking_twice_with_the_same_id_sends_once() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let id = "7b0f3a52-6f0c-4a52-9f0e-1d2c3b4a5968";
    let queue = |device: &Device, id: &str| {
        let content = text("uma vez", None, vec![], vec![], false);
        let item = Item::Content { content };
        device.session.queue_as(id.into(), &general, item)
    };
    for _ in 0..2 {
        assert_eq!(queue(&ana, id).unwrap(), id);
    }
    ana.session.send_waiting().await.unwrap();
    assert_eq!(queue(&ana, id).unwrap(), id);
    ana.session.send_waiting().await.unwrap();
    assert_eq!(ana.said(&general), ["ana: uma vez"]);
    assert_eq!(queue(&ana, "../x").unwrap_err().code, "INVALID");
    // Another person's id is not taken for one's own: the server refuses the second.
    bia.hear().await;
    let _ = queue(&bia, id);
    let _ = bia.session.send_waiting().await;
    ana.hear().await;
    assert_eq!(ana.said(&general), ["ana: uma vez"]);
}

#[tokio::test]
async fn a_private_channel_opens_its_past_to_who_comes_and_its_future_not_to_who_goes() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let id = ana
        .session
        .create_channel("Finanças", "Só nós", true, &people(&["bia"]))
        .await
        .unwrap();
    let channel = ana.session.conversation(&id).unwrap();
    assert_eq!(
        (channel.kind, channel.name.as_str()),
        (Kind::Private, "finanças")
    );
    ana.say(&id, "o orçamento").await;
    bia.hear().await;
    ana.session
        .add_people(&id, &people(&["caio"]))
        .await
        .unwrap();
    caio.hear().await;
    assert_eq!(caio.said(&id), ["ana: o orçamento"]);
    let remove = Op::Remove {
        person: "bia".into(),
    };
    ana.session.change_conversation(&id, remove).await.unwrap();
    ana.say(&id, "sem a bia").await;
    for device in [&bia, &caio] {
        device.hear().await;
    }
    assert_eq!(caio.said(&id), ["ana: o orçamento", "ana: sem a bia"]);
    assert!(bia.session.conversation(&id).is_err());
    assert_eq!(bia.said(&id), ["ana: o orçamento"]);
    assert!(!hub.holds("o orçamento") && !hub.holds("sem a bia"));
    // Somebody who never opened the chat has no key to give it to.
    let error = ana.session.add_people(&id, &people(&["dani"])).await;
    assert_eq!(error.unwrap_err().code, "NOT_IN_CHAT");
}

#[tokio::test]
async fn a_file_arrives_whole_and_is_closed_on_the_server() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let data: Vec<u8> = b"contrato confidencial "
        .iter()
        .copied()
        .cycle()
        .take(1_000_000)
        .collect();
    let max = 2 * 1024 * 1024;
    let put = ana.session.put_file(
        &direct,
        "../contrato.pdf",
        "application/pdf",
        None,
        &data,
        max,
    );
    let file = put.await.unwrap();
    assert_eq!(file.name, "contrato.pdf");
    let files = ana
        .session
        .uploaded(&direct, std::slice::from_ref(&file.id))
        .unwrap();
    let id = ana
        .send(&direct, text("", None, files, vec![], false))
        .await;
    bia.hear().await;
    let (got, bytes) = bia.session.get_file(&id, &file.id).await.unwrap();
    assert_eq!((got.name.as_str(), bytes == data), ("contrato.pdf", true));
    assert!(!hub.holds("contrato confidencial"));
    // Again without the server.
    bia.disconnect();
    assert!(bia.session.get_file(&id, &file.id).await.is_ok());
    let big = vec![1; max as usize + 1];
    let put = ana.session.put_file(&direct, "a", "b", None, &big, max);
    assert_eq!(put.await.unwrap_err().code, "FILE_TOO_LARGE");
}

#[tokio::test]
async fn search_finds_words_without_accents_and_not_what_was_deleted() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "A reunião de orçamento é amanhã").await;
    let gone = ana.say(&direct, "orçamento antigo").await;
    ana.session.delete(&gone).unwrap();
    ana.session.send_waiting().await.unwrap();
    bia.hear().await;
    bia.disconnect();
    let found = |query: &str| {
        let core = bia.session.core();
        core.store.search(query, None, None, 10).unwrap().len()
    };
    assert_eq!(found("orcamento reuniao"), 1);
    assert_eq!(found("orçam"), 1, "a word that is only begun");
    assert_eq!(found("antigo"), 0);
    assert_eq!(found("\"' * ("), 0);
}

#[tokio::test]
async fn a_read_on_one_machine_is_read_on_the_other() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    let general = ana.general();
    bia.say(&general, "novidade").await;
    for device in [&ana, &desktop] {
        device.hear().await;
        assert_eq!(device.unread(&general), (1, 0));
    }
    let seq = ana.messages(&general).last().unwrap().seq;
    ana.session.mark_read(&general, seq).unwrap();
    ana.session.tell_read_marks().await.unwrap();
    desktop.hear().await;
    assert_eq!(desktop.unread(&general), (0, 0));
    // Unread again, to come back to it later.
    desktop.session.mark_read(&general, seq - 1).unwrap();
    desktop.session.tell_read_marks().await.unwrap();
    ana.hear().await;
    assert_eq!(ana.unread(&general), (1, 0));
    let notes = &mut *ana.notes.lock().unwrap();
    let mut arrived = 0;
    while let Ok(note) = notes.try_recv() {
        arrived += usize::from(matches!(note, Note::Arrived { .. }));
    }
    assert!(arrived >= 1);
}

#[tokio::test]
async fn a_machine_that_goes_is_taken_out_by_another_one() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "antes").await;
    desktop.hear().await;

    // It only says so. The laptop, which stays, makes the next key, and the desktop never has it.
    desktop.session.say_it_goes().await.unwrap();
    let names = |device: &Device| {
        let core = device.session.core();
        let (machines, _) = iii_chat_client::view::machines(&core).unwrap();
        machines.iter().filter(|m| !m.recovery).count()
    };
    assert_eq!(names(&ana), 2);
    ana.hear().await;
    assert_eq!(names(&ana), 1);
    bia.hear().await;
    bia.say(&direct, "depois").await;
    ana.hear().await;
    assert_eq!(ana.said(&direct), ["ana: antes", "bia: depois"]);
    assert_eq!(desktop.session.enter().await.unwrap(), Stage::Removed);
    assert!(desktop.said(&direct).is_empty());
}

#[tokio::test]
async fn without_the_server_a_restarted_machine_still_knows_everybody() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "oi").await;

    let ana = ana.restart(false);
    assert_eq!(ana.session.stage(), Stage::Ready);
    let (machines, waiting) = {
        let core = ana.session.core();
        let people = iii_chat_client::view::people(&core);
        let here = |name: &str| people.iter().any(|p| p.name == name && p.in_chat);
        assert!(here("ana") && here("bia") && !here("caio"));
        iii_chat_client::view::machines(&core).unwrap()
    };
    assert_eq!((machines.len(), waiting.len()), (2, 0));
    assert_eq!(ana.said(&direct), ["ana: oi"]);

    // What waits can be taken back, and the rest goes out.
    let queue = |words: &str| {
        let content = text(words, None, vec![], vec![], false);
        ana.session
            .queue(&direct, Item::Content { content })
            .unwrap()
    };
    let wrong = queue("engano");
    queue("certo");
    ana.session.discard(&wrong).unwrap();
    assert_eq!(ana.session.discard(&wrong).unwrap_err().code, "NOT_FOUND");
    ana.connect();
    ana.session.enter().await.unwrap();
    assert_eq!(ana.said(&direct), ["ana: oi", "ana: certo"]);
}

/// A connection to a server that does not know how to take a file away.
struct Older(Arc<Line>);

impl Remote for Older {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        Box::pin(async move {
            if function_id == FILE_DROP {
                let what = format!("{function_id} is not a function for members.");
                return Err(ChatError::new("NOT_ALLOWED", what));
            }
            self.0.call(function_id, payload).await
        })
    }

    fn prove<'a>(&'a self, keys: &'a MachineKeys) -> Fut<'a, Res<()>> {
        self.0.prove(keys)
    }
}

#[tokio::test]
async fn a_file_that_is_not_sent_is_nowhere_any_more() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let general = ana.general();
    let put = async |place: &str| {
        let put = ana.session.put_file(place, "a", "a/b", None, b"abc", 10);
        put.await.unwrap()
    };
    let there = || hub.service.counts().unwrap().3;
    let here = || std::fs::read_dir(ana.folder.join("files")).unwrap().count() as u64;
    let known = || ana.count("SELECT count(*) FROM uploads");
    for place in [&general, &direct] {
        let file = put(place).await;
        assert_eq!((there(), here(), known()), (1, 1, 1));
        // Again, as when the answer was lost.
        for _ in 0..2 {
            ana.session.drop_file(&file.id).await.unwrap();
        }
        assert_eq!((there(), here(), known()), (0, 0, 0));
    }

    // One that a message has, or that waits to go out with one.
    let refused = async |id: &str| ana.session.drop_file(id).await.unwrap_err().code;
    let file = put(&direct).await;
    let sent = file.id.clone();
    ana.send(&direct, text("", None, vec![file], vec![], false))
        .await;
    assert_eq!(refused(&sent).await, "FILE_IN_USE");
    let file = put(&direct).await;
    let waits = file.id.clone();
    let content = text("", None, vec![file], vec![], false);
    ana.session
        .queue(&direct, Item::Content { content })
        .unwrap();
    assert_eq!(refused(&waits).await, "FILE_IN_USE");
    ana.session.send_waiting().await.unwrap();
    assert_eq!((there(), here()), (2, 2));

    // The server is away: it goes from there later. So does what was forgotten a week ago, and nothing else.
    let (away, old, new) = (
        put(&direct).await.id,
        put(&direct).await.id,
        put(&direct).await.id,
    );
    ana.disconnect();
    ana.session.drop_file(&away).await.unwrap();
    assert_eq!((there(), here()), (5, 4));
    ana.connect();
    ana.session.enter().await.unwrap();
    let db = rusqlite::Connection::open(ana.folder.join("chat.db")).unwrap();
    let week = 7 * 24 * 60 * 60 * 1000 + 1;
    db.execute(
        "UPDATE uploads SET at = at - ?1 WHERE id <> ?2",
        (week, &new),
    )
    .unwrap();
    ana.session.sweep().await.unwrap();
    assert_eq!((there(), here(), known()), (3, 3, 1));
    for (file, kept) in [(&sent, true), (&waits, true), (&old, false), (&new, true)] {
        let is_there = ana.folder.join("files").join(file).exists();
        assert_eq!(is_there, kept);
    }

    // An older server keeps its copy.
    ana.session
        .set_remote(Some(Arc::new(Older(ana.line.clone()))));
    ana.session.drop_file(&new).await.unwrap();
    assert_eq!((there(), here(), known()), (3, 2, 0));
}
