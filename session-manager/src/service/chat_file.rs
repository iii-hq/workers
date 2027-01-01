//! `session::export` and `session::import`: a whole session out of the store
//! and into it, as the records of [`crate::chat_file`].
//!
//! An export keeps nothing between its calls: the cursor says how far it got
//! and how long the session's log was when it began. A log of another length
//! means somebody wrote meanwhile, and the export has to begin again.
//!
//! An import writes entries and attachments as they come and the session's
//! metadata last, as `session::fork` does, so nobody sees half a session. A
//! large attachment is read in pieces, and staged by the store like an upload
//! in parts, so neither side holds one whole. How far an import got is kept in
//! memory. After a restart of the worker the caller begins again with part 0,
//! which clears what the first try left.

use super::*;

use crate::chat_file::{ChatEnd, ChatFile, ChatHead, ChatRecord, FORMAT, KEPT_METADATA};
use crate::functions::export::{ExportRequest, ExportResponse};
use crate::functions::import::{ImportRequest, ImportResponse};
use crate::store::{FinishedUpload, StagedUpload, StartedUpload};
use crate::types::JsonMap;

/// About how many bytes of JSON one part of an export holds. One entry can
/// be larger; it then has a part to itself.
const PART_BYTES: usize = 4 * 1024 * 1024;
/// The least of an attachment a part takes, so that a nearly full part does
/// not end with crumbs.
const MIN_PIECE: usize = 64 * 1024;
/// The most entries read from the store at once.
const READ_ENTRIES: usize = 64;
/// An import nobody has continued for this long is given up when another one
/// begins.
const IDLE_MS: i64 = 60 * 60 * 1000;
const MAX_ID_LEN: usize = 512;
/// An attachment's id is part of a file name.
const MAX_ATTACHMENT_ID_LEN: usize = 128;

#[derive(Debug, Default, Serialize, Deserialize)]
struct ExportCursor {
    /// The log's length when the export began.
    log: u64,
    /// Entries given so far.
    entry: usize,
    /// Attachments the entries given so far point at.
    files: Vec<String>,
    /// Attachments given so far, and how much of the next one.
    file: usize,
    offset: usize,
    missing: Vec<String>,
}

/// The lines of one part of an export, and how long they are together.
#[derive(Default)]
struct Part {
    lines: Vec<String>,
    bytes: usize,
}

impl Part {
    fn push(&mut self, record: &ChatRecord) -> Result<(), SessionError> {
        self.push_line(line_of(record)?);
        Ok(())
    }

    fn push_line(&mut self, line: String) {
        self.bytes += line.len();
        self.lines.push(line);
    }
}

fn line_of(record: &ChatRecord) -> Result<String, SessionError> {
    serde_json::to_string(record).map_err(|e| SessionError::Storage(format!("chat record: {e}")))
}

/// An attachment up to this size is held in memory until its last byte is in;
/// a larger one is staged by the store.
const STAGED_ABOVE: u64 = UPLOAD_CHUNK_BYTES as u64;

/// Where the bytes of an attachment are while they come in.
enum Incoming {
    Held(Vec<u8>),
    Staged { upload_id: String, received: u64 },
}

impl Incoming {
    fn received(&self) -> u64 {
        match self {
            Self::Held(bytes) => bytes.len() as u64,
            Self::Staged { received, .. } => *received,
        }
    }
}

/// An import under way.
pub(super) struct Import {
    next_part: u64,
    /// [`Clock::now_ms`] at the last part.
    used: i64,
    head: ChatHead,
    title: Option<String>,
    harness: Option<String>,
    metadata: Option<JsonMap>,
    entries: HashSet<String>,
    messages: u64,
    files: HashSet<String>,
    /// The session's metadata is being written.
    finishing: bool,
    /// The attachment whose bytes are coming in.
    open: Option<(ChatFile, Incoming)>,
}

impl SessionService {
    pub async fn export(&self, req: ExportRequest) -> Result<ExportResponse, SessionError> {
        let id = req.session_id.as_str();
        // The length first: whatever is written after it, the title too, shows.
        let log = self.log_bytes(id).await?;
        let meta = self.meta_or_not_found(id).await?;
        let mut at = match &req.cursor {
            None => ExportCursor {
                log,
                ..ExportCursor::default()
            },
            Some(raw) => decode_cursor(raw)?,
        };
        if at.log != log {
            return Err(changed(id));
        }

        let _pin = PinnedSession::new(self.store.as_ref(), id);
        let summaries = self.store.list_entry_summaries(id).await?;
        let order = parents_first(&summaries);
        if at.entry > order.len() || at.file > at.files.len() {
            return Err(SessionError::InvalidCursor(
                "the cursor is not of this session".into(),
            ));
        }
        let mut part = Part::default();
        if req.cursor.is_none() {
            part.push(&ChatRecord::Chat(self.head_of(&meta, &order).await?))?;
        }

        self.export_entries(id, &order, &mut at, &mut part).await?;
        if at.entry == order.len() {
            self.export_files(id, &mut at, &mut part).await?;
        }
        let whole = at.entry == order.len() && at.file == at.files.len();
        if whole {
            part.push(&ChatRecord::End(ChatEnd {
                entries: order.len() as u64,
                files: at.files.len().saturating_sub(at.missing.len()) as u64,
                missing_files: std::mem::take(&mut at.missing),
                missing_entries: (summaries.len() - order.len()) as u64,
            }))?;
            crate::memory::release_free_memory();
        }
        // A write while this part was read may be in it, or half in it.
        if self.log_bytes(id).await? != log {
            return Err(changed(id));
        }
        Ok(ExportResponse {
            lines: part.lines,
            next_cursor: (!whole).then(|| encode_cursor(&at)),
        })
    }

    /// The length of the session's log. Every write to a session adds to it.
    async fn log_bytes(&self, session_id: &str) -> Result<u64, SessionError> {
        let sizes = self.store.stored_sizes(&[session_id.to_string()]).await?;
        Ok(sizes.get(session_id).map_or(0, |s| s.transcript_bytes))
    }

    async fn head_of(
        &self,
        meta: &SessionMeta,
        order: &[&EntrySummary],
    ) -> Result<ChatHead, SessionError> {
        let active = self.store.get_active_leaf(&meta.session_id).await?;
        if let Some(leaf) = &active
            && !order.iter().any(|e| *e.id == **leaf)
        {
            return Err(SessionError::Storage(format!(
                "the active path of session {} is damaged at entry {leaf}",
                meta.session_id
            )));
        }
        Ok(ChatHead {
            format: FORMAT,
            session_id: meta.session_id.clone(),
            title: meta.title.clone(),
            description: meta.description.clone(),
            kind: meta.kind,
            harness: meta.harness.clone(),
            created_at: meta.created_at,
            active_entry_id: active,
            metadata: kept_metadata(meta.metadata.as_ref()),
        })
    }

    async fn export_entries(
        &self,
        session_id: &str,
        order: &[&EntrySummary],
        at: &mut ExportCursor,
        part: &mut Part,
    ) -> Result<(), SessionError> {
        let mut seen: HashSet<String> = at.files.iter().cloned().collect();
        while at.entry < order.len() && part.bytes < PART_BYTES {
            let mut ids = Vec::new();
            let mut planned = part.bytes;
            for summary in order[at.entry..].iter().take(READ_ENTRIES) {
                planned = planned.saturating_add(summary.size as usize);
                if !ids.is_empty() && planned > PART_BYTES {
                    break;
                }
                ids.push(summary.id.to_string());
            }
            let entries = self.store.get_entries(session_id, &ids).await?;
            if entries.len() != ids.len() {
                return Err(changed(session_id));
            }
            for entry in entries {
                let files = referenced_attachment_ids(&[&entry]);
                // The store may not know the sizes, so the line is measured.
                let line = line_of(&ChatRecord::Entry { entry })?;
                if part.bytes > 0 && part.bytes + line.len() > PART_BYTES {
                    return Ok(());
                }
                part.push_line(line);
                for id in files {
                    if seen.insert(id.clone()) {
                        at.files.push(id);
                    }
                }
                at.entry += 1;
            }
        }
        Ok(())
    }

    async fn export_files(
        &self,
        session_id: &str,
        at: &mut ExportCursor,
        part: &mut Part,
    ) -> Result<(), SessionError> {
        while at.file < at.files.len() && part.bytes < PART_BYTES {
            let id = at.files[at.file].clone();
            // Base64 turns three bytes into four.
            let room = ((PART_BYTES - part.bytes) / 4 * 3).max(MIN_PIECE);
            let read = self
                .store
                .read_attachment(session_id, &id, at.offset as u64, room as u64)
                .await?;
            let Some((meta, data)) = read else {
                if at.offset > 0 {
                    return Err(changed(session_id));
                }
                at.missing.push(id);
                at.file += 1;
                continue;
            };
            let size = meta.size;
            if at.offset == 0 {
                // Not counted: were the part full now, the next one would
                // announce the file again.
                part.lines
                    .push(line_of(&ChatRecord::File(ChatFile::of(meta)))?);
            }
            if data.is_empty() && (at.offset as u64) < size {
                return Err(SessionError::Storage(format!(
                    "attachment {id} has {} of its {size} bytes",
                    at.offset
                )));
            }
            if !data.is_empty() {
                part.push(&ChatRecord::FileBytes {
                    attachment_id: id,
                    offset: at.offset as u64,
                    data: BASE64.encode(&data),
                })?;
                at.offset += data.len();
            }
            if at.offset as u64 >= size {
                at.file += 1;
                at.offset = 0;
            }
        }
        Ok(())
    }

    pub async fn import(&self, req: ImportRequest) -> ServiceResult<ImportResponse> {
        if req.import_id.is_empty() || req.import_id.len() > MAX_ID_LEN {
            return Err(SessionError::InvalidRequest(format!(
                "import_id must have 1 to {MAX_ID_LEN} characters"
            )));
        }
        let id = imported_session_id(&req.import_id);
        if req.part == 0 {
            self.drop_idle_imports().await?;
        }
        let _guard = self.lock_session(&id).await;
        let _search = self.invalidate_search_doc_on_exit(&id);
        if let Some(meta) = self.store.get_meta(&id).await? {
            return Ok((done(meta), vec![]));
        }

        let taken = self.imports().remove(&id);
        if req.cancel {
            self.drop_unfinished(&id).await?;
            return Ok((
                ImportResponse {
                    session_id: id,
                    next_part: None,
                    meta: None,
                },
                vec![],
            ));
        }
        let mut lines = req.lines.into_iter();
        let mut import = if req.part == 0 {
            // What a try before this one may have left.
            self.drop_unfinished(&id).await?;
            Import::begin(lines.next(), req.title, req.harness, req.metadata)?
        } else {
            let import = taken.ok_or_else(|| {
                SessionError::ImportNotStarted(format!(
                    "import {} is not under way: begin again with part 0",
                    req.import_id
                ))
            })?;
            let next = import.next_part;
            if req.part != next {
                self.imports().insert(id.clone(), import);
                if req.part > next {
                    return Err(SessionError::InvalidRequest(format!(
                        "part {next} comes next, not part {}",
                        req.part
                    )));
                }
                return Ok((under_way(id, next), vec![]));
            }
            import
        };

        let taken = match self.take_lines(&id, &mut import, lines).await {
            Ok(None) if req.last => Err(broken("its end is missing")),
            taken => taken,
        };
        match taken {
            Ok(None) => {
                import.next_part += 1;
                import.used = self.clock.now_ms();
                let next = import.next_part;
                self.imports().insert(id.clone(), import);
                Ok((under_way(id, next), vec![]))
            }
            Ok(Some(meta)) => {
                crate::memory::release_free_memory();
                let event = created_event(&meta);
                Ok((done(meta), vec![event]))
            }
            // The last write can have arrived although its answer did not (a
            // bridge's timeout): then the session is whole.
            Err(e) => match self.store.get_meta(&id).await {
                Ok(Some(meta)) => {
                    let event = created_event(&meta);
                    Ok((done(meta), vec![event]))
                }
                // Unless that write is still on its way.
                Ok(None) if !import.finishing => {
                    if let Err(left) = self.drop_unfinished(&id).await {
                        tracing::warn!(session_id = %id, error = %left, "import: could not remove what a failed import wrote");
                    }
                    Err(e)
                }
                // Nobody knows yet whether it is whole: part 0 finds out. Is it,
                // then without an event, as nobody can tell whose write it was.
                _ => Err(e),
            },
        }
    }

    /// Store what `lines` say; the session's metadata once the last one is in.
    async fn take_lines(
        &self,
        session_id: &str,
        import: &mut Import,
        mut lines: impl Iterator<Item = String> + Send,
    ) -> Result<Option<SessionMeta>, SessionError> {
        while let Some(line) = lines.next() {
            match read_record(&line)? {
                ChatRecord::Entry { entry } => {
                    import.check_entry(&entry)?;
                    self.store.put_entry(session_id, &entry).await?;
                    import.messages += u64::from(matches!(entry, SessionEntry::Message { .. }));
                    import.entries.insert(entry.id().to_string());
                }
                ChatRecord::File(file) => {
                    self.check_file(import, &file).await?;
                    import.files.insert(file.attachment_id.clone());
                    let incoming = self.open_file(session_id, &file).await?;
                    import.open = Some((file, incoming));
                    self.store_full_file(session_id, import).await?;
                }
                ChatRecord::FileBytes {
                    attachment_id,
                    offset,
                    data,
                } => {
                    let bytes = import.next_bytes(&attachment_id, offset, &data)?;
                    self.take_bytes(session_id, import, offset, bytes).await?;
                    self.store_full_file(session_id, import).await?;
                }
                ChatRecord::End(end) => {
                    import.check_end(&end)?;
                    if lines.next().is_some() {
                        return Err(broken("something follows its end"));
                    }
                    return self.finish_import(session_id, import).await.map(Some);
                }
                ChatRecord::Chat(_) => return Err(broken("it begins twice")),
            }
        }
        Ok(None)
    }

    async fn check_file(&self, import: &Import, file: &ChatFile) -> Result<(), SessionError> {
        let id = &file.attachment_id;
        if import.open.is_some() {
            return Err(broken("an attachment is cut off"));
        }
        if import.files.contains(id) {
            return Err(broken(&format!("attachment {id} comes twice")));
        }
        check_id(id)?;
        if file.name.trim().is_empty() {
            return Err(broken(&format!("attachment {id} has no name")));
        }
        let config = self.config.read().await;
        let max = config.max_attachment_bytes.max(config.max_upload_bytes);
        drop(config);
        if file.size > max {
            return Err(SessionError::AttachmentTooLarge(format!(
                "attachment {} is {} bytes; the limit is {max} bytes",
                file.name, file.size
            )));
        }
        Ok(())
    }

    /// An attachment is also looked up by its id alone, so one id must mean
    /// the same file in every session.
    async fn check_same_file(&self, file: &ChatFile) -> Result<(), SessionError> {
        let id = &file.attachment_id;
        for owner in self.store.attachment_owners(id).await? {
            let held = self.store.list_attachments(&owner).await?;
            if held.iter().any(|a| {
                a.attachment_id == *id
                    && (&a.sha256, &a.name, &a.mime) != (&file.sha256, &file.name, &file.mime)
            }) {
                return Err(SessionError::InvalidRequest(format!(
                    "another file has the attachment id {id} already"
                )));
            }
        }
        Ok(())
    }

    /// Where the bytes of `file` go.
    async fn open_file(&self, session_id: &str, file: &ChatFile) -> Result<Incoming, SessionError> {
        if file.size <= STAGED_ABOVE {
            return Ok(Incoming::Held(Vec::new()));
        }
        let asked = StagedUpload {
            upload_id: self.ids.upload_id(),
            session_id: session_id.to_string(),
            attachment_id: file.attachment_id.clone(),
            name: file.name.clone(),
            asked_name: file.name.clone(),
            client_key: None,
            mime: file.mime.clone(),
            size: file.size,
            received: 0,
            touched_at: self.clock.now_ms(),
            finished: false,
        };
        let fits = file.size <= self.config.read().await.max_attachment_bytes;
        match self.store.create_upload(&asked).await? {
            // Two files of a session have one name only when it is older than
            // the numbers, and then both fit.
            Some(StartedUpload::Open { upload }) if upload.name != file.name && fits => {
                self.store
                    .delete_upload(session_id, &upload.upload_id)
                    .await?;
                Ok(Incoming::Held(Vec::new()))
            }
            Some(StartedUpload::Open { upload }) => Ok(Incoming::Staged {
                upload_id: upload.upload_id,
                received: 0,
            }),
            // It fits in memory too, so other people's uploads don't stop it.
            Some(StartedUpload::Full { .. }) | None if fits => Ok(Incoming::Held(Vec::new())),
            Some(StartedUpload::Full { open, .. }) => Err(SessionError::TooManyUploads(format!(
                "{open} uploads are open; finish or abort one first"
            ))),
            Some(StartedUpload::OtherFile { .. }) => Err(SessionError::Storage(format!(
                "attachment {} could not be staged",
                file.name
            ))),
            None => Err(SessionError::UploadsUnavailable(format!(
                "attachment {} needs a main session-manager that takes uploads in parts",
                file.name
            ))),
        }
    }

    /// Add `bytes`, which [`Import::next_bytes`] checked, to the open
    /// attachment.
    async fn take_bytes(
        &self,
        session_id: &str,
        import: &mut Import,
        offset: u64,
        bytes: Vec<u8>,
    ) -> Result<(), SessionError> {
        match import.open.as_mut().map(|(_, incoming)| incoming) {
            Some(Incoming::Held(held)) => held.extend_from_slice(&bytes),
            Some(Incoming::Staged {
                upload_id,
                received,
            }) => {
                let length = bytes.len() as u64;
                let now = self.clock.now_ms();
                let appended = self
                    .store
                    .append_upload(session_id, upload_id, offset, bytes, now)
                    .await?;
                if !appended.is_some_and(|appended| appended.accepted) {
                    return Err(SessionError::Storage(format!(
                        "the store lost what came in of an attachment of session {session_id}"
                    )));
                }
                *received += length;
            }
            None => {}
        }
        Ok(())
    }

    /// Store the open attachment once all its bytes are in.
    async fn store_full_file(
        &self,
        session_id: &str,
        import: &mut Import,
    ) -> Result<(), SessionError> {
        let Some((file, incoming)) = import
            .open
            .take_if(|(file, incoming)| incoming.received() == file.size)
        else {
            return Ok(());
        };
        let damaged = |name: &str| broken(&format!("the bytes of attachment {name} are damaged"));
        match incoming {
            Incoming::Held(bytes) => {
                if format!("{:x}", Sha256::digest(&bytes)) != file.sha256 {
                    return Err(damaged(&file.name));
                }
                self.check_same_file(&file).await?;
                self.store
                    .put_attachment(&file.into_meta(session_id), &bytes)
                    .await?;
            }
            Incoming::Staged { upload_id, .. } => {
                self.check_same_file(&file).await?;
                let now = self.clock.now_ms();
                match self
                    .store
                    .finish_upload(session_id, &upload_id, Some(&file.sha256), now)
                    .await?
                {
                    FinishedUpload::Done { .. } => {}
                    FinishedUpload::Mismatch { .. } => return Err(damaged(&file.name)),
                    FinishedUpload::Incomplete { .. } | FinishedUpload::Unknown => {
                        return Err(SessionError::Storage(format!(
                            "attachment {} could not be kept",
                            file.name
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    async fn finish_import(
        &self,
        session_id: &str,
        import: &mut Import,
    ) -> Result<SessionMeta, SessionError> {
        if let Some(leaf) = &import.head.active_entry_id {
            self.store.set_active_leaf(session_id, leaf).await?;
        }
        let head = &import.head;
        let mut metadata = kept_metadata(head.metadata.as_ref()).unwrap_or_default();
        metadata.extend(import.metadata.take().unwrap_or_default());
        let meta = SessionMeta {
            session_id: session_id.to_string(),
            title: import.title.take().unwrap_or_else(|| head.title.clone()),
            description: head.description.clone(),
            status: SessionStatus::Idle,
            status_reason: None,
            kind: head.kind,
            harness: import.harness.take(),
            earlier_harnesses: None,
            metadata: (!metadata.is_empty()).then_some(metadata),
            forked_from: None,
            draft: None,
            draft_attachments: None,
            created_at: head.created_at,
            updated_at: self.clock.now_ms(),
            message_count: import.messages,
        };
        import.finishing = true;
        self.store.put_meta(&meta).await?;
        Ok(meta)
    }

    fn imports(&self) -> std::sync::MutexGuard<'_, HashMap<String, Import>> {
        self.imports
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub(super) fn is_being_imported(&self, session_id: &str) -> bool {
        self.imports().contains_key(session_id)
    }

    async fn drop_idle_imports(&self) -> Result<(), SessionError> {
        let before = self.clock.now_ms() - IDLE_MS;
        let idle: Vec<String> = self
            .imports()
            .iter()
            .filter(|(_, import)| import.used < before)
            .map(|(id, _)| id.clone())
            .collect();
        for id in idle {
            let _guard = self.lock_session(&id).await;
            // It may have gone on while this waited for the lock.
            let still = self.imports().get(&id).is_some_and(|i| i.used < before);
            if still {
                self.imports().remove(&id);
                self.drop_unfinished(&id).await?;
            }
        }
        Ok(())
    }

    /// Remove what an import wrote before it was whole. The caller holds the
    /// session's lock and knows that the session has no metadata.
    async fn drop_unfinished(&self, session_id: &str) -> Result<(), SessionError> {
        self.store.delete_active_leaf(session_id).await?;
        self.store.delete_entries(session_id).await?;
        self.store.delete_attachments(session_id).await?;
        Ok(())
    }
}

impl Import {
    fn begin(
        first: Option<String>,
        title: Option<String>,
        harness: Option<String>,
        metadata: Option<JsonMap>,
    ) -> Result<Self, SessionError> {
        let first = first.unwrap_or_default();
        // The number before the rest: a later format may look different.
        #[derive(Deserialize)]
        struct Format {
            record: String,
            format: u64,
        }
        let format = match serde_json::from_str::<Format>(&first) {
            Ok(head) if head.record == "chat" && head.format > 0 => head.format,
            _ => return Err(broken("it does not begin with a chat")),
        };
        if format > u64::from(FORMAT) {
            return Err(SessionError::InvalidRequest(format!(
                "this chat has format {format}; this version of session-manager reads up to {FORMAT}"
            )));
        }
        let ChatRecord::Chat(head) = read_record(&first)? else {
            return Err(broken("it does not begin with a chat"));
        };
        archive::refuse_archived_at_write(
            metadata.iter().flat_map(|m| m.keys()).map(String::as_str),
        )?;
        Ok(Self {
            next_part: 0,
            used: 0,
            harness: checked_harness(harness.or_else(|| head.harness.clone()))?,
            head,
            title,
            metadata,
            entries: HashSet::new(),
            messages: 0,
            files: HashSet::new(),
            finishing: false,
            open: None,
        })
    }

    fn check_entry(&self, entry: &SessionEntry) -> Result<(), SessionError> {
        let id = entry.id();
        if id.is_empty() || id.len() > MAX_ID_LEN {
            return Err(broken("an entry has no usable id"));
        }
        if self.entries.contains(id) {
            return Err(broken(&format!("entry {id} comes twice")));
        }
        match entry.parent_id() {
            Some(parent) if !self.entries.contains(parent) => Err(broken(&format!(
                "entry {id} follows {parent}, which did not come before it"
            ))),
            _ => Ok(()),
        }
    }

    /// The next piece of the open attachment, checked against what was
    /// announced.
    fn next_bytes(&self, id: &str, offset: u64, data: &str) -> Result<Vec<u8>, SessionError> {
        let Some((file, incoming)) = self.open.as_ref().filter(|(f, _)| f.attachment_id == id)
        else {
            return Err(broken(&format!("attachment {id} was not announced")));
        };
        if offset != incoming.received() {
            return Err(broken(&format!("a piece of {} is missing", file.name)));
        }
        let piece = BASE64
            .decode(data)
            .map_err(|e| broken(&format!("a piece of {} is not base64: {e}", file.name)))?;
        if piece.is_empty() || offset + piece.len() as u64 > file.size {
            return Err(broken(&format!("{} has another size", file.name)));
        }
        Ok(piece)
    }

    fn check_end(&self, end: &ChatEnd) -> Result<(), SessionError> {
        if self.open.is_some() {
            return Err(broken("an attachment is cut off"));
        }
        if end.entries != self.entries.len() as u64 || end.files != self.files.len() as u64 {
            return Err(broken(&format!(
                "it says {} entries and {} attachments, but {} and {} came",
                end.entries,
                end.files,
                self.entries.len(),
                self.files.len()
            )));
        }
        match &self.head.active_entry_id {
            Some(leaf) if !self.entries.contains(leaf) => {
                Err(broken("its last message is missing"))
            }
            _ => Ok(()),
        }
    }
}

/// Every entry that hangs together with a root, parents before children;
/// entries of one parent by id, so that every call gives the same order.
fn parents_first(summaries: &[EntrySummary]) -> Vec<&EntrySummary> {
    let mut children: HashMap<Option<&str>, Vec<&EntrySummary>> = HashMap::new();
    for summary in summaries {
        children
            .entry(summary.parent_id.as_deref())
            .or_default()
            .push(summary);
    }
    for siblings in children.values_mut() {
        // Backwards: the stack below hands them out from its end.
        siblings.sort_unstable_by(|a, b| b.id.cmp(&a.id));
    }
    let mut order = Vec::with_capacity(summaries.len());
    let mut next = children.remove(&None::<&str>).unwrap_or_default();
    while let Some(entry) = next.pop() {
        order.push(entry);
        if let Some(below) = children.remove(&Some(&*entry.id)) {
            next.extend(below);
        }
    }
    order
}

fn read_record(line: &str) -> Result<ChatRecord, SessionError> {
    serde_json::from_str(line).map_err(|e| broken(&format!("a line can't be read: {e}")))
}

fn kept_metadata(metadata: Option<&JsonMap>) -> Option<JsonMap> {
    let kept: JsonMap = metadata?
        .iter()
        .filter(|(key, _)| KEPT_METADATA.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    (!kept.is_empty()).then_some(kept)
}

/// The new session's id, the same for the same `import_id`.
fn imported_session_id(import_id: &str) -> String {
    let hash = format!(
        "{:x}",
        Sha256::digest(format!("session::import\n{import_id}"))
    );
    format!("s_{}", &hash[..32])
}

/// Attachment ids go into prompts and file names; the store's own look so.
fn check_id(id: &str) -> Result<(), SessionError> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if id.is_empty() || id.len() > MAX_ATTACHMENT_ID_LEN || !id.chars().all(plain) {
        return Err(broken("an attachment has no usable id"));
    }
    Ok(())
}

fn under_way(session_id: String, next_part: u64) -> ImportResponse {
    ImportResponse {
        session_id,
        next_part: Some(next_part),
        meta: None,
    }
}

fn done(meta: SessionMeta) -> ImportResponse {
    ImportResponse {
        session_id: meta.session_id.clone(),
        next_part: None,
        meta: Some(meta),
    }
}

fn broken(why: &str) -> SessionError {
    SessionError::InvalidRequest(format!("this is not a whole chat: {why}"))
}

fn changed(session_id: &str) -> SessionError {
    SessionError::Changed(format!(
        "session {session_id} was written to meanwhile: begin the export again"
    ))
}

#[cfg(test)]
mod tests;
