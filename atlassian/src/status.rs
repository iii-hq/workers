//! `atlassian::status`: whether each site's token works. No token, no email address, no secret's name.
use schemars::JsonSchema;
use serde::Serialize;

use crate::config::Live;
use crate::connection::{Atlassian, Door};

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct Status {
    pub sites: Vec<SiteStatus>,
    /// The site a call uses when it names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_site: Option<String>,
    /// Why the newest settings are not in use. Absent: they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings_problem: Option<String>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct SiteStatus {
    /// Its name in the settings, for `site` in a call.
    pub name: String,
    pub address: String,
    pub works: bool,
    /// Whether the token is one with scopes, once it works.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_scopes: Option<bool>,
    /// What is wrong: a code, and what to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Problem>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

pub async fn status(live: &Live, atlassian: &Atlassian) -> Status {
    let settings = live.get();
    let rows = settings.sites.values().map(|site| async move {
        let door = atlassian.check(site).await;
        SiteStatus {
            name: site.name.clone(),
            address: site.host.clone(),
            works: door.is_ok(),
            has_scopes: door.as_ref().ok().map(|door| *door != Door::Site),
            error: door.err().map(|failure| Problem {
                code: failure.code.to_owned(),
                message: failure.message,
            }),
        }
    });
    Status {
        sites: futures_util::future::join_all(rows).await,
        default_site: settings.default_site.clone(),
        settings_problem: live.problem(),
    }
}
