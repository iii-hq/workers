//! Light or dark, per tab: what a page reads from `prefers-color-scheme`.
//!
//! Only that media feature is emulated. A page with a switch of its own keeps
//! it, and nothing is recoloured. The choice is the tab's, not the page's, so
//! it holds over navigation, sleep and a restart; every page the tab opens
//! gets it before it loads anything.

use std::sync::{Arc, PoisonError};

use chromiumoxide::cdp::browser_protocol::emulation::{MediaFeature, SetEmulatedMediaParams};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::BrowserEngine;
use crate::session::{Session, SessionKind, Sessions, Tab};

/// How long a closing tab waits for its page to take its own setting back.
const RELEASE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    // What the browser itself says, on the machine it runs on.
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    /// The `prefers-color-scheme` to emulate; Chromium drops the override for
    /// an empty value.
    fn color_scheme(self) -> &'static str {
        match self {
            Self::System => "",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

impl Tab {
    pub fn appearance(&self) -> Appearance {
        *self
            .appearance
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set_appearance(&self, appearance: Appearance) -> Appearance {
        std::mem::replace(
            &mut *self
                .appearance
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            appearance,
        )
    }
}

/// Only Chromium answers `Emulation.setEmulatedMedia` with a page that looks
/// different: Lightpanda paints nothing, and Obscura has not been seen to
/// follow it.
fn engine_check(engine: BrowserEngine) -> Result<(), String> {
    if engine == BrowserEngine::Chromium {
        return Ok(());
    }
    Err(format!(
        "light and dark need the chromium engine; this browser runs {}",
        engine.as_str()
    ))
}

/// Whether tabs of this engine can be light or dark.
pub fn supported(engine: BrowserEngine) -> bool {
    engine_check(engine).is_ok()
}

async fn emulate(session: &Session, appearance: Appearance) -> Result<(), String> {
    let feature = MediaFeature::new("prefers-color-scheme", appearance.color_scheme());
    session
        .page
        .execute(SetEmulatedMediaParams::builder().feature(feature).build())
        .await
        .map(|_| ())
        .map_err(|e| format!("setting the appearance failed: {e}"))
}

/// Bring the page to its tab's appearance. The value is read under the
/// `emulation` lock, so a page told twice at once ends with the tab's.
async fn apply(session: &Session) -> Result<(), String> {
    let _emulation = session.emulation.lock().await;
    emulate(session, session.tab.appearance()).await
}

/// Whether a fresh page has to be told. A tab kept from a Chromium keeps its
/// choice on another engine, which can't follow it and names none.
fn wants_telling(appearance: Appearance, engine: BrowserEngine) -> bool {
    appearance != Appearance::System && supported(engine)
}

/// A tab wakes into a fresh page that has loaded nothing yet and that nobody has
/// heard of: tell it, and answer what it was told. When it can't be told, the tab
/// must not say it is light or dark, so the wake fails.
pub async fn on_wake(session: &Session) -> Result<Appearance, String> {
    let _emulation = session.emulation.lock().await;
    let appearance = session.tab.appearance();
    if wants_telling(appearance, session.engine()) {
        emulate(session, appearance).await?;
    }
    Ok(appearance)
}

/// The tab is live now. A change made while it woke found no page to tell. If this
/// page can't be told of it any more, the tab says again what the page shows, and
/// is saved with that.
pub async fn after_wake(sessions: &Sessions, session: &Session, told: Appearance) {
    let _changing = session.tab.appearance_changes.lock().await;
    if session.tab.appearance() == told || !supported(session.engine()) {
        return;
    }
    if let Err(error) = apply(session).await {
        tracing::warn!(session_id = %session.id, %error, "a change made while the tab woke is taken back");
        session.tab.set_appearance(told);
        if session.tab.persists() {
            sessions.persist();
        }
    }
}

/// The worker lets go of a tab in a person's own browser: it looks the way
/// that browser is set again. Chromium drops the override with the
/// connection too, so a page that hangs may miss this without harm.
pub async fn on_release(session: &Session) {
    if !matches!(session.kind, SessionKind::Attached { .. })
        || session.tab.appearance() == Appearance::System
    {
        return;
    }
    let release = emulate(session, Appearance::System);
    if !matches!(
        tokio::time::timeout(RELEASE_WAIT, release).await,
        Ok(Ok(()))
    ) {
        tracing::debug!(session_id = %session.id, "appearance not given back by hand");
    }
}

impl Sessions {
    /// Set a tab's appearance. A sleeping tab stays asleep and has it once it
    /// wakes. The tab is changed before its page: a wake under way either
    /// reads the new value (`after_wake` at the latest) or is already found live
    /// here. Of two changes at once the second waits: the first may be taken back.
    pub async fn set_appearance(
        self: &Arc<Self>,
        tab: &Tab,
        appearance: Appearance,
    ) -> Result<(), String> {
        let _changing = tab.appearance_changes.lock().await;
        let live = self.get(&tab.id);
        engine_check(match &live {
            Some(session) => session.engine(),
            None => self.next_engine(),
        })?;
        let before = tab.set_appearance(appearance);
        let live = self.get(&tab.id);
        let told = match &live {
            Some(session) => apply(session).await,
            None => Ok(()),
        };
        match told {
            Ok(()) => tab.touch(),
            Err(_) => {
                tab.set_appearance(before);
            }
        }
        // Taken back or not: while the page was told, a save or an event for
        // another reason already carried the new value.
        if before != appearance {
            if tab.persists() {
                self.persist();
            }
            // Asked again: it may have gone to sleep while its page was told.
            self.emit_updated(tab, self.get(&tab.id).is_some()).await;
        }
        told
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_drops_the_override_and_the_others_name_a_scheme() {
        assert_eq!(Appearance::default(), Appearance::System);
        assert_eq!(Appearance::System.color_scheme(), "");
        assert_eq!(Appearance::Light.color_scheme(), "light");
        assert_eq!(Appearance::Dark.color_scheme(), "dark");
    }

    #[test]
    fn the_wire_names_are_the_ones_of_the_menu() {
        for (appearance, name) in [
            (Appearance::System, "system"),
            (Appearance::Light, "light"),
            (Appearance::Dark, "dark"),
        ] {
            assert_eq!(serde_json::to_value(appearance).unwrap(), name);
            assert_eq!(
                serde_json::from_value::<Appearance>(name.into()).unwrap(),
                appearance
            );
        }
        assert!(serde_json::from_value::<Appearance>("sepia".into()).is_err());
    }

    #[test]
    fn a_page_is_told_only_what_its_engine_can_follow() {
        for engine in [BrowserEngine::Lightpanda, BrowserEngine::Obscura] {
            assert!(!wants_telling(Appearance::Dark, engine));
        }
        assert!(wants_telling(Appearance::Dark, BrowserEngine::Chromium));
        assert!(wants_telling(Appearance::Light, BrowserEngine::Chromium));
        assert!(!wants_telling(Appearance::System, BrowserEngine::Chromium));
    }

    #[test]
    fn other_engines_are_refused_by_name() {
        assert!(supported(BrowserEngine::Chromium));
        for engine in [BrowserEngine::Lightpanda, BrowserEngine::Obscura] {
            assert!(!supported(engine));
            let error = engine_check(engine).unwrap_err();
            assert!(error.contains(engine.as_str()), "{error}");
        }
    }
}
