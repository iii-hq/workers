//! A default held against what its harness lists now: its model may be gone,
//! or no longer have an option that was picked.
use serde_json::Value;

use super::Why;
use super::setting::Selection;
use crate::functions::harnesses::{HarnessModelsResponse, III};
use crate::functions::model_options::PickValue;

/// A default that can run: what its model has of it.
#[derive(Debug, PartialEq)]
pub(super) struct Fitted {
    pub(super) selection: Selection,
    /// The ids of its modes, which decide what an agent asks before it acts.
    /// `None` where nothing says which they are.
    pub(super) modes: Option<Vec<String>>,
    /// [`super::NewChatModelResponse::person_only`].
    pub(super) person_only: Vec<String>,
}

impl Fitted {
    /// As it was picked, where nothing says what the model has. An option of
    /// another harness can then be a mode.
    pub(super) fn unread(selection: &Selection) -> Self {
        let options = selection.options.iter();
        let foreign = options.filter(|_| selection.harness != III);
        Self {
            selection: selection.clone(),
            modes: (selection.harness == III).then(Vec::new),
            person_only: foreign.map(|pick| pick.id.clone()).collect(),
        }
    }
}

/// `selection` held against its harness's list: what the model has of it, or
/// why it cannot run. A list with no models says nothing.
pub(super) fn fit(selection: &Selection, list: &HarnessModelsResponse) -> Result<Fitted, Why> {
    if list.models.is_empty() {
        return Ok(Fitted::unread(selection));
    }
    let (provider, id) = selection.route();
    let group = list.providers.iter().find(|group| group.id == provider);
    if group.is_some_and(|group| group.configured == Some(false)) {
        return Err(Why::SignedOut);
    }
    if group.is_some_and(|group| group.available == Some(false)) {
        return Err(Why::NoModel);
    }
    let mut rows = list.models.iter();
    let row = rows
        .find(|row| row.provider == provider && row.id == id)
        .ok_or(Why::NoModel)?;
    // An older router describes nothing: then the model's provider judges.
    let described = row.extra.get("option_descriptors");
    let Some(described) = described.and_then(Value::as_array) else {
        return Ok(Fitted::unread(selection));
    };
    let mut fitted = Fitted::unread(selection);
    fitted.person_only.clear();
    let mut modes = Vec::new();
    fitted.selection.options.retain(|pick| {
        let mut options = described.iter();
        let option = options.find(|option| option["id"] == pick.id.as_str());
        let Some(option) = option.filter(|option| has(option, &pick.value)) else {
            return false;
        };
        let mode = option["role"] == "mode";
        if mode {
            modes.push(pick.id.clone());
        }
        if mode || keeps_going(option, &pick.value) {
            fitted.person_only.push(pick.id.clone());
        }
        true
    });
    fitted.modes = Some(modes);
    Ok(fitted)
}

/// Whether the described `option` can have `value`.
fn has(option: &Value, value: &PickValue) -> bool {
    match value {
        PickValue::Switch(_) => option["type"] == "boolean",
        PickValue::Choice(choice) => chosen(option, choice).is_some(),
    }
}

/// The row of `choice` in the described `option`.
fn chosen<'a>(option: &'a Value, choice: &str) -> Option<&'a Value> {
    let mut choices = option["options"].as_array()?.iter();
    choices.find(|own| own["id"] == choice)
}

/// Whether the model goes on by itself at `value`, as its harness says.
fn keeps_going(option: &Value, value: &PickValue) -> bool {
    let PickValue::Choice(choice) = value else {
        return false;
    };
    chosen(option, choice).is_some_and(|own| own["keeps_going"] == true)
}
