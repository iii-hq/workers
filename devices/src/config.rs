//! Config for the `devices` worker, held as a hot-swappable snapshot. A source's
//! token is never in it, only the name it has in the `secrets` worker, and no
//! password of a machine: it is reached with this server's SSH keys.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::expo::Near;
use crate::expo_api::ADDRESS;
use crate::leases::Limits;
use crate::machine::{Machine, Pace};
use crate::pool::{Pool, address};
use crate::secrets::reference;
use crate::source::{PlatformThere, Source, Token};

mod expo;

pub use expo::ExpoConfig;
pub(crate) use expo::dollars;

pub type SharedConfig = Arc<ArcSwap<WorkerConfig>>;

/// A Simlock pool whose devices this server may lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PoolConfig {
    /// Lowercase letters, digits and `-`: part of every device's id.
    pub id: String,
    /// What the page calls it.
    #[serde(default)]
    pub name: String,
    /// The gateway's or worker's address: HTTPS, or this same machine.
    #[serde(default)]
    pub url: String,
    /// Where its agent token is: `secret://NAME`, a value in the `secrets`
    /// worker that `devices` may read. Never the token itself.
    #[serde(default)]
    pub token: String,
    /// Devices this server holds there at once. The pool has a limit of its own,
    /// `lease.maxPerRequester`, which is 1 unless it was raised.
    #[serde(default = "at_once")]
    #[schemars(range(min = 1, max = 20))]
    pub max_devices: u32,
    /// Minutes a device stays open at most; then it goes back.
    #[serde(default = "longest")]
    #[schemars(range(min = 5, max = 240))]
    pub max_minutes: u32,
}

/// A Mac or a Linux computer whose simulators and emulators this server may use
/// over SSH.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineConfig {
    /// Lowercase letters, digits and `-`: part of every device's id. No other
    /// source has the same.
    pub id: String,
    /// What the page calls it.
    #[serde(default)]
    pub name: String,
    /// An alias from this server's SSH settings, or `user@host`. This server's
    /// own keys are used, and no password is ever asked for.
    #[serde(default)]
    pub target: String,
    /// A key file on this server, if its SSH settings don't name one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    /// The SSH port, if it isn't the one of the SSH settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub port: Option<u16>,
    /// Devices this server has open there at once.
    #[serde(default = "two")]
    #[schemars(range(min = 1, max = 20))]
    pub max_devices: u32,
}

fn at_once() -> u32 {
    1
}

fn two() -> u32 {
    2
}

fn longest() -> u32 {
    120
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct WorkerConfig {
    pub pools: Vec<PoolConfig>,
    pub machines: Vec<MachineConfig>,
    pub expo: Vec<ExpoConfig>,
}

/// Where the worker notes which chat has which device, and which address each
/// token belongs to.
pub fn data_root() -> PathBuf {
    iii_worker_paths::resolve_path("data/devices")
}

/// What the settings say of one source, of whichever kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settings {
    Pool(PoolConfig),
    Machine(MachineConfig),
    Expo(ExpoConfig),
}

impl Settings {
    pub fn id(&self) -> &str {
        match self {
            Self::Pool(pool) => &pool.id,
            Self::Machine(machine) => &machine.id,
            Self::Expo(expo) => &expo.id,
        }
    }

    /// What the page calls it.
    pub fn name(&self) -> &str {
        match self {
            Self::Pool(pool) => &pool.name,
            Self::Machine(machine) => &machine.name,
            Self::Expo(expo) => &expo.name,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Pool(_) => "simlock",
            Self::Machine(_) => "ssh",
            Self::Expo(_) => "expo",
        }
    }

    /// Whether opening a device there costs money.
    pub fn costs(&self) -> bool {
        match self {
            Self::Pool(_) | Self::Machine(_) => false,
            Self::Expo(_) => true,
        }
    }

    /// US cents a device there costs for each minute, where it costs money.
    pub fn cents_per_minute(&self) -> Option<u32> {
        match self {
            Self::Pool(_) | Self::Machine(_) => None,
            Self::Expo(expo) => Some(expo.cents_per_minute),
        }
    }

    /// Minutes a device stays open at most, where there is such a limit.
    pub fn max_minutes(&self) -> Option<u32> {
        match self {
            Self::Pool(pool) => Some(pool.max_minutes),
            Self::Machine(_) => None,
            Self::Expo(expo) => Some(expo.max_minutes),
        }
    }

    pub fn limits(&self) -> Limits {
        match self {
            Self::Pool(pool) => pool.limits(),
            Self::Machine(machine) => machine.limits(),
            Self::Expo(expo) => expo.limits(),
        }
    }

    /// Whether a device opened under `other` can still be reached with this.
    pub fn same_place(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Pool(pool), Self::Pool(other)) => pool.same_place(other),
            (Self::Machine(machine), Self::Machine(other)) => machine.same_place(other),
            // What a session is started with is in there, too.
            (Self::Expo(expo), Self::Expo(other)) => expo == other,
            _ => false,
        }
    }

    /// Where its token is, in the one spelling it is noted under, and the only
    /// address that token may go to. `None` for a source that has no token.
    pub fn secret(&self) -> Option<(String, &str)> {
        match self {
            Self::Pool(pool) => Some((reference(&pool.token).unwrap_or_default(), &pool.url)),
            Self::Machine(_) => None,
            Self::Expo(expo) => Some((reference(&expo.token).unwrap_or_default(), ADDRESS)),
        }
    }

    /// Reach it, and make sure that it is what it should be.
    pub async fn connect(&self, token: Option<Token>, near: &Near) -> Result<Source, String> {
        match self {
            Self::Pool(config) => {
                let token = token.ok_or("a pool needs a token")?;
                let pool = Pool::new(&config.name, &config.url, token)?;
                pool.check_token().await.map_err(|e| e.to_string())?;
                Ok(Source::Pool(pool))
            }
            // It is connected when somebody needs it.
            Self::Machine(config) => {
                let notes = data_root().join("machines");
                let machine = Machine::new(config, &notes, "ssh", Pace::default())?;
                Ok(Source::Machine(machine))
            }
            Self::Expo(config) => {
                let token = token.ok_or("an Expo source needs an access token")?;
                near.source(config, token).map(Source::Expo)
            }
        }
    }
}

/// It is part of every device's id, before a slash.
fn check_id(id: &str) -> Result<(), String> {
    let fine = !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if fine {
        Ok(())
    } else {
        Err("its id has to be lowercase letters, digits and '-' only".into())
    }
}

/// What a machine that isn't saved yet has, or why it can't be reached. Puts
/// nothing on it, and forgets it again.
pub async fn try_machine(config: &MachineConfig) -> Result<Vec<PlatformThere>, String> {
    config.check()?;
    let nobody = format!("tried-{}-{:p}", std::process::id(), config);
    let notes = data_root().join(nobody);
    let machine = Machine::new(config, &notes, "ssh", Pace::default());
    let found = match machine {
        Ok(machine) => machine.check().await.map_err(|e| e.to_string()),
        Err(why) => Err(why),
    };
    let _ = std::fs::remove_dir_all(&notes);
    found
}

impl MachineConfig {
    pub fn limits(&self) -> Limits {
        Limits {
            at_once: self.max_devices.clamp(1, 20) as usize,
            // Somebody's own devices are open for as long as they are used.
            longest: Duration::MAX,
        }
    }

    /// Its name may change: then it is the same machine.
    pub fn same_place(&self, other: &Self) -> bool {
        (&self.target, self.port, &self.identity_file)
            == (&other.target, other.port, &other.identity_file)
    }

    /// Why it can't be used, if so.
    fn check(&self) -> Result<(), String> {
        check_id(&self.id)?;
        // `ssh` would take one for an option, and the other for two words.
        let odd = |text: &str| {
            text.is_empty() || text.starts_with('-') || text.chars().any(char::is_control)
        };
        if odd(&self.target) || self.target.contains(char::is_whitespace) {
            return Err(
                "its address has to be an SSH alias or user@host, without a space and not \
                 beginning with '-'"
                    .into(),
            );
        }
        if self.identity_file.as_deref().is_some_and(odd) {
            return Err("its key file has to be the path of a file on this server".into());
        }
        if self.port == Some(0) {
            return Err("its port has to be between 1 and 65535".into());
        }
        Ok(())
    }
}

impl PoolConfig {
    pub fn limits(&self) -> Limits {
        Limits {
            at_once: self.max_devices.clamp(1, 20) as usize,
            longest: Duration::from_secs(u64::from(self.max_minutes.clamp(5, 240)) * 60),
        }
    }

    /// Whether a device leased under `other` can still be reached with this.
    pub fn same_place(&self, other: &Self) -> bool {
        (&self.name, &self.url, &self.token) == (&other.name, &other.url, &other.token)
    }

    /// Why it can't be used, if so.
    fn check(&self) -> Result<(), String> {
        check_id(&self.id)?;
        address(&self.url)?;
        // Says nothing of what stands there: it may be the token.
        if reference(&self.token).is_none() {
            return Err(
                "its token belongs in the secrets worker; give the token's name here, \
                        such as secret://DEVICES_POOL_TOKEN"
                    .into(),
            );
        }
        Ok(())
    }
}

impl WorkerConfig {
    pub fn json_schema() -> serde_json::Value {
        let mut schema = serde_json::to_value(schemars::schema_for!(WorkerConfig))
            .expect("WorkerConfig schema serializes");
        schema["example"] = WorkerConfig::default().to_json();
        schema
    }

    /// Missing keys fall back to defaults; unknown keys are refused. A pool that
    /// can't be used is no reason to lose sight of the others: see
    /// [`Self::pools`].
    pub fn from_json(v: &serde_json::Value) -> Result<WorkerConfig, String> {
        serde_json::from_value(v.clone()).map_err(|e| format!("invalid devices config: {e}"))
    }

    /// Each pool, and why it can't be used, if so.
    pub fn pools(&self) -> Vec<(&PoolConfig, Result<(), String>)> {
        let mut ids = HashSet::new();
        self.pools
            .iter()
            .map(|pool| {
                let twice = !ids.insert(&pool.id);
                // A token belongs to one address. A pool that isn't filled in yet
                // has none, so it takes nothing from the others.
                let shared = || {
                    self.pools.iter().any(|other| {
                        reference(&other.token) == reference(&pool.token)
                            && other.url.trim_end_matches('/') != pool.url.trim_end_matches('/')
                            && other.check().is_ok()
                    })
                };
                let fine = if twice {
                    Err("another pool has the same id".to_string())
                } else {
                    pool.check().and_then(|()| {
                        if shared() {
                            Err("another pool has the same token at another address".to_string())
                        } else {
                            Ok(())
                        }
                    })
                };
                (pool, fine)
            })
            .collect()
    }

    /// Every source, and why it can't be used, if so.
    pub fn sources(&self) -> Vec<(Settings, Result<(), String>)> {
        let pools = self.pools().into_iter();
        let pools = pools.map(|(pool, fine)| (Settings::Pool(pool.clone()), fine));
        let machines = self.machines.iter().enumerate().map(|(at, machine)| {
            let same = |other: &&MachineConfig| {
                (&other.target, other.port) == (&machine.target, machine.port)
            };
            let fine = machine
                .check()
                .and_then(|()| match self.machines[..at].iter().find(same) {
                    Some(other) => Err(format!("'{}' is the same machine", other.name)),
                    None => Ok(()),
                });
            (Settings::Machine(machine.clone()), fine)
        });
        let expo = self.expo.iter();
        let expo = expo.map(|expo| (Settings::Expo(expo.clone()), expo.check()));
        let all: Vec<_> = pools.chain(machines).chain(expo).collect();
        let checked = all.iter().enumerate().map(|(at, (source, fine))| {
            let fine = fine.clone().and_then(|()| {
                if all[..at].iter().any(|(other, _)| other.id() == source.id()) {
                    return Err("another source has the same id".to_string());
                }
                let shared = |(other, fine): &(Settings, Result<(), String>)| {
                    fine.is_ok()
                        && source.secret().is_some()
                        && other.kind() != source.kind()
                        && other.secret().map(|s| s.0) == source.secret().map(|s| s.0)
                };
                if all.iter().any(shared) {
                    return Err("another kind of source has the same token".to_string());
                }
                Ok(())
            });
            (source.clone(), fine)
        });
        checked.collect()
    }

    /// The same, as if every Expo source had its project: to choose one, its
    /// account has to be asked first.
    pub fn without_projects(&self) -> Self {
        let mut config = self.clone();
        for expo in &mut config.expo {
            expo.project = "none-yet".into();
        }
        config
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    pub fn into_shared(self) -> SharedConfig {
        Arc::new(ArcSwap::from_pointee(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn pool() -> Value {
        json!({
            "id": "mac-mini", "name": "Mac mini", "url": "https://simlock.example.com",
            "token": "secret://DEVICES_POOL_MAC_MINI"
        })
    }

    #[test]
    fn a_pool_needs_its_name_address_and_where_the_token_is() {
        let config = WorkerConfig::from_json(&json!({ "pools": [pool()] })).unwrap();
        let limits = config.pools[0].limits();
        assert_eq!((limits.at_once, limits.longest.as_secs()), (1, 7_200));
        assert_eq!(config.pools()[0].1, Ok(()));
        assert_eq!(WorkerConfig::from_json(&config.to_json()).unwrap(), config);
        assert!(WorkerConfig::default().pools.is_empty());
    }

    #[test]
    fn a_machine_that_ssh_could_misread_is_not_used_and_the_others_are() {
        let machine = json!({ "id": "studio", "name": "Studio", "target": "me@studio.local" });
        let config = |more: Value| {
            let machines = [&machine, &more];
            let config = json!({ "pools": [pool()], "machines": machines });
            WorkerConfig::from_json(&config).unwrap()
        };
        let mut second = machine.clone();
        second["id"] = "second".into();
        second["target"] = "second".into();
        let fine = config(second.clone());
        assert_eq!(WorkerConfig::from_json(&fine.to_json()).unwrap(), fine);
        assert!(fine.sources().iter().all(|(_, fine)| fine.is_ok()));
        assert_eq!(fine.sources()[1].0.limits().at_once, 2);
        for (key, value) in [
            ("id", json!("The studio")),
            // Taken by the machine before it, or by the pool.
            ("id", json!("studio")),
            ("id", json!("mac-mini")),
            ("target", json!("")),
            ("target", json!("-oProxyCommand=reboot")),
            ("target", json!("me@studio reboot")),
            ("target", json!("me@studio.local")),
            ("identity_file", json!("-F/tmp/x")),
            ("port", json!(0)),
        ] {
            let mut bad = second.clone();
            bad[key] = value.clone();
            let sources = config(bad).sources();
            assert_eq!((&sources[0].1, &sources[1].1), (&Ok(()), &Ok(())));
            assert!(sources[2].1.is_err(), "{key}: {value}");
        }
        second["password"] = "x".into();
        let typo = json!({ "machines": [second] });
        assert!(WorkerConfig::from_json(&typo).is_err());
    }

    #[test]
    fn a_pool_that_would_not_work_or_not_be_safe_is_not_used_and_the_others_are() {
        for (key, value) in [
            ("id", "Mac mini"),
            ("id", ""),
            ("id", "a/b"),
            ("url", ""),
            ("url", "http://simlock.example.com"),
            ("token", ""),
            ("token", "slk_plain"),
            ("token", "env://DEVICES_POOL_TOKEN"),
            // The same id as the one before it.
            ("name", "Second"),
        ] {
            let mut bad = pool();
            bad[key] = value.into();
            let config = WorkerConfig::from_json(&json!({ "pools": [pool(), bad] })).unwrap();
            let pools = config.pools();
            assert_eq!(pools[0].1, Ok(()));
            let why = pools[1].1.clone().unwrap_err();
            assert!(!why.contains("slk_plain"), "{why}");
        }
        let mut other = pool();
        other["id"] = "other".into();
        other["token"] = "SECRET://DEVICES_POOL_MAC_MINI".into();
        other["url"] = "https://other.example.com".into();
        let config = WorkerConfig::from_json(&json!({ "pools": [other, pool()] })).unwrap();
        for (pool, fine) in config.pools() {
            assert!(fine.unwrap_err().contains("same token"), "{}", pool.id);
        }
        let mut typo = pool();
        typo["tokn"] = "x".into();
        assert!(WorkerConfig::from_json(&json!({ "pools": [typo] })).is_err());
    }
}
