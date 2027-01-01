//! The local recognizer against real audio. Needs the default model on disk:
//! set `VOICE_TEST_MODELS_DIR` to a models directory that already holds
//! `zipformer-en-20m/` (or let the test download it by setting
//! `VOICE_TEST_DOWNLOAD=1`). Skipped otherwise, so CI stays offline.

use std::path::PathBuf;

use voice::audio;
use voice::config::{SttBackend, WorkerConfig};
use voice::engine::Engine;

/// One Whisper runs in a process at a time, and getting ready doesn't wait for
/// another test's.
static WHISPER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn models_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("VOICE_TEST_MODELS_DIR") {
        return Some(PathBuf::from(dir));
    }
    std::env::var_os("VOICE_TEST_DOWNLOAD").map(|_| std::env::temp_dir().join("voice-test-models"))
}

/// A synthetic clip: 1.2 s of room tone, a 440 Hz tone burst, more room tone.
/// The recognizer must not invent words from it, and must not fail on it.
fn tone_clip() -> Vec<f32> {
    let mut out = Vec::new();
    let mut seed: u32 = 7;
    let mut noise = |amp: f32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        ((seed % 2001) as f32 - 1000.0) / 1000.0 * amp
    };
    for _ in 0..19_200 {
        out.push(noise(0.002));
    }
    for i in 0..8_000 {
        out.push((i as f32 * 440.0 * std::f32::consts::TAU / 16_000.0).sin() * 0.3);
    }
    for _ in 0..16_000 {
        out.push(noise(0.002));
    }
    out
}

#[tokio::test]
async fn the_local_engine_loads_and_transcribes() {
    let Some(dir) = models_dir() else {
        eprintln!("skipping: set VOICE_TEST_MODELS_DIR or VOICE_TEST_DOWNLOAD=1");
        return;
    };
    let cfg = WorkerConfig {
        models_dir: dir.to_string_lossy().into_owned(),
        ..WorkerConfig::default()
    };
    let engine = Engine::new();
    let loaded = engine
        .ensure_loaded(&cfg)
        .await
        .expect("model downloads and loads");
    assert!(loaded.load_ms < 30_000);
    assert!(engine.look(&cfg).await.is_some());

    let (transcript, backend, model) = engine
        .transcribe(&cfg, tone_clip(), None)
        .await
        .expect("transcribes");
    assert_eq!(backend, "local");
    assert!(
        model == cfg.stt.model || model == cfg.stt.final_model,
        "unexpected model {model}"
    );
    assert!(
        (transcript.duration_secs - 2.7).abs() < 0.05,
        "{}",
        transcript.duration_secs
    );
    assert!(
        transcript.text.split_whitespace().count() <= 2,
        "a tone should not become prose: {:?}",
        transcript.text
    );

    if let Some(clip) = std::env::var_os("VOICE_TEST_WAV") {
        let bytes = std::fs::read(clip).expect("clip readable");
        let decoded = audio::decode_wav(&bytes).expect("clip decodes");
        let (transcript, _, _) = engine
            .transcribe(&cfg, decoded.samples, None)
            .await
            .expect("transcribes the clip");
        eprintln!("clip transcript: {:?}", transcript);
        assert!(!transcript.text.is_empty());
        assert!(!transcript.segments.is_empty());
        if engine.look_final(&cfg).await.is_some() {
            assert!(
                transcript.text.contains('.') || transcript.text.contains(','),
                "the second pass should punctuate: {:?}",
                transcript.text
            );
        }
    }
}

#[tokio::test]
async fn a_dictation_to_come_finds_its_models_in_memory() {
    let Some(dir) = models_dir() else {
        eprintln!("skipping: set VOICE_TEST_MODELS_DIR or VOICE_TEST_DOWNLOAD=1");
        return;
    };
    let cfg = WorkerConfig {
        models_dir: dir.to_string_lossy().into_owned(),
        ..WorkerConfig::default()
    };
    let engine = Engine::new();
    assert!(engine.in_memory().await.is_empty());
    engine.prepare(&cfg, None).await.expect("loads");
    assert!(engine.look(&cfg).await.is_some());
    let last = voice::models::find(&cfg.stt.final_model).expect("a known model");
    assert_eq!(
        engine.look_final(&cfg).await.is_some(),
        last.is_installed(&cfg.models_path())
    );
}

#[tokio::test]
async fn a_dictation_to_come_finds_whisper_in_memory() {
    let _alone = WHISPER.lock().await;
    let mut cfg = WorkerConfig::default();
    cfg.stt.backend = SttBackend::WhisperCpp;
    cfg.stt.live_words = false;
    cfg.stt.whisper_cpp.model = "whisper-tiny".into();
    cfg.models_dir = models_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let tiny = voice::models::find("whisper-tiny").expect("a known model");
    if !tiny.is_installed(&cfg.models_path()) {
        eprintln!("skipping: whisper-tiny is not in VOICE_TEST_MODELS_DIR");
        return;
    }
    let engine = Engine::new();
    engine.prepare(&cfg, None).await.expect("loads");
    assert_eq!(engine.in_memory().await, ["whisper-tiny"]);
    // What it loaded is what the dictation then works with.
    let (transcript, ..) = engine
        .transcribe(&cfg, sentence(), Some("en"))
        .await
        .expect("transcribes");
    assert!(
        transcript.text.to_lowercase().contains("tries"),
        "{transcript:?}"
    );
}

/// Test a custom model path and, if set, the external Whisper command.
#[tokio::test]
async fn whisper_cpp_transcribes_when_configured() {
    let _alone = WHISPER.lock().await;
    let Some(model) = std::env::var_os("VOICE_TEST_WHISPER_CPP_MODEL") else {
        eprintln!("skipping: set VOICE_TEST_WHISPER_CPP_MODEL");
        return;
    };
    let mut cfg = WorkerConfig::default();
    cfg.stt.backend = SttBackend::WhisperCpp;
    cfg.stt.whisper_cpp.model = PathBuf::from(model).to_string_lossy().into_owned();
    if let Some(command) = std::env::var_os("VOICE_TEST_WHISPER_CPP_COMMAND") {
        cfg.stt.whisper_cpp.command = PathBuf::from(command).to_string_lossy().into_owned();
    }
    let samples = match std::env::var_os("VOICE_TEST_WAV") {
        Some(path) => {
            let bytes = std::fs::read(path).expect("clip readable");
            audio::decode_wav(&bytes).expect("clip decodes").samples
        }
        None => tone_clip(),
    };
    let language = std::env::var("VOICE_TEST_LANGUAGE").ok();
    let engine = Engine::new();
    let (transcript, backend, returned_model) = engine
        .transcribe(&cfg, samples, language.as_deref())
        .await
        .expect("whisper.cpp transcribes");
    assert_eq!(backend, "whisper_cpp");
    assert_eq!(returned_model, cfg.stt.whisper_cpp.model);
    assert!(transcript.duration_secs > 0.0);
}

/// Run with a cached whisper-tiny model, a Portuguese WAV and no whisper-cli
/// on PATH. Use VOICE_TEST_WHISPER_EXPECT to choose words from the recording.
#[tokio::test]
async fn embedded_whisper_transcribes_portuguese_without_cli() {
    let _alone = WHISPER.lock().await;
    let Some(dir) = std::env::var_os("VOICE_TEST_WHISPER_MODELS_DIR") else {
        eprintln!("skipping: set VOICE_TEST_WHISPER_MODELS_DIR and VOICE_TEST_WAV");
        return;
    };
    assert!(
        which::which("whisper-cli").is_err(),
        "remove whisper-cli from PATH"
    );
    let wav = std::env::var_os("VOICE_TEST_WAV").expect("set VOICE_TEST_WAV");
    let bytes = std::fs::read(wav).expect("clip readable");
    let samples = audio::decode_wav(&bytes).expect("clip decodes").samples;
    let duration_secs = samples.len() as f32 / audio::TARGET_SAMPLE_RATE as f32;
    let expected =
        std::env::var("VOICE_TEST_WHISPER_EXPECT").unwrap_or_else(|_| "governador".into());
    assert!(!expected.trim().is_empty());
    let mut cfg = WorkerConfig {
        models_dir: PathBuf::from(dir).to_string_lossy().into_owned(),
        ..WorkerConfig::default()
    };
    cfg.stt.backend = SttBackend::WhisperCpp;
    cfg.stt.whisper_cpp.command = "whisper-cli".into(); // Compatibility with saved configs.
    cfg.stt.whisper_cpp.model = "whisper-tiny".into();
    cfg.stt.whisper_cpp.language = "auto".into();

    let engine = Engine::new();
    if voice::models::find(&cfg.stt.model).is_some_and(|spec| spec.is_installed(&cfg.models_path()))
    {
        engine
            .ensure_loaded(&cfg)
            .await
            .expect("streaming recognizer and Whisper load in the same process");
    }
    engine.prepare(&cfg, Some("pt")).await.expect("loads ahead");
    assert!(
        engine
            .in_memory()
            .await
            .contains(&"whisper-tiny".to_string())
    );
    for (hint, detected) in [(None, Some("pt")), (Some("pt"), None)] {
        if hint.is_some() {
            cfg.stt.whisper_cpp.language = "en".into();
        }
        let (transcript, backend, model) = engine
            .transcribe(&cfg, samples.clone(), hint)
            .await
            .expect("embedded Whisper transcribes");
        eprintln!("hint {hint:?}: {transcript:?}");
        assert_eq!(backend, "whisper_cpp");
        assert_eq!(model, "whisper-tiny");
        assert_eq!(transcript.detected_language.as_deref(), detected);
        assert_eq!(transcript.duration_secs, duration_secs);
        assert!(
            transcript
                .text
                .to_lowercase()
                .contains(&expected.to_lowercase())
        );
        assert!(!transcript.segments.is_empty());
        let mut previous_end = 0.0;
        for (index, segment) in transcript.segments.iter().enumerate() {
            let start = segment.start_secs.expect("start time");
            let end = segment.end_secs.expect("end time");
            assert_eq!(segment.segment as usize, index);
            assert!(previous_end <= start && start < end && end <= duration_secs + 0.02);
            previous_end = end;
        }
    }
}

/// "Why five tries and not more?", made by Piper.
fn sentence() -> Vec<f32> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/why-five-tries.wav"
    );
    hound::WavReader::open(path)
        .unwrap()
        .into_samples::<i16>()
        .map(|sample| f32::from(sample.unwrap()) / 32_768.0)
        .collect()
}

#[tokio::test]
async fn a_sentence_after_a_long_silence_is_not_cut_at_its_first_word() {
    let Some(dir) = models_dir() else {
        eprintln!("skipping: set VOICE_TEST_MODELS_DIR or VOICE_TEST_DOWNLOAD=1");
        return;
    };
    let cfg = WorkerConfig {
        models_dir: dir.to_string_lossy().into_owned(),
        ..WorkerConfig::default()
    };
    let loaded = Engine::new().ensure_loaded(&cfg).await.unwrap();
    // 25 s is more than a sentence may take (max_utterance_secs, 20).
    let silence = vec![0.0; 25 * 16_000];
    let mut audio = silence.clone();
    for _ in 0..2 {
        audio.extend(sentence());
        audio.extend(&silence);
    }
    let texts: Vec<_> = loaded
        .transcribe(&audio)
        .segments
        .into_iter()
        .map(|segment| segment.text)
        .collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(
        texts.iter().all(|text| text.contains("five tries")),
        "{texts:?}"
    );

    // Somebody who never pauses is still cut at the limit.
    let long: Vec<f32> = (0..14)
        .flat_map(|_| sentence()[3_200..32_000].to_vec())
        .collect();
    let segments = loaded.transcribe(&long).segments;
    assert!(segments.len() >= 2, "{segments:?}");
}

/// A button let go with the last word: nothing after it is in the recording.
#[tokio::test]
async fn a_recording_that_stops_with_the_last_word_keeps_it() {
    let Some(dir) = models_dir() else {
        eprintln!("skipping: set VOICE_TEST_MODELS_DIR or VOICE_TEST_DOWNLOAD=1");
        return;
    };
    let cfg = WorkerConfig {
        models_dir: dir.to_string_lossy().into_owned(),
        ..WorkerConfig::default()
    };
    let loaded = Engine::new().ensure_loaded(&cfg).await.unwrap();
    let mut audio = sentence();
    let end = audio
        .iter()
        .rposition(|sample| sample.abs() > 0.02)
        .unwrap();
    audio.truncate(end + 1);
    let text = loaded.transcribe(&audio).text;
    assert!(text.trim_end().ends_with("more"), "{text}");
}
