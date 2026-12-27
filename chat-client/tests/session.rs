//! People with several machines, each a real session, against the real server.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use iii_chat_client::core::Core;
use iii_chat_client::now_ms;
use iii_chat_client::session::{Fut, Note, Remote, Session, Stage, offline, text};
use iii_chat_client::store::{Item, Message, Store};
use iii_chat_protocol::api::{Event, Member};
use iii_chat_protocol::conversation::{Kind, Op};
use iii_chat_protocol::entry::Content;
use iii_chat_protocol::keys::MachineKeys;
use iii_chat_protocol::{Res, codes};
use iii_chat_server::service::{Caller, Service};
use serde_json::Value;
use tempfile::TempDir;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

struct Hub {
    folder: TempDir,
    service: Service,
    lines: Mutex<Vec<Arc<Line>>>,
}

/// One machine's connection to the server.
struct Line {
    hub: Arc<Hub>,
    name: String,
    machine: Mutex<Option<String>>,
    heard: Mutex<Vec<Event>>,
}

impl Remote for Line {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        Box::pin(async move {
            let caller = Caller {
                name: self.name.clone(),
                machine: self.machine.lock().unwrap().clone(),
            };
            let (answer, pushes) =
                self.hub
                    .service
                    .call(&caller, function_id, payload, now_ms())?;
            for push in pushes {
                for line in self.hub.lines.lock().unwrap().iter() {
                    if push.to.contains(&line.name) {
                        line.heard.lock().unwrap().push(push.event.clone());
                    }
                }
            }
            Ok(answer)
        })
    }

    fn prove<'a>(&'a self, keys: &'a MachineKeys) -> Fut<'a, Res<()>> {
        Box::pin(async move {
            assert!(
                self.hub
                    .service
                    .machine_key(&self.name, &keys.id())
                    .is_some()
            );
            *self.machine.lock().unwrap() = Some(keys.id());
            Ok(())
        })
    }
}

struct Device {
    hub: Arc<Hub>,
    name: String,
    folder: PathBuf,
    seed: String,
    line: Arc<Line>,
    session: Arc<Session>,
    notes: Mutex<UnboundedReceiver<Note>>,
}

impl Hub {
    fn new() -> Arc<Self> {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("warn")
            .with_test_writer()
            .try_init();
        let folder = tempfile::tempdir().unwrap();
        let service = Service::open(&folder.path().join("server"), 2 * 1024 * 1024).unwrap();
        let member = |name: &str| Member {
            name: name.into(),
            display_name: name[..1].to_uppercase() + &name[1..],
            active: true,
            ..Member::default()
        };
        service
            .set_team(["ana", "bia", "caio", "dani"].map(member).to_vec())
            .unwrap();
        Arc::new(Self {
            folder,
            service,
            lines: Mutex::default(),
        })
    }

    /// A machine that was never in the chat, connected.
    fn device(self: &Arc<Self>, name: &str, label: &str) -> Device {
        let folder = self.folder.path().join(format!("{name}-{label}"));
        Device::start(
            self,
            name,
            folder,
            MachineKeys::generate().to_text().to_string(),
            true,
        )
    }

    /// A person's first machine, in the chat.
    async fn person(self: &Arc<Self>, name: &str) -> (Device, String) {
        let device = self.device(name, "laptop");
        assert_eq!(device.session.enter().await.unwrap(), Stage::NewPerson);
        let code = device.session.create(false).await.unwrap();
        assert_eq!(device.session.stage(), Stage::Ready);
        (device, code)
    }

    /// Whether some text is anywhere on the server's disk.
    fn holds(&self, text: &str) -> bool {
        fn any(folder: &Path, text: &[u8]) -> bool {
            std::fs::read_dir(folder).unwrap().flatten().any(|entry| {
                let path = entry.path();
                if path.is_dir() {
                    return any(&path, text);
                }
                let bytes = std::fs::read(&path).unwrap();
                bytes.windows(text.len()).any(|window| window == text)
            })
        }
        any(&self.folder.path().join("server"), text.as_bytes())
    }
}

impl Device {
    fn start(hub: &Arc<Hub>, name: &str, folder: PathBuf, seed: String, online: bool) -> Self {
        let store = Store::open(&folder).unwrap();
        let keys = MachineKeys::from_text(&seed).unwrap();
        let (send, notes) = unbounded_channel();
        let core = Core::new(store, name.into(), keys);
        let line = Arc::new(Line {
            hub: hub.clone(),
            name: name.into(),
            machine: Mutex::default(),
            heard: Mutex::default(),
        });
        let device = Self {
            hub: hub.clone(),
            name: name.into(),
            session: Arc::new(Session::new(core, format!("{name}'s machine"), send)),
            folder,
            seed,
            line,
            notes: Mutex::new(notes),
        };
        if online {
            device.connect();
        }
        device
    }

    fn connect(&self) {
        self.hub.lines.lock().unwrap().push(self.line.clone());
        self.session.set_remote(Some(self.line.clone()));
    }

    fn disconnect(&self) {
        let mut lines = self.hub.lines.lock().unwrap();
        lines.retain(|line| !Arc::ptr_eq(line, &self.line));
        *self.line.machine.lock().unwrap() = None;
        self.line.heard.lock().unwrap().clear();
        self.session.set_remote(None);
    }

    /// The same machine after a restart.
    fn restart(self, online: bool) -> Self {
        self.disconnect();
        let (hub, name) = (self.hub.clone(), self.name.clone());
        let (folder, seed) = (self.folder.clone(), self.seed.clone());
        drop(self);
        Self::start(&hub, &name, folder, seed, online)
    }

    /// Hears what the server said meanwhile, as the runtime does.
    async fn hear(&self) {
        loop {
            let events = std::mem::take(&mut *self.line.heard.lock().unwrap());
            if events.is_empty() {
                return;
            }
            for event in events {
                if !self.session.hear(event).unwrap() {
                    self.session.sync().await.unwrap();
                }
            }
        }
    }

    async fn say(&self, conversation: &str, words: &str) -> String {
        self.say_in(conversation, words, None, &[]).await
    }

    async fn say_in(
        &self,
        conversation: &str,
        words: &str,
        thread: Option<&str>,
        mentions: &[&str],
    ) -> String {
        let mentions = mentions.iter().map(|m| m.to_string()).collect();
        let content = text(words, thread.map(str::to_owned), vec![], mentions, false);
        self.send(conversation, content).await
    }

    async fn send(&self, conversation: &str, content: Content) -> String {
        let id = self
            .session
            .queue(conversation, Item::Content { content })
            .unwrap();
        self.session.send_waiting().await.unwrap();
        id
    }

    fn messages(&self, conversation: &str) -> Vec<Message> {
        let core = self.session.core();
        core.store.page(conversation, None, 100).unwrap()
    }

    /// What people said in a conversation, oldest first.
    fn said(&self, conversation: &str) -> Vec<String> {
        self.messages(conversation)
            .into_iter()
            .filter(|m| m.change.is_none() && !m.deleted)
            .map(|m| format!("{}: {}", m.person, m.text))
            .collect()
    }

    fn general(&self) -> String {
        let talks = self.session.core().store.talks().unwrap();
        let main =
            |t: &iii_chat_client::store::Talk| t.conversation.as_ref().is_some_and(|c| c.main);
        talks.into_iter().find(main).unwrap().id
    }

    fn unread(&self, conversation: &str) -> (u64, u64) {
        let unread = self
            .session
            .core()
            .store
            .unread(conversation, &self.name)
            .unwrap();
        (unread.messages, unread.mentions)
    }

    fn error_of(&self, id: &str) -> Option<String> {
        let outbox = self.session.core().store.outbox().unwrap();
        outbox.into_iter().find(|o| o.id == id)?.error
    }
}

/// A second machine of a person, let in from the first by comparing codes.
async fn pair(new: &Device, old: &Device) {
    assert_eq!(new.session.enter().await.unwrap(), Stage::NewMachine);
    let shown = new.session.pairing_code().unwrap();
    old.hear().await;
    let ask = old.session.core().asks[0].clone();
    let there = codes::pairing(&old.session.core().own().unwrap().genesis, &ask.machine);
    assert_eq!(shown, there, "both machines show the same code");
    old.session.approve(&ask.machine.id, &there).await.unwrap();
    assert_eq!(new.session.enter().await.unwrap(), Stage::Ready);
}

fn people(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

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
    let newest = bia.session.core().keys_of(&direct).last().unwrap().0;
    assert_eq!(newest, 2);
    assert_eq!(lost.session.core().keys_of(&direct).last().unwrap().0, 1);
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
