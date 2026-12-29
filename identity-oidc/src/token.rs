//! One ID token against the rules: signature, issuer, audience and expiry by
//! the `openidconnect` crate, and on top of it what a token used as a sign-in
//! by itself needs.
use std::str::FromStr;
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, TimeDelta, Utc};
use openidconnect::core::{
    CoreIdToken, CoreIdTokenVerifier, CoreJsonWebKeySet, CoreJwsSigningAlgorithm,
};
use openidconnect::{
    ClaimsVerificationError, ClientId, IssuerUrl, Nonce, SignatureVerificationError,
};
use serde_json::{Map, Value};

use crate::config::Rules;
use crate::error::{OidcError, codes};

/// Longer than any ID token a provider puts into a header.
const MAX_TOKEN: usize = 16 * 1024;
/// How far the provider's clock may be ahead of ours.
const AHEAD: Duration = Duration::from_secs(60);
/// The longest `sub` OpenID Connect allows, and the longest name kept.
const MAX_SUBJECT: usize = 255;
const MAX_NAME: usize = 200;
const MAX_PICTURE: usize = 2048;

/// What a checked token says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    pub subject: String,
    /// A short name, to make the team's from. Never an email address.
    pub handle: String,
    /// To show, never to decide by.
    pub name: Option<String>,
    pub picture: Option<String>,
    pub admin: bool,
    pub expires_at: DateTime<Utc>,
}

pub enum Problem {
    /// Signed with a key that is not among the ones we have.
    UnknownKey,
    /// Its key is among them, and the signature is not that key's. Forged, or
    /// the provider put another key behind the same id.
    WrongSignature,
    Refused(OidcError),
}

/// The same words for everything that is wrong with a token nobody vouched
/// for; `why` goes to the log.
pub fn refused(why: &str) -> Problem {
    tracing::info!(why, "token refused");
    Problem::Refused(OidcError::new(
        codes::NOT_A_MEMBER,
        "this token does not sign anybody in here",
    ))
}

/// What was wrong, in our words. The library's quote the token, and nobody
/// vouched for that one: whoever sent it could fill the log.
fn word(error: &ClaimsVerificationError) -> &'static str {
    match error {
        ClaimsVerificationError::InvalidIssuer(_) => "another issuer",
        ClaimsVerificationError::InvalidAudience(_) => "not made for client_id alone",
        ClaimsVerificationError::Unsupported(_) => "another kind of token, or an encrypted one",
        ClaimsVerificationError::SignatureVerification(
            SignatureVerificationError::DisallowedAlg(_)
            | SignatureVerificationError::UnsupportedAlg(_),
        ) => "signed with an algorithm that is not accepted",
        ClaimsVerificationError::SignatureVerification(SignatureVerificationError::NoSignature) => {
            "not signed"
        }
        ClaimsVerificationError::SignatureVerification(
            SignatureVerificationError::AmbiguousKeyId(_),
        ) => "several of the provider's keys fit",
        _ => "not valid",
    }
}

fn too_old() -> Problem {
    tracing::info!("token refused: expired, or not issued within max_token_age_s");
    Problem::Refused(OidcError::new(
        codes::NOT_A_MEMBER,
        "this token is too old, or not valid yet",
    ))
}

fn not_admitted(why: &str) -> Problem {
    tracing::info!(why, "person not admitted");
    Problem::Refused(OidcError::new(
        codes::NOT_A_MEMBER,
        "this account may not come in here; ask an admin of the team",
    ))
}

fn parse(token: &str) -> Result<CoreIdToken, Problem> {
    (token.len() <= MAX_TOKEN)
        .then(|| CoreIdToken::from_str(token).ok())
        .flatten()
        .ok_or_else(|| refused("no ID token"))
}

/// Which of the two ID tokens a machine shows is looked at.
#[derive(Clone, Copy)]
enum Part {
    /// The newest: it has to count now.
    Newest,
    /// The one of the sign-in: it may have ended long ago.
    First,
}

/// What a token says that the provider signed for this client.
struct Vouched {
    subject: String,
    payload: Map<String, Value>,
    issued: DateTime<Utc>,
    ends: DateTime<Utc>,
}

/// The subject of the sign-in's own ID token, if that sign-in was made with
/// `nonce`: on the machine with that key.
pub fn sign_in(
    token: &str,
    keys: &CoreJsonWebKeySet,
    rules: &Rules,
    nonce: &str,
) -> Result<String, Problem> {
    let first = vouched(token, keys, rules, Part::First)?;
    if first.payload.get("nonce").and_then(Value::as_str) != Some(nonce) {
        return Err(refused("the person signed in on another machine"));
    }
    Ok(first.subject)
}

/// Who somebody is now, and whether they may come in.
pub fn check(
    token: &str,
    keys: &CoreJsonWebKeySet,
    rules: &Rules,
    nonce: &str,
) -> Result<Verified, Problem> {
    let Vouched {
        subject,
        payload,
        issued,
        ends,
    } = vouched(token, keys, rules, Part::Newest)?;
    // A renewed one has none, or the same as the first.
    if payload
        .get("nonce")
        .is_some_and(|given| !given.is_null() && given != nonce)
    {
        return Err(refused("the newest ID token is of another sign-in"));
    }
    let groups = groups(&payload, &rules.groups_claim)?;
    if !rules.everyone {
        let Some(groups) = &groups else {
            return Err(not_admitted("the token names no groups"));
        };
        if !groups
            .iter()
            .any(|group| rules.allowed_groups.contains(group))
        {
            return Err(not_admitted("in none of allowed_groups"));
        }
    }
    let in_one = |of: &[String]| groups.iter().flatten().any(|group| of.contains(group));
    Ok(Verified {
        subject,
        handle: handle(&payload),
        name: name(&payload),
        picture: picture(&payload),
        admin: in_one(&rules.admin_groups),
        // Also when it gets too old here.
        expires_at: ends.min(issued + TimeDelta::seconds(rules.max_token_age_s as i64)),
    })
}

fn vouched(
    token: &str,
    keys: &CoreJsonWebKeySet,
    rules: &Rules,
    part: Part,
) -> Result<Vouched, Problem> {
    use CoreJwsSigningAlgorithm as Alg;
    let parsed = parse(token)?;
    let issuer = IssuerUrl::new(rules.issuer.clone()).map_err(|_| refused("issuer"))?;
    let max_age = Duration::from_secs(rules.max_token_age_s);
    // Refuses every audience but the client id, the shared-secret algorithms
    // and `none`, and a `typ` that names another kind of token.
    let mut verifier = CoreIdTokenVerifier::new_public_client(
        ClientId::new(rules.client_id.clone()),
        issuer,
        keys.clone(),
    )
    .set_allowed_algs([
        Alg::RsaSsaPkcs1V15Sha256,
        Alg::RsaSsaPkcs1V15Sha384,
        Alg::RsaSsaPkcs1V15Sha512,
        Alg::RsaSsaPssSha256,
        Alg::RsaSsaPssSha384,
        Alg::RsaSsaPssSha512,
        Alg::EcdsaP256Sha256,
        Alg::EcdsaP384Sha384,
        Alg::EdDsa,
    ])
    .set_issue_time_verifier_fn(move |issued| {
        let issued = SystemTime::from(issued);
        let now = SystemTime::now();
        if issued > now + AHEAD {
            Err("issued in the future".to_owned())
        } else if matches!(part, Part::Newest) && issued + max_age < now {
            Err("issued too long ago".to_owned())
        } else {
            Ok(())
        }
    });
    // The signature covers exactly these bytes.
    let payload = payload(token).ok_or_else(|| refused("payload"))?;
    if matches!(part, Part::First) {
        // As on the day of the sign-in.
        let then = payload.get("iat").and_then(Value::as_f64);
        let then = then
            .and_then(|at| DateTime::from_timestamp(at as i64, 0))
            .ok_or_else(|| refused("no iat"))?;
        verifier = verifier.set_time_fn(move || then);
    }
    let claims = parsed
        // The callers look at the nonce: what it has to be differs.
        .claims(&verifier, |_: Option<&Nonce>| Ok(()))
        .map_err(|error| match error {
            ClaimsVerificationError::SignatureVerification(
                SignatureVerificationError::NoMatchingKey,
            ) => Problem::UnknownKey,
            ClaimsVerificationError::SignatureVerification(
                SignatureVerificationError::CryptoError(_),
            ) => Problem::WrongSignature,
            // Checked after the signature: this one really was the provider's.
            ClaimsVerificationError::Expired(_) => too_old(),
            error => refused(word(&error)),
        })?;
    if claims
        .authorized_party()
        .is_some_and(|party| party.as_str() != rules.client_id)
    {
        return Err(refused("azp names another client"));
    }
    let subject = claims.subject().as_str();
    if subject.is_empty() || subject.len() > MAX_SUBJECT {
        return Err(refused("sub is empty or too long"));
    }
    if !is_id_token(&payload) {
        return Err(refused("an access or logout token"));
    }
    // RFC 8693: somebody else, an agent for example, acts for the person. That
    // is not the person signing in.
    if payload.contains_key("act") {
        return Err(refused("somebody acts for the person"));
    }
    Ok(Vouched {
        subject: subject.to_owned(),
        issued: claims.issue_time(),
        ends: claims.expiration(),
        payload,
    })
}

fn payload(token: &str) -> Option<Map<String, Value>> {
    let bytes = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Some providers sign other tokens with the same issuer, audience and
/// subject, and with a header that says no more than `JWT`. An access token is
/// handed to other services, which could then sign in with it here.
fn is_id_token(payload: &Map<String, Value>) -> bool {
    let says = |claim: &str, id: &str| {
        payload.get(claim).is_none_or(|value| {
            value
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case(id))
        })
    };
    says("typ", "ID")
        && says("token_use", "id")
        && !["events", "scope", "scp", "appid"]
            .iter()
            .any(|claim| payload.contains_key(*claim))
}

/// The person's groups. A provider that leaves them out because there are too
/// many says so in the token; then nobody knows whether the person is still
/// in an allowed one, so they stay out.
fn groups(payload: &Map<String, Value>, claim: &str) -> Result<Option<Vec<String>>, Problem> {
    let elsewhere = payload
        .get("_claim_names")
        .and_then(|names| names.get(claim))
        .is_some();
    // Entra ID says it with `hasgroups` where a token has to be short.
    let left_out =
        claim == "groups" && payload.get("hasgroups").is_some_and(|value| value != false);
    if elsewhere || left_out {
        return Err(not_admitted(
            "the person is in too many groups for the token; have the provider send only the groups this server needs",
        ));
    }
    match payload.get(claim) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(group)) => Ok(Some(vec![group.clone()])),
        Some(Value::Array(groups)) => groups
            .iter()
            .map(|group| group.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .map(Some)
            .ok_or_else(|| not_admitted("the groups claim lists something else than names")),
        Some(_) => Err(not_admitted("the groups claim is no list")),
    }
}

/// Characters that show nothing or turn the direction of what follows. With
/// them a name could look like somebody else's, or change the text beside it.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{600}'..='\u{605}' | '\u{6dd}' | '\u{70f}'
            | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// The first of `claims` that shows anything, without what can't be seen.
fn shown(payload: &Map<String, Value>, claims: &[&str]) -> Option<String> {
    claims
        .iter()
        .filter_map(|claim| payload.get(*claim)?.as_str())
        .map(|name| {
            let name: String = name.chars().filter(|c| !unseen(*c)).collect();
            name.trim().chars().take(MAX_NAME).collect::<String>()
        })
        .find(|name| !name.is_empty())
}

fn name(payload: &Map<String, Value>) -> Option<String> {
    shown(payload, &["name"])
}

/// Many providers put an email address into `preferred_username`. Everybody on
/// the team sees this name, so only what is before the `@` is used.
fn handle(payload: &Map<String, Value>) -> String {
    let handle = shown(payload, &["preferred_username", "nickname", "name"]).unwrap_or_default();
    match handle.split('@').next().unwrap_or_default().trim() {
        "" => "member".to_owned(),
        handle => handle.to_owned(),
    }
}

fn picture(payload: &Map<String, Value>) -> Option<String> {
    let url = payload.get("picture")?.as_str()?;
    (url.starts_with("https://") && url.len() <= MAX_PICTURE).then(|| url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn named(claims: Value) -> Option<String> {
        name(claims.as_object().unwrap())
    }

    #[test]
    fn a_name_shows_what_it_is() {
        for (given, shown) in [
            ("Ada Lovelace", "Ada Lovelace"),
            (
                "Zo\u{eb} \u{5d0}\u{5d3}\u{5d4} \u{738b}",
                "Zo\u{eb} \u{5d0}\u{5d3}\u{5d4} \u{738b}",
            ),
            ("A\u{200b}d\u{ad}a\u{2060}\u{feff}", "Ada"),
            ("\u{202e}adA\u{202c} \u{2066}x\u{2069}", "adA x"),
            ("Ada\nadmin\u{1b}[31m\u{2028}", "Adaadmin[31m"),
            ("Ada\u{e0041}\u{fe0f}", "Ada"),
        ] {
            assert_eq!(
                named(json!({"name": given})).as_deref(),
                Some(shown),
                "{given:?}"
            );
        }
        assert_eq!(named(json!({"name": 7})), None);
        assert_eq!(
            named(json!({"name": "a".repeat(500)})).unwrap().len(),
            MAX_NAME
        );
    }

    #[test]
    fn a_handle_is_never_an_email_address() {
        for (claims, expected) in [
            (
                json!({"preferred_username": "ada", "name": "Ada L."}),
                "ada",
            ),
            (json!({"preferred_username": "ada@example.com"}), "ada"),
            (
                json!({"preferred_username": "\u{200b}", "nickname": "al"}),
                "al",
            ),
            (json!({"name": "Ada Lovelace"}), "Ada Lovelace"),
            (json!({"email": "ada@example.com"}), "member"),
            (json!({"preferred_username": "@example.com"}), "member"),
        ] {
            assert_eq!(handle(claims.as_object().unwrap()), expected, "{claims}");
        }
    }
}
