//! `voice::cleanup` — the clean-up of a dictation, for a text an app already
//! has.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AppState;
use crate::cleanup::{Leave, Vocabulary, by_a_step, polish_using, too_long};
use crate::config::WorkerConfig;
use crate::problem::Problem;
use crate::rewrite::{FEW_WORDS, compared_words, words};

pub const ID: &str = "voice::cleanup";
pub const DESC: &str = "Clean up a dictated text that an app already has, as voice::dictation::stop \
                        does with its own: the configured language model fixes grammar, punctuation, \
                        misheard words, fillers and self-corrections, and a reply that says \
                        something else is refused. text is always usable: the clean one, or the one \
                        that was sent when stt.cleanup is off, the text has under four words or the \
                        model fails (cleanup_error says why). The text of a step of a pipe goes to no \
                        model outside the engine.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Request {
    /// The text as the recognizer wrote it. Over 5952 characters or 3000 words
    /// it comes back as it is, with a cleanup_error: send it in parts.
    pub text: String,
    /// Names and terms the speaker may have said (people, files, issue
    /// numbers), so that the clean-up writes them right. At most 40 of at
    /// most 80 characters are used. They go to the clean-up's model with the
    /// text; without a clean-up they are not used.
    #[serde(default)]
    pub hints: Vec<String>,
    /// Who the person said yes to for the text: the id of the chat provider
    /// that cleans it up, as `cleanup.provider` of voice::choices::list has it.
    /// Another one gets nothing: the text stays as it was sent, and
    /// cleanup_problem says why. A model on the engine needs none. Absent,
    /// nothing is refused.
    #[serde(default)]
    pub agreed: Option<Vec<String>>,
    /// Clean this text up, or do not, whatever stt.cleanup says.
    #[serde(default)]
    pub cleanup: Option<bool>,
}

/// What came of a clean-up. voice::dictation::stop answers the same fields.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Response {
    pub text: String,
    /// The text that was sent; absent when the clean-up did not run or did not
    /// change anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    /// The `provider::model` that cleaned the text up, when one did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_model: Option<String>,
    /// Why the clean-up did not run, when it was wanted; the text is the one
    /// that was sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
    /// What a person can do about it: with the code `not_agreed`, say yes to
    /// the `service` that would clean the text up. With `stays_on_engine`,
    /// nothing: a step sent the text, and no yes changes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_problem: Option<Problem>,
}

impl Response {
    pub(super) fn as_it_was(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

pub async fn handle(state: &AppState, req: Request) -> Result<Response, String> {
    let cfg = state.cfg.read().await.clone();
    if !req.cleanup.unwrap_or(cfg.stt.cleanup.enabled) {
        return Ok(Response::as_it_was(req.text));
    }
    // A dictation is as long as it is. This one can be sent in parts.
    if let Some(error) = too_long(&req.text) {
        return Ok(Response {
            cleanup_error: Some(error),
            ..Response::as_it_was(req.text)
        });
    }
    let leave = Leave {
        agreed: req.agreed.into(),
        ..Leave::default()
    };
    Ok(tidied(state, &cfg, req.text, &req.hints, leave, None).await)
}

/// Only a dictation supplies a session id and a language for the person's
/// vocabulary. An app calling voice::cleanup supplies its own hints alone.
pub(super) async fn tidied(
    state: &AppState,
    cfg: &WorkerConfig,
    text: String,
    hints: &[String],
    mut leave: Leave,
    dictation: Option<(&str, Option<&str>)>,
) -> Response {
    let mut done = Response::as_it_was(text);
    // A few words are written as they were heard: a model has too little to go
    // by, and one word more or less is another sentence. Few as they were written
    // ("$1.50"), or as they would be compared ("9:00 10:00").
    if words(&done.text)
        .len()
        .min(compared_words(&done.text).len())
        < FEW_WORDS
    {
        return done;
    }
    let (session_id, vocabulary) = match dictation {
        Some((id, language)) => (
            Some(tracing::field::display(id)),
            Vocabulary::Dictation { language },
        ),
        None => (None, Vocabulary::Given(&[])),
    };
    let hints = crate::cleanup::hints(hints);
    leave.by_a_step.push(by_a_step(&state.steps));
    let started = std::time::Instant::now();
    let polished = polish_using(&state.iii, cfg, &done.text, &hints, vocabulary, &leave);
    match polished.await {
        Ok(polished) => {
            tracing::info!(
                session_id,
                model = %polished.model,
                ms = started.elapsed().as_millis() as u64,
                raw_chars = done.text.len(),
                chars = polished.text.len(),
                "dictation cleaned up"
            );
            if polished.text != done.text {
                done.raw_text = Some(std::mem::replace(&mut done.text, polished.text));
            }
            done.cleanup_model = Some(polished.model);
        }
        Err(error) => {
            let (error, problem) = crate::problem::told(&error);
            tracing::warn!(
                session_id,
                ms = started.elapsed().as_millis() as u64,
                %error,
                "dictation clean-up skipped; keeping the recognizer's text"
            );
            done.cleanup_error = Some(error);
            done.cleanup_problem = problem;
        }
    }
    done
}
