//! What a pool can lend, read from its catalog. Only what it makes for a lease
//! and deletes afterwards: a real phone plugged in there is somebody's.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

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
}
