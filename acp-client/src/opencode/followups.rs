//! The prompt response confirms admission. Only the inbox event confirms
//! that OpenCode read a follow-up.
use super::acp::{Out, Refusal, too_much};
use super::server::{Server, id, lost};
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Followups {
    number: usize,
    pending: BTreeMap<String, usize>,
}

/// Only remove our own undelivered follow-ups. The terminal or another
/// client can have left an ordinary message in this same inbox.
pub(super) async fn clear_stranded(server: &Server, session: &str) -> Result<(), Refusal> {
    let inbox = server.get(&format!("session/{session}/inbox")).await?;
    for item in inbox["data"].as_array().ok_or_else(lost)? {
        if item["sessionID"] == session
            && item["type"] == "user"
            && item["delivery"] == "steer"
            && item["payload"]["metadata"]["iiiFollowup"] == true
        {
            let key = id(&item["id"])?;
            server
                .call(
                    reqwest::Method::DELETE,
                    &format!("session/{session}/inbox/{key}"),
                    None,
                )
                .await?;
        }
    }
    Ok(())
}

impl Followups {
    pub(super) fn pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn sent(&mut self, id: &str) -> Result<(), Refusal> {
        self.number += 1;
        if self.pending.len() >= 32 || self.pending.insert(id.into(), self.number).is_some() {
            return Err(too_much());
        }
        Ok(())
    }

    pub(super) async fn settled(
        &mut self,
        out: &mut Out,
        session: &str,
        id: &str,
        read: bool,
    ) -> bool {
        let Some(number) = self.pending.remove(id) else {
            return false;
        };
        if !read {
            warn(out, session, number).await;
        }
        true
    }

    pub(super) async fn stop(
        &mut self,
        out: &mut Out,
        server: &Server,
        session: &str,
        first: Option<String>,
    ) -> Result<(), Refusal> {
        if let Some(id) = first {
            self.pending.insert(id, 0);
        }
        // Delete is a no-op for a message already read. Don't leave a queued
        // follow-up to run when someone resumes the session.
        for (id, number) in std::mem::take(&mut self.pending) {
            warn(out, session, number).await;
            server
                .call(
                    reqwest::Method::DELETE,
                    &format!("session/{session}/inbox/{id}"),
                    None,
                )
                .await?;
        }
        Ok(())
    }

    pub(super) async fn finish(&mut self, out: &mut Out, session: &str) {
        for number in std::mem::take(&mut self.pending).into_values() {
            warn(out, session, number).await;
        }
        self.number = 0;
    }
}

async fn warn(out: &mut Out, session: &str, number: usize) {
    let title = if number == 0 {
        "OpenCode did not confirm reading the first message of this turn.".to_string()
    } else {
        format!("OpenCode did not confirm reading follow-up #{number} of this turn.")
    };
    out.update(
        session,
        json!({"sessionUpdate":"notice","severity":"warning","title":title}),
    )
    .await;
}
