//! What stands in the way, as an object an app acts on.
//!
//! An error a function answers is one JSON object: a client reads `code`,
//! shows `message` and draws `ways_out` as buttons; an agent reads the
//! sentence. Events carry the same object. A service's own words are never in
//! it: they may repeat what was sent, or a part of the key.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::compose::Standing;

/// The two things a person chooses.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Who writes what is said.
    Listening,
    /// Who reads aloud.
    Reading,
}

/// What Voice does, one switch each (`parts` of the configuration).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Dictation,
    ReadAloud,
    VoiceChat,
}

/// What a person can do about it, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WayOut {
    /// Type the key, in the provider's own screen.
    Key,
    /// The service's own site.
    Account,
    /// Add the worker, from the store.
    Install,
    /// Pick another voice.
    Voice,
    /// Download the model.
    Download,
    /// The same call again.
    Again,
    /// The choice of who listens or reads.
    Choose,
    /// Ask the person, then the same call with the service in `agreed`.
    Agree,
}

/// A service, as a person knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Service {
    /// What `agreed` takes: the provider's, or `address:<host>`.
    pub id: String,
    pub name: String,
    /// The page of the service that `account` opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Service {
    /// The provider `id` of llm-router. A name the router knows is better.
    pub fn of(id: &str) -> Self {
        let known = known(id);
        Self {
            id: id.to_string(),
            name: known.map_or(id, |known| known.name).to_string(),
            url: known.and_then(|known| known.account).map(str::to_string),
        }
    }
}

/// What this worker knows of a provider by itself.
pub fn known(id: &str) -> Option<&'static SpeechProvider> {
    SPEECH_PROVIDERS.iter().find(|known| known.id == id)
}

/// A speech provider this worker can name before it is installed. The list of
/// those there are comes from the engine and from the worker registry; this
/// one stands in for the registry without a network, and spells names.
pub struct SpeechProvider {
    pub id: &'static str,
    pub name: &'static str,
    /// Its worker, in the store.
    pub worker: &'static str,
    /// The name its key is kept by.
    pub key: &'static str,
    /// Where the person sees the account and its keys.
    pub account: Option<&'static str>,
    /// What a key needs switched on there, for all that Voice does with it.
    /// `provider-elevenlabs` tells of the same (`src/check.rs`), but it is
    /// asked for a key it already has, and these are read before it is added.
    pub allow: &'static [&'static str],
}

pub const SPEECH_PROVIDERS: [SpeechProvider; 2] = [
    SpeechProvider {
        id: "elevenlabs",
        name: "ElevenLabs",
        worker: "provider-elevenlabs",
        key: "ELEVENLABS_API_KEY",
        account: Some("https://elevenlabs.io/app/developers/api-keys"),
        allow: &[
            "Text to Speech",
            "Speech to Text",
            "Voices",
            "Models",
            "User",
        ],
    },
    SpeechProvider {
        id: "sarvam",
        name: "Sarvam AI",
        worker: "provider-sarvam",
        key: "SARVAM_API_KEY",
        account: None,
        allow: &[],
    },
];

/// A model to install, as a refusal names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelOffer {
    pub id: String,
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    /// Stable; what a client branches on.
    pub code: String,
    /// One sentence for the person.
    pub message: String,
    #[serde(default, rename = "for", skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<Service>,
    /// The language that cannot be written or read.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    /// The model a download would bring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelOffer>,
    /// The whole download, with what comes along with the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ways_out: Vec<WayOut>,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&serde_json::to_string(self).unwrap_or_else(|_| self.message.clone()))
    }
}

impl From<Problem> for String {
    fn from(problem: Problem) -> Self {
        problem.to_string()
    }
}

pub(crate) const NOT_AGREED: &str = "not_agreed";
pub(crate) const STAYS_ON_ENGINE: &str = "stays_on_engine";

/// Why a service did not do it, whatever its protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    WorkerMissing,
    KeyMissing,
    KeyRefused,
    /// It signs in, and may not do this one thing.
    KeyPermission,
    /// The key is fine: the account may not have this, or this voice.
    PlanDenied,
    CreditsOver,
    RateLimited,
    Offline,
    VoiceGone,
    Failed,
}

impl Problem {
    pub fn new(code: &str, message: impl Into<String>, ways_out: &[WayOut]) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            side: None,
            service: None,
            language: String::new(),
            model: None,
            size_bytes: None,
            ways_out: ways_out.to_vec(),
        }
    }

    /// The side that is off does nothing, and says so.
    pub fn off(side: Side) -> Self {
        let (code, message) = match side {
            Side::Listening => (
                "listening_off",
                "Listening is off. Choose who writes what you say to turn it on.",
            ),
            Side::Reading => (
                "reading_off",
                "Reading aloud is off. Choose who reads to turn it on.",
            ),
        };
        Self {
            side: Some(side),
            ..Self::new(code, message, &[WayOut::Choose])
        }
    }

    /// The whole part is switched off, whoever would do it.
    pub fn switched_off(part: Part) -> Self {
        let (code, name) = match part {
            Part::Dictation => ("dictation_switched_off", "Dictation"),
            Part::ReadAloud => ("read_aloud_switched_off", "Reading aloud"),
            Part::VoiceChat => ("voice_chat_switched_off", "Voice chat"),
        };
        let message = format!("{name} is switched off. The switch is on Voice, under Setup.");
        Self::new(code, message, &[WayOut::Choose])
    }

    /// Somebody the person did not say yes to would get the sound or the text.
    pub fn not_agreed(side: Side, service: Service) -> Self {
        let name = &service.name;
        let message = match side {
            Side::Listening => format!("{name} listens now, and you have not said yes to it yet."),
            Side::Reading => {
                format!("{name} reads aloud now, and you have not said yes to it yet.")
            }
        };
        Self {
            side: Some(side),
            service: Some(service),
            ..Self::new(NOT_AGREED, message, &[WayOut::Agree, WayOut::Choose])
        }
    }

    /// The same for who tidies a dictation: the words are there, as they were
    /// said.
    pub fn not_agreed_to_tidy(service: Service) -> Self {
        let message = format!(
            "These are your words as you said them: you have not said yes to {} yet, which would tidy them.",
            service.name
        );
        Self {
            service: Some(service),
            ..Self::new(NOT_AGREED, message, &[WayOut::Agree])
        }
    }

    /// The text of a dictation that a step opened, ended or sent, or somebody
    /// who can't be told from one. A yes was to the pipe, so there is none to ask
    /// for.
    pub fn stays_on_the_engine() -> Self {
        Self::new(
            STAYS_ON_ENGINE,
            "These are your words as you said them: a step of a pipe had a part in this dictation, \
             or Voice could not tell who did, so its text goes to no service to be tidied.",
            &[],
        )
    }

    /// The same for who summarizes a message before it is read.
    pub fn not_agreed_to_summarize(service: Service) -> Self {
        let message = format!(
            "This is the message as it was written: you have not said yes to {} yet, which would summarize it.",
            service.name
        );
        Self {
            service: Some(service),
            ..Self::new(NOT_AGREED, message, &[WayOut::Agree])
        }
    }

    /// A message that a step wants summarized: [`Self::stays_on_the_engine`].
    pub fn message_stays_on_the_engine() -> Self {
        Self::new(
            STAYS_ON_ENGINE,
            "This is the message as it was written: a step of a pipe asked for its summary, or Voice \
             could not tell who did, so it goes to no service.",
            &[],
        )
    }

    /// The settings leave a side to a service, and name none that is there.
    pub fn nobody(side: Side) -> Self {
        let message = match side {
            Side::Listening => "Nobody writes what you say on this engine. Choose who does.",
            Side::Reading => "Nobody reads aloud on this engine. Choose who does.",
        };
        Self {
            message: message.into(),
            ..Self::off(side)
        }
    }

    /// The worker of `service`, or without one llm-router, is not on the engine
    /// now. `None`: nobody can tell what became of it.
    pub fn not_here(side: Side, service: Option<Service>, standing: Option<Standing>) -> Self {
        use WayOut::{Again, Choose, Install};
        let problem = match (&service, standing) {
            (Some(service), Some(Standing::NeverAdded)) => {
                return Self::service(side, service.clone(), Fault::WorkerMissing);
            }
            (None, Some(Standing::NeverAdded)) => Self::new(
                "worker_missing",
                "Voice reaches services through the llm-router worker, which is not on this engine.",
                &[Install, Choose],
            ),
            (who, standing) => {
                let name = who.as_ref().map_or("llm-router", |it| &it.name);
                let away = format!("{name} is not answering on this engine now.");
                let (message, ways_out): (_, &[WayOut]) = match standing {
                    // Compose leaves it so: only somebody brings it back.
                    Some(Standing::Stopped) => (
                        format!(
                            "{name} stopped on this engine. Add it again to start it, or choose \
                             another."
                        ),
                        &[Install, Choose],
                    ),
                    Some(Standing::Overdue) => (
                        format!("{away} Try again in a moment, or add it again."),
                        &[Again, Install, Choose],
                    ),
                    Some(_) => (
                        format!("{away} Try again in a moment, or choose another."),
                        &[Again, Choose],
                    ),
                    None => (
                        format!("{away} Try again in a moment. If it was never added, add it."),
                        &[Again, Install, Choose],
                    ),
                };
                Self::new("worker_away", message, ways_out)
            }
        };
        Self {
            side: Some(side),
            service,
            ..problem
        }
    }

    /// Settings of before name a model and no provider, and nobody has it.
    pub fn nobody_can_tell(side: Side) -> Self {
        let message = match side {
            Side::Listening => {
                "Voice cannot tell which service would listen. Choose who writes what you say."
            }
            Side::Reading => "Voice cannot tell which service would read. Choose who reads aloud.",
        };
        Self {
            side: Some(side),
            ..Self::new(NOT_AGREED, message, &[WayOut::Choose])
        }
    }

    /// A dictation heard sound and came to no words.
    pub fn no_words() -> Self {
        Self {
            side: Some(Side::Listening),
            ..Self::new(
                "no_words",
                "Voice heard no words. Speak closer to the microphone, or where it is quieter.",
                &[WayOut::Again],
            )
        }
    }

    pub fn service(side: Side, service: Service, fault: Fault) -> Self {
        use WayOut::{Account, Again, Choose, Install, Key, Voice};
        let name = &service.name;
        let (code, message, ways_out): (_, _, &[WayOut]) = match fault {
            Fault::WorkerMissing => (
                "worker_missing",
                format!("{name} is not on this engine. Add its worker, or choose another."),
                &[Install, Choose],
            ),
            Fault::KeyMissing => (
                "key_missing",
                format!("{name} has no key yet. Add it, or choose another."),
                &[Key, Choose],
            ),
            Fault::KeyRefused => (
                "key_refused",
                format!("{name} did not accept your key. Check it, or type another."),
                &[Key, Choose],
            ),
            Fault::KeyPermission => (
                "key_permission",
                match side {
                    Side::Listening => format!(
                        "Your {name} key may not write what you say. Allow it in your account, or use another key."
                    ),
                    Side::Reading => format!(
                        "Your {name} key may not read aloud. Allow it in your account, or use another key."
                    ),
                },
                &[Account, Key, Choose],
            ),
            Fault::PlanDenied => (
                "plan_denied",
                format!("Your {name} plan does not include this. The key is fine."),
                match side {
                    Side::Listening => &[Account, Choose],
                    Side::Reading => &[Account, Voice, Choose],
                },
            ),
            Fault::CreditsOver => (
                "credits_over",
                format!("Your {name} account has no credits left for this."),
                &[Account, Choose],
            ),
            Fault::RateLimited => (
                "rate_limited",
                format!(
                    "{name} is getting too many requests from your account. Wait a little and try again."
                ),
                &[Again, Choose],
            ),
            Fault::Offline => (
                "offline",
                format!("The engine could not reach {name}. Check its connection and try again."),
                &[Again, Choose],
            ),
            Fault::VoiceGone => (
                "voice_gone",
                format!("The voice you chose is no longer in your {name} account."),
                &[Voice, Choose],
            ),
            Fault::Failed => (
                "service_failed",
                format!("{name} could not do this now. Try again, or choose another."),
                &[Again, Choose],
            ),
        };
        // A button that opens nothing is no way out.
        let ways_out: Vec<WayOut> = ways_out
            .iter()
            .copied()
            .filter(|way| *way != Account || service.url.is_some())
            .collect();
        Self {
            side: Some(side),
            service: Some(service),
            ..Self::new(code, message, &ways_out)
        }
    }

    /// The key may not list the voices, which says nothing of whether it may
    /// read: the id of one can still be typed.
    pub fn about_the_list(self) -> Self {
        let name = self.service.as_ref().map_or("speech", |it| &it.name);
        let message = format!(
            "Your {name} key may not list your voices. Allow it in your account, or type the id of one."
        );
        Self { message, ..self }
    }

    /// The service stopped to write words as they are said; it goes on
    /// writing each sentence when it ends.
    pub fn live_words_stopped(service: Service) -> Self {
        Self {
            side: Some(Side::Listening),
            service: Some(service),
            ..Self::new(
                "live_words_stopped",
                "Live words stopped. Your words now come when each sentence ends.",
                &[],
            )
        }
    }

    /// The object in an error, when it is one of these.
    pub fn of(error: &str) -> Option<Self> {
        serde_json::from_str(&error[error.find('{')?..]).ok()
    }
}

/// The sentence of an error, whichever kind it is.
pub fn words(error: &str) -> String {
    Problem::of(error).map_or_else(|| error.to_string(), |problem| problem.message)
}

/// The sentence of an error, with what stands before the object, and the
/// object.
pub fn told(error: &str) -> (String, Option<Problem>) {
    match Problem::of(error) {
        Some(problem) => {
            let lead = &error[..error.find('{').unwrap_or_default()];
            (format!("{lead}{}", problem.message), Some(problem))
        }
        None => (error.to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_problem_is_one_object_in_an_error_and_comes_back_whole() {
        let problem =
            Problem::service(Side::Reading, Service::of("elevenlabs"), Fault::CreditsOver);
        let error = String::from(problem.clone());
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&error).unwrap(),
            json!({
                "code": "credits_over",
                "message": "Your ElevenLabs account has no credits left for this.",
                "for": "reading",
                "service": { "id": "elevenlabs", "name": "ElevenLabs",
                    "url": "https://elevenlabs.io/app/developers/api-keys" },
                "ways_out": ["account", "choose"]
            })
        );
        assert_eq!(Problem::of(&error), Some(problem.clone()));
        assert_eq!(
            Problem::of(&format!("handler error: {error}")),
            Some(problem.clone())
        );
        assert_eq!(words(&error), problem.message);
        assert_eq!(words("plain words {not json"), "plain words {not json");
        assert_eq!(
            told(&format!("Not read: {error}")),
            (format!("Not read: {}", problem.message), Some(problem))
        );
        assert_eq!(told("plain"), ("plain".to_string(), None));
    }

    #[test]
    fn every_problem_has_a_way_out() {
        for fault in [
            Fault::WorkerMissing,
            Fault::KeyMissing,
            Fault::KeyRefused,
            Fault::KeyPermission,
            Fault::PlanDenied,
            Fault::CreditsOver,
            Fault::RateLimited,
            Fault::Offline,
            Fault::VoiceGone,
            Fault::Failed,
        ] {
            let problem = Problem::service(Side::Listening, Service::of("local-tts"), fault);
            assert_eq!(problem.ways_out.last(), Some(&WayOut::Choose), "{fault:?}");
            assert!(problem.message.contains("local-tts"));
        }
        assert_eq!(Problem::off(Side::Listening).code, "listening_off");
        assert_eq!(Problem::off(Side::Reading).ways_out, [WayOut::Choose]);
    }
}
