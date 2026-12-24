//! A server that speaks as OpenAI's does, at an address a person typed.
//!
//! Voice calls it by itself, so it is the one service whose key it reads: a
//! `secret://NAME` or `env://NAME` reference, resolved by the secrets worker
//! at each call and dropped after it. The key is in no log, trace or error.

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use reqwest::{StatusCode, Url};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::choices::Named;
use crate::config::{SttBackend, TtsBackend, WorkerConfig};
use crate::problem::{Fault, Problem, Service, Side, WayOut};

/// The id of the option.
pub const ID: &str = "address";
/// How the id of its service begins; the host follows, since a yes is for one
/// host and no other.
const AT: &str = "address:";
const RESOLVE_TIMEOUT_MS: u64 = 3_000;
const LOOK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// OpenAI's own voices. Another server may have others, and none lists them.
pub const OPENAI_VOICES: [&str; 13] = [
    "alloy", "ash", "ballad", "cedar", "coral", "echo", "fable", "marin", "nova", "onyx", "sage",
    "shimmer", "verse",
];

/// The key a side's server uses, as it is configured.
pub struct Server<'a> {
    pub side: Side,
    pub base_url: &'a str,
    pub model: &'a str,
    pub api_key: &'a str,
}

impl<'a> Server<'a> {
    pub fn of(cfg: &'a WorkerConfig, side: Side) -> Self {
        let (base_url, model, api_key) = match side {
            Side::Listening => {
                let it = &cfg.stt.openai;
                (&it.base_url, &it.model, &it.api_key)
            }
            Side::Reading => {
                let it = &cfg.tts.openai;
                (&it.base_url, &it.model, &it.api_key)
            }
        };
        Self {
            side,
            base_url: base_url.trim(),
            model: model.trim(),
            api_key: api_key.trim(),
        }
    }

    /// The name the app keeps its key by.
    pub fn key_name(side: Side) -> &'static str {
        match side {
            Side::Listening => "VOICE_LISTENING_KEY",
            Side::Reading => "VOICE_READING_KEY",
        }
    }

    /// Whether `address`, as `checked` answers it, is where this server is.
    /// The key that is kept belongs to that address and to no other.
    pub fn is_at(&self, address: &str) -> bool {
        self.base_url.trim_end_matches('/') == address
    }

    pub fn is_openai(&self) -> bool {
        host(self.base_url).as_deref() == Some("api.openai.com")
    }
}

fn host(base_url: &str) -> Option<String> {
    Url::parse(base_url).ok()?.host_str().map(str::to_string)
}

/// What a person calls it: OpenAI, or the host they typed.
pub fn service(base_url: &str) -> Service {
    let (id, name) = match host(base_url) {
        Some(host) => (
            format!("{AT}{host}"),
            match host == "api.openai.com" {
                true => "OpenAI".to_string(),
                false => host,
            },
        ),
        None => (ID.to_string(), "Your server".to_string()),
    };
    Service {
        id,
        name,
        url: None,
    }
}

/// `address` as it is kept: `https://…/v1` without a trailing slash.
pub fn checked(address: &str) -> Result<String, String> {
    let address = address.trim().trim_end_matches('/');
    let url = Url::parse(address)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
        .ok_or("`address` must be a web address such as https://example.com/v1")?;
    // A key in the address would be kept, shown and logged with it.
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
        return Err("`address` must not have a user, a password or a query; keep the key with secrets::set and pass key_ref".into());
    }
    Ok(address.to_string())
}

/// `key_ref`, when it is a reference or nothing. Whatever else it is may be a
/// key, so the refusal does not repeat it.
pub fn checked_ref(key_ref: &str) -> Result<String, String> {
    let key_ref = key_ref.trim();
    if key_ref.is_empty() || is_reference(key_ref) {
        return Ok(key_ref.to_string());
    }
    Err(
        "`key_ref` must be `secret://NAME`, `env://NAME` or empty; keep the key with secrets::set"
            .into(),
    )
}

pub fn is_reference(key: &str) -> bool {
    let name = |scheme: &str| {
        let name = key.strip_prefix(scheme)?;
        let plain = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        ((1..=128).contains(&name.len()) && name.chars().all(plain)).then_some(())
    };
    name("secret://").or_else(|| name("env://")).is_some()
}

/// The key itself, for one call. An older setting may hold it in clear.
pub async fn key(iii: &IIIClient, server: &Server<'_>) -> Result<String, Problem> {
    if !is_reference(server.api_key) {
        return Ok(server.api_key.to_string());
    }
    let reply = iii
        .call(CallRequest {
            function_id: "secrets::resolve".into(),
            payload: json!({ "ref": server.api_key }),
            action: None,
            timeout_ms: Some(RESOLVE_TIMEOUT_MS),
        })
        .await;
    match reply {
        Ok(mut reply) => match reply["value"].take() {
            Value::String(key) if !key.is_empty() => Ok(key),
            _ => Err(problem(server, Fault::KeyMissing)),
        },
        Err(error) => {
            let code = match &error {
                Error::Remote { code, .. } => code.as_str(),
                _ => "no answer",
            };
            tracing::warn!(
                code,
                reference = server.api_key,
                "the key of a speech server could not be read"
            );
            Err(problem(server, Fault::KeyMissing))
        }
    }
}

/// `cfg` ready for one call on `side`: the reference in place of the key gives
/// way to the key.
pub async fn with_key(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    side: Side,
) -> Result<WorkerConfig, Problem> {
    let mut ready = cfg.clone();
    match side {
        Side::Listening if cfg.stt.backend == SttBackend::Openai => {
            ready.stt.openai.api_key = key(iii, &Server::of(cfg, side)).await?;
        }
        Side::Reading if cfg.tts.backend == TtsBackend::Openai => {
            ready.tts.openai.api_key = key(iii, &Server::of(cfg, side)).await?;
        }
        _ => {}
    }
    Ok(ready)
}

pub fn problem(server: &Server<'_>, fault: Fault) -> Problem {
    Problem::service(server.side, service(server.base_url), fault)
}

/// It never answered.
pub fn unreachable(server: &Server<'_>, error: &reqwest::Error) -> Problem {
    // The error names the address, which is a setting, and nothing sent.
    tracing::warn!(%error, "a speech server could not be reached");
    problem(server, Fault::Offline)
}

/// It answered `status`. `detail` is what of its answer may be repeated.
pub fn refused(server: &Server<'_>, status: StatusCode, body: &[u8], detail: &str) -> Problem {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    let quota = ["code", "type"].iter().any(|key| {
        let named = body["error"][*key].as_str().unwrap_or_default();
        matches!(named, "insufficient_quota" | "billing_hard_limit_reached")
    });
    let fault = match status.as_u16() {
        _ if quota => Fault::CreditsOver,
        401 | 403 if server.api_key.is_empty() => Fault::KeyMissing,
        401 => Fault::KeyRefused,
        403 => Fault::KeyPermission,
        402 => Fault::CreditsOver,
        429 => Fault::RateLimited,
        502..=504 => Fault::Offline,
        _ => Fault::Failed,
    };
    let mut problem = problem(server, fault);
    if fault == Fault::Failed {
        // Its owner is the one who can mend it.
        problem.message = format!("{} {detail}", problem.message);
    }
    problem
}

/// What a server says of a key, without using it: `GET {base}/models`.
pub enum Look {
    Yes,
    Refused,
    /// It answered, and that says nothing of the key.
    Unknown,
    Offline,
}

/// The models of a server's list that look like speech, by the task it gives
/// them or by their names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Models {
    pub listening: Vec<Named>,
    pub reading: Vec<Named>,
}

/// A list longer than this is no list of a speech server.
const MOST_LIST_BYTES: usize = 2 * 1024 * 1024;
const MOST_MODELS: usize = 100;
const LISTENS: [&str; 13] = [
    "whisper",
    "transcribe",
    "transcription",
    "speech-to-text",
    "speech_to_text",
    "stt",
    "asr",
    "scribe",
    "parakeet",
    "canary",
    "moonshine",
    "sensevoice",
    "speech-recognition",
];
const READS: [&str; 12] = [
    "tts",
    "text-to-speech",
    "text_to_speech",
    "kokoro",
    "piper",
    "orpheus",
    "chatterbox",
    "xtts",
    "bark",
    "parler",
    "cosyvoice",
    "f5-",
];

/// `None`: it does not list its models.
fn models_in(body: &[u8]) -> Option<Models> {
    let body: Value = serde_json::from_slice(body).ok()?;
    let rows = body["data"].as_array().or(body.as_array())?;
    let mut models = Models::default();
    for row in rows {
        let Some(id) = row["id"]
            .as_str()
            .filter(|id| (1..=200).contains(&id.len()))
        else {
            continue;
        };
        let named = row["task"].as_str().unwrap_or(id).to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| named.contains(word));
        // `gpt-4o-mini-tts` reads, `gpt-4o-transcribe` listens.
        let list = match (has(&READS), has(&LISTENS)) {
            (true, false) => &mut models.reading,
            (false, true) => &mut models.listening,
            _ => continue,
        };
        if list.len() < MOST_MODELS && !list.iter().any(|it| it.id == id) {
            list.push(Named {
                id: id.to_string(),
                name: id.to_string(),
            });
        }
    }
    Some(models)
}

pub async fn look(server: &Server<'_>, key: &str) -> Result<(Look, Option<Models>), String> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("iii-voice/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(LOOK_TIMEOUT)
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    let mut request = client.get(format!("{}/models", server.base_url.trim_end_matches('/')));
    if !key.is_empty() {
        crate::config::check_bearer_transport(server.base_url, key)?;
        request = request.bearer_auth(key);
    }
    let mut answer = match request.send().await {
        Ok(answer) if answer.status().is_success() => answer,
        Ok(answer) if answer.status() == StatusCode::UNAUTHORIZED => {
            return Ok((Look::Refused, None));
        }
        Ok(_) => return Ok((Look::Unknown, None)),
        Err(_) => return Ok((Look::Offline, None)),
    };
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = answer.chunk().await {
        body.extend_from_slice(&chunk);
        if body.len() > MOST_LIST_BYTES {
            return Ok((Look::Yes, None));
        }
    }
    Ok((Look::Yes, models_in(&body)))
}

/// A program of this machine that is not there.
pub(crate) fn program_missing(side: Side, says: &str) -> Problem {
    Problem {
        side: Some(side),
        ..Problem::new("program_missing", says, &[WayOut::Choose])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(api_key: &str) -> Server<'_> {
        Server {
            side: Side::Reading,
            base_url: "https://speech.example.com/v1",
            model: "voice-1",
            api_key,
        }
    }

    #[test]
    fn an_address_is_kept_without_a_slash_and_never_with_a_key() {
        assert_eq!(
            checked(" https://speech.example.com/v1/ ").unwrap(),
            "https://speech.example.com/v1"
        );
        assert!(checked("http://192.0.2.7:8000/v1").is_ok());
        for bad in [
            "",
            "speech.example.com",
            "file:///etc/passwd",
            "https://me:secret-tail@example.com/v1",
            "https://example.com/v1?key=secret-tail",
        ] {
            let error = checked(bad).unwrap_err();
            assert!(!error.contains("secret-tail"), "{error}");
        }
    }

    #[test]
    fn a_key_where_a_reference_goes_is_refused_without_repeating_it() {
        for good in ["", " secret://VOICE_READING_KEY ", "env://SPEECH.KEY-1"] {
            assert_eq!(checked_ref(good).unwrap(), good.trim());
        }
        for bad in [
            "sk-secret-tail",
            "secret://",
            "secret://a b",
            "https://secret-tail",
        ] {
            let error = checked_ref(bad).unwrap_err();
            assert!(!error.contains("secret-tail"), "{error}");
        }
    }

    #[test]
    fn what_it_answers_becomes_a_sentence_and_a_way_out() {
        let quota = br#"{"error":{"code":"insufficient_quota","message":"secret-tail"}}"#;
        for (status, key, body, code) in [
            (401, "", &b""[..], "key_missing"),
            (401, "k", b"", "key_refused"),
            (403, "k", b"", "key_permission"),
            (402, "k", b"", "credits_over"),
            (429, "k", quota, "credits_over"),
            (429, "k", b"{}", "rate_limited"),
            (503, "k", b"", "offline"),
            (500, "k", b"secret-tail", "service_failed"),
        ] {
            let status = StatusCode::from_u16(status).unwrap();
            let problem = refused(&server(key), status, body, "It answered 500.");
            assert_eq!(problem.code, code, "{status}");
            assert!(problem.message.contains("speech.example.com"));
            assert!(!problem.to_string().contains("secret-tail"));
            assert_eq!(
                problem.message.contains("It answered"),
                code == "service_failed"
            );
            // It has no page of an account to open.
            assert!(!problem.ways_out.contains(&WayOut::Account));
        }
        assert_eq!(service("https://api.openai.com/v1").name, "OpenAI");
        assert_eq!(service("").name, "Your server");
    }
}
