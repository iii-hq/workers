//! `computer::sessions::start` / `list` / `stop` — session lifecycle — and
//! `hold` / `rename`, what a person does with a session.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use iii_sdk::errors::Error;

use super::invalid;
use crate::driver::Screen;
use crate::journal::Conversation;
use crate::presence::{HoldTold, RunBrief, Stage};
use crate::semantic::{Code, SemanticError};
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
    /// computer::resize works here: the desktop takes the shape of the screen
    /// of whoever has the wheel.
    pub resizable: bool,
}

#[derive(Default, Deserialize, JsonSchema)]
pub struct ListInput {
    /// Who asks, as they say it to computer::sessions::hold: `hold.yours` is
    /// told by it.
    #[serde(default)]
    pub holder: Option<String>,
}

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
    /// A person has the wheel of this desktop, on this session or another one:
    /// nobody else does anything there until it is given back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<HoldTold>,
    /// The last computer::run on this session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<RunBrief>,
    /// True while a live screen stream is running for this session.
    pub screencast_active: bool,
    /// Accessibility (ref-based) actions on this session.
    pub semantic: Support,
    /// Screenshots and coordinate actions (pointer, keyboard) on this session.
    pub coordinates: Support,
    /// computer::resize works here: the desktop takes the shape of the screen
    /// of whoever has the wheel.
    pub resizable: bool,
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

#[derive(Deserialize, JsonSchema)]
pub struct HoldInput {
    pub session_id: String,
    /// How long to keep the wheel (at most 60). Renew it before it ends to go
    /// on; it is given back by itself otherwise. 0 gives it back now, when it
    /// is this holder's.
    pub seconds: u64,
    /// A word of the caller's own making that nobody can guess. Whoever says
    /// it to computer::act has the wheel; it is never told.
    pub holder: String,
    /// Go on with a hold that is still this holder's, and change nothing when
    /// it is not. Without it the wheel is taken, whoever has it.
    #[serde(default)]
    pub renew: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HoldOutput {
    /// The wheel as it is now (`yours` says whose); absent when nobody has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<HoldTold>,
}

/// How long an act under way has to end before the wheel is given all the
/// same: a desktop that hangs is no reason to keep a person from it.
const ENDS_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 5_000 });

/// Take, keep or give back the wheel. For people: a conversation that could
/// hold a computer could lock its owner's other conversations out.
///
/// Whoever takes it is answered once an act under way ended, so that none
/// lands under their hands; those that wait their turn are refused.
pub async fn hold(session: &Session, req: HoldInput) -> Result<HoldOutput, Error> {
    if Conversation::calling().is_some() {
        return Err(invalid(
            "the wheel is for a person: a conversation acts with computer::act",
        ));
    }
    let holder = super::frame::viewer(Some(req.holder))
        .ok_or_else(|| invalid("the wheel needs a `holder`: a word only its holder knows"))?;
    if req.seconds == 0 {
        // Its own size first, while the others still wait: nobody sees the
        // desktop in the shape of a phone they don't have.
        let (desktop, theirs) = (session.desktop.clone(), holder.clone());
        let back = tokio::spawn(async move { desktop.put_back(Some(&theirs)).await });
        let _ = tokio::time::timeout(ENDS_WITHIN, back).await;
        session.desktop.give_back(&holder);
    } else if req.renew {
        session.desktop.renew(req.seconds, &holder);
    } else {
        session.desktop.hold(req.seconds, &holder);
        let _ = tokio::time::timeout(ENDS_WITHIN, session.desktop.act_lock.lock()).await;
    }
    session.touch();
    Ok(HoldOutput {
        hold: session.held().map(|hold| hold.told(Some(&holder))),
    })
}

/// Read the screen for somebody, but not while a person has the wheel: what
/// they do there, and what they type, is not for others. Nor is a reading that
/// was under way when they took it answered, also when they gave it back since.
pub async fn reading<T>(
    session: &Session,
    read: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let taken = session.desktop.times_taken();
    session
        .refuse_if_held(None, None)
        .map_err(SemanticError::into_iii)?;
    let read = read.await?;
    if session.desktop.times_taken() != taken {
        return Err(SemanticError::with_recovery(
            Code::Busy,
            "a person took the wheel of this computer meanwhile",
            "wait until `hold` is gone in computer::sessions::list, then read the screen again",
        )
        .into_iii());
    }
    Ok(read)
}

/// While a person has the wheel, a conversation neither sees the live picture
/// nor changes the session's name. Other people do both.
pub fn hands_off(session: &Session, who: Option<&Conversation>) -> Result<(), Error> {
    if who.is_none() {
        return Ok(());
    }
    session
        .refuse_if_held(who, None)
        .map_err(SemanticError::into_iii)
}

/// A conversation closes no computer under the hands of a person, nor with a
/// task of somebody else's on it, as it ends none (`run::stop`): what they
/// wrote for it would go with it.
pub fn may_stop(session: &Session, who: Option<&Conversation>) -> Result<(), Error> {
    hands_off(session, who)?;
    let Some(task) = session.task().filter(|task| !task.answers_to(who)) else {
        return Ok(());
    };
    let (what, recovery) = if task.brief.stage == Stage::Running {
        (
            "a task of this computer works for somebody else",
            "leave the session open: the task ends by itself",
        )
    } else if task.answerable() {
        (
            "a task of this computer waits for a person's answer",
            "leave the session open: they answer it, or end it, in the iii app",
        )
    } else {
        return Ok(());
    };
    Err(SemanticError::with_recovery(Code::Busy, what, recovery).into_iii())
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

/// The name `who` may give `session`: one line, trimmed; `None` takes it away.
pub fn name(
    session: &Session,
    who: Option<&Conversation>,
    asked: &str,
) -> Result<Option<String>, Error> {
    hands_off(session, who)?;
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
    async fn while_a_person_has_the_wheel_only_they_act() {
        use crate::functions::{act, run};
        use crate::test_support::{as_conversation, code, session_sharing};
        let desktop = Arc::new(crate::desktop::Desktop::default());
        // Two sessions on one screen, and one on another.
        let tree = || SemanticSession::new(Arc::new(FakeTree::new("A", 1)).factory());
        let (s1, d1) = session_sharing("c1", &desktop, Some(tree()));
        let (s2, d2) = session_sharing("c2", &desktop, Some(tree()));
        let (other, d3) = session_with(None);
        let inputs = || [&d1, &d2, &d3].map(|d| d.inputs.load(std::sync::atomic::Ordering::SeqCst));
        let ask = |seconds, holder: &str, renew| HoldInput {
            session_id: "c1".into(),
            seconds,
            holder: holder.into(),
            renew,
        };
        let click = |s: &Arc<Session>, holder: Option<&str>| {
            let click = serde_json::json!({
                "session_id": s.id, "action": "click", "x": 1, "y": 1, "holder": holder,
            });
            let s = s.clone();
            async move { act::handle(&s, serde_json::from_value(click).unwrap()).await }
        };
        let take = async |s: &Session, asked| hold(s, asked).await.map(|out| out.hold);
        let taken = take(&s1, ask(30, "phone", false)).await.unwrap().unwrap();
        assert!(taken.yours);
        // Who doesn't say a word is not told that it is theirs, nor whose it is.
        let told = s1.held().unwrap();
        assert!(!told.told(None).yours && !told.told(Some("desk")).yours);
        let kept = take(&s1, ask(60, "phone", true)).await.unwrap().unwrap();
        assert_eq!(kept.since_ms, taken.since_ms);
        assert!(kept.until_ms > taken.until_ms);

        // No agent, on either session, not even one that says the word.
        for s in [&s1, &s2] {
            for word in [None, Some("phone")] {
                let refused = as_conversation("s-1", click(s, word)).await;
                assert_eq!(code(refused.unwrap_err()), "busy");
            }
            // No script and no other person: they don't say whose hold it is.
            for word in [None, Some(""), Some("desk")] {
                assert_eq!(code(click(s, word).await.unwrap_err()), "busy");
            }
            let stop = as_conversation("s-1", async {
                may_stop(s, Conversation::calling().as_ref())
            });
            assert_eq!(code(stop.await.unwrap_err()), "busy");
            may_stop(s, None).expect("a person");
            // Nor is a drag too short to scroll answered as if it had been done.
            let drag = serde_json::json!({
                "session_id": s.id, "action": "scroll", "x": 1, "y": 1, "scroll_px": [0, 1],
            });
            let refused = act::handle(s, serde_json::from_value(drag).unwrap()).await;
            assert_eq!(code(refused.unwrap_err()), "busy");
            let by_ref = serde_json::json!({
                "session_id": s.id, "action": "invoke", "ref": "e1",
            });
            let refused = act::handle(s, serde_json::from_value(by_ref).unwrap()).await;
            assert_eq!(code(refused.unwrap_err()), "busy");
            let task = serde_json::json!({
                "session_id": s.id, "app_name": "A", "goal": "counted",
            });
            let refused = run::handle(s, serde_json::from_value(task).unwrap(), |_, _| async {
                panic!("nothing is asked of a model")
            });
            assert_eq!(code(refused.await.unwrap_err()), "busy");
        }
        assert_eq!(inputs(), [0, 0, 0]);
        click(&s1, Some("phone")).await.expect("theirs");
        click(&s2, Some("phone")).await.expect("the same screen");
        as_conversation("s-1", click(&other, None))
            .await
            .expect("another screen");
        assert_eq!(inputs(), [1, 1, 1]);

        let refused = as_conversation("s-1", take(&s1, ask(30, "agent", false))).await;
        assert_eq!(code(refused.unwrap_err()), "invalid_input");
        let nobody = take(&s1, ask(30, " ", false)).await;
        assert_eq!(code(nobody.unwrap_err()), "invalid_input");

        // The newest person has it; the first can neither renew it nor give it back.
        take(&s1, ask(30, "desk", false)).await.unwrap();
        let theirs = take(&s1, ask(30, "phone", true)).await.unwrap().unwrap();
        assert!(!theirs.yours);
        assert_eq!(code(click(&s1, Some("phone")).await.unwrap_err()), "busy");
        let left = take(&s2, ask(0, "phone", false)).await.unwrap();
        assert!(left.is_some());
        let left = take(&s2, ask(0, "desk", false)).await.unwrap();
        assert!(left.is_none());
        // Nobody has it: renewing takes nothing.
        let none = take(&s1, ask(30, "phone", true)).await.unwrap();
        assert!(none.is_none());
        as_conversation("s-1", click(&s1, None))
            .await
            .expect("given back");
        as_conversation("s-1", async {
            may_stop(&s1, Conversation::calling().as_ref())
        })
        .await
        .expect("nobody is at it");
    }

    #[tokio::test]
    async fn nobody_reads_the_screen_a_person_drives() {
        use crate::test_support::{as_conversation, code, session_sharing};
        let desktop = Arc::new(crate::desktop::Desktop::default());
        let (s1, d1) = session_sharing("c1", &desktop, None);
        let (s2, _) = session_sharing("c2", &desktop, None);
        let looked = || d1.shots.load(std::sync::atomic::Ordering::SeqCst);
        let look = |s: &Arc<Session>| {
            let s = s.clone();
            async move {
                reading(&s, async { s.shoot().await.map_err(Error::Handler) })
                    .await
                    .map(|_| ())
            }
        };
        look(&s1).await.expect("nobody is at it");
        // Taken on the other session of the same screen, in the middle of it.
        let under_way = reading(&s1, async {
            s2.desktop.hold(30, "phone");
            Ok(())
        });
        assert_eq!(code(under_way.await.unwrap_err()), "busy");
        // And given back before it ended: it may show what they did.
        s2.desktop.give_back("phone");
        let in_between = reading(&s1, async {
            s2.desktop.hold(30, "phone");
            s2.desktop.give_back("phone");
            Ok(())
        });
        assert_eq!(code(in_between.await.unwrap_err()), "busy");
        s2.desktop.hold(30, "phone");
        let before = looked();
        assert_eq!(code(look(&s1).await.unwrap_err()), "busy");
        let agent = as_conversation("s-1", look(&s1)).await;
        assert_eq!(code(agent.unwrap_err()), "busy");
        assert_eq!(looked(), before, "no picture was taken");

        // The live picture, and the name: other people's, no conversation's.
        hands_off(&s1, None).expect("another person");
        let watch = || async { hands_off(&s1, Conversation::calling().as_ref()) };
        let refused = as_conversation("s-1", watch()).await;
        assert_eq!(code(refused.unwrap_err()), "busy");
        name(&s1, None, "Desk").expect("another person");
        let named = || async { name(&s1, Conversation::calling().as_ref(), "Desk") };
        let refused = as_conversation("s-1", named()).await;
        assert_eq!(code(refused.unwrap_err()), "busy");
        s1.desktop.give_back("phone");
        as_conversation("s-1", named()).await.expect("given back");
        as_conversation("s-1", watch()).await.expect("given back");
        look(&s1).await.expect("given back");
    }

    #[tokio::test]
    async fn an_act_under_way_ends_before_a_person_gets_the_wheel() {
        use crate::functions::act;
        use crate::test_support::code;
        use std::sync::atomic::Ordering::SeqCst;
        let (s, d) = session_with(None);
        let click = || {
            let s = s.clone();
            let click = serde_json::json!({
                "session_id": s.id, "action": "click", "x": 1, "y": 1,
            });
            tokio::spawn(
                async move { act::handle(&s, serde_json::from_value(click).unwrap()).await },
            )
        };
        let take = || {
            let s = s.clone();
            let asked = HoldInput {
                session_id: s.id.clone(),
                seconds: 30,
                holder: "phone".into(),
                renew: false,
            };
            tokio::spawn(async move { hold(&s, asked).await })
        };
        // One in the driver's hands, and one that waits its turn.
        d.hold.store(true, SeqCst);
        let first = click();
        while d.inputs.load(SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let next = click();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let taking = take();
        while s.held().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!taking.is_finished(), "the first click is not over");
        d.hold.store(false, SeqCst);
        first.await.unwrap().expect("it was under way");
        assert!(taking.await.unwrap().unwrap().hold.unwrap().yours);
        assert_eq!(code(next.await.unwrap().unwrap_err()), "busy");
        assert_eq!(d.inputs.load(SeqCst), 1);

        // One that never ends keeps nobody from the wheel.
        s.desktop.give_back("phone");
        d.hold.store(true, SeqCst);
        let stuck = click();
        while d.inputs.load(SeqCst) == 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let taken = tokio::time::timeout(Duration::from_secs(5), take()).await;
        assert!(taken.unwrap().unwrap().unwrap().hold.unwrap().yours);
        d.hold.store(false, SeqCst);
        stuck.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn every_session_of_a_desktop_tells_who_has_its_wheel() {
        use crate::config::WorkerConfig;
        use crate::test_support::session_kept;
        let (s, _, told) = session_kept(WorkerConfig::default(), None, None);
        s.desktop.hold(30, "phone");
        s.desktop.hold(30, "phone");
        s.desktop.hold(30, "desk");
        s.desktop.give_back("phone");
        s.desktop.give_back("desk");
        // Whoever went away lets go by itself.
        s.desktop.hold(1, "phone");
        tokio::time::sleep(std::time::Duration::from_millis(1_150)).await;
        assert!(s.held().is_none());
        let told = told.0.lock().unwrap();
        let said = serde_json::to_string(&*told).unwrap();
        assert!(!said.contains("phone") && !said.contains("desk"), "{said}");
        let holds = told
            .iter()
            .filter(|(_, event)| event["what"] == "hold")
            .count();
        assert_eq!(
            holds, 5,
            "taken, taken by another, given back, taken, let go"
        );
    }

    #[tokio::test]
    async fn a_name_is_one_short_line() {
        let (s, _) = session_with(None);
        let name = |asked: &str| name(&s, None, asked);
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
