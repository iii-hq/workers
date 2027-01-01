//! What the pages, the app and an agent see: names instead of keys, and what
//! still waits to be sent as if it had been.

use std::collections::{BTreeMap, BTreeSet};

use iii_chat_protocol::Res;
use iii_chat_protocol::api::Member;
use iii_chat_protocol::codes;
use iii_chat_protocol::conversation::{Conversation, Kind, Op, is_unnamed};
use iii_chat_protocol::entry::{App, Bookmark, Content, FileRef, Forward, Preview, line};
use iii_chat_protocol::keys::MachineKind;
use iii_chat_protocol::parts::{Mark, Row, Thing, Tone, Voice};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::Core;
use crate::events::ChatEvent;
use crate::keywords;
use crate::notify::{self, Case, Named};
use crate::now_ms;
use crate::parts::{self, Parts};
use crate::people::Seen;
use crate::personal::{DRAFT, LEVEL, Level, PREFS, Prefs, SAVED, SECTION, STAR, Saved, Section};
use crate::saved;
use crate::sections::in_order;
use crate::session::{file_name, newer_here};
use crate::store::{Item, Message, Outgoing, Talk};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PersonRef {
    /// What the team calls them; `@name` mentions them.
    pub name: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PersonView {
    pub name: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub me: bool,
    pub admin: bool,
    /// When they joined the team. None for its host, who was there before anybody.
    pub joined_at: Option<String>,
    /// False once they left the team.
    pub active: bool,
    /// They opened the chat at least once; private messages need that.
    pub in_chat: bool,
    /// Their security key is another than before. Nothing private is sent to them until it is accepted.
    pub key_changed: bool,
    /// The safety numbers were compared.
    pub verified: bool,
    /// They are at one of their machines now.
    pub active_now: bool,
    /// What they say of themselves now.
    pub status: Option<PersonStatus>,
    /// What they do on the team.
    pub title: Option<String>,
    /// Where they are, such as `Europe/Lisbon`.
    pub zone: Option<String>,
    /// They take no notices now.
    pub paused: bool,
    /// Until when, in milliseconds.
    pub paused_until: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PersonStatus {
    pub emoji: String,
    pub text: String,
    /// When it goes away by itself, in milliseconds.
    pub until: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileView {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl From<&FileRef> for FileView {
    fn from(file: &FileRef) -> Self {
        Self {
            id: file.id.clone(),
            name: file_name(&file.name),
            mime: file.mime.clone(),
            size: file.size,
            width: file.width,
            height: file.height,
        }
    }
}

/// An emoji that the team added. A message and a reaction name it as `:name:`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EmojiView {
    pub name: String,
    /// Its picture: read it like a file, without a message.
    pub file: FileView,
    /// Who added it.
    pub person: PersonRef,
    pub mine: bool,
    /// This person may take it away.
    pub can_remove: bool,
}

/// What a page behind a link says of itself.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreviewView {
    pub url: String,
    pub title: String,
    pub text: String,
    pub site: String,
    /// Read it like a file of the message.
    pub image: Option<FileView>,
}

impl From<&Preview> for PreviewView {
    fn from(preview: &Preview) -> Self {
        Self {
            url: preview.url.clone(),
            title: preview.title.clone(),
            text: preview.text.clone(),
            site: preview.site.clone(),
            image: preview.image.as_ref().map(FileView::from),
        }
    }
}

/// A question that is answered by pressing, and what was answered.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct QuestionView {
    pub question: String,
    /// A person may choose more than one.
    pub several: bool,
    /// An answer says how many.
    pub count: bool,
    pub options: Vec<OptionView>,
    /// Who was asked and has not answered: whoever the message names, or everybody else of a direct message or a
    /// group. Empty when nobody in particular was asked.
    pub waiting: Vec<PersonRef>,
    /// How many were asked, with those who answered. 0 when nobody in particular was.
    pub asked: u64,
    /// How many people answered.
    pub answered: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OptionView {
    pub text: String,
    /// This person chose it.
    pub mine: bool,
    /// The number of this person's answer.
    pub my_number: Option<u32>,
    pub people: Vec<PersonRef>,
    /// The numbers of the answers together; 0 when the question does not ask how many.
    pub total: u64,
}

/// A card of something in another worker, as it was when the message was sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ThingView {
    /// `ticket`, `pull`, `rows`, or one that a newer version knows.
    pub kind: String,
    pub id: String,
    /// Such as `WEB-31` or `#212`.
    pub key: String,
    pub title: String,
    pub text: String,
    pub state: String,
    pub tone: Tone,
    /// Empty when nothing opens it.
    pub url: String,
    /// The columns a ticket goes through; `state` is one of them.
    pub lanes: Vec<String>,
    /// The checks of a pull request.
    pub marks: Vec<MarkView>,
    pub rows: Vec<RowView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MarkView {
    pub name: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RowView {
    pub name: String,
    pub value: f64,
    /// The value as it is read.
    pub shown: String,
}

impl From<&Thing> for ThingView {
    fn from(thing: &Thing) -> Self {
        let mark = |mark: &Mark| MarkView {
            name: mark.name.clone(),
            tone: mark.tone,
        };
        let row = |row: &Row| RowView {
            name: row.name.clone(),
            value: row.value,
            shown: row.shown.clone(),
        };
        Self {
            kind: thing.kind.clone(),
            id: thing.id.clone(),
            key: thing.key.clone(),
            title: thing.title.clone(),
            text: thing.text.clone(),
            state: thing.state.clone(),
            tone: thing.tone,
            url: thing.url.clone(),
            lanes: thing.lanes.clone(),
            marks: thing.marks.iter().map(mark).collect(),
            rows: thing.rows.iter().map(row).collect(),
        }
    }
}

/// What the person said aloud.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VoiceView {
    /// The sound. It is among the `files` of the message, too.
    pub file: FileView,
    pub seconds: u32,
    /// How loud it is from its beginning to its end, each 0 to 100.
    pub peaks: Vec<u8>,
    /// The words that were heard. Empty when nobody listened.
    pub words: String,
}

impl VoiceView {
    /// None when the sound went.
    pub fn of(voice: &Voice, files: &[FileRef]) -> Option<Self> {
        let file = files.iter().find(|f| f.id == voice.file)?;
        Some(Self {
            file: file.into(),
            seconds: voice.seconds,
            peaks: voice.peaks.clone(),
            words: voice.words.clone(),
        })
    }
}

/// The message that was passed on, and where it comes from.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ForwardView {
    /// What was said when it was passed on. The `text` of the message has it, too, and the words as a quote.
    pub note: String,
    /// The words that were passed on, without what stands for the cards and the voice of the message. Empty once the
    /// message itself was deleted.
    pub text: String,
    /// Empty when it is private and this person is not in it.
    pub conversation: String,
    pub message: String,
    /// The conversation, as it is named here. Null when this person can not read it.
    pub title: Option<String>,
    pub person: PersonRef,
    pub at: i64,
    /// The message itself is on this machine.
    pub can_open: bool,
    /// The message itself was deleted by who wrote it.
    pub deleted: bool,
}

/// A thread this person is in.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ThreadItem {
    pub conversation: String,
    /// The conversation, as it is named.
    pub title: String,
    /// `open`, `private` or `direct`.
    pub kind: String,
    pub muted: bool,
    /// What it is about. Its `replies` say how many are not read.
    pub message: MessageView,
    /// The last answer.
    pub last: MessageView,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReactionView {
    pub emoji: String,
    pub people: Vec<PersonRef>,
    /// This person gave it too.
    pub mine: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RepliesView {
    pub count: u64,
    pub unread: u64,
    pub last_at: i64,
    pub people: Vec<PersonRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MessageView {
    pub id: String,
    pub conversation: String,
    /// Its place in the conversation; 0 while it waits to be sent.
    pub seq: u64,
    pub person: PersonRef,
    pub mine: bool,
    /// Milliseconds since 1970.
    pub at: i64,
    /// Markdown. The whole text: at its end stands what `ask`, `things` and `voice` say, in words.
    pub text: String,
    /// The same without that, for who draws them.
    pub said: String,
    pub ask: Option<QuestionView>,
    /// Cards of other workers.
    pub things: Vec<ThingView>,
    pub voice: Option<VoiceView>,
    /// The message this one answers.
    pub thread: Option<String>,
    pub files: Vec<FileView>,
    /// It names this person, or everyone.
    pub mentions_me: bool,
    /// An agent wrote it for this person.
    pub agent: bool,
    pub edited: bool,
    pub deleted: bool,
    /// Not a message but something that happened, such as "added Bia". Read it after the person's name.
    pub happened: Option<String>,
    pub reactions: Vec<ReactionView>,
    pub replies: Option<RepliesView>,
    /// `waiting` until the server has it, `failed` with the reason in `error`.
    pub sending: Option<String>,
    pub error: Option<String>,
    /// What waits or failed, for `chat-client::message::discard`, and `retry` of what failed.
    pub outbox_id: Option<String>,
    /// Why it may not be from this person: `removed_machine` or `changed_key`.
    pub doubt: Option<String>,
    /// An answer in a thread that is shown in the conversation, too.
    pub also: bool,
    /// With `also`, the first words of what it answers. Empty when that was deleted.
    pub about: Option<String>,
    /// What the person does, not what they say: show it after their name.
    pub me: bool,
    pub previews: Vec<PreviewView>,
    /// Its text is of another message.
    pub forward: Option<ForwardView>,
    /// The program that posted it for the person.
    pub app: Option<App>,
    /// Who pinned it, while it is.
    pub pinned: Option<PersonRef>,
    /// This person keeps it for later. Nobody else sees that.
    pub saved: bool,
    /// When this person is reminded of it.
    pub reminder: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LastView {
    pub person: PersonRef,
    pub mine: bool,
    pub text: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ConversationView {
    pub id: String,
    /// `open` (everyone on the team can read it), `private` or `direct` (both encrypted).
    pub kind: String,
    /// A channel's name without the `#`, or the other people of a direct message.
    pub title: String,
    pub topic: String,
    pub people: Vec<PersonRef>,
    /// This person is in it. An open channel can be read without.
    pub member: bool,
    /// The channel everyone is in.
    pub main: bool,
    pub archived: bool,
    pub muted: bool,
    pub unread: u64,
    /// Of those, the ones that name this person; in a direct message, all of them.
    pub mentions: u64,
    pub last: Option<LastView>,
    /// When something last happened in it.
    pub at: i64,
    /// The last message this person has read.
    pub seen: u64,
    /// Messages from before this person could read it on any machine they still have.
    pub locked: u64,
    /// Nothing can be sent until this is solved.
    pub blocked: Option<String>,
    /// This person has it on top of their list.
    pub starred: bool,
    /// The section of this person's list it is in, by its id.
    pub section: Option<String>,
    /// Of what this person is told. Null: as their preferences say.
    pub level: Option<Level>,
    /// The links everybody finds over the messages.
    pub bookmarks: Vec<Bookmark>,
    /// This person's last change to them, when it went out later and the server did not take it.
    pub bookmarks_refused: Option<RefusedBookmarks>,
    /// How many messages are pinned.
    pub pins: u64,
    /// This person began something here, or in a thread of it, and did not send it.
    pub draft: bool,
    /// Who made it, and when.
    pub created_by: PersonRef,
    pub created_at: i64,
}

/// A change to the bookmarks that nobody else saw. Setting them again, also as they are, takes it away.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RefusedBookmarks {
    pub reason: String,
    /// The links that would be there with it, and are not.
    pub links: Vec<Bookmark>,
}

/// A part of this person's list, with a name they gave it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SectionView {
    pub id: String,
    pub name: String,
    pub order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MachineView {
    pub id: String,
    pub name: String,
    pub this: bool,
    /// Not a machine but the recovery code.
    pub recovery: bool,
    pub added_at: i64,
    /// It came in since the person looked at this list last, and not from this machine.
    pub new: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AskView {
    pub id: String,
    pub name: String,
    /// The new machine shows the same code. If it does not, it is not yours.
    pub code: String,
    pub at: i64,
}

pub fn person_ref(core: &Core, name: &str) -> PersonRef {
    PersonRef {
        name: name.to_owned(),
        display_name: core.display_name(name),
    }
}

pub fn people(core: &Core) -> Vec<PersonView> {
    let now = now_ms();
    let mut people: Vec<PersonView> = core.team.iter().map(|m| member(core, m, now)).collect();
    people.sort_by_key(|p| p.display_name.to_lowercase());
    people
}

fn member(core: &Core, member: &Member, now: i64) -> PersonView {
    let known = core.people.get(&member.name);
    // Who left the team says nothing any more.
    let seen = member.active.then(|| core.seen(&member.name, now));
    let Seen { active, about } = seen.unwrap_or_default();
    let said = |text: String| Some(text).filter(|text| !text.is_empty());
    PersonView {
        name: member.name.clone(),
        display_name: member.display_name.clone(),
        avatar_url: member.avatar_url.clone(),
        me: member.name == core.me,
        admin: member.admin,
        joined_at: member.joined_at.clone(),
        active: member.active,
        in_chat: known.is_some(),
        key_changed: known.is_some_and(|p| p.changed),
        verified: known.is_some_and(|p| p.verified),
        active_now: active,
        status: about.status.map(|status| PersonStatus {
            emoji: status.emoji,
            text: status.text,
            until: status.until,
        }),
        title: said(about.title),
        zone: said(about.zone),
        paused: about.paused_until.is_some(),
        paused_until: about.paused_until,
    }
}

/// One of the team, as [`people`] shows them.
pub fn person(core: &Core, name: &str) -> Option<PersonView> {
    let found = core.team.iter().find(|m| m.name == name);
    found.map(|m| member(core, m, now_ms()))
}

fn and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// A private channel whose name did not come yet, or has no key here.
const UNNAMED: &str = "private channel";

/// The name that somebody gave a private channel here and that did not go out yet.
pub(crate) fn waits_to_be_called(core: &Core, id: &str) -> Res<Option<String>> {
    let waiting = core.store.outbox()?.into_iter();
    let mut here = waiting.filter(|out| out.conversation == id && out.error.is_none());
    Ok(here.find_map(|out| match out.item {
        Item::Content {
            content: Content::Called { name, .. },
        } => name,
        _ => None,
    }))
}

/// What a channel is called, as far as this machine knows.
fn channel(core: &Core, conversation: &Conversation) -> Option<String> {
    match conversation.is_unnamed() {
        true => waits_to_be_called(core, &conversation.id).ok().flatten(),
        false => Some(conversation.name.clone()),
    }
}

pub fn title(core: &Core, conversation: &Conversation) -> String {
    if conversation.kind != Kind::Direct {
        return channel(core, conversation).unwrap_or_else(|| UNNAMED.into());
    }
    let others: Vec<String> = conversation
        .members
        .iter()
        .filter(|m| **m != core.me)
        .map(|m| core.display_name(m))
        .collect();
    if others.is_empty() {
        "Notes to yourself".into()
    } else {
        others.join(", ")
    }
}

/// As it is called in a sentence: `#general`, or the other people of a direct message.
pub fn named(core: &Core, conversation: &Conversation) -> String {
    match conversation.kind {
        Kind::Direct => title(core, conversation),
        _ => channel(core, conversation)
            .map_or_else(|| format!("a {UNNAMED}"), |name| format!("#{name}")),
    }
}

fn happened(core: &Core, by: &str, change: &Op) -> String {
    match change {
        Op::Create {
            kind: Kind::Direct, ..
        } => "started this conversation".into(),
        Op::Create { main: true, .. } => "opened the team's chat".into(),
        Op::Create {
            kind,
            name,
            members,
            ..
        } => {
            // What a private one was called then is not in its creation, but for those of before.
            let what = match *kind == Kind::Private && is_unnamed(name) {
                true => "this private channel".to_owned(),
                false => format!("#{name}"),
            };
            let others = members.iter().filter(|m| **m != by);
            let others: Vec<String> = others.map(|m| core.display_name(m)).collect();
            match others.as_slice() {
                [] => format!("created {what}"),
                others => format!("created {what} and added {}", and(others)),
            }
        }
        Op::Rename { name } => format!("renamed the channel to #{name}"),
        Op::Topic { topic } if topic.is_empty() => "cleared what this channel is for".into(),
        Op::Topic { topic } => format!("said what this channel is for: {topic}"),
        Op::Add { people } => {
            let names: Vec<String> = people.iter().map(|p| core.display_name(p)).collect();
            format!("added {}", and(&names))
        }
        Op::Remove { person } => format!("removed {}", core.display_name(person)),
        Op::Join => "joined".into(),
        Op::Leave => "left".into(),
        Op::Archive => "archived the channel".into(),
        Op::Restore => "restored the channel".into(),
        Op::Unknown => "changed something that a newer version shows".into(),
    }
}

pub(crate) fn names_me(core: &Core, mentions: &[String]) -> bool {
    mentions.iter().any(|m| *m == core.me || m == "*")
}

/// A message with what waits in the outbox already done to it. None: it is being deleted.
fn message(core: &Core, m: Message, outbox: &[Outgoing]) -> Res<Option<MessageView>> {
    let me = core.me.as_str();
    let mut given = core.given(&m.id, outbox)?;
    let mut text = core.text_of(&m)?;
    let parts = core.parts_of(&m)?;
    let (mut mentions, mut previews) = (m.mentions, m.previews);
    let mut edited = m.edited.is_some();
    let mut pinned = core.store.pinned(&m.id)?;
    let mut open: Option<&Outgoing> = None;
    for out in outbox.iter().filter(|out| out.shows() == m.id) {
        // A reaction on its way is seen at once, and says nothing of the message it is on, which is often another's.
        // So is a pin.
        let beside = matches!(
            &out.item,
            Item::Content {
                content: Content::React { .. } | Content::Pin { .. }
            }
        );
        if !beside || out.error.is_some() {
            open = Some(out);
        }
        // What failed is shown as it was, with the reason.
        if out.error.is_some() {
            continue;
        }
        match &out.item {
            Item::Delete { .. } => return Ok(None),
            Item::Content {
                content:
                    Content::Edit {
                        text: new,
                        mentions: named,
                        previews: shown,
                        ..
                    },
            } => {
                edited |= text != *new || shown.is_none();
                (text, mentions) = (new.clone(), named.clone());
                if let Some(shown) = shown {
                    previews = shown.clone();
                }
            }
            Item::Content {
                content: Content::Pin { on, .. },
            } => pinned = on.then(|| me.to_owned()),
            Item::Content { .. } => {}
        }
    }
    let mut asked = None;
    if let Some(ask) = &parts.ask {
        let (answers, others) = parts::answers(ask, given);
        let message = (m.person.as_str(), mentions.as_slice());
        asked = question(core, &m.conversation, message, &parts, &answers)?;
        given = others;
    }
    let mut reactions: Vec<(String, BTreeSet<String>)> = Vec::new();
    for (emoji, person) in given {
        match reactions.iter_mut().find(|(e, _)| *e == emoji) {
            Some((_, people)) => drop(people.insert(person)),
            None => reactions.push((emoji, BTreeSet::from([person]))),
        }
    }
    let said = parts.said(&text, m.more.forward.is_some());
    let replies = match &m.thread {
        Some(_) => None,
        None => core.store.replies(&m.id, me)?,
    };
    let refs = |names: &[String]| names.iter().map(|n| person_ref(core, n)).collect();
    let from = m.more.forward.as_ref();
    let from = from.map(|from| forward(core, from, &said)).transpose()?;
    Ok(Some(MessageView {
        said,
        ask: asked,
        things: parts.things.iter().map(ThingView::from).collect(),
        voice: parts
            .voice
            .as_ref()
            .and_then(|voice| VoiceView::of(voice, &m.files)),
        person: person_ref(core, &m.person),
        mine: m.person == me,
        seq: m.seq,
        at: m.at,
        files: m.files.iter().map(FileView::from).collect(),
        mentions_me: names_me(core, &mentions),
        text,
        agent: m.agent,
        edited,
        deleted: m.deleted,
        happened: m
            .change
            .as_ref()
            .map(|change| happened(core, &m.person, change)),
        reactions: reactions
            .into_iter()
            .map(|(emoji, people)| ReactionView {
                emoji,
                mine: people.contains(me),
                people: people.iter().map(|p| person_ref(core, p)).collect(),
            })
            .collect(),
        replies: replies.map(|r| RepliesView {
            count: r.count,
            unread: r.unread,
            last_at: r.last_at,
            people: refs(&r.people),
        }),
        sending: open.map(state),
        error: open.and_then(|out| out.error.clone()),
        outbox_id: open.map(|out| out.id.clone()),
        doubt: m.doubt,
        about: about(core, m.thread.as_deref().filter(|_| m.also))?,
        also: m.also,
        me: m.more.me,
        previews: previews.iter().map(PreviewView::from).collect(),
        forward: from,
        app: m.more.app,
        thread: m.thread,
        pinned: pinned
            .filter(|_| !m.deleted)
            .map(|name| person_ref(core, &name)),
        saved: is_saved(core, &m.id)?,
        reminder: saved::reminder_of(core, &m.id)?,
        id: m.id,
        conversation: m.conversation,
    }))
}

/// The question of a message as it was answered so far.
fn question(
    core: &Core,
    conversation: &str,
    message: (&str, &[String]),
    parts: &Parts,
    answers: &[parts::Answer],
) -> Res<Option<QuestionView>> {
    let Some(ask) = &parts.ask else {
        return Ok(None);
    };
    let refs = |names: Vec<String>| names.iter().map(|n| person_ref(core, n)).collect();
    let talk = core.store.talk(conversation)?.and_then(|t| t.conversation);
    let mut waiting = talk.map_or_else(Vec::new, |c| parts::asked(core, &c, message));
    let asked = waiting.len() as u64;
    let options = ask.options.iter().enumerate().map(|(at, text)| {
        let of = || answers.iter().filter(move |answer| answer.option == at);
        let mine = of().find(|answer| answer.person == core.me);
        OptionView {
            text: text.clone(),
            mine: mine.is_some(),
            my_number: mine.and_then(|answer| answer.number),
            people: refs(of().map(|answer| answer.person.clone()).collect()),
            total: of().filter_map(|answer| answer.number).map(u64::from).sum(),
        }
    });
    let people: BTreeSet<&str> = answers.iter().map(|a| a.person.as_str()).collect();
    waiting.retain(|name| !people.contains(name.as_str()));
    Ok(Some(QuestionView {
        question: ask.question.clone(),
        several: ask.several,
        count: ask.count,
        options: options.collect(),
        waiting: refs(waiting),
        asked,
        answered: people.len() as u64,
    }))
}

/// The first words of what an answer is about, on one line.
fn about(core: &Core, root: Option<&str>) -> Res<Option<String>> {
    let Some(root) = root else {
        return Ok(None);
    };
    let root = core.store.message(root)?;
    let words = root.map(|m| opening(core, &m)).transpose()?;
    Ok(Some(words.unwrap_or_default()))
}

/// What a message begins with, or the first file it brings, on one line.
fn opening(core: &Core, m: &Message) -> Res<String> {
    Ok(line(&words(m, core.said(m)?), 120))
}

/// What a message says for itself, in all of its lines, or the first file it brings.
pub(crate) fn words(m: &Message, (said, parts): (String, Parts)) -> String {
    let said = match &m.more.forward {
        Some(_) => crate::forward::split(&said).1,
        None => said,
    };
    let text = parts.brief(&said);
    match m.files.as_slice() {
        [file, ..] if text.trim().is_empty() => file_name(&file.name),
        _ => text,
    }
}

fn is_saved(core: &Core, message: &str) -> Res<bool> {
    let saved: Option<Saved> = core.store.personal_as(&format!("{SAVED}{message}"))?;
    Ok(saved.is_some_and(|saved| !saved.done))
}

fn forward(core: &Core, from: &Forward, text: &str) -> Res<ForwardView> {
    // Who can read the original goes by it, and not by what the one who passed it on says of it.
    let here = core.store.message(&from.message)?;
    let deleted = here.as_ref().is_some_and(|m| m.deleted);
    let here = here.filter(|m| !m.deleted);
    let conversation = here
        .as_ref()
        .map_or(&from.conversation, |m| &m.conversation);
    let talk = core.store.talk(conversation)?.filter(|t| !t.gone);
    let title = talk.and_then(|t| t.conversation).map(|c| named(core, &c));
    let (note, words) = crate::forward::split(text);
    Ok(ForwardView {
        note,
        text: if deleted { String::new() } else { words },
        conversation: conversation.clone(),
        message: from.message.clone(),
        person: person_ref(core, here.as_ref().map_or(&from.person, |m| &m.person)),
        at: here.as_ref().map_or(from.at, |m| m.at),
        can_open: here.is_some() && title.is_some(),
        deleted,
        title,
    })
}

fn state(out: &Outgoing) -> String {
    let failed = out.error.is_some();
    if failed { "failed" } else { "waiting" }.into()
}

/// A message that is still in the outbox, as it will be.
fn pending(core: &Core, out: &Outgoing) -> Option<MessageView> {
    let Item::Content {
        content: Content::Text(text),
    } = &out.item
    else {
        return None;
    };
    let parts = Parts {
        ask: text.ask.clone(),
        things: text.things.clone(),
        voice: text.voice.clone(),
    };
    let said = parts.said(&text.text, text.forward.is_some());
    let message = (core.me.as_str(), text.mentions.as_slice());
    Some(MessageView {
        ask: question(core, &out.conversation, message, &parts, &[]).unwrap_or_default(),
        things: text.things.iter().map(ThingView::from).collect(),
        voice: text
            .voice
            .as_ref()
            .and_then(|voice| VoiceView::of(voice, &text.files)),
        id: out.id.clone(),
        conversation: out.conversation.clone(),
        seq: 0,
        person: person_ref(core, &core.me),
        mine: true,
        at: out.at,
        text: text.text.clone(),
        thread: text.thread.clone(),
        files: text.files.iter().map(FileView::from).collect(),
        mentions_me: names_me(core, &text.mentions),
        agent: text.agent,
        edited: false,
        deleted: false,
        happened: None,
        reactions: Vec::new(),
        replies: None,
        sending: Some(state(out)),
        error: out.error.clone(),
        outbox_id: Some(out.id.clone()),
        doubt: None,
        about: about(core, text.thread.as_deref().filter(|_| text.also)).unwrap_or_default(),
        also: text.also,
        me: text.me,
        previews: text.previews.iter().map(PreviewView::from).collect(),
        forward: text
            .forward
            .as_ref()
            .and_then(|from| forward(core, from, &said).ok()),
        said,
        app: text.app.clone(),
        pinned: None,
        saved: false,
        reminder: None,
    })
}

fn waiting(core: &Core, conversation: &str) -> Res<Vec<Outgoing>> {
    let mut outbox = core.store.outbox()?;
    outbox.retain(|out| out.conversation == conversation);
    Ok(outbox)
}

/// These messages as they are now, and which of them are no longer there.
pub fn messages(
    core: &Core,
    conversation: &str,
    ids: &BTreeSet<String>,
) -> Res<(Vec<MessageView>, Vec<String>)> {
    let outbox = waiting(core, conversation)?;
    let (mut views, mut gone) = (Vec::new(), Vec::new());
    for id in ids {
        let view = match core.store.message(id)? {
            // A place nobody answered is not shown.
            Some(m) if m.deleted && core.store.replies(id, &core.me)?.is_none() => None,
            Some(m) => message(core, m, &outbox)?,
            None => outbox
                .iter()
                .find(|out| out.id == *id)
                .and_then(|out| pending(core, out)),
        };
        match view {
            Some(view) => views.push(view),
            None => gone.push(id.clone()),
        }
    }
    views.sort_by_key(|v| if v.seq == 0 { u64::MAX } else { v.seq });
    Ok((views, gone))
}

pub fn one(core: &Core, conversation: &str, id: &str) -> Res<Option<MessageView>> {
    let ids = BTreeSet::from([id.to_owned()]);
    Ok(messages(core, conversation, &ids)?.0.pop())
}

/// Messages of the main list as views; at its end, what waits to be sent.
pub fn page(core: &Core, id: &str, found: Vec<Message>, end: bool) -> Res<Vec<MessageView>> {
    let outbox = waiting(core, id)?;
    let mut views = found
        .into_iter()
        .filter_map(|m| message(core, m, &outbox).transpose())
        .collect::<Res<Vec<_>>>()?;
    if end {
        let waits = outbox.iter().filter_map(|out| pending(core, out));
        views.extend(waits.filter(|m| m.thread.is_none() || m.also));
    }
    Ok(views)
}

/// A thread: the message it is about and every reply.
pub fn thread(core: &Core, root: &Message) -> Res<(Option<MessageView>, Vec<MessageView>)> {
    let id = &root.conversation;
    let outbox = waiting(core, id)?;
    let mut replies = core
        .store
        .thread(&root.id)?
        .into_iter()
        .filter_map(|m| message(core, m, &outbox).transpose())
        .collect::<Res<Vec<_>>>()?;
    let waits = outbox.iter().filter_map(|out| pending(core, out));
    replies.extend(waits.filter(|m| m.thread.as_deref() == Some(&root.id)));
    Ok((message(core, root.clone(), &outbox)?, replies))
}

/// The threads this person is in, the last ones answered first.
pub fn threads(core: &Core, limit: u32) -> Res<Vec<ThreadItem>> {
    let mut threads = Vec::new();
    for root in core.store.threads(&core.me, limit)? {
        let Some(talk) = core.store.talk(&root.conversation)?.filter(|t| !t.gone) else {
            continue;
        };
        let Some(c) = talk.conversation.filter(|c| c.members.contains(&core.me)) else {
            continue;
        };
        let last = core.store.thread(&root.id)?.pop();
        let outbox = waiting(core, &root.conversation)?;
        let (Some(last), Some(root)) = (last, message(core, root, &outbox)?) else {
            continue;
        };
        if let Some(last) = message(core, last, &outbox)? {
            threads.push(ThreadItem {
                conversation: c.id.clone(),
                title: title(core, &c),
                kind: kind(&c).into(),
                muted: talk.muted,
                message: root,
                last,
            });
        }
    }
    Ok(threads)
}

pub(crate) fn kind(conversation: &Conversation) -> &'static str {
    match conversation.kind {
        Kind::Open => "open",
        Kind::Private => "private",
        Kind::Direct => "direct",
    }
}

/// What of this person's own is shown in the list of conversations, read at once for all of them.
struct Own {
    sections: BTreeMap<String, Section>,
    levels: BTreeMap<String, Level>,
    stars: BTreeMap<String, bool>,
    drafts: BTreeMap<String, Value>,
    outbox: Vec<Outgoing>,
}

impl Own {
    fn read(core: &Core) -> Res<Self> {
        let store = &core.store;
        Ok(Self {
            sections: store.personals_as(SECTION)?,
            levels: store.personals_as(LEVEL)?,
            stars: store.personals_as(STAR)?,
            drafts: store.personals_as(DRAFT)?,
            outbox: store.outbox()?,
        })
    }

    fn section(&self, conversation: &str) -> Option<String> {
        let has = |section: &Section| section.conversations.iter().any(|c| c == conversation);
        let found = self.sections.iter().filter(|(_, section)| has(section));
        // Two machines can put it in two at once.
        let first = found.min_by_key(|(id, section)| (section.order, (*id).clone()));
        first.map(|(id, _)| id.clone())
    }

    fn drafts(&self, conversation: &str) -> bool {
        let of = |key: &String| key.split(':').next() == Some(conversation);
        self.drafts.keys().any(of)
    }

    /// What waits to be sent to a conversation and did not fail.
    fn waiting(&self, conversation: &str) -> impl Iterator<Item = &Content> {
        let of = move |out: &&Outgoing| out.conversation == conversation && out.error.is_none();
        self.outbox
            .iter()
            .filter(of)
            .filter_map(|out| match &out.item {
                Item::Content { content } => Some(content),
                Item::Delete { .. } => None,
            })
    }
}

/// The change to the bookmarks that the server did not take: the last one, against the list of now.
fn refused(own: &Own, conversation: &str, now: &[Bookmark]) -> Option<RefusedBookmarks> {
    let mut last = own.outbox.iter().rev();
    last.find_map(|out| match (&out.item, &out.error) {
        (
            Item::Content {
                content: Content::Bookmarks { items },
            },
            Some(reason),
        ) if out.conversation == conversation => Some(RefusedBookmarks {
            reason: reason.clone(),
            links: items.iter().filter(|b| !now.contains(b)).cloned().collect(),
        }),
        _ => None,
    })
}

/// The links over a conversation and how many messages are pinned in it, with what waits already done.
fn beside(core: &Core, own: &Own, conversation: &str) -> Res<(Vec<Bookmark>, u64)> {
    let mut bookmarks = core.store.bookmarks(conversation)?;
    let pins = core.store.pins_of(conversation)?;
    let mut pins: BTreeSet<String> = pins.into_iter().map(|pin| pin.target).collect();
    for content in own.waiting(conversation) {
        match content {
            Content::Bookmarks { items } => bookmarks.clone_from(items),
            Content::Pin { target, on: true } => drop(pins.insert(target.clone())),
            Content::Pin { target, on: false } => drop(pins.remove(target)),
            _ => {}
        }
    }
    Ok((bookmarks, pins.len() as u64))
}

pub fn conversation(core: &Core, talk: &Talk) -> Res<Option<ConversationView>> {
    conversation_with(core, talk, &Own::read(core)?)
}

fn conversation_with(core: &Core, talk: &Talk, own: &Own) -> Res<Option<ConversationView>> {
    let Some(c) = talk.conversation.as_ref().filter(|_| !talk.gone) else {
        return Ok(None);
    };
    let member = c.members.contains(&core.me);
    let unread = if member {
        core.store.unread(&c.id, &core.me)?
    } else {
        Default::default()
    };
    let last = core.store.last(&c.id)?;
    let last_words = last.as_ref().map(|m| core.said(m)).transpose()?;
    let last_words = last_words.map(|(said, parts)| parts.brief(&said));
    let last_words = last_words.unwrap_or_default();
    let (bookmarks, pins) = beside(core, own, &c.id)?;
    Ok(Some(ConversationView {
        id: c.id.clone(),
        kind: kind(c).into(),
        title: title(core, c),
        topic: c.topic.clone(),
        people: c.members.iter().map(|m| person_ref(core, m)).collect(),
        member,
        main: c.main,
        archived: c.archived,
        muted: talk.muted,
        unread: unread.messages,
        mentions: if c.kind == Kind::Direct {
            unread.messages
        } else {
            unread.mentions
        },
        at: last.as_ref().map_or(c.created_at, |m| m.at),
        last: last.map(|m| LastView {
            mine: m.person == core.me,
            person: person_ref(core, &m.person),
            text: match m.files.as_slice() {
                [file, ..] if last_words.is_empty() => file_name(&file.name),
                _ => last_words.chars().take(200).collect(),
            },
            at: m.at,
        }),
        seen: talk.seen,
        locked: core.store.locked(&c.id)?,
        starred: own.stars.get(&c.id).is_some_and(|starred| *starred),
        section: own.section(&c.id),
        level: own.levels.get(&c.id).copied(),
        bookmarks_refused: refused(own, &c.id, &bookmarks),
        bookmarks,
        pins,
        draft: own.drafts(&c.id),
        created_by: person_ref(core, &c.created_by),
        created_at: c.created_at,
        blocked: if core.locked.is_some() {
            Some("Let this machine in to write here.".into())
        } else if c.newer && member {
            Some(newer_here().message)
        } else {
            // Before the server was heard who is on the team is not known, and what is written waits.
            (c.kind.sealed() && member && core.version.is_some())
                .then(|| core.readers(c).err())
                .flatten()
                .map(|error| error.message)
        },
    }))
}

/// Every conversation this person can read: theirs and the open channels they are not in.
pub fn conversations(core: &Core) -> Res<Vec<ConversationView>> {
    let own = Own::read(core)?;
    let mut all = Vec::new();
    for talk in core.store.talks()? {
        if !core.is_hidden(&talk.id)? {
            all.extend(conversation_with(core, &talk, &own)?);
        }
    }
    all.sort_by(|a, b| {
        let key = |c: &ConversationView| (!c.main, c.kind == "direct", c.title.to_lowercase());
        key(a).cmp(&key(b))
    });
    Ok(all)
}

/// The sections this person made, in their order, the empty ones too.
pub fn sections(core: &Core) -> Res<Vec<SectionView>> {
    let sections: BTreeMap<String, Section> = core.store.personals_as(SECTION)?;
    let view = |id: &String| SectionView {
        id: id.clone(),
        name: sections[id].name.clone(),
        order: sections[id].order,
    };
    Ok(in_order(&sections).into_iter().map(view).collect())
}

/// Of what this person is told where they chose nothing else.
pub fn usual_level(core: &Core) -> Res<Level> {
    let prefs: Option<Prefs> = core.store.personal_as(PREFS)?;
    Ok(prefs
        .and_then(|prefs| prefs.level)
        .unwrap_or(Level::Mentions))
}

pub fn machines(core: &Core) -> Res<(Vec<MachineView>, Vec<AskView>)> {
    let chain = core.own()?;
    let this = core.keys.id();
    let new: BTreeSet<String> = core.new_machines()?.into_iter().map(|m| m.id).collect();
    let machines = chain
        .machines
        .iter()
        .filter(|m| m.removed_at.is_none())
        .map(|m| MachineView {
            id: m.machine.id.clone(),
            name: m.machine.name.clone(),
            this: m.machine.id == this,
            recovery: m.machine.kind == MachineKind::Recovery,
            added_at: m.added_at,
            new: new.contains(&m.machine.id),
        })
        .collect();
    let asks = core
        .asks
        .iter()
        .map(|ask| AskView {
            id: ask.machine.id.clone(),
            name: ask.machine.name.clone(),
            code: codes::pairing(&chain.genesis, &ask.machine),
            at: ask.at,
        })
        .collect();
    Ok((machines, asks))
}

/// What is pinned in a conversation, the last one first, with what waits to be sent already done. `limit`: at most so many.
pub fn pins(core: &Core, conversation: &str, limit: usize) -> Res<Vec<MessageView>> {
    let mut pins: Vec<String> = core
        .store
        .pins_of(conversation)?
        .into_iter()
        .map(|pin| pin.target)
        .collect();
    let outbox = waiting(core, conversation)?;
    for out in outbox.iter().filter(|out| out.error.is_none()) {
        if let Item::Content {
            content: Content::Pin { target, on },
        } = &out.item
        {
            pins.retain(|pin| pin != target);
            if *on {
                pins.insert(0, target.clone());
            }
        }
    }
    let mut views = Vec::new();
    for pin in pins {
        if views.len() == limit {
            break;
        }
        if let Some(found) = core.store.message(&pin)? {
            views.extend(message(core, found, &outbox)?);
        }
    }
    Ok(views)
}

/// Which messages that came in a person wants to be told of ([`notify::tells`]), unless they are told of nothing now.
pub fn news(core: &Core, ids: &[String], since: i64) -> Res<Vec<ChatEvent>> {
    let prefs = notify::prefs(core);
    if ids.is_empty() || notify::is_quiet(core, &prefs, now_ms()) {
        return Ok(Vec::new());
    }
    let mut talks: BTreeMap<String, Talk> = BTreeMap::new();
    let mut events = Vec::new();
    for id in ids {
        let Some(m) = core.store.message(id)? else {
            continue;
        };
        if m.person == core.me || m.change.is_some() || m.deleted || m.at < since {
            continue;
        }
        if !talks.contains_key(&m.conversation) {
            let talk = core.store.talk(&m.conversation)?.unwrap_or_default();
            talks.insert(m.conversation.clone(), talk);
        }
        let talk = &talks[&m.conversation];
        let Some(c) = &talk.conversation else {
            continue;
        };
        let (thread, seen) = match &m.thread {
            Some(root) => (
                Some(core.store.thread_people(root)?.contains(&core.me)),
                core.store.replies(root, &core.me)?.map_or(0, |r| r.seen),
            ),
            None => (None, talk.seen),
        };
        if talk.gone || m.seq <= seen || !c.members.contains(&core.me) {
            continue;
        }
        let case = Case {
            level: core.store.personal_as(&format!("{LEVEL}{}", c.id))?,
            usual: prefs.level,
            muted: talk.muted,
            direct: c.kind == Kind::Direct,
            named: if !names_me(core, &m.mentions) {
                Named::No
            } else if m.more.here && !m.mentions.contains(&core.me) {
                Named::Here
            } else {
                Named::Yes
            },
            active: core.seen(&core.me, now_ms()).active,
            keyword: keywords::found(&m.text, &prefs.keywords),
            thread,
        };
        if !notify::tells(case) {
            continue;
        }
        let title = match c.kind {
            Kind::Direct if c.members.len() == 2 => core.display_name(&m.person),
            Kind::Direct => title(core, c),
            _ => named(core, c),
        };
        if let Some(message) = one(core, &m.conversation, id)? {
            events.push(ChatEvent::Arrived {
                conversation: m.conversation,
                title,
                message: Box::new(message),
                sound: prefs.sound.unwrap_or(true),
            });
        }
    }
    Ok(events)
}

/// Where something is that is no message yet, or not on its page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Place {
    pub conversation: String,
    /// The conversation, as it is named, without the `#`.
    pub title: String,
    /// `open`, `private` or `direct`.
    pub kind: String,
    /// The message whose thread it is in.
    pub thread: Option<String>,
}

pub fn place(core: &Core, conversation: &str, thread: Option<&str>) -> Res<Option<Place>> {
    let talk = core.store.talk(conversation)?;
    Ok(talk.and_then(|talk| talk.conversation).map(|c| Place {
        title: title(core, &c),
        kind: kind(&c).into(),
        conversation: c.id,
        thread: thread.map(str::to_owned),
    }))
}

fn names_in(text: &str) -> Vec<String> {
    after_ats(text).iter().map(|after| word(after)).collect()
}

fn word(after: &str) -> String {
    let word: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .collect();
    word.trim_end_matches(['.', '-']).to_owned()
}

/// What stands after each `@` of a text, to the end of the line, in small letters. What is quoted names nobody again.
fn after_ats(text: &str) -> Vec<String> {
    let said = text.lines().filter(|line| !line.starts_with('>'));
    let text = said.collect::<Vec<_>>().join("\n");
    let mut found = Vec::new();
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        if c == '@' && !before.is_alphanumeric() {
            let line = text[at + 1..].lines().next().unwrap_or_default();
            // As much as a name has: a text of nothing but `@` is not read a thousand times over.
            let line: String = line.chars().take(120).collect();
            found.push(line.to_lowercase());
        }
        before = c;
    }
    found
}

const EVERYONE: [&str; 3] = ["channel", "everyone", "all"];

/// It names whoever is active now with `@here`, and not everyone.
pub fn names_only_who_is_here(text: &str) -> bool {
    let named = names_in(text);
    named.iter().any(|word| word == "here")
        && !named.iter().any(|word| EVERYONE.contains(&word.as_str()))
}

/// The people a text names with `@name` or `@Display Name`, and `*` for `@channel`, `@everyone` or `@here`. The page
/// marks them in the same way (`namedAt` of ui/src/names.ts).
pub fn mentions(core: &Core, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for after in after_ats(text) {
        // Whether it is there in full, or only the beginning of somebody else's: "Ana Souzada" is not Ana Souza.
        let fits = core.team.iter().filter_map(|m| {
            let rest = after.strip_prefix(&m.display_name.to_lowercase())?;
            let goes_on = rest.starts_with(char::is_alphanumeric);
            m.display_name.contains(' ').then_some((m, goes_on))
        });
        let (another, full): (Vec<_>, Vec<_>) = fits.partition(|(_, goes_on)| *goes_on);
        if let Some((member, _)) = full.iter().max_by_key(|(m, _)| m.display_name.len()) {
            if !found.contains(&member.name) {
                found.push(member.name.clone());
            }
            continue;
        }
        if !another.is_empty() {
            continue;
        }
        let name = match word(&after).as_str() {
            "here" => Some("*".to_owned()),
            word if EVERYONE.contains(&word) => Some("*".to_owned()),
            word => core
                .team
                .iter()
                .find(|m| m.name.to_lowercase() == word)
                .map(|m| m.name.clone()),
        };
        if let Some(name) = name.filter(|name| !found.contains(name)) {
            found.push(name);
        }
    }
    found
}
