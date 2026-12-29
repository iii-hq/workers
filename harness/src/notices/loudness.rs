//! Whether the person wants to hear of a conversation at all: `notifications`
//! keeps what they switched off, and it is asked at the moment of telling,
//! never earlier.
//!
//! [`super::decide`] asks nobody. It is run, says whose word it went without
//! ([`Answers::missing`]), and is run again from the same state with the
//! answers, until it misses none.
//!
//! Silence only on a clear word: without `notifications`, without an answer in
//! time, or with one that cannot be read, everything is told as ever.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::Kind;
use super::decide::{Action, State};
use crate::accounts_facade::calls::{CallError, call};
use crate::deps::Deps;

/// Called in the harness's own namespace only, as every call without one is.
const GET_FN: &str = "notifications::settings::get";
const ANSWER_MS: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum How {
    Loud,
    /// Open consoles show it: no sound, and no notice of the system.
    Quiet,
    Silent,
}

type About = (String, Kind);

/// What `notifications` said in this step. Never kept for the next one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Answers {
    /// `None`: there was no answer.
    known: BTreeMap<About, Option<How>>,
    missing: BTreeSet<About>,
    /// It did not answer: it is not asked again in this step.
    gave_up: bool,
}

impl Answers {
    pub fn missing(&self) -> &BTreeSet<About> {
        &self.missing
    }

    pub fn learn(&mut self, about: About, how: Option<How>) {
        self.missing.remove(&about);
        self.known.insert(about, how);
    }

    pub(super) fn give_up(&mut self) {
        self.gave_up = true;
        self.missing.clear();
    }
}

impl State {
    /// How the person hears of `kind` in `chat`. Loud, unless it is known.
    pub(super) fn how(&mut self, chat: &str, kind: Kind) -> How {
        self.clear_word(chat, kind).unwrap_or(How::Loud)
    }

    fn clear_word(&mut self, chat: &str, kind: Kind) -> Option<How> {
        let about = (chat.to_owned(), kind);
        let known = self.answers.known.get(&about).copied();
        if known.is_none() && !self.answers.gave_up {
            self.answers.missing.insert(about);
        }
        known.flatten()
    }

    /// The same of an open notice: the loudest of its conversations.
    pub(super) fn how_open(&mut self, open: usize) -> How {
        let notice = self.open[open].notice.clone();
        let of_each = notice.members().iter();
        let of_each = of_each.map(|chat| self.how(chat, notice.kind));
        // All of them, so that all are asked about at once.
        of_each.fold(How::Silent, How::min)
    }

    /// What waits in `chat` is told like this.
    pub(super) fn is_hushed(&mut self, chat: &str, how: How) {
        if how == How::Loud {
            self.hushed.remove(chat);
        } else {
            self.hushed.insert(chat.to_owned());
        }
    }

    /// The person or an agent switched something. What is off goes, what still
    /// waits and was kept quiet is told now, once.
    pub(super) fn switched(&mut self, now: i64, actions: &mut Vec<Action>) {
        self.switched_all(now, actions);
        for (chat, items) in self.waits.clone() {
            self.waits_now(chat, items, now, actions);
        }
    }

    /// The same for the notices that are open. Without an answer they stay as
    /// they are.
    pub(super) fn switched_all(&mut self, now: i64, actions: &mut Vec<Action>) {
        for open in (0..self.open.len()).rev() {
            self.switched_open(open, now, actions);
        }
    }

    fn switched_open(&mut self, open: usize, now: i64, actions: &mut Vec<Action>) {
        let it = self.open[open].clone();
        let notice = &it.notice;
        if notice.kind == Kind::Done {
            let mut off = BTreeSet::new();
            for chat in notice.members() {
                if self.how(chat, Kind::Done) != How::Loud {
                    off.insert(chat.as_str());
                }
            }
            return self.keep_only(open, |_, chat| !off.contains(chat), now, actions);
        }
        let chat = &notice.session_id;
        let Some(how) = self.clear_word(chat, notice.kind) else {
            return;
        };
        if notice.kind == Kind::NeedsYou {
            self.is_hushed(chat, how);
        }
        // One that was asked may be asleep: that is no sound yet.
        let unheard = self.nobody_heard(open) || (it.asked.is_some() && !it.noticed);
        let owed = self.is_owed(open) || unheard;
        match how {
            How::Silent => {
                if notice.kind == Kind::NeedsYou && owed {
                    if it.asked.is_some() {
                        self.actions_told.remove(chat);
                    }
                    let items = self.waits_in(chat).cloned();
                    self.is_unheard(chat, &items.unwrap_or_default());
                }
                self.close(open, now, actions);
            }
            How::Quiet => {
                let open_notice = &mut self.open[open];
                open_notice.rang = true;
                open_notice.owed = owed;
                if let Some(asked) = open_notice.asked.take() {
                    // Switched on again, the next one is asked, not this one for
                    // as often as somebody switches.
                    open_notice.tried.insert(asked.device.clone());
                    open_notice.late = Some((asked.device, notice.revision));
                }
                self.is_quiet(open, true, now, actions);
            }
            How::Loud if it.owed && owed && it.look_at.is_none() => {
                let revision = self.bump(now);
                let notice = &mut self.open[open].notice;
                notice.quiet = false;
                // To the consoles it is news: they make a sound for nothing else.
                notice.revision = revision;
                notice.news = revision;
                self.ring(open, now, actions);
            }
            How::Loud => self.is_quiet(open, false, now, actions),
        }
    }

    fn is_quiet(&mut self, open: usize, quiet: bool, now: i64, actions: &mut Vec<Action>) {
        if self.open[open].notice.quiet != quiet {
            let revision = self.bump(now);
            let notice = &mut self.open[open].notice;
            notice.quiet = quiet;
            notice.revision = revision;
            self.changed(open, actions);
        }
    }
}

/// Ask for everything `answers` misses, at the same time.
pub(super) async fn ask(deps: &Deps, answers: &mut Answers) {
    if deps.function_known_absent(GET_FN).await {
        return answers.give_up();
    }
    let missing = answers.missing.clone().into_iter();
    let asked = missing.map(|about| async move {
        let how = ask_one(deps, &about).await;
        (about, how)
    });
    let mut failed = None;
    let mut absent = false;
    for (about, how) in futures_util::future::join_all(asked).await {
        match how {
            Ok(how) => answers.learn(about, Some(how)),
            Err(why) => {
                answers.learn(about, None);
                match why {
                    Some(why) => failed = Some(why),
                    None => absent = true,
                }
            }
        }
    }
    let said = &deps.notices.settings_failed;
    if let Some(why) = failed {
        // Once, until it answers again: not for every question.
        if !said.swap(true, Ordering::Relaxed) {
            tracing::warn!(%why, "notices: notifications does not say what is off; telling everything");
        }
        answers.give_up();
    } else if absent {
        answers.give_up();
    } else {
        said.store(false, Ordering::Relaxed);
    }
}

/// `Err(None)`: there is no such worker.
async fn ask_one(deps: &Deps, (chat, kind): &About) -> Result<How, Option<String>> {
    let payload = json!({ "session_id": chat, "topic": kind });
    let answer = call(&deps.iii, GET_FN, payload, ANSWER_MS);
    match tokio::time::timeout(Duration::from_millis(ANSWER_MS), answer).await {
        Ok(Ok(answer)) => read(&answer).ok_or_else(|| Some("an answer of another form".into())),
        Ok(Err(CallError::Absent)) => Err(None),
        // Its words may say anything, so only the kind.
        Ok(Err(CallError::Bus(_))) => Err(Some("not reachable".into())),
        Ok(Err(CallError::Timeout)) | Err(_) => Err(Some("no answer in time".into())),
        Ok(Err(_)) => Err(Some("refused".into())),
    }
}

/// `holds.how`, and only where it does not contradict `holds.on`.
fn read(answer: &Value) -> Option<How> {
    let holds = &answer["holds"];
    let how = How::deserialize(&holds["how"]).ok()?;
    let on = holds["on"].as_bool()?;
    (!on || how == How::Loud).then_some(how)
}

/// Said of `notifications` so far: whether it fails.
pub(super) type Failed = std::sync::Arc<AtomicBool>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_word_makes_it_quiet() {
        let said = |holds: Value| read(&json!({ "holds": holds }));
        assert_eq!(
            said(json!({ "on": false, "how": "silent" })),
            Some(How::Silent)
        );
        assert_eq!(
            said(json!({ "on": false, "how": "quiet" })),
            Some(How::Quiet)
        );
        assert_eq!(said(json!({ "on": true, "how": "loud" })), Some(How::Loud));
        // Off, and the question is loud all the same.
        assert_eq!(said(json!({ "on": false, "how": "loud" })), Some(How::Loud));
        for unclear in [
            json!({ "on": true, "how": "silent" }),
            json!({ "on": false }),
            json!({ "on": false, "how": "hushed" }),
            json!({ "how": "silent" }),
            json!(null),
        ] {
            assert_eq!(said(unclear.clone()), None, "{unclear}");
        }
        assert_eq!(read(&json!("silent")), None);
    }
}
