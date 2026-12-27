//! The `identity` configuration entry, and the rules made from it. Nothing in
//! it is secret: checking a token takes the provider's public keys only.
use openidconnect::url::{Host, Url};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CONFIG_ID: &str = "identity";
pub const CONFIG_NAME: &str = "Identity";
pub const CONFIG_DESCRIPTION: &str = "Which provider's people a listener lets in.";
pub const DEFAULT_DATA_DIR: &str = "data/identity";
/// The oldest a token may be allowed to be.
const MAX_TOKEN_AGE_S: u64 = 3600;
/// The longest a connection may stay known without a new sign-in.
const MAX_KNOWN_FOR_S: u64 = 86_400;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct IdentityConfig {
    /// The provider's issuer URL, exactly as its tokens name it, such as
    /// `https://login.example.com/realms/work`. Nobody is let in without one.
    pub issuer: Option<String>,
    /// The client id registered at the provider for this listener. Use it for
    /// nothing else: whoever gets a token for it can come in here.
    pub client_id: Option<String>,
    /// The claim that lists a person's groups.
    pub groups_claim: String,
    /// Groups whose people may come in, as the provider names them in the
    /// claim. Empty lets nobody in, unless `everyone` is on.
    pub allowed_groups: Vec<String>,
    /// Let in everybody the provider signs in for this client id, instead of
    /// allowed_groups. Only for a provider that has nobody but your people.
    pub everyone: bool,
    /// How many seconds ago a token may have been issued when a connection
    /// opens: 60 to 3600.
    #[schemars(range(min = 60, max = 3600))]
    pub max_token_age_s: u64,
    /// How many seconds after the sign-in `identity::who` still names the
    /// person of a connection: 60 to 86400. After that they connect again.
    #[schemars(range(min = 60, max = 86400))]
    pub known_for_s: u64,
    /// Folder for people.json. Relative paths start at the project folder.
    pub data_dir: String,
}

impl Default for IdentityConfig {
    fn default() -> Self {
        Self {
            issuer: None,
            client_id: None,
            groups_claim: "groups".to_owned(),
            allowed_groups: Vec::new(),
            everyone: false,
            max_token_age_s: 600,
            known_for_s: 43_200,
            data_dir: iii_worker_paths::default_path(DEFAULT_DATA_DIR),
        }
    }
}

/// Settings a token can be checked against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    pub issuer: String,
    pub client_id: String,
    pub groups_claim: String,
    pub allowed_groups: Vec<String>,
    pub everyone: bool,
    pub max_token_age_s: u64,
    pub known_for_s: u64,
}

impl IdentityConfig {
    /// Nobody has begun to set up a sign-in.
    pub fn untouched(&self) -> bool {
        self.issuer.is_none() && self.client_id.is_none()
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        serde_json::from_value(value.clone())
            .map_err(|_| "the identity settings do not match their schema".to_owned())
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("identity config serializes")
    }

    pub fn schema() -> Value {
        serde_json::to_value(schemars::schema_for!(Self)).expect("identity schema serializes")
    }

    /// The rules, or in one sentence what is missing. Without rules nobody is
    /// let in.
    pub fn rules(&self) -> Result<Rules, String> {
        let text = |value: &Option<String>| {
            let value = value.as_deref().unwrap_or_default().trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let issuer = text(&self.issuer).ok_or("set issuer to the provider's issuer URL")?;
        let url = Url::parse(&issuer).map_err(|_| "issuer is no URL")?;
        if !may_fetch(&url) {
            return Err("issuer must be an https:// URL".to_owned());
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err("issuer must not have a query or a fragment".to_owned());
        }
        let client_id = text(&self.client_id)
            .ok_or("set client_id to the client registered for this listener")?;
        let allowed_groups: Vec<String> = self
            .allowed_groups
            .iter()
            .map(|group| group.trim().to_owned())
            .filter(|group| !group.is_empty())
            .collect();
        if allowed_groups.is_empty() && !self.everyone {
            return Err(
                "name at least one group in allowed_groups, or turn everyone on".to_owned(),
            );
        }
        if !allowed_groups.is_empty() && self.everyone {
            return Err(
                "everyone is on, so allowed_groups would count for nothing: keep one of the two"
                    .to_owned(),
            );
        }
        let groups_claim = self.groups_claim.trim().to_owned();
        if groups_claim.is_empty() {
            return Err("groups_claim is blank".to_owned());
        }
        if !(60..=MAX_TOKEN_AGE_S).contains(&self.max_token_age_s) {
            return Err(format!("max_token_age_s must be 60 to {MAX_TOKEN_AGE_S}"));
        }
        if !(60..=MAX_KNOWN_FOR_S).contains(&self.known_for_s) {
            return Err(format!("known_for_s must be 60 to {MAX_KNOWN_FOR_S}"));
        }
        Ok(Rules {
            issuer,
            client_id,
            groups_claim,
            allowed_groups,
            everyone: self.everyone,
            max_token_age_s: self.max_token_age_s,
            known_for_s: self.known_for_s,
        })
    }
}

/// Whether keys may come from `url`: over https, or over http from this
/// computer itself, for a provider one tries things out with.
pub fn may_fetch(url: &Url) -> bool {
    let local = match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => return false,
    };
    let plain = url.username().is_empty() && url.password().is_none();
    plain && (url.scheme() == "https" || (url.scheme() == "http" && local))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(changes: Value) -> IdentityConfig {
        let mut value = json!({
            "issuer": "https://login.example.com/realms/work",
            "client_id": "iii-listener",
            "allowed_groups": ["ops"],
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        IdentityConfig::from_json(&value).unwrap()
    }

    #[test]
    fn the_defaults_let_nobody_in() {
        assert!(IdentityConfig::default().rules().is_err());
        assert_eq!(
            IdentityConfig::default().to_json(),
            json!({
                "issuer": null, "client_id": null, "groups_claim": "groups",
                "allowed_groups": [], "everyone": false, "max_token_age_s": 600,
                "known_for_s": 43200, "data_dir": "data/identity",
            })
        );
    }

    #[test]
    fn half_finished_settings_let_nobody_in() {
        config(json!({})).rules().unwrap();
        config(json!({"allowed_groups": [], "everyone": true}))
            .rules()
            .unwrap();
        for wrong in [
            json!({"issuer": null}),
            json!({"issuer": " "}),
            json!({"issuer": "login.example.com"}),
            json!({"issuer": "http://login.example.com"}),
            json!({"issuer": "https://me:pw@login.example.com"}),
            json!({"issuer": "https://login.example.com/?a=b"}),
            json!({"client_id": null}),
            json!({"client_id": ""}),
            json!({"allowed_groups": []}),
            json!({"allowed_groups": [" "]}),
            json!({"everyone": true}),
            json!({"groups_claim": ""}),
            json!({"max_token_age_s": 0}),
            json!({"max_token_age_s": 86400}),
            json!({"known_for_s": 0}),
            json!({"known_for_s": 100000}),
        ] {
            assert!(config(wrong.clone()).rules().is_err(), "{wrong}");
        }
        assert!(IdentityConfig::from_json(&json!({"everyone": "yes"})).is_err());
    }

    #[test]
    fn plain_http_only_from_this_computer() {
        let may = |url: &str| may_fetch(&Url::parse(url).unwrap());
        for yes in [
            "https://a.example",
            "http://localhost:8080",
            "http://127.0.0.1:8080/realms/x",
            "http://[::1]:8080",
        ] {
            assert!(may(yes), "{yes}");
        }
        for no in [
            "http://a.example",
            "http://localhost.example",
            "http://192.168.1.4",
            "file:///etc/passwd",
        ] {
            assert!(!may(no), "{no}");
        }
    }
}
