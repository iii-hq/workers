//! `warp` and `forever` are levels nobody knows: what a model lists decides,
//! no name does here.
use super::*;
use crate::functions::ext_turn::tests::request;
use crate::functions::harnesses::HarnessModelsResponse;
use setting::{merge, validate, validate_project_setting};

mod sends;

fn picked(harness: &str, model: &str, options: Value) -> Value {
    json!({ "harness": harness, "model": model, "options": options })
}

fn selection(value: Value) -> Selection {
    validate(&value).unwrap()
}

fn effort(level: &str) -> Value {
    json!([{ "id": "effort", "value": level }])
}

/// A model that has the effort `warp`, a fast mode and an agent's mode.
fn models() -> Value {
    json!({
        "providers": [{ "id": "fake", "name": "Fake", "configured": true }],
        "models": [{ "id": "m", "provider": "fake", "display_name": "M", "option_descriptors": [
            { "id": "effort", "type": "select", "role": "reasoning",
              "options": [{ "id": "warp" }, { "id": "forever", "keeps_going": true }] },
            { "id": "fastMode", "type": "boolean" },
            { "id": "mode", "type": "select", "role": "mode",
              "options": [{ "id": "plan" }, { "id": "all" }] },
        ]}],
    })
}

fn list() -> HarnessModelsResponse {
    let all = models();
    harnesses::model_list(
        "acp-fake".into(),
        all.get("providers"),
        all.get("models"),
        "t",
    )
}

#[test]
fn a_selection_of_the_wrong_shape_is_refused_with_its_field() {
    for wrong in [
        json!("m"),
        json!({ "harness": "iii" }),
        picked("I I I", "p::m", json!([])),
        picked("iii", "m", json!([])),
        picked("iii", "::m", json!([])),
        picked("iii", "p::m::x", json!([])),
        picked("iii", "p::m", json!([{ "id": "effort", "value": 3 }])),
        picked("iii", "p::m", json!([{ "id": " ", "value": "warp" }])),
        picked(
            "iii",
            "p::m",
            json!([{ "id": "effort", "value": "a" }, { "id": "effort", "value": "b" }]),
        ),
    ] {
        let error = validate(&wrong).unwrap_err().to_string();
        assert!(error.contains("bad_setting"), "{wrong}: {error}");
        assert!(error.contains("new_chats.default"), "{wrong}: {error}");
    }
    let bare = json!({ "harness": "iii", "model": "p::m" });
    assert!(selection(bare).options.is_empty());
}

#[test]
fn a_patch_changes_what_it_names_and_null_clears() {
    let mut chat = serde_json::Map::new();
    let one = picked("iii", "p::one", effort("warp"));
    let two = json!({ "harness": "acp-fake", "model": "fake::m" });
    merge(&mut chat, &json!({ "default": one })).unwrap();
    assert_eq!(chat["new_chats"], json!({ "default": one }));
    merge(&mut chat, &json!({ "default": two })).unwrap();
    assert!(merge(&mut chat, &json!({ "other": one })).is_err());
    assert!(merge(&mut chat, &json!(null)).is_err());
    merge(&mut chat, &json!({})).unwrap();
    assert_eq!(chat["new_chats"], json!({ "default": two }), "kept");
    merge(&mut chat, &json!({ "default": null })).unwrap();
    assert!(chat.is_empty());
}

#[test]
fn what_cannot_be_read_is_left_unset() {
    let read = |default: Value| NewChats::from_stored(&json!({ "default": default }));
    let own = read(picked("iii", "p::m", json!([]))).default;
    assert_eq!(own.unwrap().model, "p::m");
    assert!(read(json!({ "harness": 1 })).is_default());
    assert!(read(Value::Null).is_default());
    assert!(NewChats::from_stored(&json!("x")).is_default());
}

#[test]
fn a_project_inherits_or_sets_its_own() {
    let one = json!({ "harness": "iii", "model": "p::one" });
    let set = json!({ "mode": "set", "default": one });
    assert_eq!(validate_project_setting(&set).unwrap(), set);
    let inherit = json!({ "mode": "inherit" });
    let reset = json!({ "mode": "inherit", "default": one });
    assert_eq!(validate_project_setting(&reset).unwrap(), inherit);
    for wrong in [
        json!({}),
        json!({ "mode": "set" }),
        json!({ "mode": "off" }),
    ] {
        assert!(validate_project_setting(&wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_default_keeps_what_its_model_has() {
    let all = json!([
        { "id": "effort", "value": "warp" }, { "id": "fastMode", "value": true },
        { "id": "mode", "value": "plan" }, { "id": "gone", "value": true },
    ]);
    let fitted = fit(&selection(picked("acp-fake", "fake::m", all)), &list()).unwrap();
    let ids: Vec<&str> = fitted
        .selection
        .options
        .iter()
        .map(|o| o.id.as_str())
        .collect();
    assert_eq!(ids, ["effort", "fastMode", "mode"]);
    assert_eq!(fitted.modes.unwrap(), ["mode"]);

    let unknown = selection(picked("acp-fake", "fake::m", effort("high")));
    let fitted = fit(&unknown, &list()).unwrap();
    assert!(fitted.selection.options.is_empty(), "the model's own level");
}

#[test]
fn a_default_that_cannot_run_says_why() {
    let gone = selection(picked("acp-fake", "fake::old", json!([])));
    assert_eq!(fit(&gone, &list()), Err(Why::NoModel));
    let mut out = list();
    out.providers[0].configured = Some(false);
    let own = selection(picked("acp-fake", "fake::m", json!([])));
    assert_eq!(fit(&own, &out), Err(Why::SignedOut));
    out.providers[0].configured = None;
    out.providers[0].available = Some(false);
    assert_eq!(fit(&own, &out), Err(Why::NoModel));
    out.models.clear();
    assert!(fit(&own, &out).is_ok(), "an empty list says nothing");
}

#[test]
fn what_nobody_should_find_running_counts_only_where_a_person_writes() {
    let all = json!([
        { "id": "effort", "value": "forever" }, { "id": "fastMode", "value": true },
        { "id": "mode", "value": "all" },
    ]);
    let own = selection(picked("acp-fake", "fake::m", all));
    let left = |fitted: &Fitted, person: bool| {
        let mut own = fitted.selection.clone();
        let modes = take_modes(
            &mut own,
            fitted.modes.as_deref(),
            &fitted.person_only,
            person,
        );
        (modes.len(), own.options.len())
    };
    let fitted = fit(&own, &list()).unwrap();
    assert_eq!(fitted.person_only, ["effort", "mode"]);
    assert_eq!(left(&fitted, true), (1, 2));
    assert_eq!(left(&fitted, false), (0, 1), "Fast stays");

    let other = selection(picked("acp-fake", "fake::m", effort("warp")));
    assert!(fit(&other, &list()).unwrap().person_only.is_empty());

    // An agent whose list cannot be read: any of its options can be a mode,
    // which it takes only from `options::set`.
    assert_eq!(left(&Fitted::unread(&own), true), (3, 0));
    assert_eq!(left(&Fitted::unread(&own), false), (0, 0));
    let mut iii = own.clone();
    iii.harness = III.into();
    assert_eq!(left(&Fitted::unread(&iii), false), (0, 3));
}

#[test]
fn an_effort_the_send_names_stays() {
    let own = || selection(picked("iii", "p::m", effort("warp")));
    let mut req = request(json!({ "message": "hi" }));
    write(&mut req, own());
    assert_eq!(req.model.as_deref(), Some("m"));
    assert_eq!(req.provider.as_deref(), Some("p"));
    assert_eq!(req.harness, None);
    let picks = req.options.unwrap().model_options.unwrap();
    assert_eq!(json!(picks), effort("warp"));

    let options = json!({ "thinking_level": "low" });
    let mut req = request(json!({ "message": "hi", "options": options }));
    write(&mut req, own());
    assert_eq!(req.options.unwrap().model_options, None);
}

#[test]
fn a_chat_is_in_the_project_it_names_else_in_its_folders() {
    let project = |id: &str, folder: &str| -> Project {
        serde_json::from_value(json!({
            "id": id, "name": id, "color": "teal", "folders": [folder],
            "created_at_ms": 1, "updated_at_ms": 1
        }))
        .unwrap()
    };
    let projects = [project("a", "/a"), project("b", "/b")];
    let of = |id, root| project_of(id, root, &projects).map(|p| p.id.as_str());
    assert_eq!(of(Some("b"), Some("/a")), Some("b"));
    assert_eq!(of(None, Some("/a/src")), Some("a"));
    assert_eq!(of(Some("none"), Some("/a")), None);
    assert_eq!(of(None, None), None);
    assert!(
        own_default(&projects[0]).is_none(),
        "an older record inherits"
    );
}

// Prevents: an imported chat, a fork or one with messages that goes on with
// a model nobody picked for it.
#[test]
fn a_chat_with_a_past_is_no_new_one() {
    let chat = |metadata: Value, has_history: bool| StoredSession {
        metadata: metadata.as_object().cloned().unwrap(),
        has_history,
        ..Default::default()
    };
    assert!(!has_a_past(&chat(json!({ "title": "new" }), false)));
    assert!(has_a_past(&chat(json!({}), true)));
    for metadata in [
        json!({ "external_source": { "id": "x" } }),
        json!({ "parent_session_id": "s1" }),
        json!({ "side_chat_of": "s1" }),
    ] {
        assert!(has_a_past(&chat(metadata, false)));
    }
}
