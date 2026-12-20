//! How `voice::speak` reads with a preset: which preset a call means, and
//! walking its chain under the preset's fallback policy. Both are pure over
//! the settings record and an `attempt` function, so the rules are tested
//! without an engine.

use std::future::Future;

use crate::speech_settings::{ChainEntry, Fallback, Place, Preset, SpeechSettings};

/// The preset a call resolved to, and the language it was chosen for.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub preset: String,
    /// The caller's language, else the configured language it was detected
    /// as or defaulted to.
    pub language: Option<String>,
}

/// What a `voice::speak` call asked for that bears on the preset.
#[derive(Debug, Default, Clone, Copy)]
pub struct Ask<'a> {
    pub preset: Option<&'a str>,
    pub voice: Option<&'a str>,
    pub language: Option<&'a str>,
}

fn given(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// Pick the preset for `text`:
///
/// 1. `preset` when given (with `voice` too is an error: one or the other);
/// 2. a `voice` without a preset keeps the configured backend, as before;
/// 3. the language's preset: the caller's language, else the language the
///    text is detected as among those that have a preset, else the only such
///    language, else `default_language`;
/// 4. otherwise none, and the configured backend answers as before.
pub fn resolve(
    settings: &SpeechSettings,
    ask: Ask<'_>,
    text: &str,
) -> Result<Option<Resolved>, String> {
    let language = given(ask.language);
    if let Some(preset) = given(ask.preset) {
        if given(ask.voice).is_some() {
            return Err("pass preset or voice, not both".to_string());
        }
        if !settings.presets.contains_key(preset) {
            return Err(format!(
                "no preset `{preset}`; voice::presets::list lists them"
            ));
        }
        return Ok(Some(Resolved {
            preset: preset.to_string(),
            language: language.map(str::to_string),
        }));
    }
    if given(ask.voice).is_some() || settings.presets.is_empty() {
        return Ok(None);
    }
    let speaking: Vec<&str> = settings
        .languages
        .iter()
        .filter(|(_, l)| l.speak.is_some())
        .map(|(k, _)| k.as_str())
        .collect();
    let key = match language {
        Some(tag) => settings.language_key(tag),
        None if speaking.len() > 1 => crate::language::detect(text, speaking.iter().copied()),
        None => speaking.first().copied(),
    };
    let preset_of = |key: &str| settings.languages.get(key).and_then(|l| l.speak.clone());
    let default = settings.default_language.as_deref();
    let chosen = key
        .and_then(|k| preset_of(k).map(|p| (p, k)))
        .or_else(|| default.and_then(|k| preset_of(k).map(|p| (p, k))));
    Ok(chosen.map(|(preset, key)| Resolved {
        preset,
        language: Some(language.unwrap_or(key).to_string()),
    }))
}

/// The entry that answered, by its place in the chain.
#[derive(Debug)]
pub struct Walked<T> {
    pub output: T,
    pub index: usize,
    /// An entry was tried and failed before this one.
    pub fell_back: bool,
}

/// Try the preset's entries in order with `attempt`. Entries marked
/// `where: device` are a client's to render and are skipped. Under
/// `fallback: fail` only the first entry tried counts: its failure is the
/// call's. Every failure is named in the error when nothing answers.
pub async fn walk<T, F, Fut>(id: &str, preset: &Preset, mut attempt: F) -> Result<Walked<T>, String>
where
    F: FnMut(&ChainEntry) -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let mut failures: Vec<String> = Vec::new();
    for (index, entry) in preset.chain.iter().enumerate() {
        if entry.place == Some(Place::Device) {
            continue;
        }
        match attempt(entry).await {
            Ok(output) => {
                return Ok(Walked {
                    output,
                    index,
                    fell_back: !failures.is_empty(),
                });
            }
            Err(e) => {
                let name = match entry.voice.as_deref() {
                    Some(voice) => format!("{} / {voice}", entry.model),
                    None => entry.model.clone(),
                };
                failures.push(format!("{name}: {e}"));
                if preset.fallback == Fallback::Fail {
                    return Err(format!(
                        "preset `{id}` failed and does not fall back: {}",
                        failures.join("; ")
                    ));
                }
            }
        }
    }
    if failures.is_empty() {
        return Err(format!(
            "preset `{id}` has no entry the engine can render (every entry is where: device)"
        ));
    }
    Err(format!(
        "every entry of preset `{id}` failed: {}",
        failures.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings() -> SpeechSettings {
        serde_json::from_value(json!({
            "languages": {
                "en": { "speak": "english" },
                "de": { "speak": "deutsch" },
                "fr": {}
            },
            "presets": {
                "english": { "chain": [
                    { "model": "a", "voice": "A" },
                    { "model": "device-only", "where": "device" },
                    { "model": "b" },
                    { "model": "c" }
                ] },
                "deutsch": { "chain": [ { "model": "d" } ] },
                "strict": { "chain": [
                    { "model": "x", "where": "device" },
                    { "model": "a" },
                    { "model": "b" }
                ], "fallback": "fail" }
            }
        }))
        .unwrap()
    }

    fn resolved(preset: &str, language: Option<&str>) -> Option<Resolved> {
        Some(Resolved {
            preset: preset.into(),
            language: language.map(str::to_string),
        })
    }

    #[test]
    fn a_given_preset_wins_and_must_exist() {
        let s = settings();
        let ask = Ask {
            preset: Some("strict"),
            ..Ask::default()
        };
        assert_eq!(resolve(&s, ask, "Hallo").unwrap(), resolved("strict", None));
        let ask = Ask {
            preset: Some("nope"),
            ..Ask::default()
        };
        assert!(resolve(&s, ask, "x").unwrap_err().contains("nope"));
        let ask = Ask {
            preset: Some("strict"),
            voice: Some("v"),
            ..Ask::default()
        };
        assert!(resolve(&s, ask, "x").unwrap_err().contains("not both"));
    }

    #[test]
    fn a_voice_without_a_preset_and_an_empty_record_keep_the_old_path() {
        let ask = Ask {
            voice: Some("Samantha"),
            ..Ask::default()
        };
        assert_eq!(resolve(&settings(), ask, "Hi").unwrap(), None);
        assert_eq!(
            resolve(&SpeechSettings::default(), Ask::default(), "Hi").unwrap(),
            None
        );
    }

    #[test]
    fn the_language_picks_the_preset() {
        let s = settings();
        let ask = Ask {
            language: Some("de-AT"),
            ..Ask::default()
        };
        assert_eq!(
            resolve(&s, ask, "x").unwrap(),
            resolved("deutsch", Some("de-AT"))
        );
        let ask = Ask {
            language: Some("fr"),
            ..Ask::default()
        };
        assert_eq!(resolve(&s, ask, "x").unwrap(), None);
    }

    #[test]
    fn the_language_is_detected_when_several_have_presets() {
        let s = settings();
        assert_eq!(
            resolve(
                &s,
                Ask::default(),
                "Der Build ist fertig und drei Tests sind fehlgeschlagen."
            )
            .unwrap(),
            resolved("deutsch", Some("de"))
        );
        assert_eq!(
            resolve(
                &s,
                Ask::default(),
                "The build finished and three tests failed."
            )
            .unwrap(),
            resolved("english", Some("en"))
        );
    }

    #[test]
    fn the_default_language_covers_what_cannot_be_detected() {
        let mut s = settings();
        assert_eq!(resolve(&s, Ask::default(), "1234").unwrap(), None);
        s.default_language = Some("en".into());
        assert_eq!(
            resolve(&s, Ask::default(), "1234").unwrap(),
            resolved("english", Some("en"))
        );
        let ask = Ask {
            language: Some("fr"),
            ..Ask::default()
        };
        assert_eq!(
            resolve(&s, ask, "x").unwrap(),
            resolved("english", Some("fr"))
        );
    }

    #[test]
    fn one_language_with_a_preset_needs_no_detection() {
        let mut s = settings();
        s.languages.remove("de");
        assert_eq!(
            resolve(&s, Ask::default(), "Bonjour tout le monde").unwrap(),
            resolved("english", Some("en"))
        );
    }

    async fn run(preset: &str, failing: &[&str]) -> (Result<Walked<String>, String>, Vec<String>) {
        let s = settings();
        let mut tried = Vec::new();
        let result = walk(preset, &s.presets[preset], |entry| {
            tried.push(entry.model.clone());
            let fails = failing.contains(&entry.model.as_str());
            let model = entry.model.clone();
            async move {
                if fails {
                    Err("down".to_string())
                } else {
                    Ok(model)
                }
            }
        })
        .await;
        (result, tried)
    }

    #[tokio::test]
    async fn the_first_entry_that_answers_wins() {
        let (result, tried) = run("english", &[]).await;
        let walked = result.unwrap();
        assert_eq!(
            (walked.output.as_str(), walked.index, walked.fell_back),
            ("a", 0, false)
        );
        assert_eq!(tried, ["a"]);
    }

    #[tokio::test]
    async fn a_chain_falls_back_past_failures_and_device_entries() {
        let (result, tried) = run("english", &["a"]).await;
        let walked = result.unwrap();
        assert_eq!(
            (walked.output.as_str(), walked.index, walked.fell_back),
            ("b", 2, true)
        );
        assert_eq!(tried, ["a", "b"]);
    }

    #[tokio::test]
    async fn a_failing_chain_names_every_failure() {
        let (result, tried) = run("english", &["a", "b", "c"]).await;
        let err = result.unwrap_err();
        assert!(
            err.contains("a / A: down") && err.contains("c: down"),
            "{err}"
        );
        assert_eq!(tried, ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn fail_tries_only_the_first_entry_the_engine_can_render() {
        let (result, tried) = run("strict", &["a"]).await;
        assert!(result.unwrap_err().contains("does not fall back"));
        assert_eq!(tried, ["a"]);
        let (result, _) = run("strict", &[]).await;
        assert_eq!(result.unwrap().output, "a");
    }

    #[tokio::test]
    async fn a_chain_of_device_entries_says_so() {
        let preset: Preset =
            serde_json::from_value(json!({ "chain": [ { "model": "x", "where": "device" } ] }))
                .unwrap();
        let err = walk("p", &preset, |_| async { Ok::<_, String>(()) })
            .await
            .unwrap_err();
        assert!(err.contains("where: device"), "{err}");
    }
}
