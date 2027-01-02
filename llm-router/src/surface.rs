//! Wire-surface catalog for the `router::*` functions — the single source of
//! truth for each function's id, registration description, and
//! schemars-derived request/response schemas.
//!
//! Golden-tested in `tests/schemas.rs`; keep in lockstep with
//! [`crate::register::register_router`]. Schema generation MUST mirror
//! iii-sdk's internal `json_schema_for` (`SchemaSettings::draft07()` on the
//! handler's request/response types): `RegisterFunction::new_async` and the
//! shared typed registration adapter derive schemas from the SAME structs with
//! the same schemars 0.8 settings, so a catalog snapshot pins exactly what
//! registration emits.

use crate::chat::chat::{ChatCall, ChatFnInput};
use crate::types::router::{
    AbortRequest, AbortResponse, ChatResponse, CompleteResponse, ConfigChangedEvent,
    FunctionsChangedEvent, ModelBudgetRequest, ModelBudgetResponse, ModelGetRequest,
    ModelGetResponse, ModelsChangedEvent, ModelsListRequest, ModelsListResponse,
    ModelsReconcileRequest, ModelsReconcileResponse, ModelsSupportsRequest, ModelsSupportsResponse,
    ProviderChangedEvent, ProviderListRequest, ProviderListResponse, ProviderRegisterRequest,
    ProviderRegisterResponse, ProviderResolveOutput, ProviderResolveRequest, RouteRequest,
    RouteResponse, RouterAck, RouterReadyEvent, SecretChangedObserved, UpdateCredentialRequest,
    UpdateCredentialResponse,
};
use crate::writing::draft::{DraftRequest, DraftResponse};
use crate::writing::goal_check::{GoalCheckRequest, GoalCheckResponse};
use crate::writing::kinds::{KindsRequest, KindsResponse, PlacesRequest, PlacesResponse};
use crate::writing::title::{TitleRequest, TitleResponse};

// ── function id + description constants — consumed by both register_router and
//    catalog() so the registered surface and the golden stay in lockstep. ──────

// The event functions (`crate::events`): private, each handler returns the
// event it is called with, and none takes args.

pub const ON_READY_ID: &str = "router::on-ready";
pub const ON_READY_DESC: &str = "The router is ready: each observer receives the event once the router has \
     booted and the observer is accepted, once per router start, and once more \
     when its worker reconnects within the observer grace period. Providers \
     observe it to re-declare. Takes no args; the event is {}.";

pub const ON_MODELS_CHANGED_ID: &str = "router::models::on-changed";
pub const ON_MODELS_CHANGED_DESC: &str = "A provider reconciled its catalog slice. Event: { provider, count }. Takes no \
     args; filter on input.provider.";

pub const ON_PROVIDER_CHANGED_ID: &str = "router::provider::on-changed";
pub const ON_PROVIDER_CHANGED_DESC: &str = "The provider registry changed: a declaration (op register), a discovery \
     result (discovery) or an availability flip (available, unavailable). Event: \
     { provider, op }. Takes no args; filter on input.provider and input.op.";

pub const CHAT_ID: &str = "router::chat";
pub const CHAT_DESC: &str = "Stream a chat completion: route {model, provider?} to a provider, relay \
     assistant frames to writer_ref, and return the terminal response.";

pub const COMPLETE_ID: &str = "router::complete";
pub const COMPLETE_DESC: &str = "Non-streaming convenience over router::chat: run the turn on an \
     internal channel and return the final assistant message + usage. The model \"small\" without \
     a provider is the first model of small_models in the router's settings that can be asked now \
     (with local_only, the first on this machine); only that one is asked, and without one the \
     error is router/no_model.";

pub const ABORT_ID: &str = "router::abort";
pub const ABORT_DESC: &str = "Abort an in-flight router::chat/complete by request_id; reports whether a live request was cancelled.";

pub const TITLE_ID: &str = "router::title";
pub const TITLE_DESC: &str = "Write a title for any text with a small model. Needs no \
     conversation and stores nothing. With previous_title, the text is a conversation and the \
     title is kept when it still fits. The error code says what to do: router/no_model, nothing \
     could write now, try again later; router/bad_answer, the model gave no usable title, keep \
     your own; router/invalid_request, the call is wrong. Can take up to 100 seconds.";

pub const DRAFT_ID: &str = "router::draft";
pub const DRAFT_DESC: &str = "Write a draft of a short text, such as a commit message or an email, \
     from its material with a small model, in the person's style. kind is an id from \
     router::kinds; any other word needs instructions that say what to write. With previous and \
     change, make a draft shorter or write it again. Change style puts previous, or text itself, \
     into the person's style and keeps its facts. Sends and stores nothing. The error codes \
     are those of router::title, and router/unknown_kind when no running worker brings the kind, \
     or its writing_kind is invalid. Can take up to 105 seconds.";

pub const GOAL_CHECK_ID: &str = "router::goal-check";
pub const GOAL_CHECK_DESC: &str = "Check with a small model whether the end of an agent's turn \
     shows that a goal is met. Answers met, true, false or null when the text doesn't tell, and a \
     reason of one sentence: what shows it, or what is still missing. Only met: true means met. \
     asks: true means that the agent waits for the person's answer. The model judges the text alone \
     and looks at nothing else. Stores nothing. The error codes are those of router::title. Can take \
     up to 100 seconds.";

pub const KINDS_ID: &str = "router::kinds";
pub const KINDS_DESC: &str = "List the kinds of text router::draft knows: those of the running \
     workers, and those that only have saved settings (running: false). asks names every model that \
     may get a text of a kind in scope, in order. Also names the model the person chose \
     (model_chosen: true and chosen_model: null means that it can't be told now which), and the one \
     that writes while none is chosen. refused names the writing_kind declarations that don't \
     count, and why. complete: false means that the engine didn't answer and the list may be old.";

pub const PLACES_ID: &str = "router::writing-places";
pub const PLACES_DESC: &str = "Internal: the names of the places that have settings of their own \
     for texts, such as a repository, a channel or an account, for the console's window that \
     writes one. Only the names and whether a style is set, never the style.";

pub const EMBED_ID: &str = "router::embed";
pub const EMBED_DESC: &str = "Batch text embeddings through a provider's provider::<id>::embed surface. Names a provider \
     or discovers the first embed-capable one from the live registry, then from embed-only \
     workers; one vector per input, order preserved.";

pub const EMBED_PROVIDERS_ID: &str = "router::embed::providers";
pub const EMBED_PROVIDERS_DESC: &str = "List the providers with a live embed surface, where each one runs (local, remote or \
     unknown), and the one a router::embed call that names none reaches now. Calls no provider.";

pub const TRANSCRIBE_ID: &str = "router::transcribe";
pub const TRANSCRIBE_DESC: &str = "Speech to text through provider::<id>::transcribe: {model?, provider?, audio_base64, \
     mime?, language?} to {provider, model, text, segments?}. Resolves the provider from the \
     catalog's stt models when none is named.";

pub const TRANSCRIBE_LIVE_ID: &str = "router::transcribe_live";
pub const TRANSCRIBE_LIVE_DESC: &str = "Speech to text while it is said, through provider::<id>::transcribe_live: {model?, \
     provider?, audio, sample_rate?, partials, language?}. audio is a stream of mono pcm16 to read, \
     partials a stream to write {text} messages into; the reply, once audio ends, is \
     router::transcribe's. The service is paid for all the sound sent, silence too.";

pub const TALK_ID: &str = "router::talk";
pub const TALK_DESC: &str = "Somebody talks with a model that hears and speaks at once, through provider::<id>::talk: \
     {provider, model?, voice?, instructions, history?, sample_rate?, input, output}. input is a \
     stream of mono pcm16 and messages to read, output one of the voice and events to write; the \
     reply comes when it ends. The service is paid by the minute, silence too.";

pub const TALK_OPTIONS_ID: &str = "router::talk::options";
pub const TALK_OPTIONS_DESC: &str = "List the providers router::talk can use, whether each can start now (its key is there and \
     has the model), and its models with their price a minute and its voices. Costs nothing.";

pub const SPEAK_ID: &str = "router::speak";
pub const SPEAK_DESC: &str = "Text to speech through provider::<id>::speak: {model?, provider?, text, voice?, format?, \
     language?, speed?, words?, settings?} to {provider, model, audio_base64, mime, voice?, \
     duration_secs?, words?, characters_billed?}. Resolves the provider from the catalog's tts \
     models when none is named.";

pub const VOICES_LIST_ID: &str = "router::voices::list";
pub const VOICES_LIST_DESC: &str = "List the voices router::speak can use: {provider?, model?, language?, search?} to {voices: \
     [{provider, model?, id, name, languages, gender?, description?, preview_url?, own?, \
     category?}], errors?, more?}, gathered from \
     provider::<id>::voices on providers that declare supports_voice_listing.";

pub const COUNT_TOKENS_ID: &str = "router::count_tokens";
pub const COUNT_TOKENS_DESC: &str = "Count prompt tokens for {model, provider?, system_prompt?, tools?, messages, \
     thinking_level?, response_format?} through the resolved provider's \
     provider::<id>::count_tokens surface; never runs the model and costs nothing.";

pub const MODELS_LIST_ID: &str = "router::models::list";
pub const MODELS_LIST_DESC: &str = "List catalog models, optionally filtered by provider, a capability flag, and modality \
     (chat by default; stt, tts, or any).";

pub const MODELS_GET_ID: &str = "router::models::get";
pub const MODELS_GET_DESC: &str =
    "Read one catalog model by {provider, id}; null when the model is not registered.";

pub const MODELS_BUDGET_ID: &str = "router::models::budget";
pub const MODELS_BUDGET_DESC: &str =
    "Resolve the effective model output budget using the same precedence as router::chat.";

pub const MODELS_SUPPORTS_ID: &str = "router::models::supports";
pub const MODELS_SUPPORTS_DESC: &str =
    "Check whether a model supports a capability flag (fails open for unknown models).";

pub const PROVIDER_LIST_ID: &str = "router::provider::list";
pub const PROVIDER_LIST_DESC: &str = "List registered providers with their configured/available status, where each \
     credential comes from (credential_source, credential_ref, credential_error; never a value), \
     and the provider's starting point (default_model: the newest model of the best-ranked variant \
     its preferences name, else its first declared preference present in the catalog, else the \
     closest same-family model; default_thinking_level).";

pub const PROVIDER_CHECK_ID: &str = "router::provider::check";
pub const PROVIDER_CHECK_DESC: &str = "What a provider's key may do, one line per permission: {provider, spend?} to \
     {provider, supported, checks: [{id, name, state: yes|no|unknown, says, how?, proof?}], \
     credits?, manage_url?}, from provider::<id>::check. Spends nothing unless spend is true; \
     never returns the key.";

pub const ROUTE_ID: &str = "router::route";
pub const ROUTE_DESC: &str = "Read-only routing preview: resolve {model, provider?} to the chosen \
     provider + ordered candidates without streaming.";

pub const PROVIDER_REGISTER_ID: &str = "router::provider::register";
pub const PROVIDER_REGISTER_DESC: &str = "Provider self-declaration at attach time (token-gated \
     upsert); composes the configuration entry schema and reconciles static models.";

pub const PROVIDER_RESOLVE_ID: &str = "router::provider::resolve";
pub const PROVIDER_RESOLVE_DESC: &str = "Resolve a provider's effective credential + api_url + max_tokens (token-gated); a \
     secret://NAME or env://NAME api_key resolves through the secrets worker.";

pub const UPDATE_CREDENTIAL_ID: &str = "router::provider::update_credential";
pub const UPDATE_CREDENTIAL_DESC: &str = "OAuth write-back: store a provider credential in the \
     configuration entry under the entry write lock (token-gated).";

pub const MODELS_RECONCILE_ID: &str = "router::models::reconcile";
pub const MODELS_RECONCILE_DESC: &str =
    "Replace a provider's catalog slice — the only catalog write path (token-gated).";

pub const ON_FUNCTIONS_CHANGED_ID: &str = "router::on_functions_changed";
pub const ON_FUNCTIONS_CHANGED_DESC: &str = "Internal: a worker's function registrations changed — re-discover live \
     providers and nudge them to re-declare, so a provider that reconnected \
     is resolvable again without waiting for its own catalog timer.";

pub const ON_CONFIG_CHANGED_ID: &str = "router::on_config_changed";
pub const ON_CONFIG_CHANGED_DESC: &str = "Internal: reactively reload the in-memory configuration snapshot and \
     fan out provider model discovery after configuration changes.";

pub const ON_SECRET_CHANGED_ID: &str = "router::on_secret_changed";
pub const ON_SECRET_CHANGED_DESC: &str = "Internal: a secret changed in the secrets worker — re-resolve the secret:// or \
     env:// credential reference and refresh the providers that use it.";

/// One function's complete agent-facing wire surface: id, registration
/// description, and the schemars-derived request/response schemas.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

pub(crate) fn schema_of<T: schemars::JsonSchema>() -> schemars::schema::RootSchema {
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

/// The full wire-surface catalog, in registration order. Golden-tested in
/// `tests/schemas.rs`; keep in lockstep with `register::register_router`.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<RouterReadyEvent, RouterReadyEvent>(ON_READY_ID, ON_READY_DESC),
        spec::<ModelsChangedEvent, ModelsChangedEvent>(
            ON_MODELS_CHANGED_ID,
            ON_MODELS_CHANGED_DESC,
        ),
        spec::<ProviderChangedEvent, ProviderChangedEvent>(
            ON_PROVIDER_CHANGED_ID,
            ON_PROVIDER_CHANGED_DESC,
        ),
        spec::<ChatFnInput, ChatResponse>(CHAT_ID, CHAT_DESC),
        spec::<ChatCall, CompleteResponse>(COMPLETE_ID, COMPLETE_DESC),
        spec::<AbortRequest, AbortResponse>(ABORT_ID, ABORT_DESC),
        spec::<TitleRequest, TitleResponse>(TITLE_ID, TITLE_DESC),
        spec::<DraftRequest, DraftResponse>(DRAFT_ID, DRAFT_DESC),
        spec::<GoalCheckRequest, GoalCheckResponse>(GOAL_CHECK_ID, GOAL_CHECK_DESC),
        spec::<KindsRequest, KindsResponse>(KINDS_ID, KINDS_DESC),
        spec::<PlacesRequest, PlacesResponse>(PLACES_ID, PLACES_DESC),
        spec::<crate::embed::RouterEmbedRequest, crate::embed::RouterEmbedResponse>(
            EMBED_ID, EMBED_DESC,
        ),
        spec::<crate::embed::EmbedProvidersRequest, crate::embed::EmbedProvidersResponse>(
            EMBED_PROVIDERS_ID,
            EMBED_PROVIDERS_DESC,
        ),
        spec::<crate::speech::RouterTranscribeRequest, crate::speech::RouterTranscribeResponse>(
            TRANSCRIBE_ID,
            TRANSCRIBE_DESC,
        ),
        spec::<crate::speech::RouterTranscribeLiveRequest, crate::speech::RouterTranscribeResponse>(
            TRANSCRIBE_LIVE_ID,
            TRANSCRIBE_LIVE_DESC,
        ),
        spec::<crate::talk::RouterTalkRequest, crate::talk::RouterTalkResponse>(TALK_ID, TALK_DESC),
        spec::<crate::talk::RouterTalkOptionsRequest, crate::talk::RouterTalkOptionsResponse>(
            TALK_OPTIONS_ID,
            TALK_OPTIONS_DESC,
        ),
        spec::<crate::speech::RouterSpeakRequest, crate::speech::RouterSpeakResponse>(
            SPEAK_ID, SPEAK_DESC,
        ),
        spec::<crate::voices::VoicesListRequest, crate::voices::VoicesListResponse>(
            VOICES_LIST_ID,
            VOICES_LIST_DESC,
        ),
        spec::<
            crate::count_tokens::RouterCountTokensRequest,
            crate::count_tokens::RouterCountTokensResponse,
        >(COUNT_TOKENS_ID, COUNT_TOKENS_DESC),
        spec::<ModelsListRequest, ModelsListResponse>(MODELS_LIST_ID, MODELS_LIST_DESC),
        spec::<ModelGetRequest, Option<ModelGetResponse>>(MODELS_GET_ID, MODELS_GET_DESC),
        spec::<ModelBudgetRequest, Option<ModelBudgetResponse>>(
            MODELS_BUDGET_ID,
            MODELS_BUDGET_DESC,
        ),
        spec::<ModelsSupportsRequest, ModelsSupportsResponse>(
            MODELS_SUPPORTS_ID,
            MODELS_SUPPORTS_DESC,
        ),
        spec::<ProviderListRequest, ProviderListResponse>(PROVIDER_LIST_ID, PROVIDER_LIST_DESC),
        spec::<crate::check::ProviderCheckRequest, crate::check::ProviderCheckResponse>(
            PROVIDER_CHECK_ID,
            PROVIDER_CHECK_DESC,
        ),
        spec::<RouteRequest, RouteResponse>(ROUTE_ID, ROUTE_DESC),
        spec::<ProviderRegisterRequest, ProviderRegisterResponse>(
            PROVIDER_REGISTER_ID,
            PROVIDER_REGISTER_DESC,
        ),
        spec::<ProviderResolveRequest, ProviderResolveOutput>(
            PROVIDER_RESOLVE_ID,
            PROVIDER_RESOLVE_DESC,
        ),
        spec::<UpdateCredentialRequest, UpdateCredentialResponse>(
            UPDATE_CREDENTIAL_ID,
            UPDATE_CREDENTIAL_DESC,
        ),
        spec::<ModelsReconcileRequest, ModelsReconcileResponse>(
            MODELS_RECONCILE_ID,
            MODELS_RECONCILE_DESC,
        ),
        spec::<ConfigChangedEvent, RouterAck>(ON_CONFIG_CHANGED_ID, ON_CONFIG_CHANGED_DESC),
        spec::<FunctionsChangedEvent, RouterAck>(
            ON_FUNCTIONS_CHANGED_ID,
            ON_FUNCTIONS_CHANGED_DESC,
        ),
        spec::<SecretChangedObserved, RouterAck>(ON_SECRET_CHANGED_ID, ON_SECRET_CHANGED_DESC),
    ]
}
