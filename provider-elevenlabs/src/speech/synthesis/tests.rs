use super::*;
use crate::test_server::{Reply, server};
use llm_router::speech::SpokenWord;

fn connection(host: &str) -> Resolved {
    Resolved {
        credential: "test-key".into(),
        api_url: format!("{host}/v1"),
    }
}

async fn run(host: &str, plan: SpeakPlan) -> Result<SpeakResponse, Error> {
    synthesize(
        &crate::register::http_client(),
        &Voices::default(),
        &connection(host),
        plan,
    )
    .await
}

fn request(json: serde_json::Value) -> SpeakRequest {
    serde_json::from_value(json).expect("speak request")
}

#[test]
fn earlier_requests_still_parse_and_send_what_they_did() {
    let plan = SpeakPlan::new(request(serde_json::json!({
        "text": " Hello ", "voice": "George", "format": "mp3", "speed": 1.1
    })))
    .unwrap();
    assert!(!plan.words);
    assert_eq!(
        plan.body,
        serde_json::json!({
            "text": "Hello", "model_id": "eleven_multilingual_v2",
            "voice_settings": { "speed": 1.1 }
        })
    );
    let bare = SpeakPlan::new(request(serde_json::json!({ "text": "Hi" }))).unwrap();
    assert!(bare.body.get("voice_settings").is_none());
    // Unset fields may arrive as null (today's router forwards its own
    // optional fields that way).
    let forwarded = SpeakPlan::new(request(serde_json::json!({
        "model": "eleven_v3", "text": "Hi", "voice": null, "format": "mp3",
        "language": "de", "speed": null, "words": null, "voice_settings": null
    })))
    .unwrap();
    assert_eq!(
        forwarded.body,
        serde_json::json!({ "text": "Hi", "model_id": "eleven_v3", "language_code": "de" })
    );
}

/// ElevenLabs answers HTTP 400 to a language with a region.
#[test]
fn a_language_goes_out_without_its_region() {
    let sent = |model: &str, language: &str| {
        let ask = serde_json::json!({ "model": model, "text": "Oi", "language": language });
        let plan = SpeakPlan::new(request(ask)).unwrap();
        plan.body.get("language_code").cloned()
    };
    for tag in ["pt-BR", "pt_BR", " PT-br ", "pt"] {
        assert_eq!(sent("eleven_flash_v2_5", tag), Some("pt".into()), "{tag}");
    }
    assert_eq!(sent("eleven_flash_v2_5", " "), None);
    assert_eq!(sent("eleven_multilingual_v2", "pt-BR"), None);
}

#[test]
fn voice_settings_pass_through_and_their_speed_wins() {
    let plan = SpeakPlan::new(request(serde_json::json!({
        "text": "Hi", "speed": 0.8, "words": true,
        "voice_settings": { "stability": 0.3, "similarity_boost": 0.9,
                            "style": 0.1, "speed": 1.15, "use_speaker_boost": false }
    })))
    .unwrap();
    assert!(plan.words);
    assert_eq!(
        plan.body["voice_settings"],
        serde_json::json!({ "stability": 0.3, "similarity_boost": 0.9,
                                "style": 0.1, "speed": 1.15, "use_speaker_boost": false })
    );
    let partial = SpeakPlan::new(request(serde_json::json!({
        "text": "Hi", "speed": 0.9, "voice_settings": { "stability": 1.0 }
    })))
    .unwrap();
    assert_eq!(
        partial.body["voice_settings"],
        serde_json::json!({ "stability": 1.0, "speed": 0.9 })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_voice_settings_are_refused_before_any_paid_request() {
    use crate::test_bus::Bus;

    let (host, requests) = server(|_| (200, "audio/mpeg", &b"audio"[..])).await;
    let (bus, iii) = Bus::start(&format!("{host}/v1"), Vec::new()).await;
    let http = crate::register::http_client();
    let cache = ScaffoldCache::new();
    let voices = Voices::default();
    for words in [false, true] {
        let req = request(serde_json::json!({
            "text": "Hi", "words": words,
            "voice_settings": {"speed": 1.0, "stabilty": {"private": "do not echo"}}
        }));
        let error = speak(&iii, &http, &cache, &voices, req)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("provider/invalid_input") && error.contains("`stabilty`"),
            "{error}"
        );
        for accepted in [
            "stability",
            "similarity_boost",
            "style",
            "speed",
            "use_speaker_boost",
            "accent",
        ] {
            assert!(error.contains(accepted), "{error}");
        }
        assert!(!error.contains("private") && !error.contains("do not echo"));
    }
    assert_eq!(bus.asked("router::provider::resolve"), 0);
    assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn unknown_settings_with_null_values_are_refused_without_echoing_arbitrary_keys() {
    let req = request(serde_json::json!({
        "text": "Hi", "voice_settings": {"untrusted\ntext": null}
    }));
    let Err(error) = SpeakPlan::new(req) else {
        panic!("accepted an unknown setting")
    };
    assert!(error.to_string().contains("provider/invalid_input"));
    assert!(!error.to_string().contains("untrusted"));
}

fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[tokio::test]
async fn words_use_the_timestamps_endpoint_and_come_back_per_word() {
    let text = "[monotone] Hi you";
    let chars: Vec<String> = text.chars().map(String::from).collect();
    let n = chars.len();
    let pcm = vec![0u8; 32_000 * 2]; // 2 s including trailing silence
    let reply = serde_json::json!({
        "audio_base64": encode(&pcm),
        "alignment": {
            "characters": chars,
            "character_start_times_seconds": (0..n).map(|i| i as f64 / 10.0).collect::<Vec<_>>(),
            "character_end_times_seconds": (0..n).map(|i| (i + 1) as f64 / 10.0).collect::<Vec<_>>(),
        },
        "normalized_alignment": null
    });
    let (host, log) = server(move |_| Reply {
        character_cost: Some("17"),
        ..(200, reply.to_string()).into()
    })
    .await;
    let plan = SpeakPlan::new(request(serde_json::json!({
        "text": text, "model": "eleven_v3", "format": "wav", "words": true,
        "voice_settings": { "stability": 0.4 }
    })))
    .unwrap();
    let out = run(&host, plan).await.unwrap();
    let seen = log.lock().unwrap();
    assert_eq!(
        seen[0].path,
        format!("/v1/text-to-speech/{DEFAULT_VOICE_ID}/with-timestamps?output_format=pcm_16000")
    );
    assert_eq!(seen[0].key, "test-key");
    let sent: serde_json::Value = serde_json::from_str(&seen[0].body).unwrap();
    assert_eq!(sent["text"], text);
    assert_eq!(
        sent["voice_settings"],
        serde_json::json!({ "stability": 0.4 })
    );

    assert_eq!(out.mime, "audio/wav");
    let wav = base64::engine::general_purpose::STANDARD
        .decode(&out.audio_base64)
        .unwrap();
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(out.duration_secs, Some(2.0));
    assert_eq!(out.characters_billed, Some(17));
    let words = out.words.expect("words");
    let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(texts, ["Hi", "you"]);
    assert!((words[0].start - 1.1).abs() < 1e-9);
    assert!((words[1].end - 1.7).abs() < 1e-9);
}

#[tokio::test]
async fn without_words_the_plain_endpoint_returns_raw_audio() {
    let (host, log) = server(|_| (200, "audio/mpeg", &b"not really mp3"[..])).await;
    let plan = SpeakPlan::new(request(serde_json::json!({
        "text": "Hello", "voice": "JBFqnCBsd6RMkjVDRZzb"
    })))
    .unwrap();
    let out = run(&host, plan).await.unwrap();
    assert_eq!(
        log.lock().unwrap()[0].path,
        "/v1/text-to-speech/JBFqnCBsd6RMkjVDRZzb?output_format=mp3_44100_128"
    );
    assert_eq!(out.mime, "audio/mpeg");
    assert_eq!(out.audio_base64, encode(b"not really mp3"));
    // No frames to count and no alignment: no duration rather than a guess.
    assert_eq!(out.duration_secs, None);
    assert_eq!(out.words, None);
    assert_eq!(out.characters_billed, None);
    let wire = serde_json::to_value(&out).unwrap();
    assert!(wire.get("words").is_none() && wire.get("characters_billed").is_none());
}

#[tokio::test]
async fn plain_mp3_uses_the_router_duration_parser() {
    // Ten MPEG-1 Layer III frames at 128 kbps and 44.1 kHz.
    let mut frame = vec![0xff, 0xfb, 0x90, 0x00];
    frame.resize(417, 0);
    let audio = frame.repeat(10);
    let (host, _) = server(move |_| Reply::from((200, "audio/mpeg", audio.as_slice()))).await;
    let plan = SpeakPlan::new(request(serde_json::json!({"text":"Hi"}))).unwrap();
    let out = run(&host, plan).await.unwrap();
    assert!((out.duration_secs.unwrap() - 11_520.0 / 44_100.0).abs() < 1e-9);
}

#[tokio::test]
async fn a_missing_alignment_leaves_words_out_and_errors_keep_their_codes() {
    let reply = serde_json::json!({ "audio_base64": encode(b"opus?"), "alignment": null });
    let (host, _) = server(move |_| (200, reply.to_string())).await;
    let plan = || {
        SpeakPlan::new(request(serde_json::json!({
            "text": "Hello", "format": "opus", "words": true
        })))
        .unwrap()
    };
    let out = run(&host, plan()).await.unwrap();
    assert_eq!(out.words, None);
    assert_eq!(out.duration_secs, None);
    assert_eq!(out.characters_billed, None);
    let (host, _) = server(|asked| {
        (
            422,
            serde_json::json!({
                "detail": {"message": format!("{} stability must be <= 1", asked.key)}
            })
            .to_string(),
        )
    })
    .await;
    let err = run(&host, plan()).await.unwrap_err().to_string();
    assert!(
        err.contains("provider/invalid_input") && err.contains("stability"),
        "{err}"
    );
    assert!(!err.contains("test-key"), "{err}");
}

#[tokio::test]
async fn timestamped_replies_are_bounded_before_decoding() {
    let limit = timestamps::MAX_REPLY_BYTES;
    for size in [limit - 1, limit + 1] {
        let (host, _) = server(move |_| {
            let mut reply = Reply::from((200, r#"{"audio_base64":"YWJj"}"#.to_string()));
            // Pad with valid JSON whitespace so only the wire size changes.
            reply.body.resize(size, b' ');
            reply
        })
        .await;
        let plan = SpeakPlan::new(request(serde_json::json!({"text":"Hi", "words":true}))).unwrap();
        let result = run(&host, plan).await;
        if size < limit {
            assert_eq!(result.unwrap().audio_base64, "YWJj");
        } else {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("provider/bad_response")
                    && error.contains(&format!("larger than {limit} bytes")),
                "{error}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn words_choose_one_endpoint_before_synthesis() {
    use crate::test_bus::Bus;
    use serde_json::json;

    for (domain, config, timed, status) in [
        ("elevenlabs.io", json!({}), true, 200),
        ("api.us.elevenlabs.io", json!({}), true, 200),
        ("other.example", json!({}), false, 200),
        ("elevenlabs.io.example", json!({}), false, 200),
        ("notelevenlabs.io", json!({}), false, 200),
        ("other.example", json!({"word_times": true}), true, 200),
        ("api.elevenlabs.io", json!({}), true, 404),
        ("api.elevenlabs.io", json!({}), true, 405),
    ] {
        let (host, log) = server(move |_| -> Reply {
            if status != 200 {
                return (status, "{}".to_string()).into();
            }
            if !timed {
                return (200, "audio/mpeg", &b"abc"[..]).into();
            }
            let reply = json!({
                "audio_base64": "YWJj",
                "alignment": {
                    "characters": ["H", "i"],
                    "character_start_times_seconds": [0.0, 0.1],
                    "character_end_times_seconds": [0.1, 0.2]
                }
            });
            (200, reply.to_string()).into()
        })
        .await;
        let addr: std::net::SocketAddr = host.strip_prefix("http://").unwrap().parse().unwrap();
        let http = reqwest::Client::builder()
            .no_proxy()
            .resolve(domain, addr)
            .build()
            .unwrap();
        let url = format!("http://{domain}:{}/v1", addr.port());
        let (bus, iii) = Bus::start(&url, Vec::new()).await;
        *bus.config.lock().unwrap() = config;
        let req = request(json!({"text": "Hi", "words": true}));
        let result = speak(&iii, &http, &ScaffoldCache::new(), &Voices::default(), req).await;
        let requests = log.lock().unwrap();
        assert_eq!(requests.len(), 1, "{domain}");
        let endpoint = if timed { "/with-timestamps" } else { "" };
        assert_eq!(
            requests[0].path,
            format!("/v1/text-to-speech/{DEFAULT_VOICE_ID}{endpoint}?output_format=mp3_44100_128"),
            "{domain}"
        );
        if status == 200 {
            let out = result.unwrap();
            assert_eq!(out.audio_base64, "YWJj");
            assert_eq!(out.words.is_some(), timed, "{domain}");
        } else {
            let error = result.unwrap_err().to_string();
            assert!(error.contains(&format!("HTTP {status}")), "{error}");
        }
    }
}

#[tokio::test]
async fn bad_timestamped_audio_is_rejected() {
    for value in ["", "%%%", "test-key"] {
        let (host, _) =
            server(move |_| (200, serde_json::json!({"audio_base64": value}).to_string())).await;
        let plan = SpeakPlan::new(request(serde_json::json!({"text":"Hi", "words":true}))).unwrap();
        let err = run(&host, plan).await.unwrap_err().to_string();
        assert!(
            err.contains("provider/bad_response") && !err.contains("test-key"),
            "{err}"
        );
    }
}

#[tokio::test]
async fn a_voice_name_resolves_before_speaking() {
    let (host, log) = server(|asked| {
        if asked.path == "/v1/voices" {
            return Reply::from((
                200,
                r#"{"voices":[{"voice_id":"abcdefghijABCDEFGHIJ","name":"Sarah - calm"}]}"#
                    .to_string(),
            ));
        }
        Reply {
            character_cost: Some("5"),
            ..(200, "audio/ogg", &b"OggS"[..]).into()
        }
    })
    .await;
    let plan = SpeakPlan::new(request(serde_json::json!({
        "text": "Hello", "voice": "sarah", "format": "ogg"
    })))
    .unwrap();
    let out = run(&host, plan).await.unwrap();
    let seen = log.lock().unwrap();
    assert_eq!(seen[0].path, "/v1/voices");
    assert_eq!(
        seen[1].path,
        "/v1/text-to-speech/abcdefghijABCDEFGHIJ?output_format=opus_48000_64"
    );
    assert_eq!(out.voice, "abcdefghijABCDEFGHIJ");
    assert_eq!(out.mime, "audio/ogg");
    assert_eq!(out.characters_billed, Some(5));
}

#[test]
fn character_cost_is_read_only_when_it_is_a_whole_number() {
    let headers = |v: &str| {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert(CHARACTER_COST_HEADER, v.parse().unwrap());
        h
    };
    assert_eq!(characters_billed(&headers("70")), Some(70));
    assert_eq!(characters_billed(&headers(" 70.0 ")), Some(70));
    assert_eq!(characters_billed(&headers("70.5")), None);
    assert_eq!(characters_billed(&headers("-3")), None);
    assert_eq!(characters_billed(&headers("70.0000000000000001")), None);
    assert_eq!(characters_billed(&headers("18446744073709551616")), None);
    assert_eq!(characters_billed(&reqwest::header::HeaderMap::new()), None);
}

#[tokio::test]
async fn an_alignment_without_times_falls_back_to_the_normalised_one() {
    let reply = serde_json::json!({
        "audio_base64": encode(&[0u8; 3200]),
        "alignment": { "characters": ["H", "i"], "character_start_times_seconds": [],
                       "character_end_times_seconds": [] },
        "normalized_alignment": { "characters": ["H", "i"],
                                  "character_start_times_seconds": [0.0, 0.05],
                                  "character_end_times_seconds": [0.05, 0.1] }
    });
    let (host, _) = server(move |_| (200, reply.to_string())).await;
    let plan = |format: &str| {
        SpeakPlan::new(request(serde_json::json!({
            "text": "Hi", "format": format, "words": true
        })))
        .unwrap()
    };
    let fallback = run(&host, plan("mp3")).await.unwrap();
    assert_eq!(fallback.duration_secs, Some(0.1));
    let out = run(&host, plan("pcm16")).await.unwrap();
    assert_eq!(out.mime, "audio/pcm");
    assert_eq!(out.duration_secs, Some(0.1));
    assert_eq!(
        out.words,
        Some(vec![SpokenWord {
            text: "Hi".into(),
            start: 0.0,
            end: 0.1
        }])
    );
}

#[test]
fn the_size_check_uses_the_speed_sent_to_elevenlabs() {
    let plan = |text: String, speed: f64, nested: f64| {
        SpeakPlan::new(request(serde_json::json!({
            "text": text, "speed": speed, "voice_settings": {"speed": nested}, "words": true
        })))
    };
    assert!(plan("a".repeat(60_000), 1.0, 0.7).is_err());
    assert_eq!(
        plan("a".repeat(32_000), 1.0, 0.7).unwrap().output_format,
        "mp3_44100_64"
    );
    assert_eq!(
        plan("a".repeat(32_000), 0.7, 1.0).unwrap().output_format,
        "mp3_44100_128"
    );
}

#[test]
fn invalid_effective_speed_is_refused_before_estimating_length() {
    for invalid in [-1.0, 0.0, 0.001, 0.699, 1.201] {
        for (speed, nested) in [(invalid, None), (1.0, Some(invalid))] {
            let req = request(serde_json::json!({
                "text": "a".repeat(100), "speed": speed, "voice_settings": {"speed": nested}
            }));
            let Err(error) = SpeakPlan::new(req) else {
                panic!("accepted speed {invalid}")
            };
            let message = error.to_string();
            assert!(
                message.contains("provider/invalid_input: speed")
                    && message.contains("0.7")
                    && message.contains("1.2"),
                "{message}"
            );
        }
    }
}

#[test]
fn inclusive_speed_limits_apply_only_to_the_winning_setting() {
    for limit in [0.7, 1.2] {
        for (speed, nested) in [(limit, None), (0.001, Some(limit))] {
            let plan = SpeakPlan::new(request(serde_json::json!({
                "text": "a".repeat(100), "speed": speed, "voice_settings": {"speed": nested}
            })))
            .unwrap();
            assert_eq!(plan.body["voice_settings"]["speed"], limit);
        }
    }
}

const OWN: &str = "abcdefghijABCDEFGHIJ";

/// What ElevenLabs gets of `asks`, spoken by a voice with `labels`: how often
/// its country was looked up, and each body.
async fn told(labels: &str, asks: &[serde_json::Value]) -> (usize, Vec<serde_json::Value>) {
    let voice = format!(r#"{{"voice_id":"{OWN}","name":"Mira",{labels}}}"#);
    let (host, log) = server(move |asked| {
        if asked.path.starts_with("/v1/voices/") {
            return Reply::from((200, voice.clone()));
        }
        (200, "audio/mpeg", &b"audio"[..]).into()
    })
    .await;
    let (http, voices) = (crate::register::http_client(), Voices::default());
    for ask in asks {
        let mut ask = ask.clone();
        ask["voice"] = OWN.into();
        ask["text"] = "O pedido saiu.".into();
        let plan = SpeakPlan::new(request(ask)).unwrap();
        let out = synthesize(&http, &voices, &connection(&host), plan).await;
        out.expect("spoken");
    }
    let seen = log.lock().unwrap();
    let (looked, spoken): (Vec<_>, Vec<_>) = seen
        .iter()
        .partition(|asked| asked.path == format!("/v1/voices/{OWN}"));
    let body = |asked: &&crate::test_server::Asked| serde_json::from_str(&asked.body).unwrap();
    (looked.len(), spoken.iter().map(body).collect())
}

fn from_brazil(model: &str, language: Option<&str>) -> serde_json::Value {
    let settings = serde_json::json!({ "accent": "pt-BR" });
    serde_json::json!({ "model": model, "language": language, "voice_settings": settings })
}

#[tokio::test]
async fn a_voice_of_no_country_is_told_the_one_asked_for() {
    const DESIGNED: &str = r#""category":"generated","labels":{"language":"pt"}"#;
    let models = ["eleven_v3", "eleven_v4", "eleven_v4_turbo"];
    let asks = models.map(|model| from_brazil(model, Some("pt-BR")));
    let (looked, told) = told(DESIGNED, &asks).await;
    for (model, body) in models.iter().zip(&told) {
        assert_eq!(
            *body,
            serde_json::json!({ "model_id": model, "language_code": "pt",
                "text": "[Brazilian Portuguese accent] O pedido saiu." })
        );
    }
    assert_eq!((looked, told.len()), (1, 3), "one look for each voice");
}

#[tokio::test]
async fn nobody_reads_the_country_aloud_nor_pays_for_one_that_was_not_asked() {
    let mut asks = Vec::new();
    // Models that would say the words between the brackets.
    for model in [
        "eleven_multilingual_v2",
        "eleven_flash_v2_5",
        "eleven_turbo_v2_5",
    ] {
        asks.push(from_brazil(model, Some("pt-BR")));
    }
    // A text in English, and one of which nobody knows the country's words.
    asks.push(from_brazil("eleven_v3", Some("en")));
    let nowhere = serde_json::json!({ "accent": "pt-XX" });
    asks.push(serde_json::json!({ "model": "eleven_v3", "voice_settings": nowhere }));
    // A region that merely came with the language.
    asks.push(serde_json::json!({ "model": "eleven_v3", "language": "pt-BR" }));
    let (looked, told) = told(r#""labels":{"language":"pt"}"#, &asks).await;
    assert_eq!((looked, told.len()), (0, asks.len()));
    for body in told {
        assert_eq!(body["text"], "O pedido saiu.", "{body}");
        assert!(body.get("voice_settings").is_none(), "{body}");
    }
}

#[tokio::test]
async fn only_a_voice_from_there_is_left_alone() {
    let from =
        |locale: &str| format!(r#""verified_languages":[{{"language":"pt","locale":"{locale}"}}]"#);
    for (labels, left_alone) in [
        (
            r#""labels":{"language":"pt","accent":"brazilian"}"#.to_string(),
            true,
        ),
        (
            r#""labels":{"language":"pt","accent":"european"}"#.to_string(),
            false,
        ),
        (from("pt-BR"), true),
        (from("pt-PT"), false),
        (r#""labels":null"#.to_string(), false),
    ] {
        let (_, told) = told(&labels, &[from_brazil("eleven_v3", None)]).await;
        let text = told[0]["text"].as_str().unwrap();
        assert_eq!(!text.starts_with("[Brazilian"), left_alone, "{labels}");
    }
}

#[tokio::test]
async fn a_voice_that_may_not_be_looked_up_is_told_and_asked_for_once() {
    let (host, log) = server(|asked| {
        if asked.path.starts_with("/v1/voices/") {
            return Reply::from((401, r#"{"detail":{"status":"missing_permissions"}}"#.into()));
        }
        (200, "audio/mpeg", &b"audio"[..]).into()
    })
    .await;
    let (http, voices) = (crate::register::http_client(), Voices::default());
    for _ in 0..3 {
        let mut ask = from_brazil("eleven_v3", Some("pt"));
        ask["voice"] = OWN.into();
        ask["text"] = "Oi".into();
        let plan = SpeakPlan::new(request(ask)).unwrap();
        let out = synthesize(&http, &voices, &connection(&host), plan).await;
        out.expect("spoken all the same");
    }
    let seen = log.lock().unwrap();
    let looked = seen.iter().filter(|a| a.path.starts_with("/v1/voices/"));
    assert_eq!(looked.count(), 1);
    let told = seen.iter().filter(|a| a.body.contains("[Brazilian"));
    assert_eq!(told.count(), 3);
}

/// Its words, their times and the text are the caller's; the charge is what
/// ElevenLabs says, tag and all.
#[tokio::test]
async fn the_country_is_not_a_word_of_the_text() {
    let sent = "[Brazilian Portuguese accent] Oi, Mira";
    let chars: Vec<String> = sent.chars().map(String::from).collect();
    let n = chars.len();
    let reply = serde_json::json!({
        "audio_base64": encode(&[0u8; 3200]),
        "alignment": {
            "characters": chars,
            "character_start_times_seconds": (0..n).map(|i| i as f64 / 10.0).collect::<Vec<_>>(),
            "character_end_times_seconds": (0..n).map(|i| (i + 1) as f64 / 10.0).collect::<Vec<_>>(),
        }
    });
    let (host, _) = server(move |_| Reply {
        character_cost: Some("21"),
        ..(200, reply.to_string()).into()
    })
    .await;
    let mut ask = from_brazil("eleven_v3", Some("pt"));
    ask["text"] = "Oi, Mira".into();
    ask["words"] = true.into();
    let out = run(&host, SpeakPlan::new(request(ask)).unwrap())
        .await
        .unwrap();
    let words = out.words.expect("words");
    let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(texts, ["Oi,", "Mira"]);
    assert!((words[0].start - 3.0).abs() < 1e-9, "{words:?}");
    assert_eq!(out.characters_billed, Some(21));
}
