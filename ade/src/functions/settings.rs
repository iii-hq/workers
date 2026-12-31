//! `ade::settings::*` — the settings that follow a person, for an agent they
//! asked to change one.
//!
//! What there is and what each can be stands in one compiled list
//! (`web/src/lib/personal/settings.json`): fixed words and numbers between two
//! limits, no text of an agent's own, and only the ones marked for agents. A
//! change is stored at once and counts in every browser; what it was before
//! stands beside it until the person presses Undo or Keep.

use std::collections::BTreeMap;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::theme_showing::{MOST_CHANGES, Showing};
use super::themes::{asking_chat, no_others};
use crate::configuration::personal::{self, CanBe, Setting};

const LIST_DOES: &str = "The settings of the console that follow the person to every browser, those an agent \
     may change: what each is, what it can be and what it is now. `value` is null while the person chose \
     nothing; then `default` counts.";

const SET_DOES: &str = "Change settings of the console for the person, such as light or dark, contrast or how \
     fast panels open. Only when the person asked for it, never on your own idea. `changes` has the ids from \
     `ade::settings::list`, each with its new value, or null for the console's own default. It counts at once \
     in every browser on this engine, and the person sees what changed, with Undo on the screen. \
     Tell the person what `note` says. At most 4 changes a minute, counted together with `ade::themes::set`; \
     several settings in one call are one change. For colours use `ade::themes::set`.";

#[derive(Debug, PartialEq)]
enum Refused {
    Invalid(String),
    TooMany(String),
    Unavailable(String),
}

fn remote(refused: Refused) -> Error {
    let (code, message) = match refused {
        Refused::Invalid(why) => ("SETTINGS_INVALID", why),
        Refused::TooMany(why) => ("SETTINGS_TOO_MANY", why),
        Refused::Unavailable(why) => ("SETTINGS_UNAVAILABLE", why),
    };
    Error::Remote {
        code: code.to_string(),
        message,
        stacktrace: None,
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The words it can be.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<Value>>,
    /// Or a whole number from here
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// to here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub default: Value,
    /// What was chosen, null for nothing.
    pub value: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    pub settings: Vec<Listed>,
}

fn listed((setting, value): (Setting, Value)) -> Listed {
    let (values, from, to) = match setting.can_be {
        CanBe::OneOf { values } => (Some(values), None, None),
        CanBe::Between { from, to } => (None, Some(from), Some(to)),
    };
    Listed {
        id: setting.id,
        name: setting.name,
        description: setting.description,
        values,
        from,
        to,
        unit: setting.unit,
        default: setting.default,
        value,
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SetInput {
    /// The settings to change: `{"console-interface-theme": "dark"}`.
    #[serde(default)]
    pub changes: BTreeMap<String, Value>,
    /// The chat that asks. iii names it itself when a chat calls this function
    /// directly; give the id in a call from code, a pipe or the CLI.
    #[serde(default)]
    pub session_id: Option<String>,
    /// What isn't a field; see `no_others`.
    #[serde(flatten)]
    #[schemars(skip)]
    pub others: Map<String, Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SetOutput {
    /// Whether anything is different now.
    pub changed: bool,
    /// What happened, to tell the person.
    pub note: String,
}

/// One setting an agent changed, for the person's Undo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Changed {
    id: String,
    /// What the person had, also after several changes by agents.
    was: Value,
    now: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
}

#[derive(Debug, PartialEq)]
struct Plan {
    /// All that can be undone afterwards.
    record: Vec<Changed>,
    writes: Vec<(String, Value)>,
}

fn can_be(setting: &Setting) -> String {
    let what = match &setting.can_be {
        CanBe::OneOf { values } => {
            let words: Vec<_> = values.iter().map(Value::to_string).collect();
            words.join(", ")
        }
        CanBe::Between { from, to } => format!("a whole number from {from} to {to}"),
    };
    format!("`{}` can be {what}, or null for the default", setting.id)
}

/// Checks all of it before anything is written.
fn plan(
    settings: &[(Setting, Value)],
    record: Vec<Changed>,
    changes: BTreeMap<String, Value>,
    asking: Option<&str>,
) -> Result<Plan, Refused> {
    let wrong = |why: String| Refused::Invalid(format!("{why}. Nothing was changed"));
    if changes.is_empty() {
        return Err(wrong("`changes` is empty".into()));
    }
    let find = |id: &str| settings.iter().find(|(setting, _)| setting.id == id);
    for (id, to) in &changes {
        let Some((setting, _)) = find(id) else {
            let id: String = id.chars().take(60).collect();
            return Err(wrong(format!(
                "there is no setting `{id}` that you can change; ade::settings::list has them"
            )));
        };
        if !to.is_null() && !setting.takes(to) {
            return Err(wrong(can_be(setting)));
        }
    }
    // One the person has changed since has nothing to undo any more.
    let mut record: Vec<_> = record
        .into_iter()
        .filter(|one| find(&one.id).is_some_and(|(_, value)| *value == one.now))
        .collect();
    let mut writes = Vec::new();
    for (id, to) in changes {
        let Some((_, value)) = find(&id).filter(|(_, value)| *value != to) else {
            continue;
        };
        let earlier = record.iter().position(|one| one.id == id);
        let was = earlier.map_or_else(|| value.clone(), |at| record.remove(at).was);
        if was != to {
            record.push(Changed {
                id: id.clone(),
                was,
                now: to.clone(),
                session_id: asking.map(str::to_string),
            });
        }
        writes.push((id, to));
    }
    Ok(Plan { record, writes })
}

fn in_words(setting: &Setting, value: &Value) -> String {
    let (value, own) = if value.is_null() {
        (&setting.default, ", the default")
    } else {
        (value, "")
    };
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_string);
    let unit = setting
        .unit
        .as_deref()
        .map_or_else(String::new, |unit| format!(" {unit}"));
    format!("{}: {text}{unit}{own}", setting.name)
}

fn note(settings: &[(Setting, Value)], plan: &Plan) -> String {
    let said: Vec<_> = plan
        .writes
        .iter()
        .filter_map(|(id, to)| {
            let (setting, _) = settings.iter().find(|(setting, _)| setting.id == *id)?;
            Some(in_words(setting, to))
        })
        .collect();
    let undo = plan
        .writes
        .iter()
        .any(|(id, _)| plan.record.iter().any(|one| one.id == *id));
    format!(
        "Changed in every browser on this engine: {}.{}",
        said.join("; "),
        if undo {
            " Undo on the screen brings back what the person had."
        } else {
            " That is what the person had before."
        }
    )
}

async fn set(
    iii: &IIIClient,
    showing: &Showing,
    input: SetInput,
    asking: Option<String>,
) -> Result<SetOutput, Refused> {
    no_others(&input.others, "`changes` and `session_id`").map_err(Refused::Invalid)?;
    let away = |error: String| {
        tracing::warn!(%error, "an agent's change of a setting failed");
        Refused::Unavailable(
            "the settings can't be read or stored right now; ade::settings::list says what they \
             are"
            .into(),
        )
    };
    let _turn = showing.turn.lock().await;
    let settings = personal::for_agents(iii).await.map_err(away)?;
    let record = personal::changed_by_agents(iii).await.map_err(away)?;
    let plan = plan(
        &settings,
        serde_json::from_value(record).unwrap_or_default(),
        input.changes,
        asking.as_deref(),
    )?;
    if plan.writes.is_empty() {
        return Ok(SetOutput {
            changed: false,
            note: "That is how it is already, so nothing changed.".into(),
        });
    }
    showing.room().map_err(|wait| {
        Refused::TooMany(format!(
            "agents changed the look or a setting {MOST_CHANGES} times in the last minute, which \
             is the most; nothing was changed, try again in {wait} s"
        ))
    })?;
    showing.count();
    // First what can be undone: a change nobody can see or undo is worse than
    // a note about one that didn't come, which no window shows.
    personal::keep_changed_by_agents(iii, &json!(plan.record))
        .await
        .map_err(away)?;
    for (id, value) in &plan.writes {
        personal::store(iii, id, value).await.map_err(away)?;
    }
    Ok(SetOutput {
        changed: true,
        note: note(&settings, &plan),
    })
}

pub(super) fn register(iii: &Arc<IIIClient>, showing: Arc<Showing>) {
    let client = iii.clone();
    iii.register_function(
        "ade::settings::list",
        RegisterFunction::new_async(move |_: ListInput| {
            let iii = client.clone();
            async move {
                let settings = personal::for_agents(&iii).await.map_err(|error| {
                    tracing::warn!(%error, "the personal settings can't be read");
                    remote(Refused::Unavailable(
                        "the settings can't be read right now".into(),
                    ))
                })?;
                Ok::<_, Error>(ListOutput {
                    settings: settings.into_iter().map(listed).collect(),
                })
            }
        })
        .description(LIST_DOES),
    );

    let client = iii.clone();
    iii.register_function(
        "ade::settings::set",
        RegisterFunction::new_async(move |mut input: SetInput| {
            let (iii, showing) = (client.clone(), showing.clone());
            async move {
                let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
                let asking = asking_chat(metadata.as_ref(), input.session_id.take());
                set(&iii, &showing, input, asking).await.map_err(remote)
            }
        })
        .description(SET_DOES),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: &str = "console-interface-theme";
    const OPACITY: &str = "console-menu-opacity";

    fn settings(chosen: &[(&str, Value)]) -> Vec<(Setting, Value)> {
        personal::list()
            .into_iter()
            .map(|setting| {
                let value = chosen.iter().find(|(id, _)| *id == setting.id);
                let value = value.map_or(Value::Null, |(_, value)| value.clone());
                (setting, value)
            })
            .collect()
    }

    fn changes(all: &[(&str, Value)]) -> BTreeMap<String, Value> {
        all.iter()
            .map(|(id, value)| (id.to_string(), value.clone()))
            .collect()
    }

    fn changed(id: &str, was: Value, now: Value) -> Changed {
        Changed {
            id: id.into(),
            was,
            now,
            session_id: Some("chat-1".into()),
        }
    }

    #[test]
    fn keeps_what_the_person_had_over_several_changes() {
        let first = plan(
            &settings(&[(THEME, json!("light"))]),
            vec![],
            changes(&[(THEME, json!("dark"))]),
            Some("chat-1"),
        )
        .unwrap();
        assert_eq!(first.writes, [(THEME.to_string(), json!("dark"))]);
        assert_eq!(
            first.record,
            [changed(THEME, json!("light"), json!("dark"))]
        );

        let now = settings(&[(THEME, json!("dark"))]);
        let second = plan(
            &now,
            first.record.clone(),
            changes(&[(THEME, json!("system")), (OPACITY, json!(60))]),
            Some("chat-1"),
        )
        .unwrap();
        assert!(
            second
                .record
                .contains(&changed(THEME, json!("light"), json!("system")))
        );
        assert!(
            second
                .record
                .contains(&changed(OPACITY, Value::Null, json!(60)))
        );

        // Back to what the person had: nothing to undo.
        let back = plan(
            &now,
            first.record,
            changes(&[(THEME, json!("light"))]),
            None,
        )
        .unwrap();
        assert_eq!(back.record, []);
        assert_eq!(back.writes.len(), 1);
        assert!(note(&now, &back).contains("what the person had before"));
    }

    #[test]
    fn a_choice_the_person_made_since_is_theirs() {
        let record = vec![changed(THEME, json!("light"), json!("dark"))];
        let now = settings(&[(THEME, json!("system"))]);
        let next = plan(
            &now,
            record,
            changes(&[(THEME, json!("dark"))]),
            Some("chat-1"),
        )
        .unwrap();
        assert_eq!(
            next.record,
            [changed(THEME, json!("system"), json!("dark"))]
        );
    }

    #[test]
    fn refuses_all_of_it_when_one_is_wrong() {
        for (id, value) in [
            ("console-style", json!("ade:calm")),
            ("console", json!({ "http_port": 1 })),
            (THEME, json!("url(//x)")),
            (OPACITY, json!(39)),
            (OPACITY, json!("60")),
        ] {
            let all = changes(&[("console-contrast", json!("more")), (id, value.clone())]);
            match plan(&settings(&[]), vec![], all, None) {
                Err(Refused::Invalid(why)) => {
                    assert!(why.ends_with("Nothing was changed"), "{why}")
                }
                other => panic!("{id} {value}: {other:?}"),
            }
        }
        assert!(plan(&settings(&[]), vec![], BTreeMap::new(), None).is_err());
    }

    #[test]
    fn says_what_changed_in_words() {
        let all = settings(&[(OPACITY, json!(60))]);
        let next = plan(
            &all,
            vec![],
            changes(&[(THEME, json!("dark")), (OPACITY, Value::Null)]),
            None,
        )
        .unwrap();
        assert_eq!(
            note(&all, &next),
            "Changed in every browser on this engine: Interface theme: dark; Menu opacity: 100 %, \
             the default. Undo on the screen brings back what the person had."
        );
        let same = plan(&all, vec![], changes(&[(OPACITY, json!(60))]), None).unwrap();
        assert_eq!(same.writes, []);
    }
}
