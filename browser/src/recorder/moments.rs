//! What was done on the page while it was filmed, for the marks under a player:
//! the steps of agents (`crate::steps`) and a person's presses, each at its place
//! in the film. Of a person's press only that it was: what a person does is not
//! told as a step.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use tokio::time::Instant;

use crate::steps::{Step, StepKind};

/// Moments of one recording: more are not told apart under a player.
pub const MOST: usize = 200;
/// A person's presses this close to each other are one moment.
const IN_A_ROW: Duration = Duration::from_secs(1);

/// What a moment is, for a screen that draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MomentKind {
    /// A person pressed the page.
    Tap,
    /// The rest are an agent's, by the names of `browser::steps`.
    Click,
    Hover,
    Drag,
    Write,
    Choose,
    Upload,
    Navigate,
    History,
    Scroll,
    Key,
    Script,
}

impl MomentKind {
    /// None: a step that changes nothing in the film.
    fn of(step: StepKind) -> Option<Self> {
        Some(match step {
            StepKind::Click => Self::Click,
            StepKind::Hover => Self::Hover,
            StepKind::Drag => Self::Drag,
            StepKind::Write => Self::Write,
            StepKind::Choose => Self::Choose,
            StepKind::Upload => Self::Upload,
            StepKind::Navigate => Self::Navigate,
            StepKind::History => Self::History,
            StepKind::Scroll => Self::Scroll,
            StepKind::Key => Self::Key,
            StepKind::Script => Self::Script,
            StepKind::Wait | StepKind::Look => return None,
        })
    }
}

/// Something that was done on the page while it was filmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Moment {
    /// Milliseconds of the film.
    pub at_ms: u64,
    pub kind: MomentKind,
    /// In English, for the person who watches: the words of an agent's step, or
    /// `Pressed`. Never what was typed or chosen.
    pub text: String,
}

/// Those of a record that this worker knows. A later one may write others, and
/// the recording is no less there.
pub(super) fn known<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Moment>, D::Error> {
    let moments = Vec::<Value>::deserialize(from)?.into_iter();
    Ok(moments
        .filter_map(|one| serde_json::from_value(one).ok())
        .collect())
}

struct State {
    /// When the film began.
    began: Option<Instant>,
    /// In the order of the film, with the id of its step.
    moments: Vec<(Option<u64>, Moment)>,
    tapped: Option<Instant>,
    /// Not on disk yet.
    is_new: bool,
    forgotten: bool,
}

/// The moments of a film while it is made.
pub struct Moments {
    /// Their words name nothing of the page.
    is_incognito: bool,
    state: Mutex<State>,
}

impl Moments {
    pub fn new(is_incognito: bool) -> Self {
        Self {
            is_incognito,
            state: Mutex::new(State {
                began: None,
                moments: Vec::new(),
                tapped: None,
                is_new: false,
                forgotten: false,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The film's first picture is taken now.
    pub fn begins(&self, now: Instant) {
        self.state().began.get_or_insert(now);
    }

    /// A person presses the page.
    pub fn tap(&self, now: Instant) {
        let mut state = self.state();
        let last = state.tapped.replace(now);
        if last.is_some_and(|last| now.saturating_duration_since(last) < IN_A_ROW) {
            return;
        }
        let at_ms = state.at(now, Duration::ZERO);
        let text = "Pressed".to_string();
        state.insert(
            None,
            Moment {
                at_ms,
                kind: MomentKind::Tap,
                text,
            },
        );
    }

    /// An agent's step begins, or is not what it was. It stays where it began.
    pub fn step(&self, step: &Step, now: Instant) {
        let Some(kind) = MomentKind::of(step.kind) else {
            return;
        };
        let words = if self.is_incognito {
            &step.bare
        } else {
            &step.text
        };
        let mut state = self.state();
        let known = state
            .moments
            .iter_mut()
            .find(|(id, _)| *id == Some(step.id));
        if let Some((_, moment)) = known {
            moment.text.clone_from(words);
            state.is_new = true;
            return;
        }
        // One that is over began before anybody told of it here.
        let took = step
            .ended
            .map_or(0, |ended| ended.saturating_sub(step.began));
        let took = Duration::from_millis(u64::try_from(took).unwrap_or(0));
        let at_ms = state.at(now, took);
        let text = words.clone();
        state.insert(Some(step.id), Moment { at_ms, kind, text });
    }

    /// A late step or save after clearing the profile must not put the moments back.
    pub(super) fn forget(&self) {
        let mut state = self.state();
        state.forgotten = true;
        state.moments.clear();
        state.tapped = None;
    }

    pub fn all(&self) -> Vec<Moment> {
        let state = self.state();
        state
            .moments
            .iter()
            .map(|(_, moment)| moment.clone())
            .collect()
    }

    /// Whether there is something that was not there when this was last asked.
    pub fn is_news(&self) -> bool {
        std::mem::take(&mut self.state().is_new)
    }

    /// The disk did not take what was news: it is told again.
    pub(super) fn are_not_saved(&self) {
        self.state().is_new = true;
    }
}

impl State {
    /// The film's time that long before now.
    fn at(&self, now: Instant, before: Duration) -> u64 {
        let filmed = self.began.map(|began| now.saturating_duration_since(began));
        filmed
            .unwrap_or_default()
            .saturating_sub(before)
            .as_millis() as u64
    }

    fn insert(&mut self, id: Option<u64>, moment: Moment) {
        if self.forgotten {
            return;
        }
        let at = self
            .moments
            .partition_point(|(_, other)| other.at_ms <= moment.at_ms);
        self.moments.insert(at, (id, moment));
        self.is_new = true;
        if self.moments.len() > MOST {
            let gap = |at: &usize| self.moments[at + 1].1.at_ms - self.moments[*at].1.at_ms;
            // Of the two that are the closest one goes, a press before a step.
            let closest = (0..MOST).min_by_key(gap).unwrap_or(0);
            let is_tap = |at: usize| self.moments[at].1.kind == MomentKind::Tap;
            let goes = closest + usize::from(is_tap(closest + 1) || !is_tap(closest));
            self.moments.remove(goes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::{Doing, Element, Steps};

    /// A film that is made, and the acts of agents in it.
    struct Filmed {
        moments: Moments,
        steps: Steps,
        began: Instant,
    }

    impl Filmed {
        fn new(is_incognito: bool) -> Self {
            let filmed = Self {
                moments: Moments::new(is_incognito),
                steps: Steps::default(),
                began: Instant::now(),
            };
            filmed.moments.begins(filmed.began);
            filmed
        }

        fn at(&self, ms: u64) -> Instant {
            self.began + Duration::from_millis(ms)
        }

        fn begins(&mut self, ms: u64, doing: Doing) -> u64 {
            let (act, step) = self.steps.begins(doing, &None, ms as i64);
            self.moments.step(&step, self.at(ms));
            act
        }

        fn ends(&mut self, ms: u64, act: u64, ok: bool) {
            for step in self.steps.ends(act, ok, ms as i64) {
                self.moments.step(&step, self.at(ms));
            }
        }

        fn does(&mut self, ms: u64, doing: Doing) {
            let act = self.begins(ms, doing);
            self.ends(ms + 10, act, true);
        }

        fn told(&self) -> Vec<(u64, String)> {
            let told = self.moments.all().into_iter();
            told.map(|moment| (moment.at_ms, moment.text)).collect()
        }
    }

    fn told(moments: &[(u64, &str)]) -> Vec<(u64, String)> {
        let told = moments.iter();
        told.map(|(at, text)| (*at, text.to_string())).collect()
    }

    fn click() -> Doing {
        Doing::Click(Element::of("button", "Place order"))
    }

    fn write() -> Doing {
        Doing::Write(Element::of("textbox", "Postcode"))
    }

    #[test]
    fn a_step_is_where_it_began_with_the_words_of_its_end() {
        let mut filmed = Filmed::new(false);
        filmed.does(100, Doing::Look);
        let act = filmed.begins(200, write());
        assert_eq!(filmed.told(), told(&[(200, "Writing in “Postcode”")]));
        filmed.ends(900, act, true);
        filmed.moments.tap(filmed.at(1_500));
        // It goes on with the one before.
        filmed.does(3_000, write());
        let act = filmed.begins(4_000, click());
        filmed.ends(5_000, act, false);
        filmed.does(6_000, Doing::Wait);
        assert_eq!(
            filmed.told(),
            told(&[
                (200, "Wrote in “Postcode”"),
                (1_500, "Pressed"),
                (4_000, "Couldn't press “Place order”"),
            ])
        );
        let kinds: Vec<_> = filmed.moments.all().iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            [MomentKind::Write, MomentKind::Tap, MomentKind::Click]
        );
    }

    /// Of several writes the last one fails: they are two steps now, and the second
    /// was never told of while it was under way.
    #[test]
    fn a_step_that_was_not_told_of_is_where_it_began() {
        let mut filmed = Filmed::new(false);
        filmed.does(1_000, write());
        let act = filmed.begins(5_000, write());
        filmed.ends(7_000, act, false);
        assert_eq!(
            filmed.told(),
            told(&[
                (1_000, "Wrote in “Postcode”"),
                (5_000, "Couldn't write in “Postcode”"),
            ])
        );
        // Under way when the film began.
        let mut filmed = Filmed::new(false);
        let (act, _) = filmed.steps.begins(click(), &None, -4_000);
        filmed.ends(500, act, true);
        assert_eq!(filmed.told(), told(&[(0, "Pressed “Place order”")]));
    }

    #[test]
    fn a_persons_presses_in_a_row_are_one() {
        let filmed = Filmed::new(false);
        for ms in [100, 900, 1_800, 2_900] {
            filmed.moments.tap(filmed.at(ms));
        }
        assert_eq!(filmed.told(), told(&[(100, "Pressed"), (2_900, "Pressed")]));
    }

    #[test]
    fn a_film_of_an_incognito_tab_has_no_words_of_the_page() {
        let mut filmed = Filmed::new(true);
        for (at, doing) in [
            click(),
            write(),
            Doing::Upload(Element::of("button", "Passport")),
            Doing::Navigate("https://shop.example/checkout".to_string()),
            Doing::Back,
        ]
        .into_iter()
        .enumerate()
        {
            filmed.does(at as u64 * 1_000, doing);
        }
        assert_eq!(
            filmed.told(),
            told(&[
                (0, "Pressed on the page"),
                (1_000, "Wrote in a field"),
                (2_000, "Added a file to the page"),
                (3_000, "Opened a page"),
                (4_000, "Went back"),
            ])
        );
    }

    #[test]
    fn of_too_many_moments_those_beside_another_go() {
        let mut filmed = Filmed::new(false);
        for at in 0..MOST as u64 - 1 {
            filmed.does(at * 5_000, click());
        }
        let last = MOST as u64 * 5_000;
        filmed.moments.tap(filmed.at(last));
        assert_eq!(filmed.moments.all().len(), MOST);
        // Beside a step a press goes, and of two steps the later one.
        filmed.does(last + 1_000, click());
        filmed.does(last + 1_500, click());
        let all = filmed.moments.all();
        assert_eq!(all.len(), MOST);
        assert!(all.iter().all(|moment| moment.kind == MomentKind::Click));
        assert_eq!(all.last().unwrap().at_ms, last + 1_000);
        assert_eq!(all[0].at_ms, 0);
    }

    #[test]
    fn what_is_new_is_so_once() {
        let mut filmed = Filmed::new(false);
        assert!(!filmed.moments.is_news());
        let act = filmed.begins(100, click());
        assert!(filmed.moments.is_news());
        assert!(!filmed.moments.is_news());
        filmed.ends(200, act, true);
        assert!(filmed.moments.is_news());
        filmed.does(300, Doing::Look);
        assert!(!filmed.moments.is_news());
    }
}
