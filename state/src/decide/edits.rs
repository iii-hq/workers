//! What the operations of `state::update` do to a value. `../../proofs/Edits.lean` proves that each
//! one changes the value at its path and nothing beside it, that one that fails changes nothing, and
//! that a sum is exact or refused.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Null,
    Boolean,
    Number,
    Text,
    List,
    Object,
}

/// A JSON value. Each method is one or two of `serde_json`.
pub trait Json<K: ?Sized>: Sized {
    fn null() -> Self;
    /// `{}`.
    fn object() -> Self;
    fn shape(&self) -> Shape;
    /// Of an object: what it has for `key`, with a `null` left in its place.
    fn take(&mut self, key: &K) -> Option<Self>;
    /// Of an object. A key that is there keeps its place among the others.
    fn put(&mut self, key: &K, value: Self);
    /// Of an object.
    fn leave_out(&mut self, key: &K);
    /// Of an object: puts each entry of `other`, an object too.
    fn put_all(&mut self, other: Self);
    /// Of a list: at its end.
    fn push(&mut self, value: Self);
    /// Of a text: at its end. `other` is a text too.
    fn push_text(&mut self, other: &Self);
    /// `[value]`.
    fn list(value: Self) -> Self;
    /// A number that is an `i64` or a `u64`.
    fn integer(&self) -> Option<i128>;
    /// Of an `i64` or a `u64`.
    fn of_integer(value: i128) -> Self;
    /// Of a number with a fraction, as an `f64`. `None`: of any other value, or no finite sum.
    fn float_sum(&self, by: i128) -> Option<Self>;
}

/// The keys to a value, the outer one first: a slice.
pub trait Path<K: ?Sized>: Sized {
    fn first(&self) -> Option<&K>;
    /// The ones after the first.
    fn rest(&self) -> Self;
}

pub enum Edit<V> {
    Set(V),
    /// The entries of an object.
    Merge(V),
    /// An `i64`, or the opposite of one.
    Add(i128),
    /// `in_list`: where nothing is, it makes a list also of a text.
    Append {
        value: V,
        in_list: bool,
    },
    Remove,
}

/// Why an operation was not done, with the shape of the value that did not fit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    /// A path needs an object to start from.
    NoObject(Shape),
    /// A merge with a value that is no object. Nobody is told, as before.
    Ignored,
    NoNumber(Shape),
    /// Only a text goes after a text.
    NoText(Shape),
    /// It takes no more: it is no list, no text and no `null`.
    Full(Shape),
}

const MOST: i128 = u64::MAX as i128;
const LEAST: i128 = i64::MIN as i128;

/// `None`: no `i64` and no `u64` is the sum.
#[allow(
    clippy::manual_range_contains,
    reason = "the proof reads this file, and nothing of the standard library"
)]
fn sum(value: i128, by: i128) -> Option<i128> {
    let sum = value + by;
    if sum < LEAST || sum > MOST {
        return None;
    }
    Some(sum)
}

/// The value after `edit`, of the one that is `held`. `None`: nothing is there.
#[allow(
    clippy::manual_map,
    reason = "the proof reads this file, and nothing of the standard library"
)]
fn made<K: ?Sized, V: Json<K>>(edit: Edit<V>, held: Option<V>) -> (Option<V>, Option<Why>) {
    match edit {
        Edit::Set(value) => (Some(value), None),
        Edit::Remove => (None, None),
        Edit::Merge(value) => {
            let mut into = object_of(held);
            into.put_all(value);
            (Some(into), None)
        }
        Edit::Add(by) => {
            let Some(held) = held else {
                return (Some(V::of_integer(by)), None);
            };
            let more = match held.integer() {
                Some(value) => match sum(value, by) {
                    Some(sum) => Some(V::of_integer(sum)),
                    None => None,
                },
                None => held.float_sum(by),
            };
            match more {
                Some(more) => (Some(more), None),
                None => {
                    let shape = held.shape();
                    (Some(held), Some(Why::NoNumber(shape)))
                }
            }
        }
        Edit::Append { value, in_list } => {
            let Some(mut held) = held else {
                return (Some(first(value, in_list)), None);
            };
            match held.shape() {
                Shape::List => {
                    held.push(value);
                    (Some(held), None)
                }
                Shape::Text => match value.shape() {
                    Shape::Text => {
                        held.push_text(&value);
                        (Some(held), None)
                    }
                    other => (Some(held), Some(Why::NoText(other))),
                },
                Shape::Null => (Some(first(value, false)), None),
                other => (Some(held), Some(Why::Full(other))),
            }
        }
    }
}

/// What the first append leaves: a text stays one, to go on after it.
fn first<K: ?Sized, V: Json<K>>(value: V, in_list: bool) -> V {
    match value.shape() {
        Shape::Text => {
            if in_list {
                V::list(value)
            } else {
                value
            }
        }
        _ => V::list(value),
    }
}

/// `held` if it is an object, and else an empty one.
fn object_of<K: ?Sized, V: Json<K>>(held: Option<V>) -> V {
    match held {
        None => V::object(),
        Some(held) => match held.shape() {
            Shape::Object => held,
            _ => V::object(),
        },
    }
}

/// Does `edit` to what is at `path` in `held`. The objects on the way are made where there is none.
fn at<K: ?Sized, V: Json<K>, P: Path<K>>(
    held: Option<V>,
    path: P,
    edit: Edit<V>,
) -> (Option<V>, Option<Why>) {
    let Some(key) = path.first() else {
        return made(edit, held);
    };
    let mut outer = object_of(held);
    let inner = outer.take(key);
    let (inner, why) = at(inner, path.rest(), edit);
    match inner {
        Some(inner) => outer.put(key, inner),
        None => outer.leave_out(key),
    }
    (Some(outer), why)
}

/// One operation on the value of an entry. `is_new`: nothing was there, and `held` is only the `{}`
/// that a path can start from.
fn edited<K: ?Sized, V: Json<K>, P: Path<K>>(
    held: V,
    is_new: bool,
    path: P,
    edit: Edit<V>,
) -> (V, Option<Why>) {
    let is_merge = matches!(&edit, Edit::Merge(_));
    let is_whole = path.first().is_none();
    // Only a merge makes the object that its path starts from.
    if is_whole == is_merge {
        match held.shape() {
            Shape::Object => {}
            _ if is_merge => return (held, Some(Why::Ignored)),
            other => return (held, Some(Why::NoObject(other))),
        }
    }
    let from = if is_whole && is_new { None } else { Some(held) };
    let (value, why) = at(from, path, edit);
    match value {
        Some(value) => (value, why),
        // An update never removes the entry itself.
        None => (V::null(), why),
    }
}

/// The operations of one update, the first one first.
pub trait Operations<V, P> {
    /// The next one that can be read.
    fn next(&mut self) -> Option<(P, Edit<V>)>;
    /// The last one was not done.
    fn refuse(&mut self, why: Why);
}

pub fn apply<K: ?Sized, V: Json<K>, P: Path<K>, O: Operations<V, P>>(
    held: Option<V>,
    operations: &mut O,
) -> V {
    let mut is_new = held.is_none();
    let mut value = match held {
        Some(held) => held,
        None => V::object(),
    };
    while let Some((path, edit)) = operations.next() {
        let (after, why) = edited(value, is_new, path, edit);
        value = after;
        match why {
            None => is_new = false,
            Some(why) => operations.refuse(why),
        }
    }
    value
}
