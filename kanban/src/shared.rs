//! A value many readers hold at once and one writer changes: cloning it is
//! free, and the first change makes a copy of its own (copy on write).
//!
//! The store hands the same board to every read and gives a write its own
//! clone ([`crate::store::BoardStore`]). With each part of a board shared, a
//! write copies only the part it changes, and [`Shared::same`] says without
//! comparing anything that a part was left alone.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Default)]
pub struct Shared<T>(Arc<T>);

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(value))
    }

    /// Whether both are the one value, never changed in between. Two equal
    /// values made apart are not the same.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        self.same(other) || *self.0 == *other.0
    }
}

impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Shared<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_copies_and_leaves_the_other_holders_alone() {
        let first = Shared::new(vec![1, 2]);
        let mut second = first.clone();
        assert!(first.same(&second));
        assert_eq!(second.len(), 2, "reading does not copy");
        assert!(first.same(&second));
        second.push(3);
        assert!(!first.same(&second));
        assert_eq!((first.len(), second.len()), (2, 3));
        assert_eq!(first, Shared::new(vec![1, 2]), "equal, though not the same");
    }
}
