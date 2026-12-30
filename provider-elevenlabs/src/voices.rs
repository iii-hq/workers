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

use crate::accents;
use crate::answers::{MOST_LIST_BYTES, json, refusal_text};
use crate::errors::{Refusal, refusal, upstream_status};
use crate::speech::{Resolved, resolve};

/// The most the API gives a page.
const PAGE_SIZE: usize = 100;
/// Accounts with more voices than this are searched, not scrolled.
const MAX_PAGES: usize = 10;
/// The router waits 10 seconds: past this, what came so far is the answer.
const DEADLINE: Duration = Duration::from_secs(8);
/// Asked once for each voice, before it speaks.
const HOME_TIMEOUT: Duration = Duration::from_secs(3);
/// What a row of a picker has room for, in characters.
const MOST_NAME: usize = 80;
const MOST_DESCRIPTION: usize = 300;
const MOST_LABEL: usize = 40;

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
    /// Where the voice is from first, as `pt-BR`, when its labels or its first
    /// verified language say so; then the languages ElevenLabs verified it in,
    /// and the one it is labelled with. Its models read the others with it too.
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
    #[serde(default)]
    language: Option<String>,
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
    labels: Option<BTreeMap<String, serde_json::Value>>,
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

/// One line of text a person can read, `most` characters of it: names and
/// descriptions are whatever somebody typed.
fn line(value: &str, most: usize) -> Option<String> {
    // They turn the direction of what follows, or cannot be seen.
    let hidden = |c: &char| {
        matches!(
            c,
            '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{61c}' | '\u{feff}'
        ) || ('\u{202a}'..='\u{202e}').contains(c)
            || ('\u{2060}'..='\u{206f}').contains(c)
    };
    let mut text = String::new();
    let shown = value.chars().filter(|c| !hidden(c));
    for c in shown.map(|c| if c.is_control() { ' ' } else { c }) {
        if !c.is_whitespace() {
            text.push(c);
        } else if !text.is_empty() && !text.ends_with(' ') {
            text.push(' ');
        }
    }
    let text = text.trim_end();
    if text.chars().count() <= most {
        return (!text.is_empty()).then(|| text.to_string());
    }
    let cut: String = text.chars().take(most - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

impl WireVoice {
    /// The country the voice itself is from, as `pt-BR`: what its labels say,
    /// else the first language it was verified in.
    fn home(&self) -> Option<String> {
        let label = |key: &str| self.labels.as_ref()?.get(key)?.as_str();
        let labelled = || accents::labelled(label("language")?, label("accent")?);
        let verified = || {
            let first = self.verified_languages.as_ref()?.first()?;
            let (language, region) = accents::country(first.locale.as_deref()?)?;
            Some(format!("{language}-{region}"))
        };
        labelled().or_else(verified)
    }
}

/// Where the voice `id` is from; `None` when ElevenLabs does not say.
pub(crate) async fn home_of(
    http: &reqwest::Client,
    api_url: &str,
    credential: &str,
    id: &str,
) -> Result<Option<String>, Error> {
    let response = http
        .get(format!("{api_url}/voices/{id}"))
        .header("xi-api-key", credential)
        .timeout(HOME_TIMEOUT)
        .send()
        .await
        .map_err(|e| Error::Handler(format!("provider/upstream: {}", e.without_url())))?;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        let said = refusal_text(response).await;
        return Err(upstream_status(status, &said, credential));
    }
    let voice: WireVoice = json(response, MOST_LIST_BYTES, credential).await?;
    Ok(voice.home())
}

impl From<WireVoice> for ListedVoice {
    fn from(wire: WireVoice) -> Self {
        let home = wire.home();
        let mut labels = wire.labels.unwrap_or_default();
        let mut label = |key: &str| line(labels.remove(key)?.as_str()?, MOST_LABEL);
        let text = |value: Option<String>, most| line(&value?, most);
        let mut languages: Vec<String> = Vec::new();
        let spoken = wire
            .verified_languages
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| text(v.locale, MOST_LABEL).or_else(|| text(v.language, MOST_LABEL)))
            .chain(label("language"));
        for language in home.into_iter().chain(spoken) {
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
        let category = text(wire.category, MOST_LABEL);
        Self {
            name: text(wire.name, MOST_NAME).unwrap_or_else(|| wire.voice_id.clone()),
            id: wire.voice_id,
            languages,
            gender,
            description: text(wire.description, MOST_DESCRIPTION)
                .or_else(|| line(&described, MOST_DESCRIPTION)),
            // A key never travels with it, and a page never loads it in clear.
            preview_url: filled(wire.preview_url).filter(|url| url.starts_with("https://")),
            own: wire.is_owner.or_else(|| match category.as_deref()? {
                "cloned" | "generated" => Some(true),
                "premade" => Some(false),
                // A professional clone may be somebody else's, shared.
                _ => None,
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

/// `Ok(Err(_))`: this address does not have that list.
async fn page(
    http: &reqwest::Client,
    url: &str,
    credential: &str,
    query: &[(&str, String)],
    deadline: Instant,
) -> Result<Result<WirePage, Error>, Error> {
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
    if matches!(status, 400 | 404 | 405 | 422) {
        let said = refusal_text(response).await;
        let error = upstream_status(status, &said, credential);
        return match refusal(status, &said) {
            Refusal::Other => Ok(Err(error)),
            _ => Err(error),
        };
    }
    json(response, MOST_LIST_BYTES, credential).await.map(Ok)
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
            Ok(Err(error)) | Err(error) => return Err(error),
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
        Err(error) => return Err(error),
    }
    Ok(found)
}

pub async fn voices(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &ScaffoldCache,
    req: VoicesRequest,
) -> Result<VoicesResponse, Error> {
    // Somebody is choosing: the voices of the key and the address as they are
    // now, not as they were half a minute ago.
    cache.forget_resolved();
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
    use crate::test_server::{Asked, IN_BUFFERS, Reply, server};
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    fn voice(id: &str) -> serde_json::Value {
        json!({ "voice_id": id, "name": id, "category": "premade" })
    }

    /// The sentence waits for it.
    #[tokio::test]
    async fn a_home_that_nobody_tells_holds_no_sentence() {
        // It takes the call and says nothing.
        let mute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", mute.local_addr().unwrap());
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let asked = home_of(&http, &api, "demo", "Demo0Voice0Id0000001");
        let both = async { tokio::join!(asked, mute.accept()) };
        let both = tokio::time::timeout(HOME_TIMEOUT * 3, both).await;
        let (home, came) = both.expect("in time");
        assert!(home.is_err() && came.is_ok());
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
        let (host, asked) = server(|asked| {
            let path = asked.path.as_str();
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
        assert!(asked[0].path.starts_with("/v2/voices?page_size=100"));
        assert!(asked.iter().all(|asked| asked.key == "test-key"));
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
        assert!(asked.lock().unwrap()[0].path.contains("search=mi+%26+ra"));
    }

    #[tokio::test]
    async fn an_account_with_too_many_voices_says_there_are_more() {
        let (host, asked) = server(|asked| {
            let path = asked.path.as_str();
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
        let (host, _) = server(|asked| {
            let path = asked.path.as_str();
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
        // The check takes any of these for "not at this address" too.
        for status in [404, 405, 400, 422] {
            let answer = move |asked: &Asked| {
                let path = asked.path.as_str();
                if path.ends_with("/v1/voices") || path == "/speech/voices" {
                    (200, json!({ "voices": [voice("a")] }).to_string())
                } else {
                    (status, "{}".to_string())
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

    #[tokio::test]
    async fn a_name_is_one_line_that_fits_a_row() {
        let long = "x".repeat(100_000);
        let rows = json!([
            { "voice_id": "a", "name": " Mi\nra\u{0} \u{202e}(calm)\u{feff} ", "description": "Two\r\n\tlines" },
            { "voice_id": "b", "name": long, "description": long, "category": long,
              "labels": { "gender": long, "accent": 7, "language": ["pt"] },
              "verified_languages": [{ "language": null, "locale": null }, { "language": "pt" }] },
            { "voice_id": "c", "name": "\u{200b}\n", "category": "professional" },
        ]);
        let (host, _) = server(move |_| {
            (
                200,
                json!({ "voices": rows, "has_more": false }).to_string(),
            )
        })
        .await;
        let http = crate::register::http_client();
        let found = list(&http, &format!("{host}/v1"), "test-key", None, soon())
            .await
            .unwrap()
            .voices;
        assert_eq!(found[0].name, "Mi ra (calm)");
        assert_eq!(found[0].description.as_deref(), Some("Two lines"));
        let long = &found[1];
        assert_eq!(long.name.chars().count(), MOST_NAME);
        assert!(long.name.ends_with("x…"));
        let length = |text: &Option<String>| text.as_deref().unwrap().chars().count();
        assert_eq!(length(&long.description), MOST_DESCRIPTION);
        assert_eq!(length(&long.gender), MOST_LABEL);
        // A label that is not a text costs the label, not the voice.
        assert_eq!(long.languages, ["pt"]);
        // Nothing that can be seen: the id stands for the name.
        assert_eq!(found[2].name, "c");
        // Whose it is was not said.
        assert_eq!(found[2].own, None);
    }

    #[tokio::test]
    async fn a_list_without_an_end_is_left() {
        let taken = Arc::new(AtomicUsize::new(0));
        let counter = taken.clone();
        let (host, _) = server(move |_| Reply {
            endless: Some(counter.clone()),
            ..(200, "{\"voices\":[]}".to_string()).into()
        })
        .await;
        let http = crate::register::http_client();
        let error = list(&http, &format!("{host}/v1"), "test-key", None, soon())
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("provider/bad_response"), "{error}");
        assert!(taken.load(Ordering::Relaxed) < MOST_LIST_BYTES + IN_BUFFERS);
    }

    #[tokio::test]
    async fn the_plan_and_a_repeated_key_in_a_refusal() {
        let (host, _) = server(|asked| {
            let said = format!("{} may not", asked.key);
            let body = json!({ "detail": { "code": "voice_access_denied", "message": said } });
            (403, body.to_string())
        })
        .await;
        let http = crate::register::http_client();
        let error = list(&http, &format!("{host}/v1"), "test-key", None, soon())
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("provider/plan_denied"), "{error}");
        assert!(!error.contains("test-key"), "{error}");
    }
}
