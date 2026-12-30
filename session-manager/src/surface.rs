//! Wire-surface catalog for every function this worker registers — the single
//! source of truth for each function's id and schemars-derived request/response
//! schemas.
//!
//! Golden-tested in `tests/schemas.rs`; keep in lockstep with the boot
//! registration in `main.rs`: `events::register_event_functions`, then
//! `store_protocol::register_store_protocol`, then `functions::register_all`,
//! then the two `configuration::register_*` handlers. Schema generation MUST
//! mirror iii-sdk's internal `json_schema_for` (`SchemaSettings::draft07()` on
//! the handler's request/response types) so a catalog snapshot pins exactly
//! what registration emits. An event function's handler returns the event it
//! is called with, so its request and response schemas are the same.
//!
//! Descriptions are intentionally not snapshotted here (they live inline at
//! each registration site); the goldens pin the request/response schemas — the
//! product surface this convention exists to keep typed, never the permissive
//! `AnyValue` ("unknown") schema a `Value` handler would emit.

use crate::configuration::{
    ConfigStatusRequest, OnConfigChangeEvent, OnConfigChangeResponse, ReloadStatus,
};
use crate::events::{
    self, EventEnvelope, MessageAddedEvent, MessageUpdatedEvent, MetaUpdatedEvent,
    SessionCreatedEvent, SessionDeletedEvent, SettledChangedEvent, StatusChangedEvent,
    WithSessionMetadata,
};
use crate::functions::{
    append, append_many, archive, attachment_mention, create, delete, delete_attachment, ensure,
    fork, get, get_attachment, get_message, groups_assign, groups_delete, groups_list, groups_save,
    list, list_attachments, mark_read, mark_unread, mention, messages, messages_range,
    messages_tail, patch_meta, pin, put_attachment, read_attachment, reopen, search,
    set_active_leaf, set_draft, set_harness, set_meta, set_status, settle, sizes, snooze,
    store_protocol, unarchive, unpin, unsnooze, update_message, upload_abort, upload_chunk,
    upload_finish, upload_start, upload_status,
};
use crate::store::{AppendedUpload, FinishedUpload, StartedUpload};
use crate::types::{SessionEntry, SessionMeta};
use mention_contract::{
    MentionGetRequest, MentionSearchRequest, MentionSearchResponse, MentionView,
};

/// One function's wire surface: id plus the schemars-derived request/response
/// schemas.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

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

/// An event function: called with and returning the event plus the session's
/// metadata.
fn event_spec<E: schemars::JsonSchema>(function_id: &'static str) -> FunctionSpec {
    spec::<WithSessionMetadata<E>, WithSessionMetadata<E>>(function_id)
}

/// The full wire-surface catalog, in registration order. Golden-tested in
/// `tests/schemas.rs`; keep in lockstep with the boot sequence in `main.rs`.
pub fn catalog() -> Vec<FunctionSpec> {
    use store_protocol as sp;
    vec![
        // 0. event functions and the bridge feed (register_event_functions order)
        event_spec::<SessionCreatedEvent>(events::ON_CREATED_FN),
        event_spec::<MessageAddedEvent>(events::ON_MESSAGE_ADDED_FN),
        event_spec::<MessageUpdatedEvent>(events::ON_MESSAGE_UPDATED_FN),
        event_spec::<StatusChangedEvent>(events::ON_STATUS_CHANGED_FN),
        event_spec::<MetaUpdatedEvent>(events::ON_META_UPDATED_FN),
        event_spec::<SettledChangedEvent>(events::ON_SETTLED_CHANGED_FN),
        event_spec::<SessionDeletedEvent>(events::ON_DELETED_FN),
        spec::<EventEnvelope, EventEnvelope>(events::STORE_ON_EVENTS_FN),
        // 1. internal store protocol (register_store_protocol order)
        spec::<sp::SessionIdRequest, Option<SessionMeta>>(sp::GET_META),
        spec::<sp::PutMetaRequest, sp::OkResponse>(sp::PUT_META),
        spec::<sp::SessionIdRequest, sp::OkResponse>(sp::DELETE_META),
        spec::<sp::ListMetasRequest, sp::ListMetasResponse>(sp::LIST_METAS),
        spec::<sp::EntryIdRequest, Option<SessionEntry>>(sp::GET_ENTRY),
        spec::<sp::PutEntryRequest, sp::OkResponse>(sp::PUT_ENTRY),
        spec::<sp::CommitAppendRequest, sp::CommitAppendResponse>(sp::COMMIT_APPEND),
        spec::<sp::SessionIdRequest, sp::ListEntriesResponse>(sp::LIST_ENTRIES),
        spec::<sp::SessionIdRequest, sp::ListEntrySummariesResponse>(sp::LIST_ENTRY_SUMMARIES),
        spec::<sp::EntryIdsRequest, sp::ListEntriesResponse>(sp::GET_ENTRIES),
        spec::<sp::SessionIdRequest, sp::OkResponse>(sp::DELETE_ENTRIES),
        spec::<sp::SessionIdRequest, sp::ActiveLeafResponse>(sp::GET_ACTIVE_LEAF),
        spec::<sp::EntryIdRequest, sp::OkResponse>(sp::SET_ACTIVE_LEAF),
        spec::<sp::SessionIdRequest, sp::OkResponse>(sp::DELETE_ACTIVE_LEAF),
        spec::<sp::PutAttachmentRequest, sp::OkResponse>(sp::PUT_ATTACHMENT),
        spec::<sp::AttachmentIdRequest, Option<sp::StoredAttachment>>(sp::GET_ATTACHMENT),
        spec::<sp::SessionIdRequest, sp::ListAttachmentsResponse>(sp::LIST_ATTACHMENTS),
        spec::<sp::AttachmentIdRequest, sp::DeletedResponse>(sp::DELETE_ATTACHMENT),
        spec::<sp::SessionIdRequest, sp::OkResponse>(sp::DELETE_ATTACHMENTS),
        spec::<sp::PutAttachmentRequest, sp::AddedResponse>(sp::ADD_ATTACHMENT),
        spec::<sp::ReadAttachmentRequest, Option<sp::StoredAttachment>>(sp::READ_ATTACHMENT),
        spec::<sp::CopyAttachmentRequest, sp::CopiedResponse>(sp::COPY_ATTACHMENT),
        spec::<sp::CreateUploadRequest, Option<StartedUpload>>(sp::CREATE_UPLOAD),
        spec::<sp::ListUploadsRequest, sp::ListUploadsResponse>(sp::LIST_UPLOADS),
        spec::<sp::AppendUploadRequest, Option<AppendedUpload>>(sp::APPEND_UPLOAD),
        spec::<sp::FinishUploadRequest, FinishedUpload>(sp::FINISH_UPLOAD),
        spec::<sp::UploadIdRequest, sp::DeletedResponse>(sp::DELETE_UPLOAD),
        spec::<sp::StoredSizesRequest, sp::StoredSizesResponse>(sp::STORED_SIZES),
        spec::<sp::PublishEventsRequest, sp::PublishEventsResponse>(sp::PUBLISH_EVENTS),
        // 2. agent-facing session::* functions (register_all order)
        spec::<create::CreateRequest, create::CreateResponse>("session::create"),
        spec::<ensure::EnsureRequest, ensure::EnsureResponse>("session::ensure"),
        spec::<get::GetRequest, Option<get::GetResponse>>("session::get"),
        spec::<list::ListRequest, list::ListResponse>("session::list"),
        spec::<set_meta::SetMetaRequest, set_meta::SetMetaResponse>("session::set-meta"),
        spec::<patch_meta::PatchMetaRequest, patch_meta::PatchMetaResponse>("session::patch-meta"),
        spec::<archive::ArchiveRequest, archive::ArchiveResponse>(archive::FUNCTION_ID),
        spec::<unarchive::UnarchiveRequest, unarchive::UnarchiveResponse>(unarchive::FUNCTION_ID),
        spec::<settle::SettleRequest, settle::SettleResponse>(settle::FUNCTION_ID),
        spec::<reopen::ReopenRequest, reopen::ReopenResponse>(reopen::FUNCTION_ID),
        spec::<snooze::SnoozeRequest, snooze::SnoozeResponse>(snooze::FUNCTION_ID),
        spec::<unsnooze::UnsnoozeRequest, unsnooze::UnsnoozeResponse>(unsnooze::FUNCTION_ID),
        spec::<groups_list::ListGroupsRequest, groups_list::ListGroupsResponse>(
            groups_list::FUNCTION_ID,
        ),
        spec::<groups_save::SaveGroupRequest, groups_save::SaveGroupResponse>(
            groups_save::FUNCTION_ID,
        ),
        spec::<groups_assign::AssignRequest, groups_assign::AssignResponse>(
            groups_assign::FUNCTION_ID,
        ),
        spec::<groups_delete::DeleteGroupRequest, groups_delete::DeleteGroupResponse>(
            groups_delete::FUNCTION_ID,
        ),
        spec::<mark_read::MarkReadRequest, mark_read::MarkReadResponse>(mark_read::FUNCTION_ID),
        spec::<mark_unread::MarkUnreadRequest, mark_unread::MarkUnreadResponse>(
            mark_unread::FUNCTION_ID,
        ),
        spec::<pin::PinRequest, pin::PinResponse>(pin::FUNCTION_ID),
        spec::<unpin::UnpinRequest, unpin::UnpinResponse>(unpin::FUNCTION_ID),
        spec::<set_harness::SetHarnessRequest, set_harness::SetHarnessResponse>(
            "session::set-harness",
        ),
        spec::<set_draft::SetDraftRequest, set_draft::SetDraftResponse>("session::set-draft"),
        spec::<set_status::SetStatusRequest, set_status::SetStatusResponse>("session::set-status"),
        spec::<delete::DeleteRequest, delete::DeleteResponse>("session::delete"),
        spec::<append::AppendRequest, append::AppendResponse>("session::append"),
        spec::<append_many::AppendManyRequest, append_many::AppendManyResponse>(
            "session::append-many",
        ),
        spec::<update_message::UpdateMessageRequest, update_message::UpdateMessageResponse>(
            "session::update-message",
        ),
        spec::<messages::MessagesRequest, messages::MessagesResponse>("session::messages"),
        spec::<get_message::GetMessageRequest, Option<get_message::GetMessageResponse>>(
            "session::get-message",
        ),
        spec::<messages_tail::MessagesTailRequest, messages_tail::MessagesTailResponse>(
            "session::messages-tail",
        ),
        spec::<messages_range::MessagesRangeRequest, messages_range::MessagesRangeResponse>(
            "session::messages-range",
        ),
        spec::<fork::ForkRequest, fork::ForkResponse>("session::fork"),
        spec::<set_active_leaf::SetActiveLeafRequest, set_active_leaf::SetActiveLeafResponse>(
            "session::set-active-leaf",
        ),
        spec::<put_attachment::PutAttachmentRequest, put_attachment::PutAttachmentResponse>(
            "session::put-attachment",
        ),
        spec::<upload_start::UploadStartRequest, upload_start::UploadStartResponse>(
            "session::upload-start",
        ),
        spec::<upload_chunk::UploadChunkRequest, upload_chunk::UploadProgress>(
            "session::upload-chunk",
        ),
        spec::<upload_status::UploadRequest, upload_chunk::UploadProgress>(
            "session::upload-status",
        ),
        spec::<upload_finish::UploadFinishRequest, put_attachment::PutAttachmentResponse>(
            "session::upload-finish",
        ),
        spec::<upload_status::UploadRequest, upload_abort::UploadAbortResponse>(
            "session::upload-abort",
        ),
        spec::<get_attachment::GetAttachmentRequest, Option<get_attachment::GetAttachmentResponse>>(
            "session::get-attachment",
        ),
        spec::<list_attachments::ListAttachmentsRequest, list_attachments::ListAttachmentsResponse>(
            "session::list-attachments",
        ),
        spec::<
            delete_attachment::DeleteAttachmentRequest,
            delete_attachment::DeleteAttachmentResponse,
        >("session::delete-attachment"),
        spec::<
            read_attachment::ReadAttachmentRequest,
            Option<read_attachment::ReadAttachmentResponse>,
        >(read_attachment::FUNCTION_ID),
        spec::<search::SearchRequest, search::SearchResponse>(search::FUNCTION_ID),
        spec::<sizes::SizesRequest, sizes::SizesResponse>(sizes::FUNCTION_ID),
        spec::<MentionSearchRequest, MentionSearchResponse>(mention::SEARCH_FN),
        spec::<MentionGetRequest, Option<MentionView>>(mention::GET_FN),
        spec::<MentionSearchRequest, MentionSearchResponse>(attachment_mention::SEARCH_FN),
        spec::<MentionGetRequest, Option<MentionView>>(attachment_mention::GET_FN),
        // 3. configuration handlers (register_config_observer, then register_config_status)
        spec::<OnConfigChangeEvent, OnConfigChangeResponse>("session::on-config-change"),
        spec::<ConfigStatusRequest, ReloadStatus>("session::config-status"),
    ]
}
