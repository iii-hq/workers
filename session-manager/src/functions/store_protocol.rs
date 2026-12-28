//! Internal `session::store::*` protocol — the raw storage surface a
//! **main** (fs-mode) instance serves so bridged instances can use it
//! as their `SessionStore`, plus the event ingest that makes the main
//! the single fan-out point.
//!
//! Every instance registers these, so an adapter hot-reload needs no
//! registration, and only an authoritative (fs-mode) instance serves them:
//! in bridge mode each call is refused (a bridge forwarding to itself would
//! recurse).
//! These functions bypass all domain logic — they are deployment
//! plumbing, not an app API. Deny them to agents like every other
//! mutating surface.

use std::future::Future;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::configuration::AppState;
use crate::error::SessionError;
use crate::events::{Emitter, EventEnvelope};
use crate::functions::get_attachment::MAX_WHOLE_BYTES;
use crate::runtime::AdapterMode;
use crate::store::{
    AppendedUpload, CommitAppendResult, EntrySummary, FinishedUpload, SessionStore, StagedUpload,
    StartedUpload, StoreError, StoredSize,
};
use crate::types::{AttachmentMeta, Role, SessionEntry, SessionMeta};

pub const GET_META: &str = "session::store::get-meta";
pub const PUT_META: &str = "session::store::put-meta";
pub const DELETE_META: &str = "session::store::delete-meta";
pub const LIST_METAS: &str = "session::store::list-metas";
pub const GET_ENTRY: &str = "session::store::get-entry";
pub const PUT_ENTRY: &str = "session::store::put-entry";
pub const COMMIT_APPEND: &str = "session::store::commit-append";
pub const LIST_ENTRIES: &str = "session::store::list-entries";
/// Added after `list-entries`: a bridge falls back to that one when the
/// main does not serve these (`function_not_found`).
pub const LIST_ENTRY_SUMMARIES: &str = "session::store::list-entry-summaries";
pub const GET_ENTRIES: &str = "session::store::get-entries";
pub const DELETE_ENTRIES: &str = "session::store::delete-entries";
pub const GET_ACTIVE_LEAF: &str = "session::store::get-active-leaf";
pub const SET_ACTIVE_LEAF: &str = "session::store::set-active-leaf";
pub const DELETE_ACTIVE_LEAF: &str = "session::store::delete-active-leaf";
pub const PUT_ATTACHMENT: &str = "session::store::put-attachment";
pub const GET_ATTACHMENT: &str = "session::store::get-attachment";
pub const LIST_ATTACHMENTS: &str = "session::store::list-attachments";
pub const DELETE_ATTACHMENT: &str = "session::store::delete-attachment";
pub const DELETE_ATTACHMENTS: &str = "session::store::delete-attachments";
/// The functions from here to [`DELETE_UPLOAD`] were added after the ones
/// above: to a main without them, a bridge sends attachments whole, numbers
/// their names itself and refuses an upload in parts. A bridge from before
/// them stores through [`PUT_ATTACHMENT`] and never reads its reply, so its
/// files keep the names they were given, taken or not.
pub const ADD_ATTACHMENT: &str = "session::store::add-attachment";
pub const READ_ATTACHMENT: &str = "session::store::read-attachment";
pub const COPY_ATTACHMENT: &str = "session::store::copy-attachment";
pub const CREATE_UPLOAD: &str = "session::store::create-upload";
pub const LIST_UPLOADS: &str = "session::store::list-uploads";
pub const APPEND_UPLOAD: &str = "session::store::append-upload";
pub const FINISH_UPLOAD: &str = "session::store::finish-upload";
pub const DELETE_UPLOAD: &str = "session::store::delete-upload";
/// Added after `list-attachments`: a bridge falls back to that one when the
/// main does not serve this.
pub const ATTACHMENT_OWNERS: &str = "session::store::attachment-owners";
pub const STORED_SIZES: &str = "session::store::stored-sizes";
/// The most ids one [`STORED_SIZES`] call takes (as `session::sizes`); a
/// bridge asks for a larger set page by page.
pub const STORED_SIZES_MAX_IDS: usize = 500;
pub const PUBLISH_EVENTS: &str = "session::store::publish-events";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SessionIdRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PutMetaRequest {
    pub meta: SessionMeta,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListMetasRequest {}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListMetasResponse {
    pub metas: Vec<SessionMeta>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct EntryIdRequest {
    pub session_id: String,
    pub entry_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PutEntryRequest {
    pub session_id: String,
    pub entry: SessionEntry,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CommitAppendRequest {
    pub session_id: String,
    pub entry: SessionEntry,
    pub parent_explicit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommitAppendResponse {
    pub entry: SessionEntry,
    pub meta: SessionMeta,
    pub committed: bool,
}

impl From<CommitAppendResult> for CommitAppendResponse {
    fn from(result: CommitAppendResult) -> Self {
        Self {
            entry: result.entry,
            meta: result.meta,
            committed: result.committed,
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListEntriesResponse {
    pub entries: Vec<SessionEntry>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct EntryIdsRequest {
    pub session_id: String,
    /// The entries to read; the reply keeps this order and leaves an
    /// unknown id out.
    pub entry_ids: Vec<String>,
}

/// What the transcript readers need of an entry without its body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoredEntrySummary {
    pub id: String,
    pub parent_id: Option<String>,
    /// The message's role; `null` for a `kind: "custom"` entry.
    pub role: Option<Role>,
    /// A `kind: "custom"` entry's type; `null` for a message.
    pub custom_type: Option<String>,
    /// Part of an activity run (a function call or its result).
    pub run_member: bool,
    /// Bytes of the entry as stored; 0 when unknown.
    pub size: u64,
}

impl From<&EntrySummary> for StoredEntrySummary {
    fn from(summary: &EntrySummary) -> Self {
        Self {
            id: summary.id.to_string(),
            parent_id: summary.parent_id.as_deref().map(str::to_string),
            role: summary.role,
            custom_type: summary.custom_type.clone(),
            run_member: summary.run_member,
            size: summary.size,
        }
    }
}

impl From<StoredEntrySummary> for EntrySummary {
    fn from(summary: StoredEntrySummary) -> Self {
        Self {
            id: Arc::from(summary.id),
            parent_id: summary.parent_id.map(Arc::from),
            role: summary.role,
            custom_type: summary.custom_type,
            run_member: summary.run_member,
            size: summary.size,
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListEntrySummariesResponse {
    /// Every entry of the session, unordered.
    pub summaries: Vec<StoredEntrySummary>,
}

/// [`LIST_ENTRY_SUMMARIES`]'s reply, from `store`.
pub(crate) async fn entry_summaries(
    store: &dyn SessionStore,
    session_id: &str,
) -> Result<ListEntrySummariesResponse, StoreError> {
    let summaries = store.list_entry_summaries(session_id).await?;
    Ok(ListEntrySummariesResponse {
        summaries: summaries.iter().map(StoredEntrySummary::from).collect(),
    })
}

/// [`GET_ENTRIES`]'s reply, from `store`.
pub(crate) async fn entries_by_id(
    store: &dyn SessionStore,
    req: &EntryIdsRequest,
) -> Result<ListEntriesResponse, StoreError> {
    let entries = store.get_entries(&req.session_id, &req.entry_ids).await?;
    Ok(ListEntriesResponse { entries })
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ActiveLeafResponse {
    /// `null` when the session has no active leaf.
    pub entry_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OkResponse {
    pub ok: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PutAttachmentRequest {
    pub meta: AttachmentMeta,
    /// Standard (padded) base64 of the bytes.
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AddedResponse {
    /// The name the attachment got: the one asked for, or a numbered form.
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AttachmentIdRequest {
    pub session_id: String,
    pub attachment_id: String,
}

/// One stored attachment as the protocol moves it: metadata plus the bytes
/// as standard base64.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StoredAttachment {
    pub meta: AttachmentMeta,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListAttachmentsResponse {
    pub attachments: Vec<AttachmentMeta>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeletedResponse {
    pub deleted: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReadAttachmentRequest {
    pub session_id: String,
    pub attachment_id: String,
    /// The first byte to read.
    pub offset: u64,
    /// How many bytes to read; fewer come at the end of the file.
    pub length: u64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CopyAttachmentRequest {
    pub session_id: String,
    pub attachment_id: String,
    pub to_session: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CopiedResponse {
    pub copied: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateUploadRequest {
    pub upload: StagedUpload,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ListUploadsRequest {
    /// Every session's when absent.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListUploadsResponse {
    pub uploads: Vec<StagedUpload>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AppendUploadRequest {
    pub session_id: String,
    pub upload_id: String,
    pub offset: u64,
    /// Standard (padded) base64 of the bytes.
    pub data: String,
    /// Milliseconds since epoch.
    pub now: i64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FinishUploadRequest {
    pub session_id: String,
    pub upload_id: String,
    #[serde(default)]
    pub sha256: Option<String>,
    /// Milliseconds since epoch.
    pub now: i64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UploadIdRequest {
    pub session_id: String,
    pub upload_id: String,
}

/// [`ADD_ATTACHMENT`]'s reply, from `store`.
pub(crate) async fn add_attachment(
    store: Arc<dyn SessionStore>,
    req: PutAttachmentRequest,
) -> Result<AddedResponse, Error> {
    let bytes = decode_base64(&req.data)?;
    drop(req.data);
    let name = store
        .add_attachment(&req.meta, bytes)
        .await
        .map_err(storage_err)?;
    Ok(AddedResponse { name })
}

/// [`GET_ATTACHMENT`]'s reply, from `store`.
pub(crate) async fn get_attachment(
    store: Arc<dyn SessionStore>,
    req: AttachmentIdRequest,
) -> Result<Option<StoredAttachment>, Error> {
    let found = store
        .get_attachment_up_to(&req.session_id, &req.attachment_id, MAX_WHOLE_BYTES)
        .await
        .map_err(storage_err)?;
    let Some((meta, bytes)) = found else {
        return Ok(None);
    };
    let Some(bytes) = bytes else {
        return Err(Error::from(SessionError::AttachmentTooLarge(format!(
            "attachment {} is {} bytes, more than one message carries ({MAX_WHOLE_BYTES}); read \
             it in pieces with {READ_ATTACHMENT}",
            meta.attachment_id, meta.size
        ))));
    };
    Ok(Some(StoredAttachment {
        meta,
        data: BASE64.encode(bytes),
    }))
}

/// [`READ_ATTACHMENT`]'s reply, from `store`.
pub(crate) async fn read_attachment(
    store: Arc<dyn SessionStore>,
    req: ReadAttachmentRequest,
) -> Result<Option<StoredAttachment>, Error> {
    let found = store
        .read_attachment(&req.session_id, &req.attachment_id, req.offset, req.length)
        .await
        .map_err(storage_err)?;
    Ok(found.map(|(meta, bytes)| StoredAttachment {
        meta,
        data: BASE64.encode(bytes),
    }))
}

/// [`COPY_ATTACHMENT`]'s reply, from `store`.
pub(crate) async fn copy_attachment(
    store: Arc<dyn SessionStore>,
    req: CopyAttachmentRequest,
) -> Result<CopiedResponse, Error> {
    let copied = store
        .copy_attachment(&req.session_id, &req.attachment_id, &req.to_session)
        .await
        .map_err(storage_err)?;
    Ok(CopiedResponse { copied })
}

/// [`CREATE_UPLOAD`]'s reply, from `store`.
pub(crate) async fn create_upload(
    store: Arc<dyn SessionStore>,
    req: CreateUploadRequest,
) -> Result<Option<StartedUpload>, Error> {
    store.create_upload(&req.upload).await.map_err(storage_err)
}

/// [`LIST_UPLOADS`]'s reply, from `store`.
pub(crate) async fn list_uploads(
    store: Arc<dyn SessionStore>,
    req: ListUploadsRequest,
) -> Result<ListUploadsResponse, Error> {
    let uploads = store
        .list_uploads(req.session_id.as_deref())
        .await
        .map_err(storage_err)?;
    Ok(ListUploadsResponse { uploads })
}

/// [`APPEND_UPLOAD`]'s reply, from `store`.
pub(crate) async fn append_upload(
    store: Arc<dyn SessionStore>,
    req: AppendUploadRequest,
) -> Result<Option<AppendedUpload>, Error> {
    let bytes = decode_base64(&req.data)?;
    store
        .append_upload(&req.session_id, &req.upload_id, req.offset, bytes, req.now)
        .await
        .map_err(storage_err)
}

/// [`FINISH_UPLOAD`]'s reply, from `store`.
pub(crate) async fn finish_upload(
    store: Arc<dyn SessionStore>,
    req: FinishUploadRequest,
) -> Result<FinishedUpload, Error> {
    store
        .finish_upload(
            &req.session_id,
            &req.upload_id,
            req.sha256.as_deref(),
            req.now,
        )
        .await
        .map_err(storage_err)
}

/// [`DELETE_UPLOAD`]'s reply, from `store`.
pub(crate) async fn delete_upload(
    store: Arc<dyn SessionStore>,
    req: UploadIdRequest,
) -> Result<DeletedResponse, Error> {
    let deleted = store
        .delete_upload(&req.session_id, &req.upload_id)
        .await
        .map_err(storage_err)?;
    Ok(DeletedResponse { deleted })
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AttachmentOwnersRequest {
    pub attachment_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AttachmentOwnersResponse {
    /// Every session holding the attachment; empty when none does.
    pub session_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct StoredSizesRequest {
    /// At most 500 ids (`session/invalid_request` otherwise).
    pub session_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct StoredSizesResponse {
    /// Every asked id; one the store holds nothing for answers zeros.
    pub sizes: std::collections::BTreeMap<String, StoredSize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PublishEventsRequest {
    /// Event envelopes produced by a bridged instance's mutation.
    pub events: Vec<EventEnvelope>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PublishEventsResponse {
    /// Number of well-formed envelopes accepted and fanned out.
    pub published: usize,
}

fn storage_err(e: crate::store::StoreError) -> Error {
    Error::from(SessionError::from(e))
}

/// Standard (padded) base64 -> bytes, as `session/invalid_request`.
pub(crate) fn decode_base64(data: &str) -> Result<Vec<u8>, Error> {
    BASE64.decode(data).map_err(|e| {
        Error::from(SessionError::InvalidRequest(format!(
            "attachment data is not valid base64: {e}"
        )))
    })
}

/// Message returned when a non-authoritative (bridge-mode) instance is asked to
/// serve the raw store protocol. Only an fs-main instance is the durable store;
/// a bridge forwarding these to itself would recurse.
const BRIDGE_MODE_REJECT: &str = "session::store::* is served only by an authoritative (fs-mode) instance; \
     this instance is currently in bridge mode";

/// The live store, or a rejection when the instance is not fs-main. Snapshotted
/// per call so a bridge->fs hot-reload re-enables the protocol (and fs->bridge
/// disables it) without re-registering these functions.
async fn fs_store(state: &AppState) -> Result<Arc<dyn SessionStore>, Error> {
    let rt = state.runtime.read().await;
    if rt.mode != AdapterMode::FsMain {
        return Err(Error::Handler(BRIDGE_MODE_REJECT.to_string()));
    }
    Ok(rt.store.clone())
}

/// The live local emitter, gated to fs-main like [`fs_store`].
async fn fs_emitter(state: &AppState) -> Result<Arc<Emitter>, Error> {
    let rt = state.runtime.read().await;
    if rt.mode != AdapterMode::FsMain {
        return Err(Error::Handler(BRIDGE_MODE_REJECT.to_string()));
    }
    Ok(rt.local_emitter.clone())
}

/// Register one function that answers from the live store (see [`fs_store`]).
fn register<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    state: &AppState,
    id: &str,
    description: &str,
    answer: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<dyn SessionStore>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send + 'static,
{
    let state = state.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Req| {
            let (state, answer) = (state.clone(), answer.clone());
            async move { answer(fs_store(&state).await?, req).await }
        })
        .description(description)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

/// Register the raw store surface plus the `publish-events` ingest. Both read
/// the live runtime per call (see [`fs_store`] / [`fs_emitter`]) and reject when
/// the instance is in bridge mode, so the protocol follows adapter hot-reloads.
///
/// All of these carry `trace_hidden: true` metadata — bridged setups route
/// every session mutation through this protocol, so trace UIs hide the spans
/// by default (see workers/docs/sops/trace-hidden-functions.md).
pub fn register_store_protocol(iii: &Arc<IIIClient>, state: AppState) {
    let st = state.clone();
    iii.register_function(
        GET_META,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store.get_meta(&req.session_id).await.map_err(storage_err)
            }
        })
        .description("Internal store protocol: read one SessionMeta (null when unknown).")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        PUT_META,
        RegisterFunction::new_async(move |req: PutMetaRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store.put_meta(&req.meta).await.map_err(storage_err)?;
                Ok::<_, Error>(OkResponse { ok: true })
            }
        })
        .description("Internal store protocol: write one SessionMeta.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        DELETE_META,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store
                    .delete_meta(&req.session_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(OkResponse { ok: true })
            }
        })
        .description("Internal store protocol: delete one SessionMeta.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        LIST_METAS,
        RegisterFunction::new_async(move |_req: ListMetasRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                let metas = store.list_metas().await.map_err(storage_err)?;
                Ok::<_, Error>(ListMetasResponse { metas })
            }
        })
        .description("Internal store protocol: list every SessionMeta.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        GET_ENTRY,
        RegisterFunction::new_async(move |req: EntryIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store
                    .get_entry(&req.session_id, &req.entry_id)
                    .await
                    .map_err(storage_err)
            }
        })
        .description("Internal store protocol: read one SessionEntry (null when unknown).")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        PUT_ENTRY,
        RegisterFunction::new_async(move |req: PutEntryRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store
                    .put_entry(&req.session_id, &req.entry)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(OkResponse { ok: true })
            }
        })
        .description("Internal store protocol: write one SessionEntry.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        COMMIT_APPEND,
        RegisterFunction::new_async(move |req: CommitAppendRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store
                    .commit_append(&req.session_id, &req.entry, req.parent_explicit)
                    .await
                    .map(CommitAppendResponse::from)
                    .map_err(storage_err)
            }
        })
        .description("Internal store protocol: atomically commit one session append.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        LIST_ENTRIES,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                let entries = store
                    .list_entries(&req.session_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(ListEntriesResponse { entries })
            }
        })
        .description("Internal store protocol: list every entry of a session.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        LIST_ENTRY_SUMMARIES,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                entry_summaries(store.as_ref(), &req.session_id)
                    .await
                    .map_err(storage_err)
            }
        })
        .description(
            "Internal store protocol: every entry of a session without its body (id, parent, role, custom type, run membership, stored size).",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        GET_ENTRIES,
        RegisterFunction::new_async(move |req: EntryIdsRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                entries_by_id(store.as_ref(), &req)
                    .await
                    .map_err(storage_err)
            }
        })
        .description("Internal store protocol: the named entries of a session, in the order asked.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        DELETE_ENTRIES,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store
                    .delete_entries(&req.session_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(OkResponse { ok: true })
            }
        })
        .description("Internal store protocol: delete every entry of a session.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        GET_ACTIVE_LEAF,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                let entry_id = store
                    .get_active_leaf(&req.session_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(ActiveLeafResponse { entry_id })
            }
        })
        .description("Internal store protocol: read a session's active leaf pointer.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        SET_ACTIVE_LEAF,
        RegisterFunction::new_async(move |req: EntryIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store
                    .set_active_leaf(&req.session_id, &req.entry_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(OkResponse { ok: true })
            }
        })
        .description("Internal store protocol: move a session's active leaf pointer.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        DELETE_ACTIVE_LEAF,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store
                    .delete_active_leaf(&req.session_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(OkResponse { ok: true })
            }
        })
        .description("Internal store protocol: clear a session's active leaf pointer.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        PUT_ATTACHMENT,
        RegisterFunction::new_async(move |req: PutAttachmentRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                let bytes = decode_base64(&req.data)?;
                store
                    .put_attachment(&req.meta, &bytes)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(OkResponse { ok: true })
            }
        })
        .description(
            "Internal store protocol: write one attachment (metadata + base64 bytes) as it is, its name included.",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    register(
        iii,
        &state,
        GET_ATTACHMENT,
        "Internal store protocol: read one attachment whole (metadata + base64 bytes; null when unknown), refused when no message carries it.",
        get_attachment,
    );

    let st = state.clone();
    iii.register_function(
        LIST_ATTACHMENTS,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                let attachments = store
                    .list_attachments(&req.session_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(ListAttachmentsResponse { attachments })
            }
        })
        .description("Internal store protocol: list every attachment's metadata of a session.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        DELETE_ATTACHMENT,
        RegisterFunction::new_async(move |req: AttachmentIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                let deleted = store
                    .delete_attachment(&req.session_id, &req.attachment_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(DeletedResponse { deleted })
            }
        })
        .description(
            "Internal store protocol: delete one attachment (deleted: false when unknown).",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        DELETE_ATTACHMENTS,
        RegisterFunction::new_async(move |req: SessionIdRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                store
                    .delete_attachments(&req.session_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(OkResponse { ok: true })
            }
        })
        .description("Internal store protocol: delete every attachment of a session.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    register(
        iii,
        &state,
        ADD_ATTACHMENT,
        "Internal store protocol: store a new attachment (metadata + base64 bytes) under its name or, when a file of the session has it, a numbered one; answers the name.",
        add_attachment,
    );
    register(
        iii,
        &state,
        READ_ATTACHMENT,
        "Internal store protocol: read a piece of one attachment (metadata + base64 bytes; null when unknown).",
        read_attachment,
    );
    register(
        iii,
        &state,
        COPY_ATTACHMENT,
        "Internal store protocol: give another session its own copy of an attachment (copied: false when unknown).",
        copy_attachment,
    );
    register(
        iii,
        &state,
        CREATE_UPLOAD,
        "Internal store protocol: open an upload in parts under a name no file of the session has, or find the one its client key opened.",
        create_upload,
    );
    register(
        iii,
        &state,
        LIST_UPLOADS,
        "Internal store protocol: list the uploads in parts of a session, or of every session.",
        list_uploads,
    );
    register(
        iii,
        &state,
        APPEND_UPLOAD,
        "Internal store protocol: add base64 bytes to an upload (null when it is not open).",
        append_upload,
    );
    register(
        iii,
        &state,
        FINISH_UPLOAD,
        "Internal store protocol: make a complete upload an attachment.",
        finish_upload,
    );
    register(
        iii,
        &state,
        DELETE_UPLOAD,
        "Internal store protocol: remove an open upload (deleted: false when unknown).",
        delete_upload,
    );

    let st = state.clone();
    iii.register_function(
        ATTACHMENT_OWNERS,
        RegisterFunction::new_async(move |req: AttachmentOwnersRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                let session_ids = store
                    .attachment_owners(&req.attachment_id)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(AttachmentOwnersResponse { session_ids })
            }
        })
        .description("Internal store protocol: the sessions holding an attachment.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        STORED_SIZES,
        RegisterFunction::new_async(move |req: StoredSizesRequest| {
            let st = st.clone();
            async move {
                let store = fs_store(&st).await?;
                if req.session_ids.len() > STORED_SIZES_MAX_IDS {
                    return Err(Error::from(SessionError::InvalidRequest(
                        format!(
                            "{STORED_SIZES} takes at most {STORED_SIZES_MAX_IDS} session ids, got {}",
                            req.session_ids.len()
                        ),
                    )));
                }
                let sizes = store
                    .stored_sizes(&req.session_ids)
                    .await
                    .map_err(storage_err)?;
                Ok::<_, Error>(StoredSizesResponse {
                    sizes: sizes.into_iter().collect(),
                })
            }
        })
        .description(
            "Internal store protocol: the disk space each session takes (log length and attachment files, from a stat; never a replay).",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let st = state.clone();
    iii.register_function(
        PUBLISH_EVENTS,
        RegisterFunction::new_async(move |req: PublishEventsRequest| {
            let st = st.clone();
            async move {
                let emitter = fs_emitter(&st).await?;
                let published = emitter.emit_envelopes(&req.events).await;
                Ok::<_, Error>(PublishEventsResponse { published })
            }
        })
        .description(
            "Internal store protocol: ingest a bridged instance's event envelopes and call this \
             instance's session::on-* event functions and session::store::on-events with them.",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    tracing::info!("session::store::* protocol registered (28 functions)");
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::{BridgeBackendConfig, StorageAdapter, WorkerConfig};
    use crate::runtime::{SessionBuildContext, build_runtime};

    #[tokio::test]
    async fn store_protocol_gated_off_in_bridge_mode() {
        let iii = Arc::new(iii_sdk::register_worker(
            "ws://127.0.0.1:59641",
            iii_sdk::InitOptions::default(),
        ));
        let cfg = WorkerConfig {
            adapter: StorageAdapter::Bridge(BridgeBackendConfig {
                url: "ws://127.0.0.1:59642".to_string(),
                timeout_ms: 5000,
            }),
            ..WorkerConfig::default()
        };
        let config_cell = Arc::new(tokio::sync::RwLock::new(Arc::new(cfg.clone())));
        let ctx = Arc::new(SessionBuildContext {
            iii,
            local_url: "ws://127.0.0.1:59641".to_string(),
            config_cell,
        });
        let runtime = build_runtime(&cfg, &ctx).expect("bridge runtime builds");
        let state = AppState::new(runtime, ctx);

        assert!(
            fs_store(&state).await.is_err(),
            "raw store protocol must be refused in bridge mode"
        );
        assert!(
            fs_emitter(&state).await.is_err(),
            "publish-events ingest must be refused in bridge mode"
        );
    }

    pub(crate) const OVER_ONE_MESSAGE: u64 = MAX_WHOLE_BYTES + 1;

    /// A bridge from before ranged reads asks for the whole file: one no
    /// message carries is refused by its size, before a byte is read.
    #[tokio::test]
    async fn a_whole_read_no_message_carries_is_refused_unread() {
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn SessionStore> =
            Arc::new(crate::store::FsStore::new(dir.path()).unwrap());
        for (id, size) in [
            ("a_1", 1),
            ("a_2", MAX_WHOLE_BYTES),
            ("a_3", OVER_ONE_MESSAGE),
        ] {
            let meta: AttachmentMeta = serde_json::from_value(json!({
                "attachment_id": id, "session_id": "s_1", "name": id, "mime": "",
                "size": size, "sha256": "", "created_at": 1
            }))
            .unwrap();
            store.put_attachment(&meta, b"x").await.unwrap();
            std::fs::remove_file(dir.path().join(format!("attachments/s_1/{id}.bin"))).unwrap();
            let req = AttachmentIdRequest {
                session_id: "s_1".into(),
                attachment_id: id.into(),
            };
            let refused = get_attachment(store.clone(), req).await.unwrap_err();
            let refused = refused.to_string();
            // Without its bytes, a file that was read says they are missing.
            assert_eq!(
                refused.contains("session/attachment_too_large"),
                size > MAX_WHOLE_BYTES,
                "{refused}"
            );
        }
    }
}
