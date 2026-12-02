//! The worker's settings: the YAML seed the engine passes with `--config`
//! (the worker's `config:` block). No configuration worker in v1.
//!
//! ```yaml
//! observed_interval_ms: 1000
//! idle_interval_ms: 10000
//! net:     { include: [], exclude: [] }   # globs over interface names
//! disks:   { include: [], exclude: [] }   # globs over block device names
//! volumes: { exclude: [] }                # globs over mount points
//! ```

use serde::Deserialize;

/// The sampling cadence while `system::on-sample` has an observer.
pub const DEFAULT_OBSERVED_MS: u64 = 1_000;
/// The sampling cadence while nothing observes it.
pub const DEFAULT_IDLE_MS: u64 = 10_000;

const MIN_INTERVAL_MS: u64 = 100;
const MAX_INTERVAL_MS: u64 = 600_000;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub observed_interval_ms: u64,
    pub idle_interval_ms: u64,
    pub net: Select,
    pub disks: Select,
    pub volumes: Exclude,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            observed_interval_ms: DEFAULT_OBSERVED_MS,
            idle_interval_ms: DEFAULT_IDLE_MS,
            net: Select::default(),
            disks: Select::default(),
            volumes: Exclude::default(),
        }
    }
}

/// Which devices count. Empty `include`: the physical ones. Otherwise every
/// device whose name matches one of its globs, physical or not. `exclude`
/// then removes what matches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Select {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

impl Select {
    /// Whether the device `name` counts, `physical` or not.
    pub fn admits(&self, name: &str, physical: bool) -> bool {
        let included = if self.include.is_empty() {
            physical
        } else {
            self.include.iter().any(|g| glob(g, name))
        };
        included && !self.exclude.iter().any(|g| glob(g, name))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Exclude {
    pub exclude: Vec<String>,
}

impl Exclude {
    pub fn admits(&self, name: &str) -> bool {
        !self.exclude.iter().any(|g| glob(g, name))
    }
}

impl Config {
    /// The intervals kept in range: each at least 100 ms and at most 10
    /// minutes, and the idle one never shorter than the observed one.
    pub fn normalized(mut self) -> Self {
        self.observed_interval_ms = self
            .observed_interval_ms
            .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
        self.idle_interval_ms = self
            .idle_interval_ms
            .clamp(self.observed_interval_ms, MAX_INTERVAL_MS);
        self
    }

    pub fn from_yaml(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let config: Self = serde_yaml_ng::from_str(text).map_err(|e| e.to_string())?;
        Ok(config.normalized())
    }

    /// The seed at `path`, or the defaults (with a warning) when it cannot
    /// be read or parsed: a monitor with a bad seed still monitors.
    pub fn load(path: &str) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                tracing::warn!(path, %error, "unreadable config; using the defaults");
                return Self::default();
            }
        };
        Self::from_yaml(&text).unwrap_or_else(|error| {
            tracing::warn!(path, %error, "invalid config; using the defaults");
            Self::default()
        })
    }
}

/// Shell-style wildcard match over the whole name: `*` is any run of
/// characters, `?` one character, anything else itself.
pub fn glob(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.as_bytes(), name.as_bytes());
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_whole_names() {
        assert!(glob("veth*", "veth12ab"));
        assert!(glob("*", ""));
        assert!(!glob("en?s0", "enp8s0"));
        assert!(glob("en??s0", "enp8s0"));
        assert!(glob("enp?s0", "enp8s0"));
        assert!(glob("br-*", "br-0a1b"));
        assert!(!glob("br-*", "xbr-0a1b"));
        assert!(glob("*0", "tailscale0"));
        assert!(glob("/run/media/*", "/run/media/user/usb"));
        assert!(!glob("eth0", "eth01"));
        assert!(glob("a*b*c", "aXXbYYc"));
        assert!(!glob("a*b*c", "aXXbYY"));
    }

    #[test]
    fn select_defaults_to_the_physical_devices() {
        let select = Select::default();
        assert!(select.admits("enp8s0", true));
        assert!(!select.admits("docker0", false));
        let select = Select {
            include: vec!["tailscale0".into(), "en*".into()],
            exclude: vec!["enx*".into()],
        };
        assert!(select.admits("tailscale0", false));
        assert!(select.admits("enp8s0", true));
        assert!(!select.admits("enx00e04c", true));
        assert!(!select.admits("wlp9s0", true), "include lists what counts");
    }

    #[test]
    fn the_seed_parses_and_is_kept_in_range() {
        let config = Config::from_yaml(
            "observed_interval_ms: 50\nidle_interval_ms: 20\nnet: { exclude: [wl*] }\n",
        )
        .unwrap();
        assert_eq!(config.observed_interval_ms, 100);
        assert_eq!(config.idle_interval_ms, 100);
        assert_eq!(config.net.exclude, vec!["wl*".to_string()]);
        assert_eq!(Config::from_yaml("").unwrap(), Config::default());
        assert_eq!(Config::from_yaml("{}").unwrap(), Config::default());
        assert!(Config::from_yaml("interval: 5").is_err(), "unknown keys");
        let shipped = include_str!("../config.yaml");
        assert_eq!(Config::from_yaml(shipped).unwrap(), Config::default());
    }
}
