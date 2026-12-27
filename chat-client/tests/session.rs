//! What people do in the chat, with the real server.

mod support;

use iii_chat_client::session::{Note, Stage, offline, text};
use iii_chat_client::store::Item;
use iii_chat_protocol::codes;
use iii_chat_protocol::conversation::{Kind, Op};
use iii_chat_protocol::entry::Content;
use support::{Hub, pair, people};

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
    // A reply is news for who is in the thread.
    assert_eq!(ana.unread(&general), (1, 0));
    assert_eq!(caio.unread(&general), (0, 0));
    assert_eq!(ana.messages(&general).last().unwrap().id, root);
    {
        let core = ana.session.core();
        let replies = core.store.replies(&root, 0, "ana").unwrap().unwrap();
        assert_eq!((replies.count, replies.unread), (1, 1));
        assert_eq!(
            core.store.thread(&root).unwrap()[0].text,
            "Eu reviso agora!"
        );
    }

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
    };
    ana.send(&general, edit).await;
    let edit = Content::Edit {
        target: reply.clone(),
        text: "Eu reviso hoje à tarde".into(),
        mentions: vec![],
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
