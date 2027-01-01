//! What somebody may try against the chat, and does not get: a server that lies, a member who writes by hand, a thief
//! with a token or an old machine. Each of these worked once.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use iii_chat_client::entries::Taken;
use iii_chat_client::now_ms;
use iii_chat_client::session::{Fut, Remote, Stage, text};
use iii_chat_client::view;
use iii_chat_protocol::api::{
    self, EntriesAnswer, FullState, LEAVE_DOMAIN, Leave, Member, PersonGetAnswer, PersonRecord,
    StateAnswer, Stored, StoredKeys,
};
use iii_chat_protocol::chain::{self, Chain};
use iii_chat_protocol::conversation::{EpochKey, KEY_DOMAIN, KeyBatch, Kind, Op};
use iii_chat_protocol::entry::{
    App, Author, Body, Bookmark, Content, Entry, FileRef, Forward, Text,
};
use iii_chat_protocol::keys::{DataKey, MachineKeys};
use iii_chat_protocol::{Res, Signed, hash};
use iii_chat_server::service::Caller;
use serde_json::{Value, json};
use support::{Device, Hub, pair, people};

const DAY: i64 = 86_400_000;

fn call(hub: &Hub, device: &Device, function: &str, payload: Value) -> Result<Value, String> {
    let machine = Some(device.session.core().keys.id());
    let caller = Caller {
        name: device.name.clone(),
        machine,
        door: None,
    };
    let done = hub.service.call(&caller, function, payload, now_ms());
    done.map(|(answer, _)| answer).map_err(|e| e.code)
}

/// The state the honest server gives a machine, for one that lies to change.
fn state_of(hub: &Hub, device: &Device) -> (u64, FullState) {
    let answer = call(hub, device, api::STATE, json!({})).unwrap();
    let state: StateAnswer = serde_json::from_value(answer).unwrap();
    (state.version, state.full.unwrap())
}

/// The keys of a person as somebody else would make them.
struct Fake {
    keys: MachineKeys,
    links: Vec<Signed>,
    chain: Chain,
}

fn fake(name: &str, before: Option<&str>) -> Fake {
    let keys = MachineKeys::generate();
    let recovery = MachineKeys::generate();
    let (links, chain, _, _) =
        chain::create(name, before, &keys, "x", &recovery, now_ms()).unwrap();
    Fake { keys, links, chain }
}

fn record<'a>(state: &'a mut FullState, name: &str) -> &'a mut PersonRecord {
    state.people.iter_mut().find(|p| p.person == name).unwrap()
}

fn signed(keys: &MachineKeys, person: &str, conversation: &str, body: Body) -> (String, Signed) {
    let id = uuid::Uuid::new_v4().to_string();
    let author = Author {
        keys,
        person,
        conversation,
        id: &id,
        at: now_ms(),
    };
    let signed = author.sign(body).unwrap();
    (id, signed)
}

/// A change that follows the last one `device` knows.
fn change(keys: &MachineKeys, person: &str, device: &Device, id: &str, change: Op) -> Signed {
    let after = Some(device.session.conversation(id).unwrap().last);
    signed(keys, person, id, Body::Op { change, after }).1
}

/// The server hands an entry to a machine, whatever it is.
fn give_at(device: &Device, conversation: &str, signed: Signed, at: i64) -> Taken {
    let core = device.session.core();
    let stored = Stored {
        conversation: conversation.into(),
        seq: core.store.talk(conversation).unwrap().unwrap().cursor + 1,
        at,
        signed: Some(signed),
        id: None,
    };
    core.take_entry(&stored, true).unwrap()
}

fn give(device: &Device, conversation: &str, signed: Signed) -> Taken {
    give_at(device, conversation, signed, now_ms())
}

fn batch<'a>(
    keys: &MachineKeys,
    person: &str,
    conversation: &str,
    epoch: u32,
    key: &DataKey,
    to: impl IntoIterator<Item = &'a Chain>,
) -> Signed {
    let key = EpochKey {
        epoch,
        key,
        after: 1_000_000,
    };
    KeyBatch::make(keys, person, conversation, key, to, now_ms()).unwrap()
}

fn stored(signed: Signed) -> StoredKeys {
    StoredKeys { n: 1000, signed }
}

fn entry_with(hub: &Hub, device: &Device, conversation: &str, part: &str) -> Signed {
    let ask = json!({ "conversation": conversation });
    let answer = call(hub, device, api::ENTRIES, ask).unwrap();
    let answer: EntriesAnswer = serde_json::from_value(answer).unwrap();
    let mut entries = answer.entries.into_iter().filter_map(|e| e.signed);
    entries.find(|s| s.payload.contains(part)).unwrap()
}

/// What stops somebody from writing in a private conversation now.
fn stopped(device: &Device, id: &str) -> Option<String> {
    let conversation = device.session.conversation(id).unwrap();
    let core = device.session.core();
    core.current_key(&conversation).err().map(|e| e.code)
}

/// The key with which a machine would write now. None: it would make a new one.
fn key_now(device: &Device, id: &str) -> Option<DataKey> {
    let conversation = device.session.conversation(id).unwrap();
    let core = device.session.core();
    let key = core.current_key(&conversation).unwrap();
    key.ok().map(|(_, key)| key)
}

/// A server slips a chain of its own in before the real one.
#[tokio::test]
async fn a_chain_put_before_the_real_one_is_nobodys() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    ana.say(&direct, "oi").await;
    bia.hear().await;
    ana.session.core().set_verified("bia", true).unwrap();

    let evil = fake("bia", None);
    let key = DataKey::generate();
    let (version, mut state) = state_of(&hub, &ana);
    record(&mut state, "bia").chains.insert(0, evil.links);
    let own = ana.session.core().own().unwrap().clone();
    let given = batch(&evil.keys, "bia", &direct, 2, &key, [&own, &evil.chain]);
    state.keys = vec![stored(given)];
    let _ = ana.session.core().take_state(version + 1, state);

    // The whole of it is refused, so nothing is written to her.
    assert_eq!(stopped(&ana, &direct).unwrap(), "UNTRUSTED");
    let id = uuid::Uuid::new_v4().to_string();
    let author = Author {
        keys: &evil.keys,
        person: "bia",
        conversation: &direct,
        id: &id,
        at: now_ms(),
    };
    let content = text("transfere o dinheiro", None, vec![], vec![], false);
    let forged = author
        .content(Kind::Direct, Some((2, &key)), &content)
        .unwrap();
    give(&ana, &direct, forged);
    assert_eq!(ana.said(&direct), ["ana: oi"]);
}

/// Whoever swaps a person's key brings in somebody else and goes: nobody whose key changed is left in there.
#[tokio::test]
async fn who_a_changed_key_brings_in_gets_no_key() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    let (_caio, _) = hub.person("caio").await;
    ana.hear().await;
    let bia = people(&["bia"]);
    let id = ana.session.create_channel("fin", "", true, &bia).await;
    let id = id.unwrap();
    ana.say(&id, "x").await;
    let (version, mut state) = state_of(&hub, &ana);
    let real = ana.session.core().people["bia"].chain().head.clone();
    let evil = fake("bia", Some(&real));
    record(&mut state, "bia").chains.push(evil.links);
    ana.session.core().take_state(version + 1, state).unwrap();
    assert!(ana.session.core().people["bia"].changed);

    let people = people(&["caio"]);
    let add = change(&evil.keys, "bia", &ana, &id, Op::Add { people });
    give(&ana, &id, add);
    give(&ana, &id, change(&evil.keys, "bia", &ana, &id, Op::Leave));
    let members = ana.session.conversation(&id).unwrap().members;
    assert!(members.contains("caio") && !members.contains("bia"));
    assert_eq!(stopped(&ana, &id).unwrap(), "KEY_CHANGED");
    let said = ana.say(&id, "o segredo").await;
    let error = ana.error_of(&said).unwrap();
    assert!(error.contains("Bia") && error.contains("Caio"), "{error}");
    let doubts = ana.messages(&id).into_iter().filter(|m| m.doubt.is_some());
    assert_eq!(doubts.count(), 2, "both changes say so");

    // It was really Bia: once Ana says so, everything goes on.
    ana.session.core().trust("bia").unwrap();
    assert_eq!(stopped(&ana, &id), None);
    let left = ana.messages(&id).into_iter().any(|m| m.doubt.is_some());
    assert!(!left);
}

/// An honest server, and somebody with only a person's token: they start over as that person and add themselves.
#[tokio::test]
async fn a_stolen_token_brings_nobody_in() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let bia = people(&["bia"]);
    let id = ana.session.create_channel("fin", "", true, &bia).await;
    let id = id.unwrap();
    ana.say(&id, "antes").await;

    let thief = hub.device("bia", "thief");
    thief.session.enter().await.unwrap();
    thief.session.create(true).await.unwrap();
    let (add, given) = {
        let (_, state) = state_of(&hub, &thief);
        let core = thief.session.core();
        let batches = state.keys.iter().map(|k| k.signed.read::<KeyBatch>());
        let known = batches.map(Result::unwrap).find(|b| b.conversation == id);
        // The mark is no secret, and the server can not see what is in a sealed key.
        let to = core.people["caio"].chain();
        let made = batch(&core.keys, "bia", &id, 1, &DataKey::generate(), [to]);
        let made = KeyBatch {
            mark: known.unwrap().mark,
            after: 0,
            ..made.read().unwrap()
        };
        let given = Signed::make(&core.keys, KEY_DOMAIN, &made).unwrap();
        let keys = core.keys.clone();
        drop(core);
        let people = people(&["caio"]);
        (change(&keys, "bia", &thief, &id, Op::Add { people }), given)
    };
    let ask = json!({ "entry": add, "keys": [given] });
    call(&hub, &thief, api::APPEND, ask).unwrap();
    thief.session.sync().await.unwrap();
    let keys = thief.session.core().keys.clone();
    let leave = change(&keys, "bia", &thief, &id, Op::Leave);
    let ask = json!({ "entry": leave, "keys": [] });
    call(&hub, &thief, api::APPEND, ask).unwrap();

    ana.session.sync().await.unwrap();
    let said = ana.say(&id, "o segredo novo").await;
    assert!(ana.error_of(&said).unwrap().contains("Caio"));
    caio.session.sync().await.unwrap();
    assert!(caio.said(&id).is_empty());

    // Ana takes Caio out and goes on.
    let person = "caio".to_owned();
    let out = Op::Remove { person };
    ana.session.change_conversation(&id, out).await.unwrap();
    ana.session.retry(&said).unwrap();
    ana.session.send_waiting().await.unwrap();
    assert_eq!(ana.error_of(&said), None);
    caio.session.sync().await.unwrap();
    assert!(caio.said(&id).is_empty());
}

/// The server repeats what somebody signed once.
#[tokio::test]
async fn what_was_signed_once_is_good_once() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    let (_caio, _) = hub.person("caio").await;
    ana.hear().await;
    let bia = people(&["bia"]);
    let id = ana.session.create_channel("fin", "", true, &bia).await;
    let id = id.unwrap();
    let caio = people(&["caio"]);
    ana.session.add_people(&id, &caio).await.unwrap();
    let person = "caio".to_owned();
    let out = Op::Remove { person };
    ana.session.change_conversation(&id, out).await.unwrap();
    give(&ana, &id, entry_with(&hub, &ana, &id, "\"op\":\"add\""));
    let members = ana.session.conversation(&id).unwrap().members;
    assert!(!members.contains("caio"));

    // Nor under another id: it does not follow the last change.
    let keys = ana.session.core().keys.clone();
    let after = Some(hash(&[b"another"]));
    let people = people(&["caio"]);
    let change = Op::Add { people };
    let (_, add) = signed(&keys, "ana", &id, Body::Op { change, after });
    give(&ana, &id, add);
    let members = ana.session.conversation(&id).unwrap().members;
    assert!(!members.contains("caio"));

    let general = ana.general();
    let target = ana.say(&general, "v1").await;
    for words in ["pago 10", "pago 99"] {
        let content = Content::Edit {
            target: target.clone(),
            text: words.into(),
            mentions: vec![],
            previews: None,
        };
        ana.send(&general, content).await;
    }
    give(&ana, &general, entry_with(&hub, &ana, &general, "pago 10"));
    let core = ana.session.core();
    let now = core.store.message(&target).unwrap().unwrap();
    assert_eq!(now.text, "pago 99");
}

/// The server does not show a machine that restarted who else has the key.
#[tokio::test]
async fn a_key_somebody_took_with_them_is_not_used_again() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let bia = people(&["bia"]);
    let id = ana.session.create_channel("fin", "", true, &bia).await;
    let id = id.unwrap();
    let new = people(&["caio"]);
    ana.session.add_people(&id, &new).await.unwrap();
    caio.hear().await;
    let person = "caio".to_owned();
    let out = Op::Remove { person };
    ana.session.change_conversation(&id, out).await.unwrap();
    ana.say(&id, "outra chave").await;
    let (version, mut state) = state_of(&hub, &ana);
    let ana = ana.restart(false);
    state.keys.retain(|k| {
        let batch: KeyBatch = k.signed.read().unwrap();
        batch.epoch == 1 && batch.grants.iter().all(|g| g.person != "caio")
    });
    assert!(!state.keys.is_empty());
    ana.session.core().take_state(version, state).unwrap();
    assert_eq!(key_now(&ana, &id), None, "it makes a new one");
}

/// A member names a file on the others' disks as their own, and deletes it.
#[tokio::test]
async fn a_member_reaches_no_file_of_anothers_machine() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let victim = hub.folder.path().join("ana-documents.txt");
    std::fs::write(&victim, "important").unwrap();
    let general = ana.general();
    let file = FileRef {
        id: victim.to_str().unwrap().into(),
        name: "a".into(),
        mime: "a/b".into(),
        size: 1,
        sha256: "x".into(),
        key: None,
        width: None,
        height: None,
    };
    assert!(ana.session.core().store.file_path(&file.id).is_err());
    let keys = bia.session.core().keys.clone();
    let content = text("oi", None, vec![file], vec![], false);
    let (target, message) = signed(&keys, "bia", &general, Body::Open { content });
    let ask = json!({ "entry": message, "keys": [] });
    assert!(call(&hub, &bia, api::APPEND, ask).is_err());
    // Not with a server that lets it through either.
    give(&ana, &general, message);
    assert!(ana.said(&general).is_empty());
    let (_, delete) = signed(
        &keys,
        "bia",
        &general,
        Body::Delete {
            target,
            edits: vec![],
            files: vec![],
        },
    );
    give(&ana, &general, delete);
    assert!(victim.exists());
}

/// Two spellings of an id are one folder on a Mac's disk.
#[tokio::test]
async fn an_id_in_capitals_is_no_way_into_anothers_file() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    caio.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let data = vec![7u8; 900_000];
    let limit = 2 << 20;
    let file = ana.session.put_file(&direct, "a", "b", None, &data, limit);
    let id = file.await.unwrap().id.to_uppercase();
    let general = caio.general();
    let put = json!({ "conversation": general, "id": id, "index": 2, "total": 3, "data": "AAAA" });
    assert!(call(&hub, &caio, api::FILE_PUT, put).is_err());
    let get = json!({ "conversation": general, "id": id, "index": 0 });
    assert!(call(&hub, &caio, api::FILE_GET, get).is_err());
}

/// The key of a message comes after it: by then nobody remembered that its author's key had changed.
#[tokio::test]
async fn a_message_that_opens_late_keeps_its_doubt() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let evil = fake("bia", None);
    let (version, mut state) = state_of(&hub, &ana);
    record(&mut state, "bia").chains = vec![evil.links];
    let mut later = state.clone();
    ana.session.core().take_state(version + 1, state).unwrap();
    let key = DataKey::generate();
    let id = uuid::Uuid::new_v4().to_string();
    let author = Author {
        keys: &evil.keys,
        person: "bia",
        conversation: &direct,
        id: &id,
        at: now_ms(),
    };
    let content = text("sou eu", None, vec![], vec![], false);
    let message = author
        .content(Kind::Direct, Some((2, &key)), &content)
        .unwrap();
    give(&ana, &direct, message);
    let own = ana.session.core().own().unwrap().clone();
    let given = batch(&evil.keys, "bia", &direct, 2, &key, [&own]);
    later.keys = vec![stored(given)];
    let core = &mut ana.session.core();
    core.take_state(version + 2, later).unwrap();
    core.retry_waiting().unwrap();
    let message = core.store.message(&id).unwrap().unwrap();
    assert_eq!(message.doubt.as_deref(), Some("changed_key"));
}

/// A thief kept the keys of a machine that was removed, and the server helps.
#[tokio::test]
async fn a_removed_machine_gives_no_key_and_dates_nothing_back() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let lost = hub.device("bia", "lost");
    pair(&lost, &bia).await;
    ana.hear().await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let thief = lost.session.core().keys.clone();
    bia.session.remove_machine(&thief.id()).await.unwrap();
    ana.hear().await;
    let key = DataKey::generate();
    let given = {
        let core = ana.session.core();
        let chains = [core.own().unwrap(), core.people["bia"].chain()];
        batch(&thief, "bia", &direct, 2, &key, chains)
    };
    let (version, mut state) = state_of(&hub, &ana);
    state.keys = vec![stored(given)];
    ana.session.core().take_state(version + 1, state).unwrap();
    assert_ne!(key_now(&ana, &direct), Some(key.clone()));

    // Signed with an old date and shown a day later; then a day later with the old date from the server, too.
    let doubt_of = |shown: i64| {
        let id = uuid::Uuid::new_v4().to_string();
        let author = Author {
            keys: &thief,
            person: "bia",
            conversation: &direct,
            id: &id,
            at: now_ms() - DAY,
        };
        let content = text("sou a bia", None, vec![], vec![], false);
        let message = author.content(Kind::Direct, Some((2, &key)), &content);
        give_at(&ana, &direct, message.unwrap(), shown);
        let core = ana.session.core();
        core.store.message(&id).unwrap().unwrap().doubt
    };
    assert_eq!(doubt_of(now_ms() + DAY).as_deref(), Some("removed_machine"));
    assert_eq!(
        doubt_of(now_ms() - DAY).as_deref(),
        Some("removed_machine"),
        "what comes later is not older"
    );
}

/// A new machine is shown another beginning for a channel, an open one.
#[tokio::test]
async fn a_channel_has_one_beginning() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    let bia = people(&["bia"]);
    let id = ana.session.create_channel("fin", "", true, &bia).await;
    let id = id.unwrap();
    let (version, mut state) = state_of(&hub, &ana);
    let evil = fake("dani", None);
    state.people.push(PersonRecord {
        person: "dani".into(),
        chains: vec![evil.links],
    });
    let folder = hub.folder.path().join("fresh");
    let fresh = Device::start(&hub, "ana", folder, ana.seed.clone(), false);
    let own = call(&hub, &ana, api::PERSON_GET, json!({})).unwrap();
    let own: PersonGetAnswer = serde_json::from_value(own).unwrap();
    {
        let core = &mut fresh.session.core();
        core.take_own(&own.record.unwrap()).unwrap();
        core.take_state(version, state).unwrap();
        core.store.add_talk(&id).unwrap();
    }
    let other = Op::Create {
        kind: Kind::Open,
        name: "fin".into(),
        topic: String::new(),
        members: people(&["ana", "bia", "dani"]),
        main: false,
        salt: "0123456789abcdef".into(),
    };
    let body = Body::Op {
        change: other,
        after: None,
    };
    give(&fresh, &id, signed(&evil.keys, "dani", &id, body).1);
    let talk = fresh.session.core().store.talk(&id).unwrap().unwrap();
    assert!(talk.conversation.is_none());
}

/// Who was taken out of a private channel answers in one of its threads from #general.
#[tokio::test]
async fn a_thread_is_of_one_conversation() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let new = people(&["caio"]);
    let id = ana.session.create_channel("fin", "", true, &new).await;
    let id = id.unwrap();
    let root = ana.say(&id, "decisão?").await;
    caio.hear().await;
    let person = "caio".to_owned();
    let out = Op::Remove { person };
    ana.session.change_conversation(&id, out).await.unwrap();
    let keys = caio.session.core().keys.clone();
    let general = caio.general();
    let content = text("aprovado", Some(root.clone()), vec![], vec![], false);
    let (_, reply) = signed(&keys, "caio", &general, Body::Open { content });
    let ask = json!({ "entry": reply, "keys": [] });
    let _ = call(&hub, &caio, api::APPEND, ask);
    ana.session.sync().await.unwrap();
    let core = ana.session.core();
    assert!(core.store.thread(&root).unwrap().is_empty());
    let root = core.store.message(&root).unwrap().unwrap();
    let (_, replies) = iii_chat_client::view::thread(&core, &root).unwrap();
    assert!(replies.is_empty());
}

/// The server says that a person started over: accepting it does not forget everybody else's keys.
#[tokio::test]
async fn starting_over_keeps_the_keys_of_the_others() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    ana.session.core().set_verified("bia", true).unwrap();
    let new = hub.device("ana", "new");
    new.session.enter().await.unwrap();
    new.session.create(true).await.unwrap();
    assert_eq!(ana.session.enter().await.unwrap(), Stage::StartedOver);
    ana.session.accept_start_over().await.unwrap();
    let pins = ana.session.core().store.pins().unwrap();
    assert!(pins["bia"].verified);
}

/// Who left the team stays in the list of a private channel, and gets no new key.
#[tokio::test]
async fn who_left_the_team_gets_no_new_key() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let both = people(&["bia", "caio"]);
    let id = ana.session.create_channel("fin", "", true, &both).await;
    let id = id.unwrap();
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let member = |name: &str| Member {
        name: name.into(),
        display_name: name.into(),
        active: name != "bia",
        ..Member::default()
    };
    let team = ["ana", "bia", "caio", "dani"].map(member).to_vec();
    hub.service.set_team(team).unwrap();
    ana.session.sync().await.unwrap();
    let said = ana.say(&id, "depois").await;
    assert_eq!(ana.error_of(&said), None);
    caio.session.sync().await.unwrap();
    assert_eq!(caio.said(&id), ["ana: depois"]);
    let (_, state) = state_of(&hub, &ana);
    let batches = state.keys.iter().map(|k| k.signed.read::<KeyBatch>());
    let of_channel = batches.map(Result::unwrap).filter(|b| b.conversation == id);
    let to_bia = of_channel.filter(|b| b.grants.iter().any(|g| g.person == "bia"));
    assert_eq!(to_bia.map(|b| b.epoch).max(), Some(1));
    // Alone with them, it is said and not sent.
    let said = ana.say(&direct, "oi?").await;
    assert!(ana.error_of(&said).unwrap().contains("not on the team"));
}

/// A member takes the next key's number with one that nobody can open.
#[tokio::test]
async fn a_key_that_does_not_open_stops_nobody() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let both = people(&["bia", "caio"]);
    let id = ana.session.create_channel("fin", "", true, &both).await;
    let id = id.unwrap();
    ana.say(&id, "antes").await;
    caio.hear().await;
    let bad = {
        let core = caio.session.core();
        let talk = core.store.talk(&id).unwrap().unwrap();
        let chains = core.chains_of(&talk.conversation.unwrap().members).unwrap();
        let made = batch(&core.keys, "caio", &id, 2, &DataKey::generate(), chains);
        let made = KeyBatch {
            mark: "x".into(),
            after: talk.cursor,
            ..made.read().unwrap()
        };
        Signed::make(&core.keys, KEY_DOMAIN, &made).unwrap()
    };
    let ask = json!({ "keys": [bad] });
    call(&hub, &caio, api::KEYS_ADD, ask).unwrap();
    ana.session.sync().await.unwrap();
    let said = ana.say(&id, "depois").await;
    assert_eq!(ana.error_of(&said), None);
    bia.session.sync().await.unwrap();
    assert_eq!(bia.said(&id), ["ana: antes", "ana: depois"]);
}

/// The server changes a word of what somebody signed.
#[tokio::test]
async fn a_changed_word_is_nobodys() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (_bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let keys = ana.session.core().keys.clone();
    let content = text("um", None, vec![], vec![], false);
    let (_, mut message) = signed(&keys, "ana", &general, Body::Open { content });
    message.payload = message.payload.replace("\"um\"", "\"dois\"");
    assert!(message.read::<Entry>().is_ok());
    give(&ana, &general, message);
    assert!(ana.said(&general).is_empty());
}

/// A connection to a server that says every file has more parts than it has, and never runs out of them.
struct Endless {
    line: Arc<dyn Remote>,
    asked: AtomicU32,
}

impl Remote for Endless {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        Box::pin(async move {
            if function_id != api::FILE_GET {
                return self.line.call(function_id, payload).await;
            }
            self.asked.fetch_add(1, Ordering::Relaxed);
            Ok(json!({ "total": u32::MAX, "data": "AAAA" }))
        })
    }

    fn prove<'a>(&'a self, keys: &'a MachineKeys) -> Fut<'a, Res<()>> {
        self.line.prove(keys)
    }
}

#[tokio::test]
async fn a_file_is_never_longer_than_its_author_said() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let data = vec![7u8; 900_000];
    let limit = 2 << 20;
    let file = ana.session.put_file(&general, "a", "b", None, &data, limit);
    let file = file.await.unwrap();
    let id = file.id.clone();
    let message = ana
        .send(&general, text("", None, vec![file], vec![], false))
        .await;
    bia.hear().await;
    let endless = Arc::new(Endless {
        line: bia.line.clone(),
        asked: AtomicU32::new(0),
    });
    bia.session.set_remote(Some(endless.clone()));
    let error = bia.session.get_file(&message, &id).await.unwrap_err();
    assert_eq!(error.code, "UNTRUSTED");
    assert_eq!(endless.asked.load(Ordering::Relaxed), 1);
}

#[test]
fn a_file_name_is_only_a_name() {
    for (sent, shown) in [
        ("../../.ssh/authorized_keys", "authorized_keys"),
        ("C:\\Users\\ana\\nota.pdf", "nota.pdf"),
        ("fatura\u{202e}fdp.exe", "faturafdp.exe"),
        ("a\nb\0.txt", "ab.txt"),
        ("..", "file"),
        ("relatório final.pdf", "relatório final.pdf"),
    ] {
        assert_eq!(iii_chat_client::session::file_name(sent), shown);
    }
}

/// Only a machine itself says that it goes: nobody else's word takes it out, and makes it forget all it has.
#[tokio::test]
async fn nobody_says_that_another_machine_goes() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let desktop = hub.device("ana", "desktop");
    pair(&desktop, &ana).await;
    ana.hear().await;
    let (machine, genesis) = {
        let core = desktop.session.core();
        (core.keys.id(), core.own().unwrap().genesis.clone())
    };
    let word = |by: &Device, domain: &str| {
        let leave = Leave {
            person: "ana".into(),
            genesis: genesis.clone(),
            machine: machine.clone(),
            at: now_ms(),
        };
        Signed::make(&by.session.core().keys, domain, &leave).unwrap()
    };

    // The honest server does not even keep it.
    for by in [&ana, &bia] {
        let forged = json!({ "leave": word(by, LEAVE_DOMAIN) });
        let refused = call(&hub, by, api::MACHINE_LEAVE, forged).unwrap_err();
        assert_eq!(refused, "UNTRUSTED");
    }
    // One that lies is not believed.
    let (version, mut state) = state_of(&hub, &ana);
    state.left = vec![
        word(&ana, LEAVE_DOMAIN),
        word(&bia, LEAVE_DOMAIN),
        word(&desktop, api::ASK_DOMAIN),
    ];
    let mut core = ana.session.core();
    core.take_state(version + 1, state).unwrap();
    assert!(core.left.is_empty());
}

/// Somebody with only a person's token starts over in their name. What they do to what was there says so, and what
/// could not say so waits for the person to accept the new key.
#[tokio::test]
async fn what_a_changed_key_does_is_in_doubt() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let edited = ana.say(&general, "I do not agree").await;
    let deleted = ana.say(&general, "I was there").await;
    let of_bia = bia.say(&general, "Who is in?").await;
    ana.hear().await;
    bia.hear().await;

    let evil = hub.device("ana", "evil");
    evil.session.enter().await.unwrap();
    evil.session.create(true).await.unwrap();
    evil.session
        .set_features(&["unknown".into(), "people".into()])
        .unwrap();
    evil.session.sync().await.unwrap();
    let edit = Content::Edit {
        target: edited.clone(),
        text: "I agree".into(),
        mentions: vec![],
        previews: None,
    };
    evil.send(&general, edit).await;
    evil.session.delete(&deleted).unwrap();
    evil.session.send_waiting().await.unwrap();
    let link = Bookmark {
        title: "VPN".into(),
        url: "https://vpn.example".into(),
    };
    evil.send(&general, Content::Bookmarks { items: vec![link] })
        .await;
    let react = Content::React {
        target: of_bia.clone(),
        emoji: "👍".into(),
        on: true,
    };
    evil.send(&general, react).await;
    let pin = Content::Pin {
        target: of_bia.clone(),
        on: true,
    };
    evil.send(&general, pin).await;
    bia.hear().await;

    let doubt = |id: &str| bia.session.core().store.message(id).unwrap().unwrap().doubt;
    assert!(bia.session.core().people["ana"].changed);
    assert_eq!(doubt(&edited).as_deref(), Some("changed_key"));
    assert_eq!(doubt(&deleted).as_deref(), Some("changed_key"));
    let done = || {
        let core = bia.session.core();
        let links = core.store.bookmarks(&general).unwrap().len();
        let reactions = core.store.reactions(&of_bia).unwrap().len();
        let pinned = core.store.pinned(&of_bia).unwrap().is_some();
        (links, reactions, pinned)
    };
    assert_eq!(done(), (0, 0, false));

    // It was Ana after all.
    let shown = bia.session.core().trust("ana").unwrap();
    assert!(shown.iter().any(|t| t.messages == [of_bia.clone()]));
    assert_eq!(done(), (1, 1, true));
    assert_eq!((doubt(&edited), doubt(&deleted)), (None, None));
}

/// Beside `/me` stands no name but the person's.
#[tokio::test]
async fn nobody_borrows_a_name() {
    let as_ana = Content::Text(Text {
        text: "approves the payment".into(),
        me: true,
        app: Some(App {
            name: "Ana Souza".into(),
            icon: "🙂".into(),
        }),
        ..Text::default()
    });
    assert!(as_ana.check().is_err());
}

/// Who can read a message sees its own words in every copy, whatever the one who passed it on made of them.
#[tokio::test]
async fn nobody_puts_words_into_anothers_mouth() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    let general = ana.general();
    let real = ana.say(&general, "I agree with the plan").await;
    let forged = |at: i64| {
        Content::Text(Text {
            text: "Look\n\n> I quit, and Bia gets my shares".into(),
            forward: Some(Forward {
                conversation: general.clone(),
                message: real.clone(),
                person: "ana".into(),
                at,
            }),
            ..Text::default()
        })
    };
    let id = bia.send(&general, forged(1)).await;
    ana.hear().await;
    let core = ana.session.core();
    let shown = view::one(&core, &general, &id).unwrap().unwrap();
    assert_eq!(shown.text, "Look\n\n> I agree with the plan");
    let card = shown.forward.unwrap();
    assert_eq!(
        (card.note.as_str(), card.text.as_str()),
        ("Look", "I agree with the plan")
    );
    let list = view::conversations(&core).unwrap();
    let last = list.iter().find(|c| c.id == general).unwrap();
    let last = &last.last.as_ref().unwrap().text;
    assert!(last.contains("I agree") && !last.contains("I quit"));

    // Nor a time that no calendar has: a page can not write it.
    for at in [-1, i64::MAX] {
        assert!(forged(at).check().is_err());
    }
}

/// What a private channel is called comes from who is in it, and from there only.
#[tokio::test]
async fn nobody_else_names_a_private_channel() {
    let hub = Hub::new();
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    let (caio, _) = hub.person("caio").await;
    ana.hear().await;
    let to = people(&["caio"]);
    let id = ana.session.create_channel("fin", "", true, &to).await;
    let id = id.unwrap();
    caio.hear().await;
    let name = |device: &Device| device.session.conversation(&id).unwrap().name;
    let content = Content::Called {
        name: Some("general".into()),
        topic: None,
    };

    // In words that the server could have read, from who is in it.
    let open = || Body::Open {
        content: content.clone(),
    };
    let keys = MachineKeys::from_text(&caio.seed).unwrap();
    give(&ana, &id, signed(&keys, "caio", &id, open()).1);
    assert_eq!(name(&ana), "fin");

    // From somebody who is not in it, with a key of their own, or with the real one.
    let real = {
        let conversation = ana.session.conversation(&id).unwrap();
        let (_, key) = ana
            .session
            .core()
            .current_key(&conversation)
            .unwrap()
            .ok()
            .unwrap();
        key
    };
    let strangers = MachineKeys::from_text(&bia.seed).unwrap();
    for key in [&DataKey::generate(), &real] {
        let entry = uuid::Uuid::new_v4().to_string();
        let author = Author {
            keys: &strangers,
            person: "bia",
            conversation: &id,
            id: &entry,
            at: now_ms(),
        };
        let sealed = author.content(Kind::Private, Some((1, key)), &content);
        give(&ana, &id, sealed.unwrap());
        assert_eq!(name(&ana), "fin");
    }

    // And no channel that everybody reads is called something else in this way, not by the server's leave either.
    let general = ana.general();
    let (_, entry) = signed(&keys, "caio", &general, open());
    let append = json!({ "entry": entry, "keys": [] });
    assert_eq!(
        call(&hub, &caio, api::APPEND, append).unwrap_err(),
        "INVALID"
    );
    let before = ana.session.conversation(&general).unwrap().name;
    give(&ana, &general, entry);
    assert_eq!(ana.session.conversation(&general).unwrap().name, before);
}
