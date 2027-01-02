//! An Expo source in the settings.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::check_id;
use crate::leases::Limits;
use crate::secrets::reference;

/// An Expo account whose cloud simulators a person may start here. They cost
/// that account money for as long as they run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpoConfig {
    /// Lowercase letters, digits and `-`: part of every device's id.
    pub id: String,
    /// What the page calls it.
    #[serde(default)]
    pub name: String,
    /// Where its access token is: `secret://NAME`, a value in the `secrets`
    /// worker that `devices` may read. Never the token itself.
    #[serde(default)]
    pub token: String,
    /// The Expo project the simulators run under, by its id: its account pays.
    /// `devices::expo::account` lists them.
    #[serde(default)]
    pub project: String,
    /// Simulators this server has there at once.
    #[serde(default = "expo_at_once")]
    #[schemars(range(min = 1, max = 20))]
    pub max_devices: u32,
    /// Minutes one runs at most; then Expo ends it.
    #[serde(default = "expo_longest")]
    #[schemars(range(min = 1, max = 115))]
    pub max_minutes: u32,
    /// Minutes without use after which Expo ends it. Less than `max_minutes`.
    #[serde(default = "expo_idle")]
    #[schemars(range(min = 1, max = 60))]
    pub idle_minutes: u32,
    /// US cents Expo charges for each minute: 10 with the plans Starter and
    /// Production. People are told this price, and nothing else is done with it.
    #[serde(default = "expo_price")]
    #[schemars(range(min = 1, max = 1000))]
    pub cents_per_minute: u32,
    /// US cents this source may cost in 24 hours, whoever starts something there,
    /// a person included. Each one counts with all it can cost until it is over.
    #[serde(default = "expo_a_day")]
    #[schemars(range(min = 1, max = 100_000))]
    pub max_cents_per_day: u32,
}

fn expo_at_once() -> u32 {
    2
}

fn expo_longest() -> u32 {
    30
}

fn expo_idle() -> u32 {
    10
}

fn expo_price() -> u32 {
    10
}

fn expo_a_day() -> u32 {
    600
}

pub(crate) fn dollars(cents: u32) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

impl ExpoConfig {
    /// What one costs at most, as the person who is asked reads it.
    pub fn cost(&self) -> String {
        format!(
            "about {} per minute, at most {} ({} minutes), charged to the Expo account behind “{}” \
             (project {}). This has to be answered in iii's console: a yes in the iii app starts \
             nothing",
            dollars(self.cents_per_minute),
            self.cost_of(self.max_minutes),
            self.max_minutes,
            self.called(),
            self.project.trim()
        )
    }

    /// What a person agrees to for later ones, too: the price, and who pays.
    pub fn terms(&self) -> String {
        let (project, token) = (self.project.trim(), self.token.trim());
        format!("{} {project} {token}", self.cents_per_minute)
    }

    /// What so many minutes cost.
    pub fn cost_of(&self, minutes: u32) -> String {
        dollars(self.cents_per_minute.saturating_mul(minutes))
    }

    pub fn limits(&self) -> Limits {
        Limits {
            at_once: self.max_devices.clamp(1, 20) as usize,
            longest: Duration::from_secs(u64::from(self.max_minutes.clamp(1, 115)) * 60),
        }
    }

    /// Its name for one line, in the list at Expo too.
    pub fn called(&self) -> String {
        let name = self.name.trim();
        let name = if name.is_empty() { &self.id } else { name };
        let name = name.chars().map(|c| if c.is_control() { ' ' } else { c });
        name.take(60).collect()
    }

    /// Why it can't be used, if so. Limits aren't bent into range: they are
    /// money.
    pub(super) fn check(&self) -> Result<(), String> {
        check_id(&self.id)?;
        // Says nothing of what stands there: it may be the token.
        if reference(&self.token).is_none() {
            return Err(
                "its access token belongs in the secrets worker; give the token's name here, \
                        such as secret://DEVICES_EXPO_TOKEN"
                    .into(),
            );
        }
        if !(1..=20).contains(&self.max_devices) {
            return Err("max_devices has to be 1 to 20".into());
        }
        if !(1..=115).contains(&self.max_minutes) {
            return Err("max_minutes has to be 1 to 115".into());
        }
        if !(1..=60).contains(&self.idle_minutes) || self.idle_minutes >= self.max_minutes {
            return Err("idle_minutes has to be 1 to 60, and less than max_minutes".into());
        }
        if !(1..=1000).contains(&self.cents_per_minute) {
            return Err("cents_per_minute has to be 1 to 1000".into());
        }
        let one = self.cents_per_minute * self.max_minutes;
        if !(one..=100_000).contains(&self.max_cents_per_day) {
            return Err(format!(
                "max_cents_per_day has to be {one} to 100000: one costs up to {}",
                dollars(one)
            ));
        }
        let project = self.project.trim();
        let of_ids = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
        if project.is_empty() {
            return Err("it needs the Expo project its simulators run under".into());
        }
        if project.len() > 100 || !project.bytes().all(of_ids) {
            return Err("its project has to be the project's id, not its name".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::config::WorkerConfig;

    fn pool() -> Value {
        json!({ "id": "mac-mini", "url": "https://simlock.example.com", "token": "secret://DEVICES_POOL_MAC_MINI" })
    }

    fn expo() -> Value {
        json!({
            "id": "expo", "name": "Expo", "token": "secret://DEVICES_EXPO",
            "project": "d763fcb8-d37c-41ea-a773-b54a0ab4a454"
        })
    }

    #[test]
    fn an_expo_source_has_small_limits_unless_told_otherwise() {
        let config = WorkerConfig::from_json(&json!({ "expo": [expo()] })).unwrap();
        let (source, fine) = config.sources().remove(0);
        assert_eq!(fine, Ok(()));
        assert!(source.costs());
        let limits = source.limits();
        assert_eq!((limits.at_once, limits.longest.as_secs()), (2, 1_800));
        assert_eq!(config.expo[0].idle_minutes, 10);
        assert_eq!(WorkerConfig::from_json(&config.to_json()).unwrap(), config);
        assert_eq!(source.secret().unwrap().1, "https://api.expo.dev/graphql");
    }

    #[test]
    fn an_expo_source_that_is_not_right_is_not_used() {
        for (key, value) in [
            ("id", json!("Expo")),
            // As the pool beside it.
            ("id", json!("mac-mini")),
            ("token", json!("")),
            ("token", json!("expo_plain")),
            ("token", json!("env://EXPO_TOKEN")),
            ("token", json!("secret://DEVICES_POOL_MAC_MINI")),
            ("project", json!("")),
            ("project", json!("@me/app")),
            ("max_devices", json!(0)),
            ("max_devices", json!(21)),
            ("max_minutes", json!(116)),
            ("idle_minutes", json!(0)),
            ("idle_minutes", json!(30)),
        ] {
            let mut bad = expo();
            bad[key] = value.clone();
            let config = json!({ "pools": [pool()], "expo": [bad] });
            let config = WorkerConfig::from_json(&config).unwrap();
            let why = config.sources().remove(1).1.unwrap_err();
            assert!(!why.contains("expo_plain"), "{why}");
        }
        let mut open = expo();
        open["project"] = "".into();
        let config = WorkerConfig::from_json(&json!({ "expo": [open] })).unwrap();
        assert_eq!(config.without_projects().sources()[0].1, Ok(()));
        let mut typo = expo();
        typo["idle"] = 5.into();
        assert!(WorkerConfig::from_json(&json!({ "expo": [typo] })).is_err());
    }
}
