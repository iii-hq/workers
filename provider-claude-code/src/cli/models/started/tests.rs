use super::*;

// Prevents: a restart, which ends the session's background commands, for a
// pick that changes nothing; and none for one that does.
#[test]
fn a_pick_that_is_the_default_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let own = |settings: Value, model: &str| {
        std::fs::write(dir.path().join("settings.json"), settings.to_string()).unwrap();
        Options::own(dir.path(), Some(model))
    };
    let none = Options::default();
    let off = Options {
        ultracode: Some(false),
        fast_mode: Some(false),
        thinking: Some(true),
    };
    let started = |picked, own| Started { picked, own };
    let plain = own(json!({}), "claude-opus-5");
    assert!(started(none, plain).runs(off, plain));
    assert!(started(off, plain).runs(none, plain));
    // One from before any of this was recorded.
    assert!(Started::default().runs(off, plain));
    for settings in [
        json!({ "ultracode": true }),
        json!({ "fastMode": true }),
        json!({ "alwaysThinkingEnabled": false }),
    ] {
        let now = own(settings, "claude-opus-5");
        assert!(!started(none, now).runs(off, now), "{now:?}");
        assert!(!started(off, now).runs(none, now), "{now:?}");
        // Started so; the person changed the setting since.
        assert!(!started(none, now).runs(off, plain), "{now:?}");
        assert!(started(none, now).runs(none, plain), "{now:?}");
    }
    let fast = Options {
        fast_mode: Some(true),
        ..none
    };
    assert!(!started(none, plain).runs(fast, plain));
    // Whether the setting counts there is not known.
    let fable = own(json!({ "fastMode": true }), "claude-fable-5-2");
    assert!(!started(none, fable).runs(fast, fable));
}
