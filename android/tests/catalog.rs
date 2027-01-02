//! The published `android::*` surface: ids, descriptions and schemas.

use std::collections::HashSet;

use android::functions::catalog;

#[test]
fn ids_are_unique_and_namespaced() {
    let specs = catalog();
    let ids: HashSet<&str> = specs.iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), specs.len(), "duplicate function id");
    for spec in &specs {
        assert!(spec.id.starts_with("android::"), "{}", spec.id);
        assert!(
            !spec.description.is_empty(),
            "{} has no description",
            spec.id
        );
    }
}

#[test]
fn every_call_takes_an_optional_tenant() {
    for spec in catalog() {
        let schema = serde_json::to_value(&spec.request).unwrap();
        assert!(
            schema["properties"]["tenant"].is_object(),
            "{} does not accept tenant",
            spec.id
        );
        let required: Vec<&str> = schema["required"]
            .as_array()
            .map(|r| r.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        assert!(!required.contains(&"tenant"), "{} requires tenant", spec.id);
    }
}

#[test]
fn device_calls_require_a_udid() {
    let needs_udid = [
        "android::devices::boot",
        "android::open",
        "android::devices::shutdown",
        "android::screenshot",
        "android::observe",
        "android::tap",
        "android::recording::start",
        "android::recording::stop",
        "android::gesture",
        "android::button",
        "android::type",
        "android::key",
        "android::touch",
        "android::watch",
        "android::video",
        "android::rotate",
        "android::frame",
        "android::control",
    ];
    let specs = catalog();
    for id in needs_udid {
        let spec = specs
            .iter()
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("{id} missing"));
        let schema = serde_json::to_value(&spec.request).unwrap();
        let required = schema["required"].as_array().cloned().unwrap_or_default();
        assert!(
            required.contains(&serde_json::json!("udid")),
            "{id} must require udid"
        );
    }
}

#[test]
fn ui_plumbing_is_marked_internal() {
    for spec in catalog() {
        if matches!(
            spec.id,
            "android::touch"
                | "android::watch"
                | "android::frame"
                | "android::video"
                | "android::rotate"
        ) {
            assert!(spec.description.starts_with("Internal:"), "{}", spec.id);
        }
    }
}

/// What an app or a web page wrote can come back with these. A new function
/// belongs in one of the two lists, so that nobody forgets to ask which.
#[test]
fn every_function_says_whether_it_brings_back_what_is_on_the_screen() {
    let brings = [
        "android::video",
        "android::rotate",
        "android::observe",
        "android::screenshot",
        "android::frame",
        "android::media::read",
    ];
    let brings_nothing = [
        "android::tap",
        "android::tenants::list",
        "android::devices::list",
        "android::devices::boot",
        "android::devices::shutdown",
        "android::open",
        "android::control",
        "android::recording::start",
        "android::recording::stop",
        "android::media::list",
        "android::media::delete",
        "android::media::delete-left-over",
        "android::storage",
        "android::gesture",
        "android::button",
        "android::type",
        "android::key",
        "android::apps::launch",
        "android::apps::terminate",
        "android::open-url",
        "android::touch",
        "android::watch",
    ];
    let listed: HashSet<&str> = brings.into_iter().chain(brings_nothing).collect();
    let ids: HashSet<&str> = catalog().iter().map(|spec| spec.id).collect();
    assert_eq!(listed, ids);
}

/// Whoever has control says so with every call that would be refused without.
#[test]
fn every_act_takes_the_holders_word() {
    for spec in catalog() {
        let schema = serde_json::to_value(&spec.request).unwrap();
        let properties = &schema["properties"];
        assert_eq!(
            properties["holder"].is_object(),
            properties["udid"].is_object()
                && !spec.id.contains("media::")
                && spec.id != "android::frame"
                || spec.id == "android::devices::list",
            "{}",
            spec.id
        );
    }
}

/// One page and one agent's habit serve both workers: what both have takes the
/// same fields.
#[test]
fn what_ios_simulator_has_too_takes_the_same_fields() {
    let source = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ios-simulator/src/functions.rs"
    );
    let theirs = std::fs::read_to_string(source).expect("ios-simulator, beside this worker");
    for spec in catalog() {
        let name = spec.id.strip_prefix("android::").unwrap();
        // Android also offers screen reading and scrcpy.
        if matches!(name, "observe" | "tap" | "video" | "rotate") {
            continue;
        }
        assert!(
            theirs.contains(&format!("\"ios-simulator::{name}\"")),
            "{name}"
        );
    }
    let ours = include_str!("../src/functions.rs");
    let fields = |source: &str, name: &str| -> Vec<String> {
        let start = source.find(&format!("pub struct {name} {{")).expect(name);
        let body = &source[start..start + source[start..].find("\n}").unwrap()];
        body.lines()
            .map(str::trim)
            .filter(|l| l.starts_with("pub ") && l.contains(':'))
            // A video touch names the picture that was touched on Android.
            .filter(|l| !l.starts_with("pub picture: Option<PictureSize>"))
            .map(str::to_string)
            .collect()
    };
    for shape in [
        "DeviceInput",
        "BootInput",
        "DevicesInput",
        "ControlInput",
        "DeviceInfo",
        "ScreenshotInput",
        "ScreenshotDetails",
        "MediaReadInput",
        "MediaReadOutput",
        "TouchInput",
        "GestureInput",
        "ButtonInput",
        "TypeInput",
        "KeyInput",
        "AppInput",
        "OpenUrlInput",
        "WatchInput",
        "WatchOutput",
        "FrameInput",
        "FrameOutput",
    ] {
        assert_eq!(fields(ours, shape), fields(&theirs, shape), "{shape}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        let events = android::events::Events::register(&iii);
        let config = android::config::WorkerConfig::default().into_shared();
        let emulators = android::emulators::Emulators::new(
            config,
            None,
            events,
            iii_device_control::Chats::new(iii.clone()),
        );
        android::functions::register_all(&iii, &emulators);
    })
    .await;
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
