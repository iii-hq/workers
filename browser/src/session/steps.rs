//! The steps of agents (`crate::steps`) of each tab, told to whoever watches.

use tokio::sync::mpsc;

use crate::events::StepEvent;
use crate::functions::elements::Element as Listed;
use crate::holder::Who;
use crate::steps::{ActId, Doing, Element, Step, Steps, is_a_field};

use super::*;

pub(super) type ToTell = mpsc::UnboundedSender<StepEvent>;

/// Tell of the steps as they change, in order: nobody who acts waits for it.
pub(super) fn teller(emitter: Arc<Emitter>) -> ToTell {
    let (to_tell, mut told) = mpsc::unbounded_channel::<StepEvent>();
    // Nothing to do outside a runtime (unit tests that only build the registry).
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(async move {
            while let Some(event) = told.recv().await {
                let tab = event.session_id.as_str();
                emitter.emit(EventKind::Step, tab, &event).await;
            }
        });
    }
    to_tell
}

/// An act of an agent, which is a step or a part of one.
#[derive(Clone)]
pub struct Act {
    tab: Arc<Tab>,
    to_tell: ToTell,
    id: ActId,
}

impl Act {
    fn change<S: IntoIterator<Item = Step>>(&self, change: impl FnOnce(&mut Steps) -> S) {
        // Told in the order in which they changed.
        let mut steps = self.tab.steps();
        for step in change(&mut steps) {
            tell(&self.to_tell, &self.tab, step);
        }
    }

    /// Chromium said what it is on.
    pub fn is_on(&self, element: Element) {
        self.change(|steps| steps.is_on(self.id, element));
    }
}

fn tell(to_tell: &ToTell, tab: &Tab, step: Step) {
    if let Some(film) = tab.film() {
        film.moments.step(&step, tokio::time::Instant::now());
    }
    let session_id = tab.id.clone();
    let _ = to_tell.send(StepEvent { session_id, step });
}

/// An act that is under way. One that is let go of did not come to its end.
pub struct UnderWay(Act);

impl UnderWay {
    pub fn act(&self) -> Act {
        self.0.clone()
    }

    pub fn is_over(self, ok: bool) {
        self.ends(ok);
    }

    fn ends(&self, ok: bool) {
        self.0.change(|steps| steps.ends(self.0.id, ok, now_ms()));
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        // Nothing, once it is over.
        self.ends(false);
    }
}

impl Tab {
    fn steps(&self) -> std::sync::MutexGuard<'_, Steps> {
        self.steps.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The newest first.
    pub fn all_steps(&self) -> Vec<Step> {
        self.steps().all()
    }

    pub(super) fn newest_step_of(&self, who: &Who) -> Option<Step> {
        self.steps().newest_of(who)
    }
}

impl Sessions {
    /// An agent does this in a tab from now on.
    pub fn agent_does(&self, tab: &Arc<Tab>, doing: Doing, who: &Who) -> UnderWay {
        let mut steps = tab.steps();
        let (id, step) = steps.begins(doing, who, now_ms());
        tell(&self.steps_to_tell, tab, step);
        UnderWay(Act {
            tab: tab.clone(),
            to_tell: self.steps_to_tell.clone(),
            id,
        })
    }
}

impl Session {
    /// What refs are, from a snapshot.
    pub fn knows(&self, elements: impl IntoIterator<Item = (String, Element)>) {
        let mut known = self.elements.lock().unwrap_or_else(|p| p.into_inner());
        if known.len() > MAX_REFS {
            known.clear();
        }
        known.extend(elements);
    }

    /// The same from the page's own script, whose names of fields may be what
    /// somebody wrote in them: those are asked of Chromium.
    pub fn knows_listed(&self, listed: &[Listed]) {
        let named = listed.iter().filter(|listed| !is_a_field(&listed.role));
        self.knows(named.map(|listed| {
            // The script puts the role where there is no name.
            let is_name = listed.label != listed.role && !listed.written;
            let name = if is_name { &listed.label } else { "" };
            (listed.r#ref.clone(), Element::of(&listed.role, name))
        }));
    }

    pub fn element(&self, r: &str) -> Option<Element> {
        let known = self.elements.lock().unwrap_or_else(|p| p.into_inner());
        known.get(r).cloned()
    }
}
