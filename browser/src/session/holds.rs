//! Who has each page (`crate::holder`), put to work: agents are told, observers
//! hear of it and of how many questions of the page wait, and what ends by itself
//! ends.

use std::collections::HashSet;
use std::sync::Weak;
use std::time::Duration;

use tokio::sync::{Notify, watch};

use crate::caller::{Caller, Names};
use crate::events::{HandoffRequestedEvent, HandoffResolvedEvent};
use crate::field::By;
use crate::functions::handoff::{WaitingHandoff, resolved_via};
use crate::holder::words::{self, Owner};
use crate::holder::{Deed, Held, Holder, HolderKind, Holds, How, Now, Place, Untold, Who};

use super::*;

/// How often what ends by itself is looked for.
const TICK: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Holding {
    /// No other lock is taken while this one is held. What begins for a tab
    /// begins with the lock of the tabs around it (`Sessions::of_tab`).
    holds: Mutex<Holds>,
    pub changed: watch::Sender<()>,
    /// A conversation rests that `message` waits for.
    pub turns: watch::Sender<()>,
    names: Arc<Names>,
    /// More or fewer questions of some page wait (`crate::field::ask`).
    pub asks: Arc<Notify>,
    /// What was last told of each tab. Kept while its state is read and told, so
    /// that an older one is never told last.
    pub telling: tokio::sync::Mutex<HashMap<String, Shown>>,
}

/// What `browser::on-session-updated` says of a tab that the keeper looks after.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Shown {
    /// Without its step: those are told on their own.
    pub holder: Option<Holder>,
    pub asks: u32,
}

/// What the keeper has told of already.
#[derive(Default)]
struct Told {
    /// The state of what a person has that whoever waits was told of.
    rev: u64,
    /// The same as `tabs.json` has it.
    saved: u64,
    /// Holds that are over, whose agents wait to hear so.
    over: Vec<u64>,
}

/// An agent's act, until this is gone.
pub struct Act {
    sessions: Arc<Sessions>,
    tab: String,
    turn: u64,
}

/// An agent's leave for an act, from when its call came. An act that waited needs
/// it once more as it begins.
#[derive(Clone)]
pub struct Leave {
    sessions: Arc<Sessions>,
    tab: Option<String>,
    profile: Option<String>,
    times: u64,
}

impl Leave {
    /// Not once a person took the page, or was asked for something there, even
    /// when that is over: they must not find it done then.
    pub fn is_good(&self) -> bool {
        if let Some(profile) = &self.profile {
            let tabs = self.sessions.list_tabs();
            let holds = self.sessions.holds();
            return !tabs.iter().any(|tab| {
                tab.profile_id() == profile.as_str() && holds.held_since(&tab.id, self.times)
            });
        }
        let (tab, times) = (self.tab.as_deref(), self.times);
        !self.sessions.holds().came_since(tab, times)
    }
}

impl Drop for Act {
    fn drop(&mut self) {
        let mut holds = self.sessions.holds();
        holds.acted(&self.tab, self.turn, Now::read());
    }
}

impl Tab {
    pub fn place(&self) -> Place {
        Place {
            url: self.url(),
            title: self.title(),
        }
    }
}

impl Sessions {
    pub(super) fn holds(&self) -> std::sync::MutexGuard<'_, Holds> {
        self.holding.holds.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Change who has what, and let everybody who waits for it know.
    fn change<R>(&self, change: impl FnOnce(&mut Holds, Now) -> R) -> R {
        let changed = change(&mut self.holds(), Now::read());
        self.holding.changed.send_replace(());
        changed
    }

    /// The same for a tab that is there. A tab that closes leaves the list, and
    /// then what began for it ends (`remove_tab`): with the lock of the list held,
    /// nothing begins for one that is gone, which nothing would end but time.
    fn of_tab<R>(&self, tab: &str, with: impl FnOnce(&mut Holds, Now) -> R) -> Option<R> {
        let tabs = self.tabs.lock().unwrap_or_else(|p| p.into_inner());
        let is_there = tabs.iter().any(|other| other.id == tab);
        is_there.then(|| with(&mut self.holds(), Now::read()))
    }

    fn change_of_tab<R>(&self, tab: &str, with: impl FnOnce(&mut Holds, Now) -> R) -> Option<R> {
        let changed = self.of_tab(tab, with)?;
        self.holding.changed.send_replace(());
        Some(changed)
    }

    // -----------------------------------------------------------------------
    // Agents

    /// Whose agent calls: that of the conversation the call names, or of the one
    /// that opened the tab.
    pub fn agent_of(&self, caller: &Caller, tab: &str) -> Who {
        self.holding.names.said(caller);
        let of_tab = || self.tab(tab)?.conversation_id.clone();
        caller.conversation.clone().or_else(of_tab)
    }

    /// An agent acts in a page from now on, unless a person has it.
    pub fn agent_acts(
        self: &Arc<Self>,
        tab: &str,
        who: &Who,
    ) -> Result<Option<(Act, Leave)>, Held> {
        if self.unseen_tab(tab) {
            return Ok(None);
        }
        let Some(begun) = self.of_tab(tab, |holds, now| holds.acts(tab, who, now)) else {
            // Whatever calls for a tab that is not there fails by itself.
            return Ok(None);
        };
        let begun = begun?;
        if begun.is_new {
            self.holding.changed.send_replace(());
        }
        let act = Act {
            sessions: self.clone(),
            tab: tab.to_string(),
            turn: begun.turn,
        };
        let leave = Leave {
            sessions: self.clone(),
            tab: Some(tab.to_string()),
            profile: None,
            times: begun.times,
        };
        Ok(Some((act, leave)))
    }

    /// An agent clears one profile. A private page counts in the default one.
    pub fn agent_acts_in_profile(self: &Arc<Self>, profile: &str) -> Option<Leave> {
        let leave = Leave {
            sessions: self.clone(),
            tab: None,
            profile: Some(profile.to_string()),
            times: self.holds().times(),
        };
        leave.is_good().then_some(leave)
    }

    pub fn agent_looks(&self, tab: &str, who: &Who) {
        if !self.unseen_tab(tab) {
            self.holds().looks(tab, who, Now::read());
        }
    }

    pub fn held(&self, tab: &str) -> Option<Held> {
        self.holds().held(tab)
    }

    pub fn is_held(&self, tab: &str) -> bool {
        self.holds().is_held(tab)
    }

    /// Whether a person has a page of any tab, a private one too.
    pub fn any_held_in(&self, profile: Option<&str>) -> bool {
        let tabs = self.list_tabs();
        let holds = self.holds();
        tabs.iter()
            .any(|tab| profile.is_none_or(|id| id == tab.profile_id()) && holds.is_held(&tab.id))
    }

    /// What an agent has to know of a person who used the page since its last
    /// answer. True: they did something.
    pub fn news(&self, tab: &str, who: &Who) -> (bool, Option<String>) {
        let news = self.of_tab(tab, |holds, now| {
            // Once it is over it is all told at once.
            if let Some(held) = holds.held(tab) {
                return (false, Some(words::meanwhile(tab, &held, now.ms)));
            }
            let news = words::news(holds.news(tab, who));
            (news.is_some(), news)
        });
        news.unwrap_or_default()
    }

    /// What an agent reads whose act is not done.
    pub async fn refusal(&self, tab: &str, held: &Held, who: &Who) -> String {
        let of_tab = self.tab(tab).and_then(|tab| tab.conversation_id.clone());
        let owners: Vec<&String> = held.of.iter().chain(&of_tab).collect();
        let names = &self.holding.names;
        let ids = owners.iter().copied().chain(who).cloned().collect();
        names.look_up(&self.iii, ids).await;
        // A sub-agent is part of the conversation that a person sees.
        let same = |a: &String, b: &String| a == b || names.of(a).id == names.of(b).id;
        let owner = match (who, owners.first()) {
            (_, None) => Owner::Nobody,
            (Some(who), Some(_)) if owners.iter().any(|owner| same(owner, who)) => Owner::Yours,
            (_, Some(owner)) => match names.of(owner).name {
                Some(name) => Owner::Of(name),
                None => Owner::Another,
            },
        };
        // Any other is told to go elsewhere.
        if matches!(owner, Owner::Yours | Owner::Nobody) {
            self.stops(tab, who, &held.id);
        }
        words::refused(tab, held, &owner, who.is_some(), now_ms())
    }

    /// See `Holds::hears`.
    pub fn hears(&self, tab: &str, who: &Who) {
        self.of_tab(tab, |holds, _| holds.hears(tab, who));
    }

    /// See `Holds::stops`.
    pub fn stops(&self, tab: &str, who: &Who, held: &str) {
        if !self.unseen_tab(tab) {
            self.change_of_tab(tab, |holds, now| holds.stops(tab, who, held, now));
        }
    }

    // -----------------------------------------------------------------------
    // Persons

    pub fn person_did(&self, tab: &str, deed: Deed) {
        self.of_tab(tab, |holds, now| holds.did(tab, deed, now));
    }

    /// A person takes a page: no agent acts in it until they give it back. False
    /// when the tab is closed.
    pub fn take(&self, tab: &Tab, viewer_id: &str) -> bool {
        let (place, of) = (tab.place(), &tab.conversation_id);
        let taken = self.change_of_tab(&tab.id, |holds, now| {
            holds.take(&tab.id, viewer_id, of, place, now);
        });
        if taken.is_none() {
            return false;
        }
        // Before their screen says that they have it: a worker that starts again
        // right now must know.
        if let Some(page) = self.get(&tab.id) {
            page.painting.changed.notify_one();
        }
        if tab.persists() {
            self.persist();
        }
        tracing::info!(session_id = %tab.id, viewer_id, "a person took the page");
        true
    }

    /// False when nobody had taken it.
    pub fn give_back(&self, tab: &str) -> bool {
        let given = self.change(|holds, now| holds.give_back(tab, now));
        if given {
            tracing::info!(session_id = tab, "the person gave the page back");
        }
        given
    }

    pub fn holder(&self, tab: &str) -> Option<Holder> {
        let holder = self.holds().holder(tab)?;
        // A step is of whoever acts: a sub-agent, and not the conversation it is
        // part of, which is the one that is shown.
        let who = holder.conversation.as_ref().map(|agent| agent.id.clone());
        let mut holder = self.named(holder);
        if holder.kind == HolderKind::Agent {
            holder.step = self.tab(tab).and_then(|tab| tab.newest_step_of(&who));
        }
        Some(holder)
    }

    /// With the conversation that a person sees for it. Whatever goes by the id of
    /// who acts reads it before this.
    fn named(&self, mut holder: Holder) -> Holder {
        if let Some(conversation) = &mut holder.conversation {
            *conversation = self.holding.names.of(&conversation.id);
        }
        holder
    }

    /// Who has the page, by the id of who acts.
    fn agent_in(&self, tab: &str) -> Option<String> {
        let holder = self.holds().holder(tab)?;
        Some(holder.conversation?.id)
    }

    pub(super) fn shown(&self, tab: &str) -> Shown {
        let holder = self.holds().holder(tab);
        Shown {
            holder: holder.map(|holder| self.named(holder)),
            asks: self.asks(tab),
        }
    }

    /// How many questions of the page wait for whoever watches it.
    pub fn asks(&self, tab: &str) -> u32 {
        self.get(tab).map_or(0, |session| session.asks().count())
    }

    pub fn names(&self) -> &Arc<Names> {
        &self.holding.names
    }

    /// Ask for the names that a list of the tabs shows. Back once those that
    /// were never asked for are there, or soon.
    pub async fn name_conversations(&self, tabs: &[Arc<Tab>]) {
        let mut ids: HashSet<String> = HashSet::new();
        for tab in tabs {
            ids.extend(self.agent_in(&tab.id));
            ids.extend(tab.conversation_id.clone());
        }
        let ids = ids.into_iter().collect();
        self.holding.names.look_up(&self.iii, ids).await;
    }

    // -----------------------------------------------------------------------
    // What an agent asks a person for

    /// See `Holds::ask`. None when the tab is closed.
    pub fn ask_person(
        &self,
        tab: &Tab,
        who: &Who,
        instructions: &str,
        confirm_label: &str,
    ) -> Option<(String, bool)> {
        let place = tab.place();
        self.change_of_tab(&tab.id, |holds, now| {
            holds.ask(&tab.id, who, instructions, confirm_label, place, now)
        })
    }

    /// What waits on a tab for a person, oldest first.
    pub fn waiting_handoffs(&self, tab: &str) -> Vec<WaitingHandoff> {
        let waiting = self.holds().requests(tab).into_iter();
        let waiting = waiting.map(|(asked, since)| WaitingHandoff {
            handoff_id: asked.handoff_id,
            instructions: asked.instructions,
            confirm_label: asked.confirm_label,
            timestamp: since,
        });
        waiting.collect()
    }

    /// See `Holds::confirm`.
    pub fn confirm_handoff(
        &self,
        handoff_id: Option<&str>,
        tab: Option<&str>,
        by: Option<&Who>,
        how: How,
    ) -> Option<String> {
        self.change(|holds, now| holds.confirm(handoff_id, tab, by, how, now))
    }

    /// Read what a person has, for as long as `wait` takes: back once `over`
    /// says so.
    pub async fn until_holds<R>(&self, mut over: impl FnMut(&mut Holds) -> Option<R>) -> R {
        let mut changed = self.holding.changed.subscribe();
        loop {
            changed.borrow_and_update();
            if let Some(over) = over(&mut self.holds()) {
                return over;
            }
            // `self` has the sender.
            let _ = changed.changed().await;
        }
    }

    pub fn read_holds<R>(&self, read: impl FnOnce(&mut Holds) -> R) -> R {
        read(&mut self.holds())
    }

    /// A call of this agent waits for a page as long as what this returns is kept.
    /// `handoff_id`: for a request.
    pub fn waits_for(self: &Arc<Self>, tab: &str, who: &Who, handoff_id: Option<&str>) -> Waits {
        self.holds().waits(tab, who, handoff_id);
        Waits {
            sessions: self.clone(),
            tab: tab.to_string(),
            who: who.clone(),
            handoff_id: handoff_id.map(str::to_string),
        }
    }

    // -----------------------------------------------------------------------
    // Tabs that come and go

    pub(super) fn tab_opened_by(&self, tab: &str, agent: &Who) {
        if !self.unseen_tab(tab) {
            self.change_of_tab(tab, |holds, now| holds.opened(tab, agent, now));
        }
    }

    pub(super) fn window_opened(&self, tab: &str, opener: &str, by: By) {
        let for_agent = by == By::Agent && self.tab(tab).is_some_and(|t| self.open_to_agents(&t));
        self.change_of_tab(tab, |holds, now| holds.window(tab, opener, for_agent, now));
    }

    /// Back once a tab may close whose time is over. None: it is closed.
    pub(super) async fn when_it_may_expire(sessions: &Weak<Self>, tab: &str) -> Option<Arc<Self>> {
        loop {
            let there = sessions.upgrade()?;
            let mut changed = there.holding.changed.subscribe();
            let stays = there.of_tab(tab, |holds, now| holds.stays(tab, now))?;
            if stays.is_some_and(|stays| stays.is_zero()) {
                return Some(there);
            }
            // The registry is not kept for this.
            drop(there);
            match stays {
                // Its clock may be ahead of this one.
                Some(left) => tokio::time::sleep(left.min(TICK)).await,
                None => changed.changed().await.ok()?,
            }
        }
    }

    /// A handoff may be waiting for the person who still has the page.
    pub(crate) async fn until_hidden(&self, tab: &str, also: Option<&str>) {
        let mut changed = self.holding.changed.subscribe();
        loop {
            changed.borrow_and_update();
            if self.unseen_tab(tab) || also.is_some_and(|id| self.unseen_tab(id)) {
                return;
            }
            let _ = changed.changed().await;
        }
    }

    pub(super) fn close_to_agents(&self, tab: &str) {
        self.change(|holds, now| holds.screens_only(tab, now));
    }

    pub(super) fn tab_gone(&self, tab: &str) {
        self.change(|holds, now| holds.gone(tab, now));
    }

    pub(super) fn kept(&self, tab: &Tab) -> Option<Kept> {
        self.holds().kept(&tab.id)
    }

    pub(super) fn restore_hold(&self, tab: &str, kept: Kept) {
        self.holds().restore(tab, kept);
    }

    // -----------------------------------------------------------------------
    // The keeper

    /// Tell who has what as it changes, in order, and end what ends by itself,
    /// for as long as the registry lives. Nothing to do outside a runtime (unit
    /// tests that only build the registry).
    pub(super) fn spawn_holds_keeper(self: &Arc<Self>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut changed = self.holding.changed.subscribe();
        let (names, asks) = (self.holding.names.clone(), self.holding.asks.clone());
        let sessions = Arc::downgrade(self);
        runtime.spawn(async move {
            let mut told = Told::default();
            loop {
                let Some(sessions) = sessions.upgrade() else {
                    return;
                };
                changed.borrow_and_update();
                sessions.keep_holds(&mut told).await;
                let is_idle = {
                    let holds = sessions.holds();
                    holds.is_idle() && holds.rev() == told.saved
                };
                drop(sessions);
                tokio::select! {
                    other = changed.changed() => if other.is_err() {
                        return;
                    },
                    () = names.changed.notified() => {}
                    () = asks.notified() => {}
                    () = tokio::time::sleep(TICK), if !is_idle => {}
                }
            }
        });
    }

    async fn keep_holds(self: &Arc<Self>, told: &mut Told) {
        let live = self.live_sessions();
        let shown = live.iter().filter(|session| session.is_on_a_screen());
        let shown: HashSet<String> = shown.map(|session| session.id.clone()).collect();
        let (untold, freed, rev) = {
            let mut holds = self.holds();
            holds.pass(&shown, Now::read());
            (holds.untold(), holds.freed(), holds.rev())
        };
        // A page that no person has any more may sleep.
        for tab in freed.iter().filter_map(|id| self.tab(id)) {
            tab.rearm_idle();
        }
        // Once more in the next round when it can't be written.
        if told.saved != rev && self.persist() {
            told.saved = rev;
        }
        if told.rev != rev {
            told.rev = rev;
            // Whoever waits for what ended by itself just now.
            self.holding.changed.send_replace(());
        }
        for untold in untold {
            match untold {
                Untold::Free(hold) => told.over.push(hold),
                untold => self.tell(untold).await,
            }
        }
        // A worker that starts again must not find a hold whose agents were told
        // that it is over, and tell them again.
        if told.saved == rev {
            for hold in told.over.drain(..) {
                self.write_to_the_stopped(hold);
            }
        }
        let tabs = self.list_tabs();
        let mut ids = Vec::new();
        for tab in &tabs {
            ids.extend(self.agent_in(&tab.id));
            let shown = self.shown(&tab.id);
            let is_told = {
                let told = self.holding.telling.lock().await;
                let told = told.get(&tab.id);
                told.map_or(shown == Shown::default(), |told| *told == shown)
            };
            if !is_told {
                self.emit_updated(tab).await;
            }
        }
        let mut telling = self.holding.telling.lock().await;
        telling.retain(|id, _| self.tab(id).is_some());
        drop(telling);
        // Not waited for: `Names::changed` brings the keeper back.
        let (names, iii) = (self.holding.names.clone(), self.iii.clone());
        tokio::spawn(async move { names.look_up(&iii, ids).await });
    }

    async fn tell(&self, untold: Untold) {
        match untold {
            Untold::Asked { tab, asked, since } => {
                let requested = HandoffRequestedEvent {
                    session_id: tab.clone(),
                    handoff_id: asked.handoff_id,
                    instructions: asked.instructions,
                    confirm_label: asked.confirm_label,
                    timestamp: since,
                };
                let emitter = &self.emitter;
                emitter
                    .emit(EventKind::HandoffRequested, &tab, &requested)
                    .await;
            }
            // Told in the conversation (`session::message`), or by what it calls.
            Untold::Free(_) => {}
            Untold::Ended(ended) => {
                self.remember_unseen_handoff(&ended.id, &ended.tab);
                let resolved = HandoffResolvedEvent {
                    session_id: ended.tab.clone(),
                    handoff_id: ended.id,
                    via: resolved_via(ended.how).to_string(),
                    timestamp: ended.until,
                };
                let emitter = &self.emitter;
                emitter
                    .emit(EventKind::HandoffResolved, &ended.tab, &resolved)
                    .await;
            }
        }
    }
}

/// See `Sessions::waits_for`.
pub struct Waits {
    sessions: Arc<Sessions>,
    tab: String,
    who: Who,
    handoff_id: Option<String>,
}

impl Drop for Waits {
    fn drop(&mut self) {
        let id = self.handoff_id.as_deref();
        self.sessions
            .change(|holds, now| holds.waited(&self.tab, &self.who, id, now));
    }
}

impl Session {
    /// Somebody has the page in front of them, large. A recording is nobody, and
    /// a preview is one of many.
    fn is_on_a_screen(&self) -> bool {
        self.pane_viewers.load(Ordering::Relaxed) > 0
            || self.stream_viewers.load(Ordering::Relaxed) > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caller::Conversation;
    use crate::config::WorkerConfig;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            // Two tests may begin in one tick of the clock.
            static MADE: AtomicU64 = AtomicU64::new(0);
            let owner = format!("holds-{}", MADE.fetch_add(1, Ordering::Relaxed));
            let dir = create_private_temp_dir("iii-browser-test", &owner, temp_nonce());
            Self(dir.unwrap())
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A registry that no engine and no browser is there for.
    fn registry(dir: &Dir) -> Arc<Sessions> {
        let cfg = WorkerConfig {
            data_dir: dir.0.to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"));
        let emitter = Arc::new(Emitter::for_iii(iii.clone()));
        Sessions::new(cfg.into_shared(), emitter, iii)
    }

    fn open(sessions: &Arc<Sessions>, request: OpenRequest) -> Arc<Tab> {
        let tab = Arc::new(Tab::new(&sessions.next_id(), &request, None));
        sessions.tabs.lock().unwrap().push(tab.clone());
        tab
    }

    /// What observers of every tab hear.
    #[derive(Default)]
    struct Heard(Mutex<Vec<serde_json::Value>>);

    #[async_trait::async_trait]
    impl crate::events::EventSink for Heard {
        fn is_observed(&self, kind: EventKind, _: &str) -> bool {
            matches!(kind, EventKind::SessionUpdated)
        }

        async fn call(&self, _: EventKind, event: serde_json::Value) {
            self.0.lock().unwrap().push(event);
        }
    }

    fn heard_registry(dir: &Dir) -> (Arc<Sessions>, Arc<Heard>) {
        let cfg = WorkerConfig {
            data_dir: dir.0.to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        let iii = iii_sdk::IIIClient::new("ws://127.0.0.1:9");
        let heard = Arc::new(Heard::default());
        let emitter = Arc::new(Emitter::new(heard.clone()));
        let sessions = Sessions::new(cfg.into_shared(), emitter, Arc::new(iii));
        (sessions, heard)
    }

    // Prevents: a tab goes to sleep with a question of its page's, which is told
    // with that, and the next one is taken for the one that was told before.
    #[tokio::test]
    async fn what_was_told_of_a_tab_with_something_else_counts_as_told() {
        let dir = Dir::new();
        let (sessions, heard) = heard_registry(&dir);
        let tab = open(&sessions, OpenRequest::default());
        let asked = Shown {
            holder: None,
            asks: 1,
        };
        let telling = &sessions.holding.telling;
        telling.lock().await.insert(tab.id.clone(), asked);
        sessions.emit_updated(&tab).await;
        assert_eq!(telling.lock().await[&tab.id], Shown::default());
        // Nor is it told twice.
        sessions.keep_holds(&mut Told::default()).await;
        assert_eq!(heard.0.lock().unwrap().len(), 1);
        assert_eq!(heard.0.lock().unwrap()[0]["asks"], 0);
        // And a tab that is gone is not kept.
        sessions.remove_tab(&tab.id, "stopped");
        sessions.keep_holds(&mut Told::default()).await;
        assert!(telling.lock().await.is_empty());
    }

    // Prevents: a screen that puts an event's `holder` in its row goes back to an
    // older step, as those are told on their own.
    #[tokio::test]
    async fn whose_page_it_is_is_told_without_a_step() {
        let dir = Dir::new();
        let (sessions, heard) = heard_registry(&dir);
        let tab = open(&sessions, OpenRequest::default());
        let who = Some("s_1".to_string());
        let _acts = sessions.agent_acts(&tab.id, &who).unwrap();
        let _step = sessions.agent_does(&tab, Doing::Look, &who);
        assert!(sessions.holder(&tab.id).unwrap().step.is_some());
        sessions.emit_updated(&tab).await;
        let told = heard.0.lock().unwrap();
        let holder = &told.last().unwrap()["holder"];
        assert_eq!(holder["conversation"]["id"], "s_1", "{holder}");
        assert!(holder.get("step").is_none(), "{holder}");
    }

    // Prevents: a tab that a sub-agent has shows what the agent that began it did
    // there last, or nothing, as the steps are looked for by the conversation that
    // is shown.
    #[tokio::test]
    async fn the_step_of_a_page_is_of_the_sub_agent_that_has_it() {
        let dir = Dir::new();
        let (sessions, heard) = heard_registry(&dir);
        let tab = open(&sessions, OpenRequest::default());
        let (parent, sub) = (Some("s_1".to_string()), Some("s_1_a".to_string()));
        let checkout = Conversation {
            id: "s_1".to_string(),
            name: Some("Checkout redesign".to_string()),
        };
        sessions.names().is_seen_as("s_1_a", checkout.clone());
        let does = |who: &Who, key| {
            let acts = sessions.agent_acts(&tab.id, who).unwrap();
            let step = sessions.agent_does(&tab, Doing::Key(key), who);
            step.is_over(true);
            acts
        };
        let _acts = [does(&parent, "Enter"), does(&sub, "Tab")];
        // It did something there again, and the page is still the sub-agent's.
        sessions.agent_does(&tab, Doing::Key("End"), &parent);
        let holder = sessions.holder(&tab.id).unwrap();
        assert_eq!(holder.conversation, Some(checkout.clone()));
        assert_eq!(holder.step.unwrap().text, "Pressed Tab");

        // Its name is kept fresh for as long as it has the page.
        sessions.keep_holds(&mut Told::default()).await;
        let told = heard.0.lock().unwrap().last().unwrap()["holder"].clone();
        assert_eq!(told["conversation"], serde_json::json!(checkout));
        while !sessions.names().is_asked_for("s_1_a") {
            assert!(!sessions.names().is_asked_for("s_1"));
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn clearing_a_profile_forgets_its_steps_even_if_an_act_ends_later() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let work = sessions.profiles.create("Work", true, 0).unwrap();
        let tab = open(
            &sessions,
            OpenRequest {
                profile: Some(work.id.clone()),
                ..Default::default()
            },
        );
        let other = open(&sessions, OpenRequest::default());
        let who = Some("chat".to_string());
        sessions.agent_does(&other, Doing::Look, &who).is_over(true);
        let acting = sessions.agent_does(&tab, Doing::Script, &who);
        assert_eq!(tab.all_steps().len(), 1);
        sessions.clear_browser_data(&work.id).await.unwrap();
        acting.is_over(true);
        assert!(tab.all_steps().is_empty());
        assert_eq!(other.all_steps().len(), 1);

        sessions.agent_does(&tab, Doing::Look, &who).is_over(true);
        assert_eq!(tab.all_steps().len(), 1);
        sessions.remove_profile(&work.id).await.unwrap();
        assert!(tab.all_steps().is_empty());
        assert_eq!(other.all_steps().len(), 1);
        assert!(sessions.stop(&other.id, "stopped").await);
        assert!(other.all_steps().is_empty());
    }

    #[tokio::test]
    async fn only_pages_of_the_profile_being_cleared_or_removed_count() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let work = sessions.profiles.create("Work", true, 0).unwrap();
        let tab = open(
            &sessions,
            OpenRequest {
                profile: Some(work.id.clone()),
                ..Default::default()
            },
        );
        let other = sessions.agent_acts_in_profile(DEFAULT_ID).unwrap();
        let here = sessions.agent_acts_in_profile(&work.id).unwrap();
        assert!(sessions.take(&tab, "phone"));
        assert!(other.is_good() && !here.is_good());
        assert!(sessions.agent_acts_in_profile(&work.id).is_none());
        assert!(sessions.remove_profile(&work.id).await.is_err());
        assert!(sessions.give_back(&tab.id));
        assert!(other.is_good() && !here.is_good());
        assert!(sessions.agent_acts_in_profile(&work.id).is_some());
        assert_eq!(sessions.remove_profile(&work.id).await, Ok(1));
    }

    #[tokio::test]
    async fn closing_a_profile_ends_agents_requests_and_notices_but_keeps_the_person() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let work = sessions.profiles.create("Work", true, 0).unwrap();
        let new = || {
            open(
                &sessions,
                OpenRequest {
                    profile: Some(work.id.clone()),
                    ..Default::default()
                },
            )
        };
        let (acting, asked, taken, free) = (new(), new(), new(), new());
        let who = Some("chat".to_string());
        sessions.tab_opened_by(&acting.id, &who);
        assert!(sessions.holder(&acting.id).is_some());
        sessions
            .ask_person(&asked, &who, "Sign in", "Done")
            .unwrap();
        assert!(sessions.is_held(&asked.id));
        for tab in [&taken, &free] {
            assert!(sessions.take(tab, "phone"));
            let held = sessions.held(&tab.id).unwrap();
            sessions.stops(&tab.id, &who, &held.id);
        }
        assert!(sessions.give_back(&free.id));
        let (hold, notice) = sessions.read_holds(|holds| {
            holds
                .untold()
                .into_iter()
                .find_map(|item| match item {
                    Untold::Free(key) => Some((key, holds.owed(key)?.pop()?)),
                    _ => None,
                })
                .unwrap()
        });
        sessions.set_agents(&work.id, false).await.unwrap();
        assert!(sessions.holder(&acting.id).is_none());
        assert!(!sessions.is_held(&asked.id));
        assert!(sessions.waiting_handoffs(&asked.id).is_empty());
        assert!(sessions.is_held(&taken.id));
        assert!(sessions.give_back(&taken.id));
        sessions.set_agents(&work.id, true).await.unwrap();
        assert!(!sessions.read_holds(|holds| holds.tells(hold, &notice, "chat")));
        assert!(sessions.read_holds(|holds| holds.is_idle()));
    }

    #[tokio::test]
    async fn nothing_begins_for_a_tab_that_is_gone() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let tab = open(&sessions, OpenRequest::default());
        let who = Some("s_1".to_string());
        let asks = |tab: &Tab| sessions.ask_person(tab, &who, "Sign in", "Done");
        assert!(sessions.take(&tab, "phone") && asks(&tab).is_some());
        assert!(sessions.any_held_in(None));

        sessions.remove_tab(&tab.id, "stopped");
        assert!(!sessions.any_held_in(None) && !sessions.is_held(&tab.id));
        // Each had the tab in its hands before it closed.
        assert!(!sessions.take(&tab, "phone") && asks(&tab).is_none());
        sessions.tab_opened_by(&tab.id, &who);
        sessions.window_opened(&tab.id, &tab.id, By::Agent);
        sessions.person_did(&tab.id, Deed::Touched);
        assert!(sessions.agent_acts(&tab.id, &who).unwrap().is_none());
        assert_eq!(sessions.news(&tab.id, &who), (false, None));
        assert_eq!(sessions.read_holds(|holds| holds.pages()), 0);
    }

    // Prevents: a person who took a page while a browser was starting loses it to
    // an agent that came before them and waited for that.
    #[tokio::test]
    async fn the_browser_is_not_cleared_of_what_a_person_took_meanwhile() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let tab = open(&sessions, OpenRequest::default());
        for is_over in [false, true] {
            let leave = sessions
                .agent_acts_in_profile(DEFAULT_ID)
                .expect("nobody has a page");
            let starting = sessions.activate_lock.lock().await;
            let clearing = sessions.clone();
            let clears = tokio::spawn(async move {
                let may = async { leave.is_good().then_some(()).ok_or("held".to_string()) };
                clearing.clear_if(DEFAULT_ID, may).await
            });
            tokio::task::yield_now().await;
            assert!(!clears.is_finished());
            sessions.take(&tab, "phone");
            assert!(sessions.agent_acts_in_profile(DEFAULT_ID).is_none());
            if is_over {
                sessions.give_back(&tab.id);
            }
            drop(starting);
            assert_eq!(clears.await.unwrap(), Err("held".to_string()));
            sessions.give_back(&tab.id);
        }
        let may = std::future::ready(Ok(()));
        assert_eq!(sessions.clear_if(DEFAULT_ID, may).await, Ok(0));
    }

    // Prevents: a page that stays awake for good, as its idle timer waits to hear
    // that nobody has it and the keeper never saw that somebody had.
    #[tokio::test]
    async fn a_page_that_was_held_for_a_moment_counts_its_idle_time_again() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let tab = open(&sessions, OpenRequest::default());
        let patience = Duration::from_millis(300);
        let rearmed = || tokio::time::timeout(patience, tab.activity.notified());
        // The keeper's first round.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(rearmed().await.is_err());
        assert!(sessions.take(&tab, "phone") && sessions.give_back(&tab.id));
        assert!(rearmed().await.is_ok());
    }

    #[tokio::test]
    async fn what_a_person_took_is_written_once_that_is_possible() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let tab = open(&sessions, OpenRequest::default());
        // Nothing can be written there.
        let tmp = sessions.store_path().with_extension("json.tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        assert!(sessions.take(&tab, "phone") && sessions.is_held(&tab.id));
        let is_kept = || registry(&dir).is_held(&tab.id);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!is_kept());
        std::fs::remove_dir(&tmp).unwrap();
        tokio::time::sleep(TICK + Duration::from_millis(500)).await;
        assert!(is_kept());
    }

    // Prevents: a worker that starts again finds what is over still held, and
    // writes to its agent a second time once it ends there.
    #[tokio::test]
    async fn nobody_is_told_of_an_end_that_is_not_on_disk() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let tab = open(&sessions, OpenRequest::default());
        let who = Some("s_1".to_string());
        assert!(sessions.take(&tab, "phone"));
        let held = sessions.agent_acts(&tab.id, &who).err().expect("held");
        sessions.stops(&tab.id, &who, &held.id);
        let round = Duration::from_millis(100);
        tokio::time::sleep(round).await;
        let mut told = Told {
            saved: sessions.holds().rev(),
            ..Told::default()
        };
        // Nothing can be written there.
        let tmp = sessions.store_path().with_extension("json.tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let given = {
            let mut holds = sessions.holds();
            holds.give_back(&tab.id, Now::read()).then_some(())
        };
        assert!(given.is_some());
        sessions.keep_holds(&mut told).await;
        assert_eq!(told.over.len(), 1);
        assert!(registry(&dir).is_held(&tab.id));
        std::fs::remove_dir(&tmp).unwrap();
        sessions.keep_holds(&mut told).await;
        assert!(told.over.is_empty() && !registry(&dir).is_held(&tab.id));
    }

    // Prevents: a tab whose time was over long ago closes as the worker starts
    // again, with what a person has there.
    #[tokio::test]
    async fn what_a_person_took_is_on_disk_and_outlives_its_time() {
        let dir = Dir::new();
        let sessions = registry(&dir);
        let short = || OpenRequest {
            ttl_ms: Some(1),
            ..OpenRequest::default()
        };
        let (theirs, other) = (open(&sessions, short()), open(&sessions, short()));
        // Nothing is waited for between the two: it is there once it is taken.
        assert!(sessions.take(&theirs, "phone"));
        let again = registry(&dir);
        assert!(again.is_held(&theirs.id) && again.tab(&other.id).is_some());
        let start = std::time::Instant::now();
        while again.tab(&other.id).is_some() {
            assert!(start.elapsed() < Duration::from_secs(10), "still there");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!again.stop(&theirs.id, "expired").await);
        assert!(again.is_held(&theirs.id));
        // Nor right after, by a timer that looked before they came.
        assert!(again.give_back(&theirs.id));
        assert!(!again.stop(&theirs.id, "expired").await);
        assert!(again.stop(&theirs.id, "stopped").await);
    }
}
