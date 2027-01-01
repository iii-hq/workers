//! The effort a request asks for, held against what the model's row lists. A
//! level the row has is sent in its own word, so one that is new at the
//! provider needs nothing here.
use serde_json::Value;

use crate::catalog::model_manifest::EFFORT_ORDER;
use crate::types::model::{Model, ThinkingLevel};

/// The levels of `row`, without a vendor's word for off; `None` when it does
/// not list any.
fn listed(row: Option<&Model>) -> Option<Vec<&str>> {
    let efforts = row?.reasoning_efforts.as_ref()?;
    let levels = efforts.iter().map(|level| level.effort.as_str());
    let levels: Vec<&str> = levels.filter(|level| *level != "none").collect();
    (!levels.is_empty()).then_some(levels)
}

/// Whether `row` lists a level at all, off aside.
pub fn lists(row: Option<&Model>) -> bool {
    listed(row).is_some()
}

/// The provider's own word for off, where `row` lists it: left out, the model
/// would reason at its default.
fn off(row: Option<&Model>) -> Option<String> {
    let efforts = row?.reasoning_efforts.as_ref()?;
    let none = efforts.iter().any(|level| level.effort == "none");
    none.then(|| "none".to_string())
}

/// Whether the exact level of `options` says off.
pub fn is_off(options: Option<&Value>) -> bool {
    let named = options.and_then(|options| options.get("reasoning_effort")?.as_str());
    named.is_some_and(|named| ["off", "none"].contains(&named.trim().to_ascii_lowercase().as_str()))
}

/// Whether `word`, from a worker's own table, may go out: `row` lists it, or
/// lists nothing.
pub fn takes(word: &str, row: Option<&Model>) -> bool {
    listed(row).is_none_or(|levels| levels.contains(&word))
}

/// The exact level of `provider_options.<provider>.reasoning_effort`. `None`
/// leaves it to `level`, the shared word: none was named, it is off and the row
/// has no word for that, the row says that the model has no levels (one that goes
/// on from another model gets here), or the model lacks it and the shared word
/// says how near to come. `Err` for one the model lacks with nothing else to go by: it must
/// not run, and bill, at another level.
pub fn exact(
    level: Option<ThinkingLevel>,
    options: Option<&Value>,
    row: Option<&Model>,
) -> Result<Option<String>, String> {
    let named = match options.and_then(|options| options.get("reasoning_effort")) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(named)) => named.trim().to_ascii_lowercase(),
        Some(other) => {
            return Err(format!(
                "reasoning_effort must be the name of a level, not {other}"
            ));
        }
    };
    match named.as_str() {
        "" | "default" => return Ok(None),
        "off" | "none" => return Ok(off(row)),
        _ => {}
    }
    let Some(listed) = listed(row) else {
        // Nobody says which ones there are: as asked, unless a shared word
        // leaves it to what the worker knows.
        let unsaid = row.is_none_or(|row| row.reasoning_efforts.is_none());
        return Ok((unsaid && level.is_none()).then_some(named));
    };
    if listed.contains(&named.as_str()) {
        return Ok(Some(named));
    }
    if level.is_some() {
        return Ok(None);
    }
    Err(format!(
        "reasoning effort {named:?} is not supported by this model; choose one of: {}",
        listed.join(", ")
    ))
}

/// The level of `row` nearest to the shared word `level`: that one, else the
/// next lower, else the lowest. `None` when the row lists none, or has no word for
/// off.
pub fn nearest(level: ThinkingLevel, row: Option<&Model>) -> Option<String> {
    let word = match level {
        ThinkingLevel::Off => return off(row),
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::Xhigh => "xhigh",
    };
    let listed = listed(row)?;
    let rank = |level: &str| EFFORT_ORDER.iter().position(|known| *known == level);
    let asked = rank(word)?;
    let known = || {
        let levels = listed.iter().copied();
        levels.filter_map(|level| Some((rank(level)?, level)))
    };
    let below = known().filter(|(at, _)| *at <= asked).max();
    let near = below.or_else(|| known().min());
    near.map(|(_, level)| level.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(efforts: &[&str]) -> Model {
        let efforts: Vec<Value> = efforts.iter().map(|e| json!({ "effort": e })).collect();
        serde_json::from_value(json!({
            "id": "m", "provider": "p", "context_window": 1, "max_output_tokens": 1,
            "reasoning_efforts": efforts,
        }))
        .unwrap()
    }

    // `warp` is a level nobody knows. Prevents: a level the picker shows and
    // the request leaves out.
    #[test]
    fn a_listed_level_is_sent_in_its_own_word() {
        let row = row(&["none", "low", "warp", "max"]);
        let ask = |level, word: &str| {
            exact(
                level,
                Some(&json!({ "reasoning_effort": word })),
                Some(&row),
            )
        };
        assert_eq!(ask(None, "warp"), Ok(Some("warp".to_string())));
        assert_eq!(ask(None, " Max "), Ok(Some("max".to_string())));
        for unsaid in ["", "default"] {
            assert_eq!(ask(None, unsaid), Ok(None), "{unsaid}");
        }
        // Prevents: Off picked, and the model reasons and bills all the same.
        for off in ["off", "none"] {
            assert_eq!(ask(None, off), Ok(Some("none".to_string())), "{off}");
        }
        // A shared word beside it says how near to come; alone it is a typo.
        assert_eq!(ask(Some(ThinkingLevel::High), "high"), Ok(None));
        let refused = ask(None, "wrap").unwrap_err();
        assert!(
            refused.ends_with("choose one of: low, warp, max"),
            "{refused}"
        );
        assert_eq!(exact(None, None, Some(&row)), Ok(None));
        assert!(exact(None, Some(&json!({ "reasoning_effort": 3 })), None).is_err());
        let warp = json!({ "reasoning_effort": "warp" });
        let sent = exact(None, Some(&warp), None);
        assert_eq!(sent, Ok(Some("warp".to_string())));
    }

    // Prevents: `max` going on from the model before to one without levels,
    // whose provider refuses the whole request over it.
    #[test]
    fn a_model_that_says_it_has_no_levels_is_sent_none() {
        let max = json!({ "reasoning_effort": "max" });
        for efforts in [&[][..], &["none"]] {
            let row = row(efforts);
            assert_eq!(exact(None, Some(&max), Some(&row)), Ok(None));
            assert!(!lists(Some(&row)));
        }
        assert!(lists(Some(&row(&["low"]))) && !lists(None));
    }

    #[test]
    fn a_shared_word_goes_to_the_nearest_listed_level() {
        let row = row(&["none", "low", "warp", "high", "max"]);
        for (level, want) in [
            (ThinkingLevel::Off, Some("none")),
            (ThinkingLevel::Minimal, Some("low")),
            (ThinkingLevel::Medium, Some("low")),
            (ThinkingLevel::Xhigh, Some("high")),
        ] {
            assert_eq!(nearest(level, Some(&row)).as_deref(), want, "{level:?}");
        }
        assert_eq!(nearest(ThinkingLevel::High, None), None);
        assert_eq!(nearest(ThinkingLevel::Off, None), None);
        assert!(takes("low", Some(&row)) && !takes("medium", Some(&row)));
        assert!(takes("medium", None));
    }
}
