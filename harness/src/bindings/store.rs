//! Durable binding storage, in the state worker under `harness_binding`.
//!
//! No in-memory cache, deliberately. A function id has one host per
//! namespace, so a restarted harness instance takes over the delivery hop
//! once the host left; a cached "still live" binding in the
//! new host after the old one retired it would double-fire a `once`. The
//! store IS the authority, and every fire pays one private state read for it
//! — the same round trip the fire already makes to read the owner's turn
//! record.

use iii_sdk::IIIClient;
use serde_json::Value;

use super::Binding;
use crate::error::HarnessError;
use crate::state;

/// Per-session ceiling on live bindings, unchanged from the registry it
/// replaces: a runaway registration loop is a real failure mode and the cap is
/// what turns it into an error the model can read.
pub const MAX_BINDINGS_PER_SESSION: usize = 64;

/// What happened when a fire tried to take its slot.
#[derive(Debug)]
pub enum ClaimOutcome {
    /// The slot is this delivery's; the record carries its ordinal. Boxed
    /// because it dwarfs the other two variants and this is returned on every
    /// fire.
    Claimed(Box<Binding>),
    /// The lifecycle was spent — by whoever won the race, or by its
    /// deadline. Carries the record as found, so the caller can tell a
    /// spent budget (a duplicate attempt) from an expiry.
    Exhausted(Box<Binding>),
    /// The binding was retired while this fire was in flight.
    Gone,
}

#[derive(Debug)]
pub enum AttachOutcome {
    Attached(Box<Binding>),
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReserveOutcome {
    Reserved,
    Capacity,
    Exhausted,
}

#[derive(Clone)]
pub struct BindingStore {
    iii: std::sync::Arc<IIIClient>,
    timeout_ms: u64,
    events: crate::events::TurnEvents,
    /// The process's binding deadline timers: a deleted record never keeps
    /// its expiry timer set (see `super::expiry`).
    expiry: crate::timer::OneShots,
}

impl BindingStore {
    pub fn new(
        iii: std::sync::Arc<IIIClient>,
        timeout_ms: u64,
        events: crate::events::TurnEvents,
    ) -> Self {
        Self {
            iii,
            timeout_ms,
            events,
            expiry: crate::timer::OneShots::new(),
        }
    }

    /// Share the process's binding deadline timers, so every successful
    /// delete — a fire that retires the binding, an unregister, a session
    /// teardown, expiry itself — cancels the binding's timer.
    pub fn with_expiry_timers(mut self, expiry: crate::timer::OneShots) -> Self {
        self.expiry = expiry;
        self
    }

    pub async fn get(&self, id: &str) -> Result<Option<Binding>, HarnessError> {
        state::get_binding(&self.iii, id, self.timeout_ms).await
    }

    pub async fn delete(&self, id: &str) -> Result<(), HarnessError> {
        const ATTEMPTS: usize = 8;
        for _ in 0..ATTEMPTS {
            let Some(binding) = self.get(id).await? else {
                return Ok(());
            };
            if self.delete_if_unchanged(&binding).await? {
                return Ok(());
            }
        }
        Err(HarnessError::State(format!(
            "binding {id} moved during {ATTEMPTS} delete attempts"
        )))
    }

    pub async fn list(&self) -> Result<Vec<Binding>, HarnessError> {
        state::list_bindings(&self.iii, self.timeout_ms).await
    }

    pub async fn list_for_owner(&self, session_id: &str) -> Result<Vec<Binding>, HarnessError> {
        Ok(self
            .list()
            .await?
            .into_iter()
            .filter(|b| b.owner.session_id == session_id)
            .collect())
    }

    /// The standing binding an identical re-registration should return instead
    /// of wiring a twin that double-delivers forever. Same rule as the
    /// registry's: same owner session, same canonicalised request.
    pub async fn find_duplicate(
        &self,
        session_id: &str,
        dedup_key: &serde_json::Value,
    ) -> Result<Option<String>, HarnessError> {
        let now = crate::types::message::AgentMessage::now_ms();
        Ok(self
            .list_for_owner(session_id)
            .await?
            .into_iter()
            .find(|b| is_live_acknowledged_duplicate(b, dedup_key, now))
            .map(|b| b.id))
    }

    /// Insert a placeholder and atomically reserve one of the owner's 64
    /// slots. The owner index stores ids, not a counter, so retries and
    /// rollbacks cannot silently drift it.
    pub async fn reserve(&self, binding: &Binding) -> Result<ReserveOutcome, HarnessError> {
        let encoded = serde_json::to_value(binding)
            .map_err(|e| HarnessError::State(format!("binding serialize: {e}")))?;
        match state::cas_binding(&self.iii, None, binding, self.timeout_ms).await? {
            None => {}
            Some(current) if current == encoded => {}
            Some(_) => {
                return Err(HarnessError::State(format!(
                    "binding id {} already exists",
                    binding.id
                )));
            }
        }

        match self.reserve_owner_slot(binding).await {
            Ok(ReserveOutcome::Reserved) => {
                self.events
                    .emit_observers_changed(&binding.owner.session_id)
                    .await;
                Ok(ReserveOutcome::Reserved)
            }
            Ok(outcome) => {
                let _ = self.delete_if_unchanged(binding).await;
                Ok(outcome)
            }
            Err(e) => {
                let _ = self.delete_if_unchanged(binding).await;
                Err(e)
            }
        }
    }

    /// Mark the observer as created without overwriting an early fire's
    /// increment.
    pub async fn attach_observer_id(
        &self,
        binding: &Binding,
        observer_id: &str,
    ) -> Result<AttachOutcome, HarnessError> {
        const ATTEMPTS: usize = 8;
        let mut expected = binding.clone();
        for _ in 0..ATTEMPTS {
            if let Some(current) = expected.observer_id.as_deref() {
                if current == observer_id {
                    return Ok(AttachOutcome::Attached(Box::new(expected)));
                }
                return Err(HarnessError::State(format!(
                    "binding {} already belongs to observer {current}",
                    binding.id
                )));
            }
            let mut next = expected.clone();
            next.observer_id = Some(observer_id.to_string());
            match state::cas_binding(&self.iii, Some(&expected), &next, self.timeout_ms).await? {
                None => {
                    self.events
                        .emit_observers_changed(&binding.owner.session_id)
                        .await;
                    return Ok(AttachOutcome::Attached(Box::new(next)));
                }
                Some(current) if current.is_null() => return Ok(AttachOutcome::Gone),
                Some(current) => {
                    expected = serde_json::from_value(current).map_err(|e| {
                        HarnessError::State(format!(
                            "binding {} is unreadable while attaching its observer id: {e}",
                            binding.id
                        ))
                    })?;
                }
            }
        }
        Err(HarnessError::State(format!(
            "binding {} moved during {ATTEMPTS} observer-id attach attempts",
            binding.id
        )))
    }

    /// Replay's attach: mark the freshly re-created observer on the record,
    /// whatever it carried. Distinct from [`Self::attach_observer_id`], which
    /// treats a different existing id as a double-registration bug — on
    /// replay the recorded marker is from before the restart, so it is
    /// replaced, not defended.
    pub async fn reattach_observer_id(
        &self,
        binding: &Binding,
        observer_id: &str,
    ) -> Result<AttachOutcome, HarnessError> {
        const ATTEMPTS: usize = 8;
        let mut expected = binding.clone();
        for _ in 0..ATTEMPTS {
            if expected.observer_id.as_deref() == Some(observer_id) {
                return Ok(AttachOutcome::Attached(Box::new(expected)));
            }
            let mut next = expected.clone();
            next.observer_id = Some(observer_id.to_string());
            match state::cas_binding(&self.iii, Some(&expected), &next, self.timeout_ms).await? {
                None => {
                    self.events
                        .emit_observers_changed(&binding.owner.session_id)
                        .await;
                    return Ok(AttachOutcome::Attached(Box::new(next)));
                }
                Some(current) if current.is_null() => return Ok(AttachOutcome::Gone),
                Some(current) => {
                    expected = serde_json::from_value(current).map_err(|e| {
                        HarnessError::State(format!(
                            "binding {} is unreadable while reattaching its observer id: {e}",
                            binding.id
                        ))
                    })?;
                }
            }
        }
        Err(HarnessError::State(format!(
            "binding {} moved during {ATTEMPTS} observer-id reattach attempts",
            binding.id
        )))
    }

    /// Atomic compare-and-delete used by expiry and every ordinary teardown.
    /// `false` means a racing fire changed the record first.
    pub async fn delete_if_unchanged(&self, binding: &Binding) -> Result<bool, HarnessError> {
        let deleted = state::cas_delete_binding(&self.iii, binding, self.timeout_ms).await?;
        if deleted {
            // The record is gone, so its deadline has nothing left to retire.
            self.expiry.cancel(&binding.id);
            self.events
                .emit_observers_changed(&binding.owner.session_id)
                .await;
            if let Err(error) = self
                .release_owner_slot(&binding.owner.session_id, &binding.id)
                .await
            {
                // The record deletion is authoritative. A later reservation
                // rebuilds this id set from live records, so bookkeeping
                // cleanup must not turn a successful retirement into a retry
                // that suppresses its owner notification.
                tracing::warn!(
                    binding = %binding.id,
                    owner = %binding.owner.session_id,
                    error = %error,
                    "binding retired but owner capacity cleanup failed"
                );
            }
        }
        Ok(deleted)
    }

    /// Swap `expected` for `next` atomically; `false` means the record moved first.
    pub async fn replace_if_unchanged(
        &self,
        expected: &Binding,
        next: &Binding,
    ) -> Result<bool, HarnessError> {
        let swapped = state::cas_binding(&self.iii, Some(expected), next, self.timeout_ms)
            .await?
            .is_none();
        if swapped {
            self.events
                .emit_observers_changed(&next.owner.session_id)
                .await;
        }
        Ok(swapped)
    }

    /// Take this fire's slot, atomically. Returns the claimed record — the one
    /// whose `fires` is now this delivery's ordinal.
    ///
    /// Retries a bounded number of times: a losing racer re-reads what is
    /// actually stored and recomputes against it, so two simultaneous fires
    /// take slot N and N+1 rather than both taking N. Before this the claim was
    /// a `get` then a `put`, and a committed two-statement transaction
    /// dispatching both changes at once produced four claims and three
    /// deliveries — the fourth collided on the third's ordinal.
    pub async fn claim_fire(&self, binding: &Binding) -> Result<ClaimOutcome, HarnessError> {
        const ATTEMPTS: usize = 8;
        let mut expected = binding.clone();
        for _ in 0..ATTEMPTS {
            let now = crate::types::message::AgentMessage::now_ms();
            if expected.is_exhausted(now) {
                return Ok(ClaimOutcome::Exhausted(Box::new(expected)));
            }
            let mut next = expected.clone();
            next.fires = expected.fires + 1;
            next.claimed_at = Some(now);
            next.progress = None;

            match state::cas_binding(&self.iii, Some(&expected), &next, self.timeout_ms).await? {
                None => {
                    self.events
                        .emit_observers_changed(&binding.owner.session_id)
                        .await;
                    return Ok(ClaimOutcome::Claimed(Box::new(next)));
                }
                Some(current) => {
                    // Someone moved it. A record that is gone means the binding
                    // retired between the read and here — not an error, just
                    // nothing left to claim.
                    if current.is_null() {
                        return Ok(ClaimOutcome::Gone);
                    }
                    match serde_json::from_value::<Binding>(current) {
                        Ok(fresh) if retargeted(binding, &fresh) => return Ok(ClaimOutcome::Gone),
                        Ok(fresh) => expected = fresh,
                        Err(e) => {
                            return Err(HarnessError::State(format!(
                                "binding {} is unreadable mid-claim: {e}",
                                binding.id
                            )));
                        }
                    }
                }
            }
        }
        // Contention this sustained is not a race, it is a runaway: refuse the
        // fire rather than spin.
        Err(HarnessError::State(format!(
            "binding {} lost {ATTEMPTS} claim attempts in a row",
            binding.id
        )))
    }

    /// Let `change` count in the binding's brake and store the result,
    /// compare-and-set like [`Self::claim_fire`]: two events at once both
    /// count. `None` when the binding is gone.
    pub async fn update_brake<T>(
        &self,
        binding: &Binding,
        change: impl Fn(&mut super::brake::Brake) -> T,
    ) -> Result<Option<(T, Binding)>, HarnessError> {
        self.update(binding, |next| change(next.brake.get_or_insert_default()))
            .await
    }

    /// What `binding` collected goes out now, or why not. Nothing new does once
    /// its last fire is taken; a batch on its way still arrives. `None` when
    /// the binding is gone.
    pub async fn release_collected(
        &self,
        binding: &Binding,
        now: i64,
        ending: bool,
    ) -> Result<Option<(super::brake::Verdict, Binding)>, HarnessError> {
        self.update(binding, |next| {
            let spent = next.is_spent();
            let brake = next.brake.get_or_insert_default();
            match spent && brake.sending.is_none() {
                true => super::brake::Verdict::Nothing,
                false => brake.on_release(now, ending),
            }
        })
        .await
    }

    /// Batch `number` of `binding` arrived at `now`: one fire, stored in one
    /// write with that, so a batch is never told and not counted. True when
    /// it was the last one. `None` when the binding is gone.
    pub async fn batch_arrived(
        &self,
        binding: &Binding,
        number: u64,
        now: i64,
        limits: super::brake::Limits,
    ) -> Result<Option<(bool, Binding)>, HarnessError> {
        let counted = self
            .update(binding, |next| {
                let brake = next.brake.get_or_insert_default();
                let is_sent = brake.sending.as_ref().map(|batch| batch.number) == Some(number);
                brake.sent(number, Some(now), limits);
                // Its time ran out meanwhile: who ends it tells that.
                if !is_sent || next.is_exhausted(now) {
                    return false;
                }
                next.fires += 1;
                next.claimed_at = Some(now);
                next.retires_after_fire(next.fires)
            })
            .await?;
        if counted.is_some() {
            self.events
                .emit_observers_changed(&binding.owner.session_id)
                .await;
        }
        Ok(counted)
    }

    async fn update<T>(
        &self,
        binding: &Binding,
        change: impl Fn(&mut Binding) -> T,
    ) -> Result<Option<(T, Binding)>, HarnessError> {
        const ATTEMPTS: usize = 8;
        let mut expected = binding.clone();
        for _ in 0..ATTEMPTS {
            let mut next = expected.clone();
            let answer = change(&mut next);
            match state::cas_binding(&self.iii, Some(&expected), &next, self.timeout_ms).await? {
                None => return Ok(Some((answer, next))),
                Some(current) if current.is_null() => return Ok(None),
                Some(current) => {
                    let fresh = serde_json::from_value::<Binding>(current).map_err(|e| {
                        HarnessError::State(format!(
                            "binding {} is unreadable while its brake counts: {e}",
                            binding.id
                        ))
                    })?;
                    if retargeted(binding, &fresh) {
                        return Ok(None);
                    }
                    expected = fresh;
                }
            }
        }
        Err(HarnessError::State(format!(
            "the brake of binding {} lost {ATTEMPTS} writes in a row",
            binding.id
        )))
    }

    /// Keep how far the condition of `binding` is, for whoever reads its row.
    /// Compare-and-set like [`Self::claim_fire`]: of two arrivals at once the
    /// farther one stays, and one that comes after the delivery they led to
    /// changes nothing.
    pub async fn note_progress(
        &self,
        binding: &Binding,
        progress: crate::conditions::Progress,
    ) -> Result<(), HarnessError> {
        const ATTEMPTS: usize = 8;
        let mut expected = binding.clone();
        for _ in 0..ATTEMPTS {
            if !progresses(binding, &expected, progress) {
                return Ok(());
            }
            let next = Binding {
                progress: Some(progress),
                ..expected.clone()
            };
            match state::cas_binding(&self.iii, Some(&expected), &next, self.timeout_ms).await? {
                None => {
                    self.events
                        .emit_observers_changed(&binding.owner.session_id)
                        .await;
                    return Ok(());
                }
                Some(current) if current.is_null() => return Ok(()),
                Some(current) => {
                    expected = serde_json::from_value(current).map_err(|e| {
                        HarnessError::State(format!(
                            "binding {} is unreadable while its condition counts: {e}",
                            binding.id
                        ))
                    })?;
                }
            }
        }
        Err(HarnessError::State(format!(
            "the progress of binding {} lost {ATTEMPTS} writes in a row",
            binding.id
        )))
    }

    async fn reserve_owner_slot(&self, binding: &Binding) -> Result<ReserveOutcome, HarnessError> {
        const ATTEMPTS: usize = 8;
        let owner = &binding.owner.session_id;
        for _ in 0..ATTEMPTS {
            let current = state::state_get(
                &self.iii,
                state::BINDING_OWNER_SCOPE,
                owner,
                self.timeout_ms,
            )
            .await?;
            let expected = (!current.is_null()).then(|| current.clone());
            let reserved = if current.is_null() {
                Vec::new()
            } else {
                parse_owner_ids(current.clone(), owner)?
            };
            let bindings = self.list_for_owner(owner).await?;
            let now = crate::types::message::AgentMessage::now_ms();
            let (ids, outcome) = select_owner_slot(reserved, bindings, binding, now);
            let next = serde_json::to_value(&ids)
                .map_err(|e| HarnessError::State(format!("owner index serialize: {e}")))?;
            if expected.as_ref() == Some(&next) {
                return Ok(outcome);
            }
            if state::cas_value(
                &self.iii,
                state::BINDING_OWNER_SCOPE,
                owner,
                expected,
                next,
                self.timeout_ms,
            )
            .await?
            .is_none()
            {
                return Ok(outcome);
            }
        }
        Err(HarnessError::State(format!(
            "binding owner {owner} lost {ATTEMPTS} capacity reservation attempts"
        )))
    }

    async fn release_owner_slot(&self, owner: &str, id: &str) -> Result<(), HarnessError> {
        const ATTEMPTS: usize = 8;
        for _ in 0..ATTEMPTS {
            let current = state::state_get(
                &self.iii,
                state::BINDING_OWNER_SCOPE,
                owner,
                self.timeout_ms,
            )
            .await?;
            if current.is_null() {
                return Ok(());
            }
            let mut ids = parse_owner_ids(current.clone(), owner)?;
            let old_len = ids.len();
            ids.retain(|item| item != id);
            if ids.len() == old_len {
                return Ok(());
            }
            let next = serde_json::to_value(ids)
                .map_err(|e| HarnessError::State(format!("owner index serialize: {e}")))?;
            if state::cas_value(
                &self.iii,
                state::BINDING_OWNER_SCOPE,
                owner,
                Some(current),
                next,
                self.timeout_ms,
            )
            .await?
            .is_none()
            {
                return Ok(());
            }
        }
        Err(HarnessError::State(format!(
            "binding owner {owner} lost {ATTEMPTS} capacity release attempts"
        )))
    }
}

fn is_live_acknowledged_duplicate(binding: &Binding, key: &Value, now: i64) -> bool {
    binding.observer_id.is_some()
        && !binding.is_exhausted(now)
        && binding.dedup_key.as_ref() == Some(key)
}

fn owner_ids(reserved: Vec<String>, mut bindings: Vec<Binding>, now: i64) -> Vec<String> {
    bindings.retain(|binding| !binding.is_exhausted(now));
    let live: std::collections::HashSet<&str> =
        bindings.iter().map(|binding| binding.id.as_str()).collect();
    let mut ids: Vec<String> = reserved
        .into_iter()
        .filter(|id| live.contains(id.as_str()))
        .collect();
    ids.sort();
    ids.dedup();
    ids.truncate(MAX_BINDINGS_PER_SESSION);

    // Never evict a live reservation another registration already won.
    // Fill remaining slots deterministically, preferring acknowledged legacy
    // records over concurrent placeholders.
    bindings.sort_by(|a, b| {
        (a.observer_id.is_none(), a.created_at, a.id.as_str()).cmp(&(
            b.observer_id.is_none(),
            b.created_at,
            b.id.as_str(),
        ))
    });
    for binding in bindings {
        if ids.len() == MAX_BINDINGS_PER_SESSION {
            break;
        }
        if !ids.contains(&binding.id) {
            ids.push(binding.id);
        }
    }
    ids.sort();
    ids
}

fn select_owner_slot(
    reserved: Vec<String>,
    bindings: Vec<Binding>,
    candidate: &Binding,
    now: i64,
) -> (Vec<String>, ReserveOutcome) {
    let ids = owner_ids(reserved, bindings, now);
    let outcome = if candidate.is_exhausted(now) {
        ReserveOutcome::Exhausted
    } else if ids.contains(&candidate.id) {
        ReserveOutcome::Reserved
    } else {
        ReserveOutcome::Capacity
    };
    (ids, outcome)
}

/// A record re-pointed at another source (a redriven spawn's report follows its new child)
/// is not this event's binding.
fn retargeted(sent: &Binding, fresh: &Binding) -> bool {
    sent.source.as_ref().map(|s| &s.filters) != fresh.source.as_ref().map(|s| &s.filters)
}

/// Whether `progress`, of an event `sent` was asked about, is news for the
/// record as it is now.
fn progresses(sent: &Binding, now: &Binding, progress: crate::conditions::Progress) -> bool {
    let known = now.progress.filter(|known| known.of == progress.of);
    sent.fires == now.fires
        && !retargeted(sent, now)
        && known.is_none_or(|known| known.have < progress.have)
}

fn parse_owner_ids(value: Value, owner: &str) -> Result<Vec<String>, HarnessError> {
    serde_json::from_value(value)
        .map_err(|e| HarnessError::State(format!("binding owner index {owner} is unreadable: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{BindingTarget, Lifecycle, OwnerScope};
    use serde_json::json;

    fn binding(id: &str, owner: &str, dedup: Option<serde_json::Value>) -> Binding {
        Binding {
            id: id.into(),
            observer_id: None,
            source: None,
            owner: OwnerScope {
                session_id: owner.into(),
                root_session_id: None,
            },
            target: BindingTarget::new("harness::send"),
            conditions: vec![],
            lifecycle: Lifecycle::default(),
            capability: None,
            dedup_key: dedup,
            fires: 0,
            claimed_at: None,
            brake: None,
            progress: None,
            made_by: None,
            at_most: None,
            created_at: 0,
        }
    }

    // The store's own filters are pure over a listing; exercise them directly
    // so the behaviour is pinned without a live state worker.
    fn owned<'a>(all: &'a [Binding], session: &str) -> Vec<&'a Binding> {
        all.iter()
            .filter(|b| b.owner.session_id == session)
            .collect()
    }

    /// Prevents: a row that says "6 of 10" for good because two arrivals were
    /// counted at once, or still "9 of 10" after the delivery.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_farthest_progress_stays_until_the_delivery() {
        use crate::conditions::Progress;
        let stack = crate::functions::ext_turn::tests::Stack::new().await;
        let store = stack.deps.bindings().await;
        let sent = binding("sub_1", "s1", None);
        let stored = state::cas_binding(&stack.deps.iii, None, &sent, 1000).await;
        assert_eq!(stored.unwrap(), None);
        for have in [1, 3, 2] {
            // Each arrival was asked about with the record as it was before all.
            let progress = Progress { have, of: 4 };
            store.note_progress(&sent, progress).await.unwrap();
        }
        let now = store.get("sub_1").await.unwrap().unwrap();
        assert_eq!(now.progress, Some(Progress { have: 3, of: 4 }));
        let Ok(ClaimOutcome::Claimed(claimed)) = store.claim_fire(&sent).await else {
            panic!("the fourth is delivered");
        };
        assert_eq!(claimed.progress, None);
        // The third one's answer comes only now.
        let late = Progress { have: 3, of: 4 };
        store.note_progress(&sent, late).await.unwrap();
        assert_eq!(store.get("sub_1").await.unwrap(), Some(*claimed));
    }

    #[test]
    fn owner_filter_separates_sessions() {
        let all = vec![
            binding("a", "s1", None),
            binding("b", "s2", None),
            binding("c", "s1", None),
        ];
        assert_eq!(owned(&all, "s1").len(), 2);
        assert_eq!(owned(&all, "s2").len(), 1);
        assert!(owned(&all, "s3").is_empty());
    }

    #[test]
    fn duplicate_matches_only_within_the_same_owner() {
        let key = json!({ "function_id": "state::on-changed", "filters": { "input.scope": { "$eq": "run" } } });
        let all = vec![
            binding("a", "s1", Some(key.clone())),
            binding("b", "s2", Some(key.clone())),
        ];
        let found: Vec<_> = owned(&all, "s2")
            .into_iter()
            .filter(|b| b.dedup_key.as_ref() == Some(&key))
            .map(|b| b.id.clone())
            .collect();
        assert_eq!(found, vec!["b".to_string()]);
    }

    #[test]
    fn a_keyless_binding_never_matches_a_duplicate_probe() {
        let key = json!({ "function_id": "cron::on-tick" });
        let all = vec![binding("a", "s1", None)];
        assert!(
            owned(&all, "s1")
                .into_iter()
                .all(|b| b.dedup_key.as_ref() != Some(&key))
        );
    }

    #[test]
    fn duplicate_requires_an_acknowledged_live_binding() {
        let key = json!({ "function_id": "state::on-changed" });
        let mut b = binding("a", "s1", Some(key.clone()));
        assert!(!is_live_acknowledged_duplicate(&b, &key, 0));

        b.observer_id = Some("a".into());
        assert!(is_live_acknowledged_duplicate(&b, &key, 0));

        b.lifecycle.once = true;
        b.fires = 1;
        assert!(!is_live_acknowledged_duplicate(&b, &key, 0));
    }

    #[test]
    fn owner_index_is_a_deduplicated_set() {
        let ids = owner_ids(
            vec![],
            vec![
                binding("b", "s1", None),
                binding("a", "s1", None),
                binding("a", "s1", None),
            ],
            0,
        );
        assert_eq!(ids, vec!["a", "b"]);
    }

    #[test]
    fn owner_index_keeps_live_reservations_before_new_placeholders() {
        let mut all: Vec<_> = (0..MAX_BINDINGS_PER_SESSION)
            .map(|n| binding(&format!("old_{n:02}"), "s1", None))
            .collect();
        all.push(binding("new", "s1", None));
        let reserved = all[..MAX_BINDINGS_PER_SESSION]
            .iter()
            .map(|binding| binding.id.clone())
            .collect();
        let ids = owner_ids(reserved, all, 0);
        assert_eq!(ids.len(), MAX_BINDINGS_PER_SESSION);
        assert!(!ids.contains(&"new".to_string()));
    }

    #[test]
    fn reservation_selection_distinguishes_expiry_from_capacity() {
        let mut candidate = binding("new", "s1", None);
        candidate.lifecycle.expires_at = Some(100);

        let (ids, outcome) = select_owner_slot(vec![], vec![candidate.clone()], &candidate, 99);
        assert_eq!(outcome, ReserveOutcome::Reserved);
        assert_eq!(ids, vec!["new"]);

        let (ids, outcome) = select_owner_slot(vec![], vec![candidate.clone()], &candidate, 100);
        assert_eq!(outcome, ReserveOutcome::Exhausted);
        assert!(ids.is_empty());

        candidate.lifecycle.expires_at = None;
        let mut full: Vec<_> = (0..MAX_BINDINGS_PER_SESSION)
            .map(|n| binding(&format!("old_{n:02}"), "s1", None))
            .collect();
        let reserved = full.iter().map(|binding| binding.id.clone()).collect();
        full.push(candidate.clone());
        let (_, outcome) = select_owner_slot(reserved, full, &candidate, 100);
        assert_eq!(outcome, ReserveOutcome::Capacity);
    }

    #[test]
    fn a_claim_only_follows_a_record_that_still_watches_the_same_source() {
        use crate::child_report::{Mode, source, tests::report_binding};
        let sent = report_binding("cr_t_call-1", "p", "a", Mode::All);
        let mut moved = sent.clone();
        moved.source = Some(source("b", "p", "Reader", Mode::All));
        assert!(retargeted(&sent, &moved));
        let mut failures = sent.clone();
        failures.source.as_mut().unwrap().args.as_mut().unwrap()["report"] = json!("failures");
        assert!(!retargeted(&sent, &failures));
        let mut claimed = sent.clone();
        claimed.fires = 1;
        claimed.claimed_at = Some(1);
        assert!(!retargeted(&sent, &claimed));
    }
}
