use std::sync::Arc;

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;

use crate::clients::telegram;
use crate::deps::Deps;
use crate::kv;
use crate::types::{ApprovalMessage, PendingApprovalRecord};

use super::message_added::BindingAck;

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::super::register_observed(
        iii,
        deps,
        super::super::ON_PENDING_CREATED_ID,
        "Send an inline approval keyboard when a function call is held.",
        |d, record| async move { handle_internal(&d, record).await },
    );
}

pub async fn handle_internal(
    deps: &Deps,
    record: PendingApprovalRecord,
) -> Result<BindingAck, Error> {
    let Some(chat_id) = kv::chat_id_for_session(deps, &record.session_id).await else {
        return Ok(BindingAck { ok: true });
    };

    // Which hold the message sent shows: only its own end closes it.
    let keep = async |message_id: i64| {
        let message = ApprovalMessage {
            message_id,
            pending_at: record.pending_at,
        };
        let (session, call) = (&record.session_id, &record.function_call_id);
        kv::set_approval_message(deps, session, call, &message).await
    };

    // Somebody `bridge_users` lets talk to the agent does not decide for the
    // person, who is asked where the channel sends.
    if !crate::channel::may_decide(deps, chat_id).await? {
        let waits = "This needs the owner of this machine. It goes on when they answer.";
        keep(telegram::send_message(deps, chat_id, waits, None, None).await?).await?;
        return Ok(BindingAck { ok: true });
    }

    // A call can be held again, for something else: each message's buttons
    // carry the hold it shows.
    let token = short_token(&match record.pending_at {
        Some(at) => format!("{}@{at}", record.function_call_id),
        None => record.function_call_id.clone(),
    });
    kv::store_approval_callback(
        deps,
        &token,
        &crate::types::ApprovalCallbackData {
            session_id: record.session_id.clone(),
            function_call_id: record.function_call_id.clone(),
            function_id: record.function_id.clone(),
            namespace: record.namespace.clone(),
            pending_at: record.pending_at,
        },
    )
    .await?;

    let prompt = approval_prompt(&record);

    let keyboard = telegram::inline_keyboard(vec![
        vec![
            ("Approve".into(), format!("a:{token}")),
            ("Reject".into(), format!("d:{token}")),
        ],
        vec![("Approve always".into(), format!("w:{token}"))],
    ]);

    keep(telegram::send_message(deps, chat_id, &prompt, Some(keyboard), None).await?).await?;
    Ok(BindingAck { ok: true })
}

fn short_token(held: &str) -> String {
    let mut hash: u64 = 0;
    for b in held.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(u64::from(b));
    }
    format!("{:08x}", hash & 0xffff_ffff)
}

pub(crate) fn approval_prompt(record: &PendingApprovalRecord) -> String {
    let args = record
        .arguments_excerpt
        .as_ref()
        .map(|v| v.to_string())
        .unwrap_or_else(|| "{}".into());
    let ns = record
        .namespace
        .as_deref()
        .map(|n| format!(" in namespace `{n}`"))
        .unwrap_or_default();
    format!(
        "Approval required for `{}`{ns}\n{}",
        record.function_id,
        crate::text::truncate_ellipsis(&args, 500)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_prompt_names_the_namespace_when_present() {
        let mut r: PendingApprovalRecord = serde_json::from_value(serde_json::json!({
            "session_id": "s1", "function_call_id": "c1", "function_id": "shell::exec", "arguments_excerpt": {"cmd": "ls"} })).unwrap();
        assert_eq!(
            approval_prompt(&r),
            "Approval required for `shell::exec`\n{\"cmd\":\"ls\"}"
        );
        r.namespace = Some("laptop".into());
        assert_eq!(
            approval_prompt(&r),
            "Approval required for `shell::exec` in namespace `laptop`\n{\"cmd\":\"ls\"}"
        );
    }
}
