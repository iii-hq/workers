//! From the token of a connection to a person, or to a refusal.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::api::{AdmitResponse, PersonContext};
use crate::config::Rules;
use crate::error::{IdentityError, codes};
use crate::people::People;
use crate::provider::Provider;
use crate::token::{self, Problem};

/// The settings in force, and the list that goes with them.
#[derive(Clone)]
pub struct Active {
    /// Why nobody is let in, when there are no rules.
    pub rules: Result<Rules, String>,
    pub people: Arc<People>,
    /// There are no rules because the settings could not be read.
    pub unread: bool,
    /// There are no rules because nobody has begun to set up a sign-in.
    pub untouched: bool,
}

pub async fn admit(
    active: &Active,
    provider: &Provider,
    token: Option<String>,
) -> Result<AdmitResponse, IdentityError> {
    let rules = active.rules.as_ref().map_err(|why| {
        tracing::warn!(why, "nobody can sign in");
        IdentityError::new(codes::NOT_READY, "sign-in is not set up here")
    })?;
    let token = token.ok_or_else(|| {
        tracing::info!("refused: no bearer token");
        IdentityError::new(
            codes::TOKEN_MISSING,
            "sign in: send your provider's ID token as Authorization: Bearer (III_TOKEN)",
        )
    })?;
    let parsed = token::parse(&token)?;
    let mut checked = Err(Problem::UnknownKey);
    for renew in [false, true] {
        let keys = provider.keys(&rules.issuer, renew).await?;
        checked = token::check(&token, &parsed, &keys, rules);
        if !matches!(checked, Err(Problem::UnknownKey)) {
            break;
        }
    }
    let verified = checked.map_err(|problem| match problem {
        Problem::Refused(error) => error,
        Problem::UnknownKey => {
            tracing::info!("token refused: not signed with a key the provider lists");
            IdentityError::new(codes::TOKEN_REFUSED, "this token does not sign you in here")
        }
    })?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64);
    let person = active.people.seen(
        &rules.issuer,
        &verified.subject,
        verified.name.as_deref(),
        now,
    )?;
    if !person.on {
        tracing::info!(person = person.id, "refused: turned off here");
        return Err(IdentityError::new(
            codes::NOT_ADMITTED,
            "you are signed in, but may not come in here",
        ));
    }
    tracing::info!(person = person.id, "admitted");
    Ok(AdmitResponse {
        allow_function_registration: false,
        context: PersonContext {
            user_id: person.id,
            groups: verified.groups,
        },
    })
}

/// The token of `Authorization: Bearer …`; names and scheme in any case.
pub fn bearer(headers: &BTreeMap<String, String>) -> Option<String> {
    let mut values = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value);
    let (value, None) = (values.next()?, values.next()) else {
        return None;
    };
    let (scheme, token) = value.trim().split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then(|| token.to_owned())
}
