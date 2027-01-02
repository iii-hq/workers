//! What can go wrong. Every text here is fixed, apart from names out of the settings: none carries a token, a code, a
//! key or what a provider answered with.
use std::fmt;

/// The codes a caller sees.
pub mod codes {
    pub const INVALID_REQUEST: &str = "INVALID_REQUEST";
    /// The caller may not have this token.
    pub const TOKEN_FORBIDDEN: &str = "TOKEN_FORBIDDEN";
    /// A person does this, on the page or in the terminal.
    pub const PERSON_ONLY: &str = "PERSON_ONLY";
    /// The engine could not say who calls.
    pub const CALLER_LOOKUP_FAILED: &str = "CALLER_LOOKUP_FAILED";
    pub const UNKNOWN_TOKEN: &str = "UNKNOWN_TOKEN";
    pub const UNKNOWN_SIGN_IN: &str = "UNKNOWN_SIGN_IN";
    pub const NEEDS_SIGN_IN: &str = "NEEDS_SIGN_IN";
    pub const PROVIDER_UNREACHABLE: &str = "PROVIDER_UNREACHABLE";
    pub const PROVIDER_REFUSED: &str = "PROVIDER_REFUSED";
    pub const APP_SECRET_MISSING: &str = "APP_SECRET_MISSING";
    pub const SECRETS_UNAVAILABLE: &str = "SECRETS_UNAVAILABLE";
    /// The settings don't hold, and there are no earlier ones to go by.
    pub const SETTINGS_INVALID: &str = "SETTINGS_INVALID";
    /// iii's http worker did not say where it listens.
    pub const HTTP_UNAVAILABLE: &str = "HTTP_UNAVAILABLE";
    pub const INTERNAL: &str = "INTERNAL";
}

/// A failed call: a code and a sentence.
#[derive(Clone, PartialEq, Eq)]
pub struct OauthError {
    pub code: &'static str,
    pub message: String,
}

pub type Res<T> = Result<T, OauthError>;

impl OauthError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(codes::INVALID_REQUEST, message)
    }

    pub fn unknown_token() -> Self {
        Self::new(
            codes::UNKNOWN_TOKEN,
            "oauth's settings have no token of this name, and none is stored",
        )
    }

    pub fn settings_broken() -> Self {
        Self::new(
            codes::SETTINGS_INVALID,
            "oauth's settings don't hold, so it can't say whether there is such a token: oauth::tokens::list says what is wrong",
        )
    }

    pub fn internal() -> Self {
        Self::new(codes::INTERNAL, "oauth could not finish this call")
    }
}

impl fmt::Display for OauthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl fmt::Debug for OauthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for OauthError {}

impl From<OauthError> for iii_sdk::errors::Error {
    /// `Remote` keeps the code on the wire.
    fn from(error: OauthError) -> Self {
        iii_sdk::errors::Error::Remote {
            code: error.code.to_owned(),
            message: error.message,
            stacktrace: None,
        }
    }
}

/// Why there is no token, or no sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Nobody signed in, the sign-in has ended, or it was for another app or address.
    NeedsSignIn,
    /// The sign-in goes on, but its ID token has ended and a renewal brings no new one.
    NoIdToken,
    /// No answer, a 5xx, or too many requests.
    Unreachable,
    /// The provider does not take the client id with its secret.
    AppRefused,
    /// The provider said no for another reason.
    Refused,
    /// An answer that makes no sense, or no description at the issuer's address.
    Unreadable,
    /// The description names another issuer than the one asked.
    OtherIssuer,
    /// The way back came from another issuer, or does not say from which.
    WrongIssuer,
    NoPkce,
    NotBearer,
    /// A sign-in with a key brought no ID token that carries it.
    NotBound,
    /// `secrets` has no such value, or does not let `oauth` read it.
    AppSecretMissing,
    SecretsUnavailable,
    /// The vault secret this token needs belongs to another worker.
    SecretTaken,
    /// The provider or the token was changed in the settings during the sign-in.
    SettingsChanged,
}

impl Trouble {
    pub fn code(self) -> &'static str {
        match self {
            Self::NeedsSignIn | Self::NoIdToken | Self::SettingsChanged => codes::NEEDS_SIGN_IN,
            Self::Unreachable => codes::PROVIDER_UNREACHABLE,
            Self::AppSecretMissing => codes::APP_SECRET_MISSING,
            Self::SecretsUnavailable | Self::SecretTaken => codes::SECRETS_UNAVAILABLE,
            Self::AppRefused
            | Self::Refused
            | Self::Unreadable
            | Self::OtherIssuer
            | Self::WrongIssuer
            | Self::NoPkce
            | Self::NotBearer
            | Self::NotBound => codes::PROVIDER_REFUSED,
        }
    }

    /// The word for it in `oauth::tokens::list` and `oauth::sign_in::status`.
    pub fn reason(self) -> &'static str {
        match self {
            Self::NeedsSignIn => "needs_sign_in",
            Self::NoIdToken => "no_id_token",
            Self::Unreachable => "unreachable",
            Self::AppRefused => "app_refused",
            Self::Refused => "refused",
            Self::Unreadable => "unreadable_answer",
            Self::OtherIssuer => "other_issuer",
            Self::WrongIssuer => "wrong_issuer",
            Self::NoPkce => "no_pkce",
            Self::NotBearer => "not_a_bearer_token",
            Self::NotBound => "not_bound",
            Self::AppSecretMissing => "app_secret_missing",
            Self::SecretsUnavailable => "secrets_unavailable",
            Self::SecretTaken => "secret_taken",
            Self::SettingsChanged => "settings_changed",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::NeedsSignIn => {
                "nobody is signed in for this token: start a sign-in with oauth::sign_in::start"
            }
            Self::NoIdToken => {
                "the ID token has ended and the provider gives no new one without a new sign-in: start one with oauth::sign_in::start"
            }
            Self::Unreachable => "the provider is unreachable; the sign-in is kept",
            Self::AppRefused => {
                "the provider refused the app: check client_id and client_secret in oauth's settings"
            }
            Self::Refused => "the provider refused the request",
            Self::Unreadable => "the provider's answer could not be read",
            Self::OtherIssuer => {
                "the description at the issuer's address names another issuer: write the issuer exactly as the provider does"
            }
            Self::WrongIssuer => {
                "the answer did not come from the provider's issuer: if oauth's settings give addresses for this provider, give its `issuer` instead"
            }
            Self::NoPkce => "the provider does not support PKCE with S256",
            Self::NotBearer => "the provider's answer is not a bearer token",
            Self::NotBound => {
                "the provider's ID token doesn't carry the key of this sign-in, so it can't be used here"
            }
            Self::AppSecretMissing => {
                "client_secret can't be read: store it with secrets and name oauth as its consumer"
            }
            Self::SecretsUnavailable => "the secrets worker did not answer",
            Self::SecretTaken => "the vault secret of this token belongs to another worker",
            Self::SettingsChanged => "the settings changed during the sign-in: start again",
        }
    }
}

impl From<Trouble> for OauthError {
    fn from(trouble: Trouble) -> Self {
        Self::new(trouble.code(), trouble.text())
    }
}
