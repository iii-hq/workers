//! `provider::elevenlabs::voices`: the voices of the account behind
//! `router::voices::list`, the person's own and cloned ones among them.
//! Walks `GET /v2/voices` page by page; a gateway that has only
//! `GET /v1/voices` answers through that one, which is not paged.
use std::collections::BTreeMap;
use std::time::Duration;

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::provider_scaffold::cache::ScaffoldCache;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::errors::upstream_status;
use crate::speech::{Resolved, resolve};

/// The most the API gives a page.
const PAGE_SIZE: usize = 100;
/// Accounts with more voices than this are searched, not scrolled.
const MAX_PAGES: usize = 10;
/// The router waits 10 seconds: past this, what came so far is the answer.
const DEADLINE: Duration = Duration::from_secs(8);

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct VoicesRequest {
    /// Accepted for the shared contract: a voice here speaks with every model.
    #[serde(default)]
    pub model: Option<String>,
    /// Accepted for the shared contract: the router filters by it.
    #[serde(default)]
    pub language: Option<String>,
    /// Only voices whose name, description, labels or category match.
    #[serde(default)]
    pub search: Option<String>,
}

/// One voice of the account.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct ListedVoice {
    /// The voice id; pass it to `speak` as `voice`.
    pub id: String,
    pub name: String,
    /// The languages ElevenLabs verified the voice in, and the one it is
    /// labelled with. Its models read the others with it too.
    pub languages: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    /// The voice's description, or its labels when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A recorded sample; playing it spends no credits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    /// The account made this voice (cloned, designed or trained it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own: Option<bool>,
    /// `premade`, `cloned`, `generated`, `professional`, ...
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
}

#[derive(Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct VoicesResponse {
    pub voices: Vec<ListedVoice>,
    /// `search` was applied by ElevenLabs, over every voice of the account.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub searched: bool,
    /// The account has more voices than these.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

#[derive(Debug, Deserialize)]
struct WireVerified {
    language: String,
    #[serde(default)]
    locale: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireVoice {
    voice_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    labels: Option<BTreeMap<String, Option<String>>>,
    #[serde(default)]
    preview_url: Option<String>,
    #[serde(default)]
    verified_languages: Option<Vec<WireVerified>>,
    #[serde(default)]
    is_owner: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct WirePage {
    voices: Vec<serde_json::Value>,
    #[serde(default)]
    has_more: bool,
    #[serde(default)]
    next_page_token: Option<String>,
}

fn filled(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

impl From<WireVoice> for ListedVoice {
    fn from(wire: WireVoice) -> Self {
        let mut labels = wire.labels.unwrap_or_default();
        let mut label = |key: &str| filled(labels.remove(key).flatten());
        let mut languages: Vec<String> = Vec::new();
        let spoken = wire
            .verified_languages
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| filled(v.locale).or_else(|| filled(Some(v.language))))
            .chain(label("language"));
        for language in spoken {
            if !languages.iter().any(|l| l.eq_ignore_ascii_case(&language)) {
                languages.push(language);
            }
        }
        let gender = label("gender");
        let described = ["accent", "age", "descriptive", "description", "use_case"]
            .into_iter()
            .filter_map(label)
            .map(|value| value.replace('_', " "))
            .collect::<Vec<_>>()
            .join(", ");
        let category = filled(wire.category);
        Self {
            name: filled(wire.name).unwrap_or_else(|| wire.voice_id.clone()),
            id: wire.voice_id,
            languages,
            gender,
            description: filled(wire.description).or_else(|| filled(Some(described))),
            // A key never travels with it, and a page never loads it in clear.
            preview_url: filled(wire.preview_url).filter(|url| url.starts_with("https://")),
            own: wire.is_owner.or_else(|| {
                category
                    .as_deref()
                    .map(|c| matches!(c, "cloned" | "generated"))
            }),
            category,
        }
    }
}

/// `…/v1` as `…/v2`; `None` for a gateway whose address says no version.
fn paged_url(api_url: &str) -> Option<String> {
    api_url
        .strip_suffix("/v1")
        .map(|base| format!("{base}/v2/voices"))
}

async fn page(
    http: &reqwest::Client,
    url: &str,
    credential: &str,
    query: &[(&str, String)],
    deadline: Instant,
) -> Result<Result<WirePage, u16>, Error> {
    let left = deadline.saturating_duration_since(Instant::now());
    let response = http
        .get(url)
        .header("xi-api-key", credential)
        .query(query)
        .timeout(left)
        .send()
        .await
        .map_err(|e| {
            Error::Handler(format!(
                "provider/upstream: voices fetch failed: {}",
                e.without_url()
            ))
        })?;
    let status = response.status().as_u16();
    if status == 404 {
        return Ok(Err(status));
    }
    if !(200..300).contains(&status) {
        let body = response.text().await.unwrap_or_default();
        return Err(upstream_status(status, &body));
    }
    response.json().await.map(Ok).map_err(|e| {
        Error::Handler(format!(
            "provider/bad_response: voices list: {}",
            e.without_url()
        ))
    })
}

/// Every voice of the account, or those `search` finds.
async fn list(
    http: &reqwest::Client,
    api_url: &str,
    credential: &str,
    search: Option<&str>,
    deadline: Instant,
) -> Result<VoicesResponse, Error> {
    let mut found = VoicesResponse::default();
    let mut seen = std::collections::HashSet::new();
    let mut keep = |found: &mut VoicesResponse, voices: Vec<serde_json::Value>| {
        found.voices.extend(
            voices
                .into_iter()
                .filter_map(|v| serde_json::from_value::<WireVoice>(v).ok())
                .filter(|v| !v.voice_id.is_empty() && seen.insert(v.voice_id.clone()))
                .map(ListedVoice::from),
        );
    };
    let mut token: Option<String> = None;
    for number in 0..MAX_PAGES {
        let Some(url) = paged_url(api_url) else { break };
        let mut query = vec![
            ("page_size", PAGE_SIZE.to_string()),
            ("include_total_count", "false".to_string()),
        ];
        query.extend(search.map(|s| ("search", s.to_string())));
        query.extend(token.take().map(|t| ("next_page_token", t)));
        let reply = match page(http, &url, credential, &query, deadline).await {
            Ok(Ok(reply)) => reply,
            // This address has no v2: the list below answers.
            Ok(Err(_)) if number == 0 => break,
            // The first pages are worth more than an error about a later one.
            Ok(Err(_)) | Err(_) if number > 0 => {
                found.more = true;
                return Ok(found);
            }
            Ok(Err(status)) => return Err(upstream_status(status, "")),
            Err(error) => return Err(error),
        };
        found.searched = search.is_some();
        keep(&mut found, reply.voices);
        found.more = reply.has_more;
        token = filled(reply.next_page_token);
        if !reply.has_more || token.is_none() {
            return Ok(found);
        }
        if number + 1 == MAX_PAGES {
            return Ok(found);
        }
    }
    match page(
        http,
        &format!("{api_url}/voices"),
        credential,
        &[],
        deadline,
    )
    .await?
    {
        Ok(reply) => keep(&mut found, reply.voices),
        Err(status) => return Err(upstream_status(status, "")),
    }
    Ok(found)
}

pub async fn voices(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &ScaffoldCache,
    req: VoicesRequest,
) -> Result<VoicesResponse, Error> {
    let Resolved {
        credential,
        api_url,
    } = resolve(iii, cache).await?;
    let search = filled(req.search);
    list(
        http,
        &api_url,
        &credential,
        search.as_deref(),
        Instant::now() + DEADLINE,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Answers as the public API documents, from `answer(path and query)`;
    /// keeps the request lines and whether each brought the key.
    async fn server(
        answer: impl Fn(&str) -> (u16, String) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<(String, bool)>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut head = Vec::new();
                let mut buffer = [0u8; 4096];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buffer).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => head.extend_from_slice(&buffer[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let path = head.split(' ').nth(1).unwrap_or_default().to_string();
                let key = head.to_ascii_lowercase().contains("xi-api-key: test-key");
                log.lock().unwrap().push((path.clone(), key));
                let (status, body) = answer(&path);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        (host, asked)
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    fn voice(id: &str) -> serde_json::Value {
        json!({ "voice_id": id, "name": id, "category": "premade" })
    }

    #[test]
    fn a_cloned_voice_and_a_premade_one_keep_what_a_picker_shows() {
        let cloned: WireVoice = serde_json::from_value(json!({
            "voice_id": "Demo0Voice0Id0000001", "name": " Mira ", "category": "cloned",
            "description": "Calm, for narration", "is_owner": true,
            "labels": { "gender": "female", "language": "pt", "accent": null },
            "preview_url": "https://example.com/mira.mp3",
            "verified_languages": [
                { "language": "pt", "model_id": "eleven_v3", "locale": "pt-BR" },
                { "language": "en", "model_id": "eleven_v3", "locale": null },
                { "language": "en", "model_id": "eleven_flash_v2_5" }
            ],
            "settings": null, "samples": [{ "sample_id": "s" }]
        }))
        .unwrap();
        assert_eq!(
            serde_json::to_value(ListedVoice::from(cloned)).unwrap(),
            json!({
                "id": "Demo0Voice0Id0000001", "name": "Mira", "languages": ["pt-BR", "en", "pt"],
                "gender": "female", "description": "Calm, for narration",
                "preview_url": "https://example.com/mira.mp3", "own": true, "category": "cloned"
            })
        );
        let premade: WireVoice = serde_json::from_value(json!({
            "voice_id": "Demo0Voice0Id0000002", "category": "premade",
            "labels": { "accent": "british", "age": "middle_aged", "use_case": "narration" },
            "preview_url": "http://example.com/in-clear.mp3"
        }))
        .unwrap();
        let premade = ListedVoice::from(premade);
        assert_eq!(premade.name, "Demo0Voice0Id0000002");
        assert_eq!(
            premade.description.as_deref(),
            Some("british, middle aged, narration")
        );
        assert_eq!(premade.preview_url, None);
        assert_eq!(premade.own, Some(false));
    }

    #[tokio::test]
    async fn every_page_is_read_once_and_a_row_without_an_id_is_skipped() {
        let (host, asked) = server(|path| {
            let body = if path.contains("next_page_token=second") {
                json!({ "voices": [voice("b"), voice("c")], "has_more": false, "next_page_token": null })
            } else {
                json!({ "voices": [voice("a"), { "name": "no id" }, voice("b")],
                        "has_more": true, "next_page_token": "second", "total_count": 3 })
            };
            (200, body.to_string())
        })
        .await;
        let http = crate::register::http_client();
        let found = list(&http, &format!("{host}/v1"), "test-key", None, soon())
            .await
            .unwrap();
        let ids: Vec<&str> = found.voices.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert!(!found.more && !found.searched);
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].0.starts_with("/v2/voices?page_size=100"));
        assert!(asked.iter().all(|(_, key)| *key));
    }

    #[tokio::test]
    async fn a_search_is_made_over_the_whole_account() {
        let (host, asked) = server(|_| {
            (
                200,
                json!({ "voices": [voice("a")], "has_more": false }).to_string(),
            )
        })
        .await;
        let http = crate::register::http_client();
        let found = list(
            &http,
            &format!("{host}/v1"),
            "test-key",
            Some("mi & ra"),
            soon(),
        )
        .await
        .unwrap();
        assert!(found.searched);
        assert!(asked.lock().unwrap()[0].0.contains("search=mi+%26+ra"));
    }

    #[tokio::test]
    async fn an_account_with_too_many_voices_says_there_are_more() {
        let (host, asked) = server(|path| {
            (
                200,
                json!({ "voices": [voice(path)], "has_more": true, "next_page_token": path.len().to_string() })
                    .to_string(),
            )
        })
        .await;
        let http = crate::register::http_client();
        let found = list(&http, &format!("{host}/v1"), "test-key", None, soon())
            .await
            .unwrap();
        assert!(found.more);
        assert_eq!(asked.lock().unwrap().len(), MAX_PAGES);
    }

    #[tokio::test]
    async fn a_later_page_that_fails_keeps_the_ones_that_came() {
        let (host, _) = server(|path| {
            if path.contains("next_page_token") {
                (500, "{}".into())
            } else {
                (
                    200,
                    json!({ "voices": [voice("a")], "has_more": true, "next_page_token": "t" })
                        .to_string(),
                )
            }
        })
        .await;
        let http = crate::register::http_client();
        let found = list(&http, &format!("{host}/v1"), "test-key", None, soon())
            .await
            .unwrap();
        assert_eq!(found.voices.len(), 1);
        assert!(found.more);
    }

    #[tokio::test]
    async fn an_address_without_the_paged_list_answers_with_the_old_one() {
        let answer = |path: &str| {
            if path.ends_with("/v1/voices") || path == "/speech/voices" {
                (200, json!({ "voices": [voice("a")] }).to_string())
            } else {
                (404, "{}".to_string())
            }
        };
        let (host, asked) = server(answer).await;
        let http = crate::register::http_client();
        for base in [format!("{host}/v1"), format!("{host}/speech")] {
            let found = list(&http, &base, "test-key", Some("a"), soon())
                .await
                .unwrap();
            assert_eq!(found.voices.len(), 1);
            // The router has to look for it: this list takes no search.
            assert!(!found.searched);
        }
        assert_eq!(asked.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_refused_key_is_an_error_with_its_code() {
        let (host, _) = server(|_| {
            (
                401,
                json!({ "detail": { "type": "authentication_error", "code": "invalid_api_key", "message": "Invalid API key" } })
                    .to_string(),
            )
        })
        .await;
        let http = crate::register::http_client();
        let error = list(&http, &format!("{host}/v1"), "test-key", None, soon())
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("provider/auth_expired"), "{error}");
        assert!(!error.contains("test-key"), "{error}");
    }
}
