//! The places a list goes on from. `session-manager`'s own say which row came
//! last, and that can be one the caller is not shown. So the caller gets a
//! random word, and the place stays here.

use std::collections::VecDeque;
use std::sync::Mutex;

use uuid::Uuid;

/// Places kept; the oldest go first. A list of one that is gone starts anew.
const MAX_PLACES: usize = 1_000;

#[derive(Default)]
pub struct Pages(Mutex<VecDeque<(String, String)>>);

impl Pages {
    pub(super) fn keep(&self, place: &str) -> String {
        let word = Uuid::new_v4().simple().to_string();
        let mut places = self.0.lock().unwrap();
        if places.len() >= MAX_PLACES {
            places.pop_front();
        }
        places.push_back((word.clone(), place.to_string()));
        word
    }

    pub(super) fn place(&self, word: &str) -> Option<String> {
        let places = self.0.lock().unwrap();
        let kept = places.iter().find(|(kept, _)| kept == word);
        kept.map(|(_, place)| place.clone())
    }
}
