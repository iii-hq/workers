//! `voice::speech::summarize` — a message in a few sentences, before it is read
//! aloud. No sound.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AppState;
use crate::cleanup::{Leave, Tidier, by_a_step};
use crate::language_choice;
use crate::problem::{self, Problem};
use crate::summary::{self, Key, Refused, Said};

pub const ID: &str = "voice::speech::summarize";
pub const DESC: &str = "Say a whole message in a few sentences with the chat model the person chose \
    (voice::choices::set, `summary`), to read it aloud in its place. A model outside the engine gets it only \
    with the person's yes to its provider in `agreed`. It never fails because of the model: then \
    summarized is false, text is what came, and why, error and problem say what happened. Off until it is turned on. \
    The model's provider may charge; the last messages are kept in memory, and cost nothing again.";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct Request {
    /// The whole message, in its own Markdown.
    pub text: String,
    /// BCP-47 language of the message, when it was found: a hint, the message
    /// itself decides.
    #[serde(default)]
    pub language: Option<String>,
    /// Who the person said yes to: the message goes to no other service, and
    /// comes back as it is with `not_agreed` and that service. Absent is nobody,
    /// unlike in `voice::speak`: only a model on the engine's own machine
    /// summarizes then.
    #[serde(default)]
    pub agreed: Option<Vec<String>>,
}

/// Why `text` is the message as it came.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// Summaries are off.
    Off,
    /// It is short enough to be read whole.
    Short,
    /// It is longer than what goes to a model.
    TooLong,
    /// Nobody was chosen to summarize.
    Nobody,
    /// The person said no yes to who would get it.
    NotAgreed,
    /// A step of a pipe asked, or nobody could tell who did.
    StaysOnEngine,
    /// The model took longer than the settings allow.
    TimedOut,
    /// The model answered nothing that can be read.
    Empty,
    /// What it answered is no shorter than the message.
    Longer,
    /// The model, its provider or llm-router failed: `error` says how.
    Failed,
}

/// Who made the summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct By {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Response {
    /// What to read: the summary, else the message as it came.
    pub text: String,
    pub summarized: bool,
    /// `provider::model`, of a summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<By>,
    /// Only while `summarized` is false.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
    /// What went wrong, in a sentence. Nothing went wrong when it is absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The same, for a client to act on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
}

impl Response {
    fn of(said: Said) -> Self {
        let Tidier { id, name, .. } = said.who;
        Self {
            text: said.text,
            summarized: true,
            model: Some(said.model),
            provider: Some(By { id, name }),
            ..Self::default()
        }
    }

    fn as_it_came(text: String, why: Why) -> Self {
        Self {
            text,
            why: Some(why),
            ..Self::default()
        }
    }

    fn refused(text: String, refused: Refused) -> Self {
        let (why, error, problem) = match refused {
            Refused::TimedOut => (
                Why::TimedOut,
                "The model took too long to summarize it.".to_string(),
                None,
            ),
            Refused::Empty => (
                Why::Empty,
                "The model answered nothing to read.".into(),
                None,
            ),
            Refused::Longer => (
                Why::Longer,
                "The model's summary was longer than the message.".into(),
                None,
            ),
            Refused::Failed(error) => {
                let (error, problem) = problem::told(&error);
                let why = match problem.as_ref().map(|it| it.code.as_str()) {
                    Some(problem::NOT_AGREED) => Why::NotAgreed,
                    Some(problem::STAYS_ON_ENGINE) => Why::StaysOnEngine,
                    _ => Why::Failed,
                };
                (why, error, problem)
            }
        };
        Self {
            error: Some(error),
            problem,
            ..Self::as_it_came(text, why)
        }
    }
}

pub async fn handle(state: &AppState, req: Request) -> Result<Response, String> {
    // Asked while the caller is there to be told.
    let step = by_a_step(&state.steps);
    let cfg = state.cfg.read().await.clone();
    let set = &cfg.tts.summary;
    let text = req.text;
    if !set.enabled {
        return Ok(Response::as_it_came(text, Why::Off));
    }
    if set.model.trim().is_empty() {
        return Ok(Response::as_it_came(text, Why::Nobody));
    }
    if text.len() > summary::LONGEST {
        return Ok(Response::as_it_came(text, Why::TooLong));
    }
    if summary::as_it_is(&text) < set.min_chars.max(1) {
        return Ok(Response::as_it_came(text, Why::Short));
    }
    // A tag that is none says nothing, and is no reason to lose the message.
    let language = language_choice::tag(req.language.as_deref()).unwrap_or_default();
    let chosen = language_choice::accent_for(&cfg.tts.accents, language.as_deref());
    let key = Key {
        text,
        instructions: set.instructions.trim().to_string(),
        model: set.model.trim().to_string(),
        language: chosen.or(language),
    };
    let leave = Leave {
        agreed: Some(req.agreed.unwrap_or_default()).into(),
        by_a_step: vec![step],
    };
    let summaries = &state.desk.summaries;
    if let Some(said) = summaries.of(&key) {
        // Only for who could have asked for it.
        return Ok(match leave.lets_have(&said.who).await {
            Ok(()) => Response::of(said),
            Err(no) => Response::refused(key.text, Refused::Failed(no.into())),
        });
    }
    let started = std::time::Instant::now();
    match summary::summarize(&state.iii, set, &key, &leave).await {
        Ok(said) => {
            tracing::info!(
                model = %said.model,
                ms = started.elapsed().as_millis() as u64,
                chars = key.text.chars().count(),
                said_chars = said.text.chars().count(),
                "a message was summarized to be read"
            );
            summaries.keep(key, said.clone());
            Ok(Response::of(said))
        }
        Err(why) => {
            let answer = Response::refused(key.text, why);
            tracing::warn!(
                why = ?answer.why,
                error = answer.error.as_deref().unwrap_or_default(),
                ms = started.elapsed().as_millis() as u64,
                "a message is read as it was written"
            );
            Ok(answer)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::Service;

    #[test]
    fn a_message_that_was_not_summarized_comes_back_whole() {
        let refused = |why| Response::refused("The message.".into(), why);
        for (why, said) in [
            (Refused::TimedOut, Why::TimedOut),
            (Refused::Empty, Why::Empty),
            (Refused::Longer, Why::Longer),
            (Refused::Failed("router::complete: x".into()), Why::Failed),
            (
                Refused::Failed(Problem::message_stays_on_the_engine().into()),
                Why::StaysOnEngine,
            ),
        ] {
            let answer = refused(why);
            assert_eq!(answer.text, "The message.");
            assert_eq!((answer.summarized, answer.why), (false, Some(said)));
            assert!(answer.error.is_some_and(|error| !error.contains('{')));
        }
        let service = Service::of("anthropic");
        let answer = refused(Refused::Failed(
            Problem::not_agreed_to_summarize(service).into(),
        ));
        assert_eq!(answer.why, Some(Why::NotAgreed));
        assert_eq!(answer.problem.unwrap().service.unwrap().id, "anthropic");
    }
}
