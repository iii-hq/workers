//! A State in memory that can go away, lose what it has, or do a write and not
//! say so.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use iii_home::bus::{Answer, Bus, Event, Outgoing};
use iii_sdk::errors::Error;
use serde_json::{Value, json};

/// What happens to one write.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    /// It is done as asked.
    None,
    /// It is not made: State went away.
    Away,
    /// It is made, and nobody hears of it.
    Unheard,
}

#[derive(Default)]
struct Has {
    records: BTreeMap<String, Value>,
    claimed: bool,
    away: bool,
    /// Of the next writes, in order.
    faults: VecDeque<Fault>,
    writes: usize,
}

#[derive(Default)]
pub struct Store(Mutex<Has>);

impl Store {
    fn has(&self) -> MutexGuard<'_, Has> {
        self.0.lock().unwrap()
    }

    pub fn goes_away(&self) {
        self.has().away = true;
    }

    /// Back, with what it had, or with nothing.
    pub fn comes_back(&self, empty: bool) {
        let mut has = self.has();
        has.away = false;
        has.claimed = false;
        if empty {
            has.records.clear();
        }
    }

    pub fn fails(&self, faults: impl IntoIterator<Item = Fault>) {
        self.has().faults = faults.into_iter().collect();
    }

    pub fn writes(&self) -> usize {
        self.has().writes
    }

    /// The records, by `scope/key`.
    pub fn records(&self) -> BTreeMap<String, Value> {
        self.has().records.clone()
    }

    pub fn put(&self, at: &str, value: Value) {
        self.has().records.insert(at.to_string(), value);
    }

    fn call(&self, call: &Outgoing) -> Result<Value, Error> {
        let mut has = self.has();
        let absent = || Error::Remote {
            code: "function_not_found".into(),
            message: format!("{} not found", call.function_id),
            stacktrace: None,
        };
        if has.away {
            return Err(absent());
        }
        let ask = &call.payload;
        let at = format!(
            "{}/{}",
            ask["scope"].as_str().unwrap_or_default(),
            ask["key"].as_str().unwrap_or_default()
        );
        match call.function_id.as_str() {
            "state::claim-namespace" => {
                assert_eq!(ask["functions_prefix"], "home");
                has.claimed = true;
                Ok(json!({ "claimed": true }))
            }
            id if id.starts_with("home::state::") && !has.claimed => Err(absent()),
            "home::state::get" => Ok(has.records.get(&at).cloned().unwrap_or_default()),
            "home::state::compare-and-set" => {
                assert_eq!(ask["durable"], true);
                let fault = has.faults.pop_front().unwrap_or(Fault::None);
                if fault == Fault::Away {
                    return Err(Error::NotConnected);
                }
                let current = has.records.get(&at).cloned().unwrap_or_default();
                if current != ask["expected"] {
                    return Ok(json!({ "swapped": false, "current": current }));
                }
                has.records.insert(at, ask["value"].clone());
                has.writes += 1;
                match fault {
                    Fault::Unheard => Err(Error::Timeout),
                    _ => Ok(json!({ "swapped": true, "durable": true })),
                }
            }
            _ => Err(absent()),
        }
    }
}

/// One worker's way to the store, and the events it tells.
pub struct Wire {
    pub store: Arc<Store>,
    pub told: Mutex<Vec<Event>>,
}

impl Wire {
    pub fn to(store: &Arc<Store>) -> Arc<Self> {
        Arc::new(Self {
            store: store.clone(),
            told: Mutex::default(),
        })
    }

    /// The revisions told since the last time this was asked.
    pub fn told(&self) -> Vec<u64> {
        let told = std::mem::take(&mut *self.told.lock().unwrap());
        let changes = told.iter().filter(|e| e.function_id == "home::on-changed");
        changes.map(|e| e.event["rev"].as_u64().unwrap()).collect()
    }
}

impl Bus for Wire {
    fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>> {
        Box::pin(async move { self.store.call(&call) })
    }

    fn emit(&self, event: Event) {
        self.told.lock().unwrap().push(event);
    }
}
