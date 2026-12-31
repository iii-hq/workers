//! Who has a page: the agent that acts in it, or the person who took it or was
//! asked for something there. The worker keeps it, so that every screen shows
//! the same and every agent is told the same.
//!
//! While a person has a page an agent may look, and its acts are not done. That
//! always ends, also when nobody says so. `session::holds` puts this to work.

pub mod words;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::caller::Conversation;
use crate::session::now_ms;
use crate::steps::Step;

/// An agent has a page until this long after its last act.
const RESTS: Duration = Duration::from_secs(2 * 60);
/// A person has one until this long after the last screen that showed it went:
/// time to fetch a code in another app.
const AWAY: Duration = Duration::from_secs(3 * 60);
/// Or after their last touch or key.
const STILL: Duration = Duration::from_secs(10 * 60);
/// What an agent asked for stays on the person's screen this long after the last
/// call that waited for it.
const ASKED: Duration = Duration::from_secs(10 * 60);
/// A tab whose time is over (`ttl_ms`) stays this long after a person's hold of
/// it: whoever gets it back has something to do there.
const BACK: Duration = Duration::from_secs(2 * 60);
/// What is over is remembered for the agent that asks later: so many, and this
/// long.
const MAX_ENDED: usize = 200;
const ENDED: Duration = Duration::from_secs(60 * 60);
/// An agent whose turn goes on hears of a page that is free by what it calls. Its
/// conversation gets no message about it any more once this long has passed.
const NEWS: Duration = Duration::from_secs(10 * 60);
/// Agents that hear of one hold's end.
const MAX_STOPPED: usize = 16;
/// Agents whose last answer on a page is remembered.
const MAX_SEEN: usize = 32;

/// `holder` in `browser::sessions::list` and `browser::on-session-updated`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Holder {
    pub kind: HolderKind,
    /// The agent's. For `asked` and `person`, that of the agent that asked, or
    /// that had the page before. Not there when no agent named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Conversation>,
    /// Since when, in ms.
    pub since: i64,
    /// What the person was asked for, the oldest of it. Always there for
    /// `asked`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Asked>,
    /// `person`: the screen the page was taken on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_id: Option<String>,
    /// `agent`: the newest of its steps. `browser::on-step` tells the next ones, and
    /// `browser::on-session-updated` has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HolderKind {
    /// An agent acts in the page, until two minutes after its last act.
    Agent,
    /// An agent asked for something that only a person can do
    /// (`browser::handoff`). No agent acts until it is done.
    Asked,
    /// A person took it (`browser::sessions::take`). No agent acts until they
    /// give it back.
    Person,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Asked {
    /// For `browser::handoff::confirm`.
    pub handoff_id: String,
    pub instructions: String,
    /// The words on the button that says it is done.
    pub confirm_label: String,
}

/// Where a page is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Place {
    pub url: String,
    pub title: String,
}

/// A moment, on both clocks: what a person is told, and what ends.
#[derive(Debug, Clone, Copy)]
pub struct Now {
    pub at: Instant,
    pub ms: i64,
}

impl Now {
    pub fn read() -> Self {
        Self {
            at: clock(),
            ms: now_ms(),
        }
    }
}

/// Goes on while the machine sleeps, as `Instant` alone does not everywhere: who
/// shut the laptop an hour ago does not have the page any more. The tests have
/// less time: theirs goes so many times faster.
fn clock() -> Instant {
    static START: LazyLock<(Instant, Duration, u32)> = LazyLock::new(|| {
        let times = std::env::var("BROWSER_TEST_HOLDS_FASTER").ok();
        let times = times.filter(|_| cfg!(debug_assertions));
        let times = times.and_then(|times| times.parse().ok()).unwrap_or(1);
        (Instant::now(), since_boot(), times)
    });
    let (start, booted, times) = *START;
    start + since_boot().saturating_sub(booted) * times
}

/// How long the machine is up, its sleep included.
#[cfg(unix)]
fn since_boot() -> Duration {
    // Each leaves the sleep out under the other's name.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: it writes to `now` alone.
    unsafe { libc::clock_gettime(CLOCK, &mut now) };
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

/// Windows counts the sleep in `Instant` too.
#[cfg(not(unix))]
fn since_boot() -> Duration {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed()
}

/// What a person did on a page, as far as an agent is told of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Touched,
    Typed,
    Scrolled,
    /// To another address, or back.
    Went,
    /// Nothing that an agent has to know of.
    Other,
    /// Their screen did it by itself: they may be gone.
    Automatic,
}

/// All that a person did on a page, counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Deeds {
    pub touched: u32,
    pub typed: u32,
    pub scrolled: u32,
    pub went: u32,
    /// Times they had the page to themselves.
    pub had: u32,
}

impl Deeds {
    fn add(&mut self, deed: Deed) {
        let count = match deed {
            Deed::Touched => &mut self.touched,
            Deed::Typed => &mut self.typed,
            Deed::Scrolled => &mut self.scrolled,
            Deed::Went => &mut self.went,
            Deed::Other | Deed::Automatic => return,
        };
        *count = count.saturating_add(1);
    }

    fn since(self, before: Self) -> Self {
        Self {
            touched: self.touched.saturating_sub(before.touched),
            typed: self.typed.saturating_sub(before.typed),
            scrolled: self.scrolled.saturating_sub(before.scrolled),
            went: self.went.saturating_sub(before.went),
            had: self.had.saturating_sub(before.had),
        }
    }
}

/// The conversation of an agent. None: of one that nothing names.
pub type Who = Option<String>;

struct Agent {
    who: Who,
    /// Which time this is that an agent has the page: an act of an earlier one
    /// of its own ends there and not here.
    turn: u64,
    since: i64,
    last: Instant,
    /// Acts that are not over.
    under_way: usize,
}

impl Agent {
    fn new(who: &Who, turn: u64, now: Now) -> Self {
        Self {
            who: who.clone(),
            turn,
            since: now.ms,
            last: now.at,
            under_way: 0,
        }
    }
}

/// An agent's act that may begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Begun {
    /// The page is another agent's from now on.
    pub is_new: bool,
    /// For `Holds::acted`.
    pub turn: u64,
    /// For `Holds::came_since`.
    pub times: u64,
}

#[derive(Default)]
struct Page {
    agent: Option<Agent>,
    hold: Option<u64>,
    /// Sequence number of its latest hold.
    times: u64,
    /// When its last hold ended.
    back: Option<Instant>,
    deeds: Deeds,
    /// `deeds` as of the last answer to each agent.
    seen: HashMap<Who, Deeds>,
}

impl Page {
    /// An agent knows of all until now. What it knew of before.
    fn sees(&mut self, who: &Who) -> Option<Deeds> {
        if self.seen.len() >= MAX_SEEN && !self.seen.contains_key(who) {
            self.seen.clear();
        }
        self.seen.insert(who.clone(), self.deeds)
    }
}

/// An agent that a person keeps from a page: it asked for something there, waits
/// for the page, or an act of its own was not done.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stopped {
    conversation: String,
    tab: String,
    /// What it has not heard yet: that what it asked for is done, or how an
    /// earlier hold of the page ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    how: Option<How>,
}

impl From<Free> for Stopped {
    fn from(free: Free) -> Self {
        Self {
            conversation: free.conversation,
            tab: free.tab,
            how: Some(free.how),
        }
    }
}

impl Hold {
    fn new(now: Now) -> Self {
        Self {
            taken: None,
            requests: Vec::new(),
            from: None,
            stopped: Vec::new(),
            went: None,
            said_by: None,
            touched: now.at,
        }
    }
}

/// The same once the page is free.
#[derive(Debug, Clone)]
struct Owed {
    hold: u64,
    free: Free,
    /// See `Hold::said_by`.
    said_by: Who,
    /// It was told, or need not be any more. It is kept for the next call of this
    /// agent that the same hold stopped, whose answer takes longer to write.
    settled: bool,
    /// The conversation that was told: this one's, or that of the agent that began
    /// it.
    told: Who,
    at: Instant,
}

/// A person's time with a page, and with the windows that it opened meanwhile.
/// Never empty.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Hold {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    taken: Option<Taken>,
    /// Oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    requests: Vec<Request>,
    /// Whose page it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Who,
    /// Who hears once it is over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    stopped: Vec<Stopped>,
    /// `GivenBack` or `Left`, for the person who is there or was. None: nobody
    /// came to what was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    went: Option<How>,
    /// The agent that said that it is done, as the person had told it so: it
    /// knows.
    #[serde(skip)]
    said_by: Who,
    /// The person's last touch or key.
    #[serde(skip, default = "clock")]
    touched: Instant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Taken {
    id: String,
    tab: String,
    viewer_id: String,
    since: i64,
    was: Place,
    /// When a screen last showed the page.
    #[serde(skip, default = "clock")]
    shown: Instant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Request {
    id: String,
    tab: String,
    who: Who,
    instructions: String,
    confirm_label: String,
    since: i64,
    was: Place,
    /// Calls that wait for it.
    #[serde(skip)]
    waiting: usize,
    /// When the last of them ended.
    #[serde(skip, default = "clock")]
    waited: Instant,
}

/// What `tabs.json` has of it, by tab. A worker that starts again while a person
/// has a page must not let an agent in: their screen still says that they have
/// it. The clocks begin again, so nothing stays held for good.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Kept {
    /// The same for the tabs that one hold is of.
    key: u64,
    #[serde(flatten)]
    hold: Hold,
}

impl Kept {
    /// Both files can have given out the same numbers while one was away.
    pub(crate) fn remap(
        &mut self,
        key: &mut impl FnMut(u64) -> u64,
        tab: &mut impl FnMut(&mut String),
    ) {
        self.key = key(self.key);
        if let Some(taken) = &mut self.hold.taken {
            tab(&mut taken.tab);
        }
        for request in &mut self.hold.requests {
            tab(&mut request.tab);
        }
        for stopped in &mut self.hold.stopped {
            tab(&mut stopped.tab);
        }
    }
}

/// How a person's time with a page ended, or a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    GivenBack,
    /// Nobody said so: they went away, or did nothing any more.
    Left,
    /// They pressed the button of the request beside the page.
    Confirmed,
    /// The same, on the page itself.
    InPage,
    /// No call waited for it for long.
    Expired,
    /// The same agent asked for something else.
    Replaced,
    Closed,
}

/// What a person had, or was asked for, and it is over.
#[derive(Debug, Clone)]
pub struct Ended {
    pub id: String,
    pub tab: String,
    /// It was something an agent had asked for, and not the page itself.
    pub request: bool,
    pub was: Place,
    pub since: i64,
    pub until: i64,
    pub how: How,
    /// The key of its hold, and `Hold::said_by`.
    hold: u64,
    said_by: Who,
    at: Instant,
}

/// A page is free again, for the agent that a person kept from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Free {
    /// The agent's, which may be a sub-agent's.
    pub conversation: String,
    pub tab: String,
    /// `Confirmed`: what it asked for is done. `GivenBack`, or `Left`.
    pub how: How,
}

/// Why no agent acts in a page now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// To wait for its end with `browser::handoff`.
    pub id: String,
    pub since: i64,
    /// What the person was asked for. None: they took the page.
    pub asked: Option<String>,
    /// Whose page it was, or who asked.
    pub of: Who,
}

/// What the observers of requests have to hear, in its order.
#[derive(Debug, Clone)]
pub enum Untold {
    Asked {
        tab: String,
        asked: Asked,
        since: i64,
    },
    Ended(Ended),
    /// This hold is over, and agents that it stopped are to hear (`Holds::owed`).
    Free(u64),
}

/// Who has each page.
#[derive(Default)]
pub struct Holds {
    pages: HashMap<String, Page>,
    holds: HashMap<u64, Hold>,
    /// Holds that began in all pages.
    times: u64,
    last: u64,
    ended: VecDeque<Ended>,
    untold: Vec<Untold>,
    /// Calls that wait for a page, by its tab: who makes them hears by them.
    waiting: Vec<(String, Who)>,
    owed: Vec<Owed>,
    /// Tabs whose hold ended.
    freed: Vec<String>,
    /// Goes up with every change of what `Kept` has.
    rev: u64,
}

impl Holds {
    fn page(&mut self, tab: &str) -> &mut Page {
        self.pages.entry(tab.to_string()).or_default()
    }

    fn hold(&self, tab: &str) -> Option<&Hold> {
        self.holds.get(&self.pages.get(tab)?.hold?)
    }

    /// The hold of a page, by its key, which begins for this page alone when there
    /// is none.
    fn begin(&mut self, tab: &str, now: Now) -> (u64, &mut Hold) {
        self.rev += 1;
        let key = match self.pages.get(tab).and_then(|page| page.hold) {
            Some(key) => key,
            None => {
                self.last += 1;
                self.times += 1;
                let times = self.times;
                self.page(tab).times = times;
                self.last
            }
        };
        self.page(tab).hold = Some(key);
        // Whoever has not heard yet that the last one is over hears after this.
        let owed = self.settles(|owed| owed.free.tab == tab);
        let stopped = owed.into_iter().map(Stopped::from).collect();
        let hold = self.holds.entry(key).or_insert_with(|| Hold {
            stopped,
            ..Hold::new(now)
        });
        (key, hold)
    }

    fn new_id(&mut self, now: Now) -> String {
        // The time keeps a worker that started again from giving an id twice:
        // an answer to the earlier one must not count for the later.
        self.last += 1;
        format!("h{}-{}", now.ms, self.last)
    }

    pub fn holder(&self, tab: &str) -> Option<Holder> {
        let named = |who: &Who| who.as_deref().map(Conversation::unnamed);
        let Some(hold) = self.hold(tab) else {
            let agent = self.pages.get(tab)?.agent.as_ref()?;
            return Some(Holder {
                kind: HolderKind::Agent,
                conversation: named(&agent.who),
                since: agent.since,
                request: None,
                viewer_id: None,
                step: None,
            });
        };
        let first = hold.requests.first();
        let request = first.map(|request| Asked {
            handoff_id: request.id.clone(),
            instructions: request.instructions.clone(),
            confirm_label: request.confirm_label.clone(),
        });
        let held = self.held(tab)?;
        Some(Holder {
            kind: match hold.taken {
                Some(_) => HolderKind::Person,
                None => HolderKind::Asked,
            },
            conversation: named(&held.of),
            since: held.since,
            request,
            viewer_id: hold.taken.as_ref().map(|taken| taken.viewer_id.clone()),
            step: None,
        })
    }

    /// Why no agent acts in this page now, if so.
    pub fn held(&self, tab: &str) -> Option<Held> {
        let hold = self.hold(tab)?;
        if let Some(taken) = &hold.taken {
            return Some(Held {
                id: taken.id.clone(),
                since: taken.since,
                asked: None,
                of: hold.from.clone(),
            });
        }
        let request = hold.requests.first()?;
        Some(Held {
            id: request.id.clone(),
            since: request.since,
            asked: Some(request.instructions.clone()),
            of: request.who.clone(),
        })
    }

    pub fn is_held(&self, tab: &str) -> bool {
        self.pages.get(tab).is_some_and(|page| page.hold.is_some())
    }

    /// How long a tab stays whose time is over. None: until the person who has it,
    /// or was asked for something there, is done.
    pub fn stays(&self, tab: &str, now: Now) -> Option<Duration> {
        let Some(page) = self.pages.get(tab) else {
            return Some(Duration::ZERO);
        };
        let left = |back: Instant| BACK.saturating_sub(now.at.saturating_duration_since(back));
        match page.hold {
            Some(_) => None,
            None => Some(page.back.map_or(Duration::ZERO, left)),
        }
    }

    /// Nothing ends by itself.
    pub fn is_idle(&self) -> bool {
        self.holds.is_empty()
            && self.owed.iter().all(|owed| owed.settled)
            && self.pages.values().all(|page| page.agent.is_none())
    }

    #[cfg(test)]
    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn untold(&mut self) -> Vec<Untold> {
        std::mem::take(&mut self.untold)
    }

    /// The tabs whose hold ended since this was last asked, those too of which
    /// nobody saw that they were held.
    pub fn freed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.freed)
    }

    /// Holds that began in all pages, for `came_since`.
    pub fn times(&self) -> u64 {
        self.times
    }

    pub fn held_since(&self, tab: &str, times: u64) -> bool {
        self.pages
            .get(tab)
            .is_some_and(|page| page.times > times || page.hold.is_some())
    }

    /// Whether a person took the page, or was asked for something there, since it
    /// had `times` holds. None: any page. It may be over again.
    pub fn came_since(&self, tab: Option<&str>, times: u64) -> bool {
        match tab {
            // What waits for a tab that is closed fails by itself.
            Some(tab) => self.pages.get(tab).is_some_and(|page| page.times != times),
            None => self.times != times,
        }
    }

    // -----------------------------------------------------------------------
    // Agents

    /// An agent is about to act. Every act that may is ended by `acted`. Whoever
    /// acted last has the page.
    pub fn acts(&mut self, tab: &str, who: &Who, now: Now) -> Result<Begun, Held> {
        if let Some(held) = self.held(tab) {
            return Err(held);
        }
        self.settles(|owed| owed.free.tab == tab);
        self.last += 1;
        let turn = self.last;
        let page = self.page(tab);
        // What the person does from now on is news to it, also the first time.
        if !page.seen.contains_key(who) {
            page.sees(who);
        }
        let is_new = page.agent.as_ref().is_none_or(|agent| agent.who != *who);
        let new = || Agent::new(who, turn, now);
        let mut agent = page.agent.take().filter(|_| !is_new).unwrap_or_else(new);
        agent.last = now.at;
        agent.under_way += 1;
        let turn = agent.turn;
        page.agent = Some(agent);
        Ok(Begun {
            is_new,
            turn,
            times: page.times,
        })
    }

    /// A person keeps this agent from the page, by `held`: its conversation hears
    /// once that is over. One that names none can't.
    pub fn stops(&mut self, tab: &str, who: &Who, held: &str, now: Now) {
        let Some(conversation) = who else {
            return;
        };
        let stopped = |how| Stopped {
            conversation: conversation.clone(),
            tab: tab.to_string(),
            how,
        };
        let key = self.pages.get(tab).and_then(|page| page.hold);
        if let Some(hold) = key.and_then(|key| self.holds.get_mut(&key)) {
            let is_it = |other: &Stopped| other.conversation == *conversation && other.tab == tab;
            if !hold.stopped.iter().any(is_it) && hold.stopped.len() < MAX_STOPPED {
                hold.stopped.push(stopped(None));
                self.rev += 1;
            }
            return;
        }
        // It ended while the agent's answer was written, and an agent that acted
        // there since has the page.
        if self.pages.get(tab).is_none_or(|page| page.agent.is_some()) {
            return;
        }
        let Some(ended) = self.ended(held) else {
            return;
        };
        let how = match ended.how {
            How::Left => How::Left,
            How::GivenBack | How::Confirmed | How::InPage => How::GivenBack,
            How::Expired | How::Replaced | How::Closed => return,
        };
        let key = ended.hold;
        let over = Hold {
            stopped: vec![stopped(Some(how))],
            said_by: ended.said_by.clone(),
            ..Hold::new(now)
        };
        self.owe(key, over, now);
    }

    /// `turn`: that of the act.
    pub fn acted(&mut self, tab: &str, turn: u64, now: Now) {
        let agent = self.pages.get_mut(tab).and_then(|page| page.agent.as_mut());
        if let Some(agent) = agent.filter(|agent| agent.turn == turn) {
            agent.last = now.at;
            agent.under_way = agent.under_way.saturating_sub(1);
        }
    }

    /// An agent looks: a page that it has stays its own.
    pub fn looks(&mut self, tab: &str, who: &Who, now: Now) {
        let agent = self.pages.get_mut(tab).and_then(|page| page.agent.as_mut());
        if let Some(agent) = agent.filter(|agent| agent.who == *who) {
            agent.last = now.at;
        }
    }

    /// What the person did on a page since the last answer to this agent, which
    /// is told of it once.
    pub fn news(&mut self, tab: &str, who: &Who) -> Deeds {
        self.hears(tab, who);
        let page = self.page(tab);
        let before = page.sees(who);
        before.map_or_else(Deeds::default, |before| page.deeds.since(before))
    }

    /// A tab that an agent opened is its own from the start.
    pub fn opened(&mut self, tab: &str, who: &Who, now: Now) {
        self.last += 1;
        let turn = self.last;
        let page = self.page(tab);
        page.sees(who);
        page.agent = Some(Agent::new(who, turn, now));
    }

    /// A window that the page of `opener` opened. One of a page that a person has
    /// is theirs too: a site's sign-in often is one. `for_agent`: an agent's act
    /// opened it.
    pub fn window(&mut self, tab: &str, opener: &str, for_agent: bool, now: Now) {
        let Some(from) = self.pages.get(opener) else {
            return;
        };
        if let Some(key) = from.hold {
            self.times += 1;
            let times = self.times;
            let page = self.page(tab);
            page.hold = Some(key);
            page.times = times;
            self.rev += 1;
        } else if for_agent && let Some(agent) = &from.agent {
            let who = agent.who.clone();
            self.opened(tab, &who, now);
        }
    }

    // -----------------------------------------------------------------------
    // Persons

    pub fn did(&mut self, tab: &str, deed: Deed, now: Now) {
        let page = self.page(tab);
        page.deeds.add(deed);
        let hold = page.hold.and_then(|key| self.holds.get_mut(&key));
        if let Some(hold) = hold.filter(|_| deed != Deed::Automatic) {
            hold.touched = now.at;
            if hold.went.is_none() {
                hold.went = Some(How::Left);
                self.rev += 1;
            }
        }
    }

    /// A person takes a page. `of`: the conversation of the tab. Taken again on
    /// another screen it is still the same person's.
    pub fn take(&mut self, tab: &str, viewer_id: &str, of: &Who, was: Place, now: Now) {
        let id = self.new_id(now);
        let agent = self.page(tab).agent.take().and_then(|agent| agent.who);
        let (_, hold) = self.begin(tab, now);
        hold.touched = now.at;
        hold.went = Some(How::Left);
        if let Some(taken) = &mut hold.taken {
            taken.viewer_id = viewer_id.to_string();
            taken.shown = now.at;
            return;
        }
        let asker = hold.requests.first().and_then(|first| first.who.clone());
        hold.from = agent.or(asker).or_else(|| of.clone());
        hold.taken = Some(Taken {
            id,
            tab: tab.to_string(),
            viewer_id: viewer_id.to_string(),
            since: now.ms,
            was,
            shown: now.at,
        });
    }

    /// False when nobody had taken it.
    pub fn give_back(&mut self, tab: &str, now: Now) -> bool {
        let key = self.pages.get(tab).and_then(|page| page.hold);
        key.is_some_and(|key| self.end_taken(key, How::GivenBack, now))
    }

    fn end_taken(&mut self, key: u64, how: How, now: Now) -> bool {
        let Some(hold) = self.holds.get_mut(&key) else {
            return false;
        };
        let Some(taken) = hold.taken.take() else {
            return false;
        };
        if how != How::Closed {
            hold.went = Some(how);
        }
        hold.said_by = None;
        self.rev += 1;
        self.end(Ended {
            id: taken.id,
            tab: taken.tab,
            request: false,
            was: taken.was,
            since: taken.since,
            until: now.ms,
            how,
            hold: key,
            said_by: None,
            at: now.at,
        });
        self.settle(key, now);
        true
    }

    fn end(&mut self, ended: Ended) {
        let old = |old: &Ended| ended.at.saturating_duration_since(old.at) > ENDED;
        self.ended.retain(|other| !old(other));
        if self.ended.len() == MAX_ENDED {
            self.ended.pop_front();
        }
        self.ended.push_back(ended);
    }

    /// A hold with nothing in it any more is over.
    fn settle(&mut self, key: u64, now: Now) {
        let is_over = |hold: &Hold| hold.taken.is_none() && hold.requests.is_empty();
        if !self.holds.get(&key).is_some_and(is_over) {
            return;
        }
        let hold = self.holds.remove(&key);
        for (tab, page) in self.pages.iter_mut().filter(|(_, p)| p.hold == Some(key)) {
            self.freed.push(tab.clone());
            page.hold = None;
            page.back = Some(now.at);
            page.deeds.had = page.deeds.had.saturating_add(1);
        }
        if let Some(hold) = hold {
            self.owe(key, hold, now);
        }
    }

    // -----------------------------------------------------------------------
    // Who hears that a page is free

    /// This agent has an answer that says how it is with the page now.
    pub fn hears(&mut self, tab: &str, who: &Who) {
        let is_it = |on: &str, of: &String| on == tab && who.as_ref() == Some(of);
        self.settles(|Owed { free, .. }| is_it(&free.tab, &free.conversation));
        let key = self.pages.get(tab).and_then(|page| page.hold);
        if let Some(hold) = key.and_then(|key| self.holds.get_mut(&key)) {
            for stopped in &mut hold.stopped {
                if stopped.how.is_some() && is_it(&stopped.tab, &stopped.conversation) {
                    stopped.how = None;
                    self.rev += 1;
                }
            }
        }
    }

    /// Nothing more is said to these. Returns those of them that had not heard.
    fn settles(&mut self, is_it: impl Fn(&Owed) -> bool) -> Vec<Free> {
        let mut settled = Vec::new();
        for owed in &mut self.owed {
            if !owed.settled && is_it(owed) {
                owed.settled = true;
                settled.push(owed.free.clone());
            }
        }
        settled
    }

    /// This hold is over. Nobody hears when no person ever came: whoever asked
    /// would ask again, each time that its request ends by itself.
    fn owe(&mut self, key: u64, hold: Hold, now: Now) {
        let had = self.owed(key).is_some();
        for stopped in hold.stopped {
            let Stopped {
                conversation,
                tab,
                how,
            } = stopped;
            let how = match how {
                Some(How::Confirmed) => how,
                _ => hold.went.or(how),
            };
            // One for all the pages of a hold, and for all calls that it stopped.
            let is_owed = |owed: &Owed| owed.hold == key && owed.free.conversation == conversation;
            if self.owed.iter().any(is_owed) {
                continue;
            }
            let settled = hold.said_by.as_ref() == Some(&conversation);
            self.owed.extend(how.map(|how| Owed {
                hold: key,
                free: Free {
                    conversation,
                    tab,
                    how,
                },
                said_by: hold.said_by.clone(),
                settled,
                told: None,
                at: now.at,
            }));
        }
        // Whoever tells the others of this hold tells these too.
        if !had && self.owed(key).is_some() {
            self.untold.push(Untold::Free(key));
        }
    }

    /// Who may hear now that this hold is over: not yet who has a call that waits
    /// for the page, and hears by it. None: nobody is left. Whoever calls for
    /// something on the page knows (`news`), and once an agent acts there it is
    /// nobody else's (`acts`). A person who has it again takes them along
    /// (`begin`).
    pub fn owed(&self, hold: u64) -> Option<Vec<Free>> {
        let of_hold = self.owed.iter().filter(|owed| owed.hold == hold);
        let all = of_hold.filter(|owed| !owed.settled).map(|owed| &owed.free);
        let all: Vec<&Free> = all.collect();
        let waits = |free: &&Free| {
            let mut waiting = self.waiting.iter();
            waiting.any(|(tab, who)| *tab == free.tab && who.as_ref() == Some(&free.conversation))
        };
        let ready = all.iter().filter(|free| !waits(free));
        (!all.is_empty()).then(|| ready.map(|free| (**free).clone()).collect())
    }

    /// It is told now, in `conversation`, and never again. False: not any more, not
    /// yet, or that one knows.
    pub fn tells(&mut self, hold: u64, free: &Free, conversation: &str) -> bool {
        if !self.owed(hold).is_some_and(|ready| ready.contains(free)) {
            return false;
        }
        // By its own part, or for another sub-agent of its.
        let heard = |owed: &Owed| owed.hold == hold && owed.told.as_deref() == Some(conversation);
        let is_told = self.owed.iter().any(heard);
        let is_it = |owed: &&mut Owed| !owed.settled && owed.hold == hold && owed.free == *free;
        let Some(owed) = self.owed.iter_mut().find(is_it) else {
            return false;
        };
        owed.settled = true;
        let page = self.pages.get(&free.tab);
        let seen = page.and_then(|page| page.seen.get(&Some(conversation.to_string())));
        let knows = seen
            .zip(page)
            .is_some_and(|(seen, page)| seen.had == page.deeds.had);
        let tells = !is_told && !knows && owed.said_by.as_deref() != Some(conversation);
        if tells {
            owed.told = Some(conversation.to_string());
        }
        tells
    }

    // -----------------------------------------------------------------------
    // Requests

    /// An agent asks for something on a page. Asked for again it is the same
    /// request, and something else takes the place of what no call of this agent
    /// waits for any more. The id, and whether it is new.
    pub fn ask(
        &mut self,
        tab: &str,
        who: &Who,
        instructions: &str,
        confirm_label: &str,
        was: Place,
        now: Now,
    ) -> (String, bool) {
        let theirs = |request: &Request| request.tab == tab && request.who == *who;
        let same = |request: &&Request| {
            theirs(request)
                && request.instructions == instructions
                && request.confirm_label == confirm_label
        };
        let hold = self.hold(tab);
        if let Some(same) = hold.and_then(|hold| hold.requests.iter().find(same)) {
            return (same.id.clone(), false);
        }
        let id = self.new_id(now);
        self.page(tab).agent = None;
        let (key, hold) = self.begin(tab, now);
        let left = |request: &mut Request| theirs(request) && request.waiting == 0;
        let gone: Vec<Request> = hold.requests.extract_if(.., left).collect();
        hold.requests.push(Request {
            id: id.clone(),
            tab: tab.to_string(),
            who: who.clone(),
            instructions: instructions.to_string(),
            confirm_label: confirm_label.to_string(),
            since: now.ms,
            was,
            waiting: 0,
            waited: now.at,
        });
        // What it asked for before may be done, and this is not.
        hold.stopped
            .retain(|other| other.tab != tab || who.as_ref() != Some(&other.conversation));
        for request in gone {
            self.end_request(key, request, How::Replaced, now);
        }
        self.stops(tab, who, &id, now);
        self.untold.push(Untold::Asked {
            tab: tab.to_string(),
            asked: Asked {
                handoff_id: id.clone(),
                instructions: instructions.to_string(),
                confirm_label: confirm_label.to_string(),
            },
            since: now.ms,
        });
        (id, true)
    }

    /// `key`: of its hold.
    fn end_request(&mut self, key: u64, request: Request, how: How, now: Now) {
        self.rev += 1;
        let hold = self.holds.get(&key);
        let ended = Ended {
            id: request.id,
            tab: request.tab,
            request: true,
            was: request.was,
            since: request.since,
            until: now.ms,
            how,
            hold: key,
            said_by: hold.and_then(|hold| hold.said_by.clone()),
            at: now.at,
        };
        self.untold.push(Untold::Ended(ended.clone()));
        self.end(ended);
    }

    /// What waits on a tab for a person, oldest first, and since when.
    pub fn requests(&self, tab: &str) -> Vec<(Asked, i64)> {
        let all = self.hold(tab).into_iter().flat_map(|hold| &hold.requests);
        all.filter(|request| request.tab == tab)
            .map(|request| {
                let asked = Asked {
                    handoff_id: request.id.clone(),
                    instructions: request.instructions.clone(),
                    confirm_label: request.confirm_label.clone(),
                };
                (asked, request.since)
            })
            .collect()
    }

    /// What this agent itself waits for on a tab.
    pub fn own_request(&self, tab: &str, who: &Who) -> Option<String> {
        let mut all = self.hold(tab)?.requests.iter();
        let own = all.find(|request| request.tab == tab && request.who == *who);
        own.map(|request| request.id.clone())
    }

    fn request(&mut self, id: &str) -> Option<&mut Request> {
        let mut all = self.holds.values_mut().flat_map(|hold| &mut hold.requests);
        all.find(|request| request.id == id)
    }

    pub fn tab_of(&mut self, id: &str) -> Option<String> {
        self.request(id)
            .map(|request| request.tab.clone())
            .or_else(|| self.ended(id).map(|ended| ended.tab.clone()))
            .or_else(|| {
                self.holds
                    .values()
                    .filter_map(|hold| hold.taken.as_ref())
                    .find(|taken| taken.id == id)
                    .map(|taken| taken.tab.clone())
            })
    }

    pub fn is_open(&mut self, id: &str) -> bool {
        self.request(id).is_some()
    }

    pub fn has_taken(&self, id: &str) -> bool {
        let mut taken = self.holds.values().filter_map(|hold| hold.taken.as_ref());
        taken.any(|taken| taken.id == id)
    }

    pub fn ended(&self, id: &str) -> Option<&Ended> {
        self.ended.iter().find(|ended| ended.id == id)
    }

    /// A call of this agent waits for a page, until `waited`. `id`: for a request.
    pub fn waits(&mut self, tab: &str, who: &Who, id: Option<&str>) {
        self.waiting.push((tab.to_string(), who.clone()));
        if let Some(request) = id.and_then(|id| self.request(id)) {
            request.waiting += 1;
        }
    }

    pub fn waited(&mut self, tab: &str, who: &Who, id: Option<&str>, now: Now) {
        let mut waiting = self.waiting.iter();
        if let Some(at) = waiting.position(|(on, of)| on == tab && of == who) {
            self.waiting.swap_remove(at);
        }
        if let Some(request) = id.and_then(|id| self.request(id)) {
            request.waiting = request.waiting.saturating_sub(1);
            request.waited = now.at;
        }
    }

    /// It is done: a request, by its id, or the oldest of a tab. `by`: the agent
    /// that the person told so. None: they said so themselves, and that gives the
    /// page back too.
    pub fn confirm(
        &mut self,
        id: Option<&str>,
        tab: Option<&str>,
        by: Option<&Who>,
        how: How,
        now: Now,
    ) -> Option<String> {
        let is = |request: &Request| match (id, tab) {
            (Some(id), _) => request.id == id,
            (None, Some(tab)) => request.tab == tab,
            (None, None) => false,
        };
        let mut found = self.holds.iter().filter_map(|(key, hold)| {
            let at = hold.requests.iter().position(is)?;
            Some((*key, at))
        });
        let (key, at) = found.next()?;
        let hold = self.holds.get_mut(&key)?;
        let request = hold.requests.remove(at);
        let done = request.id.clone();
        hold.went = Some(How::GivenBack);
        hold.said_by = by.cloned().flatten();
        let is_news = by.is_none_or(|by| *by != request.who);
        for of in hold.stopped.iter_mut().filter(|_| is_news) {
            if of.tab == request.tab && request.who.as_ref() == Some(&of.conversation) {
                of.how = Some(How::Confirmed);
            }
        }
        self.end_request(key, request, how, now);
        if by.is_none() {
            self.end_taken(key, How::GivenBack, now);
        }
        self.settle(key, now);
        Some(done)
    }

    // -----------------------------------------------------------------------
    // Ends

    /// A profile closed to agents. Keep a page the person took.
    pub fn screens_only(&mut self, tab: &str, now: Now) {
        self.times += 1;
        let times = self.times;
        let key = self.pages.get_mut(tab).and_then(|page| {
            page.agent = None;
            page.times = times;
            page.hold
        });
        self.end_requests(tab, key, now);
    }

    /// The tab is closed.
    pub fn gone(&mut self, tab: &str, now: Now) {
        let key = self.pages.remove(tab).and_then(|page| page.hold);
        self.end_requests(tab, key, now);
    }

    fn end_requests(&mut self, tab: &str, key: Option<u64>, now: Now) {
        self.owed.retain(|owed| owed.free.tab != tab);
        let Some((key, hold)) = key.and_then(|key| Some((key, self.holds.get_mut(&key)?))) else {
            return;
        };
        let gone: Vec<Request> = hold
            .requests
            .extract_if(.., |request| request.tab == tab)
            .collect();
        let before = hold.stopped.len();
        hold.stopped.retain(|stopped| stopped.tab != tab);
        if before != hold.stopped.len() {
            self.rev += 1;
        }
        for request in gone {
            self.end_request(key, request, How::Closed, now);
        }
        // A window that it opened may be left: the person is there now.
        if !self.pages.values().any(|page| page.hold == Some(key)) {
            self.end_taken(key, How::Closed, now);
        }
        self.settle(key, now);
    }

    /// End what ends by itself. `shown`: the tabs whose page is on a screen.
    pub fn pass(&mut self, shown: &HashSet<String>, now: Now) {
        let past = |at: Instant, time| now.at.saturating_duration_since(at) >= time;
        self.owed.retain(|owed| !past(owed.at, NEWS));
        for page in self.pages.values_mut() {
            let rests = |agent: &Agent| agent.under_way == 0 && past(agent.last, RESTS);
            if page.agent.as_ref().is_some_and(rests) {
                page.agent = None;
            }
        }
        for key in self.holds.keys().copied().collect::<Vec<_>>() {
            let is_shown =
                |(tab, page): (&String, &Page)| page.hold == Some(key) && shown.contains(tab);
            let on_screen = self.pages.iter().any(is_shown);
            let Some(hold) = self.holds.get_mut(&key) else {
                continue;
            };
            let still = hold.touched;
            // Not while a person is at it, who would lose the button they need.
            let old = |request: &mut Request| {
                request.waiting == 0 && past(request.waited.max(still), ASKED)
            };
            let gone: Vec<Request> = hold.requests.extract_if(.., old).collect();
            let left = hold.taken.as_mut().is_some_and(|taken| {
                if on_screen {
                    taken.shown = now.at;
                }
                past(taken.shown, AWAY) || past(still, STILL)
            });
            for request in gone {
                self.end_request(key, request, How::Expired, now);
            }
            if left {
                self.end_taken(key, How::Left, now);
            }
            self.settle(key, now);
        }
    }

    // -----------------------------------------------------------------------
    // Across a start of the worker

    pub fn kept(&self, tab: &str) -> Option<Kept> {
        let key = self.pages.get(tab)?.hold?;
        let hold = self.holds.get(&key)?.clone();
        Some(Kept { key, hold })
    }

    pub fn restore(&mut self, tab: &str, kept: Kept) {
        let Kept { key, hold } = kept;
        self.last = self.last.max(key);
        self.holds.entry(key).or_insert(hold);
        self.page(tab).hold = Some(key);
    }
}

#[cfg(test)]
mod tests;
