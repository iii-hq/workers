use super::{AgentCache, Kind, PINNED};
#[cfg(test)]
use super::{Model, Speaks};
use sha2::{Digest, Sha256};

impl Kind {
    pub(super) fn pin(&self) -> Option<&'static Pinned> {
        PINNED.iter().copied().find(|p| p.kind.name == self.name)
    }

    pub(crate) fn fingerprint(&self, entry: &str, id: &str) -> String {
        let value = format!("{}-gateway:{entry}", self.name);
        // A resumed card would restore the previous model, even if a
        // different card is now the default.
        if self.supplies_card() {
            format!("{value}:{:x}", Sha256::digest(id.as_bytes()))
        } else {
            value
        }
    }

    // A missing default can prevent an ordinary ACP startup. The card
    // profile supplies its own model, so let that process answer for itself.
    pub(crate) fn supplies_card(&self) -> bool {
        self.pin().is_some_and(|p| p.by_mode)
    }
}

/// The process selects its model at launch. Only an explicit ACP
/// acknowledgment of that selection permits a prompt.
pub(crate) struct Pinned {
    pub(crate) kind: &'static Kind,
    pub(crate) args: fn(&str, &str) -> Vec<String>,
    pub(crate) by_mode: bool,
}

pub(crate) struct Fixed {
    pub(crate) args: Vec<String>,
    pub(crate) acp_id: String,
    pub(crate) by_mode: bool,
}

impl Fixed {
    pub(crate) fn confirmed(&self, cache: &AgentCache) -> bool {
        let listed = if self.by_mode {
            cache.mode()
        } else {
            cache.model()
        };
        listed.is_some_and(|option| {
            option.current.as_ref() == Some(&self.acp_id)
                && option.values.iter().any(|(id, _)| id == &self.acp_id)
        })
    }
}

#[cfg(test)]
pub(crate) fn example() -> Model {
    Model {
        id: "maker/example".into(),
        name: "Example".into(),
        window: 128000,
        longest: Some(8000),
        sees: true,
        efforts: vec!["low".into(), "high".into()],
        usual: Some("low".into()),
        speaks: Speaks::Chat,
        antigravity: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_fallback_and_an_unlisted_model_are_not_confirmation() {
        let mut cache = AgentCache::new("");
        let mut fixed = Fixed {
            args: vec![],
            acp_id: "p/a".into(),
            by_mode: false,
        };
        cache.legacy_models =
            Some(json!({"currentModelId":"p/b","availableModels":[{"modelId":"p/a","name":"A"}]}));
        assert!(!fixed.confirmed(&cache));
        fixed.acp_id = "p/b".into();
        assert!(!fixed.confirmed(&cache));
        fixed.acp_id = "p/a".into();
        cache.legacy_models.as_mut().unwrap()["currentModelId"] = json!("p/a");
        assert!(fixed.confirmed(&cache));
        fixed.by_mode = true;
        assert!(!fixed.confirmed(&cache));
    }
}
