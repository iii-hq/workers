//! Lists for the reply: only what the caller may see, in order.

/// A list, that is changed at its end only: a `Vec`. Each method is one of its own.
pub trait Stack<T> {
    /// An empty one, with room for as many as `like` has.
    fn none(like: &Self) -> Self;
    fn last(&mut self) -> Option<T>;
    fn add(&mut self, one: T);
    /// Drops all after the first `most`.
    fn keep(&mut self, most: usize);
}

/// Which of two comes first. Of two that are not the same, one does.
pub trait Order<T> {
    fn before(&self, a: &T, b: &T) -> bool;
}

/// Who may see what.
pub trait Private<T> {
    fn is_reserved(&self, of: &T) -> bool;
}

/// The ones that are not reserved, the first one first. It is quickest when the last one of `all`
/// comes first, and so on: then one look at each is enough, and nothing is sorted.
pub fn listed<T, L: Stack<T>, P: Private<T>, O: Order<T>>(mut all: L, private: &P, order: &O) -> L {
    let mut public = L::none(&all);
    let mut newest = None;
    let mut in_order = true;
    while let Some(one) = all.last() {
        if !private.is_reserved(&one) {
            in_order = follows(&newest, &one, in_order, order);
            put(&mut public, newest);
            newest = Some(one);
        }
    }
    put(&mut public, newest);
    if in_order {
        public
    } else {
        sorted(public, true, order)
    }
}

/// Still in order with `one` after `newest`.
fn follows<T, O: Order<T>>(newest: &Option<T>, one: &T, in_order: bool, order: &O) -> bool {
    match newest {
        Some(before) => in_order && order.before(before, one),
        None => in_order,
    }
}

fn put<T, L: Stack<T>>(list: &mut L, one: Option<T>) {
    if let Some(one) = one {
        list.add(one);
    }
}

/// How the numbers of two scopes compare.
pub enum Than {
    Fewer,
    Same,
    More,
}

/// How many entries a scope has.
pub trait Counted {
    fn than(&self, other: &Self) -> Than;
}

/// The ones with the most entries first, and of as many the one that `then` puts first.
pub struct Most<O> {
    pub then: O,
}

impl<T: Counted, O: Order<T>> Order<T> for Most<O> {
    fn before(&self, a: &T, b: &T) -> bool {
        match a.than(b) {
            Than::Fewer => false,
            Than::Same => self.then.before(a, b),
            Than::More => true,
        }
    }
}

/// A merge sort. Each half is sorted the other way, so that its next one is at its end.
fn sorted<T, L: Stack<T>, O: Order<T>>(mut list: L, up: bool, order: &O) -> L {
    let Some(one) = list.last() else {
        return list;
    };
    let mut a = L::none(&list);
    a.add(one);
    let Some(two) = list.last() else {
        return a;
    };
    let mut b = L::none(&list);
    b.add(two);
    // They take turns, so neither gets two more than the other.
    while let Some(one) = list.last() {
        a.add(one);
        (a, b) = (b, a);
    }
    merged(sorted(a, !up, order), sorted(b, !up, order), up, order)
}

fn merged<T, L: Stack<T>, O: Order<T>>(mut a: L, mut b: L, up: bool, order: &O) -> L {
    let mut both = L::none(&a);
    let mut x = a.last();
    let mut y = b.last();
    loop {
        match (x, y) {
            (Some(one), Some(other)) => {
                if order.before(&one, &other) == up {
                    both.add(one);
                    x = a.last();
                    y = Some(other);
                } else {
                    both.add(other);
                    x = Some(one);
                    y = b.last();
                }
            }
            (Some(one), None) => {
                both.add(one);
                x = a.last();
                y = None;
            }
            (None, Some(other)) => {
                both.add(other);
                x = None;
                y = b.last();
            }
            (None, None) => return both,
        }
    }
}
