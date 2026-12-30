//! What npm wrote down before a person said yes: every package that comes
//! along, where from and with which checksum.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::Value;

use super::way::REGISTRY;
use crate::registry::{CODEX_ADAPTER, Package, check};

pub(super) const MAX_LOCK: usize = 16 << 20;
const MAX_PACKAGES: usize = 5_000;
const FOLDER: &str = "node_modules/";
const SHA512: usize = 64;

/// What `package` brings, as npm's lock file has it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Brings {
    /// Where the package itself comes from.
    pub(super) address: String,
    /// The program that is started, from the folder of the install on. None
    /// for a library.
    pub(super) command: Option<String>,
    /// The folder of each package npm downloads for this computer, the
    /// package's own among them.
    pub(super) comes: Vec<String>,
    /// Includes dependencies bundled inside another package.
    pub(super) manifests: Vec<String>,
    pub(super) bin: BTreeMap<String, String>,
    pub(super) scripts: BTreeSet<String>,
    /// The names of optional packages they ask for that the list doesn't
    /// have. npm leaves one it can't get out of it without a word.
    pub(super) missing: BTreeSet<String>,
}

/// The computer as Node sees it, and npm with it: the Node can be made for
/// another processor than the worker.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Computer {
    pub(super) os: String,
    pub(super) cpu: String,
    /// `glibc` or `musl`, on Linux.
    pub(super) libc: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lock {
    lockfile_version: u32,
    #[serde(default)]
    packages: Packages,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Entry {
    /// Set where the folder has another name than the package in it.
    name: Option<String>,
    version: Option<String>,
    resolved: Option<String>,
    integrity: Option<String>,
    link: bool,
    in_bundle: bool,
    has_install_script: bool,
    bin: BTreeMap<String, String>,
    dependencies: BTreeMap<String, Value>,
    optional_dependencies: BTreeMap<String, Value>,
    peer_dependencies: BTreeMap<String, Value>,
    os: Value,
    cpu: Value,
    libc: Value,
}

type Packages = BTreeMap<String, Entry>;

/// Reads the lock file npm wrote for `package`. An error when one package
/// comes from anywhere but npm's registry, or without a checksum: npm itself
/// would take it.
pub(super) fn read(lock: &str, package: &Package, here: &Computer) -> Result<Brings, String> {
    let lock: Lock = serde_json::from_str(lock)
        .map_err(|e| format!("What npm says about its packages can't be read: {e}."))?;
    // Before npm 7 it had no list of all packages.
    if lock.lockfile_version < 2 {
        return Err("The npm on this computer is too old. Version 7 or newer can do it.".into());
    }
    if lock.packages.len() > MAX_PACKAGES {
        return Err(format!("It brings more than {MAX_PACKAGES} packages."));
    }
    // Those for other computers too: they are in the list npm goes by.
    for (at, entry) in lock.packages.iter().filter(|(at, _)| !at.is_empty()) {
        fits(at, entry)?;
    }
    let folder = format!("{FOLDER}{}", package.name);
    let own = lock.packages.get(&folder);
    let own = own.filter(|own| own.version.as_ref() == Some(&package.version));
    let own = own.ok_or("npm found another version than the list names.")?;
    let command = match package.library {
        true => None,
        false => {
            let program = program(own, &package.name);
            let program = program.ok_or("Its package doesn't say what to start.")?;
            Some(format!("{folder}/{program}"))
        }
    };
    let comes = comes(&lock.packages, here);
    if !comes.contains(folder.as_str()) {
        return Err("It has no version for this computer.".into());
    }
    let is = |at: &&str, what: fn(&Entry) -> bool| lock.packages.get(*at).is_some_and(what);
    Ok(Brings {
        address: own.resolved.clone().unwrap_or_default(),
        command,
        manifests: comes.iter().map(|at| at.to_string()).collect(),
        bin: own.bin.clone(),
        scripts: (comes.iter())
            .filter(|at| is(at, |entry| entry.has_install_script))
            .map(|at| at.to_string())
            .collect(),
        comes: (comes.iter())
            .filter(|at| !is(at, |entry| entry.in_bundle))
            .map(|at| at.to_string())
            .collect(),
        missing: missing(&lock.packages, &comes),
    })
}

/// Of the packages that come, those inside another one don't count: whoever
/// packed that one left out what they wanted to.
fn missing(all: &Packages, comes: &BTreeSet<&str>) -> BTreeSet<String> {
    let entries = comes.iter().filter_map(|at| Some((*at, all.get(*at)?)));
    let asks = entries.filter(|(_, entry)| !entry.in_bundle);
    let names = asks.flat_map(|(at, entry)| {
        let names = entry.optional_dependencies.keys();
        names.filter(move |name| find(all, at, name).is_none())
    });
    names.map(|name| check::shown(name, 160)).collect()
}

/// The packages npm installs `here`: all the agent needs, without optional
/// ones for other computers and what only those need.
fn comes<'a>(all: &'a Packages, here: &Computer) -> BTreeSet<&'a str> {
    let runs = |entry: &Entry| {
        allows(&entry.os, Some(&here.os))
            && allows(&entry.cpu, Some(&here.cpu))
            && allows(&entry.libc, here.libc.as_deref())
    };
    let mut out: BTreeSet<&str> = BTreeSet::new();
    loop {
        // One that can't do without such a package doesn't come either.
        let lacks = |at: &str, entry: &Entry| {
            let needs = entry.dependencies.keys();
            needs
                .filter(|name| !entry.optional_dependencies.contains_key(*name))
                .any(|name| find(all, at, name).is_some_and(|at| out.contains(at)))
        };
        let more: Vec<&str> = (all.iter())
            .filter(|(at, entry)| !out.contains(at.as_str()) && (!runs(entry) || lacks(at, entry)))
            .map(|(at, _)| at.as_str())
            .collect();
        if more.is_empty() {
            break;
        }
        out.extend(more);
    }
    let (mut found, mut next) = (BTreeSet::new(), vec![""]);
    while let Some((at, entry)) = next.pop().and_then(|at| Some((at, all.get(at)?))) {
        let needs = (entry.dependencies.keys())
            .chain(entry.optional_dependencies.keys())
            .chain(entry.peer_dependencies.keys());
        let needs = needs.filter_map(|name| find(all, at, name));
        for needed in needs.filter(|at| !out.contains(at)) {
            if found.insert(needed) {
                next.push(needed);
            }
        }
    }
    found
}

/// The package `name` that the one in the folder `at` gets: the nearest one
/// on the way up, as Node looks for it.
fn find<'a>(all: &'a Packages, mut at: &str, name: &str) -> Option<&'a str> {
    loop {
        let between = if at.is_empty() { "" } else { "/" };
        let folder = format!("{at}{between}{FOLDER}{name}");
        if let Some((found, _)) = all.get_key_value(&folder) {
            return Some(found);
        }
        at = at[..at.rfind(FOLDER)?].trim_end_matches('/');
    }
}

/// npm's rule for a package's `os`, `cpu` and `libc`: one of the names, or
/// none of those with a `!` before them.
fn allows(rule: &Value, here: Option<&str>) -> bool {
    let names: Vec<&str> = match rule {
        Value::String(name) => vec![name],
        Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
        _ => return true,
    };
    if names.is_empty() || names == ["any"] {
        return true;
    }
    let Some(here) = here else {
        return false;
    };
    let (not, only): (Vec<&str>, Vec<&str>) = names
        .iter()
        .copied()
        .partition(|name| name.starts_with('!'));
    let refused = not.iter().any(|name| name[1..] == *here);
    !refused && (only.is_empty() || only.contains(&here))
}

fn fits(at: &str, entry: &Entry) -> Result<(), String> {
    let name = check::shown(at.rsplit(FOLDER).next().unwrap_or(at), 160);
    if entry.link || !at.starts_with(FOLDER) || check::inner_path(at).as_deref() != Some(at) {
        return Err(format!(
            "It needs {name} from a folder of this computer, not from npm's registry."
        ));
    }
    let called = [Some(at), entry.name.as_deref(), entry.resolved.as_deref()];
    let mut called = called.into_iter().flatten();
    if called.any(|name| name.to_ascii_lowercase().contains(CODEX_ADAPTER)) {
        return Err("It brings Codex's adapter, which iii has a tested version of.".into());
    }
    // It lies inside another package, and that one has a checksum.
    if entry.in_bundle && entry.resolved.is_none() {
        return Ok(());
    }
    let from = format!("https://{REGISTRY}/");
    let resolved = entry.resolved.as_deref();
    if !resolved.is_some_and(|at| at.starts_with(&from) && check::is_address(at)) {
        return Err(format!(
            "It needs {name}, which doesn't come from npm's registry."
        ));
    }
    if !entry.integrity.as_deref().is_some_and(is_sha512) {
        return Err(format!(
            "npm's registry has no usable checksum for {name}, so nobody can check whether it arrives as published."
        ));
    }
    Ok(())
}

/// One checksum: of more than one, npm would take any that fits.
fn is_sha512(sum: &str) -> bool {
    let sum = sum.strip_prefix("sha512-").map(|sum| STANDARD.decode(sum));
    sum.is_some_and(|sum| sum.is_ok_and(|sum| sum.len() == SHA512))
}

/// The file `npx` would start, in the package's folder: the only one there
/// is, or the one that is called like the package. The file itself, not npm's
/// link to it: another package can have a program of that name.
fn program(own: &Entry, package: &str) -> Option<String> {
    let bare = package.rsplit('/').next().unwrap_or(package);
    let files: BTreeSet<&String> = own.bin.values().collect();
    let file = match files.len() {
        1 => *files.first()?,
        _ => own.bin.get(bare)?,
    };
    check::inner_path(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    fn package() -> Package {
        Package {
            name: "@made/agent".into(),
            version: "1.2.3".into(),
            launch: Default::default(),
            library: false,
        }
    }

    fn linux() -> Computer {
        Computer {
            os: "linux".into(),
            cpu: "x64".into(),
            libc: Some("glibc".into()),
        }
    }

    fn sum() -> String {
        format!("sha512-{}", STANDARD.encode([7; SHA512]))
    }

    /// As npm 11 writes it, with `change` in what the agent needs.
    fn lock(change: Value) -> String {
        let mut dep = json!({"version": "1.0.1", "integrity": sum(),
            "resolved": "https://registry.npmjs.org/dep/-/dep-1.0.1.tgz"});
        for (key, value) in change.as_object().unwrap() {
            dep[key] = value.clone();
        }
        json!({"lockfileVersion": 3, "packages": {
            "": {"dependencies": {"@made/agent": "1.2.3"}},
            "node_modules/@made/agent": {"version": "1.2.3", "integrity": sum(),
                "resolved": "https://registry.npmjs.org/@made/agent/-/agent-1.2.3.tgz",
                "bin": {"made": "index.js"}, "dependencies": {"dep": "^1.0.0"}},
            "node_modules/@made/agent/node_modules/dep": dep,
        }})
        .to_string()
    }

    /// npm leaves it out when it can't get it, but not that it is asked for.
    #[test]
    fn an_optional_package_npm_could_not_get_is_named() {
        let asks = |more: Value| {
            let mut dep = json!({"optionalDependencies": {"dep-linux": "1", "dep-mac": "1"}});
            for (key, value) in more.as_object().unwrap() {
                dep[key] = value.clone();
            }
            read(&lock(dep), &package(), &linux()).unwrap().missing
        };
        let both = BTreeSet::from(["dep-linux".to_string(), "dep-mac".to_string()]);
        assert_eq!(asks(json!({})), both);
        // Packed into another package, without them.
        assert!(asks(json!({"inBundle": true})).is_empty());
    }

    #[test]
    fn it_says_what_comes_along() {
        let brings = read(
            &lock(json!({"hasInstallScript": true})),
            &package(),
            &linux(),
        )
        .unwrap();
        let expected = Brings {
            address: "https://registry.npmjs.org/@made/agent/-/agent-1.2.3.tgz".into(),
            command: Some("node_modules/@made/agent/index.js".into()),
            comes: vec![
                "node_modules/@made/agent".into(),
                "node_modules/@made/agent/node_modules/dep".into(),
            ],
            manifests: vec![
                "node_modules/@made/agent".into(),
                "node_modules/@made/agent/node_modules/dep".into(),
            ],
            bin: BTreeMap::from([("made".into(), "index.js".into())]),
            scripts: BTreeSet::from(["node_modules/@made/agent/node_modules/dep".into()]),
            missing: BTreeSet::new(),
        };
        assert_eq!(brings, expected);
        // Inside the agent's own package, whose checksum covers it.
        let inside = json!({"inBundle": true, "resolved": null, "integrity": null});
        let brings = read(&lock(inside), &package(), &linux()).unwrap();
        assert_eq!(brings.comes, ["node_modules/@made/agent"]);
    }

    #[test]
    fn what_is_for_other_computers_does_not_come() {
        let package_of = |name: &str, more: Value| {
            let mut entry = json!({"version": "1.0.0", "integrity": sum(),
                "resolved": format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz")});
            entry
                .as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            entry
        };
        let own = json!({"version": "1.2.3", "bin": {"agent": "./dist/a.js"},
            "dependencies": {"dep": "1"},
            "optionalDependencies": {"mac": "1", "musl": "1", "not-arm": "1", "needs-mac": "1"}});
        let lock = |own: &Value| {
            json!({"lockfileVersion": 3, "packages": {
                "": {"dependencies": {"@made/agent": "1.2.3"}},
                "node_modules/@made/agent": package_of("agent", own.clone()),
                "node_modules/dep": package_of("dep", json!({"peerDependencies": {"peer": "1", "absent": "1"}})),
                "node_modules/peer": package_of("peer", json!({})),
                "node_modules/mac": package_of("mac",
                    json!({"os": ["darwin"], "hasInstallScript": true, "dependencies": {"only-mac": "1"}})),
                "node_modules/only-mac": package_of("only-mac", json!({})),
                "node_modules/musl": package_of("musl", json!({"os": "linux", "libc": ["musl"]})),
                "node_modules/not-arm": package_of("not-arm", json!({"cpu": ["!arm64"]})),
                "node_modules/needs-mac": package_of("needs-mac", json!({"dependencies": {"mac": "1"}})),
            }})
            .to_string()
        };
        let brings = read(&lock(&own), &package(), &linux()).unwrap();
        assert_eq!(
            brings.command.as_deref(),
            Some("node_modules/@made/agent/dist/a.js")
        );
        let came: Vec<&str> = brings.comes.iter().map(|at| &at[FOLDER.len()..]).collect();
        assert_eq!(came, ["@made/agent", "dep", "not-arm", "peer"]);
        assert_eq!(brings.scripts.len(), 0);
        let mac = Computer {
            os: "darwin".into(),
            cpu: "arm64".into(),
            libc: None,
        };
        let brings = read(&lock(&own), &package(), &mac).unwrap();
        let came: Vec<&str> = brings.comes.iter().map(|at| &at[FOLDER.len()..]).collect();
        assert_eq!(
            came,
            ["@made/agent", "dep", "mac", "needs-mac", "only-mac", "peer"]
        );
        assert_eq!(brings.scripts.len(), 1);
        // The agent itself is for another one.
        let mut own = own;
        own["os"] = json!(["win32"]);
        let refused = read(&lock(&own), &package(), &mac).unwrap_err();
        assert!(
            refused.contains("no version for this computer"),
            "{refused}"
        );
    }

    #[test]
    fn a_package_from_elsewhere_or_without_a_checksum_refuses() {
        let twice = format!("{} {}", sum(), sum());
        for (change, why) in [
            (json!({"resolved": "https://example.com/dep.tgz"}), "npm's"),
            (
                json!({"resolved": "http://registry.npmjs.org/dep.tgz"}),
                "npm's",
            ),
            (
                json!({"resolved": "https://registry.npmjs.org.example.com/dep.tgz"}),
                "npm's",
            ),
            (
                json!({"resolved": "git+ssh://git@example.com/dep.git#1"}),
                "npm's",
            ),
            // One inside another package can't also come from somewhere.
            (
                json!({"inBundle": true, "resolved": "https://example.com/dep.tgz"}),
                "npm's",
            ),
            (json!({"resolved": null}), "npm's"),
            (json!({"link": true, "resolved": "../dep"}), "folder"),
            (json!({"integrity": null}), "checksum"),
            (json!({"integrity": "sha512-AAAA"}), "checksum"),
            (
                json!({"integrity": "sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="}),
                "checksum",
            ),
            (json!({"integrity": twice}), "checksum"),
            (json!({"name": "@some/codex-acp"}), "Codex's adapter"),
        ] {
            let refused = read(&lock(change.clone()), &package(), &linux()).unwrap_err();
            assert!(refused.contains(why), "{change}: {refused}");
        }
        let outside = lock(json!({})).replace("node_modules/@made/agent/node_modules/dep", "../x");
        let refused = read(&outside, &package(), &linux()).unwrap_err();
        assert!(refused.contains("folder"), "{refused}");
    }

    #[test]
    fn a_library_has_nothing_to_start() {
        let agent = package();
        let text = lock(json!({})).replace("\"bin\"", "\"none\"");
        let refused = read(&text, &agent, &linux()).unwrap_err();
        assert!(refused.contains("what to start"), "{refused}");
        let library = Package {
            library: true,
            ..agent
        };
        // Nor is a program it does have.
        for text in [text, lock(json!({}))] {
            let brings = read(&text, &library, &linux()).unwrap();
            assert_eq!((brings.command, brings.comes.len()), (None, 2));
        }
    }

    #[test]
    fn it_starts_what_npx_would() {
        let started = |bin: Value| {
            let own: Entry = serde_json::from_value(json!({"bin": bin})).unwrap();
            program(&own, "@made/agent")
        };
        let some = |name: &str| Some(name.to_string());
        assert_eq!(started(json!({"any": "a.js"})), some("a.js"));
        assert_eq!(
            started(json!({"any": "a.js", "agent": "b.js"})),
            some("b.js")
        );
        assert_eq!(started(json!({"x": "a.js", "y": "a.js"})), some("a.js"));
        assert_eq!(started(json!({"x": "a.js", "y": "b.js"})), None);
        assert_eq!(started(json!({})), None);
        assert_eq!(started(json!({"x": "../a.js"})), None);
        assert_eq!(started(json!({"x": "/bin/sh"})), None);
    }

    #[test]
    fn another_version_and_an_old_npm_refuse() {
        let mut other = package();
        other.version = "1.2.4".into();
        assert!(read(&lock(json!({})), &other, &linux()).is_err());
        let old = json!({"lockfileVersion": 1, "dependencies": {}}).to_string();
        let refused = read(&old, &package(), &linux()).unwrap_err();
        assert!(refused.contains("too old"), "{refused}");
        assert!(read("npm error", &package(), &linux()).is_err());
    }
}
