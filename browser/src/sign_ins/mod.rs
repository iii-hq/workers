//! Sign-ins on their way from another browser: a code, the key that opens the
//! one package made for it, and the cookies until a person loads them. All of it
//! is in memory only. The format is `crates/browser-sign-ins/wire/FORMAT.md`.
//!
//! There is one at a time. A new code ends the one before it.
//!
//! **Every way out wipes the key and the cookies**, because each of them puts
//! [`Stage::Over`] in place of what held them, or drops it:
//!
//! | Way out | Where |
//! |---|---|
//! | loaded | [`Desk::take`], before the first cookie is set |
//! | an error while loading | the same: they are the loader's then, and end with it |
//! | cancelled | [`Desk::cancel`] |
//! | nobody sent in five minutes, or loaded in ten | [`Desk::sweep`], from a timer and before every other step |
//! | five wrong packages | [`Desk::receive`] |
//! | another code is made | [`Desk::offer`] |
//! | the worker ends | [`Desk::wipe`] |
//! | a step panics | [`Desk::lock`], at the next step |
//!
//! A package that is still arriving then isn't read any further: its [`Reading`]
//! hangs on the code.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_browser_sign_ins::{LeftOut, Offer, Opened, Refusal, SiteCookies, VALID_FOR, package_id};

mod arriving;
mod asking;
pub use arriving::{NotRead, Reading, read_package};
use arriving::{Waits, reading};
pub use asking::{Call, Who};

/// How long what arrived waits for a person.
pub const HOLD: Duration = Duration::from_secs(600);

/// Why there is nothing any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Loaded,
    /// Loading was begun and not finished.
    Failed,
    Cancelled,
    TimeOver,
    WrongPackages,
}

/// What the profile already has for the sites that arrived, by site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Already {
    Looking,
    /// The profile's browser could not be asked.
    Unknown,
    Known(BTreeMap<String, usize>),
}

enum Stage {
    Waiting {
        offer: Offer,
        /// The package that is being read for it.
        reading: Option<Waits>,
    },
    Arrived {
        opened: Opened,
        at: Instant,
        already: Already,
    },
    Over(Why),
}

struct Case {
    /// Names it for the page that made it. Opens nothing.
    ticket: String,
    /// Of the code, so that a late package hears that the code is over.
    id: [u8; 16],
    profile: String,
    /// The profile was made for this, and nothing arrived for it yet.
    unused: bool,
    made: Instant,
    stage: Stage,
}

impl Case {
    fn sweep(&mut self, now: Instant) {
        let late = match &mut self.stage {
            Stage::Waiting { offer, .. } => offer.is_over(now),
            Stage::Arrived { at, .. } => now.saturating_duration_since(*at) > HOLD,
            Stage::Over(_) => false,
        };
        if late {
            self.stage = Stage::Over(Why::TimeOver);
        }
    }
}

/// One site for the page: counts and hosts, no name and no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteView {
    pub site: String,
    pub cookies: usize,
    pub left_out: BTreeMap<LeftOut, usize>,
    pub other_hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    Waiting {
        left: Duration,
    },
    Arrived {
        left: Duration,
        words: String,
        sites: Vec<SiteView>,
        already: Already,
    },
    Over(Why),
}

#[derive(Default)]
pub struct Desk {
    case: Mutex<Option<Case>>,
}

/// What cancelling did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cancelled {
    /// False when it was over already.
    pub ended: bool,
    /// The profile that was made for it, when nothing ever arrived.
    pub unused_profile: Option<String>,
}

impl Desk {
    /// A step that panicked may have left anything behind: nothing is kept.
    fn lock(&self) -> MutexGuard<'_, Option<Case>> {
        self.case.lock().unwrap_or_else(|poisoned| {
            self.case.clear_poison();
            let mut guard = poisoned.into_inner();
            *guard = None;
            guard
        })
    }

    /// The case as it is at this moment, with what ran out already gone.
    fn at(&self, now: Instant) -> MutexGuard<'_, Option<Case>> {
        let mut guard = self.lock();
        if let Some(case) = guard.as_mut() {
            case.sweep(now);
        }
        guard
    }

    /// Waits for the package of `offer`, whose sign-ins go into `profile`, which
    /// was made for it or not.
    pub fn offer(&self, profile: String, made_for_it: bool, offer: Offer, now: Instant) -> String {
        let ticket = uuid::Uuid::new_v4().simple().to_string();
        let mut guard = self.lock();
        // Another code for the same: it is as unused as it was.
        let still = |case: &Case| case.unused && case.profile == profile;
        let unused = made_for_it || guard.as_ref().is_some_and(still);
        *guard = Some(Case {
            ticket: ticket.clone(),
            id: offer.code().id(),
            unused,
            profile,
            made: now,
            stage: Stage::Waiting {
                offer,
                reading: None,
            },
        });
        ticket
    }

    /// The question a program asks before it reads anything.
    pub fn knows(&self, id: &[u8], now: Instant) -> Result<(), Refusal> {
        match self.at(now).as_mut() {
            Some(case) if id == case.id => match &mut case.stage {
                Stage::Waiting { offer, .. } => offer.knows(id, now),
                Stage::Arrived { .. } | Stage::Over(_) => Err(Refusal::CodeOver),
            },
            _ => Err(Refusal::OtherCode),
        }
    }

    /// Lets the package for this code be read, when it waits for one and none is
    /// being read for it already. Asked before anything of the package is kept.
    /// The reading ends with the code, so a new code never waits for a package of
    /// the one before it.
    pub fn admit(&self, id: &[u8], now: Instant) -> Result<Reading, Refusal> {
        self.knows(id, now)?;
        match self.at(now).as_mut() {
            Some(Case {
                id: its,
                stage: Stage::Waiting { reading: at, .. },
                ..
            }) if id == *its && at.as_ref().is_none_or(Waits::is_done) => {
                let (waits, reads) = reading();
                *at = Some(waits);
                Ok(reads)
            }
            _ => Err(Refusal::CodeOver),
        }
    }

    /// Opens the package. Its ticket and profile, when it did.
    pub fn receive(&self, package: &[u8], now: Instant) -> Result<(String, String), Refusal> {
        let id = package_id(package)?;
        let mut guard = self.at(now);
        let Some(case) = guard.as_mut().filter(|case| case.id == id) else {
            return Err(Refusal::OtherCode);
        };
        let Stage::Waiting { offer, .. } = &mut case.stage else {
            return Err(Refusal::CodeOver);
        };
        match offer.open(package, now) {
            Ok(opened) => {
                case.unused = false;
                case.stage = Stage::Arrived {
                    opened,
                    at: now,
                    already: Already::Looking,
                };
                Ok((case.ticket.clone(), case.profile.clone()))
            }
            Err(refusal) => {
                if offer.is_over(now) {
                    case.stage = Stage::Over(Why::WrongPackages);
                }
                Err(refusal)
            }
        }
    }

    /// The sites that arrived, for looking up what the profile has of them.
    pub fn sites(&self, ticket: &str, now: Instant) -> Vec<String> {
        match self.at(now).as_ref() {
            Some(Case {
                ticket: its,
                stage: Stage::Arrived { opened, .. },
                ..
            }) if its == ticket => opened.sites.iter().map(|site| site.site.clone()).collect(),
            _ => Vec::new(),
        }
    }

    pub fn note_already(&self, ticket: &str, found: Already, now: Instant) {
        if let Some(Case {
            ticket: its,
            stage: Stage::Arrived { already, .. },
            ..
        }) = self.at(now).as_mut()
            && its == ticket
        {
            *already = found;
        }
    }

    /// `None` for a ticket that isn't the present one.
    pub fn view(&self, ticket: &str, now: Instant) -> Option<View> {
        let guard = self.at(now);
        let case = guard.as_ref().filter(|case| case.ticket == ticket)?;
        Some(match &case.stage {
            Stage::Waiting { .. } => View::Waiting {
                left: VALID_FOR.saturating_sub(now.saturating_duration_since(case.made)),
            },
            Stage::Arrived {
                opened,
                at,
                already,
            } => View::Arrived {
                left: HOLD.saturating_sub(now.saturating_duration_since(*at)),
                words: opened.words.to_string(),
                sites: opened.sites.iter().map(view_of).collect(),
                already: already.clone(),
            },
            Stage::Over(why) => View::Over(*why),
        })
    }

    /// Hands what arrived to whoever loads it, with the profile it goes into.
    /// From here on the desk has nothing of it, whatever happens next, and
    /// says that loading failed until [`Desk::loaded`].
    pub fn take(&self, ticket: &str, now: Instant) -> Option<(String, Vec<SiteCookies>)> {
        let mut guard = self.at(now);
        let case = guard.as_mut().filter(|case| case.ticket == ticket)?;
        if !matches!(case.stage, Stage::Arrived { .. }) {
            return None;
        }
        match std::mem::replace(&mut case.stage, Stage::Over(Why::Failed)) {
            Stage::Arrived { opened, .. } => Some((case.profile.clone(), opened.sites)),
            Stage::Waiting { .. } | Stage::Over(_) => None,
        }
    }

    pub fn loaded(&self, ticket: &str) {
        if let Some(case) = self.lock().as_mut()
            && case.ticket == ticket
            && matches!(case.stage, Stage::Over(Why::Failed))
        {
            case.stage = Stage::Over(Why::Loaded);
        }
    }

    pub fn cancel(&self, ticket: &str, now: Instant) -> Cancelled {
        let mut guard = self.at(now);
        let Some(case) = guard.as_mut().filter(|case| case.ticket == ticket) else {
            return Cancelled::default();
        };
        let ended = !matches!(case.stage, Stage::Over(_));
        if ended {
            case.stage = Stage::Over(Why::Cancelled);
        }
        Cancelled {
            ended,
            unused_profile: std::mem::take(&mut case.unused).then(|| case.profile.clone()),
        }
    }

    /// Lets go of what ran out.
    pub fn sweep(&self, now: Instant) {
        drop(self.at(now));
    }

    /// The worker ends.
    pub fn wipe(&self) {
        *self.lock() = None;
    }

    /// Neither a key nor a cookie, without letting go of anything for asking.
    #[cfg(test)]
    pub(crate) fn holds_nothing(&self) -> bool {
        matches!(
            self.lock().as_ref().map(|case| &case.stage),
            None | Some(Stage::Over(_))
        )
    }
}

fn view_of(site: &SiteCookies) -> SiteView {
    SiteView {
        site: site.site.clone(),
        cookies: site.cookies.len(),
        left_out: site.left_out.clone(),
        other_hosts: site.other_hosts.iter().cloned().collect(),
    }
}

#[cfg(test)]
mod tests;
