//! The console's server signs one switch. The worker remembers its nonce
//! until the proof expires. This says only that it came through the console.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Mutex;
use std::time::{Instant, SystemTime};

use iii_console_token::{Proof, WINDOW};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use uuid::Uuid;

const MAX_NONCES: usize = 4096;

// Read the whole call before defaults, flattened entries and unknown fields
// change what we see. Keep the same flat request schema for both switches.
#[derive(JsonSchema)]
#[schemars(rename = "{T}")]
pub struct Switch<T> {
    /// The console's server signs this one call.
    #[schemars(with = "Option<String>")]
    console_proof: Option<Proof>,
    #[schemars(flatten)]
    request: T,
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Switch<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut payload = Value::deserialize(deserializer)?;
        let console_proof = Proof::take(&mut payload);
        let request = serde_json::from_value(payload).map_err(serde::de::Error::custom)?;
        Ok(Self {
            console_proof,
            request,
        })
    }
}

pub struct Console {
    token: Box<dyn Fn() -> Option<String> + Send + Sync>,
    used: Mutex<Used>,
}

impl Console {
    pub fn new(token: impl Fn() -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            token: Box::new(token),
            used: Mutex::new(Used::new(SystemTime::now(), Instant::now())),
        }
    }

    pub(crate) fn open<T>(&self, function_id: &str, switch: Switch<T>) -> (T, bool) {
        let sent = switch.console_proof.is_some_and(|proof| {
            let Some(token) = (self.token)() else {
                return false;
            };
            self.used.lock().is_ok_and(|mut used| {
                used.accept(
                    proof,
                    &token,
                    function_id,
                    SystemTime::now(),
                    Instant::now(),
                )
            })
        });
        (switch.request, sent)
    }
}

struct Used {
    started: SystemTime,
    running_since: Instant,
    seen: HashMap<Uuid, Instant>,
}

impl Used {
    fn new(started: SystemTime, running_since: Instant) -> Self {
        Self {
            started,
            running_since,
            seen: HashMap::new(),
        }
    }

    fn accept(
        &mut self,
        proof: Proof,
        token: &str,
        function_id: &str,
        now: SystemTime,
        tick: Instant,
    ) -> bool {
        let uptime = tick.duration_since(self.running_since);
        let Some(nonce) = proof.verify(token, function_id, now, self.started, uptime) else {
            return false;
        };
        self.seen.retain(|_, at| tick.duration_since(*at) <= WINDOW);
        if self.seen.len() >= MAX_NONCES {
            return false;
        }
        let Entry::Vacant(entry) = self.seen.entry(nonce) else {
            return false;
        };
        entry.insert(tick);
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::functions::{SETTINGS_SET_FN, SettingsQuestionsRequest, SettingsSetRequest};

    #[test]
    fn only_the_optional_proof_is_added_to_the_request_schema() {
        fn check<T: JsonSchema>() {
            let mut schema = json!(schemars::schema_for!(Switch<T>));
            let fields = schema["properties"].as_object_mut().unwrap();
            assert!(fields.remove("console_proof").is_some());
            assert!(!fields.contains_key("console_token"));
            assert_eq!(schema, json!(schemars::schema_for!(T)));
        }
        check::<SettingsSetRequest>();
        check::<SettingsQuestionsRequest>();
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn proof(at: SystemTime) -> Proof {
        let mut payload = json!({"mode": "off", "all": true});
        iii_console_token::sign(&mut payload, Some(TOKEN), SETTINGS_SET_FN, at, Uuid::nil());
        Proof::take(&mut payload).unwrap()
    }

    #[test]
    fn the_worker_needs_its_own_token() {
        let console = Console::new(|| None);
        let switch = Switch {
            console_proof: Some(proof(SystemTime::now())),
            request: (),
        };
        assert_eq!(console.open(SETTINGS_SET_FN, switch), ((), false));
    }

    #[test]
    fn only_verified_calls_take_space_and_none_is_forgotten_early() {
        let now = SystemTime::now();
        let tick = Instant::now();
        let mut used = Used::new(now, tick);
        assert!(!used.accept(proof(now), &"b".repeat(64), SETTINGS_SET_FN, now, tick));
        assert!(used.seen.is_empty());
        for id in 1..=MAX_NONCES {
            used.seen.insert(Uuid::from_u128(id as u128), tick);
        }
        let later = now + Duration::from_secs(3600);
        assert!(!used.accept(proof(later), TOKEN, SETTINGS_SET_FN, later, tick + WINDOW));
        let after = tick + WINDOW + Duration::from_millis(1);
        assert!(used.accept(proof(later), TOKEN, SETTINGS_SET_FN, later, after));
        assert_eq!(used.seen.len(), 1);
    }

    fn only_the_mistimed_call_is_refused(issued: SystemTime, now: SystemTime) {
        let tick = Instant::now();
        let uptime = Duration::from_secs(600);
        let mut used = Used::new(now - uptime, tick);
        let later = tick + uptime;
        assert!(!used.accept(proof(issued), TOKEN, SETTINGS_SET_FN, now, later));
        assert!(used.accept(proof(now), TOKEN, SETTINGS_SET_FN, now, later));
    }

    #[test]
    fn five_minutes_ahead() {
        let now = SystemTime::now();
        only_the_mistimed_call_is_refused(now + Duration::from_secs(300), now);
    }

    #[test]
    fn five_minutes_behind() {
        let now = SystemTime::now();
        only_the_mistimed_call_is_refused(now - Duration::from_secs(300), now);
    }

    #[test]
    fn an_hour_back_does_not_stop_new_switches() {
        let start = SystemTime::now();
        let tick = Instant::now();
        let mut used = Used::new(start, tick);
        assert!(used.accept(proof(start), TOKEN, SETTINGS_SET_FN, start, tick));
        let minute = Duration::from_secs(60);
        let now = start + minute - Duration::from_secs(3600);
        assert!(used.accept(proof(now), TOKEN, SETTINGS_SET_FN, now, tick + minute));
    }
}
