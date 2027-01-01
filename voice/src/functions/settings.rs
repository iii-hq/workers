//! Speech settings and preset functions. Their configuration entry is
//! separate from the deployment entry edited by the rest of the Voice UI.
//! One Voice worker serializes edits and reloads for its deployment.

use std::sync::Arc;

use crate::configuration::{self, ConfigCell};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AppState;
use crate::events::{Emitter, EventKind, SettingsChangedEvent};
use crate::speech_settings::{Preset, SpeechSettings};

pub const GET_ID: &str = "voice::settings::get";
pub const GET_DESC: &str = "The speech settings record: presets (named voices as chains of \
                            {model, voice}), each language's preset and transcription models, the \
                            default speed, and its version.";
pub const SET_ID: &str = "voice::settings::set";
pub const SET_DESC: &str = "Replace the whole speech settings record. Raises its version and emits \
                            voice::on-settings-changed. Pass if_version to refuse the write when \
                            the record changed since it was read.";
pub const PRESETS_LIST_ID: &str = "voice::presets::list";
pub const PRESETS_LIST_DESC: &str = "Every speech preset with its chain, fallback policy and tags, \
                                     plus the languages that read with it and the record version.";
pub const PRESETS_GET_ID: &str = "voice::presets::get";
pub const PRESETS_GET_DESC: &str = "One speech preset by id, with the languages that read with it.";
pub const PRESETS_SET_ID: &str = "voice::presets::set";
pub const PRESETS_SET_DESC: &str = "Add or replace one speech preset. Raises the record version and \
                                    emits voice::on-settings-changed.";
pub const PRESETS_REMOVE_ID: &str = "voice::presets::remove";
pub const PRESETS_REMOVE_DESC: &str = "Remove one speech preset. Refused while a language reads \
                                       with it; raises the record version and emits \
                                       voice::on-settings-changed.";

/// The live snapshot is also the version floor. A failed repair must
/// never replace it with the older copy from storage.
#[derive(Default)]
pub struct SettingsStore {
    write: tokio::sync::Mutex<()>,
    pub(super) chat: super::chat_route::ChatRoute,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct GetRequest {
    /// Reconcile with storage as on a configuration update. This may repair
    /// the stored version. Omit to inspect the live record during a conflict.
    #[serde(default)]
    pub refresh: bool,
    /// Include worker_instance for edits and playback that must not cross a restart.
    #[serde(default)]
    pub with_instance: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetRequest {
    /// The whole record; its `version` is ignored and raised by one.
    pub settings: SpeechSettings,
    /// Refuse the write unless the stored record is at this version.
    #[serde(default)]
    pub if_version: Option<u64>,
    /// Refuse a write from a previous Voice process, even at the same version.
    #[serde(default)]
    pub if_instance: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WriteResponse {
    /// The record's version after the write.
    pub version: u64,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PresetsListRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PresetEntry {
    pub id: String,
    #[serde(flatten)]
    pub preset: Preset,
    /// Languages that read with this preset.
    pub languages: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PresetsListResponse {
    pub version: u64,
    pub presets: Vec<PresetEntry>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PresetsGetRequest {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PresetsSetRequest {
    pub id: String,
    pub preset: Preset,
    /// Refuse the write unless the stored record is at this version.
    #[serde(default)]
    pub if_version: Option<u64>,
    /// Refuse a write from a previous Voice process, even at the same version.
    #[serde(default)]
    pub if_instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PresetsRemoveRequest {
    pub id: String,
    /// Refuse the write unless the stored record is at this version.
    #[serde(default)]
    pub if_version: Option<u64>,
    /// Refuse a write from a previous Voice process, even at the same version.
    #[serde(default)]
    pub if_instance: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PresetsRemoveResponse {
    /// False when there was no such preset (nothing was written).
    pub removed: bool,
    pub version: u64,
}

fn entry(settings: &SpeechSettings, id: &str, preset: &Preset) -> PresetEntry {
    PresetEntry {
        id: id.to_string(),
        preset: preset.clone(),
        languages: settings
            .languages_using(id)
            .into_iter()
            .map(str::to_string)
            .collect(),
    }
}

/// A restored record can reuse a version. The instance lives only for
/// this worker process and is never written to configuration.
pub(super) fn instance() -> &'static str {
    static INSTANCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    INSTANCE.get_or_init(|| uuid::Uuid::new_v4().to_string())
}

pub(super) fn check_instance(expected: Option<&str>) -> Result<(), String> {
    if expected.is_some_and(|id| id != instance()) {
        return Err("Voice restarted. Refresh and review the speech settings again.".into());
    }
    Ok(())
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GetResponse {
    #[serde(flatten)]
    pub settings: SpeechSettings,
    /// Present when with_instance is true. Pass as if_instance, outside the stored settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_instance: Option<String>,
}

pub async fn get(state: &AppState, req: GetRequest) -> Result<GetResponse, String> {
    let worker_instance = req.with_instance.then(|| instance().to_owned());
    let settings =
        read_settings(&state.settings, &state.cfg, req, || refresh_locked(state)).await?;
    Ok(GetResponse {
        settings,
        worker_instance,
    })
}

async fn read_settings<F>(
    store: &SettingsStore,
    cell: &ConfigCell,
    req: GetRequest,
    refresh: impl FnOnce() -> F,
) -> Result<SpeechSettings, String>
where
    F: std::future::Future<Output = Result<SpeechSettings, String>>,
{
    if !req.refresh {
        return Ok(cell.read().await.speech.clone());
    }
    let _guard = store.write.lock().await;
    refresh().await
}

pub async fn presets_list(
    state: &AppState,
    _req: PresetsListRequest,
) -> Result<PresetsListResponse, String> {
    let cfg = state.cfg.read().await.clone();
    let speech = &cfg.speech;
    Ok(PresetsListResponse {
        version: speech.version,
        presets: speech
            .presets
            .iter()
            .map(|(id, preset)| entry(speech, id, preset))
            .collect(),
    })
}

pub async fn presets_get(state: &AppState, req: PresetsGetRequest) -> Result<PresetEntry, String> {
    let cfg = state.cfg.read().await.clone();
    let preset = cfg
        .speech
        .presets
        .get(req.id.trim())
        .ok_or("no preset with this id")?;
    Ok(entry(&cfg.speech, req.id.trim(), preset))
}

pub async fn set(state: &AppState, req: SetRequest) -> Result<WriteResponse, String> {
    let settings = req.settings;
    check_instance(req.if_instance.as_deref())?;
    let next = write(state, req.if_version, move |speech| {
        let next = SpeechSettings {
            version: speech.version,
            ..settings
        };
        let changed = *speech != next;
        *speech = next;
        Ok(changed)
    })
    .await?;
    Ok(WriteResponse {
        version: next.version,
    })
}

pub async fn presets_set(
    state: &AppState,
    req: PresetsSetRequest,
) -> Result<WriteResponse, String> {
    let id = req.id.trim().to_string();
    let preset = req.preset;
    check_instance(req.if_instance.as_deref())?;
    let next = write(state, req.if_version, move |speech| {
        let changed = speech.presets.get(&id) != Some(&preset);
        speech.presets.insert(id, preset);
        Ok(changed)
    })
    .await?;
    Ok(WriteResponse {
        version: next.version,
    })
}

pub async fn presets_remove(
    state: &AppState,
    req: PresetsRemoveRequest,
) -> Result<PresetsRemoveResponse, String> {
    let id = req.id.trim().to_string();
    let mut removed = false;
    check_instance(req.if_instance.as_deref())?;
    let next = write(state, req.if_version, |speech| {
        if !speech.languages_using(&id).is_empty() {
            return Err("preset id still in use by a language; assign another preset first".into());
        }
        removed = speech.presets.remove(&id).is_some();
        Ok(removed)
    })
    .await?;
    Ok(PresetsRemoveResponse {
        removed,
        version: next.version,
    })
}

/// A direct configuration edit may not have incremented the version.
/// Never promote an older snapshot over the live policy.
fn reconcile(live: &SpeechSettings, mut stored: SpeechSettings) -> Result<SpeechSettings, String> {
    if stored.version < live.version {
        // A lower version may be a new edit made from an old draft. Only
        // repair the version if doing so leaves every other field intact.
        stored.version = live.version;
        if &stored != live {
            return Err(format!(
                "stored speech settings differ from live version {} and have an older version; \
                 reconcile the stored entry with the live settings before saving",
                live.version
            ));
        }
        return Ok(stored);
    }
    if stored.version == live.version && &stored != live {
        stored.version = next_version(live.version)?;
    }
    stored.validate()?;
    Ok(stored)
}

fn next_version(version: u64) -> Result<u64, String> {
    version
        .checked_add(1)
        .ok_or_else(|| "speech settings version exhausted".into())
}

fn edit(
    mut current: SpeechSettings,
    if_version: Option<u64>,
    change: impl FnOnce(&mut SpeechSettings) -> Result<bool, String>,
) -> Result<Option<SpeechSettings>, String> {
    if let Some(expected) = if_version
        && expected != current.version
    {
        return Err(format!(
            "the speech settings are at version {}, not {expected}; read them again",
            current.version
        ));
    }
    let version = current.version;
    if !change(&mut current)? {
        return Ok(None);
    }
    current.version = next_version(version)?;
    current.validate()?;
    Ok(Some(current))
}

/// Apply just the committed record. A simultaneous deployment reload
/// owns the other fields. No second RPC is needed to activate the write.
async fn activate(cell: &ConfigCell, emitter: &Emitter, next: &SpeechSettings) {
    {
        let mut cfg = cell.write().await;
        if cfg.speech == *next {
            return;
        }
        let cfg = Arc::make_mut(&mut *cfg);
        // A preset edit can redirect chat text without changing the backend.
        // Changing speed alone keeps the same destination.
        if cfg.speech.presets != next.presets
            || cfg.speech.default_language != next.default_language
            || cfg.speech.languages != next.languages
        {
            cfg.tts_revision = cfg.tts_revision.wrapping_add(1);
        }
        cfg.speech = next.clone();
    }
    emitter
        .emit(
            EventKind::SettingsChanged,
            &SettingsChangedEvent {
                version: next.version,
                timestamp_ms: crate::events::now_ms(),
            },
        )
        .await;
}

/// Called under the speech write lock. A failed write leaves the live
/// record intact. The next reload or edit retries from a fresh raw read.
async fn refresh_locked(state: &AppState) -> Result<SpeechSettings, String> {
    let stored = configuration::read_speech(&state.iii).await?;
    let live = state.cfg.read().await.speech.clone();
    let current = reconcile(&live, stored.clone())?;
    if current != stored {
        configuration::store_speech(&state.iii, &stored, &current).await?;
    }
    activate(&state.cfg, &state.emitter, &current).await;
    Ok(current)
}

async fn write(
    state: &AppState,
    if_version: Option<u64>,
    change: impl FnOnce(&mut SpeechSettings) -> Result<bool, String>,
) -> Result<SpeechSettings, String> {
    let _guard = state.settings.write.lock().await;
    let current = refresh_locked(state).await?;
    let Some(next) = edit(current.clone(), if_version, change)? else {
        return Ok(current);
    };
    configuration::store_speech(&state.iii, &current, &next).await?;
    activate(&state.cfg, &state.emitter, &next).await;
    Ok(next)
}

pub async fn on_reload(state: &AppState) {
    let _guard = state.settings.write.lock().await;
    if let Err(e) = refresh_locked(state).await {
        tracing::warn!(error = %e, "keeping live speech settings until the next reload or edit");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerConfig;
    use crate::events::test_support::RecordingDeliverer;
    use serde_json::json;
    use tokio::sync::RwLock;

    fn at(version: u64, speed: f64) -> SpeechSettings {
        SpeechSettings {
            version,
            speed,
            ..Default::default()
        }
    }

    #[test]
    fn the_instance_is_optional_and_never_part_of_the_stored_record() {
        assert!(check_instance(None).is_ok());
        assert!(check_instance(Some(instance())).is_ok());
        assert!(check_instance(Some("previous")).is_err());
        let mut response = GetResponse {
            settings: SpeechSettings::default(),
            worker_instance: None,
        };
        assert_eq!(json!(&response), json!(&response.settings));
        response.worker_instance = Some(instance().to_owned());
        assert_eq!(json!(&response)["worker_instance"], instance());
        assert!(json!(&response.settings).get("worker_instance").is_none());
    }

    #[tokio::test]
    async fn a_refresh_retries_storage_but_a_plain_get_preserves_access_to_live_settings() {
        let store = SettingsStore::default();
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        let refresh = || serde_json::from_value(json!({"refresh":true})).unwrap();
        let failed = read_settings(&store, &cell, refresh(), || async {
            assert!(store.write.try_lock().is_err());
            Err("offline".into())
        })
        .await;
        assert!(failed.is_err());
        let live = read_settings(
            &store,
            &cell,
            serde_json::from_value(json!({})).unwrap(),
            || async { Err("unexpected storage read".into()) },
        )
        .await
        .unwrap();
        assert_eq!(live, SpeechSettings::default());
        let recovered = read_settings(&store, &cell, refresh(), || async {
            assert!(store.write.try_lock().is_err());
            Ok(at(3, 1.5))
        })
        .await
        .unwrap();
        assert_eq!(recovered, at(3, 1.5));
    }

    #[test]
    fn a_stale_record_cannot_supply_a_version_or_an_edit_base() {
        let live = at(5, 1.2);
        assert!(reconcile(&live, at(4, 1.0)).is_err());
        let current = reconcile(&live, at(4, 1.2)).unwrap();
        assert_eq!(current, live);
        let error = edit(current.clone(), Some(4), |_| panic!("stale edit ran")).unwrap_err();
        assert!(error.contains("version 5"));
        let next = edit(current, None, |s| {
            s.presets.insert(
                "english".into(),
                serde_json::from_value(json!({"chain": [{"model":"edge"}]})).unwrap(),
            );
            Ok(true)
        })
        .unwrap()
        .unwrap();
        assert_eq!(next.version, 6);
        assert_eq!(next.speed, 1.2);
    }

    #[test]
    fn direct_edits_advance_and_repair_is_repeatable() {
        let live = at(5, 1.2);
        assert_eq!(reconcile(&live, at(5, 1.3)).unwrap(), at(6, 1.3));
        assert_eq!(reconcile(&live, at(8, 1.4)).unwrap(), at(8, 1.4));
        for _ in 0..2 {
            assert_eq!(reconcile(&live, at(4, 1.2)).unwrap(), live);
            assert!(
                reconcile(&live, at(4, 1.3))
                    .unwrap_err()
                    .contains("reconcile")
            );
        }
        assert_eq!(reconcile(&live, live.clone()).unwrap(), live);
    }

    #[test]
    fn a_write_validates_the_result_and_advances_only_on_change() {
        let first = edit(SpeechSettings::default(), Some(0), |s| {
            s.speed = 1.1;
            Ok(true)
        })
        .unwrap()
        .unwrap();
        assert_eq!(first, at(1, 1.1));
        assert!(edit(first.clone(), None, |_| Ok(false)).unwrap().is_none());
        assert!(
            edit(first, None, |s| {
                s.languages.insert(
                    "en".into(),
                    crate::speech_settings::LanguageSettings {
                        speak: Some("gone".into()),
                        ..Default::default()
                    },
                );
                Ok(true)
            })
            .unwrap_err()
            .contains("speak")
        );
        assert!(edit(at(u64::MAX, 1.0), None, |_| Ok(true)).is_err());
    }

    #[tokio::test]
    async fn a_provider_change_behind_a_preset_invalidates_automatic_reading() {
        let emitter = Emitter::new(Arc::new(RecordingDeliverer::default()));
        let cell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        let mut next: SpeechSettings = serde_json::from_value(json!({
            "languages": {"en": {"speak": "reader"}},
            "presets": {"reader": {"chain": [{"model": "first::voice"}]}}
        }))
        .unwrap();
        activate(&cell, &emitter, &next).await;
        let revision = cell.read().await.tts_revision;
        next.speed = 1.2;
        activate(&cell, &emitter, &next).await;
        assert_eq!(cell.read().await.tts_revision, revision);
        next.presets.get_mut("reader").unwrap().chain[0].model = "second::voice".into();
        activate(&cell, &emitter, &next).await;
        assert_ne!(cell.read().await.tts_revision, revision);
    }

    #[tokio::test]
    async fn activation_keeps_deployment_edits_and_announces_once() {
        let recorder = Arc::new(RecordingDeliverer::default());
        let emitter = Emitter::new(recorder.clone());
        let cell = Arc::new(RwLock::new(Arc::new(WorkerConfig {
            max_sessions: 3,
            ..Default::default()
        })));
        let next = at(3, 1.2);
        activate(&cell, &emitter, &next).await;
        assert_eq!(cell.read().await.speech, next);
        assert_eq!(cell.read().await.max_sessions, 3);
        activate(&cell, &emitter, &next).await;
        let calls = recorder.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "voice::on-settings-changed");
        assert_eq!(calls[0].1["version"], 3);
    }
}
