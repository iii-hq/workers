//! `provider::elevenlabs::check`: what the key may do, for the person who
//! just typed it. ElevenLabs keys carry permissions, none of them given
//! unless chosen, and no request reads them back, so each is asked for with a
//! request that spends nothing: the lists as they are, speech with a request
//! that cannot be carried out (no text, no recording).
//!
//! Their documentation says what a missing permission answers
//! (`missing_permissions`, `insufficient_permissions`). It does not say that
//! the permission is looked at before the rest of the request, so another
//! refusal of such a request proves nothing: that line is `unknown`, and
//! `spend: true` settles it with the smallest real request.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::check::{Check, CheckReply, CheckRequest, CheckState, Credits, Sample};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use serde_json::{Value, json};

use crate::errors::{Refusal, refusal};
use crate::speech::{
    DEFAULT_TRANSCRIBE_MODEL, DEFAULT_VOICE_ID, Resolved, resolve, wav_from_pcm16,
};

/// Where a person edits their keys, from the ElevenLabs help center.
const MANAGE_URL: &str = "https://elevenlabs.io/app/developers/api-keys";
const TIMEOUT: Duration = Duration::from_secs(8);
/// Not the id of any voice.
const NO_VOICE: &str = "iii-key-check";
/// One of their low-price models.
const PROOF_SPEAK_MODEL: &str = "eleven_flash_v2_5";
const PROOF_TEXT: &str = "Hi";
/// Far more than those two letters take.
const MOST_SOUND_BYTES: usize = 512 * 1024;

/// What came of one request.
#[derive(Debug, Clone, PartialEq)]
enum Answer {
    Done(Value),
    /// The permission is missing.
    NotAllowed,
    KeyRefused,
    /// Refused for a reason that is not the permission.
    Refused,
    /// A 403 that names no permission: an address the key does not take, a plan.
    Barred,
    CreditsOver,
    Busy,
    /// It failed on its own, or could not be reached.
    Trouble,
}

fn answer_of(status: u16, body: &str) -> Answer {
    match (refusal(status, body), status) {
        _ if (200..300).contains(&status) => {
            Answer::Done(serde_json::from_str(body).unwrap_or_default())
        }
        (Refusal::Permission, _) => Answer::NotAllowed,
        (Refusal::Key, _) => Answer::KeyRefused,
        (Refusal::Credits, _) => Answer::CreditsOver,
        (_, 403) => Answer::Barred,
        (_, 429) => Answer::Busy,
        (_, s) if s >= 500 => Answer::Trouble,
        _ => Answer::Refused,
    }
}

async fn ask(request: reqwest::RequestBuilder, credential: &str, sound: bool) -> Answer {
    let sent = request
        .header("xi-api-key", credential)
        .timeout(TIMEOUT)
        .send()
        .await;
    let Ok(response) = sent else {
        return Answer::Trouble;
    };
    let status = response.status().as_u16();
    if sound && response.status().is_success() {
        let sound = response.bytes().await.unwrap_or_default();
        let whole = (1..=MOST_SOUND_BYTES).contains(&sound.len());
        return Answer::Done(whole.then(|| BASE64.encode(&sound)).into());
    }
    answer_of(status, &response.text().await.unwrap_or_default())
}

/// The words of one line.
struct Line {
    id: &'static str,
    name: &'static str,
    yes: &'static str,
    no: &'static str,
    how: &'static str,
    proof: Option<&'static str>,
}

const READS: Line = Line {
    id: "reads_aloud",
    name: "Reads aloud",
    yes: "This key may read aloud.",
    no: "This key may not read aloud. The rest works without it.",
    how: "On ElevenLabs' API keys page, edit this key and allow Text to Speech.",
    proof: Some("Reads the word \"Hi\": two characters, paid by your account."),
};
const WRITES: Line = Line {
    id: "writes_speech",
    name: "Writes what you say",
    yes: "This key may write what you say.",
    no: "This key may not write what you say. The rest works without it.",
    how: "On ElevenLabs' API keys page, edit this key and allow Speech to Text.",
    proof: Some("Writes one second of silence: one second of audio, paid by your account."),
};
const VOICES: Line = Line {
    id: "lists_voices",
    name: "Lists your voices",
    yes: "Your voices can be chosen by name.",
    no: "This key may not list your voices. ElevenLabs reads with its own voice until you type the id of another.",
    how: "On ElevenLabs' API keys page, edit this key and set Voices to Read.",
    proof: None,
};
const CREDITS: Line = Line {
    id: "shows_credits",
    name: "Shows your credits",
    yes: "Your credits can be shown here.",
    no: "This key may not show your credits. Everything else works without it.",
    how: "On ElevenLabs' API keys page, edit this key and allow User.",
    proof: None,
};

impl Line {
    fn state(&self, state: CheckState, says: &str) -> Check {
        Check {
            id: self.id.into(),
            name: self.name.into(),
            state,
            says: says.into(),
            how: (state == CheckState::No).then(|| self.how.into()),
            proof: None,
        }
    }

    fn check(&self, answer: &Answer, key_refused: bool) -> Check {
        let unknown = |says| self.state(CheckState::Unknown, says);
        match answer {
            Answer::Done(_) => self.state(CheckState::Yes, self.yes),
            Answer::NotAllowed => self.state(CheckState::No, self.no),
            _ if key_refused => unknown("Not known: ElevenLabs does not accept this key."),
            Answer::Refused if self.proof.is_some() => Check {
                proof: self.proof.map(Into::into),
                ..unknown("ElevenLabs did not refuse it, and says no more until it is used.")
            },
            Answer::Refused => unknown("The address of this provider does not answer this."),
            Answer::KeyRefused | Answer::Barred => unknown(
                "ElevenLabs refused this and named no permission. If the key only works from some addresses, add the one of this engine.",
            ),
            Answer::CreditsOver => {
                unknown("Not known: your ElevenLabs account has no credits left to try it.")
            }
            Answer::Busy => {
                unknown("Not known: ElevenLabs is getting too many requests from your account.")
            }
            Answer::Trouble => unknown("Not known: the engine got no answer from ElevenLabs."),
        }
    }
}

fn signs_in(answers: &[&Answer]) -> Check {
    let line = Line {
        id: "signs_in",
        name: "Signs in",
        yes: "ElevenLabs knows this key.",
        no: "ElevenLabs does not accept this key. It may be mistyped, expired or deleted.",
        how: "Copy the key again from ElevenLabs' API keys page, or create one there.",
        proof: None,
    };
    let any = |wanted: fn(&Answer) -> bool| answers.iter().any(|a| wanted(a));
    // A key that lacks a permission is a key they know.
    if any(|a| {
        matches!(
            a,
            Answer::Done(_) | Answer::NotAllowed | Answer::CreditsOver
        )
    }) {
        line.state(CheckState::Yes, line.yes)
    } else if any(|a| *a == Answer::KeyRefused) {
        line.state(CheckState::No, line.no)
    } else {
        // The first list tells most: speech is refused for its own reasons.
        line.check(answers.first().copied().unwrap_or(&Answer::Trouble), false)
    }
}

fn credits_of(subscription: &Answer) -> Option<Credits> {
    let Answer::Done(body) = subscription else {
        return None;
    };
    let used = body["character_count"].as_u64()?;
    let limit = body["character_limit"].as_u64()?;
    Some(Credits {
        left: limit.saturating_sub(used),
        limit,
        resets_at_ms: body["next_character_count_reset_unix"]
            .as_i64()
            .map(|secs| secs.saturating_mul(1000)),
    })
}

async fn run(http: &reqwest::Client, api_url: &str, credential: &str, spend: bool) -> CheckReply {
    let voices = async {
        let paged = api_url
            .strip_suffix("/v1")
            .map(|base| format!("{base}/v2/voices?page_size=1&include_total_count=false"));
        if let Some(url) = paged {
            let answer = ask(http.get(url), credential, false).await;
            if answer != Answer::Refused {
                return answer;
            }
        }
        ask(http.get(format!("{api_url}/voices")), credential, false).await
    };
    let speech_url = |voice: &str| format!("{api_url}/text-to-speech/{voice}");
    let transcribe = |form| {
        http.post(format!("{api_url}/speech-to-text"))
            .multipart(form)
    };
    let model_only = || reqwest::multipart::Form::new().text("model_id", DEFAULT_TRANSCRIBE_MODEL);
    let (voices, subscription, mut reads, mut writes) = futures::join!(
        voices,
        ask(
            http.get(format!("{api_url}/user/subscription")),
            credential,
            false
        ),
        ask(
            http.post(speech_url(NO_VOICE)).json(&json!({})),
            credential,
            true
        ),
        ask(transcribe(model_only()), credential, false),
    );
    if spend && reads == Answer::Refused {
        let body = json!({ "text": PROOF_TEXT, "model_id": PROOF_SPEAK_MODEL });
        reads = ask(
            http.post(speech_url(DEFAULT_VOICE_ID)).json(&body),
            credential,
            true,
        )
        .await;
    }
    if spend && writes == Answer::Refused {
        let silence = wav_from_pcm16(&[0; 32_000], 16_000);
        let file = reqwest::multipart::Part::bytes(silence).file_name("silence.wav");
        writes = ask(
            transcribe(model_only().part("file", file)),
            credential,
            false,
        )
        .await;
    }
    let signs_in = signs_in(&[&voices, &subscription, &reads, &writes]);
    let refused = signs_in.state == CheckState::No;
    let said = |line: &Line, answer: &Answer| {
        let mut check = line.check(answer, refused);
        if spend && check.proof.take().is_some() {
            check.says = "ElevenLabs refused it for a reason that is not the key.".into();
        }
        check
    };
    CheckReply {
        checks: vec![
            signs_in,
            said(&READS, &reads),
            said(&WRITES, &writes),
            said(&VOICES, &voices),
            said(&CREDITS, &subscription),
        ],
        credits: credits_of(&subscription),
        manage_url: Some(MANAGE_URL.into()),
        sample: match reads {
            // The format they answer in when none is asked for.
            Answer::Done(Value::String(audio_base64)) => Some(Sample {
                audio_base64,
                mime: "audio/mpeg".into(),
            }),
            _ => None,
        },
    }
}

pub async fn check(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &ScaffoldCache,
    req: CheckRequest,
) -> Result<CheckReply, Error> {
    // The key may have been typed a moment ago.
    cache.invalidate();
    let Resolved {
        credential,
        api_url,
    } = resolve(iii, cache).await?;
    Ok(run(http, &api_url, &credential, req.spend.unwrap_or(false)).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{Asked, server};

    fn refused(status: u16, code: &str) -> (u16, String) {
        let body = json!({ "detail": { "type": "error", "code": code, "message": "secret-tail" } });
        (status, body.to_string())
    }

    /// An account whose key has these permissions. `order` false: the request
    /// is looked at before the permission.
    fn account(allowed: &'static [&'static str], order: bool) -> impl Fn(&Asked) -> (u16, String) {
        move |asked: &Asked| {
            let path = asked.path.split('?').next().unwrap_or_default();
            let (permission, whole, done) = match path {
                "/v2/voices" => (
                    "voices_read",
                    true,
                    json!({ "voices": [], "has_more": false }),
                ),
                "/v1/user/subscription" => (
                    "user_read",
                    true,
                    json!({ "tier": "starter", "character_count": 2000, "character_limit": 30000,
                            "next_character_count_reset_unix": 1_800_000_000 }),
                ),
                "/v1/speech-to-text" => (
                    "speech_to_text",
                    asked.body.contains("RIFF"),
                    json!({ "text": "", "words": [] }),
                ),
                _ => ("text_to_speech", asked.body.contains("\"text\""), json!({})),
            };
            let may = allowed.contains(&permission);
            match (may, whole) {
                (false, true) => refused(401, "missing_permissions"),
                (false, false) if order => refused(401, "missing_permissions"),
                (_, false) => refused(422, "invalid_parameters"),
                (true, true) => (200, done.to_string()),
            }
        }
    }

    async fn states(
        answer: impl Fn(&Asked) -> (u16, String) + Send + 'static,
        spend: bool,
    ) -> (CheckReply, [CheckState; 5], Vec<Asked>) {
        let (host, asked) = server(answer).await;
        let http = crate::register::http_client();
        let reply = run(&http, &format!("{host}/v1"), "test-key", spend).await;
        let ids: Vec<&str> = reply.checks.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "signs_in",
                "reads_aloud",
                "writes_speech",
                "lists_voices",
                "shows_credits"
            ]
        );
        for check in &reply.checks {
            assert_eq!(check.how.is_some(), check.state == CheckState::No);
        }
        let text = serde_json::to_string(&reply).unwrap();
        assert!(!text.contains("test-key") && !text.contains("secret-tail"));
        let asked = asked.lock().unwrap().clone();
        assert!(asked.iter().all(|asked| asked.key == "test-key"));
        let states = std::array::from_fn(|i| reply.checks[i].state);
        (reply, states, asked)
    }

    use CheckState::{No, Unknown, Yes};
    const ALL: &[&str] = &[
        "voices_read",
        "user_read",
        "text_to_speech",
        "speech_to_text",
    ];

    #[tokio::test]
    async fn a_key_with_everything_is_checked_for_free_and_says_what_is_left_to_prove() {
        let (reply, states, asked) = states(account(ALL, true), false).await;
        assert_eq!(states, [Yes, Unknown, Unknown, Yes, Yes]);
        assert!(reply.checks[1].proof.is_some() && reply.checks[2].proof.is_some());
        assert_eq!(reply.sample, None);
        assert_eq!(
            reply.credits,
            Some(Credits {
                left: 28_000,
                limit: 30_000,
                resets_at_ms: Some(1_800_000_000_000)
            })
        );
        // Nothing to read and nothing to write: nothing to pay.
        assert_eq!(asked.len(), 4);
        for asked in asked.iter().filter(|a| a.path.contains("speech")) {
            assert!(!asked.body.contains("\"text\"") && !asked.body.contains("RIFF"));
        }
        assert!(!asked.iter().any(|a| a.path.contains(DEFAULT_VOICE_ID)));
    }

    #[tokio::test]
    async fn the_smallest_real_request_settles_it_when_asked_to() {
        let (reply, states, asked) = states(account(ALL, true), true).await;
        assert_eq!(states, [Yes, Yes, Yes, Yes, Yes]);
        assert!(reply.checks.iter().all(|c| c.proof.is_none()));
        // What was paid for can be heard.
        let sample = reply.sample.unwrap();
        assert_eq!(BASE64.decode(sample.audio_base64).unwrap(), b"{}");
        assert_eq!(sample.mime, "audio/mpeg");
        assert_eq!(asked.len(), 6);
        // Also when they look at the request before the permission.
        let only_lists = &["voices_read", "user_read"];
        let (_, free, _) = super::tests::states(account(only_lists, false), false).await;
        assert_eq!(free, [Yes, Unknown, Unknown, Yes, Yes]);
        let (_, paid, _) = super::tests::states(account(only_lists, false), true).await;
        assert_eq!(paid, [Yes, No, No, Yes, Yes]);
    }

    #[tokio::test]
    async fn a_missing_permission_is_a_no_with_the_way_to_give_it_and_the_key_still_signs_in() {
        let (reply, states, asked) = states(account(&["text_to_speech"], true), true).await;
        assert_eq!(states, [Yes, Yes, No, No, No]);
        assert_eq!(reply.credits, None);
        assert!(
            reply.checks[2]
                .how
                .as_deref()
                .unwrap()
                .contains("Speech to Text")
        );
        // What was refused is not tried again with a request that spends.
        assert_eq!(asked.len(), 5);
    }

    #[tokio::test]
    async fn a_refused_key_is_one_no_and_the_rest_is_not_known() {
        for status in [401, 400] {
            let (_, states, _) = states(move |_| refused(status, "invalid_api_key"), true).await;
            assert_eq!(states, [No, Unknown, Unknown, Unknown, Unknown]);
        }
    }

    #[tokio::test]
    async fn what_nobody_could_tell_is_never_a_no() {
        for (status, code) in [
            (403, "forbidden"),
            (429, "rate_limit_exceeded"),
            (500, "internal_server_error"),
            (404, "not_found"),
        ] {
            let (reply, states, _) = states(move |_| refused(status, code), true).await;
            assert_eq!(states, [Unknown; 5], "{status}");
            assert!(reply.checks.iter().all(|c| c.proof.is_none()), "{status}");
        }
        let http = crate::register::http_client();
        let reply = run(&http, "http://127.0.0.1:9/v1", "test-key", false).await;
        assert!(reply.checks.iter().all(|c| c.state == Unknown));
        // Out of credits: the key is fine, and cannot be tried.
        let (_, broke, _) = states(|_| refused(402, "insufficient_credits"), true).await;
        assert_eq!(broke, [Yes, Unknown, Unknown, Unknown, Unknown]);
    }
}
