//! What `browser::sign-ins::*` is called with and answers.

use std::collections::BTreeMap;

use iii_sdk::InputStream;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, JsonSchema)]
pub struct OfferInput {
    /// The id or the name of the browser profile they go into. Agents must not
    /// be allowed to use it.
    pub profile: String,
    /// Make the profile first, by this name and closed to agents. Cancelled before
    /// anything arrived, it is removed again. Default false.
    #[serde(default)]
    pub new_profile: bool,
    /// Where the page is open, as its `location.origin` says it.
    pub address: String,
}

#[derive(Serialize, JsonSchema)]
pub struct OfferOutput {
    /// Names this copying in the other calls. It opens nothing.
    pub ticket: String,
    /// What the person pastes into the program. Shown once.
    pub secret_code: String,
    /// How long it works.
    pub seconds: u64,
    /// The id of the profile they go into.
    pub profile: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct TicketInput {
    pub ticket: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// For the program.
    Waiting,
    /// For the person to compare the words and load.
    Arrived,
    Over,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    Loaded,
    Failed,
    Cancelled,
    TimeOver,
    WrongPackages,
    /// Another code was made since, or the worker started again.
    Gone,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SiteOutput {
    pub site: String,
    /// How many cookies arrived for it.
    pub cookies: u64,
    /// How many the profile has for it, which these replace.
    pub replaces: u64,
    /// How many stayed on the other computer, by reason.
    pub left_out: BTreeMap<String, u64>,
    /// The hosts of those that stayed as `other_host`.
    pub other_hosts: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatusOutput {
    pub step: Step,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<Ended>,
    /// How long this step lasts at most.
    pub seconds: u64,
    /// The program shows the same four. If not, cancel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    pub sites: Vec<SiteOutput>,
    /// Whether `replaces` is known: absent while the profile is looked at,
    /// false when it could not be.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces_known: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LoadedSite {
    pub site: String,
    pub loaded: u64,
    /// How many the browser refused.
    pub refused: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LoadOutput {
    /// The name of the profile.
    pub profile: String,
    /// Those that got them, up to where it broke off.
    pub sites: Vec<LoadedSite>,
    /// The site at which loading broke off. It may have some cookies of before and
    /// some of the new ones: the person signs in there again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broke_off_at: Option<String>,
    /// The browser itself ended there. It writes its cookies to the disk a while
    /// after it took them, so those in `sites` have to be checked too.
    pub browser_ended: bool,
    /// The sites that weren't begun then. They are as they were.
    pub not_begun: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CancelOutput {
    /// False when it was over already.
    pub cancelled: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct KnowsInput {
    /// The id of a code: base64url of 16 bytes.
    pub id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReceiveInput {
    /// The package, as a stream of bytes.
    pub package: InputStream,
}

/// `yes`, or why not, in the words of the format.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AnswerOutput {
    pub answer: String,
}
