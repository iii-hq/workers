use serde_json::Value;

use super::*;
use crate::options::{Choice, Kind};

fn text(value: &str) -> OptionValue {
    OptionValue::Text(value.into())
}

const ON: OptionValue = OptionValue::Bool(true);
const OFF: OptionValue = OptionValue::Bool(false);

fn select(id: &str, values: &[&str]) -> AgentOption {
    let choice = |v: &&str| Choice {
        value: v.to_string(),
        name: v.to_string(),
        description: None,
    };
    AgentOption {
        id: id.into(),
        name: id.to_uppercase(),
        description: None,
        kind: Kind::Select(values.iter().map(choice).collect()),
        permission: id == "mode",
        current: Some(text(values[0])),
    }
}

fn fast() -> AgentOption {
    AgentOption {
        kind: Kind::Boolean,
        current: Some(OFF),
        ..select("fast", &[""])
    }
}

fn offer() -> Offer {
    Offer {
        agent: "Fake".into(),
        model: "small".into(),
        options: vec![select("mode", &["default", "auto"]), fast()],
        effort: Some(select("thought_level", &["low", "max"])),
        effort_elsewhere: false,
        modes: ["mode".to_string()].into(),
        defaults: list(&[(EFFORT, text("low")), ("fast", OFF)]),
    }
}

fn list(picks: &[(&str, OptionValue)]) -> Picks {
    (picks.iter())
        .map(|(id, value)| (id.to_string(), value.clone()))
        .collect()
}

/// A chat with `values` that had `sent`.
fn chat(sent: Option<Picks>, values: Picks) -> ChatRecord {
    ChatRecord {
        sent,
        values,
        ..ChatRecord::default()
    }
}

fn change(value: Option<OptionValue>, waits: bool) -> Vec<Change> {
    vec![Change {
        id: "fast".into(),
        value,
        waits,
    }]
}

#[test]
fn only_what_changed_in_the_list_is_a_new_pick() {
    let picked = list(&[("fast", ON)]);
    let first = plan(&picked, &chat(None, list(&[])), &offer()).unwrap();
    assert_eq!(first.changes, change(Some(ON), true));
    assert_eq!(first.reset_effort.as_deref(), Some("thought_level"));

    // The same list again changes nothing, also over a newer pick.
    let same = chat(Some(picked.clone()), picked.clone());
    assert_eq!(plan(&picked, &same, &offer()).unwrap(), Plan::default());
    let newer = chat(Some(picked.clone()), list(&[("fast", OFF)]));
    assert_eq!(plan(&picked, &newer, &offer()).unwrap(), Plan::default());
    let reset = chat(Some(picked.clone()), list(&[]));
    assert_eq!(plan(&picked, &reset, &offer()).unwrap(), Plan::default());

    // Another option's change is none of this one's.
    let more = list(&[("fast", ON), (EFFORT, text("max"))]);
    assert_eq!(plan(&more, &newer, &offer()).unwrap(), Plan::default());
    // Its own is.
    let off = list(&[("fast", OFF)]);
    let changed = plan(&off, &same, &offer()).unwrap();
    assert_eq!(changed.changes, change(Some(OFF), true));
}

#[test]
fn an_id_left_out_goes_back_to_its_default() {
    let fast = list(&[("fast", ON)]);
    let effort = list(&[(EFFORT, text("max"))]);
    let left = plan(&effort, &chat(Some(fast.clone()), fast.clone()), &offer()).unwrap();
    assert_eq!(left.changes, change(None, true));
    // Picked by `options::set` since: this list says nothing new about it.
    let set = chat(Some(effort.clone()), fast.clone());
    assert_eq!(plan(&effort, &set, &offer()).unwrap(), Plan::default());
    // An empty list, and a chat's first one, reset everything.
    let emptied = plan(&list(&[]), &set, &offer()).unwrap();
    assert_eq!(emptied.changes, change(None, true));
    assert_eq!(emptied.reset_effort.as_deref(), Some("thought_level"));
    let mut older = chat(None, fast);
    let first = plan(&effort, &older, &offer()).unwrap();
    assert_eq!(first.changes, change(None, true));
    // But for a pick that still waits for this turn.
    older.waiting.insert("fast".into());
    assert!(plan(&effort, &older, &offer()).unwrap().changes.is_empty());
    // An empty list that comes again does not.
    let again = chat(Some(list(&[])), list(&[("fast", ON)]));
    assert_eq!(plan(&list(&[]), &again, &offer()).unwrap(), Plan::default());
}

// Prevents: Fast picked in the model picker lost because the agent calls it
// `fast-mode`, or lists it as `on` and `off`.
#[test]
fn fast_mode_goes_by_the_agents_own_name() {
    let sent = |value: OptionValue| {
        [ModelOption {
            id: FAST_MODE.into(),
            value,
        }]
    };
    let codex = AgentOption {
        id: "fast-mode".into(),
        ..fast()
    };
    let words = select("fast-mode", &["off", "on"]);
    for (options, value) in [(vec![codex], ON), (vec![words], text("on"))] {
        assert_eq!(picks(&sent(ON), &options), list(&[("fast-mode", value)]));
    }
    // The row shows a switch also where the agent's own `fastMode` has words.
    let worded = [fast(), select(FAST_MODE, &["off", "on"])];
    let on = list(&[(FAST_MODE, text("on"))]);
    assert_eq!(picks(&sent(ON), &worded), on);
    // One without it, and one that has the id itself.
    let own = AgentOption {
        id: FAST_MODE.into(),
        ..fast()
    };
    let as_sent = list(&[(FAST_MODE, ON)]);
    assert_eq!(picks(&sent(ON), &[select("mode", &["a", "b"])]), as_sent);
    assert_eq!(picks(&sent(ON), &[fast(), own]), as_sent);
    // A value it does not have is the agent's option's to refuse.
    let wrong = picks(&sent(text("on")), &[fast()]);
    assert_eq!(wrong, list(&[("fast", text("on"))]));
}

#[test]
fn an_unknown_default_is_said() {
    let offer = Offer {
        defaults: list(&[]),
        ..offer()
    };
    let had = list(&[("fast", ON), (EFFORT, text("max"))]);
    let plan = plan(&list(&[]), &chat(Some(had.clone()), had), &offer).unwrap();
    assert_eq!(plan.reset_effort, None);
    // So nothing is set in its place.
    assert!(plan.changes.iter().all(|c| c.value.is_none() && !c.waits));
    assert_eq!(
        plan.notices,
        [stays("Fake", "FAST"), stays("Fake", "THOUGHT_LEVEL")]
    );
}

#[test]
fn a_wrong_value_is_refused_with_the_choices() {
    let refused = |id: &str, value| {
        plan(&list(&[(id, value)]), &chat(None, list(&[])), &offer()).unwrap_err()
    };
    let effort = "Fake has no effort level \"ultra\". It offers: low, max.";
    assert_eq!(refused(EFFORT, text("ultra")), effort);
    assert!(refused(EFFORT, ON).starts_with("Fake has no effort level true."));
    let switch = "Fake's FAST is on or off: send true or false.";
    assert_eq!(refused("fast", text("on")), switch);
}

// `warp` is a level nobody knows. Prevents: a chat that cannot go on after it
// moved to a model without its level, or that is told at every message.
#[test]
fn a_level_only_another_model_has_is_the_default_and_told_once() {
    let warp = list(&[(EFFORT, text("warp"))]);
    let moved = Offer {
        effort_elsewhere: true,
        ..offer()
    };
    let gone = plan(&warp, &chat(Some(warp.clone()), list(&[])), &moved).unwrap();
    assert_eq!(gone.reset_effort.as_deref(), Some("thought_level"));
    assert_eq!(gone.ignored, BTreeSet::from([EFFORT.to_string()]));
    assert_eq!(
        gone.notices,
        ["Fake has no effort level \"warp\" for this model, so it runs at its default."]
    );
    let told = ChatRecord {
        ignored: gone.ignored,
        effort_gone_in: gone.effort_gone_in,
        ..chat(Some(warp.clone()), list(&[]))
    };
    let again = plan(&warp, &told, &moved).unwrap();
    assert_eq!((again.reset_effort, again.notices.len()), (None, 0));
    // The next model without it has a default of its own.
    let moved_on = Offer {
        effort_elsewhere: true,
        model: "third".into(),
        ..offer()
    };
    let gone = plan(&warp, &told, &moved_on).unwrap();
    assert_eq!(gone.reset_effort.as_deref(), Some("thought_level"));
    assert_eq!(gone.notices.len(), 1);
    // Back in a model that has it.
    let has = Offer {
        effort: Some(select("thought_level", &["low", "warp"])),
        ..offer()
    };
    assert_eq!(plan(&warp, &told, &has).unwrap(), Plan::default());
    // Where the agent does not say its default, nothing is claimed about it.
    let silent = Offer {
        defaults: list(&[]),
        ..moved
    };
    let gone = plan(&warp, &chat(None, list(&[])), &silent).unwrap();
    assert_eq!(gone.reset_effort, None);
    assert_eq!(
        gone.notices,
        ["Fake has no effort level \"warp\" for this model, so it was ignored."]
    );
}

#[test]
fn an_option_the_model_lacks_is_ignored_once_and_comes_back_with_it() {
    let picked = list(&[("fast", ON)]);
    let without = Offer {
        options: vec![],
        ..offer()
    };
    let had = chat(Some(picked.clone()), picked.clone());
    let gone = plan(&picked, &had, &without).unwrap();
    assert_eq!(gone.changes, change(None, false));
    assert_eq!(
        gone.notices,
        ["Fake has no option \"fast\" for this model, so it was ignored."]
    );
    let ignored = ChatRecord {
        ignored: gone.ignored,
        ..chat(Some(picked.clone()), list(&[]))
    };
    assert!(
        plan(&picked, &ignored, &without)
            .unwrap()
            .notices
            .is_empty()
    );
    let back = plan(&picked, &ignored, &offer()).unwrap();
    assert_eq!(back.changes, change(Some(ON), true));
    assert!(back.ignored.is_empty());
}

// Prevents: "default" picked for the effort resetting the other options too.
#[test]
fn an_effort_at_default_is_only_the_efforts_reset() {
    let max = list(&[(EFFORT, text("max"))]);
    let default = list(&[(EFFORT, text(NO_EFFORT))]);
    let had = chat(Some(max.clone()), list(&[("fast", ON)]));
    let dropped = plan(&default, &had, &offer()).unwrap();
    assert!(dropped.changes.is_empty() && dropped.notices.is_empty());
    assert_eq!(dropped.reset_effort.as_deref(), Some("thought_level"));
    // The same again asks for nothing.
    let again = chat(Some(default.clone()), list(&[("fast", ON)]));
    assert_eq!(plan(&default, &again, &offer()).unwrap(), Plan::default());
    // An agent with a level of that name has it picked like any other.
    let own = Offer {
        effort: Some(select("thought_level", &["low", NO_EFFORT])),
        ..offer()
    };
    assert_eq!(plan(&default, &had, &own).unwrap(), Plan::default());
    assert_eq!(
        named_effort(&default, own.effort.as_ref()),
        Some(&text(NO_EFFORT))
    );
    assert_eq!(named_effort(&default, offer().effort.as_ref()), None);
    // One with no effort at all has nothing to say about it.
    let none = Offer {
        effort: None,
        ..offer()
    };
    assert_eq!(plan(&default, &again, &none).unwrap(), Plan::default());
}

// Prevents: a repeated list undoing a newer pick because an older client named
// an effort in between.
#[test]
fn an_older_clients_effort_undoes_only_the_effort() {
    let fast = list(&[("fast", ON)]);
    let mut between = chat(Some(list(&[])), fast);
    between.named_since = Some("max".into());
    let again = plan(&list(&[]), &between, &offer()).unwrap();
    assert!(again.changes.is_empty());
    assert_eq!(again.reset_effort.as_deref(), Some("thought_level"));
}

#[test]
fn what_is_told_of_a_pick_leaves_the_default_out() {
    let mut live = AgentCache::new("fp");
    live.absorb_session(&json!({"configOptions": [{"id": "level", "name": "Level",
        "category": "thought_level", "type": "select", "currentValue": "low",
        "options": [{"value": "low", "name": "Low"}, {"value": "max", "name": "Max"}]}]}));
    let told = |value: &str| {
        let picks = list(&[(EFFORT, text(value))]);
        untaken("Fake", &picks, &chat(None, list(&[])), &live).len()
    };
    assert_eq!((told(NO_EFFORT), told("low"), told("max")), (0, 0, 1));
}

#[test]
fn a_pick_made_while_the_turn_starts_is_newer() {
    let before = chat(None, list(&[]));
    let mut now = chat(None, list(&[("fast", ON)]));
    // The agent's own change is not a person's.
    assert!(!set_since(&now, &before, "fast"));
    now.waiting.insert("fast".into());
    assert!(set_since(&now, &before, "fast"));
    assert!(!set_since(&now, &now.clone(), "fast"));
}

// Prevents: a message that loosens what the agent may do, and one that names a
// mode and runs in another, which the agent may change to at any time.
#[test]
fn a_mode_is_never_taken_nor_dropped() {
    let mut had = chat(None, list(&[("mode", text("default"))]));
    had.picks.insert("mode".into());
    for value in ["auto", "default"] {
        assert_eq!(
            plan(&list(&[("mode", text(value))]), &had, &offer()).unwrap_err(),
            format!(
                "Fake's MODE is not set with a message: pick \"{value}\" in the chat's options."
            )
        );
    }
    // A list without it, or an empty one, does not drop it.
    for picks in [list(&[]), list(&[(EFFORT, text("max"))])] {
        assert!(plan(&picks, &had, &offer()).unwrap().changes.is_empty());
    }
}

/// The modes of the agent that `command` runs.
fn modes(command: &str) -> &'static Modes {
    let raw = json!({"agents": {"k": {"command": command}}});
    let settings = crate::config::parse(&crate::config::RawConfig::from_value(&raw));
    &Habits::of(&settings.agents["k"]).modes
}

// Prevents: a message switching on Kiro's Autopilot, or naming one of Kiro's
// agents, which can bring tools that run unasked.
#[test]
fn an_agents_own_option_is_kept_from_messages_beside_its_mode() {
    let none = AgentCache::new("fp");
    let ids = |command| mode_ids(modes(command), &none, &none, &chat(None, list(&[])));
    // The other can be a wrapper that runs Kiro.
    let (kiro, other) = (ids("kiro-cli"), ids("other"));
    assert!(PERMISSION_OPTIONS.contains(&"autopilot"));
    for id in PERMISSION_OPTIONS {
        assert!(kiro.contains(id) && other.contains(id), "{id}");
    }
}

// Prevents: a mode by another id, on a model that has it with one value or not
// at all, passing for an unknown option, and the turn running in a looser one.
#[test]
fn a_mode_the_model_lacks_is_still_one() {
    let approval = |values: &[&str]| {
        let options: Vec<Value> = (values.iter())
            .map(|v| json!({"value": v, "name": v}))
            .collect();
        json!({"id": "approval", "name": "Approval", "category": "mode", "type": "select",
            "currentValue": values[0], "options": options})
    };
    let session = |model: &str, more: Option<Value>| {
        let mut options = vec![json!({"id": "model", "name": "Model", "category": "model",
            "type": "select", "currentValue": model,
            "options": [{"value": "a", "name": "a"}, {"value": "b", "name": "b"}]})];
        options.extend(more);
        json!({ "configOptions": options })
    };
    for in_b in [Some(approval(&["auto"])), None] {
        let mut shared = AgentCache::new("fp");
        shared.absorb_session(&session("a", Some(approval(&["strict", "auto"]))));
        assert!(shared.absorb_config_answer(&session("b", in_b)));
        let live = AgentCache::new("fp");
        let modes = mode_ids(modes("other"), &live, &shared, &chat(None, list(&[])));
        assert!(modes.contains("approval"), "{modes:?}");
        let named = list(&[("approval", text("strict"))]);
        let offer = Offer { modes, ..offer() };
        assert!(plan(&named, &chat(None, list(&[])), &offer).is_err());
    }
}
