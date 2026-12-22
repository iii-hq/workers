//! `computer::sessions::start` / `list` / `stop` — session lifecycle — and
//! `hold` / `rename`, what a person does with a session.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use iii_sdk::errors::Error;

use super::invalid;
use crate::driver::Screen;
use crate::journal::Conversation;
use crate::presence::{Hold, RunBrief};
use crate::session::Session;

/// Whether the session takes one kind of action, and why not.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Support {
    pub supported: bool,
    /// Why not, when unsupported. On a supported `semantic` it is a warning
    /// instead: on Linux, accessibility is off and only GTK apps expose a tree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Support {
    fn yes() -> Self {
        Self {
            supported: true,
            reason: None,
        }
    }

    fn no(reason: impl Into<String>) -> Self {
        Self {
            supported: false,
            reason: Some(reason.into()),
        }
    }

    /// Semantic (ref-based) actions: native sessions only. `bus` is what
    /// [`linux_bus`] read for this call (a native Linux session reports it).
    pub fn semantic(session: &Session, bus: Option<&Support>) -> Self {
        match (&session.semantic, bus) {
            (None, _) => Self::no(
                "semantic actions need a native session (macOS, Windows or Linux); this session \
                 takes coordinates only",
            ),
            (Some(_), Some(bus)) => bus.clone(),
            (Some(_), None) => Self::yes(),
        }
    }

    /// Screenshots and coordinate actions: every session but a semantic-only
    /// native one (a Wayland desktop).
    pub fn coordinates(session: &Session) -> Self {
        match session.driver().coordinates() {
            Some(reason) => Self::no(reason),
            None => Self::yes(),
        }
    }
}

/// The AT-SPI bus state native Linux sessions report in `semantic`, probed
/// once per call (never per session); `None` without a semantic session.
#[cfg(target_os = "linux")]
pub async fn linux_bus(sessions: &[std::sync::Arc<Session>]) -> Option<Support> {
    if !sessions.iter().any(|s| s.semantic.is_some()) {
        return None;
    }
    let (supported, reason) = crate::semantic::platform::a11y_support().await;
    Some(Support { supported, reason })
}

/// Off Linux nothing is probed.
#[cfg(not(target_os = "linux"))]
pub async fn linux_bus(_: &[std::sync::Arc<Session>]) -> Option<Support> {
    None
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartInput {
    /// OCI image (sandbox preset name or `custom_images` key) for a fresh
    /// iii-sandbox microVM desktop; overrides `endpoint`.
    // Falls back to the configured `sandbox_image`. Fixed virtual display:
    // 1:1 coordinates, no HiDPI or multi-monitor ambiguity.
    #[serde(default)]
    pub image: Option<String>,
    /// Remote desktop guest executor (`ws`/`wss`/`http`/`https` url or
    /// `host:port`). Omit this and `image` to drive the local machine.
    // Falls back to the configured `default_endpoint` before going native.
    #[serde(default)]
    pub endpoint: Option<String>,
    /// Guest OS label recorded on the session: `linux`, `macos`, `windows` or
    /// `android`. Omit to let the driver label itself.
    // Sandbox sessions are `linux`, remote ones take the configured `os`,
    // native ones this host's OS. Not an enum: the configured `os` is free text.
    #[serde(default)]
    pub os: Option<String>,
    /// Display index from `computer::displays` for a native session; omit for
    /// the display under the cursor. Ignored with `endpoint` or `image`.
    #[serde(default)]
    pub monitor: Option<u32>,
    /// Drive this machine even when the worker has a default `sandbox_image`
    /// or `default_endpoint` configured. Refused with `image` or `endpoint`.
    #[serde(default)]
    pub native: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StartOutput {
    /// Pass this to every other computer function.
    pub session_id: String,
    /// What the session drives: `native` for the local machine, or the
    /// normalized remote endpoint.
    pub endpoint: String,
    pub os: String,
    /// Desktop pixel dimensions; the coordinate space for `computer::act`.
    pub screen: Screen,
    /// Accessibility (ref-based) actions on this session.
    pub semantic: Support,
    /// Screenshots and coordinate actions (pointer, keyboard) on this session.
    pub coordinates: Support,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionInfo {
    pub session_id: String,
    pub endpoint: String,
    pub os: String,
    pub screen: Screen,
    pub created_ms: i64,
    pub last_used_ms: i64,
    /// The name somebody gave it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `computer` of this session's acts in computer::journal::list.
    pub computer: String,
    /// A person has the wheel: what a conversation asks of this computer is
    /// refused until it is given back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
    /// The last computer::run on this session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<RunBrief>,
    /// True while a live screen stream is running for this session.
    pub screencast_active: bool,
    /// Accessibility (ref-based) actions on this session.
    pub semantic: Support,
    /// Screenshots and coordinate actions (pointer, keyboard) on this session.
    pub coordinates: Support,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    pub sessions: Vec<SessionInfo>,
    /// This worker's clock as it answers: what every moment here is counted
    /// by.
    pub now_ms: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopInput {
    /// Session to stop. Stopping an unknown or already-stopped id succeeds.
    pub session_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StopOutput {
    pub ok: bool,
    /// False when the session was already gone.
    pub was_running: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HoldInput {
    pub session_id: String,
    /// How long to keep the wheel (at most 60). Ask again before it ends to
    /// go on; it is given back by itself otherwise. 0 gives it back now.
    pub seconds: u64,
    /// A name of the caller's own choosing, to tell its hold from another's:
    /// with it, 0 gives back this holder's hold only.
    #[serde(default)]
    pub holder: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HoldOutput {
    /// Who has the wheel now; absent when nobody does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
}

/// Take, keep or give back the wheel. For people: a conversation that could
/// hold a computer could lock its owner's other conversations out.
pub fn hold(session: &std::sync::Arc<Session>, req: HoldInput) -> Result<HoldOutput, Error> {
    if Conversation::calling().is_some() {
        return Err(invalid(
            "the wheel is for a person: a conversation acts with computer::act",
        ));
    }
    let holder = super::frame::viewer(req.holder);
    if req.seconds == 0 {
        session.give_back(holder.as_deref());
    } else {
        session.hold(req.seconds, holder);
    }
    Ok(HoldOutput {
        hold: session.held(),
    })
}

/// Longest name of a session.
const MAX_NAME: usize = 60;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenameInput {
    pub session_id: String,
    /// The name people see (at most 60 characters). Empty takes it away.
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RenameOutput {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The name in `asked`: one line, trimmed; `None` takes it away.
pub fn name(asked: &str) -> Result<Option<String>, Error> {
    let name = asked.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > MAX_NAME {
        return Err(invalid(format!("a name has at most {MAX_NAME} characters")));
    }
    Ok((!name.is_empty()).then_some(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::SemanticOnly;
    use crate::semantic::{SemanticSession, fake::FakeTree};
    use crate::test_support::{session_driving, session_with};
    use std::sync::Arc;

    #[tokio::test]
    async fn while_a_person_has_the_wheel_only_conversations_wait() {
        use crate::config::WorkerConfig;
        use crate::functions::act;
        use crate::test_support::{as_conversation, code, session_kept};
        let (s, desktop, told) = session_kept(WorkerConfig::default(), None, None);
        let ask = |seconds, holder: &str| HoldInput {
            session_id: "c1".into(),
            seconds,
            holder: Some(holder.into()),
        };
        let click = || {
            let click = serde_json::json!({
                "session_id": "c1", "action": "click", "x": 1, "y": 1
            });
            act::handle(&s, serde_json::from_value(click).unwrap())
        };
        let taken = hold(&s, ask(30, "phone")).unwrap().hold.unwrap();
        let kept = hold(&s, ask(60, "phone")).unwrap().hold.unwrap();
        assert_eq!(kept.since_ms, taken.since_ms);
        assert!(kept.until_ms > taken.until_ms);

        assert_eq!(
            code(as_conversation("s-1", click()).await.unwrap_err()),
            "busy"
        );
        assert_eq!(desktop.inputs.load(std::sync::atomic::Ordering::SeqCst), 0);
        click().await.expect("the owner is never locked out");
        let refused = as_conversation("s-1", async { hold(&s, ask(30, "agent")) }).await;
        assert_eq!(code(refused.unwrap_err()), "invalid_input");

        // The newest person has it; the first can no longer give it back.
        hold(&s, ask(30, "desk")).unwrap();
        assert!(hold(&s, ask(0, "phone")).unwrap().hold.is_some());
        assert!(hold(&s, ask(0, "desk")).unwrap().hold.is_none());
        as_conversation("s-1", click()).await.expect("given back");

        // Whoever went away lets go by itself.
        hold(&s, ask(1, "phone")).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
        assert!(s.held().is_none());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let told = told.0.lock().unwrap();
        let holds = told
            .iter()
            .filter(|(_, event)| event["what"] == "hold")
            .count();
        assert_eq!(
            holds, 5,
            "taken, taken by another, given back, taken, let go"
        );
    }

    #[test]
    fn a_name_is_one_short_line() {
        assert_eq!(
            name("  packing \n desk ").unwrap().as_deref(),
            Some("packing desk")
        );
        assert_eq!(name(" ").unwrap(), None);
        assert!(name(&"x".repeat(61)).is_err());
    }

    #[tokio::test]
    async fn semantic_support_follows_the_session() {
        let (plain, _) = session_with(None);
        let s = Support::semantic(&plain, None);
        assert!(!s.supported);
        assert!(s.reason.unwrap().contains("coordinates only"));
        let tree = Arc::new(FakeTree::new("A", 1));
        let (native, _) = session_with(Some(SemanticSession::new(tree.factory())));
        let s = Support::semantic(&native, None);
        assert!(s.supported && s.reason.is_none());
    }

    #[tokio::test]
    async fn coordinate_support_follows_the_driver() {
        let (plain, _) = session_with(None);
        let c = Support::coordinates(&plain);
        assert!(c.supported && c.reason.is_none());
        let wayland = session_driving(Arc::new(SemanticOnly("why".to_string())), None);
        let c = Support::coordinates(&wayland);
        assert!(!c.supported);
        assert_eq!(c.reason.as_deref(), Some("why"));
    }

    #[tokio::test]
    async fn a_bus_warning_reaches_only_semantic_sessions() {
        let warning = Support {
            supported: true,
            reason: Some("Accessibility is off: …".to_string()),
        };
        let tree = Arc::new(FakeTree::new("A", 1));
        let (native, _) = session_with(Some(SemanticSession::new(tree.factory())));
        let s = Support::semantic(&native, Some(&warning));
        assert!(s.supported && s.reason.unwrap().starts_with("Accessibility is off"));
        let (plain, _) = session_with(None);
        assert!(!Support::semantic(&plain, Some(&warning)).supported);
        // No semantic session, no probe.
        assert!(linux_bus(&[plain]).await.is_none());
    }
}
