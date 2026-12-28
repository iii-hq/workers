//! Token-aware verbatim-tail selection for compaction. Pure logic.
//!
//! Ported from harness `context-compaction/selection.ts`, hardened for
//! the spec's structural invariant (context-manager.md § Structural
//! invariants): a `function_call` and its `function_result` always land
//! on the same side of the head/tail boundary, so the tail may only
//! start at a *safe cut* — a user or assistant message (never a
//! `function_result` message, and never a user message carrying inline
//! `function_result` blocks).

use crate::types::{AgentMessage, Role};

/// One conversation turn: starts at a user message that is no notice, ends
/// right before the next one (exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn {
    pub start: usize,
    pub end: usize,
}

/// Head/tail split. `tail_start_index` is `None` when nothing could be
/// safely kept verbatim — the whole history is the head (and the spec's
/// `tail_start_index` is `null`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub head_len: usize,
    pub tail_start_index: Option<usize>,
}

/// Partition into turns; messages before the first user message belong
/// to no turn (they are always head material). `notices` are the user
/// messages that nobody sent: what the caller tells the model on its own,
/// which goes on with the turn it is in.
pub fn turns(messages: &[AgentMessage], notices: &[usize]) -> Vec<Turn> {
    let mut result: Vec<Turn> = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        if m.role() == Role::User && !notices.contains(&i) {
            result.push(Turn {
                start: i,
                end: messages.len(),
            });
        }
    }
    for i in 0..result.len().saturating_sub(1) {
        result[i].end = result[i + 1].start;
    }
    result
}

/// A boundary the tail may start at without orphaning a result:
/// user/assistant messages only, and the user message must not carry
/// inline `function_result` blocks (providers reject results whose
/// call landed in the summarised head).
fn is_safe_cut(message: &AgentMessage) -> bool {
    match message.role() {
        Role::Assistant => true,
        Role::User => !message.has_function_result_block(),
        Role::FunctionResult | Role::Custom => false,
    }
}

/// Find a partial tail inside `turn` that fits `budget`, scanning from
/// the oldest in-turn position forward; only safe cuts qualify.
/// `prefix[i]` is the token sum of `messages[..i]`, so a range costs
/// one subtraction instead of a re-serializing scan per candidate cut.
fn split_turn(messages: &[AgentMessage], prefix: &[u64], turn: Turn, budget: u64) -> Option<usize> {
    if budget == 0 || turn.end.saturating_sub(turn.start) <= 1 {
        return None;
    }
    for start in (turn.start + 1)..turn.end {
        if !is_safe_cut(&messages[start]) {
            continue;
        }
        let size = prefix[turn.end] - prefix[start];
        if size > budget {
            continue;
        }
        return Some(start);
    }
    None
}

/// Select the verbatim tail: keep up to the last `tail_turns` whole
/// turns that fit `budget` (newest first); when a whole turn does not
/// fit, fall back to a safe partial cut inside it. Everything before
/// the kept tail is the head to summarise.
///
/// `sizes[i]` must be the estimated tokens of `messages[i]` — callers
/// hold this memo anyway, and passing it keeps selection free of any
/// per-candidate re-estimation.
///
/// No turn begins at one of the `notices` ([`turns`]), so the tail keeps the
/// question a notice came after. `budget` holds as ever: a last turn over it
/// is cut to the part that fits, or stays whole when no part does (a forced
/// compaction's budget is 0). A tail over `ceiling`, the most the caller can
/// keep, is selected again as if the notices began turns.
pub fn select(
    messages: &[AgentMessage],
    sizes: &[u64],
    budget: u64,
    tail_turns: usize,
    notices: &[usize],
    ceiling: u64,
) -> Selection {
    let sent = turns(messages, notices);
    if !notices.is_empty() && !sent.is_empty() {
        let selection = select_among(messages, sizes, budget, tail_turns, &sent);
        let tail: u64 = sizes[selection.tail_start_index.unwrap_or(sizes.len())..]
            .iter()
            .sum();
        let whole = |turn: &Turn| Some(turn.start) == selection.tail_start_index;
        if tail <= ceiling && (tail <= budget || sent.iter().any(whole)) {
            return selection;
        }
    }
    let all = turns(messages, &[]);
    select_among(messages, sizes, budget, tail_turns, &all)
}

fn select_among(
    messages: &[AgentMessage],
    sizes: &[u64],
    budget: u64,
    tail_turns: usize,
    all: &[Turn],
) -> Selection {
    debug_assert_eq!(messages.len(), sizes.len());
    let whole_head = Selection {
        head_len: messages.len(),
        tail_start_index: None,
    };
    if tail_turns == 0 {
        return whole_head;
    }
    let prefix = prefix_sums(sizes);
    if all.is_empty() {
        // No user message: a window a prior compaction opened mid-turn, at an
        // assistant boundary. Treat it as one turn so a verbatim tail still
        // survives: summarising all of it hands the caller an empty context.
        let whole = Turn {
            start: 0,
            end: messages.len(),
        };
        return split_turn(messages, &prefix, whole, budget)
            .or_else(|| latest_safe_cut(messages))
            .map_or_else(keep_everything, cut_at);
    }
    let recent = &all[all.len().saturating_sub(tail_turns)..];

    let mut total: u64 = 0;
    let mut keep: Option<usize> = None;
    for turn in recent.iter().rev() {
        let size = prefix[turn.end] - prefix[turn.start];
        if total + size <= budget {
            total += size;
            // A turn whose user message carries inline function_result
            // blocks is not a safe boundary; accumulate it and let an
            // older turn (or a split) cover it — the tail is a suffix,
            // so the unsafe turn still lands tail-side with its call.
            if is_safe_cut(&messages[turn.start]) {
                keep = Some(turn.start);
            }
            continue;
        }
        let remaining = budget.saturating_sub(total);
        if let Some(split) = split_turn(messages, &prefix, *turn, remaining) {
            keep = Some(split);
        }
        break;
    }

    // Prefer the budget-fitting safe boundary found above.
    if let Some(start) = keep {
        return cut_at(start);
    }

    // Nothing fit the recent-tail budget. Never summarise the *entire*
    // history: that hands the model an empty verbatim context, and the
    // provider rejects an empty messages array ("messages: at least one
    // message is required"). Keep the most recent whole turn that begins at a
    // safe cut above index 0 — better slightly over budget than zero messages.
    for turn in all.iter().rev() {
        if turn.start > 0 && is_safe_cut(&messages[turn.start]) {
            return cut_at(turn.start);
        }
    }

    // A single turn (one prompt, then a long tool run) with no suffix that
    // fits: cut inside it at the latest safe boundary, the smallest tail that
    // keeps every call with its result. Only a history with no safe cut above
    // index 0 is kept whole (head_len 0 makes the caller's `head.is_empty()`
    // guard skip compaction).
    latest_safe_cut(messages).map_or_else(keep_everything, cut_at)
}

/// Deepen `selection` until the verbatim tail fits `ceiling`: the earliest
/// safe cut at or after the selected one whose suffix fits, else the latest
/// safe cut (the smallest tail that keeps calls with their results).
///
/// `select` keeps a whole recent turn when nothing fits the verbatim budget;
/// for an explicit compaction after an oversized turn that tail alone can
/// exceed the usable budget, and the compaction would free nothing.
pub fn fit_tail(
    messages: &[AgentMessage],
    sizes: &[u64],
    selection: Selection,
    ceiling: u64,
) -> Selection {
    let Some(start) = selection.tail_start_index else {
        return selection;
    };
    let prefix = prefix_sums(sizes);
    let total = prefix[messages.len()];
    if total - prefix[start] <= ceiling {
        return selection;
    }
    (start + 1..messages.len())
        .filter(|&i| is_safe_cut(&messages[i]))
        .find(|&i| total - prefix[i] <= ceiling)
        .or_else(|| latest_safe_cut(messages).filter(|&i| i > start))
        .map_or(selection, cut_at)
}

/// `prefix[i]` is the token sum of `messages[..i]`.
fn prefix_sums(sizes: &[u64]) -> Vec<u64> {
    let mut prefix: Vec<u64> = Vec::with_capacity(sizes.len() + 1);
    prefix.push(0);
    for size in sizes {
        prefix.push(prefix[prefix.len() - 1] + size);
    }
    prefix
}

/// The newest safe cut above index 0, if any.
fn latest_safe_cut(messages: &[AgentMessage]) -> Option<usize> {
    (1..messages.len())
        .rev()
        .find(|&i| is_safe_cut(&messages[i]))
}

fn cut_at(start: usize) -> Selection {
    Selection {
        head_len: start,
        tail_start_index: Some(start),
    }
}

fn keep_everything() -> Selection {
    cut_at(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::estimate::{Estimator, HeuristicEstimator};
    use serde_json::json;

    /// Test shim preserving the old call shape: estimate every message
    /// with the heuristic, exactly as production callers fill the memo.
    fn select_est(messages: &[AgentMessage], budget: u64, tail_turns: usize) -> Selection {
        let sizes: Vec<u64> = messages
            .iter()
            .map(|m| HeuristicEstimator.message(m))
            .collect();
        select(messages, &sizes, budget, tail_turns, &[], 0)
    }

    fn user(text: &str, ts: i64) -> AgentMessage {
        serde_json::from_value(json!({
            "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": ts
        }))
        .unwrap()
    }

    fn assistant(text: &str, ts: i64) -> AgentMessage {
        serde_json::from_value(json!({
            "role": "assistant", "content": [{ "type": "text", "text": text }],
            "stop_reason": "end", "model": "m", "provider": "p", "timestamp": ts
        }))
        .unwrap()
    }

    fn assistant_call(call_id: &str, ts: i64) -> AgentMessage {
        serde_json::from_value(json!({
            "role": "assistant",
            "content": [{ "type": "function_call", "id": call_id, "function_id": "f::g",
                          "arguments": {} }],
            "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": ts
        }))
        .unwrap()
    }

    fn result(call_id: &str, chars: usize, ts: i64) -> AgentMessage {
        serde_json::from_value(json!({
            "role": "function_result", "function_call_id": call_id, "function_id": "f::g",
            "content": [{ "type": "text", "text": "x".repeat(chars) }], "timestamp": ts
        }))
        .unwrap()
    }

    #[test]
    fn turns_start_at_user_messages() {
        let messages = vec![
            user("a", 1),
            assistant("r", 2),
            user("b", 3),
            assistant("r", 4),
        ];
        let t = turns(&messages, &[]);
        assert_eq!(
            t,
            vec![Turn { start: 0, end: 2 }, Turn { start: 2, end: 4 }]
        );
    }

    #[test]
    fn keeps_whole_recent_turns_within_budget() {
        let messages = vec![
            user("old question", 1),
            assistant("old answer", 2),
            user("recent question", 3),
            assistant("recent answer", 4),
        ];
        let sel = select_est(&messages, 1_000, 1);
        assert_eq!(sel.tail_start_index, Some(2));
        assert_eq!(sel.head_len, 2);
    }

    #[test]
    fn zero_tail_turns_summarises_everything() {
        let messages = vec![user("a", 1), assistant("b", 2)];
        let sel = select_est(&messages, 1_000, 0);
        assert_eq!(sel.tail_start_index, None);
        assert_eq!(sel.head_len, 2);
    }

    #[test]
    fn tail_covering_everything_means_no_compaction_head() {
        // A single turn that fits the budget: there is no safe cut above
        // index 0 to summarise, so the selection keeps everything verbatim
        // (head_len 0 → the caller skips compaction) instead of summarising
        // the whole history into an empty model context.
        let messages = vec![user("a", 1), assistant("b", 2)];
        let sel = select_est(&messages, u64::MAX, 2);
        assert_eq!(sel.head_len, 0);
        assert_eq!(sel.tail_start_index, Some(0));
    }

    #[test]
    fn all_turns_fit_budget_keeps_full_history_verbatim() {
        // Multiple turns that all fit the tail budget must not fall through
        // to a later safe cut — keep from index 0 so the caller skips compaction.
        let messages = vec![
            user("old question", 1),
            assistant("old answer", 2),
            user("recent question", 3),
            assistant("recent answer", 4),
        ];
        let sel = select_est(&messages, u64::MAX, 2);
        assert_eq!(sel.head_len, 0);
        assert_eq!(sel.tail_start_index, Some(0));
    }

    #[test]
    fn split_inside_oversized_turn_never_cuts_at_a_function_result() {
        // One huge turn: user, assistant(call), result(big), assistant.
        // The only cut that fits the budget straddles the result — the
        // split must land on the closing assistant message instead.
        let messages = vec![
            user("q", 1),
            assistant_call("c1", 2),
            result("c1", 4_000, 3),
            assistant("done", 4),
        ];
        let sel = select_est(&messages, 100, 1);
        // Tail = just the final assistant message (index 3): the cut at
        // index 2 (the function_result) is unsafe even though it fits.
        assert_eq!(sel.tail_start_index, Some(3));
    }

    #[test]
    fn user_message_with_inline_result_block_is_not_a_cut() {
        let inline_result_user: AgentMessage = serde_json::from_value(json!({
            "role": "user",
            "content": [{ "type": "function_result", "function_call_id": "c9", "content": [] }],
            "timestamp": 5
        }))
        .unwrap();
        assert!(!is_safe_cut(&inline_result_user));
        assert!(is_safe_cut(&user("plain", 1)));
        assert!(is_safe_cut(&assistant("a", 2)));
        assert!(!is_safe_cut(&result("c", 10, 3)));
    }

    #[test]
    fn unsafe_turn_start_defers_to_an_older_safe_turn() {
        // The newest turn starts at a user message carrying an inline
        // function_result whose call sits in the previous turn. Cutting
        // there would orphan the result, so the kept tail must start at
        // the older (safe) turn and carry both turns together.
        let inline_result_user: AgentMessage = serde_json::from_value(json!({
            "role": "user",
            "content": [{ "type": "function_result", "function_call_id": "c7", "content": [] }],
            "timestamp": 5
        }))
        .unwrap();
        let messages = vec![
            user("old", 1),          // 0: turn 1
            assistant("r0", 2),      // 1
            user("follow", 3),       // 2: turn 2 (safe)
            assistant_call("c7", 4), // 3
            inline_result_user,      // 4: turn 3 (UNSAFE start)
            assistant("done", 5),    // 5
        ];
        let sel = select_est(&messages, 1_000, 2);
        assert_eq!(
            sel.tail_start_index,
            Some(2),
            "must cut at the safe turn 2 start"
        );
    }

    #[test]
    fn nothing_fits_keeps_the_last_turn_verbatim() {
        // Even when no recent turn fits the budget, the selection must never
        // summarise the whole history into an empty tail. It keeps the last
        // whole turn verbatim and summarises everything before it.
        let messages = vec![
            user("q1", 1),
            assistant("a1", 2),
            user("q2", 3),
            assistant("a2", 4),
        ];
        let sel = select_est(&messages, 0, 2);
        assert_eq!(sel.tail_start_index, Some(2));
        assert_eq!(sel.head_len, 2);
    }

    #[test]
    fn multi_turn_over_budget_never_empties_the_tail() {
        // A tool round (user → assistant call → result → assistant) whose
        // turn cannot fit the budget still keeps the last turn verbatim,
        // starting at its safe user-message boundary — never an empty tail.
        let messages = vec![
            user("q1", 1),
            assistant("a1", 2),
            user("q2", 3),
            assistant_call("c1", 4),
            result("c1", 4_000, 5),
            assistant("done", 6),
        ];
        let sel = select_est(&messages, 0, 2);
        assert_eq!(sel.tail_start_index, Some(2));
        assert!(sel.head_len > 0 && sel.head_len < messages.len());
    }

    #[test]
    fn single_oversized_turn_still_cuts_at_a_safe_boundary() {
        // One prompt, then a long tool run whose last call+result alone
        // exceeds the budget (a stopped or overflowed run). No suffix fits
        // and there is no later turn start, but every assistant message is a
        // safe cut: the fallback must use one instead of returning an empty
        // head, which makes `/compact` answer `empty` for a huge history.
        let messages = vec![
            user("q", 1),
            assistant_call("c1", 2),
            result("c1", 4_000, 3),
            assistant_call("c2", 4),
            result("c2", 4_000, 5),
        ];
        let sel = select_est(&messages, 100, 2);
        assert!(sel.head_len > 0, "nothing would be summarised: {sel:?}");
        assert_eq!(sel.tail_start_index, Some(sel.head_len));
        assert!(is_safe_cut(&messages[sel.head_len]));
    }

    #[test]
    fn history_without_user_messages_keeps_a_safe_tail() {
        // A window a prior compaction opened mid-turn has no user message.
        // Summarising all of it would leave the caller nothing verbatim; the
        // newest safe suffix that fits stays instead.
        let messages = vec![assistant("a", 1), assistant("b", 2)];
        let sel = select_est(&messages, 1_000, 2);
        assert_eq!(sel.tail_start_index, Some(1));
        assert_eq!(sel.head_len, 1);
    }

    #[test]
    fn history_without_user_messages_and_no_fitting_suffix_cuts_at_the_latest_call() {
        let messages = vec![
            assistant_call("c1", 1),
            result("c1", 4_000, 2),
            assistant_call("c2", 3),
            result("c2", 4_000, 4),
        ];
        let sel = select_est(&messages, 100, 2);
        assert_eq!(sel.tail_start_index, Some(2));
    }

    #[test]
    fn a_lone_message_is_kept_verbatim() {
        let sel = select_est(&[assistant("only", 1)], 0, 2);
        assert_eq!(sel.head_len, 0);
        assert_eq!(sel.tail_start_index, Some(0));
    }

    /// A forced compaction: one turn, no budget. `u`: a message someone sent,
    /// `n`: a notice, `a`: a reply, `c`: a call, `r`: its result.
    fn forced(log: &str, chars: usize, ceiling: u64) -> (Vec<AgentMessage>, Option<usize>) {
        let messages: Vec<AgentMessage> = log
            .chars()
            .zip(1..)
            .map(|(kind, at)| match kind {
                'u' | 'n' => user("said", at),
                'a' => assistant("reply", at),
                'c' => assistant_call("c1", at),
                _ => result("c1", chars, at),
            })
            .collect();
        let notices: Vec<usize> = log.match_indices('n').map(|(at, _)| at).collect();
        let selection = select(&messages, &sizes_of(&messages), 0, 1, &notices, ceiling);
        assert_eq!(selection.head_len, selection.tail_start_index.unwrap());
        (messages, selection.tail_start_index)
    }

    #[test]
    fn the_tail_keeps_the_question_its_notices_came_after() {
        for (log, start) in [
            ("uauna", 2),
            ("uaunnna", 2),
            ("uaunacrna", 2),
            // The one before the question goes with the exchange it closed.
            ("uanua", 3),
            ("uaua", 2),
            ("uauan", 2),
            // Sent while the agent worked: the last thing someone said.
            ("uauncruna", 6),
        ] {
            assert_eq!(forced(log, 10, 1_000).1, Some(start), "{log}");
        }
    }

    #[test]
    fn notices_do_not_use_up_the_turns_to_keep() {
        let messages = [
            user("q1", 1),
            assistant("a1", 2),
            user("q2", 3),
            user("notice", 4),
            user("notice", 5),
            assistant("a2", 6),
            user("q3", 7),
            user("notice", 8),
            assistant("a3", 9),
        ];
        let sizes = sizes_of(&messages);
        let start = |notices: &[usize]| {
            select(&messages, &sizes, 1_000, 2, notices, 1_000).tail_start_index
        };
        assert_eq!(start(&[3, 4, 7]), Some(2));
        assert_eq!(start(&[]), Some(6), "what an older caller gets");
    }

    #[test]
    fn a_last_turn_too_large_to_keep_is_cut_at_its_notices() {
        for log in ["uauncrncr", "uncrncr", "ncrncr"] {
            let (messages, start) = forced(log, 4_000, 1_500);
            assert_eq!(start, log.rfind('n'), "{log}");
            let sizes = sizes_of(&messages);
            assert_eq!(
                start,
                select(&messages, &sizes, 0, 1, &[], 0).tail_start_index,
                "{log}"
            );
        }
        // It fits what the caller can keep.
        assert_eq!(forced("uauncrncr", 4_000, 3_000).1, Some(2));
    }

    #[test]
    fn a_part_of_the_last_turn_that_fits_the_budget_is_kept_as_before() {
        let messages = [
            user("q1", 1),
            assistant("a1", 2),
            user("q2", 3),
            user("notice", 4),
            assistant_call("c1", 5),
            result("c1", 4_000, 6),
            assistant("done", 7),
        ];
        let sizes = sizes_of(&messages);
        for notices in [&[3][..], &[]] {
            let selection = select(&messages, &sizes, 100, 2, notices, 50_000);
            assert_eq!(selection.tail_start_index, Some(6));
        }
    }

    fn sizes_of(messages: &[AgentMessage]) -> Vec<u64> {
        messages
            .iter()
            .map(|m| HeuristicEstimator.message(m))
            .collect()
    }

    #[test]
    fn fit_tail_deepens_an_oversized_whole_turn_to_the_ceiling() {
        let messages = vec![
            user("q1", 1),
            assistant("a1", 2),
            user("q2", 3),
            assistant_call("c1", 4),
            result("c1", 4_000, 5),
            assistant_call("c2", 6),
            result("c2", 4_000, 7),
            assistant_call("c3", 8),
            result("c3", 4_000, 9),
        ];
        let sizes = sizes_of(&messages);
        let kept_whole = select(&messages, &sizes, 0, 2, &[], 0);
        assert_eq!(kept_whole.tail_start_index, Some(2));

        let one_pair = sizes[7] + sizes[8];
        let fitted = fit_tail(&messages, &sizes, kept_whole, one_pair + sizes[6]);
        // The earliest safe cut whose suffix fits: the last call + result.
        assert_eq!(fitted.tail_start_index, Some(7));
        assert_eq!(fitted.head_len, 7);
    }

    #[test]
    fn fit_tail_falls_back_to_the_latest_safe_cut() {
        let messages = vec![
            user("q", 1),
            assistant_call("c1", 2),
            result("c1", 4_000, 3),
            assistant_call("c2", 4),
            result("c2", 4_000, 5),
        ];
        let sizes = sizes_of(&messages);
        let fitted = fit_tail(&messages, &sizes, cut_at(1), 10);
        assert_eq!(fitted.tail_start_index, Some(3));
    }

    #[test]
    fn fit_tail_leaves_a_fitting_tail_and_a_whole_head_alone() {
        let messages = vec![user("q", 1), assistant("a", 2)];
        let sizes = sizes_of(&messages);
        assert_eq!(fit_tail(&messages, &sizes, cut_at(1), u64::MAX), cut_at(1));
        let whole = Selection {
            head_len: 2,
            tail_start_index: None,
        };
        assert_eq!(fit_tail(&messages, &sizes, whole.clone(), 0), whole);
    }
}
