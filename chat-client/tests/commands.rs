//! What a person types after a `/`.

mod support;

use std::sync::Arc;

use iii_chat_client::commands::{Line, Ran, list};
use iii_chat_client::personal::{LATER, Later, PREFS, REMIND, Reminder};
use iii_chat_client::when::{Clock, SAY_WHEN};
use iii_chat_protocol::Res;
use iii_chat_protocol::api::Member;
use serde_json::{Value, json};
use support::{Device, Hub, people};

const MINUTE: i64 = 60 * 1000;

fn clock(device: &Device) -> Clock {
    Clock::new(device.session.now(), "America/Sao_Paulo", false).unwrap()
}

async fn run(device: &Device, conversation: &str, text: &str) -> Res<Ran> {
    let line = Line {
        conversation,
        thread: None,
        text,
        id: None,
    };
    let ran = device.session.run_command(line, &clock(device)).await?;
    device.session.send_waiting().await?;
    Ok(ran)
}

async fn hint(device: &Device, conversation: &str, text: &str) -> String {
    run(device, conversation, text).await.unwrap_err().message
}

/// The one thing this person keeps under a prefix.
fn kept<T: serde::de::DeserializeOwned>(device: &Device, prefix: &str) -> T {
    let mut all = device.session.personal().list(prefix).unwrap();
    assert_eq!(all.len(), 1);
    serde_json::from_value(all.pop_first().unwrap().1).unwrap()
}

async fn ana_and_bia() -> (Arc<Hub>, Device, Device) {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    (hub, ana, bia)
}

#[tokio::test]
async fn only_what_fits_is_offered() {
    let (_hub, ana, _bia) = ana_and_bia().await;
    let names = |id: &str| {
        let all = list(&ana.session, id).unwrap().into_iter();
        let here = all.filter(|c| c.here).map(|c| c.name);
        here.collect::<Vec<_>>().join(" ")
    };
    let channel = ana.session.create_channel("launch", "", false, &[]);
    let channel = channel.await.unwrap();
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let all = "me msg invite topic remind status pause mute leave";
    assert_eq!(names(&channel), all);
    // Everyone is in the main channel for good.
    let general = names(&ana.general());
    assert_eq!(general, "me msg invite topic remind status pause mute");
    assert_eq!(names(&direct), "me msg remind status pause mute");
    assert_eq!(
        hint(&ana, &direct, "/topic x").await,
        "/topic does nothing here."
    );
    assert_eq!(
        hint(&ana, &direct, "/xyz a b").await,
        "No command is called /xyz."
    );
    assert_eq!(
        run(&ana, &channel, "/xyz").await.unwrap_err().code,
        "NO_COMMAND"
    );
}

#[tokio::test]
async fn what_one_does_and_whom_one_writes_to() {
    let (_hub, ana, bia) = ana_and_bia().await;
    let general = ana.general();
    let ran = run(&ana, &general, "/me is waving at @bia").await.unwrap();
    bia.hear().await;
    let sent = bia.messages(&general);
    let sent = sent.iter().find(|m| Some(&m.id) == ran.message.as_ref());
    let sent = sent.unwrap();
    assert_eq!(
        (sent.text.as_str(), sent.more.me),
        ("is waving at @bia", true)
    );
    assert_eq!(sent.mentions, ["bia"]);
    assert!(
        hint(&ana, &general, "/me")
            .await
            .starts_with("Write what you do")
    );

    // With words it is written there, without them only opened.
    let ran = run(&ana, &general, "/MSG @Bia Olá,  tudo bem?")
        .await
        .unwrap();
    let direct = ran.open.unwrap();
    bia.hear().await;
    assert_eq!(bia.said(&direct), ["ana: Olá,  tudo bem?"]);
    let again = run(&ana, &general, "/msg bia").await.unwrap();
    assert_eq!((again.open, again.message), (Some(direct), None));
    assert_eq!(
        hint(&ana, &general, "/msg @zoe hi").await,
        "There is no @zoe on the team here."
    );
    // Who never opened the chat has no key to write to them with.
    let caio = run(&ana, &general, "/msg @caio hi").await.unwrap_err();
    assert_eq!(caio.code, "NOT_IN_CHAT");
}

#[tokio::test]
async fn what_changes_a_channel() {
    let (_hub, ana, _bia) = ana_and_bia().await;
    let launch = ana.session.create_channel("launch", "", false, &[]);
    let launch = launch.await.unwrap();
    let now = || ana.session.conversation(&launch).unwrap();
    run(&ana, &launch, "/invite @bia, @dani").await.unwrap();
    let expected = people(&["ana", "bia", "dani"]).into_iter().collect();
    assert_eq!(now().members, expected);
    let ran = run(&ana, &launch, "/invite @bia").await.unwrap();
    assert_eq!(ran.say.unwrap(), "Bia is in this channel already.");
    // One who is not known, and nobody is added.
    assert!(run(&ana, &launch, "/invite @caio @zoe").await.is_err());
    assert_eq!(now().members, expected);

    run(&ana, &launch, "/topic  What ships in January ")
        .await
        .unwrap();
    assert_eq!(now().topic, "What ships in January");
    assert!(run(&ana, &launch, "/topic").await.is_err());

    let muted = || {
        ana.session
            .core()
            .store
            .talk(&launch)
            .unwrap()
            .unwrap()
            .muted
    };
    for expected in [true, false] {
        run(&ana, &launch, "/mute").await.unwrap();
        assert_eq!(muted(), expected);
    }

    // The page asks first.
    assert!(run(&ana, &launch, "/leave").await.unwrap().leave);
    assert!(now().members.contains("ana"));
}

#[tokio::test]
async fn reminders_for_oneself_and_for_others() {
    let (hub, ana, _bia) = ana_and_bia().await;
    let general = ana.general();
    let ran = run(&ana, &general, "/remind me to call João tomorrow at 9").await;
    assert_eq!(
        ran.unwrap().say.unwrap(),
        "You are reminded tomorrow at 9:00."
    );
    let reminder: Reminder = kept(&ana, REMIND);
    let expected = clock(&ana).tomorrow().at;
    assert_eq!(
        (reminder.text.as_deref(), reminder.at),
        (Some("call João"), expected)
    );
    assert!(ana.session.personal().list(LATER).unwrap().is_empty());

    // For somebody else it is a message that goes out then.
    let before = ana.session.now();
    let ran = run(&ana, &general, "/remind @bia in 20 minutes the call").await;
    assert!(
        ran.unwrap()
            .say
            .unwrap()
            .starts_with("The reminder goes to Bia ")
    );
    let later: Later = kept(&ana, LATER);
    assert_eq!(later.text, "Reminder: the call");
    assert!((20 * MINUTE..21 * MINUTE).contains(&(later.at - before)));
    let id = ana.session.personal().list(LATER).unwrap();
    let id = id
        .keys()
        .next()
        .unwrap()
        .strip_prefix(LATER)
        .unwrap()
        .to_owned();
    ana.session.drop_later(&id).unwrap();
    let ran = run(&ana, &general, "/remind #general lunch tomorrow at noon").await;
    assert_eq!(
        ran.unwrap().say.unwrap(),
        "The reminder goes to #general tomorrow at 12:00."
    );
    assert_eq!(kept::<Later>(&ana, LATER).conversation, general);
    assert!(!hub.holds("call João"));

    assert_eq!(hint(&ana, &general, "/remind me call Bia").await, SAY_WHEN);
    for text in [
        "/remind",
        "/remind me",
        "/remind me tomorrow",
        "/remind @bia at 9",
    ] {
        let said = hint(&ana, &general, text).await;
        assert!(said.starts_with("Say of what and when"), "{text}: {said}");
    }
    assert!(
        run(&ana, &general, "/remind #nowhere x at 9")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_name_typed_in_full_is_the_person() {
    let hub = Hub::new();
    let member = |(name, display_name): (&str, &str)| Member {
        name: name.into(),
        display_name: display_name.into(),
        active: true,
        ..Member::default()
        joined_at: None,
    };
    let team = [
        ("ana", "Ana Souza"),
        ("bia", "Bia Ramos"),
        ("dani", "Dani de Sá"),
        ("jose", "José"),
        ("zeh", "Jose"),
    ];
    hub.service.set_team(team.map(member).to_vec()).unwrap();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let line = "/remind @Bia Ramos in 5 minutes to call";
    let ran = run(&ana, &general, line).await.unwrap();
    let said = ran.say.unwrap();
    assert!(
        said.starts_with("The reminder goes to Bia Ramos "),
        "{said}"
    );
    assert_eq!(kept::<Later>(&ana, LATER).text, "Reminder: call");
    let ran = run(&ana, &general, "/msg @bia ramos Olá").await.unwrap();
    assert_eq!(ana.said(&ran.open.unwrap()), ["ana: Olá"]);

    let launch = ana.session.create_channel("launch", "", false, &[]);
    let launch = launch.await.unwrap();
    let line = "/invite @Bia Ramos, @dani de sa";
    run(&ana, &launch, line).await.unwrap();
    let there = ana.session.conversation(&launch).unwrap().members;
    assert_eq!(there, people(&["ana", "bia", "dani"]).into_iter().collect());
    // As it is written comes first, and the name they came in with before the one that is shown.
    for (name, who) in [("José", "José"), ("Jose", "José"), ("zeh", "Jose")] {
        let line = format!("/invite @{name}");
        run(&ana, &launch, &line).await.unwrap();
        let again = run(&ana, &launch, &line).await.unwrap();
        assert_eq!(
            again.say.unwrap(),
            format!("{who} is in this channel already.")
        );
    }
}

#[tokio::test]
async fn quiet_for_a_while_and_what_one_is_at() {
    let (_hub, ana, _bia) = ana_and_bia().await;
    let general = ana.general();
    let own = ana.session.personal();
    // What another version keeps there stays.
    let prefs = json!({ "sound": false, "from_later": { "a": 1 } });
    own.set(PREFS, Some(prefs.clone())).unwrap();
    let ran = run(&ana, &general, "/pause until tomorrow").await.unwrap();
    assert_eq!(
        ran.say.unwrap(),
        "Notifications are paused until tomorrow at 9:00."
    );
    let now: Value = own.get(PREFS).unwrap().unwrap();
    assert_eq!(now["paused_until"], json!(clock(&ana).tomorrow().at));
    assert_eq!(
        (&now["sound"], &now["from_later"]["a"]),
        (&json!(false), &json!(1))
    );
    run(&ana, &general, "/pause off").await.unwrap();
    assert_eq!(own.get(PREFS).unwrap(), Some(prefs));
    assert!(
        hint(&ana, &general, "/pause a bit")
            .await
            .starts_with("Say how long")
    );

    // The team's emoji are known here; a name that is none is said, not shown to everyone.
    let said = hint(&ana, &general, "/status :robot-team: Robots").await;
    assert_eq!(said, "There is no emoji :robot-team:.");
    assert!(
        hint(&ana, &general, "/status")
            .await
            .starts_with("Say what your status is")
    );
}

#[tokio::test]
async fn an_action_is_written_in_a_thread_too() {
    let (_hub, ana, _bia) = ana_and_bia().await;
    let general = ana.general();
    let root = ana.say(&general, "who is there?").await;
    let line = Line {
        conversation: &general,
        thread: Some(root.clone()),
        text: "/me is",
        id: None,
    };
    let ran = ana.session.run_command(line, &clock(&ana)).await.unwrap();
    let waits = ana.session.core().store.outbox().unwrap();
    let content = serde_json::to_value(&waits[0].item).unwrap();
    assert_eq!(waits[0].id, ran.message.unwrap());
    assert!(content.to_string().contains(&root), "{content}");
}
