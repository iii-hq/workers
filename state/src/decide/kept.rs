//! What the store does with its entries in memory. `../store.rs` holds the lock around each call,
//! and `../../proofs/Kept.lean` proves that each is the step that the functions count on.

/// The entries of one scope: an `IndexMap`. Each method is one of its own. `At` is where an entry
/// is, so that it is looked up once.
pub trait Entries<K: ?Sized, V, At> {
    fn find(&self, key: &K) -> Option<At>;
    fn held(&self, at: &At) -> Option<&V>;
    /// Gives what was there.
    fn replace(&mut self, at: At, value: V) -> Option<V>;
    /// Of a key that is not there, after the others.
    fn add(&mut self, key: &K, value: V);
    /// The ones after it move up.
    fn take(&mut self, at: At) -> Option<V>;
    fn is_empty(&self) -> bool;
}

/// All of a scope at once.
pub trait Values<L> {
    /// The oldest key first.
    fn values(&self) -> L;
}

/// The scopes: a `HashMap`. Each method is one of its own.
pub trait Scopes<K: ?Sized, E> {
    fn scope(&self, name: &K) -> Option<&E>;
    fn scope_mut(&mut self, name: &K) -> Option<&mut E>;
    /// Of a name that is not there.
    fn open(&mut self, name: &K, entries: E);
    fn close(&mut self, name: &K);
}

/// What a step does to its entry.
#[derive(Debug, PartialEq)]
pub enum Next<V> {
    Keep,
    Put(V),
    Take,
}

/// A change of one entry: it reads, decides and writes while nobody else can.
/// `A` is what it found, for the reply.
pub trait Step<V, A> {
    fn next(self, held: Option<&V>) -> (Next<V>, A);
}

#[derive(Debug, PartialEq)]
pub struct Done<V, A> {
    /// What it replaced or took.
    pub old: Option<V>,
    pub seen: A,
    /// It did not keep the entry as it is. To take one that is not there is a step too.
    pub stepped: bool,
    /// The scope is not what the disk has any more.
    pub changed: bool,
    /// The place of the step among all of the store: whoever holds the lock gives it.
    pub order: Option<u64>,
}

/// Does `step` to one entry. A scope is there while it holds an entry.
pub fn step<K: ?Sized, V, A, At, E, S, T>(scopes: &mut S, scope: &K, key: &K, step: T) -> Done<V, A>
where
    E: Entries<K, V, At> + Default,
    S: Scopes<K, E>,
    T: Step<V, A>,
{
    let Some(entries) = scopes.scope_mut(scope) else {
        let (next, seen) = step.next(None);
        return match next {
            Next::Keep => done(seen, false, false, None),
            Next::Take => done(seen, true, false, None),
            Next::Put(value) => {
                let mut entries = E::default();
                entries.add(key, value);
                scopes.open(scope, entries);
                done(seen, true, true, None)
            }
        };
    };
    let Some(at) = entries.find(key) else {
        let (next, seen) = step.next(None);
        return match next {
            Next::Keep => done(seen, false, false, None),
            Next::Take => done(seen, true, false, None),
            Next::Put(value) => {
                entries.add(key, value);
                done(seen, true, true, None)
            }
        };
    };
    let (next, seen) = step.next(entries.held(&at));
    match next {
        Next::Keep => done(seen, false, false, None),
        Next::Put(value) => done(seen, true, true, entries.replace(at, value)),
        Next::Take => {
            let old = entries.take(at);
            if entries.is_empty() {
                scopes.close(scope);
            }
            done(seen, true, true, old)
        }
    }
}

fn done<V, A>(seen: A, stepped: bool, changed: bool, old: Option<V>) -> Done<V, A> {
    Done {
        old,
        seen,
        stepped,
        changed,
        order: None,
    }
}

#[allow(
    clippy::question_mark,
    clippy::manual_map,
    reason = "the proof reads this file, and nothing of the standard library"
)]
pub fn get<K: ?Sized, V: Clone, At, E: Entries<K, V, At>, S: Scopes<K, E>>(
    scopes: &S,
    scope: &K,
    key: &K,
) -> Option<V> {
    let Some(entries) = scopes.scope(scope) else {
        return None;
    };
    let Some(at) = entries.find(key) else {
        return None;
    };
    match entries.held(&at) {
        Some(value) => Some(value.clone()),
        None => None,
    }
}

/// The values of one scope, the oldest key first.
pub fn values<K: ?Sized, L: Default, E: Values<L>, S: Scopes<K, E>>(scopes: &S, scope: &K) -> L {
    match scopes.scope(scope) {
        Some(entries) => entries.values(),
        None => L::default(),
    }
}
