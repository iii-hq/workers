//! Deterministic id derivation (harness.md § Durability & idempotency).
//!
//! Every entry a step writes uses a deterministic id so a redelivered step
//! writes into the SAME entry instead of duplicating it (`session::append`
//! is idempotent on `entry_id`). New sessions/turns get random ids; entries
//! within a turn are derived from `(turn_id, step | function_call_id)`.

use uuid::Uuid;

/// A fresh session id (`s_<uuid>`), used when `harness::send` omits one.
pub fn new_session_id() -> String {
    format!("s_{}", short_uuid())
}

/// What the observer id of a post-turn validator made through
/// `harness::observe` starts with, so that one whose session is not known any
/// more is not taken for a worker's own.
const AGENTS_VALIDATOR: &str = "agents-validator-";

/// A fresh observer id for a post-turn validator made through `harness::observe`.
pub fn agents_validator_id() -> String {
    format!("{AGENTS_VALIDATOR}{}", short_uuid())
}

/// Whether `observer_id` is an [`agents_validator_id`].
pub fn is_agents_validator(observer_id: &str) -> bool {
    observer_id.starts_with(AGENTS_VALIDATOR)
}

/// A fresh turn id (`t_<uuid>`), minted by the CAS seed.
pub fn new_turn_id() -> String {
    format!("t_{}", short_uuid())
}

/// A fresh function_call id for harness-synthesised calls.
pub fn new_call_id() -> String {
    format!("fc_{}", short_uuid())
}

/// A fresh queued-message id (`q_<uuid>`), minted when a message is enqueued
/// while a step is streaming.
pub fn new_queued_id() -> String {
    format!("q_{}", short_uuid())
}

/// The deterministic entry id a queued message drains into, so a redelivered
/// drain is a no-op.
pub fn queued_entry_id(queued_id: &str) -> String {
    format!("e_{}", sanitize(queued_id))
}

/// The deterministic id of the user entry derived from an idempotency key,
/// so a redelivered webhook append is a no-op.
pub fn idem_user_entry_id(key: &str) -> String {
    format!("e_idem_{}", sanitize(key))
}

/// The idempotency key of an [`idem_user_entry_id`], `None` for any other id.
pub fn idem_key_of(entry_id: &str) -> Option<String> {
    let encoded = entry_id.strip_prefix("e_idem_")?.as_bytes();
    let mut key = Vec::with_capacity(encoded.len());
    let mut at = 0;
    while at < encoded.len() {
        match encoded[at] {
            b'~' => {
                let hex = std::str::from_utf8(encoded.get(at + 1..at + 3)?).ok()?;
                key.push(u8::from_str_radix(hex, 16).ok()?);
                at += 3;
            }
            byte if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-') => {
                key.push(byte);
                at += 1;
            }
            _ => return None,
        }
    }
    String::from_utf8(key).ok()
}

/// The opening task entry of a direct (agent-called) spawn (`e_spawn_<uuid>`).
/// Same pattern as `e_spawned_`: the prefix survives transcript reads so the
/// console renders the task as machine-sent, not something the human typed.
pub fn spawn_entry_id() -> String {
    format!("e_spawn_{}", short_uuid())
}

/// The marker entry of a harness switch (`e_switch_<uuid>`).
pub fn switch_entry_id() -> String {
    format!("e_switch_{}", short_uuid())
}

/// The assistant message of a generate step: `e_<turn_id>_<step>_assistant`.
/// A resumed step streams into this same entry rather than appending a second.
pub fn assistant_entry_id(turn_id: &str, step: u64) -> String {
    format!("e_{turn_id}_{step}_assistant")
}

/// A function_result entry: `e_<turn_id>_<function_call_id>`. Used by both a
/// direct call and a later `harness::function::resolve` so duplicates hit
/// the same id.
pub fn function_result_entry_id(turn_id: &str, function_call_id: &str) -> String {
    format!("e_{turn_id}_{}", sanitize(function_call_id))
}

/// The report observer an in-turn spawn adds for its parent. The turn id makes it
/// unique per spawn, because call ids are unique only per turn.
pub fn child_report_binding_id(turn_id: &str, function_call_id: &str) -> String {
    format!("cr_{turn_id}_{}", sanitize(function_call_id))
}

/// A compaction custom entry: `e_<turn_id>_<step>_compaction`.
pub fn compaction_entry_id(turn_id: &str, step: u64) -> String {
    format!("e_{turn_id}_{step}_compaction")
}

/// Text the model was shown at a step, persisted so later steps replay it:
/// `e_<turn_id>_<step>_notice_<index>`.
pub fn notice_entry_id(turn_id: &str, step: u64, index: usize) -> String {
    format!("{}{index}", notice_entry_prefix(turn_id, step))
}

/// The id prefix every notice of one step shares.
pub fn notice_entry_prefix(turn_id: &str, step: u64) -> String {
    format!("e_{turn_id}_{step}_notice_")
}

/// The id prefix of the generations a regenerated step overwrote:
/// `e_<turn_id>_<step>_superseded_<reply revision>`.
pub fn superseded_generation_entry_prefix(turn_id: &str, step: u64) -> String {
    format!("e_{turn_id}_{step}_superseded_")
}

/// A message-order decision: `e_<turn_id>_<step>_order`.
pub fn order_entry_id(turn_id: &str, step: u64) -> String {
    format!("e_{turn_id}_{step}_order")
}

/// The session's frozen runtime context: `e_<turn_id>_<step>_runtime_context`.
pub fn runtime_context_entry_id(turn_id: &str, step: u64) -> String {
    format!("e_{turn_id}_{step}_runtime_context")
}

/// A names-only skill correction for one model generation. Redelivery of the
/// same generation appends to the same transcript entry.
pub fn skill_update_entry_id(turn_id: &str, generation: u32) -> String {
    format!("e_{turn_id}_skills_{generation}")
}

/// A synthetic validation-nudge user entry for an output-contract retry.
pub fn validation_nudge_entry_id(turn_id: &str, attempt: u32) -> String {
    format!("e_{turn_id}_nudge_{attempt}")
}

/// A synthetic user entry that asks the model to resume after a transient
/// provider/router failure. Distinct from output-validation nudges so both
/// retry loops remain idempotent when they occur in the same turn.
pub fn transient_resume_nudge_entry_id(turn_id: &str, attempt: u32) -> String {
    format!("e_{turn_id}_transient_resume_{attempt}")
}

/// The note after step `step`'s reply was cut at the output limit before any
/// call or text: `e_<turn_id>_<step>_length_cut`.
pub fn length_cut_entry_id(turn_id: &str, step: u64) -> String {
    format!("e_{turn_id}_{step}_length_cut")
}

/// User-visible lifecycle entries for one transient recovery attempt.
pub fn transient_recovery_entry_id(turn_id: &str, attempt: u32, outcome: &str) -> String {
    format!(
        "e_{turn_id}_transient_recovery_{attempt}_{}",
        sanitize(outcome)
    )
}

/// A fresh explicit-compaction id (`cmp_<uuid>`), minted per `/compact`.
pub fn new_compaction_id() -> String {
    format!("cmp_{}", short_uuid())
}

/// The id of the compaction a turn step's assembly made (chat-projects
/// phase 3): one per `(turn, step)`, so a redelivered step names it again.
pub fn inline_compaction_id(turn_id: &str, step: u64) -> String {
    format!("cmp_{}_{step}", sanitize(turn_id))
}

/// A state key safe for any provider/model pair (the autocompact models
/// index): readable where the ids are, escaped where they are not.
pub fn model_key(provider: &str, model: &str) -> String {
    format!("{}__{}", sanitize(provider), sanitize(model))
}

/// The notice an explicit compaction appends when it starts, unless the
/// request names the entry (the sender's `e_idem_` row).
pub fn compaction_started_entry_id(compaction_id: &str) -> String {
    format!("e_{}_started", sanitize(compaction_id))
}

/// The `command` row a `/compact` sent without an idempotency key writes
/// (`e_cmd_<compaction id>`); with a key it is the sender's `e_idem_` id.
pub fn compaction_command_entry_id(compaction_id: &str) -> String {
    format!("e_cmd_{}", sanitize(compaction_id))
}

/// The row an explicit compaction ends with: the `compaction` record, or the
/// notice saying why there is none.
pub fn compaction_outcome_entry_id(compaction_id: &str) -> String {
    format!("e_{}_outcome", sanitize(compaction_id))
}

fn short_uuid() -> String {
    Uuid::new_v4().simple().to_string()
}

/// Keep ids filesystem/key safe without collapsing distinct external values.
/// Safe ASCII bytes remain readable and every other UTF-8 byte is escaped as
/// `~HH`. `~` is always escaped too, making the representation reversible.
fn sanitize(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    let mut encoded = String::with_capacity(s.len());
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('~');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_ids_are_stable() {
        assert_eq!(assistant_entry_id("t_1", 3), "e_t_1_3_assistant");
        assert_eq!(function_result_entry_id("t_1", "fc_9"), "e_t_1_fc_9");
        assert_eq!(child_report_binding_id("t_1", "fc_9"), "cr_t_1_fc_9");
        assert_eq!(child_report_binding_id("t_1", "a/b"), "cr_t_1_a~2Fb");
        assert_eq!(compaction_entry_id("t_1", 4), "e_t_1_4_compaction");
        assert_eq!(notice_entry_id("t_1", 4, 0), "e_t_1_4_notice_0");
        assert_eq!(order_entry_id("t_1", 4), "e_t_1_4_order");
        assert_eq!(
            runtime_context_entry_id("t_1", 0),
            "e_t_1_0_runtime_context"
        );
        assert_eq!(queued_entry_id("q_abc"), "e_q_abc");
        assert_eq!(skill_update_entry_id("t_1", 4), "e_t_1_skills_4");
        assert_eq!(
            transient_resume_nudge_entry_id("t_1", 2),
            "e_t_1_transient_resume_2"
        );
        assert_eq!(
            transient_recovery_entry_id("t_1", 2, "recovered"),
            "e_t_1_transient_recovery_2_recovered"
        );
    }

    #[test]
    fn sanitize_escapes_unsafe_chars_without_ambiguity() {
        assert_eq!(function_result_entry_id("t_1", "a/b c"), "e_t_1_a~2Fb~20c");
        assert_ne!(sanitize("a/"), sanitize("a~2F"));
        assert_ne!(sanitize("é"), sanitize("__"));
    }

    #[test]
    fn an_idempotency_key_comes_back_from_its_entry_id() {
        for key in ["msg-1", "ask:s/q", "é ~2F", ""] {
            assert_eq!(idem_key_of(&idem_user_entry_id(key)).as_deref(), Some(key));
        }
        for id in [
            "e_q_1",
            "e_idem_a~2",
            "e_idem_a~ZZ",
            "e_idem_a b",
            "e_idem_~FF",
        ] {
            assert_eq!(idem_key_of(id), None, "{id}");
        }
    }

    /// `contracts/typed-messages.json`: readers tell a person's message by its entry id.
    #[test]
    fn typed_messages_get_the_entry_ids_of_the_contract() {
        let contract: serde_json::Value =
            serde_json::from_str(include_str!("../contracts/typed-messages.json")).unwrap();
        for (list, typed) in [("typed", true), ("not_typed", false)] {
            let messages = contract[list].as_array().unwrap();
            assert!(!messages.is_empty());
            for message in messages {
                let key = message["key"].as_str().unwrap();
                assert_eq!(idem_user_entry_id(key), message["entry_id"], "{key}");
                let has = |forms: &str| {
                    let mut forms = contract[forms].as_array().unwrap().iter();
                    forms.any(|form| key.starts_with(form.as_str().unwrap()))
                };
                assert_eq!(has("prefixes") && !has("except"), typed, "{key}");
            }
        }
    }

    #[test]
    fn distinct_external_ids_never_collapse_to_one_entry() {
        assert_ne!(idem_user_entry_id("idem/a"), idem_user_entry_id("idem a"));
        assert_ne!(
            function_result_entry_id("t_1", "call/a"),
            function_result_entry_id("t_1", "call a")
        );
    }

    #[test]
    fn fresh_ids_are_prefixed_and_unique() {
        assert!(new_session_id().starts_with("s_"));
        assert!(new_turn_id().starts_with("t_"));
        assert_ne!(new_turn_id(), new_turn_id());
    }
}
