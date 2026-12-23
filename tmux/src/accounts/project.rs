//! The account a folder's project pins (harness-hub D2): the harness keeps
//! the projects, and tmux asks it when Claude Code starts in a window nobody
//! chose an account for. Only then: a pin that changes later never moves a
//! window that is open (D17).

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use serde_json::{Value, json};

use super::GLOBAL;

/// Answers `{account, source, project_id?}` for `{harness, folder}`.
pub const RESOLVE: &str = "harness::accounts::resolve";
/// This worker's harness, as the harness worker names it.
const HARNESS: &str = "claude-code";
/// Codex's account family (harness-hub W8): a Codex window's project pin.
pub const CODEX: &str = "codex";
/// How long the harness gets to answer, the first time and once more.
const WAITS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];

/// The harness was asked and did not say: what `accounts_unavailable` tells.
const SILENT: &str = "The harness didn't say which account this folder's project uses";

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskError {
    /// The engine has no such function: no harness, or one from before the
    /// pins. There is no pin to go by.
    NotListed,
    Failed(String),
}

pub type Answer = Pin<Box<dyn Future<Output = Result<Value, AskError>> + Send>>;
/// Calls [`RESOLVE`] with a payload and a time limit.
pub type Ask = Arc<dyn Fn(Value, Duration) -> Answer + Send + Sync>;

/// A project's pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPin {
    pub account: String,
    pub project_id: String,
}

/// Which account the projects say a folder uses.
#[derive(Clone)]
pub struct Projects {
    ask: Ask,
    waits: [Duration; 2],
}

/// No harness to ask.
impl Default for Projects {
    fn default() -> Self {
        Self::with(Arc::new(|_, _| {
            Box::pin(async { Err(AskError::NotListed) })
        }))
    }
}

#[derive(Deserialize)]
struct Resolved {
    account: String,
    source: String,
    #[serde(default)]
    project_id: Option<String>,
}

impl Projects {
    pub fn with(ask: Ask) -> Self {
        Self { ask, waits: WAITS }
    }

    /// How long the harness gets, first and once more (tests shorten it).
    pub fn waiting(self, waits: [Duration; 2]) -> Self {
        Self { waits, ..self }
    }

    /// The harness on the engine `iii` is connected to.
    pub fn of(iii: IIIClient) -> Self {
        Self::with(asking(iii, RESOLVE))
    }

    /// The pin of the project that holds `folder` (absolute), `None` for
    /// the default account; `Err` when the harness is there and doesn't
    /// say. Asked for as it was given and, when no project has that, by its
    /// real path (a link into a project; `/tmp` on macOS).
    pub async fn pin_of(&self, folder: &str) -> Result<Option<ProjectPin>, String> {
        self.pin_in(HARNESS, folder).await
    }

    /// [`Self::pin_of`] for the accounts of `harness` (a family: `codex`).
    pub async fn pin_in(&self, harness: &str, folder: &str) -> Result<Option<ProjectPin>, String> {
        let found = self.resolve(harness, folder).await?;
        if found.pin.is_some() || found.in_project {
            return Ok(found.pin);
        }
        match tokio::fs::canonicalize(folder).await {
            Ok(real) if real != Path::new(folder) => match real.to_str() {
                Some(real) => Ok(self.resolve(harness, real).await?.pin),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }

    /// One folder's answer. The harness gets two seconds, then five more.
    async fn resolve(&self, harness: &str, folder: &str) -> Result<Found, String> {
        let payload = json!({ "harness": harness, "folder": folder });
        let mut last = String::new();
        for wait in self.waits {
            let answer = tokio::time::timeout(wait, (self.ask)(payload.clone(), wait)).await;
            last = match answer {
                Ok(Ok(value)) => match serde_json::from_value::<Resolved>(value) {
                    Ok(resolved) => return Ok(resolved.found()),
                    Err(error) => format!("an answer of an unknown shape: {error}"),
                },
                Ok(Err(AskError::NotListed)) => return Ok(Found::default()),
                Ok(Err(AskError::Failed(error))) => error,
                Err(_) => "no answer in time".to_string(),
            };
            tracing::debug!(error = %last, "{RESOLVE} did not say");
        }
        Err(last)
    }
}

/// Calls `function_id` on the engine `iii` is connected to: one the engine
/// doesn't list is [`AskError::NotListed`].
pub fn asking(iii: IIIClient, function_id: &'static str) -> Ask {
    Arc::new(move |payload, wait| {
        let iii = iii.clone();
        Box::pin(async move {
            let request = CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(wait.as_millis() as u64),
            };
            iii.call(request).await.map_err(|error| match error {
                Error::Remote { code, .. } if code == "function_not_found" => AskError::NotListed,
                error => AskError::Failed(error.to_string()),
            })
        })
    })
}

/// What the harness said of a folder.
#[derive(Default)]
struct Found {
    pin: Option<ProjectPin>,
    /// A project has it, pinned or not.
    in_project: bool,
}

impl Resolved {
    fn found(self) -> Found {
        let account = self.account.trim();
        let pinned = self.source == "project" && !account.is_empty() && account != GLOBAL;
        Found {
            in_project: self.project_id.is_some(),
            pin: pinned.then(|| ProjectPin {
                account: account.to_string(),
                project_id: self.project_id.unwrap_or_default(),
            }),
        }
    }
}

/// The error of a call that needed [`Projects::pin_of`]'s answer; `kept`
/// says what did not happen.
pub fn unavailable(kept: &str) -> String {
    json!({
        "code": "accounts_unavailable",
        "message": format!("{SILENT}, so {kept}. Try again in a moment."),
        "retry": true,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::time::Instant;

    type Calls = Arc<Mutex<Vec<(Value, Duration)>>>;

    /// Answers with what `answer` makes of the nth question (from 0), and
    /// notes each one.
    fn asked(
        answer: impl Fn(usize) -> Option<Result<Value, AskError>> + Send + Sync + 'static,
    ) -> (Projects, Calls) {
        let calls = Calls::default();
        let noted = calls.clone();
        let projects = Projects::with(Arc::new(move |payload, wait| {
            let mut calls = noted.lock().unwrap();
            let answer = answer(calls.len());
            calls.push((payload, wait));
            Box::pin(async move {
                match answer {
                    Some(answer) => answer,
                    None => std::future::pending().await,
                }
            })
        }));
        (projects, calls)
    }

    fn pinned() -> Value {
        json!({"account": "client", "source": "project", "project_id": "acme-api"})
    }

    fn client() -> Option<ProjectPin> {
        Some(ProjectPin {
            account: "client".into(),
            project_id: "acme-api".into(),
        })
    }

    #[tokio::test(start_paused = true)]
    async fn the_folder_is_asked_for_as_it_is() {
        let (projects, calls) = asked(|_| Some(Ok(pinned())));
        assert_eq!(projects.pin_of("/tmp/acme api").await, Ok(client()));
        assert_eq!(
            *calls.lock().unwrap(),
            [(
                json!({"harness": "claude-code", "folder": "/tmp/acme api"}),
                Duration::from_secs(2)
            )]
        );
    }

    // Prevents: a Codex window that goes by its project's Claude Code pin
    // (harness-hub W8).
    #[tokio::test(start_paused = true)]
    async fn codex_s_pin_is_asked_for_as_codex_s() {
        let (projects, calls) = asked(|_| Some(Ok(pinned())));
        assert_eq!(projects.pin_in(CODEX, "/w").await, Ok(client()));
        assert_eq!(
            calls.lock().unwrap()[0].0,
            json!({"harness": "codex", "folder": "/w"})
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_harness_gets_two_seconds_then_five() {
        let (projects, calls) = asked(|_| None);
        let began = Instant::now();
        assert!(projects.pin_of("/w").await.is_err());
        assert_eq!(began.elapsed().as_secs(), 7);
        let waits: Vec<_> = calls.lock().unwrap().iter().map(|call| call.1).collect();
        assert_eq!(waits, WAITS);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_once_is_not_unavailable() {
        for first in [None, Some(Err(AskError::Failed("busy".into())))] {
            let (projects, calls) = asked(move |nth| match nth {
                0 => first.clone(),
                _ => Some(Ok(pinned())),
            });
            assert_eq!(projects.pin_of("/w").await, Ok(client()));
            assert_eq!(calls.lock().unwrap().len(), 2);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn no_harness_is_no_pin_and_is_not_asked_again() {
        let (projects, calls) = asked(|_| Some(Err(AskError::NotListed)));
        assert_eq!(projects.pin_of("/w").await, Ok(None));
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(Projects::default().pin_of("/w").await, Ok(None));
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_project_pins() {
        for (answer, pin) in [
            (json!({"account": "global", "source": "default"}), None),
            // In a project that pins nothing.
            (
                json!({"account": "global", "source": "default", "project_id": "acme-api"}),
                None,
            ),
            (
                json!({"account": "global", "source": "project", "project_id": "acme-api"}),
                None,
            ),
            (pinned(), client()),
        ] {
            let (projects, _) = asked(move |_| Some(Ok(answer.clone())));
            assert_eq!(projects.pin_of("/w").await, Ok(pin));
        }
        let (projects, calls) = asked(|_| Some(Ok(json!({"id": "client"}))));
        assert!(projects.pin_of("/w").await.is_err(), "an unknown shape");
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_link_is_asked_for_by_its_real_path_too() {
        let dir =
            std::env::temp_dir().join(format!("tmux-project-{}", uuid::Uuid::new_v4().simple()));
        let (real, link) = (dir.join("acme"), dir.join("link"));
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let real = std::fs::canonicalize(&real).unwrap();
        let (real, link) = (real.to_str().unwrap(), link.to_str().unwrap());
        let folders = |calls: &Calls| -> Vec<String> {
            let calls = calls.lock().unwrap();
            let folder = |call: &(Value, Duration)| call.0["folder"].as_str().unwrap().to_string();
            calls.iter().map(folder).collect()
        };
        let nobody = || Some(Ok(json!({"account": "global", "source": "default"})));
        let (projects, calls) = asked(move |nth| match nth {
            0 => nobody(),
            _ => Some(Ok(pinned())),
        });
        assert_eq!(projects.pin_of(link).await, Ok(client()));
        assert_eq!(folders(&calls), [link, real]);
        // Once more only: not for a folder that is no link, nor when a
        // project has the link, pinned or not.
        let (projects, calls) = asked(move |_| nobody());
        assert_eq!(projects.pin_of(real).await, Ok(None));
        assert_eq!(folders(&calls), [real]);
        let (projects, calls) = asked(|_| {
            Some(Ok(
                json!({"account": "global", "source": "default", "project_id": "acme-web"}),
            ))
        });
        assert_eq!(projects.pin_of(link).await, Ok(None));
        assert_eq!(folders(&calls), [link]);
        // No answer to the second is no answer.
        let (projects, _) = asked(move |nth| match nth {
            0 => nobody(),
            _ => Some(Err(AskError::Failed("busy".into()))),
        });
        assert!(projects.pin_of(link).await.is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_error_is_one_json_object() {
        let error: Value = serde_json::from_str(&unavailable("no window was opened")).unwrap();
        assert_eq!(error["code"], "accounts_unavailable");
        assert_eq!(error["retry"], true);
        assert_eq!(
            error["message"],
            "The harness didn't say which account this folder's project uses, so no window was opened. Try again in a moment."
        );
    }
}
