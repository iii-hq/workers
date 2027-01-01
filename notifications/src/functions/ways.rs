//! `notifications::ways::*`: the person's choice of a way, and the calls of it.
//! None of it is for an agent.

use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Notifications;
use crate::caller::Caller;
use crate::decide::{Event, Op, Reached, ToWay};
use crate::desk::now_ms;
use crate::refusal::{PERSON_ONLY, Refusal, UNAVAILABLE, UNKNOWN, bad};
use crate::ways::{Call, HELLO, Offer, Quiet, TEST, Way, Ways};

pub const WAYS_LIST_FN: &str = "notifications::ways::list";
pub const WAYS_SET_FN: &str = "notifications::ways::set";
pub const WAYS_QUIET_FN: &str = "notifications::ways::quiet";
pub const WAYS_TEST_FN: &str = "notifications::ways::test";
pub const ON_WAYS_CHANGED_FN: &str = "notifications::on-ways-changed";

pub(super) const WAYS_LIST_DESCRIPTION: &str = "For the person's own screens: the ways to reach them when they are at no \
     console. `offered` is what workers offer, in their own words, `on` the one that is switched on, `quiet` the hours in \
     which only the topics named there get through.";
pub(super) const WAYS_SET_DESCRIPTION: &str = "For the person's own screens: switches a way on by its `function_id`, or \
     off with `on: false`. One at a time. Whoever does it, the way says so at once. At first only fixed words go there; \
     `titles: true`, once it is on, sends the titles too, which an agent may have written.";
pub(super) const WAYS_QUIET_DESCRIPTION: &str = "For the person's own screens: the hours in which nothing goes to a way \
     but the topics in `but`: { quiet: { from: \"22:00\", to: \"07:00\", time_zone: \"Europe/Lisbon\", but: [\"needs-you\"] } }. \
     Without `quiet` there are none.";
pub(super) const WAYS_TEST_DESCRIPTION: &str =
    "For the person's own screens: sends a few fixed words to the way that is on.";
pub(super) const ON_WAYS_CHANGED_DESCRIPTION: &str = "The way was switched, or is off because another worker answers \
     under its function (`why`). For consoles: agents cannot observe it.";

/// How long until the answer of a way is written down again when that failed.
const RETRY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct WaysListRequest {}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct WaysAnswer {
    pub offered: Vec<Way>,
    #[serde(flatten)]
    pub ways: Ways,
    /// What became of the words it sent just now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent: Option<Sent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Sent {
    Sent,
    Refused,
    Unknown,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct WaysSetRequest {
    pub on: bool,
    /// One of `offered`.
    #[serde(default)]
    pub function_id: Option<String>,
    /// The worker that offered it. Another one answers there by now: nothing is
    /// switched on.
    #[serde(default)]
    pub worker: Option<String>,
    /// Absent: as it is.
    #[serde(default)]
    pub titles: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct WaysQuietRequest {
    #[serde(default)]
    pub quiet: Option<Quiet>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// Another worker answers under its function, or it is no way any more.
    OtherWorker,
}

/// `notifications::on-ways-changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WaysChanged {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Way>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<Way>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
}

fn person_only(caller: &Caller) -> Result<(), Refusal> {
    match caller {
        Caller::Agent(_) => Err(Refusal::new(
            PERSON_ONLY,
            "how the person is reached away from a console is theirs to choose, in the settings \
             under Notifications",
        )),
        Caller::Program(_) => Ok(()),
    }
}

fn revision() -> u64 {
    u64::try_from(now_ms()).unwrap_or(0)
}

impl Notifications {
    pub async fn ways_list(
        &self,
        caller: Caller,
        _: WaysListRequest,
    ) -> Result<WaysAnswer, Refusal> {
        person_only(&caller)?;
        self.ways_answer(None).await
    }

    async fn ways_answer(&self, sent: Option<Sent>) -> Result<WaysAnswer, Refusal> {
        let offered = self.catalogue.offered().await.map_err(|_| {
            Refusal::new(
                UNAVAILABLE,
                "the engine did not say what there is; try again",
            )
        });
        Ok(WaysAnswer {
            // What was sent is said also when nobody can say what else there is.
            offered: match sent {
                None => offered?,
                Some(_) => offered.unwrap_or_default(),
            },
            ways: self.desk.ways().await?,
            sent,
        })
    }

    /// Puts `now` in the place of what `may` accepts there.
    async fn switch(
        &self,
        now: Option<Way>,
        why: Option<Why>,
        may: impl Fn(Option<&Way>) -> Result<(), Refusal>,
    ) -> Result<Option<Way>, Refusal> {
        let (before, doubt) = self
            .desk
            .change_ways(|ways| {
                may(ways.on.as_ref())?;
                Ok(std::mem::replace(&mut ways.on, now.clone()))
            })
            .await?;
        if before != now {
            let changed = WaysChanged {
                before: before.clone(),
                now,
                why,
            };
            self.bus.emit(crate::bus::Event {
                function_id: ON_WAYS_CHANGED_FN,
                event: serde_json::json!(changed),
                waits: true,
            });
        }
        doubt.map_or(Ok(before), Err)
    }

    pub async fn ways_set(
        &self,
        caller: Caller,
        request: WaysSetRequest,
    ) -> Result<WaysAnswer, Refusal> {
        person_only(&caller)?;
        if !request.on {
            if request.titles == Some(true) {
                return Err(bad("titles go with a way that is on"));
            }
            self.switch(None, None, |_| Ok(())).await?;
            return self.ways_answer(None).await;
        }
        let Some(function_id) = request.function_id else {
            return Err(bad(
                "function_id is one of what notifications::ways::list offers",
            ));
        };
        let mut way = match self.catalogue.look_up(&function_id).await {
            Offer::Way(way) => way,
            Offer::Other => return Err(bad("this function is no way to reach the person")),
            Offer::Nobody => {
                return Err(Refusal::new(
                    UNAVAILABLE,
                    "nobody answers under this function now; try again when its worker runs",
                ));
            }
        };
        if request.worker.is_some_and(|worker| worker != way.worker) {
            return Err(Refusal::new(
                UNAVAILABLE,
                "another worker answers under this function now; look at what is offered again",
            ));
        }
        let is_on = self.desk.ways().await?.on;
        let as_it_is = is_on.clone().filter(|on| on.is_the_same(&way));
        let is_new = as_it_is.is_none();
        // They are asked for beside a way that is on: a yes to one is none to
        // another, nor to the same one once it was off.
        if is_new && request.titles == Some(true) {
            return Err(bad("switch the way on first, then let the titles go there"));
        }
        if way.fixed_words && request.titles == Some(true) {
            return Err(bad(
                "this way shows words of its own only, so no titles go there",
            ));
        }
        match &as_it_is {
            Some(on) => {
                way.titles = !way.fixed_words && request.titles.unwrap_or(on.titles);
                (way.is_new, way.since_ms) = (on.is_new, on.since_ms);
            }
            None => way.since_ms = now_ms(),
        }
        self.switch(Some(way.clone()), None, |on| match on == is_on.as_ref() {
            true => Ok(()),
            false => Err(Refusal::new(
                UNAVAILABLE,
                "it was switched at the same moment, so nothing was done; try again",
            )),
        })
        .await?;
        let sent = match way.is_new {
            true => Some(self.says_hello(&way).await),
            false => None,
        };
        self.ways_answer(sent).await
    }

    /// The way says that it is on, before anything else goes there, whoever
    /// switched it.
    async fn says_hello(&self, way: &Way) -> Sent {
        // One after the other, so that it is said once.
        let _one = self.hello.lock().await;
        let on = self.desk.ways().await.ok().and_then(|ways| ways.on);
        let is_it = |on: &Way| on.is_the_same(way) && on.since_ms == way.since_ms;
        match on.filter(is_it) {
            None => return Sent::Refused,
            Some(on) if !on.is_new => return Sent::Sent,
            Some(_) => {}
        }
        let sent = self.say(way, "hello", HELLO).await;
        if sent != Sent::Refused {
            let said = self.desk.change_ways(|ways| {
                if let Some(on) = ways.on.as_mut().filter(|on| is_it(on)) {
                    on.is_new = false;
                }
                Ok(())
            });
            // Unwritten, it says so once more.
            if said.await.is_err() {
                tracing::warn!("that the way said hello could not be written down");
            }
        }
        sent
    }

    async fn say(&self, way: &Way, kind: &str, words: &str) -> Sent {
        let call = Call::about_itself(kind, words, revision());
        match self.catalogue.call(way, &call).await {
            Reached::Sent => Sent::Sent,
            Reached::Refused | Reached::NoWay | Reached::Off => Sent::Refused,
            Reached::Unknown => Sent::Unknown,
        }
    }

    pub async fn ways_quiet(
        &self,
        caller: Caller,
        request: WaysQuietRequest,
    ) -> Result<WaysAnswer, Refusal> {
        person_only(&caller)?;
        let quiet = request.quiet.map(Quiet::checked).transpose().map_err(bad)?;
        let ((), doubt) = self
            .desk
            .change_ways(|ways| {
                ways.quiet = quiet.clone();
                Ok(())
            })
            .await?;
        if let Some(doubt) = doubt {
            return Err(doubt);
        }
        self.ways_answer(None).await
    }

    pub async fn ways_test(
        &self,
        caller: Caller,
        _: WaysListRequest,
    ) -> Result<WaysAnswer, Refusal> {
        person_only(&caller)?;
        let Some(way) = self.desk.ways().await?.on else {
            return Err(bad("no way is on"));
        };
        let sent = match self.is_still(&way).await? {
            Some(true) => self.say(&way, "test", TEST).await,
            Some(false) | None => Sent::Refused,
        };
        self.ways_answer(Some(sent)).await
    }

    /// Whether the worker the person chose answers under it; `None`: nobody does
    /// now. With another one it is off, and so are its titles.
    async fn is_still(&self, way: &Way) -> Result<Option<bool>, Refusal> {
        match self.catalogue.look_up(&way.function_id).await {
            Offer::Nobody => return Ok(None),
            Offer::Way(now) if now.is_the_same(way) => return Ok(Some(true)),
            Offer::Way(_) | Offer::Other => {}
        }
        let is_it = |on: &Way| on.is_the_same(way) && on.since_ms == way.since_ms;
        let same = |on: Option<&Way>| match on.is_some_and(is_it) {
            true => Ok(()),
            // Switched in the meantime: that is what holds.
            false => Err(bad("it is not on any more")),
        };
        match self.switch(None, Some(Why::OtherWorker), same).await {
            Err(refusal) if refusal.code == crate::refusal::BAD_REQUEST => {}
            done => {
                done?;
            }
        }
        Ok(Some(false))
    }

    /// Makes the calls that were decided, for as long as this worker runs, each
    /// by itself: one that hangs holds up no other.
    pub async fn tell_ways(self: Arc<Self>) {
        let queue = self.to_way.lock().await.take();
        let Some(mut queue) = queue else {
            return;
        };
        while let Some(call) = queue.recv().await {
            let all = self.clone();
            tokio::spawn(async move { all.tell_way(call).await });
        }
    }

    async fn tell_way(&self, to: ToWay) {
        let answered = |reached| Event::Way {
            id: to.id.clone(),
            op: to.op,
            revision: to.revision,
            reached,
        };
        let reached = self.reach(to.clone()).await;
        // Until it is written down no other call is made for this one.
        while let Err(refusal) = self.desk.step(answered(reached)).await {
            if refusal.code == UNKNOWN {
                break;
            }
            tokio::time::sleep(RETRY).await;
        }
    }

    /// Asked at the last moment: what was switched off since is off.
    async fn reach(&self, to: ToWay) -> Reached {
        // Nobody was called yet, so a doubt is a refusal.
        let (Ok(settings), Ok(ways)) = (self.desk.settings().await, self.desk.ways().await) else {
            return Reached::Refused;
        };
        let rules = ways.rules(self.desk.now());
        let Some(way) = ways.on.filter(|way| way.function_id == to.way) else {
            return Reached::NoWay;
        };
        if to.op == Op::Send && !rules.lets_through(to.topic.as_deref()) {
            return Reached::NoWay;
        }
        let chat = match &to.session_id {
            Some(id) => Some(self.chats.look_up(id).await),
            None => None,
        };
        let main = chat.as_ref().map(|chat| chat.main.as_str());
        let project = chat.as_ref().and_then(|chat| chat.project.as_deref());
        if !settings.verdict(main, project, to.topic.as_deref()).on {
            return Reached::Off;
        }
        match self.is_still(&way).await {
            Ok(Some(true)) => {
                if way.is_new && self.says_hello(&way).await == Sent::Refused {
                    return Reached::Refused;
                }
                self.catalogue.call(&way, &Call::of(to, way.titles)).await
            }
            Ok(Some(false)) => Reached::NoWay,
            Ok(None) | Err(_) => Reached::Refused,
        }
    }
}
