//! Watching without webhooks: the worker looks at GitHub itself.
//!
//! It is what a watch uses while `webhooks.enabled` is false, and needs no
//! tunnel, no public address and no admin rights. Every ten seconds the
//! maintenance tick asks whether a look is due: a whole one every two minutes,
//! one at the checks alone every 30 seconds while any are running. Of many a
//! [`glance`] says first which of them moved, and only those are looked at. Only
//! watches that somebody observes are looked at; one nobody observes keeps
//! where it was, and its next look brings what happened meanwhile.

use std::collections::BTreeMap;

use tokio::time::Instant;

use super::again::Untold;
use super::*;
use crate::reads::budget;
use crate::reads::gh::Problem;

#[cfg(test)]
mod again_tests;
#[cfg(test)]
mod budget_tests;
mod clock;
#[cfg(test)]
mod edits_tests;
pub(crate) mod glance;
#[cfg(test)]
mod glance_tests;
mod issue;
#[cfg(test)]
mod issue_tests;
#[cfg(test)]
mod merged_tests;
pub(crate) mod read;
mod remarks;
pub(crate) mod required;
#[cfg(test)]
mod required_tests;
#[cfg(test)]
mod tests;
pub(super) use clock::Clock;
use glance::Stamp;
use read::{Found, Look};

/// A pull request or an issue: its repository and number.
type Thing = (Topic, String, u64);

fn thing(w: &Watch) -> Thing {
    (w.spec.topic, w.spec.repo.clone(), w.spec.number)
}

/// What a look brought: events with the source of each, and what the pull
/// request as a whole came to.
type News = (Vec<(PrEvent, String)>, Vec<PrEvent>);

/// What `look` brings to `w`, through the same normalization as a webhook
/// delivery: each event with the source its id is made from. `wanted`: somebody
/// asked to hear when all checks have passed.
fn take_in(w: &mut Watch, look: &Look, wanted: bool) -> Result<News> {
    let first = w.progress.remarks_through.is_none();
    let mut events = Vec::new();
    let mut news = look.deliveries(w);
    // A delivery that finds the pull request over ends the watch, so what was
    // written until then goes first, as on one that is still open.
    let written = |inbox: &Inbox| {
        let category = normalize::category(&inbox.event);
        matches!(category, Some(Category::Comments | Category::Reviews))
    };
    let over = look.pr["state"] == "closed";
    if over {
        news.sort_by_key(|inbox| !written(inbox));
    }
    for inbox in news {
        let event = if over && written(&inbox) {
            normalize::written(w, &inbox)
        } else {
            let current = normalize::snapshot(&look.pr, &w.snapshot)?;
            normalize::normalize(w, &inbox, current)
        };
        if let Some(event) = event {
            let last = event.final_event;
            events.push((event, inbox.delivery));
            if last {
                break;
            }
        }
    }
    w.snapshot = normalize::snapshot(&look.pr, &w.snapshot)?;
    let unseen = look.too_many_checks && w.spec.events.contains(&Category::Ci);
    let too_many = unseen.then(|| read::TOO_MANY_CHECKS.to_owned());
    w.error = too_many.or_else(|| look.kept_back.clone());
    w.limits.read();
    look.remember(w);
    let required = look.required.as_deref().unwrap_or_default();
    let missing = standing::missing(&w.snapshot, required, &look.expected);
    // While nobody knows the required checks, others can be missing too: a later
    // look that knows them tells it.
    let known = look.required.is_some() || !look.may_lack_checks();
    let mut standing = standing::news(w, !look.unread_checks && known && missing.is_empty());
    // One that is only expected is required too, and has not passed.
    let named = wanted && look.has_all_checks() && !required.is_empty();
    let names = required.iter().chain(&look.expected).filter(|_| named);
    let names: Vec<String> = names.cloned().collect();
    let base = look.pr["base"]["ref"].as_str().unwrap_or_default();
    standing.extend(standing::required_passed(w, base, &names));
    let sure = look.has_all_checks() && (known || missing.is_empty());
    let missing = (wanted && sure).then_some(missing.as_slice());
    standing.extend(standing::not_reported(w, missing, Utc::now()));
    if first {
        // What was there before the watch is its state, not its news.
        w.status = WatchState::Active;
        return Ok((vec![(normalize::state_event(w), "initial".into())], vec![]));
    }
    if w.live() {
        w.status = WatchState::Active;
        // Asked for again with another `stop_on`, it can be over already.
        let state = normalize::state_event(w);
        if state.final_event {
            events.push((state, "over".into()));
            return Ok((events, vec![]));
        }
    }
    Ok((events, standing))
}

impl Service {
    /// Whether watches are looked at instead of being told by webhooks.
    pub(super) fn polls(&self) -> bool {
        !self.config.enabled
    }

    /// Webhooks bring pull requests only.
    pub(super) fn looks_at(&self, topic: Topic) -> bool {
        self.polls() || topic == Topic::Issue
    }

    /// Opens the store with the first watch, and takes in who observes already.
    pub(super) async fn open_for_polling(self: &Arc<Self>) -> Result<()> {
        let _guard = self.operations.lock().await;
        if self.store.get().is_none() && self.store.set(start::open(&self.config)?).is_ok() {
            self.opened();
            wiring::activate(self);
        }
        self.adopt_observers()
    }

    /// Persists the observers that came before there was a store.
    fn adopt_observers(&self) -> Result<()> {
        let known = self.store()?.read()?.subscribers;
        let mut came = Vec::new();
        let pulls = self.iii.observers(ON_EVENT_FN).into_iter();
        let issues = self.iii.observers(issues::ON_ISSUE_EVENT_FN).into_iter();
        let all = pulls
            .map(|obs| (Topic::PullRequest, obs))
            .chain(issues.map(|obs| (Topic::Issue, obs)));
        for (topic, obs) in all {
            if known.contains_key(obs.id()) {
                continue;
            }
            // One with args that do not parse was refused when it came.
            if let Ok(filter) = wiring::filter_of(topic, &obs) {
                let id = obs.id().to_owned();
                came.push(Subscriber { id, topic, filter });
            }
        }
        if came.is_empty() {
            return Ok(());
        }
        self.store()?.change(|d| {
            for sub in came {
                d.subscribers.insert(sub.id.clone(), sub);
            }
            Ok(())
        })
    }

    /// `github::pr::recover` and a start without webhooks: what is pending is
    /// published again, and everything observed is looked at now.
    /// `asked`: somebody waits for the answer. A start leaves a failed read to
    /// the health of the watches, which the next look clears.
    pub(super) async fn recover_polling(&self, asked: bool) -> Result<OperationResponse> {
        self.store()?.change(|d| {
            d.publications.clear();
            d.last_error = None;
            Ok(())
        })?;
        self.maintain().await?;
        let looked = if asked {
            self.poll(true).await
        } else {
            self.look_by_itself(true).await
        };
        if let Err(e) = looked {
            if asked {
                return Err(e);
            }
            tracing::warn!(error = %e, "the first look after the start failed; trying again later");
        }
        self.operation_response()
    }

    /// The same as `poll` where nobody called for it: it counts, and waits when
    /// the looks have used what they may.
    pub(super) async fn look_by_itself(&self, anyway: bool) -> Result<()> {
        budget::by_itself(self.poll(anyway)).await
    }

    /// What is wrong with the looks at `w`: why there are none now and until when,
    /// and what the last one came to.
    pub(super) fn trouble(&self, w: &Watch) -> Option<String> {
        let looked_at = w.live() && self.looks_at(w.spec.topic);
        // It is locked only while another configuration comes in.
        let cfg = self.cell.try_read().ok().filter(|_| looked_at);
        let waits = cfg.and_then(|cfg| budget::waits(&cfg, None));
        let all = [waits, w.error.clone()].into_iter().flatten();
        let all: Vec<String> = all.collect();
        (!all.is_empty()).then(|| all.join(" "))
    }

    /// Looks at what is due; `anyway` looks at everything observed at once.
    pub(super) async fn poll(&self, anyway: bool) -> Result<()> {
        // A look can take longer than the tick that asks for the next one.
        let Ok(mut clock) = self.clock.try_lock() else {
            return Ok(());
        };
        self.adopt_observers()?;
        let data = self.store()?.read()?;
        clock.keep(|id| data.watches.get(id).is_some_and(Watch::live));
        clock.required.forget_unwatched(&data);
        for id in edits::watches(&data) {
            clock.ask_whole(id);
        }
        let observed: Vec<&Watch> = data
            .watches
            .iter()
            .filter(|(id, w)| {
                self.looks_at(w.spec.topic) && w.live() && listeners::heard(&data, id, w)
            })
            .map(|(_, w)| w)
            .collect();
        let now = Instant::now();
        let (due, whole) = if anyway {
            (observed, true)
        } else {
            clock.due(&observed, now)
        };
        // Several watches of one pull request share its place in the request.
        let mut things: Vec<Thing> = due.iter().map(|w| thing(w)).collect();
        things.sort();
        things.dedup();
        // The ones asked for longest ago come first: when the points do for some of
        // them only, it is the turn of the others the next time.
        let mut tried: BTreeMap<Thing, Option<Instant>> = BTreeMap::new();
        for w in &due {
            let last = clock.tried(&w.spec.watch_id);
            let known = tried.entry(thing(w)).or_insert(last);
            *known = last.min(*known);
        }
        things.sort_by_key(|thing| tried.get(thing).copied());
        let cfg = self.cell.read().await.clone();
        let needs_whole = |thing_of: &Thing| {
            let default = &cfg.webhooks.notifications;
            let mut of_it = due.iter().filter(|w| thing(w) == *thing_of);
            of_it.any(|w| {
                let checks = required::asked_for(&data, &w.spec.watch_id, w, default);
                clock.needs_whole(w, now, checks)
            })
        };
        // A glance at the others says which of them moved.
        let glanced: Vec<Thing> = match (anyway, whole) {
            (true, _) => Vec::new(),
            (_, true) => {
                let others = things.iter().filter(|thing| !needs_whole(thing));
                others.cloned().collect()
            }
            (_, false) => things.clone(),
        };
        let as_a_glance = if whole {
            read::AS_A_GLANCE
        } else {
            read::AT_ONCE
        };
        let mut answered = false;
        if glanced.len() > as_a_glance {
            let unmoved = self.unmoved(&cfg, &mut clock, &due, &glanced, whole);
            let unmoved = unmoved.await?;
            answered = !unmoved.is_empty();
            things.retain(|thing| !unmoved.contains(thing));
        }
        let mut batches: Vec<Vec<Thing>> = things
            .chunks(read::AT_ONCE)
            .map(<[Thing]>::to_vec)
            .rev()
            .collect();
        let mut failed = None;
        while let Some(mut things) = batches.pop() {
            // They stay due, so the first look after the wait brings all of it.
            if !budget::may_ask(&cfg, None).await {
                break;
            }
            things.sort();
            for w in due.iter().filter(|w| things.contains(&thing(w))) {
                clock.tries(&w.spec.watch_id, now);
            }
            let looks = match read::look(&cfg, &things, whole).await {
                Ok(looks) => looks,
                // One that GitHub cannot answer must not take the others along.
                Err(e) if things.len() > 1 && e.may_be_one_of_them() => {
                    let half = things.split_off(things.len() / 2);
                    batches.extend([things, half]);
                    continue;
                }
                Err(e) => {
                    let failing = self.unread(&things, &e, whole).await?;
                    if whole {
                        let _guard = self.operations.lock().await;
                        self.end_overdue(&failing).await?;
                    }
                    if !e.may_be_one_of_them() {
                        clock.refused(now);
                        return Err(e);
                    }
                    // Its turn comes again like that of any other. Due at every
                    // tick, it would bring a look at the others each time.
                    for id in failing {
                        clock.saw(&id, now, whole);
                        clock.ask_whole(&id);
                    }
                    failed = Some(e);
                    continue;
                }
            };
            answered = true;
            clock.answered(looks.rate);
            let mut looks: Vec<_> = things.into_iter().zip(looks.found).collect();
            let data = self.store()?.read()?;
            required::ask(&cfg, &data, &mut looks, None, &mut clock.required).await;
            looks.retain(|(_, found)| !read::is_left(found));
            let _guard = self.operations.lock().await;
            let seen = self.absorb(&looks, whole, None).await?;
            if whole {
                self.end_overdue(&seen).await?;
            }
            let data = self.store()?.read()?;
            let stamps: BTreeMap<&Thing, Option<&Stamp>> = looks
                .iter()
                .map(|(thing, found)| (thing, found.as_ref().ok().and_then(Found::stamp)))
                .collect();
            for w in seen.iter().filter_map(|id| data.watches.get(id)) {
                match stamps.get(&thing(w)).copied().flatten() {
                    Some(stamp) => clock.read(w, now, whole, stamp),
                    None => {
                        clock.saw(&w.spec.watch_id, now, whole);
                        clock.ask_whole(&w.spec.watch_id);
                    }
                }
            }
            // It keeps the error in health, and maintenance publishes again.
            let _ = self.publish_pending().await;
        }
        match failed {
            Some(e) if !answered => {
                clock.refused(now);
                Err(e)
            }
            _ => Ok(()),
        }
    }

    /// The look inside `watch`. `before`: the watch as it was, `None` for a new
    /// one. When the look fails nothing has changed: no new watch, no ended one
    /// that starts again, and no other expiry. Answers what an ended one had
    /// found and nobody was told.
    pub(super) async fn start_polling(
        &self,
        spec: &WatchSpec,
        before: Option<Watch>,
    ) -> Result<Untold> {
        let id = spec.watch_id.as_str();
        let thing = (spec.topic, spec.repo.clone(), spec.number);
        let cfg = self.cell.read().await.clone();
        let look = read::look(&cfg, std::slice::from_ref(&thing), true)
            .await
            .and_then(|mut looks| match looks.found.remove(0) {
                Ok(look) => Ok(look),
                Err(problem) => Err(problem.into()),
            });
        let look = match look {
            Ok(look) => look,
            Err(e) => {
                self.store()?.change(|d| {
                    let Some(before) = before else {
                        d.watches.remove(id);
                        return Ok(());
                    };
                    if let Some(w) = d.watches.get_mut(id) {
                        w.spec = before.spec;
                        w.error = Some(e.to_string());
                    }
                    Ok(())
                })?;
                return Err(e);
            }
        };
        let mut before = before.filter(|w| !w.live());
        if let Some(w) = &mut before
            && let Some(now) = look.done(w, spec.stop_on)?
        {
            return self.already_done(w.clone(), now).await;
        }
        // Asked on a copy: a worker that stops here leaves the watch ended, with
        // what nobody was told.
        let mut then = self.store()?.read()?;
        if let Some(before) = &before {
            again::start_again(&mut then, before.clone(), spec);
        }
        let known = self.clock.try_lock().map(|clock| clock.required.clone());
        let mut known = known.unwrap_or_default();
        let mut looks = [(thing, Ok(look))];
        required::ask(&cfg, &then, &mut looks, Some(id), &mut known).await;
        let mut untold = Untold::default();
        if let Some(before) = before {
            let policy = self.policy(&self.store()?.read()?).await;
            untold = self.store()?.change(|d| {
                again::start_again(d, before, spec);
                let untold = again::untold(d, id, &policy);
                untold.withdraw(d, id);
                Ok(untold)
            })?;
        }
        self.absorb(&looks, true, Some(id)).await?;
        self.store()?.change(|d| {
            // It ends like one whose observer left, unless somebody comes.
            let unheard = |w: &Watch| w.live() && !listeners::observed(d, id, w);
            if d.watches.get(id).is_some_and(unheard)
                && let Some(w) = d.watches.get_mut(id)
            {
                w.orphaned_at.get_or_insert(Utc::now());
            }
            Ok(())
        })?;
        // The look that is running took its list before this watch was there.
        if let Ok(mut clock) = self.clock.try_lock() {
            let data = self.store()?.read()?;
            let stamp = looks[0].1.as_ref().ok().and_then(Found::stamp);
            match (data.watches.get(id), stamp) {
                (Some(w), Some(stamp)) => clock.read(w, Instant::now(), true, stamp),
                _ => clock.saw(id, Instant::now(), true),
            }
            clock.required.learn(known);
        }
        let _ = self.publish_pending().await;
        Ok(untold)
    }

    /// Looks at a pull request that was just merged, also when nobody observes its
    /// watch. Whether it is: one that only waits for its merge stays as it was.
    pub(super) async fn look_at_a_merge(&self, spec: &WatchSpec) -> Result<bool> {
        let thing = (spec.topic, spec.repo.clone(), spec.number);
        let cfg = self.cell.read().await.clone();
        let mut looks = read::look(&cfg, std::slice::from_ref(&thing), true).await?;
        let look = looks.found.remove(0);
        let merged = matches!(&look, Ok(Found::PullRequest(look)) if look.pr["merged"] == true);
        if merged {
            self.absorb(&[(thing, look)], true, Some(&spec.watch_id))
                .await?;
        }
        Ok(merged)
    }

    /// Brings `looks` into the watches they are for and commits what they
    /// notify together with how far each got. The ids of those watches.
    /// `asked`: a watch whose caller waits for the state now.
    async fn absorb(
        &self,
        looks: &[(Thing, std::result::Result<Found, Problem>)],
        whole: bool,
        asked: Option<&str>,
    ) -> Result<Vec<String>> {
        let policy = self.policy(&self.store()?.read()?).await;
        self.store()?.change(|d| {
            // Before the news of this look, so that both are one digest.
            held::tell(d, &policy, Utc::now().timestamp_millis());
            let mut seen = Vec::new();
            for (thing, look) in looks {
                for id in watches_of(d, thing, asked) {
                    let watch = d.watches.get(&id);
                    let wanted = watch.is_some_and(|w| required::asked_for(d, &id, w, &policy));
                    let Some(w) = d.watches.get_mut(&id) else {
                        continue;
                    };
                    let starts = asked == Some(id.as_str()) && w.progress.remarks_through.is_none();
                    let (events, standing) = match look {
                        Ok(Found::PullRequest(look)) => take_in(w, look, wanted)?,
                        Ok(Found::Issue(look)) => look.take_in(w),
                        Err(problem) => {
                            unread(d, &id, &problem.clone().into(), whole, &policy);
                            Default::default()
                        }
                    };
                    let comments = look.as_ref().ok().and_then(Found::comments);
                    if let Some(comments) = comments {
                        edits::drop_gone(d, &id, comments);
                    }
                    let mut brought = Vec::new();
                    for (event, source) in events {
                        let id = normalize::persist_event_with_policy(d, event, &source, &policy);
                        // Each carries the whole state: a repository with many
                        // checks would fill the store with progress nobody reads.
                        if !notifications::pending(d, &id) {
                            d.event_history.remove(&id);
                        }
                        brought.push(id);
                    }
                    normalize::persist_standing(d, standing, &policy);
                    if starts && d.watches.get(&id).is_some_and(|w| !w.live()) {
                        // It was over before it began, and the answer says so.
                        again::answered(d, &id, &brought.iter().cloned().collect());
                    }
                    if whole && look.is_ok() {
                        // What an earlier look brought, and this one found unchanged.
                        let now = Utc::now().timestamp_millis();
                        edits::settle(d, &policy, now, |edit, _, came| {
                            edit.watch_id == id
                                && !brought.contains(&edit.event_id)
                                && now - came >= edits::STILL
                        });
                    }
                    seen.push(id);
                }
            }
            Ok(seen)
        })
    }

    /// Ends those of these watches whose time was over while the looks waited: this
    /// look was their last one.
    async fn end_overdue(&self, ids: &[String]) -> Result<()> {
        let data = self.store()?.read()?;
        let overdue = |id: &&String| {
            let w = data.watches.get(id);
            w.is_some_and(|w| w.progress.overdue)
        };
        let ids: Vec<_> = ids.iter().filter(overdue).collect();
        if ids.is_empty() {
            return Ok(());
        }
        let policy = self.cell.read().await.webhooks.notifications.clone();
        self.store()?.change(|d| {
            for id in ids {
                let Some(w) = d.watches.get_mut(id) else {
                    continue;
                };
                w.progress.overdue = false;
                // Somebody can have asked for more time since.
                if w.spec.expires_at <= Utc::now() {
                    ends::end(d, id, ends::StoppedBecause::Expired, &policy);
                }
            }
            Ok(())
        })
    }

    /// GitHub gave no answer at all: every watch asked about says why. The ids
    /// of those watches.
    async fn unread(&self, things: &[Thing], e: &Failure, whole: bool) -> Result<Vec<String>> {
        let policy = self.cell.read().await.webhooks.notifications.clone();
        self.store()?.change(|d| {
            let ids: Vec<_> = things.iter().flat_map(|t| watches_of(d, t, None)).collect();
            for id in &ids {
                unread(d, id, e, whole, &policy);
            }
            Ok(ids)
        })
    }
}

/// A look at a watch failed. Only whole looks count towards giving up: the ones
/// at running checks come four times as often.
fn unread(
    d: &mut Data,
    id: &str,
    e: &Failure,
    whole: bool,
    policy: &notifications::NotificationPolicy,
) {
    let Some(w) = d.watches.get_mut(id) else {
        return;
    };
    if !whole {
        w.error = Some(e.to_string());
    } else if w.unread(e) {
        ends::end(d, id, ends::StoppedBecause::Unreadable, policy);
    }
}

/// The live watches of one thing that a look is for: not one that nobody
/// observes, whose news would reach nobody, unless it is its first look or
/// somebody `asked` for it.
fn watches_of(d: &Data, (topic, repo, number): &Thing, asked: Option<&str>) -> Vec<String> {
    d.watches
        .iter()
        .filter(|(_, w)| w.live() && w.spec.topic == *topic)
        .filter(|(_, w)| w.spec.repo == *repo && w.spec.number == *number)
        .filter(|(id, w)| {
            let first = w.progress.remarks_through.is_none();
            first || asked == Some(id.as_str()) || listeners::heard(d, id, w)
        })
        .map(|(id, _)| id.clone())
        .collect()
}
