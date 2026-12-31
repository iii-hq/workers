//! Asks the `pre_compact` hook about a compaction inside a turn, which
//! context-manager runs while it assembles the step's context.

use crate::clients::{AssembleOutput, AssembleParams, ContextClient};
use crate::compaction::Trigger;
use crate::deps::Deps;
use crate::hooks::{CompactInput, HookPoint};
use crate::types::turn::TurnRecord;

/// `context::assemble`, and before it summarises anything the `pre_compact`
/// hook, when one judges this conversation. At the autocompact budget a hook
/// may stop the summary: the step then goes out as it is, and the turn tries
/// no other at the budget. At the model's own limit the request would not fit
/// without one, so there a hook only says what the summary keeps.
///
/// A context-manager that does not know `defer_compaction` summarises without
/// the question, as before.
pub(super) async fn assemble(
    deps: &Deps,
    context: &ContextClient,
    record: &TurnRecord,
    step: u64,
    mut params: AssembleParams,
) -> Result<AssembleOutput, String> {
    let hooks = &deps.hooks;
    if !hooks.judges(HookPoint::PreCompact, &record.session_id) {
        return context.assemble(params).await;
    }
    params.defer_compaction = true;
    let first = context.assemble(params.clone()).await?;
    let Some(mut attempt) = first.compaction.clone().filter(|c| c.deferred()) else {
        return Ok(first);
    };
    params.defer_compaction = false;

    let by_budget = attempt.by_budget();
    let setting = record.autocompact.as_ref().and_then(|a| a.setting_tokens);
    let compact = CompactInput {
        compaction_id: crate::ids::inline_compaction_id(&record.turn_id, step),
        trigger: if by_budget {
            Trigger::Inline
        } else {
            Trigger::Limit
        },
        model: params.model_id.clone(),
        provider: params.provider.clone(),
        instructions: params.compaction_instructions.clone(),
        threshold_tokens: setting
            .filter(|_| by_budget)
            .and_then(|setting| crate::autocompact::effective_tokens(Some(setting), first.usable)),
        context_before: Some(first.applied.initial_token_count),
    };
    let asked = hooks.run_pre_compact(&record.session_id, Some(record), &compact);
    // Stopped: the caller sees it and ends the turn.
    let Some(answer) = super::unless_stopped(deps, &record.turn_id, asked).await else {
        return Err("the turn was stopped before its conversation was compacted".into());
    };
    match answer {
        Ok(Some(instructions)) => params.compaction_instructions = Some(instructions),
        Ok(None) => {}
        Err(reason) if by_budget => {
            tracing::info!(session_id = %record.session_id, %reason, "a hook stopped a compaction inside a turn");
            params.compaction_budget = None;
            let mut out = context.assemble(params).await?;
            // What fitted a moment ago may not any more (context-manager's
            // reserve changed): then this summary was made at the limit, as its
            // own report says.
            if !out.applied.compacted {
                attempt.status = "refused".into();
                out.compaction = Some(attempt);
            } else if let Some(made) = &mut out.compaction {
                made.after_refusal = true;
            }
            // The budget this step was judged by, so the turn gives it up.
            out.compaction_budget = first.compaction_budget;
            return Ok(out);
        }
        Err(reason) => {
            tracing::warn!(session_id = %record.session_id, %reason, "the hooks before a compaction at the model's limit did not finish; it goes on without them");
        }
    }
    context.assemble(params).await
}
