//! Windows that a site opens (`window.open`, `target="_blank"`). Chromium makes
//! each a page of its own, and the worker takes that very page as a tab, beside
//! the one that opened it: `window.opener`, `postMessage` and a sign-in that
//! reports back need the page itself, not another one at its address.

use std::time::Duration;

use serde_json::json;
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use crate::events::SessionStartedEvent;
use crate::field::By;

use super::*;

/// The windows a page may open that nobody's act was for. An act of a person or
/// an agent opens one more each time.
const MAX_OWN: usize = 10;
/// The windows of one tab that may be awake beyond `max_sessions`, where no
/// tab can sleep for them.
const MAX_OVER: usize = 10;
/// How long what Chromium tells on one way may be behind what it tells on
/// another.
const LATE: Duration = Duration::from_millis(300);
/// How long a window that is gone is remembered, for what is heard of it late.
const GONE: Duration = Duration::from_secs(1);
/// How long a window may take to be a tab, for the act that opened it.
const PATIENCE: Duration = Duration::from_secs(3);
/// How long Chromium may take to hand the page of a window over.
const HANDED: Duration = Duration::from_secs(30);
/// A window that asks more often than this before it is a tab is closed.
const MAX_EARLY: usize = 20;
/// A window whose site has answered is closed when it says nothing for this
/// long. It may stand at a question it asked before the worker could hear of
/// it, and the page that opened it stands with it where the two are one process.
const STANDS: Duration = Duration::from_secs(10);
/// What a tab tells an agent of its windows: so many, no older than this.
const MAX_TOLD: usize = 20;
const TOLD_FOR: Duration = Duration::from_secs(60);

/// Where a tab came from that a site opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    /// The tab whose page opened it.
    pub opener: String,
    /// The first of the tabs that opened one another. It stays when that one
    /// closes, so that windows that open windows are counted together.
    pub(super) first: String,
    /// Whose act it was opened for.
    pub by: By,
}

/// A window that a page opened, for the agent that acts on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Opened {
    /// The tab it became, for the functions that take a `session_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Where it was going, once known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Why it was closed at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// How many were closed for this reason, when more than this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub times: Option<u32>,
}

impl Opened {
    fn refused(url: Option<String>, why: Refusal) -> Self {
        Self {
            session_id: None,
            url,
            refused: Some(why),
            times: None,
        }
    }
}

/// The browser context of an incognito tab, which the windows of its page
/// share. It goes with the last of them.
pub(super) struct Context {
    id: cdp_browser::BrowserContextId,
    tabs: AtomicUsize,
}

impl Context {
    pub fn new(id: cdp_browser::BrowserContextId) -> Arc<Self> {
        let tabs = AtomicUsize::new(1);
        Arc::new(Self { id, tabs })
    }

    pub fn id(&self) -> &cdp_browser::BrowserContextId {
        &self.id
    }

    pub async fn leave(&self, browser: &Browser) {
        if self.tabs.fetch_sub(1, Ordering::Relaxed) == 1 {
            let _ = browser.dispose_browser_context(self.id.clone()).await;
        }
    }
}

/// A window on its way to be a tab.
#[derive(Clone)]
struct Coming {
    /// The page that opened it.
    opener: String,
    first: String,
    by: By,
    /// Empty until a document is there.
    url: String,
    /// It closed: a page's own doing, or a download that needed no page.
    gone: bool,
}

/// By the id of their page.
#[derive(Default)]
pub(super) struct Windows(watch::Sender<HashMap<String, Coming>>);

impl Windows {
    /// Wait until `done`, at most this long.
    async fn until(&self, most: Duration, done: impl FnMut(&HashMap<String, Coming>) -> bool) {
        let mut coming = self.0.subscribe();
        let _ = tokio::time::timeout(most, coming.wait_for(done)).await;
    }

    /// Back once a window is gone. What its page is asked then may have no answer
    /// for as long as the browser is given for one.
    async fn goes(&self, target: &str) {
        let gone = |coming: &HashMap<String, Coming>| {
            let window = coming.get(target);
            window.is_none_or(|window| window.gone)
        };
        let _ = self.0.subscribe().wait_for(gone).await;
    }

    /// Back once a window should have said something.
    async fn stands(&self, target: &str) {
        let answered = |coming: &HashMap<String, Coming>| {
            let window = coming.get(target);
            window.is_some_and(|window| !window.url.is_empty())
        };
        let _ = self.0.subscribe().wait_for(answered).await;
        tokio::time::sleep(STANDS).await;
    }

    fn any(&self, is: impl Fn(&Coming) -> bool) -> bool {
        self.0
            .borrow()
            .values()
            .any(|window| !window.gone && is(window))
    }
}

/// Why a window is closed as it comes: for an agent, and the log.
type Refusal = String;

impl Tab {
    /// The first of the tabs that opened one another.
    fn first(&self) -> String {
        let window = self.window.as_ref();
        window.map_or(&self.id, |window| &window.first).clone()
    }

    /// Its page came before the worker did.
    pub(super) fn is_new_window(&self) -> bool {
        let nav = self.nav.lock().unwrap_or_else(|p| p.into_inner());
        self.window.is_some() && nav.urls.is_empty()
    }
}

impl Session {
    fn note_opened(&self, window: Opened) {
        let mut opened = self.opened.lock().unwrap_or_else(|p| p.into_inner());
        let alike = |(_, other): &&mut (Instant, Opened)| other.refused == window.refused;
        if window.refused.is_some()
            && let Some((at, other)) = opened.iter_mut().find(alike)
        {
            *at = Instant::now();
            other.times = Some(other.times.unwrap_or(1) + 1);
            return;
        }
        if opened.len() == MAX_TOLD {
            opened.remove(0);
        }
        opened.push((Instant::now(), window));
    }

    pub(super) fn has_target(&self, target: &str) -> bool {
        self.kind == SessionKind::Launched && self.page.target_id().inner() == target
    }
}

/// Nobody can be at a window before it is a tab, and a page that asks stands
/// still, with all that the worker does to make it one, and with the page that
/// opened it where the two are one process. As long as this is kept, an `alert`
/// is accepted and the rest refused.
struct Answers {
    /// What it asked.
    asked: Arc<watch::Sender<Vec<Asked>>>,
    _kept: oneshot::Sender<()>,
}

type Asked = cdp_page::EventJavascriptDialogOpening;

fn answer_to(asked: &Asked) -> bool {
    asked.r#type == cdp_page::DialogType::Alert
}

impl Answers {
    /// The window's own session says nothing before its site did, so this is
    /// another one, of the page `at`: chromiumoxide takes one that is asked for
    /// on the browser's connection for the window's own.
    async fn begin(at: &Session, target: &str) -> Option<Self> {
        let fields = at.fields.clone();
        let heard = at
            .page
            .event_listener::<cdp_target::EventReceivedMessageFromTarget>();
        let mut heard = heard.await.ok()?;
        let attach = json!({ "targetId": target, "flatten": false });
        let attached = fields.command(None, "Target.attachToTarget", attach).await;
        let window = attached.ok()?["sessionId"].as_str()?.to_string();
        let asked = Arc::new(watch::Sender::<Vec<Asked>>::default());
        let (kept, over) = oneshot::channel();
        let tell = asked.clone();
        tokio::spawn(async move {
            // What it returns is not waited for: `asks` alone is heard.
            let send = async |method: &str, params| {
                let message = json!({ "id": 0, "method": method, "params": params });
                let send = json!({ "sessionId": window, "message": message.to_string() });
                let _ = fields
                    .command(None, "Target.sendMessageToTarget", send)
                    .await;
            };
            let answers = async {
                send("Page.enable", json!({})).await;
                while let Some(event) = heard.next().await {
                    let of_it = *event.session_id.inner() == window;
                    let Some(new) = asks(&event.message).filter(|_| of_it) else {
                        continue;
                    };
                    let answer = json!({ "accept": answer_to(&new) });
                    tell.send_modify(|asked| asked.push(new));
                    if tell.borrow().len() < MAX_EARLY {
                        send("Page.handleJavaScriptDialog", answer).await;
                    }
                }
            };
            tokio::select! {
                _ = over => {}
                () = answers => {}
            }
            let detach = json!({ "sessionId": window });
            let _ = fields
                .command(None, "Target.detachFromTarget", detach)
                .await;
        });
        Some(Self { asked, _kept: kept })
    }

    async fn are_too_many(answers: Option<&Self>) {
        match answers.map(|answers| answers.asked.subscribe()) {
            Some(mut asked) => {
                let _ = asked.wait_for(|asked| asked.len() >= MAX_EARLY).await;
            }
            None => std::future::pending().await,
        }
    }
}

/// A question of the browser's, in what a session told.
fn asks(message: &str) -> Option<Asked> {
    let mut message: serde_json::Value = serde_json::from_str(message).ok()?;
    let is = message["method"] == "Page.javascriptDialogOpening";
    is.then(|| serde_json::from_value(message["params"].take()).ok())?
}

impl Sessions {
    /// Take the windows that sites open in `shared` from now on.
    pub(super) async fn follow_windows(self: &Arc<Self>, shared: &Arc<SharedBrowser>) {
        if shared.engine.is_spawned_server() {
            return;
        }
        let (created, changed, destroyed) = {
            let browser = shared.browser.lock().await;
            tokio::join!(
                browser.event_listener::<cdp_target::EventTargetCreated>(),
                browser.event_listener::<cdp_target::EventTargetInfoChanged>(),
                browser.event_listener::<cdp_target::EventTargetDestroyed>(),
            )
        };
        let (Ok(mut created), Ok(mut changed), Ok(mut destroyed)) = (created, changed, destroyed)
        else {
            return;
        };
        let (sessions, shared) = (Arc::downgrade(self), Arc::downgrade(shared));
        // Ends with the browser's connection.
        tokio::spawn(async move {
            enum Heard {
                Came(Arc<cdp_target::EventTargetCreated>),
                Is(Arc<cdp_target::EventTargetInfoChanged>),
                Went(Arc<cdp_target::EventTargetDestroyed>),
            }
            loop {
                let heard = tokio::select! {
                    biased;
                    Some(event) = created.next() => Heard::Came(event),
                    Some(event) = changed.next() => Heard::Is(event),
                    Some(event) = destroyed.next() => Heard::Went(event),
                    else => break,
                };
                let (Some(sessions), Some(shared)) = (sessions.upgrade(), shared.upgrade()) else {
                    break;
                };
                match heard {
                    Heard::Came(event) => sessions.window_came(&shared, &event.target_info),
                    Heard::Is(event) => sessions.window_is(&event.target_info),
                    Heard::Went(event) => sessions.window_went(&shared, event.target_id.inner()),
                }
            }
        });
    }

    fn window_came(self: &Arc<Self>, shared: &Arc<SharedBrowser>, info: &cdp_target::TargetInfo) {
        let Some(opener) = info.opener_id.as_ref().filter(|_| info.r#type == "page") else {
            return;
        };
        let opener = opener.inner().clone();
        // A window that opens one before it is a tab has no acts of its own.
        let (first, by) = match self.session_of(&opener) {
            Some(session) => (session.tab.first(), session.fields.who_opens()),
            None => match self.windows.0.borrow().get(&opener) {
                Some(coming) => (coming.first.clone(), By::Page),
                // Of a page that is no tab, or is one no more.
                None => (String::new(), By::Page),
            },
        };
        let own = by == By::Page && self.own_windows(&first) >= MAX_OWN;
        let window = Coming {
            opener,
            first,
            by,
            url: String::new(),
            gone: false,
        };
        let target = info.target_id.inner().clone();
        let come = window.clone();
        self.windows.0.send_modify(|coming| {
            coming.insert(target.clone(), come);
        });
        if let Some(session) = self.session_of(&window.opener) {
            session.painting.changed.notify_one();
        }
        let (sessions, shared) = (self.clone(), shared.clone());
        tokio::spawn(async move {
            let taken = match own {
                true => Err(format!("a page opens at most {MAX_OWN} windows on its own")),
                false => sessions.take_window(&shared, &target, &window).await,
            };
            if let Err(why) = taken {
                sessions.refuse_window(&shared, &target, &window, why).await;
            }
            let gone = sessions
                .windows
                .0
                .borrow()
                .get(&target)
                .is_some_and(|w| w.gone);
            if gone {
                tracing::debug!(tab = %window.first, "a site's window closed as it opened");
                tokio::time::sleep(GONE).await;
            }
            sessions.windows.0.send_modify(|coming| {
                coming.remove(&target);
            });
            // It held off their idle timers (`is_needed`).
            for session in sessions.live_sessions() {
                if session.has_target(&target) || session.has_target(&window.opener) {
                    session.tab.rearm_idle();
                }
            }
        });
    }

    fn window_is(&self, info: &cdp_target::TargetInfo) {
        self.windows.0.send_if_modified(|coming| {
            let window = coming.get_mut(info.target_id.inner());
            let new = window.filter(|window| window.url != info.url);
            new.map(|window| window.url.clone_from(&info.url)).is_some()
        });
    }

    /// Only the page of a window closes itself.
    fn window_went(self: &Arc<Self>, shared: &Arc<SharedBrowser>, target: &str) {
        self.windows.0.send_if_modified(|coming| {
            let window = coming.get_mut(target);
            window.map(|window| window.gone = true).is_some()
        });
        let Some(session) = self.session_of(target) else {
            return;
        };
        if session.tab.window.is_none() {
            return;
        }
        let (sessions, shared) = (self.clone(), shared.clone());
        tokio::spawn(async move {
            if !shared.headless {
                // Or the person quits the browser, and its tabs sleep.
                tokio::time::sleep(GONE).await;
            }
            let now = sessions.get(&session.id);
            if now.is_some_and(|now| Arc::ptr_eq(&now, &session)) {
                sessions.stop(&session.id, "closed").await;
            }
        });
    }

    /// The tab whose page has this id, while it is awake.
    pub(super) fn session_of(&self, target: &str) -> Option<Arc<Session>> {
        let mut live = self.live_sessions().into_iter();
        live.find(|session| session.has_target(target))
    }

    /// The tab whose page `frame` is; of a window that is no tab yet, the one that
    /// opened it. None for a frame in a page.
    pub(super) async fn tab_going(&self, frame: &str) -> Option<Arc<Session>> {
        // Chromium tells of the window on another way.
        let known = |coming: &HashMap<String, Coming>| {
            coming.contains_key(frame) || self.session_of(frame).is_some()
        };
        self.windows.until(LATE, known).await;
        self.session_of(frame).or_else(|| {
            let window = self.windows.0.borrow().get(frame).cloned();
            self.session_of(&window?.opener)
        })
    }

    /// A tab in the same browser as a window that is none yet: the one that
    /// opened it, or the first of them.
    fn near(&self, window: &Coming) -> Option<Arc<Session>> {
        let opener = self.session_of(&window.opener);
        opener.or_else(|| self.get(&window.first))
    }

    /// The windows, awake or asleep, that pages of these tabs opened on their
    /// own.
    fn own_windows(&self, first: &str) -> usize {
        // Before the tabs: one that is no more on its way is among them.
        let coming = self.windows.0.borrow().clone();
        let tabs = self.list_tabs();
        let is_tab = |target: &str| {
            let session = self.session_of(target);
            session.is_some_and(|session| tabs.iter().any(|tab| tab.id == session.id))
        };
        let own = |window: &Window| window.first == first && window.by == By::Page;
        let coming = coming.iter().filter(|(target, window)| {
            !window.gone && window.first == first && window.by == By::Page && !is_tab(target)
        });
        let tabs = tabs
            .iter()
            .filter(|tab| tab.window.as_ref().is_some_and(own));
        tabs.count() + coming.count()
    }

    /// Make a tab of the page. `Err`: it can't be one, and has to close.
    async fn take_window(
        self: &Arc<Self>,
        shared: &Arc<SharedBrowser>,
        target: &str,
        window: &Coming,
    ) -> Result<(), Refusal> {
        // In a window on somebody's screen the browser asks them.
        let is_asked = !shared.headless && window.by != By::Agent;
        let answers = match self.near(window) {
            Some(at) if !is_asked => Answers::begin(&at, target).await,
            _ => None,
        };
        // The one that opened it may still be on its way itself.
        let on_its_way = |coming: &HashMap<String, Coming>| coming.contains_key(&window.opener);
        self.windows
            .until(PATIENCE, |coming| {
                self.session_of(&window.opener).is_some() || !on_its_way(coming)
            })
            .await;
        let opener = self.session_of(&window.opener).ok_or("its tab is closed")?;
        let gone = |coming: &HashMap<String, Coming>| {
            let window = coming.get(target);
            window.is_none_or(|window| window.gone)
        };
        let is_gone = || gone(&self.windows.0.borrow());
        let until = Instant::now() + HANDED;
        let page = loop {
            let page = {
                let browser = shared.browser.lock().await;
                browser.get_page(target.to_string().into()).await
            };
            match page {
                Ok(page) => break page,
                Err(_) if is_gone() => return Ok(()),
                Err(CdpError::NotFound) if Instant::now() < until => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => return Err(format!("its page did not open: {error}")),
            }
        };
        // The two are in one window of the browser's, which draws the tab in
        // front alone: a page that believes it has the focus is drawn as well.
        // The new one hears nothing until its site has answered. Then it has a
        // document, or it is gone, as that was a download.
        let focus = || cdp_emulation::SetFocusEmulationEnabledParams::new(true);
        let _ = opener.page.execute(focus()).await;
        let answered = tokio::select! {
            answered = page.execute(focus()) => answered,
            () = Answers::are_too_many(answers.as_ref()) => {
                return Err("it asks one thing after another".to_string());
            }
            () = self.windows.stands(target) => {
                return Err("it stands still, maybe at a question".to_string());
            }
            () = self.windows.goes(target) => return Ok(()),
        };
        // That it is gone, or where it is, is heard a little later.
        self.windows
            .until(LATE, |coming| {
                let window = coming.get(target);
                window.is_none_or(|window| window.gone || !window.url.is_empty())
            })
            .await;
        if is_gone() {
            return Ok(());
        }
        answered.map_err(|error| format!("its site did not answer: {error}"))?;
        let going = self.windows.0.borrow().get(target).map(|w| w.url.clone());
        if let Some(why) = going.and_then(|url| self.denied(&opener.tab, &url)) {
            return Err(why);
        }

        // As `wake` does, for a page that is there already.
        let awake = self.activate_lock.lock().await;
        let slot = self.browsers.slot(&shared.profile);
        let runs = || async {
            slot.lock()
                .await
                .as_ref()
                .is_some_and(|now| Arc::ptr_eq(now, shared))
        };
        let current = self.get(&opener.id);
        let browser = opener.shared_browser();
        if !runs().await
            || current.is_none_or(|live| !Arc::ptr_eq(&live, &opener))
            || browser.is_none_or(|its| !Arc::ptr_eq(&its, shared))
        {
            return Err("its browser or tab is closed".to_string());
        }
        let request = OpenRequest {
            profile: opener.tab.profile.clone(),
            url: None,
            headful: None,
            read_only: opener.read_only,
            incognito: opener.incognito,
            ttl_ms: opener.tab.ttl_ms.map(|ttl| {
                let until = opener.tab.created_ms.saturating_add_unsigned(ttl);
                until.saturating_sub(now_ms()).max(1).unsigned_abs()
            }),
            proxy: opener.tab.proxy.clone(),
            conversation_id: opener.tab.conversation_id.clone(),
            by_agent: false,
        };
        let id = self.next_id();
        let mut tab = Tab::new(&id, &request, opener.tab.downloads_dir.clone());
        if let Err(full) = self.make_room(&tab).await
            && self.awake_windows(&window.first) >= MAX_OVER
        {
            return Err(full);
        }
        tab.window = Some(Window {
            opener: opener.id.clone(),
            first: window.first.clone(),
            by: window.by,
        });
        let tab = Arc::new(tab);
        // Event pumps can speak before the new tab enters the list.
        self.remember_unseen(&tab);
        let asked = answers
            .as_ref()
            .map(|answers| answers.asked.borrow().clone());
        let context = opener.context.clone();
        if let Some(context) = &context {
            context.tabs.fetch_add(1, Ordering::Relaxed);
        }
        let mut live = {
            let (sessions, tab, shared) = (self.clone(), tab.clone(), shared.clone());
            let live = async move {
                let live = sessions.make_live(&tab, &shared, page, context, false);
                live.await.map(|(session, _)| session)
            };
            tokio::spawn(live)
        };
        let live = tokio::select! {
            live = &mut live => live.unwrap_or_else(|error| Err(error.to_string())),
            // Every tab that wakes waits for `awake`.
            () = self.windows.goes(target) => {
                let sessions = self.clone();
                tokio::spawn(async move {
                    if let Ok(Ok(session)) = live.await {
                        sessions.forget(&session).await;
                    }
                });
                return Ok(());
            }
        };
        // A browser that went takes with it the tabs that were awake by then.
        let runs = runs().await;
        drop(awake);
        let session = match live {
            Ok(session) => session,
            Err(error) => {
                self.windows.until(LATE, gone).await;
                return if is_gone() { Ok(()) } else { Err(error) };
            }
        };
        for asked in asked.iter().flatten() {
            session.asks().asked_before(asked, answer_to(asked));
        }
        tokio::select! {
            () = self.dress(&opener, &session) => {}
            () = self.windows.goes(target) => {}
        }
        drop(answers);
        // The document that came before the worker listened.
        let url = session.page.url().await.ok().flatten().unwrap_or_default();
        if !url.is_empty() {
            tab.arrive(&url);
        }
        // Nobody knows of the tab before it is listed here, with its page there,
        // and whoever closes it from then on waits until its start is told.
        let denied = self.denied(&opener.tab, &url);
        let over = denied.is_some() || !runs || is_gone();
        let start = tab.start.lock().await;
        let is_listed = {
            let live = self.live.lock().unwrap_or_else(|p| p.into_inner());
            let is_listed = !over && live.contains_key(&id);
            if is_listed {
                self.put_beside(&tab);
                self.window_opened(&id, &opener.id, window.by);
            }
            is_listed
        };
        if !is_listed {
            self.forget(&session).await;
            return denied.map_or(Ok(()), Err);
        }
        self.arm_expiry(&tab);
        let (url, by) = (tab.url(), window.by);
        opener.note_opened(Opened {
            session_id: Some(id.clone()),
            url: Some(url.clone()),
            refused: None,
            times: None,
        });
        tracing::info!(session_id = %id, opener = %opener.id, ?by, "a site opened a window");
        self.emit_updated(&tab).await;
        let started = SessionStartedEvent {
            session_id: id.clone(),
            url: url.clone(),
            headless: session.headless,
            // Whoever watches the page has it on their screen.
            preview: by == By::Agent,
            opener: Some(opener.id.clone()),
            by: Some(by),
            conversation_id: tab.conversation_id.clone(),
            timestamp: now_ms(),
        };
        let emitter = &self.emitter;
        emitter.emit(EventKind::SessionStarted, &id, &started).await;
        drop(start);
        if !tab.is_new_window() {
            note_navigation(self, &session, &url).await;
        } else if tab.persists() {
            self.persist();
        }
        Ok(())
    }

    /// Close the page of a window that is no tab, unless that is done. It may
    /// be the browser's last one, if its opener was closed meanwhile.
    async fn forget(self: &Arc<Self>, session: &Session) {
        let was_live = {
            let mut live = self.live.lock().unwrap_or_else(|p| p.into_inner());
            live.remove(&session.id).is_some()
        };
        if was_live {
            session.shutdown().await;
            self.window_left(&session.tab);
            self.shutdown_browser_soon(session.tab.profile_id()).await;
        }
    }

    /// A window is as big as the page that opened it, and as much of a phone.
    async fn dress(&self, opener: &Session, session: &Arc<Session>) {
        let _emulation = session.emulation.lock().await;
        let (width, height) = opener.viewport();
        session.set_viewport(width, height);
        session.set_device_scale_factor(f64::from_bits(
            opener.device_scale_factor.load(Ordering::Relaxed),
        ));
        if let Err(error) = self.emulate_mobile(session, opener.is_mobile()).await {
            tracing::debug!(session_id = %session.id, %error, "a window is no phone");
        }
        let _ = session.page.execute(session.device_metrics()).await;
    }

    /// The tab goes below the one that opened it, and the windows of that.
    fn put_beside(&self, tab: &Arc<Tab>) {
        let opener = tab.window.as_ref().map(|window| window.opener.as_str());
        let mut tabs = self.tabs.lock().unwrap_or_else(|p| p.into_inner());
        let from = tabs
            .iter()
            .position(|other| Some(other.id.as_str()) == opener);
        let at = from.map_or(tabs.len(), |from| {
            let mut family = vec![tabs[from].id.clone()];
            let rest = tabs[from + 1..].iter();
            let windows = rest.take_while(|other| {
                let opener = other.window.as_ref().map(|window| &window.opener);
                let is = opener.is_some_and(|opener| family.contains(opener));
                family.push(other.id.clone());
                is
            });
            from + 1 + windows.count()
        });
        tabs.insert(at, tab.clone());
    }

    async fn refuse_window(
        &self,
        shared: &SharedBrowser,
        target: &str,
        window: &Coming,
        why: Refusal,
    ) {
        let coming = self.windows.0.borrow().get(target).cloned();
        let url = coming
            .map(|window| window.url)
            .filter(|url| !url.is_empty());
        tracing::warn!(tab = %window.first, reason = %why, "a site's window was closed as it opened");
        if let Some(opener) = self.session_of(&window.opener) {
            opener.note_opened(Opened::refused(url, why));
        }
        // Chromium answers once the page is gone, and one that stands still
        // takes its time: the browser's lock is not kept for it.
        let close = cdp_target::CloseTargetParams::new(target.to_string());
        match self.near(window) {
            Some(at) => drop(at.page.execute(close).await),
            None => {
                let browser = shared.browser.lock().await;
                let _ = tokio::time::timeout(PATIENCE, browser.execute(close)).await;
            }
        }
    }

    /// The first request of a window leaves before the worker holds the page
    /// to the operator's rules: one that brought a page they forbid closes.
    pub(super) fn check_window(self: &Arc<Self>, session: &Arc<Session>, url: &str) {
        let Some(window) = &session.tab.window else {
            return;
        };
        let Some(why) = self.denied(&session.tab, url) else {
            return;
        };
        tracing::warn!(session_id = %session.id, reason = %why, "a site's window was closed");
        if let Some(opener) = self.get(&window.opener) {
            opener.note_opened(Opened::refused(Some(url.to_string()), why));
        }
        let (sessions, id) = (self.clone(), session.id.clone());
        tokio::spawn(async move { sessions.stop(&id, "closed").await });
    }

    fn denied(&self, tab: &Tab, url: &str) -> Option<Refusal> {
        if let Err(why) = self
            .refuse_own_file_in(tab, url)
            .and_then(|()| self.refuse_control_page(url))
        {
            return Some(why);
        }
        let config = self.config.load();
        let of_a_site = url.starts_with("http");
        of_a_site.then(|| origin_access_denial(&config, url))?
    }

    /// The tab must not sleep: somebody is at it (`Session::watched`), has it,
    /// or was asked for something there, or a window of its is open, which may
    /// have something to tell it, or it is a window itself that is no tab yet.
    pub(super) fn is_needed(&self, session: &Session) -> bool {
        let id = &session.id;
        let is_from = |window: &Window| window.opener == *id;
        let is_or_opened = |coming: &HashMap<String, Coming>| {
            coming.iter().any(|(target, window)| {
                !window.gone && (session.has_target(target) || session.has_target(&window.opener))
            })
        };
        session.watched()
            || self.is_held(id)
            || is_or_opened(&self.windows.0.borrow())
            || self
                .live_sessions()
                .iter()
                .any(|other| other.tab.window.as_ref().is_some_and(is_from))
    }

    /// Minimizing one Chromium window can hide several pages. A child
    /// may share it with its opener or another child even after the opener
    /// closed. It can still sleep on its own.
    pub(super) fn may_share_window(&self, session: &Session) -> bool {
        let first = session.tab.first();
        self.live_sessions()
            .iter()
            .any(|other| other.id != session.id && other.tab.first() == first)
    }

    fn awake_windows(&self, first: &str) -> usize {
        let is = |window: &Window| window.first == first;
        let live = self.live_sessions();
        let windows = live
            .iter()
            .filter(|s| s.tab.window.as_ref().is_some_and(is));
        windows.count()
    }

    /// A tab closed or went to sleep: the one that opened it is used again, and
    /// may sleep in its time.
    pub(super) fn window_left(&self, tab: &Tab) {
        let opener = tab.window.as_ref().map(|window| &window.opener);
        if let Some(opener) = opener.and_then(|id| self.tab(id)) {
            opener.touch();
        }
    }

    /// What the page of this tab opened since an agent last heard of it, but
    /// for the tabs that are closed by now.
    pub fn take_opened(&self, session: &Session) -> Vec<Opened> {
        let mut opened = session.opened.lock().unwrap_or_else(|p| p.into_inner());
        let new = opened.drain(..).filter(|(at, window)| {
            let is_there = |id: &String| self.tab(id).is_some();
            at.elapsed() < TOLD_FOR && window.session_id.as_ref().is_none_or(is_there)
        });
        new.map(|(_, window)| window).collect()
    }

    /// Wait for the windows that the page just opened, for an agent to hear of
    /// them. False when the site of one is slow to answer.
    pub async fn until_windows_came(&self, session: &Session) -> bool {
        let of_it = |window: &Coming| session.has_target(&window.opener);
        let came = |coming: &HashMap<String, Coming>| {
            !coming.values().any(|window| !window.gone && of_it(window))
        };
        self.windows.until(PATIENCE, came).await;
        !self.windows.any(of_it)
    }

    /// Whether a download that began in `frame` is one of this tab's: of its own
    /// page (`own`), or of a window that its page opened for the download alone,
    /// which has nothing to show and closes.
    pub(super) async fn downloads_here(
        &self,
        session: &Session,
        own: bool,
        frame: &cdp_page::FrameId,
    ) -> bool {
        let has_opener = |tab: &Tab| {
            let opener = tab.window.as_ref().map(|window| &window.opener);
            opener.is_some_and(|opener| self.get(opener).is_some())
        };
        if own {
            return !(session.tab.is_new_window() && has_opener(&session.tab));
        }
        let frame = frame.inner();
        // Chromium tells of the window first, on another way.
        let known = |coming: &HashMap<String, Coming>| {
            coming.contains_key(frame) || self.session_of(frame).is_some()
        };
        self.windows.until(LATE, known).await;
        if let Some(window) = self.session_of(frame) {
            let is_from = |window: &Window| window.opener == session.id;
            return window.tab.is_new_window() && window.tab.window.as_ref().is_some_and(is_from);
        }
        let coming = self.windows.0.borrow();
        coming
            .get(frame)
            .is_some_and(|window| session.has_target(&window.opener))
    }
}
