//! A State in memory that can go away, lose what it has, or do a write and not
//! say so.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use cockpit::dashboard::bus::{Answer, Bus, Event, Outgoing};
use cockpit::dashboard::change::Changed;
use cockpit::sidebar::ON_CHANGED_FN;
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
    /// State keeps scopes for `home`, which ran here.
    home: bool,
    away: bool,
    /// After so many calls State starts again, and for so many more it gave
    /// its scopes back to `cockpit` alone.
    half_back: (usize, usize),
    calls: usize,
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

    /// State starts again after `calls` more, with all it had. It gives the
    /// workers their scopes back one after the other, and then has functions
    /// of its own: for `half` calls it came as far as `cockpit`.
    pub fn starts_again(&self, calls: usize, half: usize) {
        self.has().half_back = (calls, half);
    }

    pub fn calls(&self) -> usize {
        self.has().calls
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

    /// What there is becomes what a `home` of before kept, with its names.
    pub fn was_of_home(&self) {
        let mut has = self.has();
        let named = |text: String| {
            let text = text.replace("cockpit_", "home_");
            text.replace("COCKPIT_", "HOME_")
        };
        let records = std::mem::take(&mut has.records).into_iter();
        let records = records.map(|(at, value)| {
            let value = serde_json::from_str(&named(value.to_string())).unwrap();
            (named(at), value)
        });
        has.records = records.collect();
        has.disk = has.records.clone();
        has.home = true;
    }

    /// Whether State knows that the scopes of `home` are its own.
    pub fn knows_home(&self, known: bool) {
        self.has().home = known;
    }

    /// Beside what there is, what `home` keeps in `other`.
    pub fn was_of_home_too(&self, other: &Store) {
        let other = other.records();
        let mut has = self.has();
        has.records.extend(other.clone());
        has.disk.extend(other);
        has.home = true;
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
        has.calls += 1;
        let half_back = match &mut has.half_back {
            (0, 0) => false,
            (0, half) => {
                *half -= 1;
                true
            }
            (calls, _) => {
                *calls -= 1;
                false
            }
        };
        if has.away || (half_back && !call.function_id.starts_with("cockpit::")) {
            return Err(absent());
        }
        let ask = &call.payload;
        let at = format!(
            "{}/{}",
            ask["scope"].as_str().unwrap_or_default(),
            ask["key"].as_str().unwrap_or_default()
        );
        if call.function_id == "state::claim-namespace" {
            assert_eq!(ask["functions_prefix"], "cockpit");
            has.claimed = true;
            return Ok(json!({ "claimed": true }));
        }
        if call.function_id == "state::get" {
            let of = |worker: &str| at.starts_with(&format!("{worker}_"));
            if (of("home") && has.home) || (of("cockpit") && has.claimed) {
                return Err(Error::Remote {
                    code: "invocation_failed".into(),
                    message: "RESERVED_SCOPE: it is private worker bookkeeping".into(),
                    stacktrace: None,
                });
            }
            return Ok(has.records.get(&at).cloned().unwrap_or_default());
        }
        let (worker, what) = match call.function_id.split_once("::state::") {
            Some(("cockpit", what)) if has.claimed => ("cockpit", what),
            Some(("home", what)) if has.home => ("home", what),
            _ => return Err(absent()),
        };
        assert!(at.starts_with(&format!("{worker}_")), "{at}");
        match what {
            "get" if has.hidden.as_ref() == Some(&at) => Err(Error::Timeout),
            "get" => Ok(has.records.get(&at).cloned().unwrap_or_default()),
            "compare-and-set" => {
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
                // Also when it did not swap. A whole scope at a time.
                let durable = ask["durable"] == true;
                if durable {
                    let scope = at.split('/').next().unwrap_or_default();
                    let of_scope =
                        |(at, _): &(&String, &Value)| at.split('/').next() == Some(scope);
                    let written: Vec<_> = has.records.iter().filter(of_scope).collect();
                    let written: Vec<_> = written
                        .into_iter()
                        .map(|(at, value)| (at.clone(), value.clone()))
                        .collect();
                    has.disk.extend(written);
                }
                match (fault, swapped) {
                    (Fault::Unheard, _) => Err(Error::Timeout),
                    (_, true) => Ok(json!({ "swapped": true, "durable": durable })),
                    (_, false) => {
                        Ok(json!({ "swapped": false, "current": current, "durable": durable }))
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
    /// The engine takes no event of the side bar.
    pub deaf: AtomicBool,
}

impl Wire {
    pub fn to(store: &Arc<Store>) -> Arc<Self> {
        Arc::new(Self {
            store: store.clone(),
            told: Mutex::default(),
            deaf: AtomicBool::default(),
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
        Box::pin(async move {
            if call.function_id != ON_CHANGED_FN {
                return self.store.call(&call);
            }
            if self.deaf.load(Ordering::SeqCst) {
                return Err(Error::Timeout);
            }
            self.emit(Event {
                function_id: ON_CHANGED_FN,
                event: call.payload.clone(),
                waits: true,
            });
            Ok(call.payload)
        })
    }

    fn emit(&self, event: Event) {
        self.told.lock().unwrap().push(event);
    }
}
