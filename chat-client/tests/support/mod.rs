//! People with several machines, each a real session, against the real server.
#![allow(dead_code, reason = "each test file uses its own part")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use iii_chat_client::core::Core;
use iii_chat_client::now_ms;
use iii_chat_client::session::{Fut, Note, Remote, Session, Stage, text};
use iii_chat_client::store::{Item, Message, Store};
use iii_chat_protocol::api::{APPEND, Event, Member};
use iii_chat_protocol::entry::{Content, ENTRY_DOMAIN};
use iii_chat_protocol::keys::MachineKeys;
use iii_chat_protocol::{Res, Signed, b64, codes};
use iii_chat_server::service::{Caller, Push, Service};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

pub struct Hub {
    pub folder: TempDir,
    pub service: Service,
    pub lines: Mutex<Vec<Arc<Line>>>,
    /// How far the server's clock is ahead of the machines', in milliseconds.
    pub ahead: std::sync::atomic::AtomicI64,
}

/// One machine's connection to the server.
pub struct Line {
    pub hub: Arc<Hub>,
    pub name: String,
    pub machine: Mutex<Option<String>>,
    /// The machine as the team knows it.
    pub door: String,
    pub heard: Mutex<Vec<Event>>,
}

impl Line {
    fn caller(&self) -> Caller {
        Caller {
            name: self.name.clone(),
            machine: self.machine.lock().unwrap().clone(),
            door: Some(self.door.clone()),
        }
    }
}

impl Remote for Line {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        Box::pin(async move {
            let service = &self.hub.service;
            let now = now_ms() + self.hub.ahead.load(std::sync::atomic::Ordering::Relaxed);
            let (answer, pushes) = service.call(&self.caller(), function_id, payload, now)?;
            self.hub.tell(pushes);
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
            self.hub.service.came_in(&self.caller())
        })
    }
}

pub struct Device {
    pub hub: Arc<Hub>,
    pub name: String,
    pub folder: PathBuf,
    pub seed: String,
    pub line: Arc<Line>,
    pub session: Arc<Session>,
    pub notes: Mutex<UnboundedReceiver<Note>>,
}

impl Hub {
    pub fn new() -> Arc<Self> {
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
            ahead: Default::default(),
        })
    }

    /// A machine that was never in the chat, connected.
    pub fn device(self: &Arc<Self>, name: &str, label: &str) -> Device {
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
    pub async fn person(self: &Arc<Self>, name: &str) -> (Device, String) {
        let device = self.device(name, "laptop");
        assert_eq!(device.session.enter().await.unwrap(), Stage::NewPerson);
        let code = device.session.create(false).await.unwrap();
        assert_eq!(device.session.stage(), Stage::Ready);
        (device, code)
    }

    /// As the server's door does.
    fn tell(&self, pushes: Vec<Push>) -> usize {
        let mut told = 0;
        for push in pushes {
            for line in self.lines.lock().unwrap().iter() {
                let caller = line.caller();
                let state = matches!(push.event, Event::State { .. });
                let hears = state
                    || caller.machine.is_some()
                    || (push.open && self.service.hears_open(&caller));
                if push.to.contains(&line.name) && hears {
                    line.heard.lock().unwrap().push(push.event.clone());
                    told += 1;
                }
            }
        }
        told
    }

    /// What the door does every second or so: who came and went, and what people say of themselves. How many machines
    /// were called.
    pub fn tell_of_people(&self, now: i64) -> usize {
        let at =
            |line: &Arc<Line>| Some((line.name.clone(), line.machine.lock().unwrap().clone()?));
        let here = self.lines.lock().unwrap().iter().filter_map(at).collect();
        self.tell(self.service.people_news(&here, now).unwrap())
    }

    /// Whether some text is anywhere on the server's disk.
    pub fn holds(&self, text: &str) -> bool {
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
    pub fn start(hub: &Arc<Hub>, name: &str, folder: PathBuf, seed: String, online: bool) -> Self {
        let store = Store::open(&folder).unwrap();
        let keys = MachineKeys::from_text(&seed).unwrap();
        let (send, notes) = unbounded_channel();
        let core = Core::new(store, name.into(), keys);
        let line = Arc::new(Line {
            hub: hub.clone(),
            name: name.into(),
            machine: Mutex::default(),
            door: folder.to_string_lossy().into(),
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

    pub fn connect(&self) {
        // As it says in its welcome.
        self.session
            .set_features(&["unknown".into(), "people".into()])
            .unwrap();
        self.hub.lines.lock().unwrap().push(self.line.clone());
        self.session.set_remote(Some(self.line.clone()));
    }

    pub fn disconnect(&self) {
        let mut lines = self.hub.lines.lock().unwrap();
        lines.retain(|line| !Arc::ptr_eq(line, &self.line));
        *self.line.machine.lock().unwrap() = None;
        self.line.heard.lock().unwrap().clear();
        self.session.set_remote(None);
    }

    /// The same machine after a restart.
    pub fn restart(self, online: bool) -> Self {
        self.disconnect();
        let (hub, name) = (self.hub.clone(), self.name.clone());
        let (folder, seed) = (self.folder.clone(), self.seed.clone());
        drop(self);
        Self::start(&hub, &name, folder, seed, online)
    }

    /// Hears what the server said meanwhile, as the runtime does.
    pub async fn hear(&self) {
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

    pub async fn say(&self, conversation: &str, words: &str) -> String {
        self.say_in(conversation, words, None, &[]).await
    }

    pub async fn say_in(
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

    pub async fn send(&self, conversation: &str, content: Content) -> String {
        let id = self
            .session
            .queue(conversation, Item::Content { content })
            .unwrap();
        self.session.send_waiting().await.unwrap();
        id
    }

    /// What is in the file of this machine, for what only a test asks.
    pub fn count(&self, sql: &str) -> u64 {
        let db = rusqlite::Connection::open(self.folder.join("chat.db")).unwrap();
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    pub fn messages(&self, conversation: &str) -> Vec<Message> {
        let core = self.session.core();
        core.store.page(conversation, None, 100).unwrap()
    }

    /// What people said in a conversation, oldest first.
    pub fn said(&self, conversation: &str) -> Vec<String> {
        self.messages(conversation)
            .into_iter()
            .filter(|m| m.change.is_none() && !m.deleted)
            .map(|m| format!("{}: {}", m.person, m.text))
            .collect()
    }

    pub fn general(&self) -> String {
        let talks = self.session.core().store.talks().unwrap();
        let main =
            |t: &iii_chat_client::store::Talk| t.conversation.as_ref().is_some_and(|c| c.main);
        talks.into_iter().find(main).unwrap().id
    }

    pub fn unread(&self, conversation: &str) -> (u64, u64) {
        let unread = self
            .session
            .core()
            .store
            .unread(conversation, &self.name)
            .unwrap();
        (unread.messages, unread.mentions)
    }

    pub fn error_of(&self, id: &str) -> Option<String> {
        let outbox = self.session.core().store.outbox().unwrap();
        outbox.into_iter().find(|o| o.id == id)?.error
    }
}

/// Every table of a database, by name.
pub fn tables(db: &rusqlite::Connection) -> Vec<String> {
    let sql = "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'words%'
               AND name NOT LIKE 'sqlite%' ORDER BY name";
    let mut tables = db.prepare(sql).unwrap();
    let names = tables.query_map([], |r| r.get(0)).unwrap();
    names.collect::<rusqlite::Result<_>>().unwrap()
}

/// Makes of a machine's data what the first release would have, had it read the same: without what it did not know, and
/// in its own schema.
pub fn as_the_first_release(folder: &Path) {
    let db = rusqlite::Connection::open(folder.join("chat.db")).unwrap();
    let released = [
        "meta",
        "pins",
        "conversations",
        "threads",
        "messages",
        "taken",
        "reactions",
        "waiting",
        "outbox",
        "uploads",
    ];
    db.execute_batch(
        "DROP INDEX pinned_messages; DROP INDEX message_times; DROP INDEX message_sent;
         DELETE FROM reactions WHERE length(emoji) > 16",
    )
    .unwrap();
    for table in tables(&db) {
        if !released.contains(&table.as_str()) {
            db.execute_batch(&format!("DROP TABLE {table}")).unwrap();
        }
    }
    for column in [
        "messages.also",
        "messages.more",
        "messages.previews",
        "messages.previews_seq",
    ] {
        let (table, column) = column.split_once('.').unwrap();
        db.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN {column}"))
            .unwrap();
    }
    db.execute_batch(
        "DELETE FROM meta WHERE key IN ('read_by', 'features', 'notes_opened', 'activity_from'); PRAGMA user_version = 0",
    )
    .unwrap();
}

/// A second machine of a person, let in from the first by comparing codes.
pub async fn pair(new: &Device, old: &Device) {
    assert_eq!(new.session.enter().await.unwrap(), Stage::NewMachine);
    let shown = new.session.pairing_code().unwrap();
    old.hear().await;
    let ask = old.session.core().asks[0].clone();
    let there = codes::pairing(&old.session.core().own().unwrap().genesis, &ask.machine);
    assert_eq!(shown, there, "both machines show the same code");
    old.session.approve(&ask.machine.id, &there).await.unwrap();
    assert_eq!(new.session.enter().await.unwrap(), Stage::Ready);
}

pub fn people(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

/// An entry of `device`'s person as a later version would sign it. A content is encrypted where it has to be.
pub fn from_later(device: &Device, conversation: &str, body: Value) -> (String, Signed) {
    let known = device.session.conversation(conversation).unwrap();
    let core = device.session.core();
    let (id, machine) = (uuid::Uuid::new_v4().to_string(), core.keys.id());
    let body = if known.kind.sealed() && body["is"] == "open" {
        let (epoch, key) = core.current_key(&known).unwrap().ok().unwrap();
        let context = format!(
            "chat/content/v1|{conversation}|{epoch}|{}|{machine}|{id}",
            core.me
        );
        let plain = body["content"].to_string();
        let (nonce, data) = key.encrypt(&context, plain.as_bytes()).unwrap();
        json!({ "is": "sealed", "epoch": epoch, "nonce": b64(&nonce), "data": b64(&data) })
    } else {
        body
    };
    let entry = json!({ "v": 1, "conversation": conversation, "id": id, "person": core.me,
        "machine": machine, "at": now_ms(), "body": body });
    let signed = Signed::make(&core.keys, ENTRY_DOMAIN, &entry).unwrap();
    (id, signed)
}

pub async fn write_later(device: &Device, conversation: &str, content: Value) -> String {
    let body = json!({ "is": "open", "content": content });
    let (id, signed) = from_later(device, conversation, body);
    let append = json!({ "entry": signed, "keys": [] });
    device.line.call(APPEND, append).await.unwrap();
    id
}
