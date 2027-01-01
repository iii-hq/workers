//! Which team's chat is open, and the task that keeps it so.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use iii_chat_protocol::api::{HELLO_EVERY_SECS, PEOPLE, UNKNOWN};
use iii_chat_protocol::{ChatError, Res, hash};
use iii_sdk::{CallAction, CallRequest, IIIClient};
use serde::Serialize;
use serde_json::json;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::config::ChatClientConfig;
use crate::core::Core;
use crate::events::{ChatEvent, ON_EVENT};
use crate::link::{HERE, Link, NOT_A_MEMBER, Server, ask, plain};
use crate::others::Others;
use crate::personal::{REMIND, SAVED};
use crate::session::{Note, Session, Stage, passing};
use crate::store::{NEWER_DATA, Store, broken};
use crate::uploads::Uploads;
use crate::voice::Recordings;
use crate::{agents, now_ms, remind, things, vault, view};

/// The SDK dials again by itself after 2 s; a look twice a second sees every lost connection.
const WATCH_EVERY: Duration = Duration::from_millis(500);
/// How often the server is asked what is new although it said nothing: an event can be lost.
const SYNC_EVERY: Duration = Duration::from_secs(45);
const RETRY_EVERY: Duration = Duration::from_secs(4);
/// How often it is looked who came and went, and whether a status is over.
const PEOPLE_EVERY: Duration = Duration::from_secs(1);
/// How often it is looked for files that were never sent, besides at each connection.
const SWEEP_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a connection that was cut may take to be back before anybody is told.
const QUIET: Duration = Duration::from_secs(2);
/// More new messages than this at once are read by the page, not sent to it.
const MANY: usize = 60;
/// What came later than this is old news and makes no notification.
const NEWS_MS: i64 = 5 * 60 * 1000;

pub struct Chat {
    pub iii: Arc<IIIClient>,
    pub config: RwLock<ChatClientConfig>,
    open: RwLock<Option<Open>>,
    outside: RwLock<Outside>,
    wake: Notify,
    pub uploads: Uploads,
    pub others: Others,
    pub recordings: Recordings,
}

#[derive(Clone)]
struct Open {
    server: Server,
    folder: PathBuf,
    session: Arc<Session>,
}

/// What is known without a session.
#[derive(Clone, Default)]
struct Outside {
    servers: Vec<Server>,
    looked: bool,
    error: Option<ChatError>,
    max_file_bytes: u64,
}

impl Outside {
    fn left_out(&self) -> bool {
        self.error.as_ref().is_some_and(|e| e.code == NOT_A_MEMBER)
    }
}

/// Where this machine stands, for a page to show the right screen.
#[derive(Debug, Clone, Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Status {
    /// `starting`, `no_team` (join one with an invite), `choose_team`, `blocked` (see `error`), `connecting` (never
    /// connected yet), `new_person` (set the chat up), `new_machine` (let it in from another machine, or with the
    /// recovery code), `refused` (another machine of the person turned it away), `started_over`, `removed`, or `ready`.
    pub stage: String,
    /// The server answers now. Without it, everything here can still be read, and what is written waits.
    pub online: bool,
    pub error: Option<Problem>,
    pub team: Option<TeamRef>,
    /// Every team this machine is on.
    pub teams: Vec<TeamRef>,
    pub me: Option<view::PersonRef>,
    /// The name of this machine in the chat.
    pub machine: String,
    /// Shown while this machine waits to be let in: the other machine shows the same.
    pub pairing_code: Option<String>,
    pub max_file_bytes: u64,
    /// This machine made a recovery code and nobody said that they kept it.
    pub code_not_kept: bool,
    /// In `new_machine`, once the open channels can be read here: how many private conversations of this person open
    /// when the machine is let in. Null when nothing can be read yet.
    pub locked: Option<u32>,
    /// What can be done here: where the server reads, which an older one refuses (in private conversations all of that
    /// can), and with the other workers of this machine.
    pub can: Can,
}

/// The first four are about the open channels, whose server keeps only what it knows, or says that it keeps the rest. The
/// others say whether to show the button at all.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(default)]
pub struct Can {
    pub pins: bool,
    pub bookmarks: bool,
    /// The team's own emoji, which are in the channel everyone is in.
    pub emoji: bool,
    /// Who is active, and what people say of themselves.
    pub people: bool,
    /// Cards of another worker can be added (`chat-client::thing::kinds` says of which).
    pub things: bool,
    /// Voice messages can be recorded. Whether somebody writes the words down is what `chat-client::voice::begin` says.
    pub voice: bool,
    /// A message can be given to an agent.
    pub agents: bool,
}

impl Can {
    fn of(session: &Session, others: &Others) -> Self {
        let new = session.server_does(UNKNOWN);
        Self {
            pins: new,
            bookmarks: new,
            emoji: new,
            people: session.server_does(PEOPLE),
            things: things::any(others),
            voice: true,
            agents: agents::can_run(others),
        }
    }
}

/// What this person's account leads to, for a machine that is on no team yet.
#[derive(Debug, Default, Serialize, schemars::JsonSchema)]
pub struct Found {
    /// The teams with a chat that can be joined without an invite.
    pub teams: Vec<FoundTeam>,
    /// Those that were opened by this call: the person is on them from another machine.
    pub opened: u32,
    /// Nobody is signed in here with an account; who is finds their teams.
    pub sign_in: bool,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct FoundTeam {
    /// `host[:port]`, as in [`TeamRef`].
    pub id: String,
    /// What `chat-client::team::join` takes.
    pub address: String,
    /// What the computer is called that the team is on.
    pub computer: String,
    /// Whose machine it is on.
    pub host: Option<String>,
    /// What the team calls this person when they are on it already.
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct TeamRef {
    /// `host[:port]` of the engine the team is on, or `this-engine`.
    pub id: String,
    /// What the team calls this person.
    pub name: String,
    /// Whose machine it is on.
    pub host: Option<String>,
}

impl From<&Server> for TeamRef {
    fn from(server: &Server) -> Self {
        Self {
            id: server.id.clone(),
            name: server.me.clone(),
            host: server.host.clone(),
        }
    }
}

impl Chat {
    pub fn new(iii: Arc<IIIClient>, config: ChatClientConfig) -> Arc<Self> {
        Arc::new(Self {
            iii,
            config: RwLock::new(config),
            open: RwLock::default(),
            outside: RwLock::default(),
            wake: Notify::new(),
            uploads: Uploads::default(),
            others: Others::default(),
            recordings: Recordings::default(),
        })
    }

    fn opened(&self) -> Option<Open> {
        self.open.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn outside(&self) -> Outside {
        self.outside
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn config(&self) -> ChatClientConfig {
        self.config
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn session(&self) -> Res<Arc<Session>> {
        self.opened().map(|o| o.session).ok_or_else(|| {
            self.outside().error.unwrap_or_else(|| {
                ChatError::new(
                    "NO_TEAM",
                    "This machine is not on a team yet. Join one with an invite.",
                )
            })
        })
    }

    pub fn max_file_bytes(&self) -> u64 {
        match self.outside().max_file_bytes {
            0 => 25 * 1024 * 1024,
            max => max,
        }
    }

    /// Something changed that may let the chat connect, or connect elsewhere.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub fn status(&self) -> Status {
        let outside = self.outside();
        let open = self.opened();
        let stage = match &open {
            Some(_) if outside.left_out() => "blocked",
            Some(open) => match open.session.stage() {
                Stage::Unknown if outside.error.is_some() => "blocked",
                Stage::Unknown => "connecting",
                Stage::NewPerson => "new_person",
                Stage::NewMachine => "new_machine",
                Stage::Ready => "ready",
                Stage::Removed => "removed",
                Stage::StartedOver => "started_over",
                Stage::Refused => "refused",
            },
            None if !outside.looked => "starting",
            None if outside.error.is_some() => "blocked",
            None if outside.servers.is_empty() => "no_team",
            None => "choose_team",
        };
        Status {
            stage: stage.into(),
            online: open.as_ref().is_some_and(|o| o.session.online()),
            error: outside.error.map(|e| Problem {
                code: e.code,
                message: e.message,
            }),
            team: open.as_ref().map(|o| (&o.server).into()),
            teams: outside.servers.iter().map(TeamRef::from).collect(),
            me: open.as_ref().map(|o| {
                let core = o.session.core();
                view::person_ref(&core, &core.me)
            }),
            machine: machine_name(),
            pairing_code: open.as_ref().and_then(|o| o.session.pairing_code()),
            max_file_bytes: self.max_file_bytes(),
            code_not_kept: open
                .as_ref()
                .is_some_and(|o| o.session.code_not_kept().is_ok_and(|(open, _)| open)),
            locked: open.as_ref().and_then(|o| o.session.locked()),
            can: open
                .as_ref()
                .map_or_else(Can::default, |o| Can::of(&o.session, &self.others)),
        }
    }

    pub async fn emit(&self, event: ChatEvent) {
        if !self.iii.is_observed(ON_EVENT) {
            return;
        }
        let call = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(ON_EVENT, json!(event))
        };
        if let Err(error) = self.iii.call(call).await {
            tracing::warn!(%error, "the pages were not told");
        }
    }

    async fn say_status(&self) {
        self.emit(ChatEvent::Status {
            status: Box::new(self.status()),
        })
        .await;
    }

    async fn set_error(&self, error: Option<ChatError>) {
        let changed = {
            let mut outside = self.outside.write().unwrap_or_else(|p| p.into_inner());
            let looked = std::mem::replace(&mut outside.looked, true);
            let same = outside.error.as_ref().map(|e| (&e.code, &e.message))
                == error.as_ref().map(|e| (&e.code, &e.message));
            if let Some(error) = error.as_ref().filter(|_| !same) {
                tracing::warn!(
                    code = error.code,
                    message = error.message,
                    "chat not connected"
                );
            }
            outside.error = error;
            !same || !looked
        };
        if changed {
            self.say_status().await;
        }
    }

    /// The teams of this machine, and the one to open.
    async fn pick(&self) -> Res<Option<Server>> {
        let joined = ask(&self.iii, "identity::servers::list", json!({}), 10_000)
            .await
            .map_err(|_| {
                ChatError::new(
                    "NO_IDENTITY_WORKER",
                    "The identity worker, which knows this machine's teams, does not answer. It may be starting.",
                )
            })?;
        let mut servers: Vec<Server> = joined["servers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                Some(Server {
                    id: row["server"].as_str()?.to_owned(),
                    url: row["url"].as_str()?.to_owned(),
                    me: row["name"].as_str()?.to_owned(),
                    host: row["host"].as_str().map(str::to_owned),
                })
            })
            .collect();
        // The chat itself may be on this engine.
        if ask(&self.iii, "chat-server::status", json!({}), 5_000)
            .await
            .is_ok()
        {
            let team = ask(&self.iii, "identity::team::get", json!({}), 10_000)
                .await
                .map_err(plain)?;
            match team["host"].as_str().filter(|host| !host.is_empty()) {
                Some(host) => servers.push(Server {
                    id: HERE.into(),
                    url: String::new(),
                    me: host.to_owned(),
                    host: Some(host.to_owned()),
                }),
                None if servers.is_empty() => {
                    return Err(ChatError::new(
                        "NO_TEAM_HERE",
                        "The team's chat is on this machine, and the team is not set up yet. Say what the team calls you and the address the others reach this engine at.",
                    ));
                }
                None => {}
            }
        }
        let wanted = self.config().server;
        let one = match servers.as_slice() {
            [one] => Some(one.clone()),
            many => many.iter().find(|s| s.id == wanted).cloned(),
        };
        let mut outside = self.outside.write().unwrap_or_else(|p| p.into_inner());
        outside.servers = servers;
        Ok(one)
    }

    fn place(server: &Server) -> String {
        format!("{} {}", server.id, server.me)
    }

    fn folder(&self, server: &Server) -> PathBuf {
        let safe = |c: char| if c.is_ascii_alphanumeric() { c } else { '-' };
        let name: String = server.id.chars().map(safe).collect();
        let mark: String = hash(&[Self::place(server).as_bytes()])
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(10)
            .collect();
        self.config().folder().join(format!("{name}-{mark}"))
    }

    /// Opens what this machine has of a team's chat. `renew`: with new keys, as a machine the team never saw.
    async fn open_session(self: &Arc<Self>, server: &Server, renew: bool) -> Res<()> {
        let keys = vault::keys(&self.iii, &Self::place(server), renew).await?;
        let folder = self.folder(server);
        let store = Store::open(&folder).map_err(|error| match error.to_string() {
            reason if reason == NEWER_DATA => ChatError::new("NEWER_DATA", reason),
            _ => broken(error),
        })?;
        let (send, notes) = unbounded_channel();
        let core = Core::new(store, server.me.clone(), keys);
        let session = Arc::new(Session::new(core, machine_name(), send));
        tokio::spawn(tell(self.clone(), Arc::downgrade(&session), notes));
        tokio::spawn(follow_people(Arc::downgrade(&session)));
        tokio::spawn(remind::keep(self.clone(), Arc::downgrade(&session)));
        *self.open.write().unwrap_or_else(|p| p.into_inner()) = Some(Open {
            server: server.clone(),
            folder,
            session,
        });
        Ok(())
    }

    fn close_session(&self) -> bool {
        let open = self.open.write().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(open) = &open {
            open.session.set_remote(None);
        }
        open.is_some()
    }

    /// Looks where this person's account leads, and opens the chats they are in from another machine. Not one they left
    /// here: that one is only shown.
    pub async fn find(&self) -> Res<Found> {
        let look = json!({ "having": "chat-server::status" });
        let answer = match ask(&self.iii, "identity::servers::find", look, 60_000).await {
            Err(error) if error.code() == Some("SIGN_IN_REQUIRED") => {
                return Ok(Found {
                    sign_in: true,
                    ..Found::default()
                });
            }
            Err(error) if error.code() == Some("NO_ACCOUNT") => return Ok(Found::default()),
            Err(error) if error.code() == Some("function_not_found") => {
                return Err(ChatError::new(
                    "NO_IDENTITY",
                    "The identity worker of this machine is not running, or is too old to look for teams. Start it, or update it.",
                ));
            }
            answer => answer.map_err(plain)?,
        };
        let mut found = Found::default();
        for row in answer["teams"].as_array().into_iter().flatten() {
            let text = |field: &str| row[field].as_str().map(str::to_owned);
            let (Some(id), Some(address)) = (text("server"), text("url")) else {
                continue;
            };
            let team = FoundTeam {
                computer: text("computer").unwrap_or_else(|| id.clone()),
                host: text("host"),
                name: text("name"),
                id,
                address,
            };
            if team.name.is_none() || row["left"] == true {
                found.teams.push(team);
                continue;
            }
            let join = json!({ "url": team.address, "unasked": true });
            match ask(&self.iii, "identity::join", join, 60_000).await {
                Ok(_) => found.opened += 1,
                // Another page here was faster.
                Err(error) if error.code() == Some("ALREADY_JOINED") => found.opened += 1,
                Err(error) => {
                    tracing::warn!(team = team.id, %error, "a team of this person did not open");
                    found.teams.push(team);
                }
            }
        }
        if found.opened > 0 {
            self.wake();
        }
        Ok(found)
    }

    /// The link that opens this chat for everybody with an account on the team's server, or none when it takes invites
    /// only.
    pub async fn link(&self) -> Res<Option<String>> {
        let open = self.opened().ok_or_else(crate::session::offline)?;
        let of = match open.server.id.as_str() {
            HERE => json!({}),
            server => json!({ "server": server }),
        };
        let team = ask(&self.iii, "identity::team::get", of, 30_000)
            .await
            .map_err(plain)?;
        let accounts = team["accounts"].as_str().is_some_and(|a| !a.is_empty());
        let url = team["url"].as_str().filter(|_| accounts);
        Ok(url.map(link_to))
    }

    /// This machine was removed and comes back as a new one, or the person started over elsewhere.
    pub async fn come_back(self: &Arc<Self>) -> Res<()> {
        let open = self.opened().ok_or_else(crate::session::offline)?;
        match open.session.stage() {
            Stage::Removed | Stage::Refused => {
                self.close_session();
                self.open_session(&open.server, true).await?;
                self.wake();
                Ok(())
            }
            Stage::StartedOver => open.session.accept_start_over().await,
            _ => Err(ChatError::invalid("this machine is not out of the chat")),
        }
    }

    /// Leaves the team on this machine and deletes what it kept of its chat.
    pub async fn leave(&self) -> Res<()> {
        let open = self
            .opened()
            .ok_or_else(|| ChatError::new("NO_TEAM", "This machine is not on a team."))?;
        if open.server.id == HERE {
            return Err(ChatError::invalid("the team's chat is on this machine"));
        }
        // Without a connection it goes all the same; the person then removes it on another machine.
        if let Err(error) = open.session.say_it_goes().await {
            tracing::debug!(%error, "the other machines were not told that this one goes");
        }
        ask(
            &self.iii,
            "identity::leave",
            json!({ "server": open.server.id }),
            20_000,
        )
        .await
        .map_err(plain)?;
        self.close_session();
        open.session.core().store.wipe(None)?;
        if let Err(error) = std::fs::remove_dir_all(&open.folder) {
            tracing::warn!(%error, "the folder of a team this machine left is still there");
        }
        // Last: until here, a machine that is still on the team could need them.
        let forgot = vault::forget(&self.iii, &Self::place(&open.server)).await;
        self.wake();
        forgot
    }

    /// Keeps the chosen team's chat open and connected.
    pub async fn run(self: Arc<Self>) {
        loop {
            match self.step().await {
                Ok(true) => continue,
                Ok(false) => {}
                // Who is not on the team any more stays so until the server lets them in: down for a moment, it says nothing.
                Err(error) if passing(&error) && self.outside().left_out() => {}
                Err(error) => self.set_error(Some(error)).await,
            }
            tokio::select! {
                () = self.wake.notified() => {}
                () = tokio::time::sleep(RETRY_EVERY) => {}
            }
        }
    }

    /// One connection, from the choice of the team to its end. True when the next can begin at once.
    async fn step(self: &Arc<Self>) -> Res<bool> {
        let Some(server) = self.pick().await? else {
            if self.close_session() {
                self.say_status().await;
            }
            self.set_error(None).await;
            return Ok(false);
        };
        let open = match self.opened().filter(|o| o.server == server) {
            Some(open) => open,
            None => {
                self.close_session();
                self.open_session(&server, false).await?;
                self.say_status().await;
                self.opened().expect("it was opened")
            }
        };
        let session = open.session;
        let mut opened = Link::open(&self.iii, &server).await?;
        loop {
            let (link, welcome, events) = opened;
            self.outside
                .write()
                .unwrap_or_else(|p| p.into_inner())
                .max_file_bytes = welcome.max_file_bytes;
            session.set_features(&welcome.features)?;
            session.set_remote(Some(link.clone()));
            let since = Instant::now();
            let over = self
                .stay(&server, &session, &link, &welcome.boot, events)
                .await;
            let cut = over.is_err() && !link.connected();
            link.close().await;
            // A proxy can end every session after an hour. The next one begins at once, and only one that does not is
            // told; one that was cut right away waits, or this would dial without a pause.
            if !cut || since.elapsed() < RETRY_EVERY {
                session.set_remote(None);
                return over.map(|()| true);
            }
            let next = Link::open(&self.iii, &server);
            tokio::pin!(next);
            let next = tokio::select! {
                next = &mut next => next,
                () = tokio::time::sleep(QUIET) => {
                    session.set_remote(None);
                    next.await
                }
            };
            opened = match next {
                Ok(next) => next,
                Err(error) => {
                    session.set_remote(None);
                    return Err(error);
                }
            };
        }
    }

    /// Follows the server until the connection is over, or another team was chosen.
    async fn stay(
        &self,
        server: &Server,
        session: &Arc<Session>,
        link: &Arc<Link>,
        boot: &str,
        mut events: UnboundedReceiver<iii_chat_protocol::api::Event>,
    ) -> Res<()> {
        self.settle(session, true).await?;
        self.set_error(None).await;
        self.say_status().await;
        let mut watch = tokio::time::interval(WATCH_EVERY);
        watch.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let (mut hello, mut sync) = (Instant::now(), Instant::now());
        let mut again = true;
        let mut swept: Option<Instant> = None;
        // When what the person keeps may go out: after an error, not at once again.
        let mut own = Instant::now();
        loop {
            tokio::select! {
                () = self.wake.notified() => {
                    let open = self.opened().is_some_and(|o| Arc::ptr_eq(&o.session, session));
                    if !open || self.pick().await?.as_ref() != Some(server) {
                        return Ok(());
                    }
                }
                event = events.recv() => {
                    let Some(event) = event else { return Ok(()) };
                    let ready = session.stage() == Stage::Ready;
                    let reads = ready || session.locked().is_some();
                    if !reads || !session.hear(event)? {
                        self.settle(session, !ready).await?;
                    }
                }
                _ = watch.tick() => {
                    if !link.connected() {
                        return Err(crate::session::offline());
                    }
                    if hello.elapsed() >= Duration::from_secs(HELLO_EVERY_SECS) {
                        if link.hello().await?.boot != boot {
                            // The server restarted: what it said meanwhile was not heard.
                            return Ok(());
                        }
                        hello = Instant::now();
                    }
                    if sync.elapsed() >= SYNC_EVERY {
                        self.settle(session, session.stage() != Stage::Ready).await?;
                        sync = Instant::now();
                    }
                    // Beside the rest, a page at a time. What fails is tried with the next connection.
                    if again {
                        again = session.read_again().await.unwrap_or_else(|error| {
                            tracing::warn!(%error, "a conversation is read again later");
                            false
                        });
                    }
                    if session.stage() == Stage::Ready
                        && swept.is_none_or(|at| at.elapsed() >= SWEEP_EVERY)
                    {
                        swept = Some(Instant::now());
                        let session = session.clone();
                        tokio::spawn(async move {
                            if let Err(error) = session.sweep().await {
                                tracing::debug!(%error, "what was not sent goes later");
                            }
                        });
                    }
                    let due = session.clone();
                    tokio::spawn(async move {
                        if let Err(error) = due.send_due().await {
                            tracing::debug!(%error, "what is due is tried again");
                        }
                    });
                    if own <= Instant::now()
                        && let Err(error) = session.personal().send(now_ms()).await
                    {
                        tracing::warn!(%error, "what the person keeps goes out later");
                        own = Instant::now() + SYNC_EVERY;
                    }
                }
            }
        }
    }

    /// Reads what is new, or finds out again how far this machine is in.
    async fn settle(&self, session: &Session, enter: bool) -> Res<()> {
        if !enter {
            match session.sync().await {
                Err(error) if error.code.starts_with("MACHINE_") => {}
                other => return other,
            }
        }
        session.enter().await.map(drop)
    }
}

/// Opens Team chat on the machine it is clicked on, which asks whether to join this team. The page makes the same one
/// (`linkTo` in ui/src/team.ts).
fn link_to(address: &str) -> String {
    crate::links::page(&json!({ "join": address }))
}

/// Sends the outbox now if it can; what can not go now goes with the next connection.
pub async fn send(session: &Session) -> Res<()> {
    match session.send_waiting().await {
        Err(error) if passing(&error) => Ok(()),
        other => other,
    }
}

/// Tells the server what was read, if it can be reached; the next sync does it otherwise.
pub async fn told(session: &Session) {
    if let Err(error) = session.tell_read_marks().await {
        tracing::debug!(%error, "the read marks go out later");
    }
}

/// Follows who is around while this team is open. By itself, so that it never holds up the messages.
async fn follow_people(session: std::sync::Weak<Session>) {
    loop {
        tokio::time::sleep(PEOPLE_EVERY).await;
        let Some(session) = session.upgrade() else {
            return;
        };
        if let Err(error) = session.follow_people(now_ms()).await {
            tracing::debug!(%error, "who is around is asked for again");
            tokio::time::sleep(RETRY_EVERY).await;
        }
    }
}

/// Tells the pages what changed, several changes at a time.
async fn tell(
    chat: Arc<Chat>,
    session: std::sync::Weak<Session>,
    mut notes: UnboundedReceiver<Note>,
) {
    while let Some(first) = notes.recv().await {
        // What comes in the same moment goes out together.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let mut all = vec![first];
        while let Ok(note) = notes.try_recv() {
            all.push(note);
        }
        let (mut status, mut lists, mut emoji) = (false, false, false);
        let mut messages: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut arrived = Vec::new();
        let mut machines = Vec::new();
        let mut typing = Vec::new();
        let mut personal = BTreeSet::new();
        let mut around = BTreeSet::new();
        let mut held = BTreeSet::new();
        for note in all {
            match note {
                Note::Status => status = true,
                Note::Lists => lists = true,
                Note::Messages { conversation, ids } => {
                    lists = true;
                    messages.entry(conversation).or_default().extend(ids);
                }
                Note::Typing {
                    conversation,
                    thread,
                    person,
                } => typing.push((conversation, thread, person)),
                Note::Emoji => emoji = true,
                Note::Personal { keys } => personal.extend(keys),
                Note::People { people } => around.extend(people),
                Note::Arrived { ids } => arrived.extend(ids),
                Note::Held {
                    conversation,
                    thread,
                } => drop(held.insert((conversation, thread))),
                Note::Machine { name, waiting } => {
                    lists = true;
                    machines.push(ChatEvent::Machine { name, waiting });
                }
            }
        }
        if status {
            chat.say_status().await;
        }
        let events = {
            let Some(session) = session.upgrade() else {
                return;
            };
            let since = session.since().max(now_ms() - NEWS_MS);
            let core = session.core();
            let mut events = machines;
            // A message shows that it is saved, and its reminder, which is under its id.
            let own = |key: &String| {
                let id = key.strip_prefix(SAVED).or(key.strip_prefix(REMIND));
                id.map(str::to_owned)
            };
            for id in personal.iter().filter_map(own) {
                if let Ok(Some(message)) = core.store.message(&id) {
                    let of = messages.entry(message.conversation).or_default();
                    of.insert(message.id);
                }
            }
            for (conversation, ids) in messages {
                if ids.len() > MANY {
                    events.push(ChatEvent::Reload { conversation });
                    continue;
                }
                match view::messages(&core, &conversation, &ids) {
                    Ok((messages, gone)) => events.push(ChatEvent::Messages {
                        conversation,
                        messages,
                        gone,
                    }),
                    Err(error) => tracing::warn!(%error, "messages could not be shown"),
                }
            }
            if lists {
                events.push(ChatEvent::Lists);
            }
            if emoji {
                events.push(ChatEvent::Emoji);
            }
            if !personal.is_empty() {
                let many = personal.len() > MANY;
                let keys = personal.into_iter().filter(|_| !many).collect();
                events.push(ChatEvent::Personal { keys });
            }
            for (conversation, thread, person) in typing {
                events.push(ChatEvent::Typing {
                    conversation,
                    thread,
                    person: view::person_ref(&core, &person),
                });
            }
            for (conversation, thread) in held {
                events.push(ChatEvent::Held {
                    conversation,
                    thread,
                });
            }
            let people: Vec<_> = around
                .iter()
                .filter_map(|name| view::person(&core, name))
                .collect();
            if !people.is_empty() {
                events.push(ChatEvent::People { people });
            }
            let news = view::news(&core, &arrived, since);
            events.extend(news.unwrap_or_default());
            events
        };
        for event in events {
            chat.emit(event).await;
        }
    }
}

/// What this computer is called, for a person to tell their machines apart.
pub fn machine_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let run = |program: &str, args: &[&str]| {
            let out = std::process::Command::new(program)
                .args(args)
                .output()
                .ok()?;
            let name = String::from_utf8(out.stdout).ok()?;
            let name = name.trim().trim_end_matches(".local").to_owned();
            (out.status.success() && !name.is_empty()).then_some(name)
        };
        std::env::var("III_CHAT_MACHINE_NAME")
            .ok()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| run("scutil", &["--get", "ComputerName"]))
            .or_else(|| run("hostname", &[]))
            .unwrap_or_else(|| "This machine".into())
            .chars()
            .filter(|c| !c.is_control())
            .take(60)
            .collect()
    })
    .clone()
}
