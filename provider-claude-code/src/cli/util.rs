//! Small helpers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `n` random bytes as hex.
pub fn random_hex(n: usize) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    id[..(n * 2).min(id.len())].to_string()
}

pub fn sleep_ms(ms: u64) -> tokio::time::Sleep {
    tokio::time::sleep(std::time::Duration::from_millis(ms))
}

/// A map that forgets its oldest key past `cap`.
#[derive(Debug, Clone)]
pub struct BoundedMap<K, V> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
    cap: usize,
}

impl<K: Eq + Hash + Clone, V> BoundedMap<K, V> {
    pub fn new(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            cap,
        }
    }
    pub fn insert(&mut self, key: K, value: V) {
        if self.map.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
            while self.order.len() > self.cap {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
        }
    }
    pub fn get(&self, key: &K) -> Option<&V> {
        self.map.get(key)
    }
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.map.get_mut(key)
    }
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let value = self.map.remove(key)?;
        self.order.retain(|kept| kept != key);
        Some(value)
    }
    /// The newest `n` entries, oldest first.
    pub fn newest(&self, n: usize) -> Vec<(&K, &V)> {
        let skip = self.order.len().saturating_sub(n);
        self.order
            .iter()
            .skip(skip)
            .filter_map(|k| self.map.get(k).map(|v| (k, v)))
            .collect()
    }
}

/// A set that forgets its oldest member past `cap`.
#[derive(Debug, Clone)]
pub struct BoundedSet<K> {
    set: HashSet<K>,
    order: VecDeque<K>,
    cap: usize,
}

impl<K: Eq + Hash + Clone> BoundedSet<K> {
    pub fn new(cap: usize) -> Self {
        Self {
            set: HashSet::new(),
            order: VecDeque::new(),
            cap,
        }
    }
    pub fn insert(&mut self, key: K) {
        if self.set.insert(key.clone()) {
            self.order.push_back(key);
            while self.order.len() > self.cap {
                if let Some(old) = self.order.pop_front() {
                    self.set.remove(&old);
                }
            }
        }
    }
    pub fn contains(&self, key: &K) -> bool {
        self.set.contains(key)
    }
}

/// Thousands of tokens, as the Chat reads them ("9.5k", "36k").
pub fn k_tokens(n: u64) -> String {
    let k = n as f64 / 1000.0;
    let text = if k < 10.0 {
        let rounded = (k * 10.0).round() / 10.0;
        if rounded.fract() == 0.0 {
            format!("{}", rounded as u64)
        } else {
            format!("{rounded:.1}")
        }
    } else {
        group_thousands(k.round() as u64)
    };
    format!("{text}k")
}

fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_read_in_thousands() {
        assert_eq!(k_tokens(35_500), "36k");
        assert_eq!(k_tokens(9_460), "9.5k");
        assert_eq!(k_tokens(2_000), "2k");
        assert_eq!(k_tokens(1_234_000), "1,234k");
    }

    #[test]
    fn bounded_collections_forget_the_oldest() {
        let mut m = BoundedMap::new(2);
        m.insert(1, "a");
        m.insert(2, "b");
        m.insert(3, "c");
        assert!(m.get(&1).is_none());
        assert_eq!(m.newest(5).len(), 2);
        let mut s = BoundedSet::new(1);
        s.insert("x");
        s.insert("y");
        assert!(!s.contains(&"x"));
    }
}
