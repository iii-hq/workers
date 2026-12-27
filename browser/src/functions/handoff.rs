//! `browser::handoff` and `browser::handoff::confirm` — pause a session for
//! a step only a human can do (CAPTCHA, 2FA, payment). The handoff call
//! parks until a human confirms it or the timeout elapses. A headless tab is
//! seen only through a viewer, which shows the request beside the page and
//! answers with a confirm call. A tab with a window of its own also gets an
//! in-page banner, whose button reports itself through a CDP binding
//! (`Runtime.addBinding` + `Runtime.bindingCalled`), so the parked call wakes
//! on the click instead of re-reading the page.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The page-global function (`Runtime.addBinding`) the continue control
/// calls with its handoff id; each call arrives as `Runtime.bindingCalled`.
pub const BINDING: &str = "__iiiHandoffDone";

/// The words on the confirm button when the caller names none.
pub const DEFAULT_CONFIRM_LABEL: &str = "Continue";

/// The words for the confirm button: the caller's, or the default for none.
pub fn confirm_label(asked: Option<&str>) -> &str {
    match asked.map(str::trim) {
        Some(label) if !label.is_empty() => label,
        _ => DEFAULT_CONFIRM_LABEL,
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HandoffInput {
    pub session_id: String,
    /// What the human must do before the call continues. Shown beside the
    /// live view, and in the page of a tab that has its own window.
    pub instructions: String,
    /// The words on the button that confirms, e.g. `I'm signed in`. Defaults
    /// to `Continue`.
    #[serde(default)]
    pub confirm_label: Option<String>,
    /// Give up after this many ms and return `via: "timeout"` (clamped to
    /// `max_timeout_ms`); set generously, a human is slow.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HandoffOutput {
    /// True when a human confirmed; false when the wait timed out.
    pub confirmed: bool,
    pub handoff_id: String,
    /// How the confirmation arrived: `in_page`, `confirm_call`, or `timeout`.
    pub via: String,
    /// The page URL when the wait ended, so the caller can verify the step
    /// actually landed (human acknowledgment is not proof).
    pub url: String,
}

/// A handoff still waiting for its human, as `browser::sessions::list` shows
/// it: a viewer that opens after the request reads it here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WaitingHandoff {
    /// Pass this to `browser::handoff::confirm`.
    pub handoff_id: String,
    /// What the human must do.
    pub instructions: String,
    /// The words on the button that confirms.
    pub confirm_label: String,
    /// When it was requested.
    pub timestamp: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HandoffConfirmInput {
    /// Confirm a specific handoff by id. Omit to confirm the oldest
    /// pending handoff of `session_id`.
    #[serde(default)]
    pub handoff_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HandoffConfirmOutput {
    /// True when a pending handoff matched and was resolved.
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handoff_id: Option<String>,
}

/// JS that mounts the in-page banner; its button reports the click through
/// the [`BINDING`] function. Idempotent per handoff id. `{:?}` renders the
/// id, the binding name, and the texts as valid double-quoted JS string
/// literals, so no manual escaping is needed and injection through a text is
/// not possible.
pub fn banner_script(handoff_id: &str, instructions: &str, confirm_label: &str) -> String {
    format!(
        r#"(() => {{
  const id = {handoff_id:?};
  if (document.getElementById('iii-handoff-' + id)) return;
  const bar = document.createElement('div');
  bar.id = 'iii-handoff-' + id;
  bar.setAttribute('role', 'dialog');
  bar.setAttribute('aria-label', 'Action needed');
  bar.style.cssText = 'position:fixed;top:0;left:0;right:0;z-index:2147483647;'
    + 'background:#1f2937;color:#f9fafb;font:14px system-ui,sans-serif;'
    + 'padding:12px 16px;display:flex;gap:12px;align-items:center;'
    + 'box-shadow:0 2px 8px rgba(0,0,0,.3)';
  const msg = document.createElement('span');
  msg.style.flex = '1';
  msg.textContent = 'Action needed: ' + {instructions:?};
  const btn = document.createElement('button');
  btn.textContent = {confirm_label:?};
  btn.style.cssText = 'background:#10b981;color:#04231a;border:0;border-radius:6px;'
    + 'padding:8px 16px;font-weight:600;cursor:pointer';
  btn.addEventListener('click', () => {{
    const done = window[{BINDING:?}];
    if (typeof done === 'function') done(id);
    bar.remove();
  }});
  bar.appendChild(msg);
  bar.appendChild(btn);
  (document.body || document.documentElement).appendChild(bar);
}})()"#
    )
}

/// Whether a `Runtime.bindingCalled` event is the banner's click for this
/// handoff (another handoff on the same page carries another id).
pub fn is_in_page_confirm(binding: &str, payload: &str, handoff_id: &str) -> bool {
    binding == BINDING && payload == handoff_id
}

/// JS that removes the banner for a handoff id (on confirm-call or timeout).
pub fn remove_script(handoff_id: &str) -> String {
    format!(
        "(() => {{ const el = document.getElementById('iii-handoff-' + {handoff_id:?}); if (el) el.remove(); return true; }})()"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_renders_instructions_as_a_quoted_literal() {
        let js = banner_script("h1", "click \"here\" now", "I'm \"in\"");
        // {:?} escapes the embedded quotes so the JS literal stays valid.
        assert!(js.contains(r#"\"here\""#), "{js}");
        assert!(js.contains(r#"btn.textContent = "I'm \"in\"";"#), "{js}");
        assert!(js.contains("iii-handoff-"));
        // The click reports itself through the binding, with the handoff id.
        assert!(js.contains(&format!("window[{BINDING:?}]")), "{js}");
        assert!(js.contains("done(id)"), "{js}");
    }

    #[test]
    fn a_button_always_has_words() {
        assert_eq!(confirm_label(Some(" I'm signed in ")), "I'm signed in");
        assert_eq!(confirm_label(Some("  ")), DEFAULT_CONFIRM_LABEL);
        assert_eq!(confirm_label(None), DEFAULT_CONFIRM_LABEL);
    }

    #[test]
    fn only_this_handoffs_click_confirms_it() {
        assert!(is_in_page_confirm(BINDING, "h7", "h7"));
        assert!(!is_in_page_confirm(BINDING, "h8", "h7"));
        assert!(!is_in_page_confirm("somethingElse", "h7", "h7"));
    }

    #[test]
    fn remove_references_the_id() {
        assert!(remove_script("h7").contains("\"h7\""));
    }
}
