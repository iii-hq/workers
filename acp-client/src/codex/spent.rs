//! What a thread's model calls used, as ACP's `token_usage`: one per call,
//! each once. Codex tells its last call again when a thread is opened again
//! and while it compacts, and its total doesn't grow then. So a call is what
//! the total grew by. Of a review it tells nothing (tried with 0.156.0 and
//! 0.180.0).

use serde_json::{Value, json};

/// ACP's names, and Codex's.
const COUNTS: [(&str, &str); 6] = [
    ("totalTokens", "totalTokens"),
    ("inputTokens", "inputTokens"),
    ("cachedReadTokens", "cachedInputTokens"),
    ("cachedWriteTokens", "cacheWriteInputTokens"),
    ("outputTokens", "outputTokens"),
    ("thoughtTokens", "reasoningOutputTokens"),
];

#[derive(Debug, Default)]
pub struct Spent {
    /// The thread's total as last told.
    total: Option<Value>,
    /// The model has been at work since the thread was opened.
    begun: bool,
}

impl Spent {
    /// What Codex counts from now on is a call of this process.
    pub fn began(&mut self) {
        self.begun = true;
    }

    /// The update for the calls since the last one; none when Codex only
    /// says again what it said. `inputTokens` holds the cached ones, as
    /// Codex counts them.
    pub fn call(&mut self, usage: &Value) -> Option<Value> {
        let now = usage.get("total").filter(|total| total.is_object())?;
        let before = self.total.replace(now.clone());
        // Before its first turn here it is what an old thread used until now:
        // Codex tells that as it opens one, if there is anything to tell.
        let (counts, before) = match before {
            Some(before) => (now, before),
            None if self.begun => (&usage["last"], Value::Null),
            None => return None,
        };
        let mut grown = json!({});
        for (name, codexs) in COUNTS {
            // One this Codex doesn't count stays out.
            if let Some(count) = counts[codexs].as_u64() {
                let before = before[codexs].as_u64().unwrap_or(0);
                grown[name] = json!(count.saturating_sub(before));
            }
        }
        // A full context counts as a total with neither.
        let any = ["inputTokens", "outputTokens"]
            .iter()
            .any(|name| grown[name].as_u64().is_some_and(|count| count > 0));
        any.then(|| json!({"sessionUpdate": "token_usage", "usage": grown}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Codex tells after `total` input tokens, `last` of them in the last
    /// call.
    fn told(total: u64, last: u64) -> Value {
        let count = |input: u64| {
            json!({
                "totalTokens": input + input / 10, "inputTokens": input,
                "cachedInputTokens": input / 2, "cacheWriteInputTokens": 0,
                "outputTokens": input / 10, "reasoningOutputTokens": 0,
            })
        };
        json!({"total": count(total), "last": count(last), "modelContextWindow": 1000})
    }

    fn inputs(spent: &mut Spent, told: &[Value]) -> Vec<Option<u64>> {
        let calls = told.iter().map(|usage| spent.call(usage));
        calls
            .map(|call| call.map(|call| call["usage"]["inputTokens"].as_u64().unwrap()))
            .collect()
    }

    /// Of a thread whose turn has begun.
    fn at_work() -> Spent {
        let mut spent = Spent::default();
        spent.began();
        spent
    }

    #[test]
    fn a_call_is_told_in_acps_words() {
        let call = at_work().call(&told(100, 100)).unwrap();
        assert_eq!(
            call,
            json!({"sessionUpdate": "token_usage", "usage": {
                "totalTokens": 110, "inputTokens": 100, "cachedReadTokens": 50,
                "cachedWriteTokens": 0, "outputTokens": 10, "thoughtTokens": 0,
            }})
        );
    }

    /// As Codex 0.180.0 told a turn of two calls, a compaction and a turn
    /// after it.
    #[test]
    fn each_call_counts_once_a_compactions_too() {
        let estimate = json!({"total": told(600, 0)["total"], "last": {
            "totalTokens": 6309, "inputTokens": 0, "outputTokens": 0}});
        let events = [
            told(100, 100),
            told(300, 200),
            told(300, 200),
            told(600, 300),
            estimate,
            told(1000, 400),
        ];
        assert_eq!(
            inputs(&mut at_work(), &events),
            [Some(100), Some(200), None, Some(300), None, Some(400)]
        );
        // Two calls of the same size are two.
        assert_eq!(
            inputs(&mut at_work(), &[told(50, 50), told(100, 50)]),
            [Some(50), Some(50)]
        );
    }

    /// Prevents: a chat whose worker was restarted counts its last call twice.
    /// After its very first one, total and last are the same.
    #[test]
    fn what_an_old_thread_used_before_is_not_told_again() {
        for (old, next) in [
            (told(100, 100), told(150, 50)),
            (told(600, 300), told(650, 50)),
        ] {
            let mut spent = Spent::default();
            assert_eq!(spent.call(&old), None);
            spent.began();
            assert_eq!(spent.call(&old), None);
            assert_eq!(inputs(&mut spent, &[next]), [Some(50)]);
        }
    }

    /// Codex says nothing of a sub-agent as it opens it again.
    #[test]
    fn the_first_count_in_a_turn_is_a_call() {
        let events = [told(1100, 700), told(1150, 50)];
        assert_eq!(inputs(&mut at_work(), &events), [Some(700), Some(50)]);
    }

    /// Codex sets the total to the window's size then, with no other count.
    #[test]
    fn a_full_context_is_no_call_and_the_next_one_counts() {
        let full = json!({"total": {"totalTokens": 1000, "inputTokens": 0, "outputTokens": 0}});
        let events = [told(500, 500), full, told(70, 70)];
        assert_eq!(inputs(&mut at_work(), &events), [Some(500), None, Some(70)]);
        assert_eq!(at_work().call(&json!({})), None);
    }
}
