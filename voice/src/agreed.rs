//! Who the person said yes to.
//!
//! An app asks before what somebody says, or the text of an answer, goes to a
//! service the first time, and keeps the yes on the device. Who listens and who
//! reads is chosen for the whole engine, and may change between that yes and
//! the call. So the call brings the yes along, and it is looked at here, where
//! it is known who gets the sound.

use std::sync::Arc;

use iii_sdk::IIIClient;

use crate::address::{self, Server};
use crate::choices::{bare, owner_of};
use crate::config::{SttBackend, TtsBackend, WorkerConfig};
use crate::problem::{Problem, Service, Side, known};
use crate::router;

/// The `agreed` of a call: provider ids, and `address:<host>` for a server of
/// the person's own. Absent, the caller asks nobody, and nothing is refused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agreed(Option<Arc<[String]>>);

impl From<Option<Vec<String>>> for Agreed {
    fn from(ids: Option<Vec<String>>) -> Self {
        Self(ids.map(Into::into))
    }
}

impl Agreed {
    /// The caller says who the person said yes to.
    pub fn is_told(&self) -> bool {
        self.0.is_some()
    }

    pub fn to(&self, id: &str) -> bool {
        let same = |it: &String| it.trim().eq_ignore_ascii_case(id);
        self.0.as_ref().is_none_or(|ids| ids.iter().any(same))
    }
}

/// A provider of the router gets it only after a yes to it, one at an address
/// of the engine's own machine too: what answers there may send it on. The
/// refusal has the name that the router knows it by.
pub(crate) async fn may_have(
    iii: &IIIClient,
    side: Side,
    agreed: &Agreed,
    provider: &str,
) -> Result<(), Problem> {
    if agreed.to(provider) {
        return Ok(());
    }
    let mut service = Service::of(provider);
    if known(provider).is_none() {
        let listed = router::providers(iii).await.unwrap_or_default();
        let found = listed.into_iter().find(|it| it.id == provider);
        service.name = found
            .map(|it| it.display_name)
            .filter(|name| !name.is_empty())
            .unwrap_or(service.name);
    }
    Err(Problem::not_agreed(side, service))
}

/// `cfg` for one call that does `side`, once its person said yes to who gets
/// the sound or the text. It names them beside the model: the router looks for
/// somebody else to serve a model without a provider, and one whose provider
/// it does not know.
pub async fn held(
    iii: &IIIClient,
    cfg: Arc<WorkerConfig>,
    side: Side,
    agreed: &Agreed,
) -> Result<Arc<WorkerConfig>, Problem> {
    if !agreed.is_told() || !cfg.goes_elsewhere(side) {
        return Ok(cfg);
    }
    let (own_server, model, modality) = match side {
        Side::Listening => (
            cfg.stt.backend == SttBackend::Openai,
            cfg.stt.router.model.trim(),
            "stt",
        ),
        Side::Reading => (
            cfg.tts.backend == TtsBackend::Openai,
            cfg.tts.router.model.trim(),
            "tts",
        ),
    };
    if own_server {
        let service = address::service(Server::of(&cfg, side).base_url);
        return match agreed.to(&service.id) {
            true => Ok(cfg),
            false => Err(Problem::not_agreed(side, service)),
        };
    }
    let (provider, named) = match model.split_once("::") {
        Some((provider, _)) => (provider.to_string(), model.to_string()),
        None => {
            let models = router::models(iii, modality).await.unwrap_or_default();
            let owner = owner_of(model, &models).ok_or_else(|| Problem::nobody_can_tell(side))?;
            let id = bare(&owner.provider, &owner.id);
            (owner.provider.clone(), format!("{}::{id}", owner.provider))
        }
    };
    may_have(iii, side, agreed, &provider).await?;
    let mut cfg = WorkerConfig::clone(&cfg);
    let (sent, only) = match side {
        Side::Listening => (&mut cfg.stt.router.model, &mut cfg.stt.router.only),
        Side::Reading => (&mut cfg.tts.router.model, &mut cfg.tts.router.only),
    };
    (*sent, *only) = (named, Some(provider));
    Ok(Arc::new(cfg))
}

/// `now`, the settings as they are, for what already goes on: another may have
/// been chosen for the engine meanwhile. One the person was not asked about
/// gets nothing of it, and who `had` it goes on.
pub async fn held_or(
    iii: &IIIClient,
    now: Arc<WorkerConfig>,
    side: Side,
    agreed: &Agreed,
    had: &Arc<WorkerConfig>,
) -> Arc<WorkerConfig> {
    held(iii, now, side, agreed)
        .await
        .unwrap_or_else(|_| had.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_is_for_the_ids_it_names_and_without_one_nothing_is_refused() {
        let agreed = |ids: &[&str]| -> Agreed {
            Some(ids.iter().map(|id| id.to_string()).collect::<Vec<_>>()).into()
        };
        let some = agreed(&["elevenlabs", " address:Speech.acme.dev "]);
        assert!(some.to("elevenlabs") && some.to("address:speech.acme.dev"));
        for id in ["sarvam", "address:acme.dev", "address", "eleven", ""] {
            assert!(!some.to(id), "{id}");
        }
        assert!(!agreed(&[]).to("elevenlabs"));
        assert!(agreed(&[]).is_told());
        assert!(Agreed::default().to("elevenlabs") && !Agreed::default().is_told());
    }
}
