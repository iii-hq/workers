//! The checked-in integration fixtures.

mod account_usage_limit_retry;
mod adversarial_content_rendering;
mod agent_functions_policy;
mod agent_identity;
mod agent_preloaded_functions;
mod agent_preloaded_skills;
mod agent_send_names_its_chat;
mod agent_shared_prompt_prefix;
mod ask_bypasses_approval_hook;
mod ask_ends_turn;
mod ask_open_answer;
mod attachment_names;
mod autocompact_turn_end;
mod binding_prefix_append_only;
mod call_argument_contract;
mod call_argument_diagnosis;
mod call_argument_reconciliation;
mod child_discovery_granted;
mod child_failure_notifies_barrier_parent;
mod child_report_notifies_parent;
mod compaction_anchor;
mod compaction_keeps_question;
mod condition_failure_notice;
mod console_account_usage_limit;
mod console_schedule_calls;
mod console_side_chat;
mod console_streamed_text;
mod cross_session_isolation;
mod database_row_observer;
mod direct_spawn_leaf_pipeline;
mod dsl;
mod engine_restart_recovery;
mod exactly_once_function;
mod function_call_id_collision;
mod function_contract_reuse;
mod harness_crash_recovery;
mod idempotency_key_collision;
mod leaf_denied_control_plane;
mod linked_items_branch;
mod linked_items_created;
mod linked_items_own_chat;
mod linked_items_refresh;
mod linked_items_shell;
mod linked_items_told;
mod multi_turn_traces;
mod news_waits_for_a_known_limit;
mod observer_after_spawn_silences_report;
mod observer_expiry_notice;
mod observer_real_approval_gate;
mod oversized_function_result;
mod provider_family_errors;
mod provider_recovery_exhausted;
mod provider_startup_timeout;
mod provider_wait_carries_on;
mod queued_message_edit_unqueue;
mod repeated_failed_call_breaker;
mod reseed_parked_message;
mod router_midstream_terminal_error;
mod side_chat_same_prefix;
mod spawn_reuse_guard;
mod standing_observer_delivery;
mod state_worker_sidecar;
mod stop_cancel_cascade;
mod stop_held_call;
mod stop_parent_waiting_on_child;
mod stop_parked;
mod streamed_text;
mod timer_observer;
mod todo_after_compaction;
mod todo_deny_removes_tool;
mod todo_ends_turn;
mod todo_write_update_status;
mod truncated_function_call_stream;
mod usage_limit_carries_on;

use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;

pub type VerifyFn = fn(&RunEvidence) -> anyhow::Result<()>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenarioDriver {
    Direct,
    Playground,
}

/// Every fixture, in stable slug order.
pub fn all() -> Vec<ScenarioFixture> {
    let mut fixtures = vec![
        account_usage_limit_retry::scenario(),
        adversarial_content_rendering::scenario(),
        agent_functions_policy::scenario(),
        agent_identity::scenario(),
        agent_preloaded_functions::scenario(),
        agent_preloaded_skills::scenario(),
        agent_send_names_its_chat::scenario(),
        agent_shared_prompt_prefix::scenario(),
        ask_bypasses_approval_hook::scenario(),
        ask_ends_turn::scenario(),
        ask_open_answer::scenario(),
        autocompact_turn_end::scenario(),
        binding_prefix_append_only::scenario(),
        child_discovery_granted::scenario(),
        child_failure_notifies_barrier_parent::scenario(),
        child_report_notifies_parent::scenario(),
        compaction_anchor::scenario(),
        condition_failure_notice::scenario(),
        console_account_usage_limit::scenario(),
        console_schedule_calls::scenario(),
        console_side_chat::scenario(),
        console_streamed_text::scenario(),
        cross_session_isolation::scenario(),
        database_row_observer::scenario(),
        direct_spawn_leaf_pipeline::scenario(),
        engine_restart_recovery::scenario(),
        exactly_once_function::scenario(),
        function_call_id_collision::scenario(),
        function_contract_reuse::scenario(),
        harness_crash_recovery::scenario(),
        idempotency_key_collision::scenario(),
        leaf_denied_control_plane::scenario(),
        linked_items_branch::scenario(),
        linked_items_created::scenario(),
        linked_items_own_chat::scenario(),
        linked_items_refresh::scenario(),
        linked_items_shell::scenario(),
        linked_items_told::scenario(),
        multi_turn_traces::scenario(),
        oversized_function_result::scenario(),
        call_argument_reconciliation::scenario(),
        call_argument_diagnosis::scenario(),
        provider_recovery_exhausted::scenario(),
        provider_startup_timeout::scenario(),
        standing_observer_delivery::scenario(),
        state_worker_sidecar::scenario(),
        repeated_failed_call_breaker::scenario(),
        reseed_parked_message::scenario(),
        router_midstream_terminal_error::scenario(),
        side_chat_same_prefix::scenario(),
        spawn_reuse_guard::scenario(),
        stop_cancel_cascade::scenario(),
        stop_parked::quiet_deadlines(),
        stop_parked::agent_stop(),
        stop_parent_waiting_on_child::scenario(),
        stop_held_call::scenario(),
        call_argument_contract::scenario(),
        queued_message_edit_unqueue::scenario(),
        streamed_text::scenario(),
        truncated_function_call_stream::scenario(),
        observer_after_spawn_silences_report::scenario(),
        observer_expiry_notice::scenario(),
        observer_real_approval_gate::scenario(),
        timer_observer::scenario(),
        todo_after_compaction::scenario(),
        todo_deny_removes_tool::scenario(),
        attachment_names::scenario(),
        compaction_keeps_question::scenario(),
        todo_ends_turn::scenario(),
        todo_write_update_status::scenario(),
        usage_limit_carries_on::scenario(),
        provider_wait_carries_on::scenario(),
        news_waits_for_a_known_limit::scenario(),
    ];
    fixtures.extend(provider_family_errors::scenarios());
    fixtures
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixture_is_unique_and_valid() {
        let fixtures = all();
        assert_eq!(fixtures.len(), 76);
        let mut slugs = std::collections::BTreeSet::new();
        let mut ids = std::collections::BTreeSet::new();
        for fixture in fixtures {
            fixture.validate().unwrap();
            assert!(slugs.insert(fixture.slug));
            assert!(ids.insert(fixture.scenario.id));
        }
    }
}
