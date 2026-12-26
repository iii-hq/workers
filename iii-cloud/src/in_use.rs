//! What is in use, and for whom. The machine has one project in use, the last one `project::use` took: agents, the CLI
//! and everything that names no place go by it. A screen stays on the project its person opened there, whatever is taken
//! up meanwhile on another screen or by an agent (D-226): what the machine leaves is kept in `State::on_screen`, and a
//! call from that screen says its environment (`_screen`), so it finds its own project where the one in use is.

use std::future::Future;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ctx::now;
use crate::error::WorkerError;
use crate::power::Caller;
use crate::store::State;
use crate::types::{Check, Project, PullRequest, VariableRow};

/// The field of a call that says the environment its screen is on.
const FIELD: &str = "_screen";

/// The machine's own, whatever screen asks: they sign it in or out, or say which project is in use.
const OF_THE_MACHINE: &[&str] = &[
    crate::functions::CONNECT_ID,
    crate::functions::DISCONNECT_ID,
    crate::functions::USE_ID,
    crate::functions::RESOLVE_ID,
    crate::functions::CREATE_PROJECT_ID,
    crate::functions::FORGET_ID,
];

/// How many are kept of what the machine left.
const MOST: usize = 8;

/// A project in use, with what goes with it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InUse {
    pub project: Option<Project>,
    pub variables: Vec<VariableRow>,
    pub pr: Option<PullRequest>,
    pub pr_error: Option<WorkerError>,
    pub project_deleted: bool,
    pub environment_deleted: bool,
    pub refreshed_at: Option<String>,
    pub refresh_error: Option<WorkerError>,
    /// When a screen last asked about it, or the machine left it.
    pub seen_at: String,
    /// Kept only while a call has another one in its place: `State::checks` has it.
    #[serde(skip)]
    check: Option<Check>,
}

impl InUse {
    fn environment_id(&self) -> Option<&str> {
        let project = self.project.as_ref()?;
        project.environment.as_ref().map(|e| e.id.as_str())
    }
}

/// Whom what goes on now is for.
#[derive(Clone)]
pub struct Of {
    environment: String,
    /// A screen that is there: with nothing kept of it, nothing is in use, and never what the machine has.
    screen: bool,
}

tokio::task_local! {
    static OF: Option<Of>;
}

fn of_now() -> Option<Of> {
    OF.try_with(Clone::clone).ok().flatten()
}

/// `work`, for whom [`of_a_call`] says.
pub fn on<F: Future>(of: Option<Of>, work: F) -> impl Future<Output = F::Output> + use<F> {
    OF.scope(of, work)
}

/// Work about an environment: with its project in use while a screen is on it, else as the machine has it.
pub fn about<F: Future>(environment: &str, work: F) -> impl Future<Output = F::Output> + use<F> {
    let environment = environment.to_owned();
    let screen = false;
    let of = Of {
        environment,
        screen,
    };
    on(Some(of), work)
}

/// The same place for what goes on in another task.
pub fn carried<F: Future>(work: F) -> impl Future<Output = F::Output> + use<F> {
    on(of_now(), work)
}

/// What is the machine's own, from whatever screen it is asked.
pub fn of_the_machine<T>(work: impl FnOnce() -> T) -> T {
    OF.sync_scope(None, work)
}

/// Whom a call of a function is for: the screen it says it comes from, the hand-off it names, or the machine.
pub fn of_a_call(state: &State, id: &str, caller: &Caller, payload: &Value) -> Option<Of> {
    if OF_THE_MACHINE.contains(&id) {
        return None;
    }
    let text = |key: &str| payload.get(key).and_then(Value::as_str);
    let screen = text(FIELD).filter(|_| !matches!(caller, Caller::Agent(_)));
    if let Some(environment) = screen {
        return Some(Of {
            environment: environment.to_owned(),
            screen: true,
        });
    }
    let named = text("handoff_id")?;
    let mut all = state.handoffs.iter();
    all.find(|h| h.is(named)).map(|h| Of {
        environment: h.environment_id.clone(),
        screen: false,
    })
}

impl State {
    /// `work`, with what is in use for whoever it is for. `writes`: it may change the state.
    pub(crate) fn as_used<T>(&mut self, writes: bool, work: impl FnOnce(&mut State) -> T) -> T {
        let Some(of) = of_now() else {
            return work(self);
        };
        if self.environment_id() == Some(&of.environment) {
            return work(self);
        }
        let mut kept = match self.on_screen.remove(&of.environment) {
            Some(kept) => kept,
            None if of.screen => InUse::default(),
            None => return work(self),
        };
        kept.check = self.newest_check(&of.environment);
        let seen_at = match of.screen {
            true => now(),
            false => std::mem::take(&mut kept.seen_at),
        };
        let machines = self.put_in_use(kept);
        self.aside = Some(Box::new(machines));
        let out = work(self);
        let machines = self.aside.take().map(|machines| *machines);
        let kept = InUse {
            seen_at,
            check: None,
            ..self.put_in_use(machines.unwrap_or_default())
        };
        if let Some(environment) = kept.environment_id().map(str::to_owned) {
            self.on_screen.insert(environment, kept);
        }
        if writes {
            // The call may have made a check of what the machine has in use.
            let of_the_machine = self.environment_id().map(str::to_owned);
            let newest = of_the_machine.and_then(|e| self.newest_check(&e));
            self.check = newest.or_else(|| self.check.take());
        }
        out
    }

    /// What is in use gives its place to `environment`: a screen may still be on it.
    pub(crate) fn leaves_for(&mut self, environment: &str) {
        self.on_screen.remove(environment);
        // A screen's own, taken up again for that screen.
        if self.aside.is_some() || self.environment_id() == Some(environment) {
            return;
        }
        let left = self.put_in_use(InUse::default());
        let had_a_copy = left.project.as_ref().is_some_and(|p| p.workspace.is_some());
        let Some(left_id) = left.environment_id().filter(|_| had_a_copy) else {
            return;
        };
        let left_id = left_id.to_owned();
        let left = InUse {
            seen_at: now(),
            check: None,
            ..left
        };
        self.on_screen.insert(left_id, left);
        while self.on_screen.len() > MOST {
            let oldest = self.on_screen.iter().min_by_key(|(_, kept)| &kept.seen_at);
            let Some(oldest) = oldest.map(|(environment, _)| environment.clone()) else {
                return;
            };
            self.on_screen.remove(&oldest);
        }
    }

    /// Every project somebody has in use: this call's, the machine's and the ones of the screens.
    pub fn projects_in_use(&self) -> impl Iterator<Item = &Project> {
        let others = self.aside.iter().map(|aside| &**aside);
        let others = others.chain(self.on_screen.values());
        let others = others.filter_map(|kept| kept.project.as_ref());
        self.project.iter().chain(others)
    }

    pub(crate) fn projects_in_use_mut(&mut self) -> impl Iterator<Item = &mut Project> {
        let others = self.aside.iter_mut().map(|aside| &mut **aside);
        let others = others.chain(self.on_screen.values_mut());
        let others = others.filter_map(|kept| kept.project.as_mut());
        self.project.iter_mut().chain(others)
    }

    /// The environment that who names no place gets, whatever screen this is for.
    pub(crate) fn environment_of_the_machine(&self) -> Option<&str> {
        match &self.aside {
            Some(machines) => machines.environment_id(),
            None => self.environment_id(),
        }
    }

    fn newest_check(&self, environment: &str) -> Option<Check> {
        let mut all = self.checks.iter();
        all.find(|c| c.environment_id == environment).cloned()
    }

    /// Puts `next` in use, and gives what was.
    fn put_in_use(&mut self, next: InUse) -> InUse {
        use std::mem::replace;
        InUse {
            project: replace(&mut self.project, next.project),
            variables: replace(&mut self.variables, next.variables),
            pr: replace(&mut self.pr, next.pr),
            pr_error: replace(&mut self.pr_error, next.pr_error),
            project_deleted: replace(&mut self.project_deleted, next.project_deleted),
            environment_deleted: replace(&mut self.environment_deleted, next.environment_deleted),
            refreshed_at: replace(&mut self.refreshed_at, next.refreshed_at),
            refresh_error: replace(&mut self.refresh_error, next.refresh_error),
            check: replace(&mut self.check, next.check),
            seen_at: String::new(),
        }
    }
}
