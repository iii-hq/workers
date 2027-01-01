//! A call to a page: whose it is, whether it may act there now, and what its
//! agent is told of the person who uses the page too (`crate::holder`). Every
//! function that acts in a page or reads it is registered with `on_page`, and
//! answers as it always did when there is nothing to tell.

use std::sync::{Arc, Mutex, OnceLock};

use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::Schema;
use serde::de::{DeserializeOwned, Error as _};
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use super::elements::ElementsOutput;
use super::handler_err;
use super::run::{RunOutput, RunStatus};
use crate::caller::Caller;
use crate::field::By;
use crate::field::ask::AskKind;
use crate::holder::{Deed, Held, Who, words};
use crate::session::holds::Leave;
use crate::session::steps::{Act, UnderWay};
use crate::session::{Sessions, Tab};
use crate::steps::Doing;

/// What a function does with a page, and what a person did there who called it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Does {
    /// An act: not an agent's while a person has the page.
    Acts(Deed),
    /// A look at the page, which an agent may always have.
    Looks,
    /// The same of what the browser has for the page, and is not seen there.
    Reads,
    /// An act in every page there is.
    ActsInAll,
}

pub(super) const ACTS: Does = Does::Acts(Deed::Other);
pub(super) const GOES: Does = Does::Acts(Deed::Went);
/// A screen fits the page to itself.
pub(super) const RESIZES: Does = Does::Acts(Deed::Automatic);
pub(super) const ALL: Does = Does::ActsInAll;
pub(super) const TYPES: Does = Does::Acts(Deed::Typed);
pub(super) const LOOKS: Does = Does::Looks;
pub(super) const READS: Does = Does::Reads;

/// The input of a function on a page, and what says who calls. `by` is for the
/// worker's own screens: the schemas, which agents read, are silent about it.
pub(super) struct Call<T> {
    tab: String,
    profile: Option<String>,
    person: bool,
    input: T,
}

impl<T> Call<T> {
    /// Who calls. Read it in the handler's own task.
    pub fn caller(&self, conversation: impl FnOnce(&T) -> Option<&str>) -> Caller {
        Caller::of_call(self.person, conversation(&self.input))
    }

    /// Whether a person calls, and with what.
    pub fn open(self) -> (bool, T) {
        (self.caller(|_| None).person, self.input)
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Call<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let mut input = Value::deserialize(from)?;
        let by = input.as_object_mut().and_then(|input| input.remove("by"));
        let tab = input.get("session_id").and_then(Value::as_str);
        Ok(Self {
            tab: tab.unwrap_or_default().to_string(),
            profile: input
                .get("profile")
                .and_then(Value::as_str)
                .map(str::to_string),
            person: by.is_some_and(|by| by == "person"),
            input: serde_json::from_value(input).map_err(D::Error::custom)?,
        })
    }
}

impl<T: JsonSchema> JsonSchema for Call<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

/// What a function on a page answers.
pub trait Answer: Serialize + JsonSchema + Send + Sized + 'static {
    /// Whether it has a `held`, for the schemas.
    const SAYS_NO: bool = true;

    /// Whether what was called for was done.
    fn is_done(&self) -> bool {
        true
    }

    /// How it says that nothing was done, as a person has the page. None: it has
    /// no `ok` for that, and fails with the words.
    fn held(_tab: Option<&Tab>, _words: &str) -> Option<Told<Self>> {
        None
    }

    /// Words for an agent, where one reads them that is given this answer in
    /// another form than JSON.
    fn hears(&mut self, _words: &str) {}
}

/// An answer, with what its agent has to know of a person.
pub struct Told<T> {
    answer: T,
    held: bool,
    person_acted: bool,
    detail: Option<String>,
}

impl<T> Told<T> {
    fn plain(answer: T) -> Self {
        Self {
            answer,
            held: false,
            person_acted: false,
            detail: None,
        }
    }

    pub fn held(answer: T, detail: Option<&str>) -> Self {
        Self {
            answer,
            held: true,
            person_acted: false,
            detail: detail.map(str::to_string),
        }
    }
}

/// `words` after what is said already.
fn after(said: &str, words: &str) -> String {
    let said = said.trim_end();
    match said.chars().next_back() {
        None => words.to_string(),
        Some('.' | '!' | '?') => format!("{said} {words}"),
        Some(_) => format!("{said}. {words}"),
    }
}

impl<T: Serialize> Serialize for Told<T> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        if !self.held && self.detail.is_none() {
            return self.answer.serialize(to);
        }
        let mut answer = serde_json::to_value(&self.answer).map_err(S::Error::custom)?;
        if let Some(answer) = answer.as_object_mut() {
            for (key, is) in [("held", self.held), ("person_acted", self.person_acted)] {
                if is {
                    answer.insert(key.to_string(), json!(true));
                }
            }
            if let Some(words) = &self.detail {
                let said = answer.get("detail").and_then(Value::as_str);
                let words = after(said.unwrap_or_default(), words);
                answer.insert("detail".to_string(), json!(words));
            }
        }
        answer.serialize(to)
    }
}

/// What `Told` adds, for the schemas.
#[derive(JsonSchema)]
#[allow(dead_code)]
struct Also {
    /// A person has this page, and nothing more was done: `detail` (`reason` in
    /// `browser::run`) says how to go on.
    held: Option<bool>,
    /// The person who watches used this page too since your last call: see
    /// `detail`.
    person_acted: Option<bool>,
    /// What you have to know of the person who uses this page too.
    detail: Option<String>,
}

impl<T: Answer> JsonSchema for Told<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let also = Also::json_schema(generator).into_object().object;
        let mut schema = T::json_schema(generator).into_object();
        let object = schema.object();
        let has = |key: &str| T::SAYS_NO || key != "held";
        let also = also.into_iter().flat_map(|also| also.properties);
        for (key, also) in also.filter(|(key, _)| has(key)) {
            object.properties.entry(key).or_insert(also);
        }
        schema.into()
    }
}

tokio::task_local! {
    static TURN: Arc<Turn>;
}

/// The call that is under way.
struct Turn {
    sessions: Arc<Sessions>,
    tab: String,
    profile: Option<String>,
    who: Who,
    does: Does,
    person: bool,
    /// Of an agent's act.
    leave: OnceLock<Leave>,
    /// Why it went no further, for the agent that reads it.
    stopped: OnceLock<String>,
    /// What the agent does with it now.
    step: Mutex<Option<UnderWay>>,
}

impl Turn {
    /// Whether a person took the page since the call came.
    async fn is_stopped(&self) -> bool {
        if self.leave.get().is_none_or(Leave::is_good) {
            return false;
        }
        let words = match (self.does, self.sessions.held(&self.tab)) {
            (Does::ActsInAll, _) if self.sessions.any_held_in(self.profile.as_deref()) => {
                words::HELD_FOR_ALL.to_string()
            }
            (Does::ActsInAll, _) => words::CAME_FOR_ALL.to_string(),
            (_, Some(held)) => self.refusal(&held).await,
            (_, None) => words::CAME.to_string(),
        };
        let _ = self.stopped.set(words);
        true
    }

    /// The one before is over.
    fn begins(&self, doing: Doing) -> Option<Act> {
        if self.person {
            return None;
        }
        let tab = self.sessions.tab(&self.tab)?;
        let step = self.sessions.agent_does(&tab, doing, &self.who);
        let act = step.act();
        *self.step.lock().unwrap_or_else(|p| p.into_inner()) = Some(step);
        Some(act)
    }

    fn ends(&self, ok: bool) {
        let step = self.step.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(step) = step {
            step.is_over(ok);
        }
    }

    async fn refusal(&self, held: &Held) -> String {
        self.sessions.refusal(&self.tab, held, &self.who).await
    }

    fn refuse<T: Answer>(&self, words: &str) -> Result<Told<T>, Error> {
        tracing::info!(session_id = %self.tab, "an agent's act was not done: a person has the page");
        T::held(self.sessions.tab(&self.tab).as_deref(), words).ok_or_else(|| handler_err(words))
    }
}

/// For an act that had to wait before it could begin: an agent's that a person
/// came before is not done any more. A person who gives the page back must not
/// find it done then.
pub(super) async fn may_still_act() -> Result<(), Error> {
    let turn = TURN.try_with(Arc::clone).ok();
    match turn {
        Some(turn) if turn.is_stopped().await => {
            Err(handler_err(turn.stopped.get().cloned().unwrap_or_default()))
        }
        _ => Ok(()),
    }
}

/// The answer of an act that waited in a line of its own, and was left out there
/// when a person came before it.
pub(super) async fn in_its_turn<T>(done: Result<T, String>) -> Result<T, Error> {
    match done {
        Ok(done) => Ok(done),
        Err(error) => {
            may_still_act().await?;
            Err(handler_err(error))
        }
    }
}

/// The agent whose call is under way does this from now on, for whoever watches:
/// until `ends`, or the end of the call. None: a person does it.
pub(super) fn begins(doing: Doing) -> Option<Act> {
    TURN.try_with(|turn| turn.begins(doing)).ok().flatten()
}

pub(super) fn ends(ok: bool) {
    let _ = TURN.try_with(|turn| turn.ends(ok));
}

/// Nothing is done, for a reason that only the function knows.
pub(super) fn stop<T>(words: String) -> Result<T, Error> {
    let _ = TURN.try_with(|turn| turn.stopped.set(words.clone()));
    Err(handler_err(words))
}

pub(super) fn profile_to_clear() -> String {
    TURN.with(|turn| turn.profile.clone().expect("profile to clear"))
}

/// Whether a person makes the call that is under way.
pub(super) fn is_by_person() -> bool {
    TURN.try_with(|turn| turn.person).unwrap_or_default()
}

/// The leave of the agent that makes the call that is under way. None: a person.
pub(super) fn leave() -> Option<Leave> {
    TURN.try_with(|turn| turn.leave.get().cloned())
        .unwrap_or_default()
}

pub(super) fn by() -> By {
    match is_by_person() {
        true => By::Person,
        false => By::Agent,
    }
}

/// What a person did with the call that is under way, once that is known.
pub(super) fn person_did(deed: Deed) {
    let _ = TURN.try_with(|turn| {
        if turn.person {
            turn.sessions.person_did(&turn.tab, deed);
        }
    });
}

/// A function on a page: `run`, for whoever may.
pub(super) fn on_page<I, O, F, R>(sessions: &Arc<Sessions>, does: Does, run: F) -> RegisterFunction
where
    I: DeserializeOwned + JsonSchema + Send + 'static,
    O: Answer,
    F: Fn(I) -> R + Send + Sync + 'static,
    R: Future<Output = Result<O, Error>> + Send + 'static,
{
    let (sessions, run) = (sessions.clone(), Arc::new(run));
    RegisterFunction::new_async(move |call: Call<I>| {
        let (sessions, run) = (sessions.clone(), run.clone());
        async move {
            let caller = Caller::of_call(call.person, None);
            let by = crate::person::Asking::now();
            let (tab, profile) = if does == ALL {
                let wanted = call.profile.as_deref();
                let profile = super::profiles::to_clear(&sessions, &by, wanted).await?;
                (String::new(), Some(profile.id))
            } else {
                super::guard_closed(&sessions, &by, &call.tab).await?;
                (call.tab, None)
            };
            let turn = Arc::new(Turn {
                profile,
                who: sessions.agent_of(&caller, &tab),
                sessions,
                tab,
                does,
                person: caller.person,
                leave: OnceLock::new(),
                stopped: OnceLock::new(),
                step: Mutex::default(),
            });
            let run = |input| TURN.scope(turn.clone(), run(input));
            let answer = if turn.person {
                if let Does::Acts(deed) = does {
                    turn.sessions.person_did(&turn.tab, deed);
                }
                run(call.input).await.map(Told::plain)
            } else {
                for_agent(&turn, run(call.input)).await
            };
            if let Some(profile) = &turn.profile {
                super::profiles::to_clear(&turn.sessions, &by, Some(profile)).await?;
            } else {
                super::guard_closed(&turn.sessions, &by, &turn.tab).await?;
            }
            answer
        }
    })
}

async fn for_agent<O: Answer>(
    turn: &Turn,
    run: impl Future<Output = Result<O, Error>>,
) -> Result<Told<O>, Error> {
    let (sessions, tab, who) = (&turn.sessions, turn.tab.as_str(), &turn.who);
    let act = match turn.does {
        Does::Acts(_) => match sessions.agent_acts(tab, who) {
            Ok(None) => None,
            Ok(Some((act, leave))) => {
                let _ = turn.leave.set(leave);
                Some(act)
            }
            Err(held) => return turn.refuse(&turn.refusal(&held).await),
        },
        Does::ActsInAll => {
            let profile = turn.profile.as_deref().expect("profile to clear");
            let Some(leave) = sessions.agent_acts_in_profile(profile) else {
                return turn.refuse(words::HELD_FOR_ALL);
            };
            let _ = turn.leave.set(leave);
            None
        }
        Does::Looks | Does::Reads => {
            sessions.agent_looks(tab, who);
            None
        }
    };
    if turn.does == Does::Looks {
        turn.begins(Doing::Look);
    }
    let answer = run.await;
    turn.ends(answer.as_ref().is_ok_and(Answer::is_done));
    drop(act);
    if let Some(words) = turn.stopped.get() {
        return match answer {
            // It did a part of it, and says so itself.
            Ok(answer) => Ok(Told::held(answer, None)),
            Err(_) => turn.refuse(words),
        };
    }
    let (person_acted, words) = sessions.news(tab, who);
    match (answer, words) {
        (Ok(answer), None) => Ok(Told::plain(answer)),
        (Ok(mut answer), Some(words)) => {
            answer.hears(&words);
            Ok(Told {
                answer,
                held: false,
                person_acted,
                detail: Some(words),
            })
        }
        (Err(Error::Handler(error)), Some(words)) => Err(handler_err(after(&error, &words))),
        (Err(error), _) => Err(error),
    }
}

/// Those that say `ok: false` when nothing was done.
macro_rules! say_no {
    ($($answer:ty),* $(,)?) => {
        $(impl Answer for $answer {
            fn is_done(&self) -> bool {
                self.ok
            }

            fn held(_: Option<&Tab>, words: &str) -> Option<Told<Self>> {
                Some(Told::held(Self::default(), Some(words)))
            }
        })*
    };
}

/// Those that have no `ok`.
macro_rules! fail {
    ($($answer:ty),* $(,)?) => {
        $(impl Answer for $answer {
            const SAYS_NO: bool = false;
        })*
    };
}

impl Answer for super::navigate::NavigateOutput {
    fn is_done(&self) -> bool {
        // A person may have to say first whether to leave the page of now.
        let mut leaves = self
            .asked
            .iter()
            .filter(|asked| asked.kind == AskKind::Leave);
        let leave = leaves.next_back().map(|asked| asked.answered.as_ref());
        self.ok && leave.is_none_or(|answer| answer.is_some_and(|answer| answer.ok))
    }

    fn held(tab: Option<&Tab>, words: &str) -> Option<Told<Self>> {
        let answer = Self {
            url: tab.map(Tab::url).unwrap_or_default(),
            ..Self::default()
        };
        Some(Told::held(answer, Some(words)))
    }
}

say_no!(
    super::act::ActOutput,
    super::evaluate::EvaluateOutput,
    super::execute::ExecuteOutput,
    super::find_in_page::FindOutput,
    super::zoom::ZoomOutput,
    super::upload::UploadOutput,
    super::downloads::DownloadRemoveOutput,
    super::resize::ResizeOutput,
    super::cookies::CookiesSetOutput,
    super::cookies::CookiesClearOutput,
    super::clear_data::ClearDataOutput,
    super::clear_data::ClearBrowserDataOutput,
    super::ask::AskAnswerOutput,
);

impl Answer for super::history::HistoryOutput {
    fn is_done(&self) -> bool {
        self.ok && self.moved
    }

    fn held(tab: Option<&Tab>, words: &str) -> Option<Told<Self>> {
        let answer = Self {
            url: tab.map(Tab::url).unwrap_or_default(),
            ..Self::default()
        };
        Some(Told::held(answer, Some(words)))
    }
}

impl Answer for super::sessions::StopOutput {
    fn held(_: Option<&Tab>, words: &str) -> Option<Told<Self>> {
        let answer = Self {
            ok: false,
            was_running: true,
        };
        Some(Told::held(answer, Some(words)))
    }
}

impl Answer for RunOutput {
    fn held(tab: Option<&Tab>, words: &str) -> Option<Told<Self>> {
        let page = ElementsOutput {
            url: tab.map(Tab::url).unwrap_or_default(),
            ..ElementsOutput::default()
        };
        let answer = Self {
            status: RunStatus::Held,
            reason: Some(words.to_string()),
            steps: Vec::new(),
            needs_text: None,
            page,
            judge_requests: 0,
            elapsed_ms: 0,
        };
        Some(Told::held(answer, None))
    }
}

impl Answer for super::screenshot::ScreenshotOutput {
    const SAYS_NO: bool = false;

    fn hears(&mut self, words: &str) {
        self.content.push(super::screenshot::ContentBlock {
            r#type: "text".to_string(),
            mime: None,
            data: None,
            text: Some(words.to_string()),
        });
    }
}

fail!(
    super::snapshot::SnapshotOutput,
    ElementsOutput,
    super::console::ConsoleReadOutput,
    super::network::NetworkReadOutput,
    super::dom::DomReadOutput,
    super::styles::StylesReadOutput,
    super::styles::StylesWriteOutput,
    super::cookies::CookiesListOutput,
    super::pdf::PdfOutput,
    crate::field::FieldEvent,
    crate::field::ask::AskEvent,
);
