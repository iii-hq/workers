//! `router::talk`: somebody talks with a model that hears and speaks at the
//! same time, through `provider::<id>::talk`. The router names the provider's
//! function and passes the caller's two streams on, unread: the sound and the
//! words are between the two, and the key is the provider's.
//!
//! The provider is always named. What is said and what the model is told go to
//! its service and are paid for by the minute, so a person agreed to that one:
//! no other takes its place. `router::talk::options` says which there are, and
//! asks them in turn whether they can start now.

use std::future::Future;
use std::pin::Pin;

use futures::future::join_all;
use iii_sdk::errors::Error;
use iii_sdk::protocol::StreamChannelRef;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::embed::{list_provider_functions, own_namespace, provider_surfaces};
use crate::types::errors::{RouterCode, RouterError, is_function_not_found};

/// The longest talk there is; a provider ends it a minute before, and the
/// caller's own limit is what ends one sooner.
pub const TALK_TIMEOUT_MS: u64 = 3_660_000;
/// A provider asks its service once.
const OPTIONS_TIMEOUT_MS: u64 = 15_000;

const TALK: &str = "talk";
const TALK_OPTIONS: &str = "talk_options";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TalkRole {
    /// Context from the application.
    Developer,
    User,
    Assistant,
}

/// One message of what a talk knows when it starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TalkMessage {
    pub role: TalkRole,
    pub text: String,
}

/// (No `PartialEq`: `iii_sdk::StreamChannelRef` doesn't implement it.)
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RouterTalkRequest {
    /// Who talks: a provider of `router::talk::options`. It has no default.
    pub provider: String,
    /// One of the provider's `models`; its own choice when omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// One of the provider's `voices`; its own choice when omitted.
    #[serde(default)]
    pub voice: Option<String>,
    /// How the model behaves, for the whole talk.
    pub instructions: String,
    /// What it knows when it starts, oldest first.
    #[serde(default)]
    pub history: Vec<TalkMessage>,
    /// Samples a second of the sound, both ways: 24000 when omitted.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// A stream to read. Bytes: what the person says, mono 16-bit
    /// little-endian PCM. Messages: `{type: "tell", id, how: "answer" |
    /// "progress" | "instruct", for?, text}` (`answer` is spoken, `progress`
    /// only known, `for` is the `id` of an `asks`), `{type: "mute"}` and
    /// `{type: "unmute"}`. Its end ends the talk.
    pub input: StreamChannelRef,
    /// A stream to write. Bytes: the voice, as the input's. Messages: `{type:
    /// "started", expires_at?}`, `{type: "heard" | "spoken", text, start_ms?,
    /// end_ms?}`, `{type: "asks", id}` (it needs something looked up or done),
    /// `{type: "told", id}`, `{type: "usage", seconds, context?}` and `{type:
    /// "note", code, message}`. A reader that leaves ends the talk.
    pub output: StreamChannelRef,
}

/// What a provider answers when a talk ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TalkEnd {
    pub model: String,
    /// Seconds billed, as the service counts them.
    pub seconds: f64,
    /// `close_requested`, `expired`, `content`, `remote_hangup` or
    /// `connection_lost`.
    pub reason: String,
    /// The service said that the talk closed: `seconds` is final.
    #[serde(default)]
    pub confirmed: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RouterTalkResponse {
    pub provider: String,
    #[serde(flatten)]
    pub end: TalkEnd,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RouterTalkOptionsRequest {
    /// Only this provider; every one that talks when omitted.
    #[serde(default)]
    pub provider: Option<String>,
    /// The model to look for with the provider's key; its own when omitted.
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TalkState {
    Ready,
    NoKey,
    KeyRefused,
    /// The key works and does not have the model.
    NoModel,
    /// Nobody said: the service or the provider did not answer.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TalkModel {
    pub id: String,
    pub name: String,
    /// Of a minute that the talk is open, silence included, in US dollars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd_per_minute: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TalkVoice {
    pub id: String,
    pub name: String,
    /// BCP-47.
    pub language: String,
    /// `feminine` or `masculine`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
}

/// What a provider can do now, which it finds out for free.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TalkOptions {
    /// Whose service it is, for a person: `OpenAI`.
    pub name: String,
    pub state: TalkState,
    /// The service's words, when it refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The name of the secret the key is kept under, never the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_name: Option<String>,
    /// What talks when none is named, and the voice.
    pub model: String,
    pub models: Vec<TalkModel>,
    pub voice: String,
    pub voices: Vec<TalkVoice>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TalkProvider {
    pub provider: String,
    #[serde(flatten)]
    pub options: TalkOptions,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RouterTalkOptionsResponse {
    /// By id. Empty: this engine has none.
    pub providers: Vec<TalkProvider>,
}

type Answer<T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send>>;

/// `id` as one segment of a function's id, and nothing else.
fn provider_id(id: &str) -> Result<&str, RouterError> {
    let id = id.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    match !id.is_empty() && id.chars().all(plain) {
        true => Ok(id),
        false => Err(RouterError::new(
            RouterCode::InvalidRequest,
            "provider must be the id of one that talks (router::talk::options)",
        )),
    }
}

async fn ask(
    iii: &IIIClient,
    provider: &str,
    surface: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Error> {
    let function_id = format!("provider::{provider}::{surface}");
    iii.call(CallRequest {
        function_id,
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await
    .map_err(|error| match is_function_not_found(&error) {
        true => Error::Handler(format!(
            "router/no_speech_provider: provider \"{provider}\" does not talk; \
             router::talk::options names those that do"
        )),
        false => error,
    })
}

fn unreadable(provider: &str, surface: &str, error: serde_json::Error) -> Error {
    Error::Handler(format!(
        "router/bad_provider_response: provider::{provider}::{surface} answered something else: \
         {error}"
    ))
}

pub fn make_talk(
    iii: IIIClient,
) -> impl Fn(RouterTalkRequest) -> Answer<RouterTalkResponse> + Send + Sync + 'static {
    move |req| {
        let iii = iii.clone();
        Box::pin(async move {
            let provider = provider_id(&req.provider)?.to_string();
            let payload = json!({
                "model": req.model,
                "voice": req.voice,
                "instructions": req.instructions,
                "history": req.history,
                "sample_rate": req.sample_rate,
                "input": req.input,
                "output": req.output,
            });
            let reply = ask(&iii, &provider, TALK, payload, TALK_TIMEOUT_MS).await?;
            let end = serde_json::from_value(reply).map_err(|e| unreadable(&provider, TALK, e))?;
            Ok(RouterTalkResponse { provider, end })
        })
    }
}

/// One provider's options. One that does not answer is still told of: a person
/// who chose it learns that it is the one that fails.
async fn options_of(iii: &IIIClient, provider: String, model: Option<&str>) -> TalkProvider {
    let payload = json!({ "model": model });
    let options = ask(iii, &provider, TALK_OPTIONS, payload, OPTIONS_TIMEOUT_MS).await;
    let options = options.and_then(|reply| {
        serde_json::from_value(reply).map_err(|e| unreadable(&provider, TALK_OPTIONS, e))
    });
    let options = options.unwrap_or_else(|error| TalkOptions {
        name: provider.clone(),
        state: TalkState::Unknown,
        detail: Some(error.to_string()),
        key_name: None,
        model: String::new(),
        models: Vec::new(),
        voice: String::new(),
        voices: Vec::new(),
    });
    TalkProvider { provider, options }
}

pub fn make_talk_options(
    iii: IIIClient,
) -> impl Fn(RouterTalkOptionsRequest) -> Answer<RouterTalkOptionsResponse> + Send + Sync + 'static
{
    move |req| {
        let iii = iii.clone();
        Box::pin(async move {
            let only = req.provider.as_deref().map(provider_id).transpose()?;
            let listed = list_provider_functions(&iii).await?;
            let mut talkers: Vec<String> = provider_surfaces(&listed, &own_namespace(&iii))
                .into_iter()
                .filter(|(id, surface)| *surface == TALK && only.is_none_or(|only| only == *id))
                .map(|(id, _)| id.to_string())
                .collect();
            talkers.sort_unstable();
            talkers.dedup();
            let model = req.model.as_deref();
            let asked = talkers.into_iter().map(|id| options_of(&iii, id, model));
            let providers = join_all(asked).await;
            Ok(RouterTalkOptionsResponse { providers })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_is_named_and_is_one_segment() {
        assert_eq!(provider_id(" openai ").unwrap(), "openai");
        for id in ["", "  ", "openai::stream", "a b"] {
            assert!(provider_id(id).is_err(), "{id:?}");
        }
        let unnamed = json!({ "instructions": "", "input": {}, "output": {} });
        assert!(serde_json::from_value::<RouterTalkRequest>(unnamed).is_err());
    }

    #[test]
    fn a_state_of_a_newer_provider_is_not_an_error() {
        let state: TalkState = serde_json::from_value(json!("over_quota")).unwrap();
        assert_eq!(state, TalkState::Unknown);
        let ready: TalkState = serde_json::from_value(json!("ready")).unwrap();
        assert_eq!(ready, TalkState::Ready);
    }
}
