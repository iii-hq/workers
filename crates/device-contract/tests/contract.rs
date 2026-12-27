//! The contract as the apps read it: `schemas/` says what the types say, and
//! what an ability opens is exact. `UPDATE_SCHEMAS=1 cargo test` writes them.

use std::collections::HashSet;
use std::path::PathBuf;

use device_contract::*;
use serde_json::{Value, json};

fn written(function: &FunctionSpec) -> String {
    let value = json!({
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
fn a_device_registers_what_was_switched_on_and_nothing_else() {
    assert!(registers(&[]).is_empty());
    assert_eq!(registers(&[Ability::Camera]), [CAMERA_CAPTURE]);
    // Answering once where it is doesn't mean telling every move.
    assert_eq!(registers(&[Ability::Location]), [LOCATION_CURRENT]);
    assert_eq!(registers(&[Ability::Movement]), [LOCATION_CHANGED]);
    let all = registers(&Ability::ALL);
    assert_eq!(all.len(), FUNCTIONS.len());
    assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len());
}

#[test]
fn an_answer_with_a_place_or_a_photo_goes_to_its_caller_alone() {
    for function in &FUNCTIONS {
        let answers_privately = [LOCATION_CURRENT, CAMERA_CAPTURE].contains(&function.id);
        assert_eq!(function.observable, !answers_privately, "{}", function.id);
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

#[test]
fn requests_read_as_documented_and_refuse_what_nobody_knows() {
    let read = |value: Value| serde_json::from_value::<OpenRequest>(value);
    assert_eq!(
        read(json!({ "url": "https://iii.dev" })).unwrap(),
        OpenRequest::Url("https://iii.dev".into())
    );
    assert_eq!(
        read(json!({ "app": "com.android.settings" })).unwrap(),
        OpenRequest::App("com.android.settings".into())
    );
    assert!(read(json!({})).is_err());
    assert!(read(json!({ "app": "a", "url": "b" })).is_err());

    let capture: CaptureRequest = serde_json::from_value(json!({})).unwrap();
    assert_eq!(capture.camera, Camera::Back);
    assert!(serde_json::from_value::<CaptureRequest>(json!({ "flash": true })).is_err());
    assert!(serde_json::from_value::<LocationRequest>(json!({ "max_age_ms": 60_000 })).is_ok());
    assert!(serde_json::from_value::<NotificationRequest>(json!({ "body": "x" })).is_err());
}

#[test]
fn a_photo_reads_as_a_picture_for_the_harness() {
    let photo = Photo {
        content: vec![PhotoBlock::Image {
            mime: "image/jpeg".into(),
            data: "/9j/".into(),
        }],
        details: PhotoDetails {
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
    let schema = (FUNCTIONS[2].response)();
    assert_eq!(FUNCTIONS[2].id, CAMERA_CAPTURE);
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
