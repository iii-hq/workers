//! A State in memory that can go away, lose what it has, or do a write and not
//! say so.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use cockpit::dashboard::bus::{Answer, Bus, Event, Outgoing};
use cockpit::dashboard::change::Changed;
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
    /// It is made in State's memory, and the disk is full.
    Unflushed,
}

#[derive(Default)]
struct Has {
    records: BTreeMap<String, Value>,
    /// Those of them that a restart of State finds again.
    disk: BTreeMap<String, Value>,
    /// What cannot be read now.
    hidden: Option<String>,
    /// What another worker writes just before the next write.
    first: Option<(String, Value)>,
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
            has.disk.clear();
        }
        has.records = has.disk.clone();
    }

    /// Reads of the record at `scope/key` fail, until this is called again.
    pub fn hides(&self, at: Option<&str>) {
        self.has().hidden = at.map(str::to_string);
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
        let mut has = self.has();
        has.records.insert(at.to_string(), value.clone());
        has.disk.insert(at.to_string(), value);
    }

    /// Another worker writes this after whoever writes next has read what is
    /// there.
    pub fn is_overtaken_by(&self, at: &str, value: Value) {
        self.has().first = Some((at.to_string(), value));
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
                assert_eq!(ask["functions_prefix"], "cockpit");
                has.claimed = true;
                Ok(json!({ "claimed": true }))
            }
            id if id.starts_with("cockpit::state::") && !has.claimed => Err(absent()),
            "cockpit::state::get" if has.hidden.as_ref() == Some(&at) => Err(Error::Timeout),
            "cockpit::state::get" => Ok(has.records.get(&at).cloned().unwrap_or_default()),
            "cockpit::state::compare-and-set" => {
                assert_eq!(ask["durable"], true);
                if let Some((at, value)) = has.first.take() {
                    has.records.insert(at, value);
                }
                let fault = has.faults.pop_front().unwrap_or(Fault::None);
                if fault == Fault::Away {
                    return Err(Error::NotConnected);
                }
                let current = has.records.get(&at).cloned().unwrap_or_default();
                let swapped = current == ask["expected"];
                if swapped {
                    has.records.insert(at.clone(), ask["value"].clone());
                    has.writes += 1;
                }
                if fault == Fault::Unflushed {
                    return Err(Error::Remote {
                        code: "FLUSH_ERROR".into(),
                        message: "no space left on the disk".into(),
                        stacktrace: None,
                    });
                }
                // Also when it did not swap.
                if let Some(value) = has.records.get(&at).cloned() {
                    has.disk.insert(at, value);
                }
                match (fault, swapped) {
                    (Fault::Unheard, _) => Err(Error::Timeout),
                    (_, true) => Ok(json!({ "swapped": true, "durable": true })),
                    (_, false) => {
                        Ok(json!({ "swapped": false, "current": current, "durable": true }))
                    }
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
        let changes = self.changes();
        changes.iter().map(|changed| changed.rev).collect()
    }

    /// The changes told since the last time this was asked.
    pub fn changes(&self) -> Vec<Changed> {
        let told = std::mem::take(&mut *self.told.lock().unwrap());
        let changes = told.into_iter();
        let changes = changes.filter(|told| told.function_id == "cockpit::dashboard::on-changed");
        let changes = changes.map(|told| serde_json::from_value(told.event).unwrap());
        changes.collect()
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
