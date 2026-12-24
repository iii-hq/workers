//! What a barrier answers. `../../proofs/Barrier.lean` proves that it says [`Said::All`] once at
//! most, and exactly when the last one that it waits for arrives.

/// What a barrier remembers: a map of the arrivals, and a flag. Each method is one of its own.
pub trait Arrivals<K: ?Sized, C> {
    /// It said [`Said::All`].
    fn is_complete(&self) -> bool;
    fn set_complete(&mut self);
    /// `true`: the first time that `key` arrives. An arrival can come more than once.
    fn add(&mut self, key: &K, carried: C) -> bool;
    /// How many are there, each key once.
    fn count(&self) -> usize;
}

/// What it waits for: a number of keys, or these keys.
pub trait Expects<K: ?Sized> {
    fn accepts(&self, key: &K) -> bool;
    fn total(&self) -> usize;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Said {
    /// All that it waited for are there, and nobody was told yet.
    All,
    /// It said so already.
    Already,
    /// It does not wait for this one.
    Unexpected,
    /// There are more to come.
    Waits,
    /// So there are, and this one had arrived before.
    Again,
}

/// One arrival, in one step of the store.
pub fn arrive<K: ?Sized, C, S: Arrivals<K, C>, X: Expects<K>>(
    state: &mut S,
    expect: &X,
    key: &K,
    carried: C,
) -> Said {
    if state.is_complete() {
        return Said::Already;
    }
    if !expect.accepts(key) {
        return Said::Unexpected;
    }
    let is_new = state.add(key, carried);
    if state.count() >= expect.total() {
        state.set_complete();
        return Said::All;
    }
    if is_new { Said::Waits } else { Said::Again }
}
