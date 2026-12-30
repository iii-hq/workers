//! Who has each page (`crate::holder`), put to work: agents are told, observers
//! hear of it, and what ends by itself ends.

use std::collections::HashSet;
use std::time::Duration;

use tokio::sync::watch;

use crate::caller::{Caller, Names};
use crate::events::{HandoffRequestedEvent, HandoffResolvedEvent};
use crate::field::By;
use crate::functions::handoff::{WaitingHandoff, resolved_via};
use crate::holder::words::{self, Owner};
use crate::holder::{Deed, Held, Holder, Holds, How, Now, Place, Untold, Who};

use super::*;

/// How often what ends by itself is looked for.
const TICK: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Holding {
    /// No other lock is taken while this one is held.
    holds: Mutex<Holds>,
    changed: watch::Sender<()>,
    names: Arc<Names>,
    /// Kept while a tab's state is read and told, so that an older one is never
    /// told last.
    pub telling: tokio::sync::Mutex<()>,
}

/// What the keeper has told of already.
#[derive(Default)]
struct Told {
    holders: HashMap<String, Holder>,
    /// The state of what a person has as `tabs.json` has it.
    rev: u64,
}

/// An agent's act, until this is gone.
pub struct Act {
    sessions: Arc<Sessions>,
    tab: String,
    who: Who,
}

impl Drop for Act {
    fn drop(&mut self) {
        let mut holds = self.sessions.holds();
        holds.acted(&self.tab, &self.who, Now::read());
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
    fn holds(&self) -> std::sync::MutexGuard<'_, Holds> {
        self.holding.holds.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Change who has what, and let everybody who waits for it know.
    fn change<R>(&self, change: impl FnOnce(&mut Holds, Now) -> R) -> R {
        let changed = change(&mut self.holds(), Now::read());
        self.holding.changed.send_replace(());
        changed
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
    pub fn agent_acts(self: &Arc<Self>, tab: &str, who: &Who) -> Result<Option<Act>, Held> {
        // Whatever calls for a tab that is not there fails by itself.
        if self.tab(tab).is_none() {
            return Ok(None);
        }
        if self.holds().acts(tab, who, Now::read())? {
            self.holding.changed.send_replace(());
        }
        Ok(Some(Act {
            sessions: self.clone(),
            tab: tab.to_string(),
            who: who.clone(),
        }))
    }

    pub fn agent_looks(&self, tab: &str, who: &Who) {
        self.holds().looks(tab, who, Now::read());
    }

    pub fn held(&self, tab: &str) -> Option<Held> {
        self.holds().held(tab)
    }

    pub fn is_held(&self, tab: &str) -> bool {
        self.holds().is_held(tab)
    }

    /// Whether a person has a page whose browser data is that of all tabs.
    pub fn any_held(&self) -> bool {
        let tabs = self.list_tabs();
        let holds = self.holds();
        let mut tabs = tabs.iter().filter(|tab| !tab.incognito);
        tabs.any(|tab| holds.is_held(&tab.id))
    }

    /// What an agent has to know of a person who used the page since its last
    /// answer. True: they did something.
    pub fn news(&self, tab: &str, who: &Who) -> (bool, Option<String>) {
        if self.tab(tab).is_none() {
            return (false, None);
        }
        let mut holds = self.holds();
        // Once it is over it is all told at once.
        if let Some(held) = holds.held(tab) {
            return (false, Some(words::meanwhile(tab, &held, now_ms())));
        }
        let news = words::news(holds.news(tab, who));
        (news.is_some(), news)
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
        words::refused(tab, held, &owner, now_ms())
    }

    // -----------------------------------------------------------------------
    // Persons

    pub fn person_did(&self, tab: &str, deed: Deed) {
        if self.tab(tab).is_some() {
            self.holds().did(tab, deed, Now::read());
        }
    }

    /// A person takes a page: no agent acts in it until they give it back.
    pub fn take(&self, tab: &Tab, viewer_id: &str) {
        let place = tab.place();
        self.change(|holds, now| holds.take(&tab.id, viewer_id, &tab.conversation_id, place, now));
        tracing::info!(session_id = %tab.id, viewer_id, "a person took the page");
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
        let mut holder = self.holds().holder(tab)?;
        if let Some(conversation) = &mut holder.conversation {
            *conversation = self.holding.names.of(&conversation.id);
        }
        Some(holder)
    }

    pub fn names(&self) -> &Arc<Names> {
        &self.holding.names
    }

    /// Ask for the names that a list of the tabs shows. Back once those that
    /// were never asked for are there, or soon.
    pub async fn name_conversations(&self, tabs: &[Arc<Tab>]) {
        let mut ids: HashSet<String> = HashSet::new();
        for tab in tabs {
            let holder = self.holds().holder(&tab.id);
            let of_holder = holder.and_then(|holder| holder.conversation);
            ids.extend(of_holder.map(|conversation| conversation.id));
            ids.extend(tab.conversation_id.clone());
        }
        let ids = ids.into_iter().collect();
        self.holding.names.look_up(&self.iii, ids).await;
    }

    // -----------------------------------------------------------------------
    // What an agent asks a person for

    /// See `Holds::ask`.
    pub fn ask_person(
        &self,
        tab: &Tab,
        who: &Who,
        instructions: &str,
        confirm_label: &str,
    ) -> (String, bool) {
        let place = tab.place();
        self.change(|holds, now| holds.ask(&tab.id, who, instructions, confirm_label, place, now))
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
        by_person: bool,
        how: How,
    ) -> Option<String> {
        self.change(|holds, now| holds.confirm(handoff_id, tab, by_person, how, now))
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

    /// A call waits for a request as long as what this returns is kept.
    pub fn waits_for(self: &Arc<Self>, handoff_id: &str) -> Waits {
        self.holds().waits(handoff_id);
        Waits {
            sessions: self.clone(),
            handoff_id: handoff_id.to_string(),
        }
    }

    // -----------------------------------------------------------------------
    // Tabs that come and go

    pub(super) fn tab_opened_by(&self, tab: &str, agent: &Who) {
        self.change(|holds, now| holds.opened(tab, agent, now));
    }

    pub(super) fn window_opened(&self, tab: &str, opener: &str, by: By) {
        self.change(|holds, now| holds.window(tab, opener, by == By::Agent, now));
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
        let names = self.holding.names.clone();
        let sessions = Arc::downgrade(self);
        runtime.spawn(async move {
            let mut told = Told::default();
            loop {
                let Some(sessions) = sessions.upgrade() else {
                    return;
                };
                changed.borrow_and_update();
                sessions.keep_holds(&mut told).await;
                let is_idle = sessions.holds().is_idle();
                drop(sessions);
                tokio::select! {
                    other = changed.changed() => if other.is_err() {
                        return;
                    },
                    () = names.changed.notified() => {}
                    () = tokio::time::sleep(TICK), if !is_idle => {}
                }
            }
        });
    }

    async fn keep_holds(self: &Arc<Self>, told: &mut Told) {
        let live = self.live_sessions();
        let shown = live.iter().filter(|session| session.is_on_a_screen());
        let shown: HashSet<String> = shown.map(|session| session.id.clone()).collect();
        let (untold, rev) = {
            let mut holds = self.holds();
            holds.pass(&shown, Now::read());
            (holds.untold(), holds.rev())
        };
        if told.rev != rev {
            told.rev = rev;
            self.persist();
            // Whoever waits for what ended by itself just now.
            self.holding.changed.send_replace(());
        }
        for untold in untold {
            self.tell(untold).await;
        }
        let tabs = self.list_tabs();
        let mut ids = Vec::new();
        for tab in &tabs {
            let holder = self.holder(&tab.id);
            let of_holder = holder
                .as_ref()
                .and_then(|holder| holder.conversation.as_ref());
            ids.extend(of_holder.map(|conversation| conversation.id.clone()));
            if told.holders.get(&tab.id) == holder.as_ref() {
                continue;
            }
            // A page that nobody has any more may sleep.
            tab.rearm_idle();
            let is_live = live.iter().any(|session| session.id == tab.id);
            self.emit_updated(tab, is_live).await;
            match holder {
                Some(holder) => told.holders.insert(tab.id.clone(), holder),
                None => told.holders.remove(&tab.id),
            };
        }
        told.holders
            .retain(|id, _| tabs.iter().any(|tab| tab.id == *id));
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
            // A conversation whose turn is over does not hear of it here, nor
            // that a page is its again: nobody is told who does not ask.
            Untold::Ended(ended) => {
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
    handoff_id: String,
}

impl Drop for Waits {
    fn drop(&mut self) {
        self.sessions.holds().waited(&self.handoff_id, Now::read());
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
