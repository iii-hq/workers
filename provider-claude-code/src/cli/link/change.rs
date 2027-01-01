//! Another model or effort for the Claude Code that runs, with no new start:
//! what it does in the background goes on.

use super::connection::Failed;
use super::open::Open;
use crate::cli::sess::Launch;
use crate::cli::worker::Worker;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(10);

impl Worker {
    /// Has `open`, which was started or changed last as `launch` says, go on
    /// with `model` and `effort`. False when it did not take them: then only a
    /// start brings them.
    pub(super) async fn change_options(
        self: &Arc<Self>,
        id: &str,
        open: &Open,
        launch: &Launch,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> bool {
        if launch.model.as_deref() != model {
            let Some(model) = model else {
                return false;
            };
            let changed = ask(open, "set_model", "model", json!(model)).await;
            self.note_change(id, &changed, |l| &mut l.model, model);
            if changed.is_err() {
                return false;
            }
        }
        if launch.effort.as_deref() != effort {
            let Some(effort) = effort else {
                return false;
            };
            let settings = json!({ "effortLevel": effort });
            let changed = ask(open, "apply_flag_settings", "settings", settings).await;
            self.note_change(id, &changed, |l| &mut l.effort, effort);
            if changed.is_err() {
                return false;
            }
        }
        self.save_state();
        tracing::info!(session = %id, ?model, ?effort, "Claude Code goes on with another model or effort");
        true
    }

    /// Notes what `open` runs on now. One that said nothing may have taken it:
    /// then nobody knows, and the next turn asks again.
    fn note_change(
        &self,
        id: &str,
        changed: &Result<Value, Failed>,
        field: fn(&mut Launch) -> &mut Option<String>,
        to: &str,
    ) {
        let now = match changed {
            Ok(_) => Some(to.to_string()),
            Err(Failed::Silent) => None,
            Err(failed) => {
                tracing::info!(session = %id, kind = failed.kind(), "Claude Code did not take another model or effort");
                return;
            }
        };
        self.with(id, |s| {
            if let Some(launch) = s.launch.as_mut() {
                *field(launch) = now;
            }
        });
    }
}

async fn ask(open: &Open, subtype: &str, field: &str, value: Value) -> Result<Value, Failed> {
    let fields = Map::from_iter([(field.to_string(), value)]);
    open.link.ask(subtype, fields, LIMIT).await
}
