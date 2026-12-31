//! The functions of `chat-client`: what the pages, the app and agents call.
//!
//! Everything about keys and machines is a person's decision, so an agent's call
//! is refused here, whatever its session may do ([`persons_own`]); reading and
//! writing messages asks the person first.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_chat_protocol::conversation::{Kind, Op};
use iii_chat_protocol::entry::Content;
use iii_chat_protocol::{ChatError, Res};
use iii_sdk::errors::Error;
use iii_sdk::{RegisterFunction, Source};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::chat::{self, Chat, Status};
use crate::configuration;
use crate::session::{self, Session};
use crate::store::Item;
use crate::view::{
    self, AskView, ConversationView, FileView, MachineView, MessageView, PersonView, ThreadItem,
};

fn coded(error: ChatError) -> Error {
    Error::Remote {
        code: error.code,
        message: error.message,
        stacktrace: None,
    }
}

/// Registers one function. `title` is what a person calls it; none makes it internal.
fn add<I, O, Fut>(
    chat: &Arc<Chat>,
    id: &str,
    title: Option<&str>,
    description: &str,
    run: impl Fn(Arc<Chat>, I) -> Fut + Clone + Send + Sync + 'static,
) where
    I: DeserializeOwned + JsonSchema + Send + 'static,
    O: Serialize + JsonSchema + Send + 'static,
    Fut: Future<Output = Res<O>> + Send + 'static,
{
    let state = chat.clone();
    let own = persons_own(id);
    let metadata = match title {
        Some(title) => json!({ "title": title }),
        None => json!({ "internal": true }),
    };
    chat.iii.register_function(
        id,
        RegisterFunction::new_async(move |input: I| {
            let (run, state) = (run.clone(), state.clone());
            async move {
                if own && by_agent() {
                    return Err(coded(ChatError::new(
                        "PERSON_ONLY",
                        "Only the person can do this, on their own screen. Ask them to open Team chat.",
                    )));
                }
                run(state, input).await.map_err(coded)
            }
        })
        .description(description)
        .metadata(metadata)
        // What it answers was decrypted on this machine.
        .observable(false),
    );
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct Empty {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Done {
    pub ok: bool,
}

const DONE: Done = Done { ok: true };

/// What `identity::on-change` says. The teams are read again whatever it was.
#[derive(Debug, Deserialize, JsonSchema)]
struct TeamChange {
    /// What happened, such as `server.joined`.
    #[serde(default, rename = "event")]
    _event: String,
}

/* ── inputs ───────────────────────────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
struct JoinInput {
    /// The invite as it was sent: an address, `#` and a code. Or, with an account to come with, only the team's
    /// address, or its link.
    invite: String,
    /// What the team will call you, for an invite for anybody. Left out: the name of this computer's user.
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct TeamLink {
    link: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct UseInput {
    /// A team of `chat-client::status`: its `id`.
    team: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReachInput {
    url: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Reached {
    answers: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct CreateInput {
    /// Give up the machines and private messages of before, when no other machine and no recovery code is left.
    #[serde(default)]
    start_over: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RecoveryCode {
    /// Shown this once. It lets a new machine in when no other is left.
    recovery_code: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RecoverInput {
    recovery_code: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ApproveInput {
    /// Of `chat-client::machine::list`, under `waiting`.
    id: String,
    /// The code the new machine shows.
    code: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct IdInput {
    id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Machines {
    machines: Vec<MachineView>,
    /// New machines of this person that ask to come in.
    waiting: Vec<AskView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct PersonInput {
    /// What the team calls them.
    person: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct VerifyInput {
    person: String,
    /// The two people compared their safety numbers and they are the same.
    #[serde(default = "yes")]
    verified: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Serialize, JsonSchema)]
struct Safety {
    /// Thirty digits in groups of five. The other person sees the same, unless somebody is in between.
    number: String,
    verified: bool,
    key_changed: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct People {
    people: Vec<PersonView>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Conversations {
    conversations: Vec<ConversationView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ConversationInput {
    /// Its id, `#channel`, or `@person` for the direct message with them.
    conversation: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct CreateChannelInput {
    name: String,
    #[serde(default)]
    topic: String,
    /// Only who is added sees it, and what is said is encrypted. It can not be changed later.
    #[serde(default)]
    private: bool,
    /// Whom to add, by name.
    #[serde(default)]
    people: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct DirectInput {
    /// One or more people, by name.
    people: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AddPeopleInput {
    conversation: String,
    people: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RemovePersonInput {
    conversation: String,
    person: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct UpdateInput {
    conversation: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MuteInput {
    conversation: String,
    muted: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReadInput {
    conversation: String,
    /// The last message read, by its `seq`; a lower one than before makes the later ones unread again. Left out:
    /// everything.
    #[serde(default)]
    seq: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ListInput {
    /// Its id, `#channel` or `@person`.
    conversation: String,
    /// Messages before this `seq`.
    #[serde(default)]
    before: Option<u64>,
    /// Messages after this `seq`.
    #[serde(default)]
    after: Option<u64>,
    /// Messages on both sides of this message, by its id.
    #[serde(default)]
    around: Option<String>,
    /// 1 to 200; 50 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Page {
    conversation: ConversationView,
    /// Oldest first. Replies are in their threads.
    messages: Vec<MessageView>,
    more_before: bool,
    more_after: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MessageInput {
    /// A message, by its id.
    message: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ThreadView {
    message: Option<MessageView>,
    replies: Vec<MessageView>,
    /// The `seq` of the last reply this person read; the ones after it are new.
    seen: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ThreadsInput {
    /// 1 to 100; 50 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Threads {
    /// The last ones answered first.
    threads: Vec<ThreadItem>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct PendingCode {
    /// None when this machine has it no more: a new one can be made.
    recovery_code: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SendInput {
    /// Its id, `#channel`, or `@person` for a direct message.
    conversation: String,
    /// Markdown. `@name` mentions a person, `@channel` everyone.
    #[serde(default)]
    text: String,
    /// The message to answer in a thread.
    #[serde(default)]
    thread: Option<String>,
    /// Ids that `chat-client::file::add` gave for this conversation.
    #[serde(default)]
    files: Vec<String>,
    /// A new uuid for the message. With it the same call can be made again and the message is sent once.
    #[serde(default)]
    id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Sent {
    /// With `sending: waiting` it goes out once the server can be reached.
    message: Option<MessageView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct EditInput {
    message: String,
    text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReactInput {
    message: String,
    emoji: String,
    /// False takes it back.
    #[serde(default = "yes")]
    on: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SearchInput {
    /// Words that are all in the message, in any order; accents do not matter.
    query: String,
    #[serde(default)]
    conversation: Option<String>,
    /// Only what this person wrote.
    #[serde(default)]
    person: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Hit {
    message: MessageView,
    /// The conversation it is in.
    title: String,
    kind: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Hits {
    /// Newest first, from this machine's copy.
    hits: Vec<Hit>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TypingInput {
    conversation: String,
    #[serde(default)]
    thread: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct FileInput {
    conversation: String,
    name: String,
    #[serde(default)]
    mime: String,
    /// Of a picture, so that its place is kept while it loads.
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    /// Base64: the whole file, or its next part.
    data: String,
    /// A uuid that joins the parts of one file, sent in order.
    #[serde(default)]
    upload: Option<String>,
    /// More parts follow.
    #[serde(default)]
    more: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Added {
    /// Pass its id to `chat-client::message::send`. None until the last part.
    file: Option<FileView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GetFileInput {
    /// The message it is in.
    message: String,
    file: String,
    /// A file comes in parts of 1 MB, from 0.
    #[serde(default)]
    part: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
struct FilePart {
    file: FileView,
    /// Base64.
    data: String,
    part: u32,
    parts: u32,
}

const PART: usize = 1024 * 1024;

/// How the iii app asks for a file: any part, in any order.
#[derive(Debug, Deserialize, JsonSchema)]
struct BytesInput {
    message: String,
    file: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    length: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Bytes {
    /// Base64.
    data: String,
    /// Of the whole file.
    size: usize,
    mime: String,
}

const BYTES: usize = 768 * 1024;

/* ── what they do ─────────────────────────────────────────────────────── */

/// Who may read this person's private messages, and which team this is: never an agent's to decide.
fn persons_own(id: &str) -> bool {
    let name = id.strip_prefix("chat-client::").unwrap_or(id);
    ["setup::", "machine::", "recovery::", "team::"]
        .iter()
        .any(|group| name.starts_with(group))
        || matches!(name, "person::verify" | "person::trust")
}

/// Whether an agent's turn is behind this call: the harness says so in the call's baggage, which goes along through
/// other workers, and in the metadata of the calls it makes itself.
fn by_agent() -> bool {
    iii_sdk::current_invocation().is_some_and(|call| {
        call.baggage.is_some_and(|baggage| from_a_session(&baggage))
            || call.metadata.is_some_and(|m| from_the_harness(&m))
    })
}

fn from_the_harness(metadata: &Value) -> bool {
    !metadata["__harness_session"].is_null()
}

fn from_a_session(baggage: &str) -> bool {
    baggage.split(',').any(|member| {
        let entry = member.split(';').next().unwrap_or_default();
        entry
            .split_once('=')
            .is_some_and(|(key, value)| key.trim() == "iii.session.id" && !value.trim().is_empty())
    })
}

/// `wss://team.example.com/chat` as `team.example.com:443`.
fn host_and_port(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let port = match scheme {
        "wss" => 443,
        "ws" => 80,
        _ => return None,
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|h| !h.is_empty())?;
    // The colons of an IPv6 address are inside its brackets.
    let named = host.rfind(':') > host.rfind(']');
    Some(if named {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    })
}

/// The address in a team's link, `http://…/#/worker/chat-client/chat-client?context={"join":"wss://…"}`: pasted where
/// a click does not lead here, as in the iii app.
fn address_in_link(text: &str) -> Option<String> {
    let (page, context) = text.trim().split_once("?context=")?;
    if !page.starts_with("http") {
        return None;
    }
    let context = percent_encoding::percent_decode_str(context.split('&').next()?);
    let context: Value = serde_json::from_str(&context.decode_utf8().ok()?).ok()?;
    context["join"].as_str().map(|join| join.trim().to_owned())
}

fn missing(what: &str) -> ChatError {
    ChatError::new("NOT_FOUND", format!("There is no {what} here."))
}

/// A person by their name, however it is written.
fn person(session: &Session, name: &str) -> Res<String> {
    let wanted = name.trim().trim_start_matches('@').to_lowercase();
    let core = session.core();
    let found = core
        .team
        .iter()
        .find(|m| m.name.to_lowercase() == wanted)
        .or_else(|| {
            let mut named = core
                .team
                .iter()
                .filter(|m| m.display_name.to_lowercase() == wanted);
            // Two people of one name can not be told apart by it.
            named.next().filter(|_| named.next().is_none())
        });
    found
        .map(|m| m.name.clone())
        .ok_or_else(|| missing(&format!("{name} on the team")))
}

fn persons(session: &Session, names: &[String]) -> Res<Vec<String>> {
    names.iter().map(|name| person(session, name)).collect()
}

/// A conversation by its id, `#channel` or `@person`. `open`: the direct message is made when there is none.
async fn conversation(session: &Session, reference: &str, open: bool) -> Res<String> {
    let reference = reference.trim();
    if session.conversation(reference).is_ok() {
        return Ok(reference.to_owned());
    }
    if let Some(name) = reference.strip_prefix('@') {
        let name = person(session, name)?;
        let mut both = vec![session.core().me.clone(), name.clone()];
        both.dedup();
        let id = iii_chat_protocol::conversation::direct_id(both.iter().map(String::as_str));
        if session.conversation(&id).is_ok() {
            return Ok(id);
        }
        return if open {
            session.open_direct(&[name]).await
        } else {
            Err(missing("direct message with them"))
        };
    }
    let name = reference.trim_start_matches('#').to_lowercase();
    let talks = session.core().store.talks()?;
    talks
        .into_iter()
        .filter(|t| !t.gone)
        .filter_map(|t| t.conversation)
        .find(|c| c.kind != Kind::Direct && c.name == name)
        .map(|c| c.id)
        .ok_or_else(|| missing(&format!("conversation named {reference}")))
}

fn shown(session: &Session, id: &str) -> Res<ConversationView> {
    let core = session.core();
    let talk = core.store.talk(id)?.unwrap_or_default();
    view::conversation(&core, &talk)?.ok_or_else(|| missing("such conversation"))
}

fn the_message(session: &Session, id: &str) -> Res<crate::store::Message> {
    let found = session.core().store.message(id)?;
    found
        .filter(|m| !m.deleted && m.change.is_none())
        .ok_or_else(|| missing("such message"))
}

/// Sends what waits and answers the message as it is then.
async fn sent(session: &Session, conversation: &str, id: &str) -> Res<Sent> {
    // The page shows it as waiting already; this only bounds how long the caller waits.
    if let Ok(result) = tokio::time::timeout(Duration::from_secs(20), chat::send(session)).await {
        result?;
    }
    let message = view::one(&session.core(), conversation, id)?;
    Ok(Sent { message })
}

async fn send(chat: Arc<Chat>, input: SendInput) -> Res<Sent> {
    let agent = by_agent();
    let session = chat.session()?;
    let id = conversation(&session, &input.conversation, true).await?;
    if let Some(known) = &input.id
        && session.knows(known)?
    {
        return sent(&session, &id, known).await;
    }
    let files = session.uploaded(&id, &input.files)?;
    let thread = match input.thread {
        // An answer to a reply goes to the same thread.
        Some(root) => {
            let root = the_message(&session, &root)?;
            Some(root.thread.unwrap_or(root.id))
        }
        None => None,
    };
    let mentions = view::mentions(&session.core(), &input.text);
    let content = session::text(&input.text, thread, files, mentions, agent);
    let item = Item::Content { content };
    let message = match input.id {
        Some(own) => session.queue_as(own, &id, item)?,
        None => session.queue(&id, item)?,
    };
    for file in &input.files {
        session.core().store.drop_upload(file)?;
    }
    sent(&session, &id, &message).await
}

async fn change(
    chat: Arc<Chat>,
    message: &str,
    content: impl FnOnce(&Session, String) -> Content,
) -> Res<Sent> {
    let session = chat.session()?;
    let target = the_message(&session, message)?;
    let content = content(&session, target.id.clone());
    if matches!(content, Content::Edit { .. }) && target.person != session.core().me {
        return Err(ChatError::new(
            "NOT_ALLOWED",
            "Only who wrote a message edits it.",
        ));
    }
    session.queue(&target.conversation, Item::Content { content })?;
    sent(&session, &target.conversation, &target.id).await
}

fn list(session: &Session, id: &str, input: &ListInput) -> Res<Page> {
    let limit = input.limit.unwrap_or(50).clamp(1, 200);
    let conversation = shown(session, id)?;
    let core = session.core();
    // One more than asked for tells whether there are others.
    let before = |seq: Option<u64>, limit: u32| {
        core.store.page(id, seq, limit + 1).map(|mut found| {
            let more = found.len() > limit as usize;
            if more {
                found.remove(0);
            }
            (found, more)
        })
    };
    let after = |seq: u64, limit: u32| {
        core.store.page_after(id, seq, limit + 1).map(|mut found| {
            let more = found.len() > limit as usize;
            found.truncate(limit as usize);
            (found, more)
        })
    };
    let (found, more_before, more_after) = if let Some(around) = &input.around {
        let target = core
            .store
            .message(around)?
            .ok_or_else(|| missing("such message"))?;
        // A reply is found where its thread begins.
        let seq = match &target.thread {
            Some(root) => core.store.message(root)?.map_or(target.seq, |m| m.seq),
            None => target.seq,
        };
        let (mut found, more_before) = before(Some(seq + 1), limit / 2 + 1)?;
        let (rest, more_after) = after(seq, limit / 2 + 1)?;
        found.extend(rest);
        (found, more_before, more_after)
    } else if let Some(seq) = input.after {
        let (found, more) = after(seq, limit)?;
        (found, seq > 0, more)
    } else {
        let (found, more) = before(input.before, limit)?;
        (found, more, input.before.is_some())
    };
    Ok(Page {
        messages: view::page(&core, id, found, !more_after)?,
        conversation,
        more_before,
        more_after,
    })
}

fn search(session: &Session, input: SearchInput, conversation: Option<String>) -> Res<Hits> {
    let person = input
        .person
        .as_deref()
        .map(|name| person(session, name))
        .transpose()?;
    let core = session.core();
    let found = core.store.search(
        &input.query,
        conversation.as_deref(),
        person.as_deref(),
        input.limit.unwrap_or(30).clamp(1, 100),
    )?;
    let mut hits = Vec::new();
    for message in found {
        let talk = core.store.talk(&message.conversation)?.unwrap_or_default();
        let Some(conversation) = view::conversation(&core, &talk)? else {
            continue;
        };
        if let Some(message) = view::one(&core, &message.conversation, &message.id)? {
            hits.push(Hit {
                message,
                title: conversation.title,
                kind: conversation.kind,
            });
        }
    }
    Ok(Hits { hits })
}

fn decode(data: &str) -> Res<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| ChatError::invalid("data is base64"))
}

/// The bytes of a file once its last part came.
fn collect(chat: &Chat, input: &FileInput) -> Res<Option<Vec<u8>>> {
    let part = decode(&input.data)?;
    let Some(upload) = &input.upload else {
        return Ok(Some(part));
    };
    let mut uploads = chat.uploads.lock().unwrap_or_else(|p| p.into_inner());
    // What a closed page left behind.
    uploads.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(300));
    let (at, data) = uploads
        .entry(upload.clone())
        .or_insert_with(|| (Instant::now(), Vec::new()));
    *at = Instant::now();
    data.extend(part);
    if data.len() as u64 > chat.max_file_bytes() {
        uploads.remove(upload);
        return Err(ChatError::new(
            "FILE_TOO_LARGE",
            format!(
                "A file has at most {} MB.",
                chat.max_file_bytes() / (1024 * 1024)
            ),
        ));
    }
    if input.more {
        return Ok(None);
    }
    Ok(uploads.remove(upload).map(|(_, data)| data))
}

async fn add_file(chat: Arc<Chat>, input: FileInput) -> Res<Added> {
    let session = chat.session()?;
    let id = conversation(&session, &input.conversation, true).await?;
    let Some(data) = collect(&chat, &input)? else {
        return Ok(Added { file: None });
    };
    let mime = match input.mime.trim() {
        "" => "application/octet-stream",
        mime => mime,
    };
    let size = input.width.zip(input.height);
    let max = chat.max_file_bytes();
    let file = session
        .put_file(&id, &input.name, mime, size, &data, max)
        .await?;
    Ok(Added {
        file: Some((&file).into()),
    })
}

async fn get_file(chat: Arc<Chat>, input: GetFileInput) -> Res<FilePart> {
    use base64::Engine;
    let session = chat.session()?;
    let (file, data) = session.get_file(&input.message, &input.file).await?;
    let parts = data.len().div_ceil(PART).max(1) as u32;
    let part = data
        .chunks(PART)
        .nth(input.part as usize)
        .ok_or_else(|| missing("such part of the file"))?;
    Ok(FilePart {
        file: (&file).into(),
        data: base64::engine::general_purpose::STANDARD.encode(part),
        part: input.part,
        parts,
    })
}

/// The bytes from `offset` on, at most `length` and never more than the iii app takes at once.
fn slice(data: &[u8], offset: usize, length: Option<usize>) -> &[u8] {
    let rest = data.get(offset..).unwrap_or_default();
    &rest[..rest.len().min(length.unwrap_or(BYTES)).min(BYTES)]
}

async fn file_bytes(chat: Arc<Chat>, input: BytesInput) -> Res<Bytes> {
    use base64::Engine;
    let session = chat.session()?;
    let (file, data) = session.get_file(&input.message, &input.file).await?;
    let part = slice(&data, input.offset, input.length);
    Ok(Bytes {
        data: base64::engine::general_purpose::STANDARD.encode(part),
        size: data.len(),
        mime: file.mime,
    })
}

/* ── registration ─────────────────────────────────────────────────────── */

pub fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::status",
        Some("See where the chat stands"),
        "Whether this machine is on a team's chat, connected and set up, and what is missing. `stage: ready` means messages can be read and written.",
        async |chat: Arc<Chat>, _: Empty| Ok(chat.status()),
    );
    teams(chat);
    machines(chat);
    people(chat);
    conversations(chat);
    messages(chat);
    internal(chat);
}

fn teams(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::team::join",
        Some("Join a team's chat"),
        "Join a team with the invite somebody on it sent, and open its chat here.",
        async |chat: Arc<Chat>, input: JoinInput| -> Res<Status> {
            let link = address_in_link(&input.invite);
            let invite = link.as_deref().unwrap_or(input.invite.trim());
            let how = if invite.contains('#') {
                "invite"
            } else {
                "url"
            };
            let mut ask = json!({ how: invite });
            if let Some(name) = input.name.filter(|name| !name.trim().is_empty()) {
                ask["name"] = json!(name.trim());
            }
            let joined = crate::link::ask(&chat.iii, "identity::join", ask, 60_000)
                .await
                .map_err(crate::link::plain)?;
            if let Some(server) = joined["server"].as_str() {
                configuration::choose(&chat, server).await?;
            }
            chat.wake();
            Ok(chat.status())
        },
    );
    add(
        chat,
        "chat-client::team::find",
        Some("Find your team's chat"),
        "Look for the teams this person's account leads to, for a machine that is on none. The chats they are in from another machine are opened here; the others can be joined with `chat-client::team::join` and their `address`, without an invite.",
        async |chat: Arc<Chat>, _: Empty| chat.find().await,
    );
    add(
        chat,
        "chat-client::team::link",
        None,
        "Internal: the link that brings somebody with an account on the team's server into this chat, to share it. Null for a team that takes invites only.",
        async |chat: Arc<Chat>, _: Empty| {
            let link = chat.link().await?;
            Ok(TeamLink { link })
        },
    );
    add(
        chat,
        "chat-client::team::reach",
        None,
        "Internal: whether anything answers at an address, for who sets a team up and may have mistyped it. This machine may be the only one that gets no answer there.",
        async |_: Arc<Chat>, input: ReachInput| {
            let at = host_and_port(&input.url)
                .ok_or_else(|| ChatError::invalid("the address begins with wss:// or ws://"))?;
            let answer = tokio::net::TcpStream::connect(at);
            let answer = tokio::time::timeout(Duration::from_secs(5), answer).await;
            Ok(Reached {
                answers: matches!(answer, Ok(Ok(_))),
            })
        },
    );
    add(
        chat,
        "chat-client::team::use",
        Some("Open another team's chat"),
        "Open the chat of another team this machine is on.",
        async |chat: Arc<Chat>, input: UseInput| -> Res<Status> {
            configuration::choose(&chat, &input.team).await?;
            chat.wake();
            Ok(chat.status())
        },
    );
    add(
        chat,
        "chat-client::team::leave",
        Some("Leave the team on this machine"),
        "Take this machine off the open team and delete its copy of the chat. What was written stays with the team; the person's other machines stay in.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.leave().await?;
            Ok(DONE)
        },
    );
}

fn machines(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::setup::create",
        Some("Set the chat up"),
        "Set the chat up for a person who opens it for the first time, on any machine. Answers their recovery code, shown this once. With `start_over: true` for somebody who lost every machine and the code: their old private messages stay closed and the others are asked to check their new key.",
        async |chat: Arc<Chat>, input: CreateInput| {
            let recovery_code = chat.session()?.create(input.start_over).await?;
            Ok(RecoveryCode { recovery_code })
        },
    );
    add(
        chat,
        "chat-client::setup::recover",
        Some("Come in with the recovery code"),
        "Let this new machine in with the person's recovery code, when no other machine of theirs is at hand.",
        async |chat: Arc<Chat>, input: RecoverInput| {
            chat.session()?.recover(&input.recovery_code).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::setup::ask-again",
        Some("Ask to come in again"),
        "Ask the person's other machines again to let this one in.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.session()?.ask_to_come_in().await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::setup::come-back",
        Some("Set this machine up again"),
        "Set up again a machine that was removed from the chat, or whose person started over on another one. It comes in like a new machine.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.come_back().await?;
            Ok(chat.status())
        },
    );
    add(
        chat,
        "chat-client::machine::list",
        Some("List your machines in the chat"),
        "The machines this person reads the chat on, and the new ones that wait to be let in with the code each shows.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let (machines, waiting) = view::machines(&session.core())?;
            Ok(Machines { machines, waiting })
        },
    );
    add(
        chat,
        "chat-client::machine::approve",
        Some("Let a new machine in"),
        "Let in a new machine of this person. `code` is what that machine shows on its screen.",
        async |chat: Arc<Chat>, input: ApproveInput| {
            let code = input.code.trim().to_uppercase();
            chat.session()?.approve(&input.id, &code).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::machine::dismiss",
        Some("Turn a new machine away"),
        "Turn away a machine that waits to be let in. It can not ask again, nor start over in this person's name.",
        async |chat: Arc<Chat>, input: IdInput| {
            chat.session()?.dismiss(&input.id).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::machine::remove",
        Some("Remove one of your machines"),
        "Take a machine of this person out of the chat, for one that was lost or is not used any more. It can not open anything written from then on.",
        async |chat: Arc<Chat>, input: IdInput| {
            chat.session()?.remove_machine(&input.id).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::machine::seen",
        None,
        "Internal: the person looked at the list of their machines, so none of them is new any more.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.session()?.machines_seen()?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::recovery::pending",
        None,
        "Internal: the recovery code this machine made, until the person says that they kept it or this worker restarts.",
        async |chat: Arc<Chat>, _: Empty| {
            let (_, recovery_code) = chat.session()?.code_not_kept()?;
            Ok(PendingCode { recovery_code })
        },
    );
    add(
        chat,
        "chat-client::recovery::kept",
        None,
        "Internal: the person says that they kept the recovery code. It is not shown again.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.session()?.code_kept()?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::recovery::renew",
        Some("Make a new recovery code"),
        "Make a new recovery code for this person. The one before stops working. The new one is shown this once.",
        async |chat: Arc<Chat>, _: Empty| {
            let recovery_code = chat.session()?.renew_recovery().await?;
            Ok(RecoveryCode { recovery_code })
        },
    );
}

fn people(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::person::list",
        Some("List the people on the team"),
        "Everyone on the team: whether they opened the chat already and whether their key was checked.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let people = view::people(&session.core());
            Ok(People { people })
        },
    );
    add(
        chat,
        "chat-client::person::safety",
        Some("Show a safety number"),
        "The number this person and another compare, by voice or face to face, to know that nobody is in between.",
        async |chat: Arc<Chat>, input: PersonInput| {
            let session = chat.session()?;
            session.need_ready()?;
            let name = person(&session, &input.person)?;
            let core = session.core();
            let known = core.people.get(&name);
            Ok(Safety {
                number: core.safety(&name)?,
                verified: known.is_some_and(|p| p.verified),
                key_changed: known.is_some_and(|p| p.changed),
            })
        },
    );
    add(
        chat,
        "chat-client::person::verify",
        Some("Mark a person as checked"),
        "Remember that the safety numbers were compared and are the same, or, with `verified: false`, forget it.",
        async |chat: Arc<Chat>, input: VerifyInput| {
            let session = chat.session()?;
            session.need_ready()?;
            let name = person(&session, &input.person)?;
            session.core().set_verified(&name, input.verified)?;
            session.note(session::Note::Lists);
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::person::trust",
        Some("Accept a person's new key"),
        "Accept that a person's security key is another now, because they started over. Private messages to them can be sent again.",
        async |chat: Arc<Chat>, input: PersonInput| {
            let session = chat.session()?;
            session.need_ready()?;
            let name = person(&session, &input.person)?;
            session.core().trust(&name)?;
            session.note(session::Note::Lists);
            // What failed for that reason goes out now.
            let waiting = session.core().store.outbox()?;
            for out in waiting.iter().filter(|out| out.error.is_some()) {
                session.retry(&out.id)?;
            }
            chat::send(&session).await?;
            Ok(DONE)
        },
    );
}

fn conversations(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::conversation::list",
        Some("List channels and direct messages"),
        "Every channel and direct message this person can read, with what is unread and the last message.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let conversations = view::conversations(&session.core())?;
            Ok(Conversations { conversations })
        },
    );
    add(
        chat,
        "chat-client::conversation::create",
        Some("Create a channel"),
        "Create a channel. An open one can be read by everyone on the team; a private one only by who is added, and is encrypted.",
        async |chat: Arc<Chat>, input: CreateChannelInput| {
            let session = chat.session()?;
            let people = persons(&session, &input.people)?;
            if input.private {
                session.need_in_chat(&people)?;
            }
            let id = session
                .create_channel(&input.name, &input.topic, input.private, &people)
                .await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::open-direct",
        Some("Open a direct message"),
        "The encrypted direct message with one or more people, made when there is none yet. Each of them must have opened the chat once.",
        async |chat: Arc<Chat>, input: DirectInput| {
            let session = chat.session()?;
            let people = persons(&session, &input.people)?;
            session.need_in_chat(&people)?;
            let id = session.open_direct(&people).await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::join",
        Some("Join a channel"),
        "Join an open channel.",
        async |chat: Arc<Chat>, input: ConversationInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            session.change_conversation(&id, Op::Join).await?;
            // What was said before is there to read, not news. (Asked on a line of its own: in the `if let` the
            // core would stay locked, and `mark_read` waits for it.)
            let last = session.core().store.last(&id)?;
            if let Some(last) = last {
                session.mark_read(&id, last.seq)?;
            }
            chat::told(&session).await;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::leave",
        Some("Leave a channel"),
        "Leave a channel. Only somebody in it brings a person back to a private one.",
        async |chat: Arc<Chat>, input: ConversationInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            session.change_conversation(&id, Op::Leave).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::conversation::add",
        Some("Add people to a channel"),
        "Add people to a channel. In a private one they can read what was said before.",
        async |chat: Arc<Chat>, input: AddPeopleInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let people = persons(&session, &input.people)?;
            session.add_people(&id, &people).await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::remove",
        Some("Remove somebody from a channel"),
        "Take a person out of a channel. In a private one they can not open anything written from then on.",
        async |chat: Arc<Chat>, input: RemovePersonInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let person = person(&session, &input.person)?;
            session
                .change_conversation(&id, Op::Remove { person })
                .await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::update",
        Some("Change a channel"),
        "Change a channel's name or topic, archive it or bring it back. What is left out stays.",
        async |chat: Arc<Chat>, input: UpdateInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let now = session.conversation(&id)?;
            let mut changes = Vec::new();
            if let Some(name) = input.name {
                let name = iii_chat_protocol::conversation::channel_name(&name)?;
                if name != now.name {
                    changes.push(Op::Rename { name });
                }
            }
            if let Some(topic) = input.topic.map(|t| t.trim().to_owned())
                && topic != now.topic
            {
                changes.push(Op::Topic { topic });
            }
            match input.archived {
                Some(true) if !now.archived => changes.push(Op::Archive),
                Some(false) if now.archived => changes.insert(0, Op::Restore),
                _ => {}
            }
            for change in changes {
                session.change_conversation(&id, change).await?;
            }
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::mute",
        Some("Mute a conversation"),
        "Mute a conversation on every machine of this person, or, with `muted: false`, stop. A mention still counts.",
        async |chat: Arc<Chat>, input: MuteInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            session.mute(&id, input.muted).await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::read",
        Some("Mark as read"),
        "Mark a conversation as read up to a message, on every machine of this person.",
        async |chat: Arc<Chat>, input: ReadInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let cursor = session.core().store.talk(&id)?.map_or(0, |t| t.cursor);
            let seq = input.seq.unwrap_or(cursor).min(cursor);
            if session.mark_read(&id, seq)? {
                chat::told(&session).await;
            }
            Ok(DONE)
        },
    );
}

fn messages(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::message::list",
        Some("Read a conversation"),
        "The messages of a conversation, oldest first: the last ones, or those before, after or around one. Direct messages are private to the people in them.",
        async |chat: Arc<Chat>, input: ListInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            list(&session, &id, &input)
        },
    );
    add(
        chat,
        "chat-client::thread::get",
        Some("Read a thread"),
        "A message with every reply to it.",
        async |chat: Arc<Chat>, input: MessageInput| {
            let session = chat.session()?;
            let core = session.core();
            let root = core.store.message(&input.message)?;
            let root = match root.as_ref().and_then(|m| m.thread.as_deref()) {
                Some(id) => core.store.message(id)?,
                None => root,
            };
            let root = root.ok_or_else(|| missing("such message"))?;
            let (message, replies) = view::thread(&core, &root)?;
            let seen = core
                .store
                .replies(&root.id, &core.me)?
                .map_or(0, |r| r.seen);
            Ok(ThreadView {
                message,
                replies,
                seen,
            })
        },
    );
    add(
        chat,
        "chat-client::thread::list",
        Some("List your threads"),
        "The threads this person began, answered in or is named in, with the last answer and how many are not read.",
        async |chat: Arc<Chat>, input: ThreadsInput| {
            let session = chat.session()?;
            let limit = input.limit.unwrap_or(50).clamp(1, 100);
            let threads = view::threads(&session.core(), limit)?;
            Ok(Threads { threads })
        },
    );
    add(
        chat,
        "chat-client::thread::read",
        Some("Mark a thread as read"),
        "Mark every reply of a thread as read, on every machine of this person. Reading its conversation does not.",
        async |chat: Arc<Chat>, input: MessageInput| {
            let session = chat.session()?;
            if session.mark_thread_read(&input.message)? {
                chat::told(&session).await;
            }
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::message::send",
        Some("Send a message"),
        "Send a message as this person, to a channel or to a person, or as an answer in a thread. What an agent sends is marked as such. Without the server it waits and goes out later.",
        send,
    );
    add(
        chat,
        "chat-client::message::edit",
        Some("Edit a message"),
        "Change the text of a message this person wrote.",
        async |chat: Arc<Chat>, input: EditInput| {
            change(chat, &input.message, |session, target| Content::Edit {
                mentions: view::mentions(&session.core(), &input.text),
                text: input.text.trim_end().to_owned(),
                target,
            })
            .await
        },
    );
    add(
        chat,
        "chat-client::message::react",
        Some("React to a message"),
        "Add an emoji to a message, or take it back with `on: false`.",
        async |chat: Arc<Chat>, input: ReactInput| {
            change(chat, &input.message, |_, target| Content::React {
                target,
                emoji: input.emoji.trim().to_owned(),
                on: input.on,
            })
            .await
        },
    );
    add(
        chat,
        "chat-client::message::delete",
        Some("Delete a message"),
        "Delete a message this person wrote, with its files, for everyone. It can not be brought back.",
        async |chat: Arc<Chat>, input: MessageInput| {
            let session = chat.session()?;
            session.delete(&input.message)?;
            chat::send(&session).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::message::retry",
        Some("Send a failed message again"),
        "Send again what failed, by its `outbox_id`.",
        async |chat: Arc<Chat>, input: IdInput| {
            let session = chat.session()?;
            session.retry(&input.id)?;
            chat::send(&session).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::message::discard",
        Some("Discard an unsent message"),
        "Give up what failed or still waits to be sent, by its `outbox_id`.",
        async |chat: Arc<Chat>, input: IdInput| {
            chat.session()?.discard(&input.id)?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::message::search",
        Some("Search messages"),
        "Search every message this person can read, private ones too, in this machine's copy.",
        async |chat: Arc<Chat>, input: SearchInput| {
            let session = chat.session()?;
            let id = match &input.conversation {
                Some(reference) => Some(conversation(&session, reference, false).await?),
                None => None,
            };
            search(&session, input, id)
        },
    );
    add(
        chat,
        "chat-client::file::add",
        Some("Add a file"),
        "Give a file to a conversation, encrypted when it is private. `chat-client::message::send` with its id shows it there. A file over 1 MB is sent in parts with one `upload` id.",
        add_file,
    );
    add(
        chat,
        "chat-client::file::get",
        Some("Open a file"),
        "The content of a file somebody sent, in parts of 1 MB.",
        get_file,
    );
}

fn internal(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::typing",
        None,
        "Internal: this person is writing. The page calls it every few seconds.",
        async |chat: Arc<Chat>, input: TypingInput| {
            // Nobody misses it when it can not go.
            let _ = chat
                .session()?
                .typing(&input.conversation, input.thread)
                .await;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::file::part",
        None,
        "Internal: bytes of a file somebody sent, for the iii app to draw, share or save it.",
        file_bytes,
    );
    let state = chat.clone();
    chat.iii.register_function(
        "chat-client::on-team-change",
        RegisterFunction::new(move |_: TeamChange| {
            state.wake();
            Ok::<_, Error>(DONE)
        })
        .description("Internal: this machine joined or left a team.")
        .metadata(json!({ "internal": true })),
    );
    chat.iii.observe(
        Source::function("identity::on-change"),
        "chat-client::on-team-change",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_says_the_address_of_its_team() {
        let page = "http://localhost:3113/#/worker/chat-client/chat-client";
        let link = format!(
            " {page}?context=%7B%22join%22%3A%22wss%3A%2F%2Fteam.example.com%2F_iii%2Fws%22%7D\n"
        );
        let address = address_in_link(&link);
        assert_eq!(address.as_deref(), Some("wss://team.example.com/_iii/ws"));
        for other in [
            "wss://team.example.com#idi_1",
            "wss://team.example.com/?context=%7B%22join%22%3A%22wss%3A%2F%2Fx%22%7D",
            page,
            &format!("{page}?context=%7B%22machines%22%3Atrue%7D"),
            &format!("{page}?context=x"),
        ] {
            assert_eq!(address_in_link(other), None, "{other}");
        }
    }

    #[test]
    fn a_file_is_given_from_any_place_and_never_too_much_at_once() {
        let data = vec![7; BYTES + 10];
        assert_eq!(slice(&data, 0, None).len(), BYTES);
        assert_eq!(slice(&data, BYTES, None).len(), 10);
        assert_eq!(slice(&data, 5, Some(3)).len(), 3);
        assert_eq!(slice(&data, 0, Some(usize::MAX)).len(), BYTES);
        assert!(slice(&data, BYTES + 11, Some(1)).is_empty());
    }

    #[test]
    fn an_address_says_where_to_knock() {
        let at = |url| host_and_port(url);
        assert_eq!(
            at("wss://team.example.com").unwrap(),
            "team.example.com:443"
        );
        assert_eq!(at("ws://10.0.0.7:49202/x").unwrap(), "10.0.0.7:49202");
        assert_eq!(at("ws://[fd00::7]").unwrap(), "[fd00::7]:80");
        assert_eq!(at("ws://[fd00::7]:49202").unwrap(), "[fd00::7]:49202");
        assert_eq!(at("team.example.com"), None);
        assert_eq!(at("wss://"), None);
    }

    #[test]
    fn keys_and_machines_are_the_persons_own() {
        for id in [
            "setup::create",
            "machine::approve",
            "recovery::pending",
            "recovery::renew",
            "team::join",
            "person::trust",
        ] {
            assert!(persons_own(&format!("chat-client::{id}")), "{id}");
        }
        for id in ["status", "person::list", "message::send", "thread::get"] {
            assert!(!persons_own(&format!("chat-client::{id}")), "{id}");
        }
    }

    #[test]
    fn an_agent_is_known_by_its_session() {
        assert!(from_a_session("a=b, iii.session.id=s_1;x=y"));
        assert!(!from_a_session("iii.session.id="));
        assert!(!from_a_session("iii.message.id=m"));
        assert!(from_the_harness(&json!({ "__harness_session": "s_1" })));
        assert!(!from_the_harness(&json!({ "other": 1 })));
        assert!(!from_the_harness(&json!("text")));
    }
}
