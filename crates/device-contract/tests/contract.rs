//! The contract as the apps read it: `schemas/` says what the types say, and
//! what an ability opens is exact. `UPDATE_SCHEMAS=1 cargo test` writes them.

use std::collections::HashSet;
use std::path::PathBuf;

use device_contract::*;
use serde_json::{Value, json};

fn written(function: &FunctionSpec) -> String {
    let mut value = json!({
        "function_id": function.id,
        "ability": function.ability,
        "title": function.title,
        "description": function.description,
        "private": function.private,
        "observable": function.observable,
        "error_codes": function.refusals,
        "request_schema": (function.request)(),
        "response_schema": (function.response)(),
    });
    if !function.refusals.is_empty() {
        value["wire_error_schema"] = json!({
            "description": "The SDK's code and message. For invocation_failed start the message with CODE: and one space. For a timed NOT_ALLOWED_YET put retry_after_ms=NUMBER and one space before the words, after any code prefix. Read only codes in error_codes.",
            "type": "object",
            "required": ["code", "message"],
            "properties": {
                "code": { "type": "string" },
                "message": { "type": "string" }
            },
            "not": { "required": ["retry_after_ms"] }
        });
    }
    if function.id == CAMERA_CAPTURE {
        value["read_error_schemas"] = json!({
            "NOT_ALLOWED_YET": schemars::schema_for!(CaptureDelay),
            "WAITS_FOR_PERSON": schemars::schema_for!(CaptureWait)
        });
    }
    format!("{}\n", serde_json::to_string_pretty(&value).unwrap())
}

#[test]
fn the_schemas_beside_the_crate_are_those_of_the_types() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("schemas");
    std::fs::create_dir_all(&folder).unwrap();
    let mut files = HashSet::new();
    for function in &FUNCTIONS {
        let name = format!("{}.json", function.id.replace("::", "."));
        let path = folder.join(&name);
        if std::env::var_os("UPDATE_SCHEMAS").is_some() {
            std::fs::write(&path, written(function)).unwrap();
        }
        let there = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            there,
            written(function),
            "{name}: run UPDATE_SCHEMAS=1 cargo test"
        );
        files.insert(name);
    }
    for entry in std::fs::read_dir(folder).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(files.contains(&name), "{name} belongs to no function");
    }
}

#[test]
fn no_schema_tells_an_app_to_refuse_what_the_engine_adds() {
    for function in &FUNCTIONS {
        let mut request = (function.request)();
        // Only the signed headers have a closed list of names.
        if function.id == CAMERA_CAPTURE {
            request["definitions"]["UploadHeaders"].take();
        }
        let schemas = format!("{}{}", request, (function.response)());
        assert!(!schemas.contains("additionalProperties"), "{}", function.id);
    }
    // It says that one of the two has to be there.
    let open = (FUNCTIONS
        .iter()
        .find(|f| f.id == APPS_OPEN)
        .unwrap()
        .request)();
    assert_eq!(
        open["oneOf"],
        json!([{ "required": ["app"] }, { "required": ["url"] }])
    );
}

#[test]
fn a_device_registers_what_was_switched_on_and_nothing_else() {
    assert!(registers(&[]).is_empty());
    assert_eq!(registers(&[Ability::Camera]), [CAMERA_LIST, CAMERA_CAPTURE]);
    // Answering once where it is doesn't mean telling every move.
    assert_eq!(registers(&[Ability::Location]), [LOCATION_CURRENT]);
    assert_eq!(registers(&[Ability::Movement]), [LOCATION_CHANGED]);
    assert_eq!(
        registers(&[Ability::Presence]),
        [PRESENCE_CURRENT, PRESENCE_CHANGED]
    );
    // Whoever may show a notification may take it back.
    assert_eq!(
        registers(&[Ability::Notifications]),
        [NOTIFICATION_SHOW, NOTIFICATION_WITHDRAW]
    );
    let all = registers(&Ability::ALL);
    assert_eq!(all.len(), FUNCTIONS.len());
    assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len());
}

#[test]
fn a_place_a_photo_and_the_words_for_the_person_are_nobody_elses() {
    for function in &FUNCTIONS {
        let private = [
            LOCATION_CURRENT,
            PRESENCE_CURRENT,
            CAMERA_LIST,
            CAMERA_CAPTURE,
            NOTIFICATION_SHOW,
        ]
        .contains(&function.id);
        assert_eq!(function.observable, !private, "{}", function.id);
        // An event is the app's to call.
        assert_eq!(function.private, function.id.contains("::on-"));
    }
}

#[test]
fn titles_have_iiis_form() {
    for FunctionSpec { id, title, .. } in &FUNCTIONS {
        assert!((1..=40).contains(&title.chars().count()), "{id}");
        assert!(!title.ends_with('.') && !title.contains('\n'), "{id}");
    }
}

/// What a request of this function means, or that it isn't one.
fn meaning(id: &str, request: Value, origins: &[&str]) -> Result<(Value, Option<Refusal>), String> {
    fn read<T: serde::de::DeserializeOwned + serde::Serialize>(
        v: Value,
    ) -> Result<(T, Value), String> {
        let read: T = serde_json::from_value(v).map_err(|e| e.to_string())?;
        let means = serde_json::to_value(&read).unwrap();
        Ok((read, means))
    }
    match id {
        LOCATION_CURRENT => read::<LocationRequest>(request).map(|(_, means)| (means, None)),
        CAMERA_LIST | PRESENCE_CURRENT => {
            read::<NoArguments>(request).map(|(_, means)| (means, None))
        }
        CAMERA_CAPTURE => read::<CaptureRequest>(request).map(|(capture, means)| {
            let refusal = capture
                .upload
                .filter(|upload| !is_upload_allowed(&upload.url, origins))
                .map(|_| Refusal::UploadNotAllowed);
            (means, refusal)
        }),
        NOTIFICATION_SHOW => read::<NotificationRequest>(request).map(|(_, means)| (means, None)),
        NOTIFICATION_WITHDRAW => read::<WithdrawRequest>(request).map(|(_, means)| (means, None)),
        APPS_OPEN => read::<OpenRequest>(request).map(|(open, means)| (means, open.refusal())),
        other => panic!("{other} takes no request"),
    }
}

fn is_answer(id: &str, response: Value) -> bool {
    match id {
        LOCATION_CURRENT | LOCATION_CHANGED => serde_json::from_value::<Location>(response).is_ok(),
        PRESENCE_CURRENT | PRESENCE_CHANGED => serde_json::from_value::<Presence>(response).is_ok(),
        CAMERA_LIST => serde_json::from_value::<Cameras>(response).is_ok(),
        CAMERA_CAPTURE => serde_json::from_value::<Capture>(response).is_ok(),
        NOTIFICATION_SHOW => serde_json::from_value::<Shown>(response).is_ok(),
        NOTIFICATION_WITHDRAW => serde_json::from_value::<Withdrawn>(response).is_ok(),
        APPS_OPEN => serde_json::from_value::<Opened>(response).is_ok(),
        other => panic!("{other} is no function"),
    }
}

/// `{ "repeat": "A", "times": 3 }` in the cases stands for the text `AAA`.
fn written_out(value: &mut Value) {
    if let (Some(text), Some(times)) = (value["repeat"].as_str(), value["times"].as_u64()) {
        *value = json!(text.repeat(times as usize));
        return;
    }
    match value {
        Value::Array(items) => items.iter_mut().for_each(written_out),
        Value::Object(fields) => fields.values_mut().for_each(written_out),
        _ => {}
    }
}

#[test]
fn every_case_reads_as_the_fixtures_say() {
    let mut cases: Value = serde_json::from_str(include_str!("../fixtures/cases.json")).unwrap();
    written_out(&mut cases);
    let mut seen = HashSet::new();
    for case in cases["requests"].as_array().unwrap() {
        let id = case["function_id"].as_str().unwrap();
        let name = &case["name"];
        let origins: Vec<&str> = case["origins"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|origin| origin.as_str().unwrap())
            .collect();
        let got = match meaning(id, case["request"].clone(), &origins) {
            Err(_) => json!("invalid"),
            Ok((_, Some(refusal))) => {
                let function = FUNCTIONS.iter().find(|f| f.id == id).unwrap();
                assert!(function.refusals.contains(&refusal), "{id}: {name}");
                serde_json::to_value(refusal).unwrap()
            }
            Ok((means, None)) => {
                assert_eq!(means, case["means"], "{id}: {name}");
                json!("ok")
            }
        };
        assert_eq!(got, case["result"], "{id}: {name}");
        seen.insert(id.to_string());
    }
    // Only the app calls an event; every other function has a case.
    assert_eq!(seen.len(), FUNCTIONS.iter().filter(|f| !f.private).count());
    for case in cases["responses"].as_array().unwrap() {
        let id = case["function_id"].as_str().unwrap();
        let valid = is_answer(id, case["response"].clone());
        assert_eq!(json!(valid), case["valid"], "{id}: {}", case["name"]);
        seen.insert(id.to_string());
    }
    assert_eq!(seen.len(), FUNCTIONS.len());
    for case in cases["read_errors"].as_array().unwrap() {
        let id = case["function_id"].as_str().unwrap();
        let function = FUNCTIONS.iter().find(|f| f.id == id).unwrap();
        let error = &case["read"];
        let valid = serde_json::from_value::<Refusal>(error["code"].clone()).is_ok_and(|code| {
            function.refusals.contains(&code)
                && error["message"].is_string()
                && match code {
                    Refusal::NotAllowedYet => {
                        serde_json::from_value::<CaptureDelay>(error.clone()).is_ok()
                    }
                    Refusal::WaitsForPerson => {
                        serde_json::from_value::<CaptureWait>(error.clone()).is_ok()
                    }
                    _ => true,
                }
        });
        assert_eq!(json!(valid), case["valid"], "{id}: {}", case["name"]);
    }
}

#[test]
fn a_photo_reads_as_a_picture_for_the_harness() {
    let photo = Photo {
        content: vec![PhotoBlock::Image {
            mime: PhotoMime::Jpeg,
            data: "/9j/".into(),
        }],
        details: PhotoDetails {
            camera_id: CameraId("desk".into()),
            width: 1024,
            height: 768,
            taken_at_ms: 1,
        },
    };
    let value = serde_json::to_value(&photo).unwrap();
    assert_eq!(
        value["content"],
        json!([{ "type": "image", "mime": "image/jpeg", "data": "/9j/" }])
    );
    let capture = FUNCTIONS.iter().find(|f| f.id == CAMERA_CAPTURE).unwrap();
    let schema = (capture.response)();
    let limit = MAX_PHOTO_BASE64.to_string();
    assert!(
        schema
            .to_string()
            .contains(&format!("\"maxLength\":{limit}"))
    );
}

#[test]
fn a_refusal_is_a_code() {
    assert_eq!(
        serde_json::to_value(Refusal::PermissionMissing).unwrap(),
        "PERMISSION_MISSING"
    );
    assert_eq!(
        serde_json::to_value(Refusal::DeviceLocked).unwrap(),
        "DEVICE_LOCKED"
    );
}

#[test]
fn an_upload_receipt_never_sends_an_image_block() {
    let receipt = json!({
        "camera_id": "desk", "width": 800, "height": 600, "taken_at_ms": 1,
        "size_bytes": 1234, "sha256": "a".repeat(64), "has_location": false,
    });
    let capture: Capture = serde_json::from_value(receipt.clone()).unwrap();
    assert!(matches!(capture, Capture::Uploaded(_)));
    assert_eq!(serde_json::to_value(capture).unwrap(), receipt);
}

#[test]
fn a_wait_is_the_devices_decision_and_says_nothing_about_why() {
    let wait = CaptureWait::WaitsForPerson {
        message: "Check the device.".into(),
    };
    assert_eq!(
        serde_json::to_value(wait).unwrap(),
        json!({ "code": Refusal::WaitsForPerson, "message": "Check the device." })
    );
    let capture = FUNCTIONS.iter().find(|f| f.id == CAMERA_CAPTURE).unwrap();
    let fields = (capture.request)()["properties"].clone();
    assert_eq!(fields.as_object().unwrap().len(), 4);
    for field in ["camera", "include_location", "require_person", "upload"] {
        assert!(fields.get(field).is_some());
    }
}

#[test]
fn no_time_known_leaves_the_delay_out() {
    let delay = CaptureDelay::NotAllowedYet {
        message: "Allow the photo on the device first.".into(),
        retry_after_ms: None,
    };
    assert!(
        serde_json::to_value(delay)
            .unwrap()
            .get("retry_after_ms")
            .is_none()
    );
}
