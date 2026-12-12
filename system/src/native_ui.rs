//! The system worker's native app for the iii app: the System page and the
//! Machine widget (authoring SOP: workers/docs/sops/native-ui.md).
//!
//! Registers `system::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata (title, icon, blurb, the bundle's path, sha256 and size,
//! and catalogue 3), serving `{path: "system/native.js"}`. The page shows
//! the host, a CPU and GPU chart with the 85 % line, tiles with sparklines
//! for memory, temperature, GPU, disk and network, and the volumes; a
//! window picker re-reads `system::history`, and `system::on-sample` keeps
//! it live.
//!
//! The bundle is compiled from `native-ui/` by `buildNativeUi` (TSX over the
//! `@iii-dev/native-ui` SDK) and embedded at compile time.
//!
//! The widget declarations (`native-ui/dist/native.widgets.json`, written
//! by the same build) go in the descriptor's `widgets`, so the app lists
//! them on Home without running the bundle; each widget carries its own
//! catalogue (4) while `.catalog` stays the page's. At start the worker
//! drops the widgets whose hardware this machine lacks ([`Hardware`]), so
//! the gallery only offers what can show something here.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;
use serde_json::Value;

use crate::reading::Devices;

pub const BUNDLE_PATH: &str = "system/native.js";

/// `Chart`, `Stat` and `Meter` are catalogue 3: an older iii app shows
/// "Needs a newer iii app" instead of running it.
pub const CATALOG: u32 = 3;

/// Built by `build.rs` (`buildNativeUi` over `native-ui/`).
const BUNDLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.js"
));

/// The widget declarations the same build writes next to the bundle.
const WIDGETS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.widgets.json"
));

/// What this machine has, of what some widgets need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hardware {
    pub battery: bool,
    pub fans: bool,
    /// Any power reading (a GPU's or the CPU package's).
    pub power: bool,
    pub gpu: bool,
    /// cgroup v2 and a container runtime (never on macOS, whose containers
    /// run in a VM).
    pub containers: bool,
    /// PSI, or macOS's memory pressure level.
    pub pressure: bool,
    /// An NVMe drive, whose health the snapshot reports.
    pub ssd: bool,
}

impl Hardware {
    /// Everything: no widget is dropped.
    pub const ALL: Hardware = Hardware {
        battery: true,
        fans: true,
        power: true,
        gpu: true,
        containers: true,
        pressure: true,
        ssd: true,
    };

    pub fn of(devices: &Devices, containers: bool) -> Self {
        Self {
            battery: devices.battery,
            fans: !devices.fans.is_empty(),
            power: devices.has_power(),
            gpu: !devices.gpus.is_empty(),
            containers,
            pressure: devices.has_pressure(),
            ssd: devices.ssd,
        }
    }

    /// Whether the widget `id` can show something here. Widgets that need
    /// nothing in particular (and ids this list does not know) can.
    pub fn shows(&self, id: &str) -> bool {
        match id {
            "battery" => self.battery,
            "fans" => self.fans,
            "power" => self.power,
            "gpu" => self.gpu,
            "containers" => self.containers,
            "pressure" => self.pressure,
            "ssd" => self.ssd,
            _ => true,
        }
    }
}

/// The widget declarations of `json` that `hardware` can show, as JSON.
/// Anything that is not a list of declarations is returned as it is, for
/// `NativeUi::widgets` to report.
pub fn available_widgets(json: &str, hardware: &Hardware) -> String {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else {
        return json.to_string();
    };
    let kept: Vec<Value> = list
        .into_iter()
        .filter(|w| w["id"].as_str().is_none_or(|id| hardware.shows(id)))
        .collect();
    Value::Array(kept).to_string()
}

/// The System page and the widgets `hardware` can show.
pub fn native_ui_for(hardware: &Hardware) -> NativeUi {
    NativeUi::new("system")
        .app(
            "System",
            "cpu",
            "The machine the engine runs on: CPU, memory, temperature, GPU, disk and network.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(&available_widgets(WIDGETS, hardware))
}

/// The System page and every widget.
pub fn native_ui() -> NativeUi {
    native_ui_for(&Hardware::ALL)
}

/// Registers the System page. Call once, after the `system::*` functions;
/// keep the handle for the life of the worker.
pub fn register(iii: &Arc<IIIClient>, hardware: &Hardware) -> NativeUiHandle {
    native_ui_for(hardware).register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_accepts_the_app() {
        assert_eq!(native_ui().function_id(), "system::native-ui");
    }

    #[test]
    fn embedded_bundle_is_a_native_ui_app() {
        assert!(!BUNDLE.is_empty(), "native-ui/dist/native.js is empty");
        assert!(
            BUNDLE.contains("__vm_receive"),
            "built native.js looks wrong (no __vm_receive)"
        );
        assert!(BUNDLE.len() <= iii_native_ui::MAX_BUNDLE_BYTES);
        for needle in ["system::on-sample", "system::history", "system::snapshot"] {
            assert!(BUNDLE.contains(needle), "native.js must mention {needle}");
        }
    }

    #[test]
    fn descriptor_carries_the_app_the_bundle_hash_and_catalogue_3() {
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let d = &meta["native_ui"];
        assert_eq!(d["v"], 1);
        assert_eq!(d["app"]["title"], "System");
        assert_eq!(d["app"]["icon"], "cpu");
        assert!(d["app"]["blurb"].as_str().is_some_and(|b| b.len() <= 120));
        assert_eq!(d["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(d["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(d["bundle"]["size"], BUNDLE.len());
        assert_eq!(d["catalog"], 3);
    }

    fn ids(json: &str) -> Vec<String> {
        serde_json::from_str::<Vec<Value>>(json)
            .unwrap()
            .iter()
            .map(|w| w["id"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    #[test]
    fn widgets_whose_hardware_is_missing_are_dropped() {
        // The 17 widgets, in the order of `native.widgets.json`, and one
        // not known yet.
        let all = [
            "machine",
            "gpu",
            "temps",
            "traffic",
            "volumes",
            "health",
            "processes",
            "workers",
            "load",
            "host",
            "cores",
            "power",
            "fans",
            "pressure",
            "battery",
            "ssd",
            "containers",
            "someday",
        ];
        let json = serde_json::to_string(
            &all.iter()
                .map(|id| serde_json::json!({ "id": id, "title": id }))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(ids(&available_widgets(&json, &Hardware::ALL)), all);
        // The Mac mini: no battery, fans, power figure or containers.
        let mac_mini = Hardware {
            battery: false,
            fans: false,
            power: false,
            gpu: true,
            containers: false,
            pressure: true,
            ssd: true,
        };
        assert_eq!(
            ids(&available_widgets(&json, &mac_mini)),
            [
                "machine",
                "gpu",
                "temps",
                "traffic",
                "volumes",
                "health",
                "processes",
                "workers",
                "load",
                "host",
                "cores",
                "pressure",
                "ssd",
                "someday",
            ]
        );
        let bare = Hardware {
            battery: false,
            fans: false,
            power: false,
            gpu: false,
            containers: false,
            pressure: false,
            ssd: false,
        };
        assert_eq!(
            ids(&available_widgets(&json, &bare)),
            [
                "machine",
                "temps",
                "traffic",
                "volumes",
                "health",
                "processes",
                "workers",
                "load",
                "host",
                "cores",
                "someday",
            ]
        );
        // The built file filters like any other.
        let built = ids(WIDGETS);
        let kept = ids(&available_widgets(WIDGETS, &bare));
        assert!(kept.iter().all(|id| built.contains(id)));
        assert!(kept.iter().all(|id| bare.shows(id)), "{kept:?}");
        // Not a list: left for NativeUi::widgets to report.
        assert_eq!(available_widgets("{}", &bare), "{}");
    }

    #[test]
    fn hardware_comes_from_the_devices_found() {
        let mut devices = Devices::default();
        let none = Hardware::of(&devices, false);
        assert!(!none.battery && !none.fans && !none.power && !none.gpu && !none.pressure);
        assert!(!none.ssd && !none.containers);
        devices.pressure = [false, true, false];
        devices.cpu_power = true;
        devices.battery = true;
        devices.ssd = true;
        let some = Hardware::of(&devices, true);
        assert!(some.pressure && some.power && some.battery && some.containers && some.ssd);
    }

    #[test]
    fn descriptor_lists_the_machine_widget_at_catalogue_4() {
        let meta = native_ui().metadata();
        let widgets = meta["native_ui"]["widgets"].as_array().expect("widgets");
        let ids: Vec<&str> = widgets.iter().filter_map(|w| w["id"].as_str()).collect();
        assert_eq!(
            ids.join(" "),
            "machine gpu temps traffic volumes health processes workers load host \
             cores power fans pressure battery ssd containers"
        );
        let machine = &widgets[0];
        assert_eq!(machine["id"], "machine");
        assert_eq!(machine["catalog"], 4);
        assert_eq!(machine["sizes"], serde_json::json!(["S", "M", "L", "XL"]));
        let volume = machine["params"]
            .as_array()
            .and_then(|p| p.iter().find(|p| p["key"] == "volume"))
            .expect("the volume parameter");
        assert_eq!(volume["fn"], "system::volumes");
    }
}
