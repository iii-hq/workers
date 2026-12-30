//! Windows that a site opens (`window.open`, `target="_blank"`). Chromium makes
//! each a page of its own, and the worker takes that very page as a tab, beside
//! the one that opened it: `window.opener`, `postMessage` and a sign-in that
//! reports back need the page itself, not another one at its address.

use std::time::Duration;

use tokio::sync::watch;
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
    first: String,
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
    /// What its page opened since an agent last heard of it.
    pub fn take_opened(&self) -> Vec<Opened> {
        let mut opened = self.opened.lock().unwrap_or_else(|p| p.into_inner());
        let new = opened.drain(..).filter(|(at, _)| at.elapsed() < TOLD_FOR);
        new.map(|(_, window)| window).collect()
    }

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

    fn has_target(&self, target: &str) -> bool {
        self.kind == SessionKind::Launched && self.page.target_id().inner() == target
    }
}

/// Nobody can be at a window before it is a tab, and a page that asks stands
/// still, with all that the worker does to make it one: an `alert` is accepted
/// and the rest refused, until this is dropped.
async fn answer_for_nobody(page: &Page) -> Option<AbortOnDrop> {
    let asks = page.event_listener::<cdp_page::EventJavascriptDialogOpening>();
    let (mut asks, page) = (asks.await.ok()?, page.clone());
    Some(AbortOnDrop(tokio::spawn(async move {
        while let Some(ask) = asks.next().await {
            let accept = ask.r#type == cdp_page::DialogType::Alert;
            let answer = cdp_page::HandleJavaScriptDialogParams::new(accept);
            let _ = page.execute(answer).await;
        }
    })))
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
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
    fn session_of(&self, target: &str) -> Option<Arc<Session>> {
        let mut live = self.live_sessions().into_iter();
        live.find(|session| session.has_target(target))
    }

    /// The windows, awake or asleep, that pages of these tabs opened on their
    /// own.
    fn own_windows(&self, first: &str) -> usize {
        let tabs = self.list_tabs();
        let is_tab = |target: &str| self.session_of(target).is_some();
        let own = |window: &Window| window.first == first && window.by == By::Page;
        let coming = self.windows.0.borrow();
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
        let page = loop {
            let page = {
                let browser = shared.browser.lock().await;
                browser.get_page(target.to_string().into()).await
            };
            match page {
                Ok(page) => break page,
                Err(_) if is_gone() => return Ok(()),
                Err(CdpError::NotFound) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(error) => return Err(format!("its page did not open: {error}")),
            }
        };
        let _answers = answer_for_nobody(&page).await;
        // The two are in one window of the browser's, which draws the tab in
        // front alone: a page that believes it has the focus is drawn as well.
        // The new one hears nothing until its site has answered. Then it has a
        // document, or it is gone, as that was a download.
        let focus = || cdp_emulation::SetFocusEmulationEnabledParams::new(true);
        let _ = opener.page.execute(focus()).await;
        let answered = page.execute(focus()).await;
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
        if let Some(why) = going.and_then(|url| self.denied(&url)) {
            return Err(why);
        }

        // As `wake` does, for a page that is there already.
        let awake = self.activate_lock.lock().await;
        let request = OpenRequest {
            url: None,
            headful: None,
            read_only: opener.read_only,
            incognito: opener.incognito,
            ttl_ms: opener.tab.ttl_ms.map(|ttl| {
                let until = opener.tab.created_ms.saturating_add_unsigned(ttl);
                until.saturating_sub(now_ms()).max(1).unsigned_abs()
            }),
            proxy: opener.tab.proxy.clone(),
        };
        let id = self.next_id();
        if let Err(full) = self.make_room(&id).await
            && self.awake_windows(&window.first) >= MAX_OVER
        {
            return Err(full);
        }
        let mut tab = Tab::new(&id, &request, opener.tab.downloads_dir.clone());
        tab.window = Some(Window {
            opener: opener.id.clone(),
            first: window.first.clone(),
            by: window.by,
        });
        let tab = Arc::new(tab);
        self.put_beside(&tab);
        self.arm_expiry(&tab);
        let context = opener.context.clone();
        if let Some(context) = &context {
            context.tabs.fetch_add(1, Ordering::Relaxed);
        }
        let live = self.make_live(&tab, shared, page, context, false).await;
        drop(awake);
        let session = match live {
            Ok((session, _)) => session,
            Err(error) => {
                self.remove_tab(&id);
                self.windows.until(LATE, gone).await;
                return if is_gone() { Ok(()) } else { Err(error) };
            }
        };
        self.dress(&opener, &session).await;
        // The document that came before the worker listened.
        let url = session.page.url().await.ok().flatten().unwrap_or_default();
        if !url.is_empty() {
            tab.arrive(&url);
        }
        let denied = self.denied(&url);
        if denied.is_some() || is_gone() {
            // Nobody has heard of the tab yet.
            self.live
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&id);
            self.remove_tab(&id);
            session.shutdown().await;
            return denied.map_or(Ok(()), Err);
        }
        let (url, by) = (tab.url(), window.by);
        opener.note_opened(Opened {
            session_id: Some(id.clone()),
            url: Some(url.clone()),
            refused: None,
            times: None,
        });
        tracing::info!(session_id = %id, opener = %opener.id, ?by, "a site opened a window");
        self.emit_updated(&tab, true).await;
        let started = SessionStartedEvent {
            session_id: id.clone(),
            url: url.clone(),
            headless: session.headless,
            // Whoever watches the page has it on their screen.
            preview: by == By::Agent,
            opener: Some(opener.id.clone()),
            by: Some(by),
            timestamp: now_ms(),
        };
        let emitter = &self.emitter;
        emitter.emit(EventKind::SessionStarted, &id, &started).await;
        if !tab.is_new_window() {
            note_navigation(self, &session, &url).await;
        } else if tab.persists() {
            self.persist();
        }
        Ok(())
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
        let close = cdp_target::CloseTargetParams::new(target.to_string());
        let _ = shared.browser.lock().await.execute(close).await;
    }

    /// The first request of a window leaves before the worker holds the page
    /// to the operator's rules: one that brought a page they forbid closes.
    pub(super) fn check_window(self: &Arc<Self>, session: &Arc<Session>, url: &str) {
        let Some(window) = &session.tab.window else {
            return;
        };
        let Some(why) = self.denied(url) else {
            return;
        };
        tracing::warn!(session_id = %session.id, reason = %why, "a site's window was closed");
        if let Some(opener) = self.get(&window.opener) {
            opener.note_opened(Opened::refused(Some(url.to_string()), why));
        }
        let (sessions, id) = (self.clone(), session.id.clone());
        tokio::spawn(async move { sessions.stop(&id, "closed").await });
    }

    fn denied(&self, url: &str) -> Option<Refusal> {
        let config = self.config.load();
        let of_a_site = url.starts_with("http");
        of_a_site.then(|| origin_access_denial(&config, url))?
    }

    /// The tab must not sleep: somebody is at it (`Session::watched`), or a
    /// window of its is open, which may have something to tell it.
    pub(super) fn is_needed(&self, session: &Session) -> bool {
        let id = &session.id;
        let is_from = |window: &Window| window.opener == *id;
        session.watched()
            || self
                .windows
                .any(|window| session.has_target(&window.opener))
            || self
                .live_sessions()
                .iter()
                .any(|other| other.tab.window.as_ref().is_some_and(is_from))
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
