use super::*;
use serde_json::json;

fn timing(alignment: serde_json::Value, normalized: serde_json::Value) -> Timing {
    let bytes = serde_json::to_vec(&json!({
        "audio_base64": "YWJj",
        "alignment": alignment,
        "normalized_alignment": normalized
    }))
    .unwrap();
    let (audio, timing) = decode(&bytes, "Hi", "eleven_v3").unwrap();
    assert_eq!(audio, b"abc");
    timing
}

fn aligned(chars: &str) -> serde_json::Value {
    json!({
        "characters": [chars],
        "character_start_times_seconds": [0.1],
        "character_end_times_seconds": [0.5]
    })
}

#[test]
fn a_bad_optional_object_does_not_lose_the_other_alignment() {
    for (original, normalized) in [
        (json!({"characters": false}), aligned("Hi")),
        (aligned("Hi"), json!("broken")),
        (aligned(&"x".repeat(257)), aligned("Hi")),
        (aligned(&"x".repeat(8193)), aligned("Hi")),
    ] {
        let result = timing(original, normalized);
        assert_eq!(result.end, Some(0.5));
        assert_eq!(result.words.unwrap()[0].text, "Hi");
    }
}

#[test]
fn alignment_limits_apply_before_expanding_multi_character_entries() {
    for length in [257, 8193] {
        let result = timing(aligned(&"x".repeat(length)), json!(null));
        assert!(result.words.is_none() && result.end.is_none());
    }
    // Even a small text can normalize into a multi-character entry.
    assert!(
        timing(aligned(&"x".repeat(256)), json!(null))
            .words
            .is_some()
    );
    let padded = json!({"characters": ["Hi"], "character_end_times_seconds": [1.0],
                         "padding": "x".repeat(8193)});
    assert!(timing(padded, json!(null)).end.is_none());
}

#[test]
fn the_first_end_and_first_usable_words_can_come_from_different_alignments() {
    let result = timing(json!({"character_end_times_seconds": [0.7]}), aligned("Hi"));
    assert_eq!(result.end, Some(0.7));
    assert_eq!(result.words.unwrap()[0].end, 0.5);
}

#[test]
fn truncated_original_uses_normalized_word_times_or_omits_words() {
    let partial = json!({
        "characters": ["H", "i"],
        "character_start_times_seconds": [0.0, 0.6],
        "character_end_times_seconds": [0.6]
    });
    let fallback = timing(partial.clone(), aligned("Hi"));
    let words = fallback.words.unwrap();
    assert_eq!((words[0].start, words[0].end), (0.1, 0.5));

    let missing = timing(partial, json!(null));
    assert!(missing.words.is_none());
    assert_eq!(missing.end, Some(0.6));
}

#[test]
fn markup_only_alignment_still_supplies_an_end() {
    let result = timing(aligned("[pause] "), json!(null));
    assert_eq!(result.end, Some(0.5));
    assert!(result.words.is_none());
}

#[tokio::test]
async fn partial_or_malformed_timings_keep_the_recording_and_charge_without_retrying() {
    use crate::speech::synthesis::{SpeakPlan, synthesize};
    use crate::speech::{Resolved, Voices};
    use crate::test_server::{Reply, server};

    for (original, end) in [
        (
            json!({"characters":["H","i"], "character_start_times_seconds":[],
                "character_end_times_seconds":[0.1, 0.2]}),
            Some(0.2),
        ),
        (json!({"characters":false}), None),
        (aligned(&"x".repeat(8193)), None),
    ] {
        let (host, requests) = server(move |_| Reply {
            character_cost: Some("2"),
            ..(
                200,
                json!({
                    "audio_base64": "YWJj",
                    "alignment": original,
                    "normalized_alignment": {"character_end_times_seconds": "unavailable"}
                })
                .to_string(),
            )
                .into()
        })
        .await;
        let resolved = Resolved {
            credential: "test-key".into(),
            api_url: format!("{host}/v1"),
        };
        let plan =
            SpeakPlan::new(serde_json::from_value(json!({"text":"Hi", "words":true})).unwrap())
                .unwrap();
        let out = synthesize(
            &crate::register::http_client(),
            &Voices::default(),
            &resolved,
            plan,
        )
        .await
        .unwrap();
        assert_eq!(requests.lock().unwrap().len(), 1);
        assert_eq!(out.audio_base64, "YWJj");
        assert_eq!(out.characters_billed, Some(2));
        assert_eq!(out.duration_secs, end);
        assert!(out.words.is_none());
    }
}

#[test]
fn the_audio_limit_applies_to_decoded_bytes() {
    assert_eq!(decode_audio("YWI=", 2).unwrap(), b"ab");
    for encoded in ["YWJj", "YWJjZA=="] {
        assert!(
            decode_audio(encoded, 2)
                .unwrap_err()
                .to_string()
                .contains("exceeds")
        );
    }
    // The binary limit, even wrapped as WAV, fits the timestamped path.
    let encoded = (MOST_SOUND_BYTES + 44).div_ceil(3) * 4;
    assert!(words_fit(encoded, &[]));
    assert!(encoded + 2 * MAX_ALIGNMENT_BYTES < MAX_REPLY_BYTES);
}

#[test]
fn optional_words_must_fit_alongside_the_encoded_audio() {
    let words = timing(aligned("Hi"), json!(null)).words.unwrap();
    let room_for_audio = AUDIO_AND_WORDS - serde_json::to_vec(&words).unwrap().len();
    assert!(words_fit(room_for_audio, &words));
    assert!(!words_fit(room_for_audio + 1, &words));
}
