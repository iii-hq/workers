//! The settings: the sites, each with the account that is used there.
use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_path_to_error::Segment;

use crate::error::{Failure, codes};

pub const CONFIG_ID: &str = "atlassian";
pub const CONFIG_NAME: &str = "Atlassian";
pub const CONFIG_DESCRIPTION: &str =
    "The Atlassian sites agents may use, each with an email address and an API token.";

/// The only domain a site's token goes to, besides Atlassian's gateway.
const DOMAIN: &str = ".atlassian.net";

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AtlassianConfig {
    /// The sites, by names of your own.
    pub sites: BTreeMap<String, SiteConfig>,
    /// The site a call uses when it names none. Not needed with a single one.
    pub default_site: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SiteConfig {
    /// The site's address, e.g. `example.atlassian.net`.
    pub address: String,
    /// The email address of the account the token belongs to.
    pub email: String,
    /// The account's API token, as `secret://NAME`. Never the token itself.
    pub token: String,
}

impl AtlassianConfig {
    pub fn schema() -> Value {
        serde_json::to_value(schemars::schema_for!(Self)).expect("the schema serializes")
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("the settings serialize")
    }
}

/// A site whose settings hold. No `Debug`: it has the email address.
#[derive(PartialEq)]
pub struct Site {
    pub name: String,
    /// `<one label>.atlassian.net`, in lower case.
    pub host: String,
    pub email: String,
    /// A reference, never a value.
    pub token: String,
}

#[derive(Default)]
pub struct Settings {
    pub sites: BTreeMap<String, Arc<Site>>,
    pub default_site: Option<String>,
}

impl Settings {
    /// Says what is wrong without quoting a value.
    pub fn parse(value: &Value) -> Result<Self, String> {
        let config: AtlassianConfig = serde_path_to_error::deserialize(value).map_err(|error| {
            match place(error.path()).as_str() {
                "" => "the settings don't match their schema".to_owned(),
                path => format!("{path} doesn't match the settings' schema"),
            }
        })?;
        let mut sites = BTreeMap::new();
        for (name, site) in config.sites {
            if !is_name(&name) {
                return Err(
                    "a site's name in `sites` is 1 to 64 letters, digits, `-` and `_`".to_owned(),
                );
            }
            let site = Site::parse(&name, site).map_err(|why| format!("sites.{name}{why}"))?;
            sites.insert(name, Arc::new(site));
        }
        let default_site =
            Some(config.default_site.trim().to_owned()).filter(|name| !name.is_empty());
        if default_site
            .as_ref()
            .is_some_and(|name| !sites.contains_key(name))
        {
            return Err("default_site names nothing in `sites`".to_owned());
        }
        Ok(Self {
            sites,
            default_site,
        })
    }
}

impl Site {
    fn parse(name: &str, config: SiteConfig) -> Result<Self, String> {
        let host = config.address.to_ascii_lowercase();
        if !is_site(&host) {
            return Err(".address: write it as `example.atlassian.net`, without https:// and without a path".to_owned());
        }
        let email = config.email;
        let one_word = !email
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == ':');
        if !one_word || !email.contains('@') || email.len() > 254 {
            return Err(".email: write the email address of the token's account".to_owned());
        }
        if !is_reference(&config.token) {
            return Err(".token: store the token with secrets, name atlassian as its consumer, and write `secret://NAME` here".to_owned());
        }
        Ok(Self {
            name: name.to_owned(),
            host,
            email,
            token: config.token,
        })
    }
}

fn is_name(text: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    (1..=64).contains(&text.len()) && text.chars().all(plain)
}

/// Where in the settings something is. What can't be a name stays out: it can be a token or an email address, typed into
/// the wrong place.
fn place(path: &serde_path_to_error::Path) -> String {
    let name = |segment: &Segment| match segment {
        Segment::Map { key } if is_name(key) => key.clone(),
        _ => "…".to_owned(),
    };
    path.iter().map(name).collect::<Vec<_>>().join(".")
}

/// Exactly one label in front of the domain: no user, no port, no path, and no other domain that ends the same.
fn is_site(host: &str) -> bool {
    host.strip_suffix(DOMAIN).is_some_and(|label| {
        (1..=63).contains(&label.len())
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

fn is_reference(text: &str) -> bool {
    text.strip_prefix("secret://").is_some_and(|name| {
        let mut chars = name.chars();
        name.len() <= 128
            && chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The settings in use. Newer ones that don't hold are not taken, and `problem` says why.
#[derive(Default)]
pub struct Live {
    inner: RwLock<(Arc<Settings>, Option<String>)>,
}

impl Live {
    pub fn get(&self) -> Arc<Settings> {
        self.read().0.clone()
    }

    pub fn problem(&self) -> Option<String> {
        self.read().1.clone()
    }

    pub fn apply(&self, value: &Value) {
        let mut inner = self.inner.write().unwrap_or_else(PoisonError::into_inner);
        match Settings::parse(value) {
            Ok(settings) => *inner = (Arc::new(settings), None),
            Err(why) => {
                tracing::warn!(problem = %why, "the newest atlassian settings are not in use");
                inner.1 = Some(why);
            }
        }
    }

    /// The site a call means by its name in the settings, or its address.
    pub fn site(&self, named: Option<&str>) -> Result<Arc<Site>, Failure> {
        let settings = self.get();
        let names = || {
            settings
                .sites
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        };
        if settings.sites.is_empty() {
            return Err(match self.problem() {
                Some(why) => Failure::new(
                    codes::SETTINGS_INVALID,
                    format!("atlassian's settings don't hold: {why}"),
                ),
                None => Failure::new(
                    codes::UNKNOWN_SITE,
                    "atlassian's settings have no site yet: the person adds one",
                ),
            });
        }
        let found = match named {
            Some(named) => {
                let by_host = |site: &&Arc<Site>| site.host.eq_ignore_ascii_case(named);
                let there: Vec<_> = settings.sites.values().filter(by_host).collect();
                let default = settings.default_site.as_ref();
                let is_default = |site: &&Arc<Site>| Some(&site.name) == default;
                match (settings.sites.get(named), there.as_slice()) {
                    (Some(site), _) => Ok(site),
                    (None, [site]) => Ok(*site),
                    (None, []) => Err(Failure::new(
                        codes::UNKNOWN_SITE,
                        format!(
                            "atlassian's settings have no such site. There are: {}",
                            names()
                        ),
                    )),
                    // Several accounts at one address: the same one as for an issue's key alone.
                    (None, several) => several.iter().copied().find(is_default).ok_or_else(|| {
                        let several = several.iter().map(|site| site.name.as_str());
                        Failure::new(
                            codes::SITE_NEEDED,
                            format!(
                                "say which `site`: {}",
                                several.collect::<Vec<_>>().join(", ")
                            ),
                        )
                    }),
                }
            }
            None => match (&settings.default_site, settings.sites.len()) {
                (Some(name), _) => Ok(&settings.sites[name]),
                (None, 1) => Ok(settings.sites.values().next().expect("one site")),
                (None, _) => Err(Failure::new(
                    codes::SITE_NEEDED,
                    format!("say which `site`: {}", names()),
                )),
            },
        };
        found.cloned()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, (Arc<Settings>, Option<String>)> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one(field: &str, value: Value) -> Value {
        let mut site = json!({ "address": "example.atlassian.net", "email": "ana@example.com", "token": "secret://ATLASSIAN_TOKEN" });
        site[field] = value;
        json!({ "sites": { "example": site } })
    }

    fn problem(value: &Value) -> String {
        Settings::parse(value).err().expect("refused")
    }

    #[test]
    fn a1_only_a_sites_own_address_is_taken() {
        let settings = Settings::parse(&one("address", json!("Example.Atlassian.net"))).unwrap();
        assert_eq!(settings.sites["example"].host, "example.atlassian.net");
        for wrong in [
            "",
            ".atlassian.net",
            "atlassian.net",
            "a.b.atlassian.net",
            "example.atlassian.net.evil.example",
            "exampleatlassian.net",
            "evil.example#.atlassian.net",
            "ana@example.atlassian.net",
            "example.atlassian.net:8443",
            "example.atlassian.net/wiki",
            "https://example.atlassian.net",
            "example.atlassian.net.",
            "-a.atlassian.net",
            "ä.atlassian.net",
            "127.0.0.1",
        ] {
            assert!(
                problem(&one("address", json!(wrong))).starts_with("sites.example.address"),
                "{wrong}"
            );
        }
    }

    #[test]
    fn a2_a_token_in_the_settings_is_refused_and_not_repeated() {
        for token in [
            "ATATT3xFfGF0-made-up",
            "env://TOKEN",
            "secret://",
            "secret://a b",
            "secret://9",
        ] {
            let why = problem(&one("token", json!(token)));
            assert!(why.starts_with("sites.example.token"), "{why}");
            assert!(!why.contains("made-up"), "{why}");
        }
        let why = problem(&one("token", json!({ "value": "made-up" })));
        assert!(!why.contains("made-up"), "{why}");
    }

    #[test]
    fn what_was_typed_where_a_name_belongs_is_not_repeated() {
        let site = one("address", json!("example.atlassian.net"))["sites"]["example"].clone();
        for typed in [
            "ana@example.com",
            "ATATT3x=made-up",
            &"made-up".repeat(20),
            "",
        ] {
            let why = problem(&json!({ "sites": { typed: site.clone() } }));
            assert!(why.starts_with("a site's name in `sites` is"), "{why}");
            // One whose form is wrong too stops earlier.
            let why = problem(&json!({ "sites": { typed: { "address": 1 } } }));
            assert!(why.starts_with("sites.….address "), "{why}");
        }
    }

    #[test]
    fn an_issues_address_and_its_key_mean_the_same_account() {
        let live = Live::default();
        let mut two = one("address", json!("example.atlassian.net"));
        two["sites"]["another"] = two["sites"]["example"].clone();
        live.apply(&two);
        let needed = live.site(Some("example.atlassian.net")).err().unwrap();
        assert_eq!(
            (needed.code, needed.message.as_str()),
            (codes::SITE_NEEDED, "say which `site`: another, example")
        );
        two["default_site"] = json!("example");
        live.apply(&two);
        for named in [None, Some("example.atlassian.net"), Some("example")] {
            assert_eq!(live.site(named).unwrap().name, "example");
        }
        assert_eq!(live.site(Some("another")).unwrap().name, "another");
    }

    #[test]
    fn an_email_address_that_could_change_the_header_is_refused() {
        for email in [
            "",
            "ana",
            "ana@example.com:x",
            "ana@example.com\r\nx",
            "a na@example.com",
        ] {
            assert!(
                problem(&one("email", json!(email))).starts_with("sites.example.email"),
                "{email}"
            );
        }
    }

    #[test]
    fn a8_a_call_names_its_site_or_there_is_only_one_way() {
        let live = Live::default();
        assert_eq!(live.site(None).err().unwrap().code, codes::UNKNOWN_SITE);
        live.apply(&one("address", json!("example.atlassian.net")));
        assert_eq!(live.site(None).unwrap().name, "example");
        let mut two = one("address", json!("example.atlassian.net"));
        two["sites"]["other"] = two["sites"]["example"].clone();
        two["sites"]["other"]["address"] = json!("other.atlassian.net");
        live.apply(&two);
        let needed = live.site(None).err().unwrap();
        assert_eq!(
            (needed.code, needed.message.as_str()),
            (codes::SITE_NEEDED, "say which `site`: example, other")
        );
        assert_eq!(
            live.site(Some("other")).unwrap().host,
            "other.atlassian.net"
        );
        assert_eq!(
            live.site(Some("Other.atlassian.net")).unwrap().name,
            "other"
        );
        assert_eq!(
            live.site(Some("third")).err().unwrap().code,
            codes::UNKNOWN_SITE
        );
        two["default_site"] = json!("other");
        live.apply(&two);
        assert_eq!(live.site(None).unwrap().name, "other");
        two["default_site"] = json!("third");
        live.apply(&two);
        assert!(live.problem().unwrap().contains("default_site"));
        assert_eq!(
            live.site(None).unwrap().name,
            "other",
            "the last good ones stay"
        );
    }

    #[test]
    fn the_defaults_hold() {
        assert!(
            Settings::parse(&AtlassianConfig::default().to_json())
                .unwrap()
                .sites
                .is_empty()
        );
        assert!(AtlassianConfig::schema()["properties"]["sites"].is_object());
    }
}
