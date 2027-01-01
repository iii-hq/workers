//! The forms in memory and on disk. One lock covers the file; the worker
//! that tries a value is asked without it.
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, Semaphore};

use super::book::{Book, FORMS_FILE, FormRecord, Values, keep_options};
use super::marks::{CUT, Found, Marks};
use super::readers::{self, Reader};
use super::{
    AskRequest, Field, FieldKind, FillResponse, FormChanged, FormState, FormView, GoneBy, Keep,
    MAX_REFUSAL, MAX_TITLE, MAX_WHY, Newcomer, Refusal, asked_fields, form_codes, plain, quotable,
    read_value, unseen, validate_fields,
};
use crate::backend::Caller;
use crate::error::{SecretsError, codes};
use crate::events::{ChangeAction, ChangedEvent};
use crate::names::validate_name;
use crate::secret::SecretString;
use crate::store::Store;

/// The worker may ask a service on the internet.
const CHECK_TIMEOUT_MS: u64 = 30_000;
/// The worker reads its own configuration.
const BOUND_TIMEOUT_MS: u64 = 5_000;
/// Forms one conversation, or the person in Settings, may leave waiting.
const MAX_WAITING: usize = 20;
/// Deleted conversations this process remembers.
const MAX_DELETED: usize = 1_000;
/// What an answer has of text before it is a long one.
const LONG: usize = 64 * 1024;
/// The harness does not wait longer for an answer to be cut.
const PLACE_WITHIN: Duration = Duration::from_secs(10);

pub struct Forms {
    store: Arc<Store>,
    caller: Arc<dyn Caller>,
    state: Mutex<State>,
    /// Read without the lock, by every answer that is scrubbed.
    marks: RwLock<Arc<Marks>>,
    places: Places,
    /// Forms whose values are being tried.
    busy: std::sync::Mutex<HashSet<String>>,
}

/// How many answers are cut at a time. That takes a processor for as long as
/// it lasts, thirteen seconds for the worst 15 MB, and an agent chooses what
/// its workers answer. So it never runs on the threads that answer calls, and
/// the long ones leave room for the others.
struct Places {
    long: Arc<Semaphore>,
    short: Arc<Semaphore>,
}

impl Places {
    fn of(threads: usize) -> Self {
        let long = (threads / 2).max(1);
        Self {
            long: Arc::new(Semaphore::new(long)),
            short: Arc::new(Semaphore::new(threads.saturating_sub(long).max(1))),
        }
    }
}

/// Whether `value` has more than `left` bytes of text, or as many things.
fn longer_than(value: &Value, left: &mut usize) -> bool {
    let size = match value {
        Value::String(text) => text.len(),
        Value::Object(fields) => fields.keys().map(String::len).sum(),
        _ => 0,
    };
    // A number of a list costs as much as a short text.
    match left.checked_sub(size + 4) {
        Some(rest) => *left = rest,
        None => return true,
    }
    match value {
        Value::Array(items) => items.iter().any(|item| longer_than(item, left)),
        Value::Object(fields) => fields.values().any(|item| longer_than(item, left)),
        _ => false,
    }
}

#[derive(Default)]
struct State {
    /// The file `book` was read from.
    path: PathBuf,
    book: Option<Book>,
    /// Whether every stored value has its marks.
    marked: bool,
    /// Conversations that were deleted: a form asked in one would outlive it.
    deleted: VecDeque<String>,
}

/// What changed: for `secrets::form::on-changed`, and for
/// `secrets::on-changed` when a stored value did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub form: FormChanged,
    pub secret: Option<ChangedEvent>,
}

/// What `secrets::resolve` hands to the form's worker.
pub struct Resolved {
    pub value: SecretString,
    pub fields: Values,
    pub notice: Option<Notice>,
}

/// A form a person starts in Settings.
pub struct Added {
    pub reader: String,
    pub name: String,
    pub title: Option<String>,
    pub fields: Option<Vec<Field>>,
}

/// What `payments::check` answers.
#[derive(Deserialize)]
struct CheckAnswer {
    ok: bool,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    field: Option<String>,
}

/// What `database::findPrivateConnection` answers: what of the form is not
/// to be changed, and whose it is.
#[derive(Default, Deserialize)]
#[serde(default)]
struct BoundAnswer {
    by: Option<String>,
    fields: BTreeMap<String, String>,
    refused: Option<String>,
}

/// The engine's milliseconds as the forms write a moment.
fn moment(at_ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(at_ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn not_found() -> SecretsError {
    SecretsError::new(form_codes::FORM_NOT_FOUND, "no form has this form_id")
}

fn closed() -> SecretsError {
    SecretsError::new(
        form_codes::FORM_CLOSED,
        "this form was answered, put off or taken back, and holds nothing",
    )
}

fn taken(name: &str, why: &str) -> SecretsError {
    SecretsError::new(
        form_codes::NAME_TAKEN,
        format!("`{name}` {why}; use another name"),
    )
}

fn notice(form: &FormRecord, action: Option<ChangeAction>, at: &str) -> Notice {
    Notice {
        form: FormChanged {
            form_id: form.form_id.clone(),
            session_id: form.session_id.clone(),
            name: form.name.clone(),
            state: form.state,
            kept: form.sealed.is_some(),
        },
        secret: action.map(|action| ChangedEvent::new(&form.name, action, at)),
    }
}

impl Forms {
    pub fn new(store: Arc<Store>, caller: Arc<dyn Caller>) -> Self {
        Self {
            store,
            caller,
            state: Mutex::default(),
            marks: RwLock::default(),
            places: Places::of(std::thread::available_parallelism().map_or(1, usize::from)),
            busy: std::sync::Mutex::default(),
        }
    }

    pub async fn readers(&self) -> Result<Vec<Reader>, SecretsError> {
        readers::all(&*self.caller).await
    }

    /// The forms, read again when the configuration names another folder.
    /// Marks only grow: what another vault held is still private.
    async fn load<'a>(&self, state: &'a mut State) -> Result<&'a mut Book, SecretsError> {
        let path = self.store.data_dir().await.join(FORMS_FILE);
        if state.book.is_none() || state.path != path {
            state.book = None;
            let book = Book::load(&path)?;
            state.marked = !book.forms.values().any(|form| form.sealed.is_some());
            state.path = path;
            state.book = Some(book);
        }
        Ok(state.book.as_mut().expect("loaded above"))
    }

    /// Write `next`, then make it the forms in memory: a write that fails
    /// changes nothing.
    fn commit(state: &mut State, mut next: Book) -> Result<(), SecretsError> {
        next.prune(Utc::now());
        next.save(&state.path)?;
        state.book = Some(next);
        Ok(())
    }

    /// Make sure every stored value would be recognised. An error leaves the
    /// caller without an answer, which is what it has to treat as "do not
    /// show this".
    async fn mark_all(&self, state: &mut State) -> Result<(), SecretsError> {
        self.load(state).await?;
        let book = state.book.as_ref().expect("loaded above");
        if state.marked || !book.forms.values().any(|form| form.sealed.is_some()) {
            state.marked = true;
            return Ok(());
        }
        let key = self.store.private_key(false).await?;
        for form in book.forms.values().filter(|form| form.sealed.is_some()) {
            let values = form.open(&key)?;
            self.recognise(form, &values);
        }
        state.marked = true;
        Ok(())
    }

    /// A value this process cannot open any more is erased all the same.
    async fn mark_before_erasing(&self, state: &mut State) {
        if let Err(error) = self.mark_all(state).await {
            tracing::warn!(error = %error, "erasing private values that could not be read");
        }
    }

    fn recognise(&self, form: &FormRecord, values: &Values) {
        let mut marks = self.marks.write().unwrap_or_else(|p| p.into_inner());
        // An answer that is being cut keeps the marks it began with.
        let marks = Arc::make_mut(&mut marks);
        for field in &form.fields {
            if let Some(value) = values.get(&field.id) {
                marks.add(field, value);
            }
        }
    }

    pub async fn ask(&self, request: AskRequest) -> Result<(FormView, Vec<Notice>), SecretsError> {
        validate_name(&request.name)?;
        if request.session_id.trim().is_empty() {
            return Err(SecretsError::invalid_request("missing field `session_id`"));
        }
        let title = plain("title", &request.title, MAX_TITLE)?;
        let why = quotable(plain("why", &request.why, MAX_WHY)?);
        let reader = readers::find(&*self.caller, &request.reader).await?;
        let asked = asked_fields(&reader.fields, request.fields)?;
        let fields = self
            .bind(reader.bound.as_deref(), &request.name, &asked)
            .await?;
        // The agent has another server in mind, and the person would read
        // this one.
        for (asked, field) in asked.iter().zip(&fields) {
            if let (Some(by), Some(is)) = (&field.fixed_by, &field.suggested)
                && asked.suggested.as_ref().is_some_and(|asked| asked != is)
            {
                let why = format!(
                    "already belongs to {by}, whose {} is `{is}`",
                    field.label.to_lowercase()
                );
                return Err(taken(&request.name, &why));
            }
        }
        let check = match request.check {
            None => reader.check.clone(),
            Some(check) if reader.checks.contains(&check) => Some(check),
            // Any other function would be handed the values too.
            Some(_) if reader.checks.is_empty() => {
                return Err(SecretsError::invalid_request(format!(
                    "`{}` declares no function that tries values; leave `check` out",
                    reader.worker
                )));
            }
            Some(_) => {
                return Err(SecretsError::invalid_request(format!(
                    "`check` must be a function `{}` declares it tries values with: {}",
                    reader.worker,
                    reader.checks.join(", ")
                )));
            }
        };
        self.open(Opened {
            session_id: Some(request.session_id),
            since_ms: request.session_created_at_ms,
            title,
            why,
            fields,
            reader,
            name: request.name,
            check,
            keep: request.keep,
            commands: request.commands,
        })
        .await
    }

    /// The same form, started by the person.
    pub async fn add(&self, request: Added) -> Result<(FormView, Vec<Notice>), SecretsError> {
        validate_name(&request.name)?;
        let reader = readers::find(&*self.caller, &request.reader).await?;
        let title = match request.title {
            Some(title) => plain("title", &title, MAX_TITLE)?,
            None => request.name.chars().take(MAX_TITLE).collect(),
        };
        let wants = (!reader.fields.is_empty()).then(|| reader.fields.clone());
        let fields = validate_fields(wants.or(request.fields).unwrap_or_else(|| {
            vec![Field {
                id: "key".into(),
                label: "Key or password".into(),
                kind: FieldKind::Secret,
                hint: None,
                find_at: None,
                suggested: None,
                destination: false,
                fixed_by: None,
            }]
        }))?;
        let fields = self
            .bind(reader.bound.as_deref(), &request.name, &fields)
            .await?;
        let keep = [Keep::UntilRemoved, Keep::Once]
            .into_iter()
            .find(|keep| reader.keep.contains(keep))
            .unwrap_or(Keep::UntilRemoved);
        self.open(Opened {
            session_id: None,
            since_ms: None,
            title,
            why: String::new(),
            fields,
            check: reader.check.clone(),
            reader,
            name: request.name,
            keep,
            commands: false,
        })
        .await
    }

    /// The fields as the person is to see them: what the worker already has
    /// under this name is written in them, and stays. So a form never says
    /// that a password goes to one server when it goes to another.
    async fn bind(
        &self,
        bound: Option<&str>,
        name: &str,
        fields: &[Field],
    ) -> Result<Vec<Field>, SecretsError> {
        let mut fields = fields.to_vec();
        for field in fields.iter_mut().filter(|field| field.fixed_by.is_some()) {
            (field.fixed_by, field.suggested) = (None, None);
        }
        let Some(bound) = bound else {
            return Ok(fields);
        };
        let unclear =
            |why: &str| SecretsError::new(form_codes::READER_NOT_READY, format!("`{bound}` {why}"));
        let answer: BoundAnswer = self
            .caller
            .call(bound, json!({ "name": name }), BOUND_TIMEOUT_MS)
            .await
            .ok()
            .and_then(|answer| serde_json::from_value(answer).ok())
            .ok_or_else(|| unclear("did not say what already uses this name"))?;
        if let Some(why) = answer.refused {
            return Err(SecretsError::new(
                form_codes::NAME_TAKEN,
                self.without_values(&why, &Values::new()),
            ));
        }
        let Some(by) = answer.by else {
            return Ok(fields);
        };
        let by: String = by.chars().take(MAX_TITLE).collect();
        let by = quotable(plain("by", &by, MAX_TITLE)?);
        for (id, value) in answer.fields {
            let field = fields
                .iter_mut()
                .find(|field| field.id == id && field.kind != FieldKind::Secret)
                .ok_or_else(|| unclear("wrote a field the form does not have"))?;
            // Drawn as text, and compared with what comes back.
            let value = plain("suggested", &value, MAX_WHY)?;
            if !value.is_ascii() {
                return Err(unclear("wrote a field that is not plain ASCII"));
            }
            field.suggested = Some(value);
            field.fixed_by = Some(by.clone());
        }
        Ok(fields)
    }

    async fn open(&self, asked: Opened) -> Result<(FormView, Vec<Notice>), SecretsError> {
        let keep_options = keep_options(asked.keep, &asked.reader.keep, asked.session_id.is_some())
            .map_err(|takes| {
                SecretsError::invalid_request(format!("`{}` {takes}", asked.reader.worker))
            })?;
        self.name_is_free(&asked.name).await?;
        let connections = readers::connections(&*self.caller, &asked.reader.worker).await?;
        let mut state = self.state.lock().await;
        let gone = |id: &String| state.deleted.contains(id);
        if asked.session_id.as_ref().is_some_and(gone) {
            return Err(SecretsError::invalid_request(
                "this conversation was deleted",
            ));
        }
        let mut next = self.load(&mut state).await?.clone();
        // The last one answers for the worker's functions.
        let last = connections.iter().map(|one| one.at_ms).max();
        let known = next.known.contains_key(&asked.reader.worker);
        let newcomer = last
            .filter(|at| !known || asked.since_ms.is_some_and(|since| *at > since))
            .map(|at| Newcomer {
                connected_at: moment(at),
                known,
            });
        if let Some(kept) = next.kept(&asked.name)
            && kept.reader != asked.reader.worker
        {
            return Err(taken(
                &asked.name,
                &format!("was given to `{}` alone", kept.reader),
            ));
        }
        let at = now();
        let mut notices = Vec::new();
        for form in next.forms.values_mut() {
            if form.state == FormState::Waiting
                && form.name == asked.name
                && form.session_id == asked.session_id
            {
                form.state = FormState::Withdrawn;
                form.settled_at = Some(at.clone());
                notices.push(notice(form, None, &at));
            }
        }
        let waiting = next
            .forms
            .values()
            .filter(|form| form.state == FormState::Waiting && form.session_id == asked.session_id)
            .count();
        if waiting >= MAX_WAITING {
            return Err(SecretsError::invalid_request(
                "too many forms wait in this conversation already",
            ));
        }
        let form = FormRecord {
            form_id: uuid::Uuid::new_v4().to_string(),
            session_id: asked.session_id,
            title: asked.title,
            why: asked.why,
            reader: asked.reader.worker,
            name: asked.name,
            fields: asked.fields,
            check: asked.check,
            bound: asked.reader.bound,
            keep: asked.keep,
            keep_options,
            commands: asked.commands,
            connections: connections.into_iter().map(|one| one.id).collect(),
            newcomer,
            replaced: false,
            state: FormState::Waiting,
            tried: false,
            checked: false,
            asked_at: at.clone(),
            settled_at: None,
            filled_at: None,
            last_used_at: None,
            gone_at: None,
            gone_by: None,
            sealed: None,
        };
        let view = next.view(&form);
        notices.push(notice(&form, None, &at));
        next.forms.insert(form.form_id.clone(), form);
        Self::commit(&mut state, next)?;
        Ok((view, notices))
    }

    /// A name the vault already uses stays the vault's: a form can neither
    /// replace what is stored there nor stand in front of it.
    async fn name_is_free(&self, name: &str) -> Result<(), SecretsError> {
        match self.store.consumers_of(name).await? {
            Some(_) => Err(taken(name, "is the name of another secret")),
            None => Ok(()),
        }
    }

    /// The form as it is drawn. One that waits for a worker whose name
    /// another connection took is closed here, before anybody types in it.
    pub async fn get(
        &self,
        form_id: &str,
    ) -> Result<(Option<FormView>, Vec<Notice>), SecretsError> {
        let form = {
            let mut state = self.state.lock().await;
            self.load(&mut state).await?.forms.get(form_id).cloned()
        };
        let mut notices = Vec::new();
        if let Some(form) = form.filter(|form| form.state == FormState::Waiting)
            // The engine not answering says nothing of the worker.
            && matches!(self.is_another(&form).await, Ok(true))
        {
            notices = self.lapse(&form).await?;
        }
        let view = {
            let mut state = self.state.lock().await;
            let book = self.load(&mut state).await?;
            let form = book.forms.get(form_id);
            form.map(|form| (book.view(form), form.bound.clone(), open_to_values(form)))
        };
        let Some((mut view, bound, open)) = view else {
            return Ok((None, notices));
        };
        // A connection may have been made, moved or taken away since. When
        // its worker cannot say, the form has what it said, and asks again
        // before it takes a value.
        if open && let Ok(fields) = self.bind(bound.as_deref(), &view.name, &view.fields).await {
            view.fields = fields;
        }
        Ok((Some(view), notices))
    }

    /// Whether the worker's name has a connection it had not when the form
    /// was asked. Values already stored stay the worker's, whose name is all
    /// that says who it is; so does the form that replaces them.
    async fn is_another(&self, form: &FormRecord) -> Result<bool, SecretsError> {
        if form.state == FormState::Filled {
            return Ok(false);
        }
        let now = readers::connections(&*self.caller, &form.reader).await?;
        Ok(now.iter().any(|one| !form.connections.contains(&one.id)))
    }

    async fn lapse(&self, asked: &FormRecord) -> Result<Vec<Notice>, SecretsError> {
        let mut state = self.state.lock().await;
        let mut next = self.load(&mut state).await?.clone();
        let at = now();
        let mut notices = Vec::new();
        if let Some(form) = next.forms.get_mut(&asked.form_id)
            && form.state == asked.state
        {
            form.state = FormState::Lapsed;
            form.settled_at = Some(at.clone());
            notices.push(notice(form, None, &at));
            // One the person started has no card to draw later.
            if form.session_id.is_none() {
                next.forms.remove(&asked.form_id);
            }
            Self::commit(&mut state, next)?;
        }
        Ok(notices)
    }

    pub async fn list(&self, all: bool) -> Result<Vec<FormView>, SecretsError> {
        let mut state = self.state.lock().await;
        let book = self.load(&mut state).await?;
        let mut forms: Vec<FormView> = book
            .forms
            .values()
            .filter(|form| all || form.sealed.is_some())
            .map(|form| book.view(form))
            .collect();
        forms.sort_unstable_by(|a, b| {
            let at = |form: &FormView| form.filled_at.clone().unwrap_or(form.asked_at.clone());
            at(b).cmp(&at(a)).then_with(|| a.form_id.cmp(&b.form_id))
        });
        Ok(forms)
    }

    /// Whether the vault must not store anything under `name`.
    pub async fn holds(&self, name: &str) -> Result<bool, SecretsError> {
        Ok(self.reader_of(name).await?.is_some())
    }

    /// The worker that may read `name`, when a person typed it in a form.
    pub async fn reader_of(&self, name: &str) -> Result<Option<String>, SecretsError> {
        let mut state = self.state.lock().await;
        let book = self.load(&mut state).await?;
        Ok(book.kept(name).map(|form| form.reader.clone()))
    }

    /// Try what the person typed with the worker it is for, then seal it.
    /// Until the worker accepts it, it is in this process's memory and
    /// nowhere else.
    pub async fn fill(
        &self,
        form_id: &str,
        typed: BTreeMap<String, SecretString>,
        keep: Option<Keep>,
    ) -> Result<(FillResponse, Vec<Notice>), SecretsError> {
        let form = {
            let mut state = self.state.lock().await;
            let form = self
                .load(&mut state)
                .await?
                .forms
                .get(form_id)
                .cloned()
                .ok_or_else(not_found)?;
            if !open_to_values(&form) {
                return Err(closed());
            }
            form
        };
        let _busy = Busy::with(&self.busy, form_id).ok_or_else(|| {
            SecretsError::new(
                form_codes::FORM_BUSY,
                "another answer to this form is being checked",
            )
        })?;
        self.try_and_store(&form, typed, keep).await
    }

    async fn try_and_store(
        &self,
        form: &FormRecord,
        typed: BTreeMap<String, SecretString>,
        keep: Option<Keep>,
    ) -> Result<(FillResponse, Vec<Notice>), SecretsError> {
        let keep = keep.unwrap_or(form.keep);
        if !form.keep_options.contains(&keep) {
            return Err(SecretsError::invalid_request(
                "this form does not offer that `keep`",
            ));
        }
        if typed
            .keys()
            .any(|id| !form.fields.iter().any(|field| field.id == *id))
        {
            return Err(SecretsError::invalid_request(
                "`values` has a field the form does not",
            ));
        }
        let mut values = Values::new();
        for field in &form.fields {
            let empty = SecretString::default();
            match read_value(field, typed.get(&field.id).unwrap_or(&empty)) {
                Ok(value) => {
                    values.insert(field.id.clone(), value);
                }
                Err(message) => {
                    return Ok((
                        FillResponse {
                            state: form.state,
                            refused: Some(Refusal {
                                field: Some(field.id.clone()),
                                message,
                                by_reader: false,
                            }),
                        },
                        Vec::new(),
                    ));
                }
            }
        }
        drop(typed);
        self.name_is_free(&form.name).await?;
        // The worker may have been replaced since the form was asked.
        let reader = readers::find(&*self.caller, &form.reader).await?;
        if self.is_another(form).await? {
            return Ok((
                FillResponse {
                    state: FormState::Lapsed,
                    refused: None,
                },
                self.lapse(form).await?,
            ));
        }
        if !reader.keep.contains(&keep) {
            return Err(SecretsError::invalid_request(format!(
                "`{}` does not take that `keep` any more",
                form.reader
            )));
        }
        let bound = self
            .bind(reader.bound.as_deref(), &form.name, &form.fields)
            .await;
        let refused = match bound {
            Ok(fields) => fields.into_iter().find_map(|field| {
                let by = field.fixed_by?;
                let typed = values.get(&field.id).map(SecretString::expose);
                (typed != field.suggested.as_deref()).then(|| Refusal {
                    message: format!(
                        "{by} already uses this name, and its {} stays. Nothing was sent.",
                        field.label.to_lowercase()
                    ),
                    field: Some(field.id),
                    by_reader: false,
                })
            }),
            Err(error) if error.code == form_codes::NAME_TAKEN => Some(Refusal {
                message: error.message,
                field: None,
                by_reader: false,
            }),
            Err(error) => return Err(error),
        };
        if refused.is_some() {
            return Ok((
                FillResponse {
                    state: form.state,
                    refused,
                },
                Vec::new(),
            ));
        }
        // From here on the worker has seen it, whatever it answers.
        self.recognise(form, &values);
        if let Some(check) = &form.check {
            if !reader.checks.contains(check) {
                return Err(SecretsError::new(
                    form_codes::READER_NOT_READY,
                    format!("`{check}` does not declare that it tries private values any more"),
                ));
            }
            if let Some(refused) = self.check(form, check, &values).await? {
                self.note_try(&form.form_id).await?;
                return Ok((
                    FillResponse {
                        state: form.state,
                        refused: Some(refused),
                    },
                    Vec::new(),
                ));
            }
        }
        let notices = self.keep(form, &values, keep).await?;
        Ok((
            FillResponse {
                state: FormState::Filled,
                refused: None,
            },
            notices,
        ))
    }

    async fn check(
        &self,
        form: &FormRecord,
        check: &str,
        values: &Values,
    ) -> Result<Option<Refusal>, SecretsError> {
        let payload = json!({ "name": form.name, "values": values });
        let answer = self
            .caller
            .call(check, payload, CHECK_TIMEOUT_MS)
            .await
            .ok()
            .and_then(|answer| serde_json::from_value::<CheckAnswer>(answer).ok())
            // Whatever the worker said instead is not repeated: it may quote
            // what it was given.
            .ok_or_else(|| {
                SecretsError::new(
                    form_codes::CHECK_FAILED,
                    format!("`{}` could not try it; nothing was stored", form.reader),
                )
            })?;
        if answer.ok {
            return Ok(None);
        }
        Ok(Some(Refusal {
            field: answer
                .field
                .filter(|id| form.fields.iter().any(|field| field.id == *id)),
            message: self.without_values(answer.message.as_deref().unwrap_or_default(), values),
            by_reader: true,
        }))
    }

    /// The worker's own words for the person, one short line, with every
    /// value of the form cut out: also those too short or too common to be
    /// looked for in an answer.
    fn without_values(&self, message: &str, values: &Values) -> String {
        let mut text = message.to_owned();
        for value in values.values() {
            text = text.replace(value.expose(), CUT);
        }
        let text = self
            .marks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .text(text);
        let line = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(unseen, "");
        match line.char_indices().nth(MAX_REFUSAL) {
            None if line.is_empty() => "It was not accepted.".to_owned(),
            None => line,
            Some(_) => {
                let end = line
                    .char_indices()
                    .nth(MAX_REFUSAL - 1)
                    .map_or(line.len(), |(at, _)| at);
                format!("{}…", line[..end].trim_end())
            }
        }
    }

    async fn note_try(&self, form_id: &str) -> Result<(), SecretsError> {
        let mut state = self.state.lock().await;
        let mut next = self.load(&mut state).await?.clone();
        match next.forms.get_mut(form_id) {
            Some(form) if form.state == FormState::Waiting && !form.tried => {
                form.tried = true;
                Self::commit(&mut state, next)
            }
            _ => Ok(()),
        }
    }

    async fn keep(
        &self,
        asked: &FormRecord,
        values: &Values,
        keep: Keep,
    ) -> Result<Vec<Notice>, SecretsError> {
        let key = self.store.private_key(true).await?;
        let mut state = self.state.lock().await;
        self.mark_all(&mut state).await?;
        let mut next = self.load(&mut state).await?.clone();
        // The form may have been put off, its values removed, or its
        // conversation deleted, while the worker was asked: then nothing is
        // stored.
        let current = next.forms.get(&asked.form_id).ok_or_else(not_found)?;
        if (current.state, &current.gone_at) != (asked.state, &asked.gone_at) {
            return Err(closed());
        }
        // Its conversation may be gone while its values stayed: nothing
        // would erase one that is to stay as long as it.
        if !current.keep_options.contains(&keep) {
            return Err(SecretsError::invalid_request(
                "this form does not offer that `keep` any more; nothing was stored",
            ));
        }
        let at = now();
        let mut notices = Vec::new();
        let mut action = ChangeAction::Created;
        let mut replaced = false;
        let previous = next.kept(&asked.name).map(|form| form.form_id.clone());
        if let Some(previous) = previous {
            action = ChangeAction::Rotated;
            if previous != asked.form_id {
                let form = next.forms.get_mut(&previous).expect("found above");
                if form.reader != asked.reader {
                    return Err(taken(
                        &asked.name,
                        &format!("was given to `{}` alone", form.reader),
                    ));
                }
                replaced = form.session_id != asked.session_id;
                form.erase(GoneBy::Replaced, &at);
                notices.push(notice(form, None, &at));
            }
        }
        let form = next.forms.get_mut(&asked.form_id).expect("found above");
        form.seal(&key, values)?;
        form.keep = keep;
        form.checked = form.check.is_some();
        form.replaced = replaced;
        form.filled_at = Some(at.clone());
        form.last_used_at = None;
        form.gone_at = None;
        form.gone_by = None;
        if form.state != FormState::Filled {
            form.state = FormState::Filled;
            form.settled_at = Some(at.clone());
        }
        notices.push(notice(form, Some(action), &at));
        next.known.entry(asked.reader.clone()).or_insert(at);
        Self::commit(&mut state, next)?;
        Ok(notices)
    }

    /// The person put the form off, or the harness took it back.
    pub async fn close(
        &self,
        form_id: &str,
        withdrawn: bool,
    ) -> Result<(FormView, Vec<Notice>), SecretsError> {
        let mut state = self.state.lock().await;
        let mut next = self.load(&mut state).await?.clone();
        let form = next.forms.get_mut(form_id).ok_or_else(not_found)?;
        if form.state != FormState::Waiting {
            return Err(closed());
        }
        let at = now();
        form.state = match (withdrawn, form.tried) {
            (true, _) => FormState::Withdrawn,
            (false, true) => FormState::Refused,
            (false, false) => FormState::NotNow,
        };
        form.settled_at = Some(at.clone());
        let notices = vec![notice(form, None, &at)];
        let form = form.clone();
        let view = next.view(&form);
        // One the person started has no card to draw later.
        if form.session_id.is_none() {
            next.forms.remove(form_id);
        }
        Self::commit(&mut state, next)?;
        Ok((view, notices))
    }

    /// Erase the values of a form.
    pub async fn remove(&self, form_id: &str) -> Result<Vec<Notice>, SecretsError> {
        let mut state = self.state.lock().await;
        self.mark_before_erasing(&mut state).await;
        let mut next = self.load(&mut state).await?.clone();
        let form = next.forms.get_mut(form_id).ok_or_else(not_found)?;
        if form.sealed.is_none() {
            return Ok(Vec::new());
        }
        let at = now();
        form.erase(GoneBy::Removed, &at);
        let notices = vec![notice(form, Some(ChangeAction::Deleted), &at)];
        Self::commit(&mut state, next)?;
        Ok(notices)
    }

    /// Conversations were deleted: what was to stay as long as they did is
    /// erased, and so are their forms. A value the person keeps until they
    /// remove it stays, without the conversation it was asked in.
    pub async fn forget(
        &self,
        session_ids: &[String],
    ) -> Result<(usize, Vec<Notice>), SecretsError> {
        let mut state = self.state.lock().await;
        state.deleted.extend(session_ids.iter().cloned());
        let old = state.deleted.len().saturating_sub(MAX_DELETED);
        state.deleted.drain(..old);
        self.mark_before_erasing(&mut state).await;
        let mut next = self.load(&mut state).await?.clone();
        let at = now();
        let mut notices = Vec::new();
        let mut erased = 0;
        next.forms.retain(|_, form| {
            let theirs = form
                .session_id
                .as_ref()
                .is_some_and(|id| session_ids.contains(id));
            if !theirs {
                return true;
            }
            if form.sealed.is_some() && form.keep == Keep::UntilRemoved {
                form.session_id = None;
                // Nothing would erase what is put in its place for as long.
                form.keep_options.retain(|keep| *keep != Keep::Conversation);
                notices.push(notice(form, None, &at));
                return true;
            }
            let mut deleted = None;
            if form.sealed.is_some() {
                form.erase(GoneBy::Conversation, &at);
                deleted = Some(ChangeAction::Deleted);
                erased += 1;
            }
            notices.push(notice(form, deleted, &at));
            false
        });
        if !notices.is_empty() {
            Self::commit(&mut state, next)?;
        }
        Ok((erased, notices))
    }

    /// The values for the worker the form is for, `caller` as the engine
    /// names it. A value kept for one use is erased before it is handed
    /// over: if that cannot be written, it is not.
    pub async fn resolve(
        &self,
        name: &str,
        caller: Option<&str>,
    ) -> Result<Resolved, SecretsError> {
        let mut state = self.state.lock().await;
        self.mark_all(&mut state).await?;
        let mut next = self.load(&mut state).await?.clone();
        let form = next.kept(name).ok_or_else(|| {
            SecretsError::new(
                codes::SECRET_NOT_FOUND,
                "no secret is stored under that reference",
            )
        })?;
        if caller != Some(form.reader.as_str()) {
            let who = caller.map_or("this caller".to_owned(), |name| format!("worker `{name}`"));
            return Err(SecretsError::new(
                codes::SECRET_FORBIDDEN,
                format!(
                    "{who} may not read `{name}`: a person gave it to `{}` alone",
                    form.reader
                ),
            ));
        }
        let form_id = form.form_id.clone();
        let fields = form.fields.clone();
        let values = form.open(&self.store.private_key(false).await?)?;
        let at = now();
        let form = next.forms.get_mut(&form_id).expect("found above");
        let once = form.keep == Keep::Once;
        form.last_used_at = Some(at.clone());
        if once {
            form.erase(GoneBy::Used, &at);
        }
        let used = notice(form, once.then_some(ChangeAction::Deleted), &at);
        match Self::commit(&mut state, next) {
            Err(error) if once => return Err(error),
            Err(error) => tracing::warn!(error = %error, "could not record the use"),
            Ok(()) => {}
        }
        Ok(Resolved {
            value: value_of(&fields, &values)?,
            fields: values,
            notice: Some(used),
        })
    }

    /// `value` without anything a person typed in a form. An error means
    /// that nobody can tell. `null` asks whether anything is stored, and is
    /// answered however many answers are being cut: who asks waits two
    /// seconds, and then holds back every answer of every conversation.
    pub async fn scrub(&self, value: Value) -> Result<(Value, Found, bool), SecretsError> {
        {
            let mut state = self.state.lock().await;
            self.mark_all(&mut state).await?;
        }
        let marks = {
            let marks = self.marks.read().unwrap_or_else(|p| p.into_inner());
            Arc::clone(&marks)
        };
        let any = !marks.is_empty();
        if !any || value.is_null() {
            return Ok((value, Found::default(), any));
        }
        let places = match longer_than(&value, &mut { LONG }) {
            true => &self.places.long,
            false => &self.places.short,
        };
        let place = tokio::time::timeout(PLACE_WITHIN, places.clone().acquire_owned())
            .await
            .map_err(|_| SecretsError::vault("too many long answers are being checked"))?;
        // The place is taken for as long as the cut runs, also when nobody
        // waits for it any more.
        let cut = tokio::task::spawn_blocking(move || {
            let _place = place;
            marks.scrub(value)
        });
        let (value, found) = cut
            .await
            .map_err(|_| SecretsError::vault("the answer could not be checked"))?;
        Ok((value, found, any))
    }
}

/// A form that is being filled, until this is dropped.
struct Busy<'a> {
    set: &'a std::sync::Mutex<HashSet<String>>,
    form_id: &'a str,
}

impl<'a> Busy<'a> {
    fn with(set: &'a std::sync::Mutex<HashSet<String>>, form_id: &'a str) -> Option<Self> {
        let free = set
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(form_id.to_owned());
        // Made only when it is free: dropping one frees the form.
        free.then(|| Self { set, form_id })
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(self.form_id);
    }
}

struct Opened {
    session_id: Option<String>,
    /// When the conversation began.
    since_ms: Option<i64>,
    title: String,
    why: String,
    fields: Vec<Field>,
    reader: Reader,
    name: String,
    check: Option<String>,
    keep: Keep,
    commands: bool,
}

/// One that waits or was left for later, one whose values are stored and can
/// be replaced, and one whose values the person removed and gives again.
fn open_to_values(form: &FormRecord) -> bool {
    match form.state {
        FormState::Waiting | FormState::NotNow | FormState::Refused => true,
        FormState::Filled => form.sealed.is_some() || form.gone_by == Some(GoneBy::Removed),
        FormState::Withdrawn | FormState::Lapsed => false,
    }
}

/// What `secrets::resolve` calls the value: the key, when the form has one
/// `secret` field or one field; otherwise all of them, as JSON text. A
/// worker that already reads `secret://NAME` needs nothing new for a key.
fn value_of(fields: &[Field], values: &Values) -> Result<SecretString, SecretsError> {
    let mut secrets = fields
        .iter()
        .filter(|field| fields.len() == 1 || field.kind == FieldKind::Secret);
    if let (Some(only), None) = (secrets.next(), secrets.next())
        && let Some(value) = values.get(&only.id)
    {
        return Ok(value.clone());
    }
    serde_json::to_string(values)
        .map(SecretString::new)
        .map_err(|_| SecretsError::vault("the values could not be serialized"))
}

#[cfg(test)]
#[path = "forms_tests.rs"]
mod tests;
