//! While `secrets` does not answer, what workers say is held back ([`super::scrub`]).
//! Two readers have to know, each of another thing:
//!
//! - The person, in each conversation where something is held back: a line when
//!   it begins and one when it is over ([`held`]).
//! - The agents that observe with filters. An event that nobody could check is
//!   dropped after a minute, and saying so would tell the agent that its filters
//!   matched, which can be a guess at the value
//!   ([`readable`](crate::functions::observer_deliver::readable)). So once
//!   `secrets` is back every conversation with such an observer hears of the time
//!   in which events may be missing, whether there was one or not. That time
//!   comes from a clock that asks `secrets` whether it is there ([`watch`]), and
//!   never from an event that waited for it.
//!
//! What was begun is in the state, and whether `secrets` holds something: who
//! finds it silent restarts the workers, this one too, and one that starts beside
//! a `secrets` that cannot answer would take it for an empty one.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::scrub::{asked, given_here, learn, notices, outdated};
use super::{Failed, Inner, Known, NOBODY, SCRUB_ID, THERE_IN_MS, call_within};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

/// State: what a restart of this harness must not forget ([`Kept`]), under
/// [`KEY`].
pub const SCOPE: &str = "harness_private_away";
const KEY: &str = "secrets";

/// How often `secrets` is asked. An event waits a minute before it is
/// dropped, so no such minute passes between two questions.
const ASKED_EVERY: Duration = Duration::from_secs(30);
/// The same while it does not answer, or somebody waits to hear that it does.
const BACK_EVERY: Duration = Duration::from_secs(5);
/// Nothing is dropped in less: an event is checked again for a minute.
const LOST_AFTER_MS: i64 = 60_000;

const AWAY: &str = "Secrets isn't answering, so what agents get back is held until it does.";
const BACK: &str = "Secrets is answering again. Agents get what workers answer from now on.";

/// A time in which `secrets` did not answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Outage {
    /// When it was noticed, which is also its name.
    at: i64,
    /// When `secrets` last answered the clock before it. `None`: the clock
    /// did not notice yet, or it was too short for that.
    #[serde(default)]
    since: Option<i64>,
    /// Something was stored, or may have been, so everybody's events were held back. Else only
    /// those of conversations a person filled a form in.
    #[serde(default)]
    everybody: bool,
    /// The conversations whose person was told.
    #[serde(default)]
    told: BTreeSet<String>,
    /// When it answered again, while not everybody knows.
    #[serde(default)]
    until: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Kept {
    /// `secrets` held something when it last answered.
    #[serde(default)]
    holds: bool,
    /// The times it did not answer that somebody still has to hear of.
    #[serde(default)]
    outages: Vec<Outage>,
}

#[derive(Debug, Default)]
pub(super) struct State {
    /// What the state has. `None`: it was not read yet.
    kept: Option<Kept>,
    /// When `secrets` last answered the clock.
    answered: Option<i64>,
    outages: Vec<Outage>,
}

impl State {
    /// The outage that lasts, or a new one.
    fn lasting(&mut self, now: i64) -> &mut Outage {
        let at = self.outages.iter().position(|one| one.until.is_none());
        let at = at.unwrap_or_else(|| {
            self.outages.push(Outage {
                at: now,
                ..Outage::default()
            });
            self.outages.len() - 1
        });
        &mut self.outages[at]
    }
}

impl Inner {
    /// The state has this: it was read, or written, just now. What it says of `secrets`
    /// counts from the same moment: whoever finds that it was read asks it no more.
    fn has_kept(&mut self, kept: Kept) {
        // It has not answered since, or it is held back for everybody.
        let mut outages = self.away.outages.iter();
        let holds = outages.any(|one| one.until.is_none() && one.everybody);
        if (kept.holds || holds) && matches!(self.known, Known::Unsure) {
            self.know(Known::Some);
        }
        self.away.kept = Some(kept);
    }
}

/// What an earlier process of this harness left. `false`: it could not be
/// read, and is read again later.
pub(super) async fn read(deps: &Deps) -> bool {
    if deps.private_forms.with(|inner| inner.away.kept.is_some()) {
        return true;
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let kept = match crate::state::state_get(&deps.iii, SCOPE, KEY, timeout).await {
        Ok(kept) => kept,
        Err(error) => {
            tracing::warn!(%error, "whether `secrets` holds something cannot be read yet");
            return false;
        }
    };
    // One that cannot be made out may say that it does.
    let kept: Option<Kept> = serde_json::from_value(kept).unwrap_or_else(|_| {
        Some(Kept {
            holds: true,
            ..Kept::default()
        })
    });
    let kept = kept.unwrap_or_default();
    deps.private_forms.with(|inner| {
        let away = &mut inner.away;
        if away.kept.is_some() {
            return;
        }
        let mut outages = kept.outages.clone();
        for new in std::mem::take(&mut away.outages) {
            // Noticed again by this process: one outage, as long as it lasts.
            match outages.iter_mut().find(|old| old.until.is_none()) {
                Some(old) if new.until.is_none() => {
                    old.told.extend(new.told);
                    old.since = old.since.or(new.since);
                    old.everybody |= new.everybody;
                }
                _ => outages.push(new),
            }
        }
        away.outages = outages;
        inner.has_kept(kept);
    });
    true
}

/// Keep it over a restart, one write at a time, when the state has something
/// else.
async fn keep(deps: &Deps) {
    let _one = deps.private_forms.settling.guard(SCOPE).await;
    // Else what an earlier process left would be written over.
    if !read(deps).await {
        return;
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    // Once more after each write: what changed meanwhile was compared with what the
    // state had before it, and may have asked for none.
    loop {
        let (now, same) = deps.private_forms.with(|inner| {
            let now = Kept {
                holds: matches!(inner.known, Known::Some),
                outages: inner.away.outages.clone(),
            };
            let same = inner.away.kept.as_ref() == Some(&now);
            (now, same)
        });
        if same {
            return;
        }
        let value = match now == Kept::default() {
            true => Value::Null,
            false => json!(now),
        };
        match crate::state::state_set(&deps.iii, SCOPE, KEY, value, timeout).await {
            Ok(_) => deps.private_forms.with(|inner| inner.has_kept(now)),
            Err(error) => {
                tracing::warn!(%error, "whether `secrets` holds something is not kept over a restart");
                return;
            }
        }
    }
}

/// `secrets` said whether it holds something: keep that where it is new.
pub(super) fn remember(deps: &Deps) {
    let same = deps.private_forms.with(|inner| {
        let kept = inner.away.kept.as_ref();
        kept.is_some_and(|kept| kept.holds == matches!(inner.known, Known::Some))
    });
    if !same {
        let deps = deps.clone();
        tokio::spawn(async move { keep(&deps).await });
    }
}

/// Something was held back in this conversation because `secrets` does not
/// answer: its person hears it once, and where they are, when this is a
/// sub-agent's. `everywhere`: it is held back in every other one too.
pub(super) async fn held(deps: &Deps, session_id: &str, everywhere: bool) {
    let known = deps.private_forms.with(|inner| {
        let mut outages = inner.away.outages.iter();
        outages.any(|one| {
            one.until.is_none() && one.told.contains(session_id) && (one.everybody || !everywhere)
        })
    });
    if known || session_id == NOBODY {
        return;
    }
    read(deps).await;
    let root = crate::needs_you::tree(deps, session_id)
        .await
        .root_session_id;
    let (at, new) = deps.private_forms.with(|inner| {
        let outage = inner.away.lasting(AgentMessage::now_ms());
        // The clock says so as well, in its next round: a restart may come first.
        outage.everybody |= everywhere;
        let new: Vec<String> = [session_id.to_owned(), root]
            .into_iter()
            .filter(|id| outage.told.insert(id.clone()))
            .collect();
        (outage.at, new)
    });
    let row = notices(
        deps,
        new,
        "private_value_check_failed",
        AWAY,
        format!("e_secrets_away_{at}"),
    );
    let deps = deps.clone();
    tokio::spawn(async move {
        keep(&deps).await;
        row.await;
    });
}

/// How `secrets` is.
enum Now {
    /// It answers, or nothing would be held back without it.
    There,
    /// It does not, and holds something, or may since it last answered.
    Holds,
    /// It does not, and a person filled a form in some conversation.
    Away,
    /// Nobody can say yet.
    Unsure,
}

async fn ask(deps: &Deps) -> Now {
    let (known, filled, lasts) = deps.private_forms.with(|inner| {
        let filled = inner.filled.as_ref().map(|filled| !filled.is_empty());
        let lasts = inner.away.outages.iter().any(|one| one.until.is_none());
        (inner.known, filled, lasts)
    });
    if matches!(known, Known::None { .. }) && filled == Some(false) {
        return Now::There;
    }
    let before = asked(deps);
    let asked = call_within(deps, SCRUB_ID, json!({ "value": null }), THERE_IN_MS);
    match crate::trace_tags::run_hidden("private values", asked).await {
        Ok(answer) if learn(deps, &answer, before) => return Now::There,
        // Removed, or being updated: only who filled a form is held up.
        Err(Failed::Absent) => {}
        _ if matches!(known, Known::Some) || outdated(deps) => return Now::Holds,
        _ => {}
    }
    match filled {
        Some(true) => Now::Away,
        // One that lasts is over once it answers, and not before.
        Some(false) if !lasts => Now::There,
        _ => Now::Unsure,
    }
}

/// Ask `secrets` once whether it is there, and tell who has to know when it
/// is back.
pub(super) async fn round(deps: &Deps, now: i64) {
    let read = read(deps).await;
    let everybody = match ask(deps).await {
        Now::There => {
            let over = deps.private_forms.with(|inner| {
                inner.away.answered = Some(now);
                for one in inner.away.outages.iter_mut() {
                    one.until.get_or_insert(now);
                }
                inner.away.outages.clone()
            });
            // Before it was read one of an earlier process could be missed.
            if read {
                for one in over {
                    tell(deps, one).await;
                }
            }
            return keep(deps).await;
        }
        Now::Holds => true,
        Now::Away => false,
        Now::Unsure => return,
    };
    deps.private_forms.with(|inner| {
        let since = *inner.away.answered.get_or_insert(now);
        let outage = inner.away.lasting(now);
        // Noticed before a restart, it began before this process did.
        outage.since.get_or_insert(since.min(outage.at));
        outage.everybody |= everybody;
    });
    keep(deps).await;
}

/// `outage` is over: tell who waits to hear it, and forget it once they did.
async fn tell(deps: &Deps, outage: Outage) {
    let Outage {
        at,
        since,
        everybody,
        ref told,
        until,
    } = outage;
    let missed = match (since, until) {
        (Some(from), Some(to)) if to - from >= LOST_AFTER_MS => {
            match filtered(deps, everybody, to).await {
                Ok(sessions) => Some((from, to, sessions)),
                Err(error) => {
                    tracing::warn!(%error, "whose events may be missing cannot be read yet");
                    return;
                }
            }
        }
        _ => None,
    };
    deps.private_forms
        .with(|inner| inner.away.outages.retain(|one| one.at != at));
    let told = told.iter().cloned().collect();
    let entry = format!("e_secrets_back_{at}");
    notices(deps, told, "private_value_check_back", BACK, entry).await;
    let Some((from, to, sessions)) = missed else {
        return;
    };
    let message = format!(
        "[notification] The `secrets` worker did not answer between {} and {}. An event of that \
         time that one of your observers with filters looks for may be missing, and nobody can \
         say whether there was one. If you wait for something that may have happened then, look \
         it up yourself.",
        moment(from),
        moment(to),
    );
    for session_id in sessions {
        let sent = Box::pin(crate::functions::send::inject(
            deps,
            &session_id,
            AgentMessage::user_text(message.clone()),
            Some(&format!("e_secrets_missed_{at}_{session_id}")),
            Some(&json!({ "notification": true, "missed_events": { "from": from, "to": to } })),
        ))
        .await;
        if let Err(error) = sent {
            tracing::warn!(%session_id, %error, "a conversation was not told that events may be missing");
        }
    }
}

/// The conversations that observe with filters, whatever they observe: those
/// a person filled a form in, or all.
async fn filtered(
    deps: &Deps,
    everybody: bool,
    now: i64,
) -> Result<BTreeSet<String>, HarnessError> {
    let bindings = deps.bindings().await.list().await?;
    let owners: BTreeSet<String> = bindings
        .into_iter()
        .filter(|binding| !binding.is_exhausted(now))
        // The harness's own, on the ids of two conversations.
        .filter(|binding| crate::child_report::mode(binding).is_none())
        .filter(|binding| {
            let source = binding.source.as_ref();
            source.is_some_and(|source| source.filters.as_ref().is_some_and(|f| !f.is_null()))
        })
        .map(|binding| binding.owner.session_id)
        .collect();
    if everybody {
        return Ok(owners);
    }
    let mut given = BTreeSet::new();
    for session_id in owners {
        if given_here(deps, &session_id).await {
            given.insert(session_id);
        }
    }
    Ok(given)
}

/// A moment as an agent reads it.
fn moment(at_ms: i64) -> String {
    let seconds = at_ms.div_euclid(1_000);
    let of_day = seconds.rem_euclid(86_400);
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        crate::usage_daily::day_label(seconds.div_euclid(86_400)),
        of_day / 3_600,
        of_day / 60 % 60,
        of_day % 60,
    )
}

/// Ask on a clock for as long as this worker runs.
pub(super) async fn watch(deps: Arc<Deps>) {
    let mut asked: Option<Instant> = None;
    loop {
        let open = deps
            .private_forms
            .with(|inner| !inner.away.outages.is_empty());
        if open || asked.is_none_or(|asked| asked.elapsed() >= ASKED_EVERY) {
            asked = Some(Instant::now());
            round(&deps, AgentMessage::now_ms()).await;
        }
        tokio::time::sleep(BACK_EVERY).await;
    }
}
