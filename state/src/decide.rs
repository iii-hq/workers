//! What the functions of `state` do, apart from how anything is done.
//!
//! A function says what it needs, as a trait, and the worker provides it. So this file, with
//! `decide/`, is all of the functions that can be right or wrong, from the parsed request to the
//! reply and the event, and `proofs/` proves what always holds of them: what they can touch, which
//! ones are safe to try again, that a reply and an event say what the store did, and that at most
//! one of many claims wins. After a change, prove it again: `iii call fx::prove path=state`.
//!
//! Keep it to plain Rust: no clock, no lock, no I/O and no other crate.

pub mod barrier;
pub mod edits;
pub mod files;
pub mod kept;
pub mod names;

use kept::{Done, Next, Step};
use names::{Order, Private, Stack};

#[derive(Debug, PartialEq)]
pub enum Refused<F> {
    /// The scope belongs to a private namespace.
    Reserved,
    CreateWithExpected,
    /// The value has more bytes than `max_value_bytes`.
    TooLarge,
    /// The value could not be read, so it was not deleted.
    Unread(F),
    Store(F),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Created,
    Updated,
    Deleted,
}

/// What `state::on-changed` is told.
#[derive(Debug)]
pub struct Event<'a, V> {
    pub kind: Kind,
    pub old: Option<&'a V>,
    /// `None`: the entry is gone.
    pub new: Option<&'a V>,
    pub order: Option<u64>,
}

/// What a function that changes one entry needs. Each line is one or more of its effects.
#[allow(
    async_fn_in_trait,
    reason = "the worker calls it with one concrete type"
)]
pub trait Changes<V, A, S: Step<V, A>> {
    type Failed;
    /// `read state:Entry`, `write state:Entry`: `step`, in one step of the store.
    async fn change(&mut self, step: S) -> Result<Done<V, A>, Self::Failed>;
    /// `call state::on-changed`.
    async fn tell(&mut self, event: Event<'_, V>);
}

/// The event of an entry that has a value now.
fn stored<'a, V>(old: &'a Option<V>, new: &'a V, order: Option<u64>) -> Event<'a, V> {
    match old {
        None => Event {
            kind: Kind::Created,
            old: None,
            new: Some(new),
            order,
        },
        Some(old) => Event {
            kind: Kind::Updated,
            old: Some(old),
            new: Some(new),
            order,
        },
    }
}

/// What a change of one entry replies.
#[derive(Debug, PartialEq)]
pub struct Changed<V, A> {
    pub old: Option<V>,
    pub new: V,
    pub notes: A,
}

/// The step of `state::set`.
#[derive(Debug)]
pub struct Put<V> {
    pub value: V,
}

impl<V> Step<V, ()> for Put<V> {
    fn next(self, _held: Option<&V>) -> (Next<V>, ()) {
        (Next::Put(self.value), ())
    }
}

/// `state::set`.
pub async fn set<V: Clone, N: Changes<V, (), Put<V>>>(
    needs: &mut N,
    reserved: bool,
    too_large: bool,
    value: V,
) -> Result<Changed<V, ()>, Refused<N::Failed>> {
    if reserved {
        return Err(Refused::Reserved);
    }
    if too_large {
        return Err(Refused::TooLarge);
    }
    let put = Put {
        value: value.clone(),
    };
    match needs.change(put).await {
        Err(failed) => Err(Refused::Store(failed)),
        Ok(done) => {
            needs.tell(stored(&done.old, &value, done.order)).await;
            Ok(Changed {
                old: done.old,
                new: value,
                notes: (),
            })
        }
    }
}

/// The operations of an update, which [`Edited`] does to one entry. `A` is what they could not do.
pub trait Edit<V, A> {
    fn apply(self, held: Option<&V>) -> (V, A);
}

/// The step of `state::update`.
#[derive(Debug)]
pub struct Edited<E> {
    pub edit: E,
}

impl<V: Clone, A, E: Edit<V, A>> Step<V, (V, A)> for Edited<E> {
    fn next(self, held: Option<&V>) -> (Next<V>, (V, A)) {
        let (new, notes) = self.edit.apply(held);
        (Next::Put(new.clone()), (new, notes))
    }
}

/// `state::update`.
pub async fn update<V: Clone, A, E: Edit<V, A>, N: Changes<V, (V, A), Edited<E>>>(
    needs: &mut N,
    reserved: bool,
    edit: E,
) -> Result<Changed<V, A>, Refused<N::Failed>> {
    if reserved {
        return Err(Refused::Reserved);
    }
    match needs.change(Edited { edit }).await {
        Err(failed) => Err(Refused::Store(failed)),
        Ok(done) => {
            let (new, notes) = done.seen;
            needs.tell(stored(&done.old, &new, done.order)).await;
            Ok(Changed {
                old: done.old,
                new,
                notes,
            })
        }
    }
}

/// What a decision reads of a stored value.
pub trait Held {
    fn is_null(&self) -> bool;
    /// The `==` of the JSON values.
    fn same(&self, other: &Self) -> bool;
    fn null() -> Self;
}

/// What the caller of `state::compare-and-set` asks to be stored, and when.
#[derive(Debug, Clone)]
pub struct Swap<V> {
    /// `None` and a `null` both mean that nothing is there.
    pub expected: Option<V>,
    pub value: V,
    /// Only when the key is not there at all: a stored `null` is there.
    pub create: bool,
}

impl<V: Held> Swap<V> {
    /// Whether `held` may be replaced.
    pub fn allows(&self, held: Option<&V>) -> bool {
        if self.create {
            return held.is_none();
        }
        match (&self.expected, held) {
            (None, None) => true,
            (None, Some(got)) => got.is_null(),
            (Some(want), None) => want.is_null(),
            (Some(want), Some(got)) => (want.is_null() && got.is_null()) || want.same(got),
        }
    }
}

/// What it finds is what is there, when that stays.
impl<V: Held + Clone> Step<V, Option<V>> for &Swap<V> {
    #[allow(
        clippy::manual_map,
        reason = "the proof reads this file, and nothing of the standard library"
    )]
    fn next(self, held: Option<&V>) -> (Next<V>, Option<V>) {
        if self.allows(held) {
            return (Next::Put(self.value.clone()), None);
        }
        let current = match held {
            Some(value) => Some(value.clone()),
            None => None,
        };
        (Next::Keep, current)
    }
}

#[derive(Debug, PartialEq)]
pub struct Swapped<V> {
    pub swapped: bool,
    /// What is stored, when the swap did not happen.
    pub current: Option<V>,
}

/// `state::compare-and-set`.
pub async fn compare_and_set<'a, V: Held + Clone, N: Changes<V, Option<V>, &'a Swap<V>>>(
    needs: &mut N,
    reserved: bool,
    swap: &'a Swap<V>,
) -> Result<Swapped<V>, Refused<N::Failed>> {
    if reserved {
        return Err(Refused::Reserved);
    }
    if swap.create && swap.expected.is_some() {
        return Err(Refused::CreateWithExpected);
    }
    match needs.change(swap).await {
        Err(failed) => Err(Refused::Store(failed)),
        Ok(done) => {
            if done.stepped {
                // The event that a plain set makes: a watcher must not miss a write because it was
                // conditional.
                needs.tell(stored(&done.old, &swap.value, done.order)).await;
                Ok(Swapped {
                    swapped: true,
                    current: None,
                })
            } else {
                // The caller tries again from `current`, and does not ask what is there.
                Ok(Swapped {
                    swapped: false,
                    current: Some(match done.seen {
                        Some(current) => current,
                        None => V::null(),
                    }),
                })
            }
        }
    }
}

/// The step of `state::delete`.
#[derive(Debug)]
pub struct Take;

impl<V> Step<V, ()> for Take {
    fn next(self, _held: Option<&V>) -> (Next<V>, ()) {
        (Next::Take, ())
    }
}

/// What `state::delete` needs.
#[allow(
    async_fn_in_trait,
    reason = "the worker calls it with one concrete type"
)]
pub trait Removes<V> {
    type Failed;
    /// `read state:Entry`.
    async fn look(&mut self) -> Result<Option<V>, Self::Failed>;
    /// `delete state:Entry`: [`Take`], in one step of the store.
    async fn remove_entry(&mut self) -> Result<Done<V, ()>, Self::Failed>;
    /// `call state::on-changed`.
    async fn tell(&mut self, event: Event<'_, V>);
}

/// `state::delete`. It replies with what the entry was when it went, not when it was read: two
/// deletes at once must not both tell of the same value.
pub async fn delete<V, N: Removes<V>>(
    needs: &mut N,
    reserved: bool,
) -> Result<Option<V>, Refused<N::Failed>> {
    if reserved {
        return Err(Refused::Reserved);
    }
    // A value that cannot be read is not deleted.
    if let Err(failed) = needs.look().await {
        return Err(Refused::Unread(failed));
    }
    match needs.remove_entry().await {
        Err(failed) => Err(Refused::Store(failed)),
        Ok(done) => {
            needs
                .tell(Event {
                    kind: Kind::Deleted,
                    old: match &done.old {
                        Some(old) => Some(old),
                        None => None,
                    },
                    new: None,
                    order: done.order,
                })
                .await;
            Ok(done.old)
        }
    }
}

/// What a function that asks the store for one thing needs: to read one entry, or to read many.
/// The effect is the one of the question.
#[allow(
    async_fn_in_trait,
    reason = "the worker calls it with one concrete type"
)]
pub trait Asks<A> {
    type Failed;
    async fn ask(&mut self) -> Result<A, Self::Failed>;
}

/// `state::get`, `state::list` and `state::list_keys`: the reply is what the store has.
pub async fn ask<A, N: Asks<A>>(needs: &mut N, reserved: bool) -> Result<A, Refused<N::Failed>> {
    if reserved {
        return Err(Refused::Reserved);
    }
    match needs.ask().await {
        Err(failed) => Err(Refused::Store(failed)),
        Ok(answer) => Ok(answer),
    }
}

/// `state::list_groups` and `state::scopes`: all but the private ones, in order.
pub async fn list<T, L: Stack<T>, N: Asks<L>, P: Private<T>, O: Order<T>>(
    needs: &mut N,
    private: &P,
    order: &O,
) -> Result<L, Refused<N::Failed>> {
    match needs.ask().await {
        Err(failed) => Err(Refused::Store(failed)),
        Ok(all) => Ok(names::listed(all, private, order)),
    }
}

/// `state::scope-options`: the first of them.
pub async fn list_first<T, L: Stack<T>, N: Asks<L>, P: Private<T>, O: Order<T>>(
    needs: &mut N,
    private: &P,
    order: &O,
    most: usize,
) -> Result<L, Refused<N::Failed>> {
    match list(needs, private, order).await {
        Err(refused) => Err(refused),
        Ok(mut all) => {
            all.keep(most);
            Ok(all)
        }
    }
}

/// `state::on-changed`: it gives back the event that it is called with, for those who observe it.
pub fn on_changed<E>(event: E) -> E {
    event
}
