//! How a watch ends, and why. One that nobody ends costs requests and turns
//! for ever, so it also ends when it cannot be read any more, or when nothing
//! comes of it but more comments.

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Failure;
use super::listeners::hears;
use super::normalize::{make_event, persist_event_with_policy};
use super::notifications::{
    CompactEvent, DigestItem, NotificationPolicy, NotificationProfile, effective,
};
use super::types::{Category, Data, Topic, Watch, WatchSpec, WatchState};

/// Failed looks in a row.
const FAILED_READS: u32 = 8;
/// Failed looks closer together count as one: an observer that comes back, a
/// second watch of the same thing, a recovery and a restart each bring one more,
/// and trouble of a moment would end the watch.
const ONE_FAILURE: Duration = Duration::seconds(60);
/// Notifications in a row with nothing but comments and reviews: the way out
/// when two bots answer each other.
const COMMENT_ROUNDS: u32 = 10;

/// Why a watch ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoppedBecause {
    /// Merged, or closed where that ends it.
    Done,
    /// `expires_at` has passed.
    Expired,
    /// Somebody called unwatch. No last event.
    Unwatched,
    /// Nobody observed it for `orphan_grace_minutes`. No last event.
    NoObserver,
    /// It could not be read eight times in a row.
    Unreadable,
    /// Ten notifications in a row had nothing but comments and reviews. On an
    /// issue only those count in which every comment is by a bot.
    NoProgress,
}

impl StoppedBecause {
    /// What an event of this kind says, when it is the last one of a watch.
    pub(crate) fn told_as(kind: &str) -> Option<Self> {
        match kind {
            "merged" | "closed" => Some(Self::Done),
            "expired" => Some(Self::Expired),
            "unreadable" => Some(Self::Unreadable),
            "no_progress" => Some(Self::NoProgress),
            _ => None,
        }
    }
    pub(crate) fn state(self) -> WatchState {
        match self {
            Self::Done => WatchState::Completed,
            Self::Expired => WatchState::Expired,
            Self::Unwatched | Self::NoObserver | Self::Unreadable | Self::NoProgress => {
                WatchState::Stopped
            }
        }
    }
}

/// What counts towards an end.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    failed_reads: u32,
    /// When the last of them was counted.
    pub(super) failed_at: Option<DateTime<Utc>>,
    comment_rounds: u32,
    /// The commit those rounds are about: a push starts over.
    head: Option<String>,
    /// The last one counted: several observers get one round each.
    round: String,
    /// How often the watch was started again.
    restarts: u64,
}

/// Whether `digest` brought nothing but talk. A pull request moves by pushes and
/// checks. An issue has none, and people may discuss one for weeks: there it is
/// talk only when a bot is behind each comment.
fn only_comments(digest: &CompactEvent, topic: Topic) -> bool {
    let by_a_bot = |i: &DigestItem| {
        let actor = i.detail.as_ref().and_then(|d| d.actor.as_deref());
        actor.is_some_and(|a| a.ends_with("[bot]"))
    };
    digest.items.iter().all(|i| {
        matches!(i.category, Category::Comments | Category::Reviews)
            && (topic.is_pull_request() || by_a_bot(i))
    })
}

impl Limits {
    fn rounds_on(&self, head: Option<&str>) -> u32 {
        if self.head.as_deref() == head {
            self.comment_rounds
        } else {
            0
        }
    }
    pub(crate) fn has_failed(&self) -> bool {
        self.failed_reads > 0
    }
    /// A look brought the pull request.
    pub(crate) fn read(&mut self) {
        self.failed_reads = 0;
        self.failed_at = None;
    }
}

impl Watch {
    /// One that nothing is known of yet.
    pub(crate) fn new(spec: WatchSpec) -> Self {
        Self {
            spec,
            status: WatchState::Preparing,
            snapshot: Default::default(),
            issue: None,
            lease_id: None,
            error: None,
            seen: Default::default(),
            orphaned_at: None,
            progress: Default::default(),
            standing: Default::default(),
            stopped_because: None,
            limits: Default::default(),
            held: Vec::new(),
            named: false,
        }
    }
    pub(crate) fn end(&mut self, because: StoppedBecause) {
        self.status = because.state();
        self.stopped_because = Some(because);
        self.orphaned_at = None;
    }
    /// It starts again, and its next look goes on from the last one.
    pub(crate) fn resume(&mut self) {
        self.status = WatchState::Preparing;
        self.stopped_because = None;
        self.limits = Limits {
            restarts: self.limits.restarts + 1,
            ..Default::default()
        };
        self.error = None;
        self.orphaned_at = None;
    }
    /// Whether it ended because nobody wants to hear of it.
    pub(crate) fn unwanted(&self) -> bool {
        matches!(
            self.stopped_because,
            Some(StoppedBecause::Unwatched | StoppedBecause::NoObserver)
        )
    }
    /// A look failed. Whether it was the last one: what passes by itself, a
    /// lost connection or a rate limit, never ends a watch.
    pub(crate) fn unread(&mut self, e: &Failure) -> bool {
        self.error = Some(e.to_string());
        let now = Utc::now();
        // `abs`: after the clock was set back it still counts.
        let apart = |at: DateTime<Utc>| (now - at).abs() >= ONE_FAILURE;
        if !e.passes() && self.limits.failed_at.is_none_or(apart) {
            self.limits.failed_reads += 1;
            self.limits.failed_at = Some(now);
        }
        self.limits.failed_reads >= FAILED_READS
    }
    /// Whether `digest`, about to be delivered, is one round too many.
    fn exhausted_by(&self, digest: &CompactEvent) -> bool {
        let head = self.snapshot.head_sha.as_deref();
        self.live()
            && only_comments(digest, self.spec.topic)
            && self.limits.round != digest.event_id
            && self.limits.rounds_on(head) + 1 >= COMMENT_ROUNDS
    }
    /// `digest` was delivered.
    pub(crate) fn told(&mut self, digest: &CompactEvent) {
        let head = self.snapshot.head_sha.clone();
        let rounds = self.limits.rounds_on(head.as_deref());
        if !only_comments(digest, self.spec.topic) {
            self.limits.comment_rounds = 0;
        } else if self.limits.round != digest.event_id {
            self.limits.comment_rounds = rounds + 1;
        }
        self.limits.head = head;
        self.limits.round.clone_from(&digest.event_id);
    }
}

/// Whether a watch ends with `digest`. Never while somebody asked for more than
/// digests of it: to them the comments may be what they watch for.
pub(crate) fn exhausted(
    d: &Data,
    id: &str,
    digest: &CompactEvent,
    policy: &NotificationPolicy,
) -> bool {
    let Some(w) = d.watches.get(id).filter(|w| w.exhausted_by(digest)) else {
        return false;
    };
    let mut listening = d.subscribers.values().filter(|s| hears(s, id, w));
    listening.all(|s| effective(s, policy).profile == NotificationProfile::AgentActionable)
}

/// Ends a watch and says so to whoever observes it, now or next.
pub(crate) fn end(d: &mut Data, id: &str, because: StoppedBecause, policy: &NotificationPolicy) {
    let kind = match because {
        StoppedBecause::Expired => "expired",
        StoppedBecause::Unreadable => "unreadable",
        StoppedBecause::NoProgress => "no_progress",
        // The first comes as merged or closed, the others without an event.
        StoppedBecause::Done | StoppedBecause::Unwatched | StoppedBecause::NoObserver => return,
    };
    let Some(w) = d.watches.get_mut(id).filter(|w| w.live()) else {
        return;
    };
    w.end(because);
    let event = make_event(w, w.spec.topic.category(), kind, "lifecycle", 0, true);
    // One that goes on can end the same way again, with nothing else changed. A
    // week after its end a watch is forgotten: a new one of its name counts anew.
    let (restarts, until) = (w.limits.restarts, w.spec.expires_at.to_rfc3339());
    let source = format!("{kind}:{restarts}:{until}");
    persist_event_with_policy(d, event, &source, policy);
}
