//! The worker's public surface: functions over one engine, one session
//! registry and one speaker.
//!
//! Every handler reads the live config snapshot per call so a configuration
//! change takes effect on the next invocation with no restart; the one thing
//! that does reload is the recognizer itself, when the model or endpointing
//! rules change.

pub mod catalog;
pub mod dictation;
pub mod doctor;
pub mod settings;
pub mod setup;
pub mod speak;
pub mod speech_prepare;
pub mod transcribe;

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};

use crate::configuration::ConfigCell;
use crate::engine::Engine;
use crate::events::Emitter;
use crate::refusal::Checked;
use crate::session::Sessions;
use crate::tts::Speaker;

/// Everything a handler can reach.
pub struct AppState {
    pub iii: Arc<IIIClient>,
    pub cfg: ConfigCell,
    pub engine: Arc<Engine>,
    pub sessions: Arc<Sessions>,
    pub speaker: Arc<Speaker>,
    pub emitter: Arc<Emitter>,
    pub settings: Arc<settings::SettingsStore>,
}

/// One entry of the wire surface: what a caller sees for one function.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Build a schema the same way iii-sdk does at registration, so the snapshot
/// equals what actually ships.
fn schema_of<T: schemars::JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req, Resp>(function_id: &'static str, description: &'static str) -> FunctionSpec
where
    Req: schemars::JsonSchema,
    Resp: schemars::JsonSchema,
{
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

/// The full wire-surface catalog, in registration order. Keep in lockstep
/// with [`register_all`].
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<dictation::StartRequest, dictation::StartResponse>(
            dictation::START_ID,
            dictation::START_DESC,
        ),
        spec::<dictation::PushRequest, dictation::PushResponse>(
            dictation::PUSH_ID,
            dictation::PUSH_DESC,
        ),
        spec::<dictation::StopRequest, dictation::StopResponse>(
            dictation::STOP_ID,
            dictation::STOP_DESC,
        ),
        spec::<dictation::ListRequest, dictation::ListResponse>(
            dictation::LIST_ID,
            dictation::LIST_DESC,
        ),
        spec::<transcribe::Request, transcribe::Response>(transcribe::ID, transcribe::DESC),
        spec::<setup::Request, setup::Response>(setup::ID, setup::DESC),
        spec::<speak::Request, speak::Response>(speak::ID, speak::DESC),
        spec::<speech_prepare::Request, speech_prepare::Response>(
            speech_prepare::ID,
            speech_prepare::DESC,
        ),
        spec::<speak::StopRequest, speak::StopResponse>(speak::STOP_ID, speak::STOP_DESC),
        spec::<catalog::ListRequest, catalog::ListResponse>(catalog::LIST_ID, catalog::LIST_DESC),
        spec::<catalog::InspectCustomRequest, catalog::CustomModelEntry>(
            catalog::INSPECT_CUSTOM_ID,
            catalog::INSPECT_CUSTOM_DESC,
        ),
        spec::<catalog::DownloadRequest, catalog::DownloadResponse>(
            catalog::DOWNLOAD_ID,
            catalog::DOWNLOAD_DESC,
        ),
        spec::<catalog::RemoveRequest, catalog::RemoveResponse>(
            catalog::REMOVE_ID,
            catalog::REMOVE_DESC,
        ),
        spec::<doctor::Request, doctor::Response>(doctor::ID, doctor::DESC),
        spec::<settings::GetRequest, crate::speech_settings::SpeechSettings>(
            settings::GET_ID,
            settings::GET_DESC,
        ),
        spec::<settings::SetRequest, settings::WriteResponse>(settings::SET_ID, settings::SET_DESC),
        spec::<settings::PresetsListRequest, settings::PresetsListResponse>(
            settings::PRESETS_LIST_ID,
            settings::PRESETS_LIST_DESC,
        ),
        spec::<settings::PresetsGetRequest, settings::PresetEntry>(
            settings::PRESETS_GET_ID,
            settings::PRESETS_GET_DESC,
        ),
        spec::<settings::PresetsSetRequest, settings::WriteResponse>(
            settings::PRESETS_SET_ID,
            settings::PRESETS_SET_DESC,
        ),
        spec::<settings::PresetsRemoveRequest, settings::PresetsRemoveResponse>(
            settings::PRESETS_REMOVE_ID,
            settings::PRESETS_REMOVE_DESC,
        ),
    ]
}

macro_rules! register {
    ($iii:expr, $state:expr, $id:expr, $desc:expr, $handler:path) => {{
        let state = $state.clone();
        $iii.register_function(
            $id,
            RegisterFunction::new_async(move |Checked { request, sent }| {
                let state = state.clone();
                async move {
                    let answer = $handler(&state, request).await;
                    answer.map_err(|error| Error::Handler(sent.hide(error)))
                }
            })
            .description($desc),
        );
    }};
}

/// Register every public function.
pub fn register_all(iii: &Arc<IIIClient>, state: &Arc<AppState>) {
    register!(
        iii,
        state,
        dictation::START_ID,
        dictation::START_DESC,
        dictation::start
    );
    register!(
        iii,
        state,
        dictation::PUSH_ID,
        dictation::PUSH_DESC,
        dictation::push
    );
    register!(
        iii,
        state,
        dictation::STOP_ID,
        dictation::STOP_DESC,
        dictation::stop
    );
    register!(
        iii,
        state,
        dictation::LIST_ID,
        dictation::LIST_DESC,
        dictation::list
    );
    register!(
        iii,
        state,
        transcribe::ID,
        transcribe::DESC,
        transcribe::handle
    );
    register!(iii, state, setup::ID, setup::DESC, setup::detect_language);
    register!(iii, state, speak::ID, speak::DESC, speak::handle);
    register!(
        iii,
        state,
        speech_prepare::ID,
        speech_prepare::DESC,
        speech_prepare::handle
    );
    register!(iii, state, speak::STOP_ID, speak::STOP_DESC, speak::stop);
    register!(
        iii,
        state,
        catalog::LIST_ID,
        catalog::LIST_DESC,
        catalog::list
    );
    register!(
        iii,
        state,
        catalog::INSPECT_CUSTOM_ID,
        catalog::INSPECT_CUSTOM_DESC,
        catalog::inspect_custom
    );
    register!(
        iii,
        state,
        catalog::DOWNLOAD_ID,
        catalog::DOWNLOAD_DESC,
        catalog::download
    );
    register!(
        iii,
        state,
        catalog::REMOVE_ID,
        catalog::REMOVE_DESC,
        catalog::remove
    );
    register!(iii, state, doctor::ID, doctor::DESC, doctor::handle);
    register!(
        iii,
        state,
        settings::GET_ID,
        settings::GET_DESC,
        settings::get
    );
    register!(
        iii,
        state,
        settings::SET_ID,
        settings::SET_DESC,
        settings::set
    );
    register!(
        iii,
        state,
        settings::PRESETS_LIST_ID,
        settings::PRESETS_LIST_DESC,
        settings::presets_list
    );
    register!(
        iii,
        state,
        settings::PRESETS_GET_ID,
        settings::PRESETS_GET_DESC,
        settings::presets_get
    );
    register!(
        iii,
        state,
        settings::PRESETS_SET_ID,
        settings::PRESETS_SET_DESC,
        settings::presets_set
    );
    register!(
        iii,
        state,
        settings::PRESETS_REMOVE_ID,
        settings::PRESETS_REMOVE_DESC,
        settings::presets_remove
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_id_is_namespaced_and_unique() {
        let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
        assert_eq!(ids.len(), 20);
        for id in &ids {
            assert!(id.starts_with("voice::"), "{id}");
        }
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
    }

    #[test]
    fn descriptions_are_prose() {
        for s in catalog() {
            assert!(
                s.description.len() > 40,
                "{} description too short",
                s.function_id
            );
            assert!(
                s.request_schema.schema.object.is_some()
                    || s.request_schema.schema.instance_type.is_some()
            );
        }
    }
}
