//! Which open connection belongs to whom.
//!
//! The engine makes a connection's id before it asks `identity::admit`, and
//! puts the same id into every call the connection makes
//! (`caller.worker_id`). So `admit` notes whose it is, and `identity::who`
//! looks it up. Nothing is written into the calls, so there is nothing to copy
//! or to claim.
//!
//! The notes are in memory only. After a restart nobody is known until they
//! connect again.
//!
//! A connection that ended is marked and not forgotten: its id would be free
//! again, and somebody could put their own name on its last calls.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub person: String,
    pub groups: Option<Vec<String>>,
    pub since: SystemTime,
}

/// How long an ended connection stays marked. A call it made last may still be
/// on its way, and nobody may put their name on it meanwhile.
const ENDED_FOR: Duration = Duration::from_secs(3600);
/// The most marks kept; the oldest go first.
const MAX_ENDED: usize = 10_000;

#[derive(Default)]
struct Notes {
    open: HashMap<Uuid, Entry>,
    ended: HashSet<Uuid>,
    /// The marks again, oldest first.
    order: VecDeque<(Instant, Uuid)>,
}

impl Notes {
    fn end(&mut self, id: Uuid, now: Instant) {
        self.open.remove(&id);
        if self.ended.insert(id) {
            self.order.push_back((now, id));
        }
        while let Some((at, id)) = self.order.front().copied()
            && (self.order.len() > MAX_ENDED || now.duration_since(at) >= ENDED_FOR)
        {
            self.order.pop_front();
            self.ended.remove(&id);
        }
    }
}

#[derive(Default)]
pub struct Connections(Mutex<Notes>);

impl Connections {
    fn with<T>(&self, run: impl FnOnce(&mut Notes) -> T) -> T {
        run(&mut self.0.lock().unwrap_or_else(|held| held.into_inner()))
    }

    /// The first note about a connection counts, and none about one that has
    /// ended. `false`: not noted.
    pub fn note(&self, id: Uuid, entry: Entry) -> bool {
        self.with(|notes| {
            if notes.ended.contains(&id) || notes.open.contains_key(&id) {
                return false;
            }
            notes.open.insert(id, entry);
            true
        })
    }

    /// Whose `id` is, up to `known_for` after the sign-in.
    pub fn whose(&self, id: &Uuid, known_for: Duration) -> Option<Entry> {
        self.with(|notes| {
            notes
                .open
                .get(id)
                .filter(|entry| fresh(entry, known_for))
                .cloned()
        })
    }

    /// The connection is gone, whether or not it was ever noted.
    pub fn end(&self, id: Uuid) {
        self.end_at(id, Instant::now());
    }

    fn end_at(&self, id: Uuid, now: Instant) {
        self.with(|notes| notes.end(id, now));
    }

    /// Nobody is known on the person's connections any more, and nobody else
    /// can be noted there: they may still be open.
    pub fn end_person(&self, person: &str) {
        self.end_where(|entry| entry.person == person);
    }

    pub fn end_all(&self) {
        self.end_where(|_| true);
    }

    fn end_where(&self, which: impl Fn(&Entry) -> bool) {
        let now = Instant::now();
        self.with(|notes| {
            let ids: Vec<Uuid> = notes
                .open
                .iter()
                .filter(|(_, entry)| which(entry))
                .map(|(id, _)| *id)
                .collect();
            for id in ids {
                notes.end(id, now);
            }
        });
    }

    /// The connections whose person can be named now.
    pub fn known(&self, known_for: Duration) -> Vec<Uuid> {
        self.with(|notes| {
            let known = notes.open.iter();
            known
                .filter(|(_, entry)| fresh(entry, known_for))
                .map(|(id, _)| *id)
                .collect()
        })
    }

    /// Ends the notes that are too old to count, so that they don't pile up.
    pub fn tidy(&self, known_for: Duration) {
        self.end_where(|entry| !fresh(entry, known_for));
    }
}

/// A clock set back ends an entry: how old it is can't be told any more.
fn fresh(entry: &Entry, known_for: Duration) -> bool {
    SystemTime::now()
        .duration_since(entry.since)
        .is_ok_and(|age| age < known_for)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(86_400);

    fn of(person: &str) -> Entry {
        Entry {
            person: person.to_owned(),
            groups: None,
            since: SystemTime::now(),
        }
    }

    #[test]
    fn the_first_note_counts() {
        let connections = Connections::default();
        let id = Uuid::new_v4();
        assert!(connections.note(id, of("ada")));
        assert!(!connections.note(id, of("bo")));
        assert_eq!(connections.whose(&id, DAY).unwrap().person, "ada");
        assert_eq!(connections.whose(&Uuid::new_v4(), DAY), None);
    }

    #[test]
    fn a_note_ends() {
        let connections = Connections::default();
        let [a, b, c, d] = [(); 4].map(|_| Uuid::new_v4());
        connections.note(a, of("ada"));
        connections.note(b, of("ada"));
        connections.note(c, of("bo"));
        let old = SystemTime::now() - Duration::from_secs(100);
        connections.note(
            d,
            Entry {
                since: old,
                ..of("bo")
            },
        );
        assert_eq!(connections.whose(&d, Duration::from_secs(99)), None);
        assert!(connections.whose(&d, DAY).is_some());
        assert_eq!(connections.known(Duration::from_secs(99)).len(), 3);
        connections.tidy(Duration::from_secs(99));
        assert_eq!(connections.whose(&d, DAY), None);
        connections.end(a);
        assert_eq!(connections.whose(&a, DAY), None);
        assert!(connections.whose(&b, DAY).is_some());
        connections.end_person("ada");
        assert_eq!(connections.known(DAY), [c]);
        connections.end_all();
        assert!(connections.known(DAY).is_empty());
        // From the future, after the clock was set back.
        let ahead = SystemTime::now() + DAY;
        let e = Uuid::new_v4();
        connections.note(
            e,
            Entry {
                since: ahead,
                ..of("ada")
            },
        );
        assert_eq!(connections.whose(&e, DAY), None);
    }

    #[test]
    fn an_ended_connection_is_never_noted_again() {
        let connections = Connections::default();
        let [noted, never, turned_off] = [(); 3].map(|_| Uuid::new_v4());
        connections.note(noted, of("ada"));
        connections.end(noted);
        connections.end(never);
        connections.note(turned_off, of("bo"));
        connections.end_person("bo");
        for id in [noted, never, turned_off] {
            assert!(!connections.note(id, of("eve")));
            assert_eq!(connections.whose(&id, DAY), None);
        }
    }

    #[test]
    fn marks_do_not_pile_up() {
        let connections = Connections::default();
        let marks = |connections: &Connections| {
            connections.with(|notes| {
                assert_eq!(notes.ended.len(), notes.order.len());
                notes.ended.len()
            })
        };
        let first = Uuid::new_v4();
        let start = Instant::now();
        connections.end_at(first, start);
        for _ in 0..MAX_ENDED {
            connections.end_at(Uuid::new_v4(), start);
        }
        assert_eq!(marks(&connections), MAX_ENDED);
        assert!(connections.note(first, of("ada")), "the oldest went first");
        // The same one twice is one mark.
        let last = Uuid::new_v4();
        connections.end_at(last, start + ENDED_FOR);
        connections.end_at(last, start + ENDED_FOR);
        assert_eq!(marks(&connections), 1);
    }
}
