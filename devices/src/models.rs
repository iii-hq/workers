//! What a pool can lend, read from its catalog: what it makes for a lease and
//! deletes afterwards. A real phone there is somebody's. Those are listed apart,
//! each by itself, and opened only where [`crate::allowed`] says so.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::allowed::is_a_serial;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Ios,
    Android,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ios => "ios",
            Self::Android => "android",
        }
    }

    /// `None` for what this worker has no controls for, such as a watch.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "ios" => Some(Self::Ios),
            "android" => Some(Self::Android),
            _ => None,
        }
    }
}

/// Something the pool can lend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub platform: Platform,
    pub name: String,
    /// The newest one it has.
    pub version: String,
    /// What the source calls this one device. `None` where each is made anew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// It runs already.
    #[serde(default)]
    pub running: bool,
    /// A real one: only a person may open and use it. Its `id` has its serial.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phone: bool,
    /// Why it can't be opened, if so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_to_us: Option<String>,
}

impl Model {
    /// Whether a person or an agent means this one: by its name, or its id. A real
    /// phone by its id alone: its name can be a simulator's.
    pub fn is(&self, wanted: &str) -> bool {
        (!self.phone && self.name.eq_ignore_ascii_case(wanted))
            || self.id.as_deref() == Some(wanted)
    }
}

/// How the id of a real phone's model begins.
const PHONE: &str = "phone:";
/// And how the lease of one ends. This server gives that name, so it holds over a
/// restart and whatever the pool says.
const PHONES_LEASE: &str = "-phone";

/// Whether an id of `devices::models` is a real phone's.
pub fn means_a_phone(model: &str) -> bool {
    model.trim().starts_with(PHONE)
}

impl Model {
    /// A real phone's serial number.
    pub fn serial(&self) -> Option<&str> {
        let id = self.id.as_deref().filter(|_| self.phone)?;
        id.strip_prefix(PHONE)
    }
}

/// Whether a device, or its lease, is a real phone.
pub fn is_a_phone(device: &str) -> bool {
    device.ends_with(PHONES_LEASE)
}

/// What the end of its lease's name says.
pub(crate) fn mark(phone: bool) -> &'static str {
    if phone { PHONES_LEASE } else { "" }
}

/// The part of a pool's status that is about its phones.
#[derive(Deserialize)]
pub(crate) struct Status {
    #[serde(default)]
    devices: Vec<Enrolled>,
    #[serde(default)]
    workers: Vec<Worker>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Enrolled {
    spec: Spec,
    state: String,
    physical: bool,
    class: Option<String>,
    worker_id: Option<String>,
    /// A real phone's serial number. No other device's is told.
    driver_device_id: Option<String>,
    absent_reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Spec {
    platform: String,
    model: String,
    os_version: String,
}

#[derive(Deserialize)]
struct Worker {
    id: String,
    connection: String,
    drained: bool,
}

/// A pool's real phones.
#[derive(Debug, Default)]
pub struct Phones {
    /// Those it can lend now.
    pub there: Vec<Model>,
    /// The serials of those that are unplugged, or taken out of the pool.
    gone: Option<Vec<String>>,
    known: Vec<String>,
}

impl Phones {
    /// Whether this one was unplugged. Not while its computer can't be reached, or
    /// the phone is only locked.
    pub fn is_gone(&self, serial: &str) -> bool {
        (self.gone.as_ref()).is_some_and(|gone| {
            gone.iter().any(|g| g == serial) || !self.known.iter().any(|k| k == serial)
        })
    }
}

pub(crate) fn phones(status: Status) -> Phones {
    let on = |w: &Worker| w.connection == "connected" && !w.drained;
    let works = |id: &str| status.workers.iter().any(|w| w.id == id && on(w));
    let mut phones = Phones::default();
    let mut gone = Vec::new();
    for device in status.devices.iter().filter(|device| device.physical) {
        let Some(serial) = device
            .driver_device_id
            .as_deref()
            .filter(|s| is_a_serial(s))
        else {
            continue;
        };
        phones.known.push(serial.to_string());
        if device.state == "deleted"
            || (device.state == "absent" && device.absent_reason.as_deref() == Some("not-present"))
        {
            gone.push(serial.to_string());
        }
        let Some(platform) = Platform::parse(&device.spec.platform) else {
            continue;
        };
        // Any other is away, broken or taken out.
        let there = matches!(device.state.as_str(), "ready" | "leased" | "reclaiming");
        if !there
            || !is_handheld(device.class.as_deref())
            || device.worker_id.as_deref().is_some_and(|id| !works(id))
        {
            continue;
        }
        phones.there.push(Model {
            platform,
            name: device.spec.model.clone(),
            version: device.spec.os_version.clone(),
            id: Some(format!("{PHONE}{serial}")),
            running: false,
            phone: true,
            closed_to_us: None,
        });
    }
    // A computer that is away takes its phones out of the list.
    let all_there = status.workers.iter().all(|w| w.connection == "connected");
    phones.gone = all_there.then_some(gone);
    phones
}

#[derive(Deserialize)]
pub(crate) struct Catalog {
    platforms: Vec<CatalogPlatform>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogPlatform {
    platform: String,
    model_runtimes: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    model_classes: HashMap<String, String>,
    #[serde(default)]
    model_workers: HashMap<String, Vec<String>>,
    /// `false`: it lends phones only.
    virtual_devices: Option<bool>,
}

/// A phone or a tablet, or something older pools don't name.
fn is_handheld(class: Option<&str>) -> bool {
    matches!(class, None | Some("phone" | "tablet"))
}

pub(crate) fn models(catalog: Catalog) -> Vec<Model> {
    let mut models = Vec::new();
    for entry in catalog.platforms {
        let Some(platform) = Platform::parse(&entry.platform) else {
            continue;
        };
        if entry.virtual_devices == Some(false) {
            continue;
        }
        for (name, runtimes) in entry.model_runtimes {
            let nowhere = entry.model_workers.get(&name).is_some_and(Vec::is_empty);
            let class = entry.model_classes.get(&name).map(String::as_str);
            let Some(version) = runtimes.last().filter(|_| !nowhere && is_handheld(class)) else {
                continue;
            };
            models.push(Model {
                platform,
                version: version.clone(),
                name,
                id: None,
                running: false,
                phone: false,
                closed_to_us: None,
            });
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_list_has_what_can_be_lent_and_driven() {
        let catalog = serde_json::from_value(json!({ "platforms": [
            {
                "platform": "ios",
                "modelRuntimes": {
                    "iPhone 17 Pro": ["26.4", "27.0"],
                    "iPad Air": ["27.0"],
                    "Apple Watch": ["27.0"],
                    "iPhone 15": [],
                    "iPhone 16": ["27.0"]
                },
                "modelClasses": { "iPhone 17 Pro": "phone", "iPad Air": "tablet", "Apple Watch": "watch" },
                "modelWorkers": { "iPhone 16": [], "iPhone 17 Pro": ["w1"] }
            },
            { "platform": "android", "modelRuntimes": { "Pixel 9": ["36"] }, "virtualDevices": false },
            { "platform": "tvos", "modelRuntimes": { "Apple TV": ["27.0"] } }
        ] }))
        .unwrap();
        let names: Vec<(String, String)> = models(catalog)
            .into_iter()
            .map(|m| (m.name, m.version))
            .collect();
        assert_eq!(
            names,
            [
                ("iPad Air".to_string(), "27.0".to_string()),
                ("iPhone 17 Pro".into(), "27.0".into())
            ]
        );
    }

    #[test]
    fn each_phone_is_listed_by_its_serial_and_noticed_when_it_is_gone() {
        let phone = |serial: &str, over: serde_json::Value| {
            let mut phone = json!({
                "spec": { "platform": "ios", "model": "iPhone 15", "osVersion": "18.6:beta" },
                "state": "ready", "physical": true, "class": "phone", "workerId": "w1",
                "driverDeviceId": serial
            });
            let over = over.as_object().unwrap().clone();
            phone.as_object_mut().unwrap().extend(over);
            phone
        };
        let status = |second: &str| {
            let status = json!({
                "workers": [
                    { "id": "w1", "connection": "connected", "drained": false },
                    { "id": "w2", "connection": second, "drained": true }
                ],
                "devices": [
                    phone("A1", json!({})),
                    phone("A2", json!({ "state": "leased" })),
                    phone("B1", json!({ "state": "quarantined" })),
                    phone("B2", json!({ "workerId": "w2" })),
                    phone("B3", json!({ "class": "watch" })),
                    phone("B4", json!({ "state": "absent", "absentReason": "locked" })),
                    phone("B5", json!({ "state": "absent", "absentReason": "not-present" })),
                    phone("$(x)", json!({})),
                    phone("S1", json!({ "physical": false })),
                ]
            });
            phones(serde_json::from_value(status).unwrap())
        };
        let found = status("connected");
        let serials: Vec<_> = found.there.iter().map(|m| m.serial().unwrap()).collect();
        assert_eq!(serials, ["A1", "A2"]);
        let one = &found.there[0];
        assert!(
            one.is("phone:A1") && !one.is("iPhone 15"),
            "never by its name"
        );
        assert!(means_a_phone("phone:A1") && !means_a_phone("iPhone 15"));
        assert!(found.is_gone("B5") && found.is_gone("taken-out"));
        for serial in ["A1", "B1", "B2", "B4"] {
            assert!(!found.is_gone(serial), "{serial}");
        }
        assert!(!status("lost").is_gone("B5"), "it can't be told now");
        assert!(
            phones(serde_json::from_value(json!({})).unwrap())
                .there
                .is_empty()
        );
    }
}
