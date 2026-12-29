//! Wire-surface catalog: the single source of truth for each registered
//! function's id and schemars-derived request/response schemas. Golden-tested
//! in `tests/schemas.rs`; keep in lockstep with `functions::register_all`.
//!
//! Internal observer targets (`harness::sweep-pending`,
//! `harness::on-config-change`, `harness::observer::deliver`) are
//! intentionally excluded — they are not part of the agent-facing surface.

use crate::accounts_facade::{self, wire as facade};
use crate::ask::{AskRequest, AskResponse};
use crate::compaction::Outcome as CompactOutcome;
use crate::functions::{
    ASK_ID, COMPACT_ID, CONTEXT_POLICY_ID, FUNCTION_CALL_ID, FUNCTION_RESOLVE_ID, METRICS_ID,
    SEND_ID, SESSION_TREE_ID, SPAWN_ID, STATUS_ID, STOP_ID, SYSTEM_PROMPT_ID, TURN_ID,
};
use crate::functions::{
    agent_named, budget, chat_settings, ext_turn, folders, harnesses, hooks_list, outside,
    projects, switch,
};
use crate::functions::{
    compact::CompactRequest,
    context_policy::{ContextPolicyRequest, ContextPolicyResponse},
    function_call::{FunctionCallRequest, FunctionCallResponse},
    function_resolve::{FunctionResolveRequest, FunctionResolveResponse},
    link_card::{LinkCardRequest, LinkCardResponse},
    metrics::{SessionMetricsRequestV1, SessionMetricsResponseV1},
    observe::{
        DirectObserveRequest, DirectUnobserveRequest, OBSERVE_ID, ObserveResponse, UNOBSERVE_ID,
        UnobserveResponse,
    },
    observers_list::{
        OBSERVERS_DISPOSE_ID, OBSERVERS_LIST_ID, ObserversDisposeRequest, ObserversDisposeResponse,
        ObserversListRequest, ObserversListResponse,
    },
    send::{SendRequest, SendResponse},
    session_tree::{SessionTreeRequestV1, SessionTreeResponseV1},
    spawn::{SpawnRequest, SpawnResponse},
    status::{StatusReport, StatusRequest},
    stop::{StopRequest, StopResponse},
    system_prompt::{SystemPromptPreview, SystemPromptRequest},
};
use crate::linked_items;
use crate::titles::regenerate;
use crate::turn_loop::{TurnStepPayload, TurnStepResult};

pub struct FunctionSpec {
    pub function_id: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Mirror iii-sdk's internal `json_schema_for` (`SchemaSettings::draft07()`)
/// so a catalog snapshot pins exactly what registration emits.
fn schema_of<T: schemars::JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req, Resp>(function_id: &'static str) -> FunctionSpec
where
    Req: schemars::JsonSchema,
    Resp: schemars::JsonSchema,
{
    FunctionSpec {
        function_id,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

/// Draft-07 schema as a wire `Value`, for explicit `.request_format` /
/// `.response_format` overrides on registrations whose handler signature
/// cannot drive schemars auto-extraction (e.g. lossless `Value` payloads).
pub fn schema_value<T: schemars::JsonSchema>() -> serde_json::Value {
    serde_json::to_value(schema_of::<T>()).expect("schema serializes to JSON")
}

/// The full agent-facing wire-surface catalog, in registration order.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<SendRequest, SendResponse>(SEND_ID),
        spec::<CompactRequest, CompactOutcome>(COMPACT_ID),
        spec::<SpawnRequest, SpawnResponse>(SPAWN_ID),
        spec::<AskRequest, AskResponse>(ASK_ID),
        spec::<crate::ask_store::AnswerRequest, crate::ask_store::Entry>(
            crate::ask_store::ANSWER_ID,
        ),
        spec::<crate::ask_store::DismissRequest, crate::ask_store::Entry>(
            crate::ask_store::DISMISS_ID,
        ),
        spec::<crate::ask_store::WithdrawRequest, crate::ask_store::Entry>(
            crate::ask_store::WITHDRAW_ID,
        ),
        spec::<crate::ask_store::ListRequest, crate::ask_store::ListResponse>(
            crate::ask_store::LIST_ID,
        ),
        spec::<crate::ask_store::RelayRequest, crate::ask_store::Entry>(crate::ask_store::RELAY_ID),
        spec::<crate::needs_you::ListRequest, crate::needs_you::ListResponse>(
            crate::needs_you::LIST_ID,
        ),
        spec::<crate::background::ListRequest, crate::background::ListAnswer>(
            crate::background::LIST_ID,
        ),
        spec::<crate::background::ReadRequest, crate::background::ReadAnswer>(
            crate::background::READ_ID,
        ),
        spec::<crate::background::StopRequest, crate::background::StopAnswer>(
            crate::background::STOP_ID,
        ),
        spec::<LinkCardRequest, LinkCardResponse>(crate::functions::link_card::ID),
        spec::<linked_items::LinkRequest, linked_items::LinkResponse>(linked_items::LINK_ID),
        spec::<linked_items::UnlinkRequest, linked_items::LinksResponse>(linked_items::UNLINK_ID),
        spec::<linked_items::LinksRequest, linked_items::LinksResponse>(linked_items::LINKS_ID),
        spec::<linked_items::LinkedChatsRequest, linked_items::LinkedChatsResponse>(
            linked_items::LINKED_CHATS_ID,
        ),
        spec::<linked_items::standing::StandingRequest, linked_items::standing::StandingResponse>(
            linked_items::standing::STANDING_ID,
        ),
        spec::<linked_items::by_branch::ByBranchRequest, linked_items::by_branch::ByBranchResponse>(
            linked_items::by_branch::BY_BRANCH_ID,
        ),
        spec::<crate::tell::TellRequest, crate::tell::TellResponse>(crate::tell::TELL_ID),
        spec::<crate::tell::peers::PeersRequest, crate::tell::peers::PeersResponse>(
            crate::tell::peers::PEERS_ID,
        ),
        spec::<crate::chat_key::RegisterRequest, crate::chat_key::RegisterResponse>(
            crate::chat_key::REGISTER_ID,
        ),
        spec::<crate::chat_key::RevokeRequest, crate::chat_key::RevokeResponse>(
            crate::chat_key::REVOKE_ID,
        ),
        spec::<crate::chat_key::CheckRequest, crate::chat_key::CheckResponse>(
            crate::chat_key::CHECK_ID,
        ),
        spec::<DirectObserveRequest, ObserveResponse>(OBSERVE_ID),
        spec::<DirectUnobserveRequest, UnobserveResponse>(UNOBSERVE_ID),
        spec::<TurnStepPayload, TurnStepResult>(TURN_ID),
        spec::<FunctionCallRequest, FunctionCallResponse>(FUNCTION_CALL_ID),
        spec::<FunctionResolveRequest, FunctionResolveResponse>(FUNCTION_RESOLVE_ID),
        spec::<StopRequest, StopResponse>(STOP_ID),
        spec::<
            crate::functions::delete_session_tree::DeleteRequest,
            crate::functions::delete_session_tree::Snapshot,
        >(crate::functions::delete_session_tree::DELETE_ID),
        spec::<
            crate::functions::delete_session_tree::StatusRequest,
            Option<crate::functions::delete_session_tree::Snapshot>,
        >(crate::functions::delete_session_tree::STATUS_ID),
        spec::<StatusRequest, Option<StatusReport>>(STATUS_ID),
        spec::<ContextPolicyRequest, ContextPolicyResponse>(CONTEXT_POLICY_ID),
        spec::<SystemPromptRequest, SystemPromptPreview>(SYSTEM_PROMPT_ID),
        spec::<SessionTreeRequestV1, SessionTreeResponseV1>(SESSION_TREE_ID),
        spec::<SessionMetricsRequestV1, SessionMetricsResponseV1>(METRICS_ID),
        spec::<ObserversListRequest, ObserversListResponse>(OBSERVERS_LIST_ID),
        spec::<ObserversDisposeRequest, ObserversDisposeResponse>(OBSERVERS_DISPOSE_ID),
        // chat-projects phase 1
        spec::<crate::agent_extend::ExtendRequest, crate::agent_extend::ExtendResponse>(
            crate::agent_extend::EXTEND_ID,
        ),
        spec::<crate::todo::TodoRequest, crate::todo::TodoResponse>(crate::todo::TODO_ID),
        spec::<folders::FoldersListRequest, folders::FoldersListResponse>(folders::LIST_ID),
        spec::<folders::FolderUpsertRequest, folders::FolderUpsertResponse>(folders::UPSERT_ID),
        spec::<folders::FolderDeleteRequest, folders::FolderDeleteResponse>(folders::DELETE_ID),
        spec::<projects::ProjectsListRequest, projects::ProjectsListResponse>(projects::LIST_ID),
        spec::<projects::ProjectCreateRequest, projects::ProjectWriteResponse>(projects::CREATE_ID),
        spec::<projects::ProjectUpdateRequest, projects::ProjectWriteResponse>(projects::UPDATE_ID),
        spec::<projects::ProjectDeleteRequest, projects::ProjectDeleteResponse>(
            projects::DELETE_ID,
        ),
        spec::<projects::ProjectAssignRequest, projects::ProjectAssignResponse>(
            projects::ASSIGN_ID,
        ),
        spec::<folders::FolderUpsertRequest, folders::FolderUpsertResponse>(projects::UPSERT_ID),
        spec::<crate::context_items::ContextItemsRequest, crate::context_items::ContextItemsResponse>(
            crate::context_items::CONTEXT_ITEMS_ID,
        ),
        spec::<
            crate::context_widgets::ContextWidgetsRequest,
            crate::context_widgets::ContextWidgetsResponse,
        >(crate::context_widgets::LIST_ID),
        spec::<chat_settings::ChatSettingsGetRequest, chat_settings::ChatSettings>(
            chat_settings::GET_ID,
        ),
        spec::<chat_settings::ChatSettingsSetRequest, chat_settings::ChatSettingsSetResponse>(
            chat_settings::SET_ID,
        ),
        // chat-projects phase 2
        spec::<crate::side_chat::SideChatOpenRequest, crate::side_chat::SideChatOpenResponse>(
            crate::side_chat::OPEN_ID,
        ),
        spec::<crate::side_chat::SideChatRequest, crate::side_chat::SideChatCloseResponse>(
            crate::side_chat::CLOSE_ID,
        ),
        spec::<crate::side_chat::SideChatRequest, crate::side_chat::SideChatKeepResponse>(
            crate::side_chat::KEEP_ID,
        ),
        spec::<
            crate::side_chat::SideChatSummarizeRequest,
            crate::side_chat::SideChatSummarizeResponse,
        >(crate::side_chat::SUMMARIZE_ID),
        spec::<
            crate::side_chat::consult::source::SourceSearchRequest,
            crate::side_chat::consult::source::SourceSearchResponse,
        >(crate::side_chat::consult::source::SEARCH_ID),
        spec::<
            crate::side_chat::consult::source::SourceReadRequest,
            crate::side_chat::consult::source::SourceReadResponse,
        >(crate::side_chat::consult::source::READ_ID),
        spec::<crate::side_chat::consult::ConsultRequest, crate::side_chat::consult::ConsultResponse>(
            crate::side_chat::consult::CONSULT_ID,
        ),
        spec::<
            crate::side_chat::consult::talk::DigestRequest,
            crate::side_chat::consult::talk::DigestResponse,
        >(crate::side_chat::consult::talk::DIGEST_ID),
        spec::<
            crate::side_chat::consult::talk::SaidRequest,
            crate::side_chat::consult::talk::SaidResponse,
        >(crate::side_chat::consult::talk::SAID_ID),
        spec::<
            crate::side_chat::consult::talk::SpokenEntryRequest,
            crate::side_chat::consult::talk::SettleResponse,
        >(crate::side_chat::consult::talk::SETTLE_ID),
        spec::<
            crate::side_chat::consult::talk::SpokenEntryRequest,
            crate::side_chat::consult::talk::TakeBackResponse,
        >(crate::side_chat::consult::talk::TAKE_BACK_ID),
        // chat-harnesses Part 9
        spec::<crate::limits::check::CheckRequest, crate::limits::check::CheckResponse>(
            crate::limits::check::CHECK_ID,
        ),
        spec::<crate::limits::check::SessionRequest, crate::limits::check::GetResponse>(
            crate::limits::check::GET_ID,
        ),
        spec::<crate::limits::check::SessionRequest, crate::limits::check::ForgetResponse>(
            crate::limits::check::FORGET_ID,
        ),
        spec::<crate::limits::check::AlwaysRequest, crate::limits::check::GetResponse>(
            crate::limits::check::ALWAYS_ID,
        ),
        // agent widgets: calls outside a turn
        spec::<outside::CallRequest, outside::CallResponse>(outside::CALL_ID),
        spec::<outside::JudgeRequest, outside::JudgeResponse>(outside::JUDGE_ID),
        spec::<outside::AskedRequest, outside::AskedResponse>(outside::ASKED_ID),
        spec::<outside::AnswerRequest, outside::AnswerResponse>(outside::ANSWER_ID),
        // chat-projects phase 4
        spec::<crate::accounts::RetryRequest, crate::accounts::RetryResponse>(
            crate::accounts::RETRY_ID,
        ),
        spec::<crate::limit_wait::LimitsListRequest, crate::limit_wait::LimitsListResponse>(
            crate::limit_wait::LIST_ID,
        ),
        spec::<crate::limit_wait::CheckRequest, crate::limit_wait::CheckResponse>(
            crate::limit_wait::CHECK_ID,
        ),
        spec::<crate::limit_wait::CarryOnRequest, crate::limit_wait::LimitWait>(
            crate::limit_wait::CARRY_ON_ID,
        ),
        spec::<crate::limit_wait::DontWaitRequest, Option<crate::limit_wait::LimitWait>>(
            crate::limit_wait::DONT_WAIT_ID,
        ),
        spec::<crate::accounts::AccountSplitRequest, Vec<crate::accounts::AccountSplit>>(
            crate::accounts::ACCOUNT_SPLIT_ID,
        ),
        // chat-ux W1.9
        spec::<crate::usage_daily::UsageRequestV1, crate::usage_daily::UsageResponseV1>(
            crate::usage_daily::USAGE_ID,
        ),
        // chat-projects phase 3
        spec::<crate::autocompact::ModelsRequest, Vec<crate::autocompact::AutocompactModel>>(
            crate::autocompact::MODELS_ID,
        ),
        spec::<crate::autocompact::LogRequest, Vec<crate::autocompact::LogEntry>>(
            crate::autocompact::LOG_ID,
        ),
        // MOT-6023
        spec::<budget::BudgetLedgerRequest, Option<budget::BudgetReport>>(budget::GET_ID),
        spec::<budget::BudgetRaiseRequest, Option<budget::BudgetReport>>(budget::RAISE_ID),
        spec::<budget::BudgetLedgerRequest, budget::DeleteAck>(budget::DELETE_ID),
        // chat harnesses
        spec::<harnesses::HarnessesListRequest, harnesses::HarnessesListResponse>(
            harnesses::LIST_ID,
        ),
        spec::<harnesses::HarnessModelsRequest, harnesses::HarnessModelsResponse>(
            harnesses::MODELS_ID,
        ),
        spec::<harnesses::HarnessCommandsRequest, harnesses::HarnessCommandsResponse>(
            harnesses::COMMANDS_ID,
        ),
        spec::<hooks_list::HooksListRequest, hooks_list::HooksListResponse>(hooks_list::ID),
        spec::<ext_turn::TurnReportRequest, ext_turn::TurnReportResponse>(ext_turn::REPORT_ID),
        spec::<ext_turn::AskOpenRequest, AskResponse>(ext_turn::ASK_OPEN_ID),
        spec::<agent_named::AgentNamedRequest, agent_named::AgentNamedResponse>(agent_named::ID),
        spec::<regenerate::RegenerateTitleRequest, regenerate::RegenerateTitleResponse>(
            regenerate::ID,
        ),
        spec::<crate::handoff::HandoffRequest, Option<crate::handoff::Handoff>>(
            crate::handoff::RENDER_ID,
        ),
        spec::<switch::SwitchRequest, switch::SwitchResponse>(switch::SWITCH_ID),
        // harness-hub W1
        spec::<facade::ListRequest, facade::ListResponse>(accounts_facade::LIST_ID),
        spec::<facade::UsageReadRequest, facade::UsageReadResponse>(accounts_facade::USAGE_READ_ID),
        spec::<facade::PinsRequest, facade::PinsResponse>(accounts_facade::PINS_ID),
        spec::<facade::SignInStartRequest, facade::SignIn>(accounts_facade::SIGN_IN_START_ID),
        spec::<facade::SignInStatusRequest, facade::SignIn>(accounts_facade::SIGN_IN_STATUS_ID),
        spec::<facade::SignInInputRequest, facade::SignIn>(accounts_facade::SIGN_IN_INPUT_ID),
        spec::<facade::SignInCancelRequest, facade::SignInCancelResponse>(
            accounts_facade::SIGN_IN_CANCEL_ID,
        ),
        spec::<facade::SetDefaultRequest, facade::SetDefaultResponse>(
            accounts_facade::SET_DEFAULT_ID,
        ),
        spec::<facade::SwitchNowRequest, facade::SwitchNowResponse>(accounts_facade::SWITCH_NOW_ID),
        spec::<facade::PinRequest, facade::PinResponse>(accounts_facade::PIN_ID),
        spec::<facade::UpdateRequest, facade::Account>(accounts_facade::UPDATE_ID),
        spec::<facade::RemoveRequest, facade::RemoveResponse>(accounts_facade::REMOVE_ID),
        spec::<facade::RulesRequest, facade::RulesResponse>(accounts_facade::RULES_ID),
        spec::<facade::DismissRequest, facade::Empty>(accounts_facade::DISMISS_ID),
        spec::<facade::ResolveRequest, facade::ResolveResponse>(accounts_facade::RESOLVE_ID),
    ]
}
