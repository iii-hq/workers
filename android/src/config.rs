//! Settings of the android worker. Every field is read per call, so a change
//! applies to the next operation without a restart.

use std::path::PathBuf;
use std::sync::Arc;

use arc_swap::ArcSwap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub type SharedConfig = Arc<ArcSwap<WorkerConfig>>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LiveView {
    #[default]
    Pictures,
    Video,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct WorkerConfig {
    /// Where the worker keeps screenshots, logs and which emulators it runs.
    /// Relative paths resolve against the project directory.
    pub data_dir: String,
    /// Android SDK folder. Empty uses ANDROID_HOME, or where Android Studio
    /// puts it.
    pub sdk_dir: String,
    /// Port of this worker's own adb server. The usual one, 5037, belongs to
    /// Android Studio and knows this machine's phones: it is refused.
    #[schemars(range(min = 1024, max = 65535))]
    pub adb_port: u16,
    /// Emulators running at once. One takes about 4 GB of memory.
    #[schemars(range(min = 1, max = 32))]
    pub max_booted: u32,
    /// With video, the first viewer downloads scrcpy's server for the emulator.
    pub live_view: LiveView,
    /// Pictures per second at most in pictures mode.
    #[schemars(range(min = 1, max = 30))]
    pub stream_fps: u32,
    /// Longest edge (px) of a live picture; the device keeps its own
    /// resolution for input and screenshots.
    #[schemars(range(min = 240, max = 4096))]
    pub stream_max_dimension: u32,
    /// JPEG quality (1-100) of live pictures.
    #[schemars(range(min = 1, max = 100))]
    pub stream_quality: u8,
    /// Recordings stop by themselves after this many seconds.
    #[schemars(range(min = 5, max = 14400))]
    pub max_recording_seconds: u32,
    /// Shut a device down that an agent started and nobody used or watched for
    /// so many minutes. One a person started is never shut down. 0 never does
    /// it.
    #[schemars(range(max = 10080))]
    pub idle_shutdown_minutes: u32,
    /// Other chats' agents wait until the chat that uses a device did nothing
    /// there for so many minutes. 0 lets all of them act at any time.
    #[schemars(range(max = 1440))]
    pub chat_hold_minutes: u32,
    /// Memory (MB) that has to be free before an emulator starts. 0 doesn't
    /// look.
    #[schemars(range(max = 65536))]
    pub memory_per_device_mb: u32,
    /// Room (GB) that stays free on the disk: below it nothing is started or
    /// recorded. 0 doesn't look.
    #[schemars(range(max = 1024))]
    pub min_free_disk_gb: u32,
    /// Screenshots and recordings together (GB): beyond it no new recording
    /// starts. Nothing is deleted by itself. 0 has no limit.
    #[schemars(range(max = 1024))]
    pub max_media_gb: u32,
}

/// The port of the adb server everybody else uses.
const EVERYBODYS_ADB_PORT: u16 = 5037;

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            data_dir: iii_worker_paths::default_path("data/android"),
            sdk_dir: String::new(),
            adb_port: 5137,
            max_booted: 1,
            live_view: LiveView::Pictures,
            stream_fps: 10,
            stream_max_dimension: 1000,
            stream_quality: 70,
            max_recording_seconds: 600,
            idle_shutdown_minutes: 30,
            chat_hold_minutes: 10,
            memory_per_device_mb: 3_000,
            min_free_disk_gb: 5,
            max_media_gb: 5,
        }
    }
}

impl WorkerConfig {
    pub fn json_schema() -> serde_json::Value {
        let mut schema = serde_json::to_value(schemars::schema_for!(WorkerConfig))
            .expect("WorkerConfig schema serializes");
        schema["example"] = WorkerConfig::default().to_json();
        schema
    }

    /// Missing keys fall back to defaults; unknown keys are refused.
    pub fn from_json(v: &serde_json::Value) -> Result<WorkerConfig, String> {
        let config: WorkerConfig = serde_json::from_value(v.clone())
            .map_err(|e| format!("invalid android config: {e}"))?;
        if config.adb_port == EVERYBODYS_ADB_PORT {
            return Err(format!(
                "invalid android config: adb_port {EVERYBODYS_ADB_PORT} is the server Android \
                 Studio uses, which knows this machine's phones; pick another"
            ));
        }
        Ok(config)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    pub fn into_shared(self) -> SharedConfig {
        Arc::new(ArcSwap::from_pointee(self))
    }

    pub fn data_root(&self) -> PathBuf {
        iii_worker_paths::resolve_path(&self.data_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_keys_use_defaults_and_unknown_ones_are_refused() {
        let c = WorkerConfig::from_json(&json!({ "stream_fps": 5 })).unwrap();
        assert_eq!(c.live_view, LiveView::Pictures);
        assert!(WorkerConfig::from_json(&json!({"live_view": "auto"})).is_err());
        let video = WorkerConfig::from_json(&json!({"live_view": "video"})).unwrap();
        assert_eq!(video.live_view, LiveView::Video);
        assert_eq!((c.stream_fps, c.max_booted), (5, 1));
        let error = WorkerConfig::from_json(&json!({ "stream_fsp": 5 })).unwrap_err();
        assert!(error.contains("stream_fsp"), "{error}");
    }

    #[test]
    fn the_adb_server_that_knows_the_phones_is_refused() {
        let error = WorkerConfig::from_json(&json!({ "adb_port": 5037 })).unwrap_err();
        assert!(error.contains("phones"), "{error}");
        assert_ne!(WorkerConfig::default().adb_port, EVERYBODYS_ADB_PORT);
    }

    #[test]
    fn schema_carries_defaults_as_example() {
        let schema = WorkerConfig::json_schema();
        assert_eq!(schema["example"]["data_dir"], "data/android");
    }
}
