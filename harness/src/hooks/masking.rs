//! A hook may leave between dispatch and the result, then come back to mask it.
//! The SDK reports removal without its cause or the owner's connection. Keep
//! the matching rules until restart, even if the new binding opts out.
use super::{HookBinding, HookPoint, HookRegistry, ON_POST_CALL_FN, runner};
use std::sync::{Arc, Mutex};
use tokio::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub enum MaskingHooks {
    #[default]
    Watch,
    Off,
    None,
    Required(Vec<String>),
}

impl std::str::FromStr for MaskingHooks {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, String> {
        match value {
            "" => Ok(Self::Off),
            "watch" => Ok(Self::Watch),
            "none" => Ok(Self::None),
            _ => {
                let mut names = Vec::new();
                for name in value.split(',') {
                    if !name.contains("::")
                        || !name.split("::").all(|part| {
                            !part.is_empty()
                                && part
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                        })
                    {
                        return Err("expected watch, none, an empty value or comma-separated hook function ids".into());
                    }
                    names.push(name.to_owned());
                }
                Ok(Self::Required(names))
            }
        }
    }
}

#[derive(Default)]
struct Rules {
    mode: MaskingHooks,
    since: Option<Instant>,
    unknown: bool,
    remembered: Vec<HookBinding>,
    generation: u64,
}

#[derive(Clone, Default)]
pub(super) struct Masking(Arc<Mutex<Rules>>);

impl Masking {
    pub(super) fn added(&self, binding: Option<&HookBinding>) {
        let mut rules = self.0.lock().unwrap();
        let Some(binding) = binding else {
            rules.unknown = true;
            return;
        };
        if binding.changes_result
            && !rules
                .remembered
                .iter()
                .any(|old| old.functions == binding.functions && old.sessions == binding.sessions)
        {
            // Store only the match, never an observer's payload.
            let mut scope = binding.clone();
            scope.payload = None;
            scope.inject_prompt = None;
            scope.retry_prompt = None;
            rules.remembered.push(scope);
        }
    }

    pub(super) fn removed(&self, target: &str) {
        let mut rules = self.0.lock().unwrap();
        if let MaskingHooks::Required(names) = &rules.mode
            && names.iter().any(|name| name == target)
        {
            rules.generation += 1;
        }
    }
}

impl HookRegistry {
    /// One initial snapshot, after registration on the same connection. The
    /// added hook covers subsequent changes, including reconnects.
    pub fn start_masking(&self, mode: MaskingHooks) {
        let off = matches!(mode, MaskingHooks::Off);
        self.masking.0.lock().unwrap().mode = mode;
        if off {
            return;
        }
        let registry = self.clone();
        tokio::spawn(async move {
            let mut delay = Duration::from_secs(1);
            while !registry.initial_observers().await {
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(60));
            }
        });
    }

    async fn initial_observers(&self) -> bool {
        let reply = self
            .iii
            .call(iii_sdk::CallRequest {
                function_id: "engine::observers::list".into(),
                payload: serde_json::json!({"function_id":ON_POST_CALL_FN}),
                action: None,
                timeout_ms: Some(5000),
            })
            .await;
        let Some(rows) = reply
            .as_ref()
            .ok()
            .and_then(|value| value["observers"].as_array())
        else {
            tracing::warn!("could not read post-call observers; will try again");
            return false;
        };
        for row in rows {
            let binding = HookBinding::parse(
                HookPoint::PostCall,
                "",
                row["target"]["function_id"].as_str().unwrap_or_default(),
                &row["args"],
            );
            self.masking.added(binding.as_ref().ok());
        }
        self.masking.0.lock().unwrap().since = Some(Instant::now());
        true
    }

    #[cfg(test)]
    pub(crate) fn test_masking(&self, mode: MaskingHooks) {
        let mut rules = self.masking.0.lock().unwrap();
        rules.mode = mode;
        rules.since = Some(Instant::now());
    }

    pub(crate) fn output_generation(&self, session: &str, namespace: &str) -> Option<u64> {
        let active = self.iii.observers(ON_POST_CALL_FN);
        let rules = self.masking.0.lock().unwrap();
        let masks = |b: &HookBinding| {
            b.changes_result
                && runner::sessions_match(b, session)
                && runner::functions_match(b, namespace, "shell::exec")
        };
        if rules.since.is_none()
            || rules.unknown
            || rules.remembered.iter().any(masks)
            || active.iter().any(|obs| {
                HookBinding::from_observer(HookPoint::PostCall, obs).map_or(true, |b| masks(&b))
            })
        {
            return None;
        }
        let ready = match &rules.mode {
            MaskingHooks::Off => false,
            MaskingHooks::Watch => rules
                .since
                .is_some_and(|at| at.elapsed() >= Duration::from_secs(60)),
            MaskingHooks::None => true,
            MaskingHooks::Required(names) => names
                .iter()
                .all(|name| active.iter().any(|obs| obs.target() == name)),
        };
        ready.then_some(rules.generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[tokio::test]
    async fn watch_counts_from_the_first_successful_list() {
        let fake = crate::side_chat::tests::Fake::new().await;
        let hooks = &fake.deps.hooks;
        let id = "engine::observers::list";
        fake.data.lock().unwrap().silent.insert(id.into());
        hooks.start_masking(MaskingHooks::Watch);
        let ready = || hooks.output_generation("s", "default").is_some();
        for attempt in 0..2 {
            let request = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Some(req) = fake.data.lock().unwrap().unanswered.take() {
                        break req;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert_eq!(request["function_id"], id);
            assert!(!ready());
            let result = if attempt == 0 {
                Value::Null
            } else {
                json!({"observers":[]})
            };
            fake.notices
                .send(json!({"type":"invocationresult","function_id":id,
                "invocation_id":request["invocation_id"],"result":result}))
                .unwrap();
        }
        tokio::time::timeout(Duration::from_secs(3), async {
            while hooks.masking.0.lock().unwrap().since.is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(!ready());
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(61)).await;
        assert!(ready());
    }
}
