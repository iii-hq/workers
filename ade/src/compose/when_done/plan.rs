//! Build a Compose request from this project's declarations alone.
use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::compose::declaration::{ContainerSource, parse_project};
use crate::compose::registry::split_reference;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Operation {
    Restart,
    Stop,
    SetVersions,
}

impl Operation {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Restart => "restart",
            Self::Stop => "stop",
            Self::SetVersions => "update",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Pin {
    pub package: String,
    pub version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub operation: Operation,
    pub workers: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub versions: BTreeMap<String, Pin>,
    // The engine adds this to the input.
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

pub(super) struct Plan {
    pub request: Request,
    pub preview: Value,
    pub function: &'static str,
    pub payload: Value,
    digest: [u8; 32],
}

pub(super) struct File {
    pub path: String,
    pub source: String,
}

fn worker_name(reference: &str) -> &str {
    let path = std::path::Path::new(reference);
    let dir = match path.extension().and_then(|s| s.to_str()) {
        Some("toml" | "yaml" | "yml" | "json") => path.parent().unwrap_or(path),
        _ => path,
    };
    dir.file_name().and_then(|s| s.to_str()).unwrap_or("")
}

impl Plan {
    pub fn new(mut request: Request, file: File) -> Result<Self, String> {
        let project = parse_project(&file.path, &file.source)
            .map_err(|_| "Couldn't read the project's worker declarations.")?;
        let mut names = BTreeSet::new();
        for name in &request.workers {
            if name.is_empty() || name.trim() != name || !names.insert(name.clone()) {
                return Err("Choose each worker once by name.".into());
            }
            if !project.containers.iter().any(|c| c.name == *name) {
                return Err(format!("{name} isn't declared in this project."));
            }
        }
        if names.is_empty() {
            return Err("Choose at least one worker.".into());
        }

        let mut payload = json!({ "file": file.path });
        let stop = request.operation == Operation::Stop;
        let function = match request.operation {
            Operation::Restart | Operation::Stop => {
                if !request.versions.is_empty() {
                    return Err("Only updates take versions.".into());
                }
                // Compose takes one name or the whole project.
                if names.len() == 1 {
                    payload["container"] = json!(request.workers[0]);
                } else if names.len() != project.containers.len() {
                    return Err("Choose one worker or every declared worker.".into());
                }
                if stop {
                    // Stopping a container also stops its transitive dependents.
                    loop {
                        let before = names.len();
                        for c in &project.containers {
                            if c.start_after.iter().any(|dep| names.contains(dep)) {
                                names.insert(c.name.clone());
                            }
                        }
                        if names.len() == before {
                            break;
                        }
                    }
                    "compose::down"
                } else {
                    "compose::restart"
                }
            }
            Operation::SetVersions => {
                if names.len() != request.versions.len() {
                    return Err("Choose one exact version per worker.".into());
                }
                // Hand the entire change to Compose once, with ADE last.
                request.workers.sort_by_key(|name| name == "ade");
                let mut changes = Vec::new();
                for name in &request.workers {
                    let c = project.containers.iter().find(|c| c.name == *name).unwrap();
                    let pin = request
                        .versions
                        .get(name)
                        .ok_or_else(|| format!("Choose a version for {name}."))?;
                    if c.source != ContainerSource::Package
                        || c.worker_ref != pin.package
                        || c.worker_ref.contains('@')
                        || !split_reference(&c.worker_ref).is_ok_and(|(_, bare)| bare == *name)
                    {
                        return Err(format!("{name} isn't the same declared package."));
                    }
                    if semver::Version::parse(&pin.version).is_err() {
                        return Err(format!("Choose an exact version for {name}."));
                    }
                    changes.push(json!({
                        "worker": format!("package://{}", c.worker_ref),
                        "version": pin.version,
                    }));
                }
                payload["workers"] = json!(changes);
                "compose::add"
            }
        };
        let mut affected = names.clone();
        for c in &project.containers {
            if names.contains(&c.name) {
                let worker = worker_name(&c.worker_ref);
                if !worker.is_empty() {
                    affected.insert(worker.to_string());
                }
            }
        }
        Ok(Self {
            request,
            preview: json!({ "workers": affected, "stop": stop }),
            function,
            payload,
            digest: Sha256::digest(file.source).into(),
        })
    }

    pub fn verify(&self, file: File) -> Result<(), String> {
        let current = Self::new(self.request.clone(), file)?;
        if current.digest != self.digest || current.payload != self.payload {
            return Err("The compose file changed. Check the project and try again.".into());
        }
        Ok(())
    }
}
