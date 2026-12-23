//! `provider::elevenlabs::check`: what the key may do, for the person who
//! just typed it. ElevenLabs keys carry permissions, none of them given
//! unless chosen, and no request reads them back, so each is asked for with a
//! request that spends nothing: the lists as they are, speech with a request
//! that cannot be carried out (no text, no recording).
//!
//! Their errors page names what a missing permission answers
//! (`insufficient_permissions`; keys have answered `missing_permissions`
//! too). It does not say that the permission is looked at before the rest of
//! the request, so another refusal of such a request proves nothing: that line
//! is `unknown`, and `spend: true` settles it with the smallest real request.
//! An answer that is not one of theirs proves nothing either.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::check::{Check, CheckReply, CheckRequest, CheckState, Credits, Sample};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use serde_json::{Value, json};

use crate::answers::{MOST_LIST_BYTES, is_mp3, up_to};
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
/// Far more than those two letters take, and any answer but a list.
const MOST_SMALL_BYTES: usize = 512 * 1024;

/// What came of one request.
#[derive(Debug, Clone, PartialEq)]
enum Answer {
    Done(Value),
    /// It says it went well, and is not what was asked for: a web page, a
    /// gateway's own answer, one without an end.
    NotTheirs,
    /// The permission is missing.
    NotAllowed,
    /// The account's plan does not include it.
    NotInPlan,
    /// The account has no access to the voice or the model of the request.
    NoAccess,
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

/// What an answer that went well has to be.
#[derive(Clone, Copy)]
enum Wanted {
    Voices,
    Subscription,
    Transcript,
    Sound,
}

impl Wanted {
    fn most(self) -> usize {
        match self {
            Self::Voices => MOST_LIST_BYTES,
            _ => MOST_SMALL_BYTES,
        }
    }

    fn found(self, body: &[u8]) -> Answer {
        if matches!(self, Self::Sound) {
            return match is_mp3(body) {
                true => Answer::Done(BASE64.encode(body).into()),
                false => Answer::NotTheirs,
            };
        }
        let json: Value = serde_json::from_slice(body).unwrap_or_default();
        let theirs = match self {
            Self::Voices => json["voices"].is_array(),
            Self::Subscription => json["tier"].is_string() || json["character_limit"].is_u64(),
            _ => json["text"].is_string(),
        };
        if theirs {
            Answer::Done(json)
        } else {
            Answer::NotTheirs
        }
    }
}

fn refused(status: u16, body: &str) -> Answer {
    match (refusal(status, body), status) {
        (Refusal::Permission, _) => Answer::NotAllowed,
        (Refusal::Plan, _) => Answer::NotInPlan,
        (Refusal::Access, _) => Answer::NoAccess,
        (Refusal::Key, _) => Answer::KeyRefused,
        (Refusal::Credits, _) => Answer::CreditsOver,
        (_, 403) => Answer::Barred,
        (_, 429) => Answer::Busy,
        (_, s) if s >= 500 => Answer::Trouble,
        _ => Answer::Refused,
    }
}

async fn ask(request: reqwest::RequestBuilder, credential: &str, wanted: Wanted) -> Answer {
    // One with a line break in it cannot even be sent.
    let Ok(key) = reqwest::header::HeaderValue::from_str(credential) else {
        return Answer::KeyRefused;
    };
    let sent = request
        .header("xi-api-key", key)
        .timeout(TIMEOUT)
        .send()
        .await;
    let Ok(response) = sent else {
        return Answer::Trouble;
    };
    let status = response.status();
    let Ok((body, whole)) = up_to(response, wanted.most()).await else {
        return Answer::Trouble;
    };
    match status.is_success() {
        true if whole => wanted.found(&body),
        true => Answer::NotTheirs,
        false => refused(status.as_u16(), &String::from_utf8_lossy(&body)),
    }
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
            Answer::NotInPlan => Check {
                how: Some("Choose a plan that includes it on ElevenLabs' site.".into()),
                ..self.state(
                    CheckState::No,
                    "The key is fine. Your ElevenLabs plan does not include this.",
                )
            },
            _ if key_refused => unknown("Not known: ElevenLabs does not accept this key."),
            Answer::Refused if self.proof.is_some() => Check {
                proof: self.proof.map(Into::into),
                ..unknown("ElevenLabs did not refuse it, and says no more until it is used.")
            },
            Answer::Refused => unknown("The address of this provider does not answer this."),
            Answer::NotTheirs => unknown(
                "Not known: what answered is not ElevenLabs. Check the address of this provider.",
            ),
            Answer::NoAccess => unknown(
                "The key is fine. Your ElevenLabs account has no access to the voice or the model this was tried with.",
            ),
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
            Answer::Done(_)
                | Answer::NotAllowed
                | Answer::NotInPlan
                | Answer::NoAccess
                | Answer::CreditsOver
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
            let answer = ask(http.get(url), credential, Wanted::Voices).await;
            if answer != Answer::Refused {
                return answer;
            }
        }
        let whole = http.get(format!("{api_url}/voices"));
        ask(whole, credential, Wanted::Voices).await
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
            Wanted::Subscription
        ),
        ask(
            http.post(speech_url(NO_VOICE)).json(&json!({})),
            credential,
            Wanted::Sound
        ),
        ask(transcribe(model_only()), credential, Wanted::Transcript),
    );
    if spend && reads == Answer::Refused {
        let body = json!({ "text": PROOF_TEXT, "model_id": PROOF_SPEAK_MODEL });
        reads = ask(
            http.post(speech_url(DEFAULT_VOICE_ID))
                .query(&[("output_format", "mp3_44100_128")])
                .json(&body),
            credential,
            Wanted::Sound,
        )
        .await;
    }
    if spend && writes == Answer::Refused {
        let silence = wav_from_pcm16(&[0; 32_000], 16_000);
        let file = reqwest::multipart::Part::bytes(silence).file_name("silence.wav");
        writes = ask(
            transcribe(model_only().part("file", file)),
            credential,
            Wanted::Transcript,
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
            Answer::Done(Value::String(audio_base64)) if spend => Some(Sample {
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
    cache.forget_resolved();
    let Resolved {
        credential,
        api_url,
    } = resolve(iii, cache).await?;
    Ok(run(http, &api_url, &credential, req.spend.unwrap_or(false)).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{Asked, IN_BUFFERS, Reply, server};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The first bytes of an MP3, and what follows is not looked at.
    const MP3: &[u8] = &[0xff, 0xfb, 0x90, 0x64, 0, 0];

    fn refused(status: u16, code: &str) -> (u16, String) {
        let body = json!({ "detail": { "type": "error", "code": code, "message": "secret-tail" } });
        (status, body.to_string())
    }

    /// An account whose key has these permissions. `order` false: the request
    /// is looked at before the permission.
    fn account(allowed: &'static [&'static str], order: bool) -> impl Fn(&Asked) -> Reply {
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
                (false, true) => refused(401, "missing_permissions").into(),
                (false, false) if order => refused(401, "missing_permissions").into(),
                (_, false) => refused(422, "invalid_parameters").into(),
                (true, true) if permission == "text_to_speech" => (200, "audio/mpeg", MP3).into(),
                (true, true) => (200, done.to_string()).into(),
            }
        }
    }

    async fn states<R: Into<Reply>>(
        answer: impl Fn(&Asked) -> R + Send + 'static,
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
        assert_eq!(BASE64.decode(sample.audio_base64).unwrap(), MP3);
        assert_eq!(sample.mime, "audio/mpeg");
        // As small as they were promised: two letters with a low-price model,
        // and one second of silence.
        assert_eq!(asked.len(), 6);
        let paid: Vec<_> = asked
            .iter()
            .filter(|a| a.body.contains("\"text\"") || a.body.contains("RIFF"))
            .collect();
        assert_eq!(paid.len(), 2);
        assert_eq!(
            paid[0].path,
            format!("/v1/text-to-speech/{DEFAULT_VOICE_ID}?output_format=mp3_44100_128")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&paid[0].body).unwrap(),
            json!({ "text": "Hi", "model_id": "eleven_flash_v2_5" })
        );
        assert_eq!(paid[1].path, "/v1/speech-to-text");
        let silence = paid[1].body.matches('\0').count();
        assert!((32_000..32_100).contains(&silence), "{silence}");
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
        let (_, other, asked) =
            super::tests::states(account(&["speech_to_text"], true), true).await;
        assert_eq!(other, [Yes, No, Yes, No, No]);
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
        // A key with a line break in it is never sent, and is not a trouble of theirs.
        let reply = run(&http, "http://127.0.0.1:9/v1", "test\nkey", false).await;
        assert_eq!(reply.checks[0].state, No);
        // Out of credits: the key is fine, and cannot be tried.
        let (_, broke, _) = states(|_| refused(402, "insufficient_credits"), true).await;
        assert_eq!(broke, [Yes, Unknown, Unknown, Unknown, Unknown]);
    }

    #[tokio::test]
    async fn an_address_without_the_paged_list_is_asked_for_the_old_one() {
        let answer = |asked: &Asked| match asked.path.starts_with("/v2/") {
            true => refused(404, "not_found").into(),
            false if asked.path == "/v1/voices" => {
                Reply::from((200, json!({ "voices": [] }).to_string()))
            }
            false => account(ALL, true)(asked),
        };
        let (_, states, _) = states(answer, false).await;
        assert_eq!(states[3], Yes);
    }

    #[tokio::test]
    async fn what_the_plan_does_not_allow_is_not_the_keys_fault() {
        for code in ["subscription_required", "feature_not_available"] {
            let answer = move |asked: &Asked| match asked.path.contains("speech-to-text") {
                true => refused(403, code).into(),
                false => account(ALL, true)(asked),
            };
            let (reply, states, _) = states(answer, true).await;
            assert_eq!(states, [Yes, Yes, No, Yes, Yes], "{code}");
            assert!(reply.checks[2].says.contains("plan"));
            assert!(reply.checks[2].how.as_deref().unwrap().contains("plan"));
        }
        for code in ["voice_access_denied", "model_access_denied"] {
            let (reply, states, _) = states(move |_| refused(403, code), true).await;
            // Only what was tried is out of reach: nobody knows about the rest.
            assert_eq!(states, [Yes, Unknown, Unknown, Unknown, Unknown], "{code}");
            assert!(reply.checks[1].says.starts_with("The key is fine."));
        }
    }

    #[tokio::test]
    async fn an_answer_that_is_not_theirs_is_never_a_yes_nor_a_sound() {
        let page: &[u8] = b"<!doctype html><title>Sign in</title>";
        // The last begins as a page in UTF-16 does.
        for body in [page, b"", b"{}", b"null", b"\xff\xfe<\0h\0t\0"] {
            for spend in [false, true] {
                let answer = move |_: &Asked| (200, "audio/mpeg", body);
                let (reply, states, _) = states(answer, spend).await;
                assert_eq!(states, [Unknown; 5], "{body:?}");
                assert_eq!(reply.sample, None);
                assert!(reply.checks[0].says.contains("Check the address"));
            }
        }
        // Sound nobody paid for is not something to be heard.
        let (reply, ..) = states(|_: &Asked| (200, "audio/mpeg", MP3), false).await;
        assert_eq!(reply.sample, None);
    }

    #[tokio::test]
    async fn an_answer_without_an_end_is_left() {
        let taken = Arc::new(AtomicUsize::new(0));
        let counter = taken.clone();
        let answer = move |asked: &Asked| Reply {
            endless: (!asked.path.contains("voices")).then(|| counter.clone()),
            ..account(ALL, true)(asked)
        };
        let (_, states, asked) = states(answer, true).await;
        assert_eq!(states[3], Yes);
        assert_eq!(states[4], Unknown);
        let most = asked.len() * MOST_SMALL_BYTES + IN_BUFFERS;
        assert!(taken.load(Ordering::Relaxed) < most);
    }
}
