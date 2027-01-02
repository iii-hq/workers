//! The ids of the functions, and what each takes and answers.
use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::secret::Secret;
use crate::sign_in::SignInState;

pub mod ids {
    pub const GET_TOKEN: &str = "auth::get_token";
    pub const GET_ID_TOKEN: &str = "auth::get_id_token";
    pub const SIGN_IN_FOR: &str = "auth::sign_in_for";
    pub const SIGN_IN_RESULT: &str = "auth::sign_in_result";
    pub const LIST: &str = "oauth::tokens::list";
    pub const REMOVE: &str = "oauth::tokens::remove";
    pub const START: &str = "oauth::sign_in::start";
    pub const STATUS: &str = "oauth::sign_in::status";
    pub const CANCEL: &str = "oauth::sign_in::cancel";
    pub const ON_CHANGED: &str = "oauth::on-changed";
    /// The pages' halves on the engine, called by the http worker.
    pub const START_PAGE: &str = "oauth::pages::start";
    pub const CALLBACK_PAGE: &str = "oauth::pages::callback";
    /// What nobody may observe: everything but the event.
    pub const UNOBSERVABLE: [&str; 11] = [
        GET_TOKEN,
        GET_ID_TOKEN,
        SIGN_IN_FOR,
        SIGN_IN_RESULT,
        LIST,
        REMOVE,
        START,
        STATUS,
        CANCEL,
        START_PAGE,
        CALLBACK_PAGE,
    ];
}

#[derive(Deserialize, JsonSchema)]
pub struct GetTokenRequest {
    /// The token's name in oauth's settings, e.g. `email::support`.
    pub provider: String,
}

/// No `Debug`: it carries the token.
#[derive(Serialize, JsonSchema)]
pub struct TokenAnswer {
    #[serde(rename = "type")]
    pub kind: TokenKind,
    #[schemars(with = "String")]
    pub access_token: Secret,
    /// Unix seconds. Absent: the provider did not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

/// No `Debug`: it carries the token.
#[derive(Serialize, JsonSchema)]
pub struct IdTokenAnswer {
    #[schemars(with = "String")]
    pub id_token: Secret,
    /// The end of `id_token`, in Unix seconds.
    pub expires_at: i64,
    /// The ID token of the sign-in with a `bind_key`, which carries that key. It may have ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub first_id_token: Option<Secret>,
}

#[derive(Deserialize, JsonSchema)]
pub struct SignInForRequest {
    /// The token's name in oauth's settings.
    pub provider: String,
    /// A public key as text, 32 to 2048 characters. The ID token will carry it.
    pub bind_key: String,
}

#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TokenKind {
    Oauth,
}

#[derive(Deserialize, JsonSchema)]
pub struct EmptyRequest {}

#[derive(Deserialize, JsonSchema)]
pub struct TokenRequest {
    /// The token's name in oauth's settings.
    pub token: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct LoginRequest {
    /// From `oauth::sign_in::start` or `auth::sign_in_for`.
    pub login_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TokenState {
    /// The provider gave a token at `worked_at`.
    Works,
    /// Nobody asked for it yet.
    NotChecked,
    /// Nobody signed in, or the sign-in has ended.
    NeedsSignIn,
    /// The provider did not answer. The sign-in is kept.
    Unreachable,
    /// Something else is in the way: `reason`.
    Blocked,
}

/// A token as `oauth::tokens::list` shows it. Never a value.
#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct TokenRow {
    pub name: String,
    pub provider: String,
    pub state: TokenState,
    /// What is wrong, or will be: e.g. `app_refused`, `cannot_be_renewed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When the provider last gave a token, in Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worked_at: Option<i64>,
    /// When the access token ends, in Unix seconds. It is renewed before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// The rights it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rights: Option<Vec<String>>,
    /// The rights the settings ask for and it does not have.
    pub missing: Vec<String>,
    /// The workers that may read it.
    pub readers: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ListResponse {
    pub tokens: Vec<TokenRow>,
    /// Why the newest settings are not in use. Absent: they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings_problem: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct RemoveResponse {
    pub removed: bool,
    /// The provider ended it too. `false`: it has no address for that, or did not answer.
    pub ended_at_provider: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct StartResponse {
    pub login_id: String,
    /// Open it in a browser. It works once.
    pub url: String,
    /// Unix seconds.
    pub expires_at: i64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SignInStatus {
    pub login_id: String,
    pub token: String,
    pub state: SignInState,
    /// Unix seconds.
    pub expires_at: i64,
    /// After `done`: rights that were asked for and not given.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// After `failed`: why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The same in a sentence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// `oauth::on-changed`: read this token again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedEvent {
    pub token: String,
}

/// The http worker's frame of a request. No `Debug`: it carries the code and the cookie.
#[derive(Deserialize, JsonSchema)]
pub struct PageRequest {
    #[serde(default)]
    pub path_params: HashMap<String, String>,
    #[serde(default)]
    pub query_params: HashMap<String, String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}
