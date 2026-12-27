//! What a turn used, from what its agent says: tokens and cost, for the
//! harness's daily usage and for the turn's answer in the conversation.
//!
//! Tokens come from ACP's `token_usage`, one per model call and never sent
//! again (<https://agentclientprotocol.com/rfds/token-usage>). An agent that
//! sends none may give the prompt's total at its end: `usage` beside
//! `_meta.quota`, as the Codex, Claude Code and Gemini adapters do. Without
//! that `_meta.quota` a `usage` there isn't read, because ACP left open
//! whether it is the prompt's or the session's.
//!
//! The cost is a running total of the agent's session (`cost` of
//! `usage_update`), so a turn's is what it grew by. The last total is kept in
//! the conversation's row: an agent that opens its session again goes on from
//! it, and the turns before aren't counted twice. A turn's cost is known only
//! when the agent says a total after the prompt went out and the one before is
//! known too; else what it grew by waits for the next turn.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The kind of the update that tells one model call's tokens.
pub const CALL: &str = "token_usage";

/// A turn's use, as `harness::turn::report` and an assistant message's
/// `usage` name it. What the agent doesn't say is left out.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// Only in the report; a message has its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Without the cached part, as iii's own providers count it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    /// Part of `output`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

impl Usage {
    /// The counters alone, as a message carries them: it has its own `model`.
    pub fn counters(&self) -> Option<Usage> {
        let counters = Usage {
            model: None,
            ..self.clone()
        };
        (counters != Usage::default()).then_some(counters)
    }
}

#[derive(Debug, Default)]
pub struct Spend {
    /// The session's cost so far; `None` while nobody knows where it stood.
    total: Option<f64>,
    /// The agent said a cost, now or before its session was opened again.
    said: bool,
    /// The last cost of a session being opened again.
    reopened: Option<f64>,
    /// What it grew by and no turn reported yet.
    cost: f64,
    /// The prompt is out, and the total before it is known.
    asked: bool,
    /// The agent said a total since then.
    told: bool,
    calls: Option<Usage>,
    /// The models of `calls`; more than one names none.
    models: Vec<String>,
}

impl Spend {
    /// Of a new agent session.
    pub fn new_session() -> Spend {
        Spend {
            total: Some(0.0),
            ..Spend::default()
        }
    }

    /// Of a session to open again, with the total its row kept. With none,
    /// the first cost only says where it stands.
    pub fn resumed(total: Option<f64>) -> Spend {
        Spend {
            total,
            said: total.is_some(),
            ..Spend::default()
        }
    }

    /// The session's cost as far as its turns reported it, for its row; `None`
    /// for an agent that says none: should it begin to, its first total isn't
    /// one turn's.
    pub fn total(&self) -> Option<f64> {
        let total = self.total.filter(|_| self.said)?;
        Some((total - self.cost).max(0.0))
    }

    /// The turn's prompt goes out.
    pub fn prompted(&mut self) {
        self.asked = true;
        self.told = false;
    }

    /// A `usage_update` the agent sent while it opened its session again. It
    /// may count up from zero to where it was, so only the last one counts.
    pub fn reopening(&mut self, update: &Value) {
        if let Some(amount) = usd(update) {
            self.reopened = Some(amount);
        }
    }

    /// The session is open: what it grew by since its row was saved is a turn
    /// the worker didn't see end. A smaller total is a count begun anew.
    pub fn reopened(&mut self) {
        let Some(amount) = self.reopened.take() else {
            return;
        };
        match self.total {
            Some(total) if amount >= total => self.grew(amount),
            _ => {
                self.total = Some(amount);
                self.said = true;
            }
        }
    }

    /// A live `usage_update`.
    pub fn session_cost(&mut self, update: &Value) {
        if let Some(amount) = usd(update) {
            self.grew(amount);
        }
    }

    fn grew(&mut self, amount: f64) {
        self.said = true;
        let before = self.total.replace(amount);
        let Some(before) = before else {
            // Nobody knows how much of it is this turn's.
            self.asked = false;
            return;
        };
        self.told |= self.asked;
        // A smaller one: the agent began to count again.
        let by = if amount >= before {
            amount - before
        } else {
            amount
        };
        self.cost += by;
    }

    /// A `token_usage`, of the session or of a sub-agent's.
    pub fn call(&mut self, update: &Value) {
        let Some(call) = update.get("usage").and_then(|usage| tokens(usage, true)) else {
            return;
        };
        let calls = self.calls.get_or_insert_default();
        add(&mut calls.input, call.input);
        add(&mut calls.output, call.output);
        add(&mut calls.cache_read, call.cache_read);
        add(&mut calls.cache_write, call.cache_write);
        add(&mut calls.reasoning, call.reasoning);
        if let Some(model) = update.get("model").and_then(Value::as_str)
            && !self.models.iter().any(|m| m == model)
        {
            self.models.push(model.to_string());
        }
    }

    /// What the turn used, once: its calls, or else the total in the
    /// prompt's `answer`. `model` is the one the conversation runs on; it is
    /// all there is of a turn whose agent says nothing.
    pub fn take(&mut self, answer: Option<&Value>, model: Option<String>) -> Option<Usage> {
        let models = std::mem::take(&mut self.models);
        let (used, models) = match self.calls.take() {
            Some(calls) => (Some(calls), models),
            None => answer.map_or((None, vec![]), of_prompt),
        };
        let told = self.told;
        (self.asked, self.told) = (false, false);
        let cost_usd = told.then(|| std::mem::take(&mut self.cost));
        let named = match &models[..] {
            [one] => Some(one.clone()),
            _ => None,
        };
        let usage = Usage {
            model: named.or(model),
            cost_usd,
            ..used.unwrap_or_default()
        };
        (usage != Usage::default()).then_some(usage)
    }
}

fn add(to: &mut Option<u64>, more: Option<u64>) {
    if let Some(more) = more {
        *to = Some(to.unwrap_or(0).saturating_add(more));
    }
}

/// The amount of a `usage_update`'s `cost`, in US dollars only: iii counts in
/// them and has no rate for others.
fn usd(update: &Value) -> Option<f64> {
    let cost = update.get("cost")?;
    let currency = cost.get("currency")?.as_str()?;
    let amount = cost.get("amount")?.as_f64()?;
    (currency.eq_ignore_ascii_case("USD") && amount.is_finite() && amount >= 0.0).then_some(amount)
}

/// The total of a prompt's answer (v1) or idle state (v2), and its models.
fn of_prompt(answer: &Value) -> (Option<Usage>, Vec<String>) {
    let quota = answer.pointer("/_meta/quota").filter(|q| q.is_object());
    let (Some(quota), Some(usage)) = (quota, answer.get("usage")) else {
        return (None, vec![]);
    };
    // The adapters differ in whether `inputTokens` holds the cached part; the
    // total tells.
    let count = |name: &str| usage.get(name).and_then(Value::as_u64).unwrap_or(0);
    let both = count("inputTokens").saturating_add(count("outputTokens"));
    let used = tokens(usage, count("totalTokens") == both);
    let rows = quota.get("model_usage").and_then(Value::as_array);
    let models = rows.into_iter().flatten();
    let models = models.filter_map(|row| row.get("model")?.as_str());
    (used, models.map(str::to_string).collect())
}

/// ACP's `Usage` in iii's words; `cached_in_input` when its `inputTokens`
/// holds what was read from and written to the cache.
fn tokens(usage: &Value, cached_in_input: bool) -> Option<Usage> {
    let count = |name: &str| usage.get(name).and_then(Value::as_u64);
    let (input, output) = (count("inputTokens"), count("outputTokens"));
    input.or(output)?;
    let (cache_read, cache_write) = (count("cachedReadTokens"), count("cachedWriteTokens"));
    let cached = cache_read
        .unwrap_or(0)
        .saturating_add(cache_write.unwrap_or(0));
    let fresh = match cached_in_input {
        true => input.map(|input| input.saturating_sub(cached)),
        false => input,
    };
    Some(Usage {
        input: fresh,
        output,
        cache_read,
        cache_write,
        reasoning: count("thoughtTokens"),
        ..Usage::default()
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn cost(amount: f64) -> Value {
        json!({"sessionUpdate": "usage_update", "used": 1, "size": 2, "cost": {"amount": amount, "currency": "USD"}})
    }

    /// The cost of a turn whose agent says `totals` after its prompt.
    fn turn(spend: &mut Spend, totals: &[f64]) -> Option<f64> {
        spend.prompted();
        for total in totals {
            spend.session_cost(&cost(*total));
        }
        spend.take(None, None).and_then(|usage| usage.cost_usd)
    }

    #[test]
    fn a_turn_costs_what_the_sessions_total_grew_by() {
        let mut spend = Spend::new_session();
        assert_eq!(turn(&mut spend, &[0.25, 0.75]), Some(0.75));
        assert_eq!(turn(&mut spend, &[]), None, "taken once");
        assert_eq!(turn(&mut spend, &[1.0]), Some(0.25));
        assert_eq!(
            turn(&mut spend, &[1.0]),
            Some(0.0),
            "a turn that cost nothing"
        );
        assert_eq!(spend.total(), Some(1.0));
    }

    #[test]
    fn a_session_opened_again_doesnt_count_its_earlier_turns() {
        // With the total its row kept.
        let mut spend = Spend::resumed(Some(2.0));
        spend.reopening(&cost(2.0));
        spend.reopened();
        assert_eq!(turn(&mut spend, &[2.5]), Some(0.5));
        // With none kept: the first total only says where it stands, and what
        // came after it is this turn's in part only.
        let mut spend = Spend::resumed(None);
        assert_eq!(turn(&mut spend, &[7.0, 7.5]), None);
        assert_eq!(turn(&mut spend, &[8.0]), Some(1.0));
    }

    #[test]
    fn a_cost_said_only_before_the_prompt_isnt_the_turns() {
        for mut spend in [Spend::new_session(), Spend::resumed(Some(0.0))] {
            spend.session_cost(&cost(0.0));
            assert_eq!(turn(&mut spend, &[]), None);
        }
        // What it grew by meanwhile waits, also in the row.
        let mut spend = Spend::resumed(Some(2.0));
        spend.reopening(&cost(3.0));
        spend.reopened();
        assert_eq!(turn(&mut spend, &[]), None);
        assert_eq!(spend.total(), Some(2.0));
        assert_eq!(turn(&mut spend, &[3.5]), Some(1.5));
        assert_eq!(spend.total(), Some(3.5));
    }

    #[test]
    fn only_the_last_total_of_a_reopening_counts() {
        let mut spend = Spend::resumed(Some(2.0));
        for total in [0.0, 1.0, 3.0] {
            spend.reopening(&cost(total));
        }
        spend.reopened();
        // With a turn the worker didn't see end.
        assert_eq!(turn(&mut spend, &[3.5]), Some(1.5));
    }

    #[test]
    fn a_total_that_got_smaller_is_a_count_begun_anew() {
        let mut spend = Spend::resumed(Some(2.0));
        spend.reopening(&cost(0.0));
        spend.reopened();
        assert_eq!(turn(&mut spend, &[0.5]), Some(0.5));
        assert_eq!(turn(&mut spend, &[0.25]), Some(0.25));
    }

    #[test]
    fn a_total_of_zero_is_known_and_a_total_never_said_is_not() {
        let mut spend = Spend::new_session();
        assert_eq!(spend.total(), None);
        assert_eq!(turn(&mut spend, &[0.0]), Some(0.0));
        assert_eq!(spend.total(), Some(0.0));
        assert_eq!(turn(&mut Spend::resumed(Some(0.0)), &[0.5]), Some(0.5));
    }

    #[test]
    fn a_turn_whose_agent_says_nothing_names_its_model() {
        let used = Spend::new_session()
            .take(None, Some("chosen".into()))
            .unwrap();
        assert_eq!(used.model.as_deref(), Some("chosen"));
        assert_eq!(used.counters(), None);
    }

    #[test]
    fn a_call_with_one_of_its_counts_keeps_it() {
        let mut spend = Spend::new_session();
        spend.call(&json!({"usage": {"totalTokens": 9, "inputTokens": 7}}));
        spend.call(&json!({"usage": {"totalTokens": 9}}));
        let used = spend.take(None, None).unwrap();
        assert_eq!((used.input, used.output), (Some(7), None));
    }

    #[test]
    fn another_currency_and_a_broken_amount_are_no_cost() {
        let mut spend = Spend::new_session();
        spend.prompted();
        for cost in [
            json!({"amount": 3, "currency": "EUR"}),
            json!({"amount": -1, "currency": "USD"}),
            json!({"amount": "3", "currency": "USD"}),
            json!({"amount": 3}),
            Value::Null,
        ] {
            spend.session_cost(&json!({"sessionUpdate": "usage_update", "cost": cost}));
        }
        assert_eq!(spend.take(None, None), None);
    }

    #[test]
    fn calls_add_up_without_the_cached_part_of_the_input() {
        let mut spend = Spend::new_session();
        let call = json!({"sessionUpdate": "token_usage", "model": "m-1", "usage": {
            "totalTokens": 50, "inputTokens": 40, "cachedReadTokens": 30, "cachedWriteTokens": 0,
            "outputTokens": 10, "thoughtTokens": 4}});
        spend.call(&call);
        spend.call(&call);
        // The prompt's own total would count them a second time.
        let answer = json!({"usage": {"totalTokens": 100, "inputTokens": 80, "outputTokens": 20}, "_meta": {"quota": {}}});
        assert_eq!(
            spend.take(Some(&answer), Some("chosen".into())),
            Some(Usage {
                model: Some("m-1".into()),
                input: Some(20),
                output: Some(20),
                cache_read: Some(60),
                cache_write: Some(0),
                reasoning: Some(8),
                cost_usd: None,
            })
        );
    }

    #[test]
    fn a_prompts_total_is_read_in_either_way_of_counting_the_cache() {
        let quota = json!({"quota": {"model_usage": [{"model": "gpt-5.5"}]}});
        // Codex: the input without the cached part. Gemini: with it.
        for (input, total) in [(10, 50), (40, 50)] {
            let answer = json!({"stopReason": "end_turn", "_meta": quota, "usage": {
                "totalTokens": total, "inputTokens": input, "cachedReadTokens": 30, "outputTokens": 10}});
            let used = Spend::new_session().take(Some(&answer), None).unwrap();
            assert_eq!((used.input, used.cache_read), (Some(10), Some(30)));
            assert_eq!(used.model.as_deref(), Some("gpt-5.5"));
        }
    }

    #[test]
    fn a_total_that_may_be_the_sessions_is_not_read() {
        let answer = json!({"stopReason": "end_turn", "usage": {"totalTokens": 9, "inputTokens": 5, "outputTokens": 4}});
        assert_eq!(Spend::new_session().take(Some(&answer), None), None);
    }

    #[test]
    fn calls_of_several_models_go_under_the_conversations() {
        let mut spend = Spend::new_session();
        for model in ["m-1", "m-2"] {
            spend.call(&json!({"model": model, "usage": {"totalTokens": 2, "inputTokens": 1, "outputTokens": 1}}));
        }
        let used = spend.take(None, Some("chosen".into())).unwrap();
        assert_eq!(
            (used.input, used.model.as_deref()),
            (Some(2), Some("chosen"))
        );
    }
}
