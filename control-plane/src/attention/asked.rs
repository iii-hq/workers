//! What a request says besides its line, for who decides away from the machine: why the agent asks, in
//! its own words, and, of a call that deletes, what would go and whether git has it ([`loss`]).
//!
//! The request never waits for this: it is told first, and what is learnt of it comes after, as a
//! change of the item. The disk is counted once and not again: it says what was true when it was
//! asked. The agent's words are only in memory, and are read again after a restart. Nothing of it is a
//! ground to allow or to refuse. Absent is "not known".
//!
//! Of a fix's sending to GitHub, the worker that makes it says what it would do ([`Sends`]).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_activity::{
    AttentionOption, AttentionQuestion, TranscriptMessage, TranscriptRequest, now_ms,
};
use iii_secret_shapes::SHAPES;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::loss::{self, Kind, Undo};
use super::{Pending, held_ids, pending_of, touch};
use crate::ctx::Ctx;
use crate::federation::fixes::{Change, is_zero};
use crate::ingest::{ATTENTION, Emit};
use crate::messages::cut_words;
use crate::started::{plain_lines, transcript};

/// The most characters of why the agent asks, and of a question.
const WHY_MAX: usize = 280;
const QUESTION_MAX: usize = 2_000;
/// The most characters of the options of a question together, or of all of several asked at once. They are
/// the answer, so they go whole or not at all.
const OPTIONS_MAX: usize = 4_000;
/// How long what is deleted may take to count.
const COUNTED_IN: Duration = Duration::from_secs(10);
/// What takes longer than this does not hold back why the agent asks.
const SOON: Duration = Duration::from_millis(400);
/// How many times the gate is asked for a call it did not answer about.
const TRIES: u32 = 3;
/// How far back the agent's last words are looked for.
const MESSAGES: u32 = 20;

/// What a request deletes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lost {
    pub kind: Kind,
    /// As the line of the request names it.
    pub target: String,
    pub count: u64,
    pub bytes: u64,
}

/// What a question asks. Its options are in the exact words the answer takes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub text: String,
    pub options: Vec<String>,
    pub multiple: bool,
    /// Some of it is not here: the conversation has the whole.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// Several questions at once. Who does not know `questions` leaves them to the machine, and so does
    /// everybody when it is empty: they do not fit, or a harness that is older takes no answer to them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_machine: bool,
    /// Each of them, in the order of the answers. `text` says how many there are, and their names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<OneOf>,
}

/// One of several questions asked at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OneOf {
    pub header: String,
    pub text: String,
    pub options: Vec<AttentionOption>,
    pub multiple: bool,
    /// `false` when it takes only its options.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub free_text: bool,
}

fn yes() -> bool {
    true
}

/// What a fix's sending to GitHub would do; its title is the line of the request. Nothing of it goes live,
/// so whether it can be undone is said in `undo`, and never as "not known".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sends {
    pub undo: String,
    /// What changes, in the agent's words, with its files and whether it was tested. Last, the files it
    /// said nothing of.
    pub changes: Vec<Change>,
    /// The files that are not in `changes`.
    #[serde(skip_serializing_if = "is_zero")]
    pub more_files: u32,
    pub repository: String,
    pub branch: String,
    /// The commit's message: the agent's words too. Absent: only commits that are made go, the person's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Sends {
    /// As the gate holds it. `None` for what this version cannot read.
    pub(super) fn of(said: &Value) -> Option<Self> {
        let mut sends: Self = serde_json::from_value(said.clone()).ok()?;
        for change in &mut sends.changes {
            change.known();
        }
        sends.message = sends.message.map(|message| clean(&message));
        (!sends.branch.is_empty()).then_some(sends)
    }

    /// Without the agent's words.
    pub(crate) fn unsaid(mut self) -> Self {
        self.changes
            .iter_mut()
            .for_each(|change| change.what = None);
        self.changes.retain(|change| !change.files.is_empty());
        Self {
            message: None,
            ..self
        }
    }

    /// One line for each change: "Adds the comma · brindes.py · Not tested".
    pub fn lines(&self) -> Vec<String> {
        let told = self.changes.iter().any(|change| change.what.is_some());
        let line = |change: &Change| {
            let files: Vec<&str> = change.files.iter().map(|f| f.file.as_str()).collect();
            let what = change
                .what
                .clone()
                .or_else(|| told.then(|| "Also changes, with no word of the agent".to_owned()));
            let tested = match (change.tested.as_deref(), change.with.as_deref()) {
                (Some("no"), _) => Some("Not tested".to_owned()),
                (Some("said"), Some("run")) => Some("Tested when it runs here".to_owned()),
                (Some("said"), Some(with)) => Some(format!("Tested with {with}, the agent says")),
                (Some("said"), None) => Some("Tested, the agent says".to_owned()),
                _ => None,
            };
            let files = (!files.is_empty()).then(|| files.join(", "));
            [what, files, tested]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let more = match self.more_files {
            0 => None,
            1 => Some("1 more file".to_owned()),
            n => Some(format!("{n} more files")),
        };
        self.changes.iter().map(line).chain(more).collect()
    }

    /// In place of the call's arguments, for who shows those with their names.
    pub fn labelled(&self) -> String {
        let mut all = json!({
            "What changes": self.lines().join("\n"),
            "Repository": self.repository,
            "Branch": self.branch,
        });
        if let Some(message) = &self.message {
            all["Commit message"] = json!(message);
        }
        all.to_string()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost: Option<Lost>,
    /// `Unknown` is an answer: it was looked at, or it is of a kind nothing can tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Undo>,
    /// How many of `lost` do not come back; absent with `No` when only some of them are certain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_in_git: Option<u64>,
    /// When the disk was looked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends: Option<Sends>,
}

impl Asked {
    /// Without what is of the conversation: the agent's words and the question.
    pub fn unsaid(self) -> Self {
        Self {
            why: None,
            question: None,
            sends: self.sends.map(Sends::unsaid),
            ..self
        }
    }
}

/// What the item `id` would send to GitHub. A channel may be told of it before it is kept here: then
/// the gate is asked.
pub(crate) async fn sends_of(ctx: &Ctx, id: &str) -> Option<Sends> {
    held_ids(id)?;
    let kept = ctx.store.with_conn(|conn| kept(conn, id));
    if let Some(sends) = kept.ok().flatten().and_then(|asked| asked.sends) {
        return Some(sends);
    }
    match pending_of(ctx, id).await {
        Pending::Held(pending) => Sends::of(&pending["sends"]),
        _ => None,
    }
}

/// What is being looked at, and how many at a time may read the disk.
pub struct State {
    looking: Mutex<HashSet<String>>,
    disk: Semaphore,
}

impl Default for State {
    fn default() -> Self {
        Self {
            looking: Mutex::default(),
            disk: Semaphore::new(2),
        }
    }
}

/// What the item `id` says of its own: what was learnt of it, and the question it is.
pub fn of(
    conn: &Connection,
    id: &str,
    kind: &str,
    description: &str,
    actions: &Value,
) -> rusqlite::Result<Asked> {
    let mut asked = kept(conn, id)?.unwrap_or_default();
    match kind {
        // Only a call the gate holds may be a delete it can tell.
        "approval" if held_ids(id).is_none() => asked.undo = Some(Undo::Unknown),
        "question" => asked.question = question(description, actions),
        _ => {}
    }
    Ok(asked)
}

/// What was learnt of it before.
fn kept(conn: &Connection, id: &str) -> rusqlite::Result<Option<Asked>> {
    let counted: Option<String> = conn
        .prepare_cached("SELECT counted FROM asked WHERE item_id = ?1")?
        .query_row([id], |r| r.get(0))
        .optional()?;
    let counted = counted.and_then(|counted| serde_json::from_str::<Asked>(&counted).ok());
    let said: Option<(Option<String>, Option<String>)> = conn
        .prepare_cached("SELECT why, sends FROM asked_why WHERE item_id = ?1")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(match (counted, said) {
        (None, None) => None,
        (counted, said) => {
            let (why, sends) = said.unwrap_or_default();
            Some(Asked {
                why,
                sends: sends.and_then(|sends| serde_json::from_str(&sends).ok()),
                ..counted.unwrap_or_default()
            })
        }
    })
}

pub(crate) fn question(description: &str, actions: &Value) -> Option<Question> {
    let text = clean(description);
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let long = text.chars().count() > QUESTION_MAX;
    let text = match long {
        true => format!("{}…", cut_words(text, QUESTION_MAX - 1)),
        false => text.to_owned(),
    };
    let answer = actions
        .as_array()
        .and_then(|actions| actions.iter().find(|action| action["id"] == "answer"));
    let input = answer
        .map(|answer| &answer["input"])
        .unwrap_or(&Value::Null);
    if input["type"] == SEVERAL {
        let questions = several(&input["questions"]);
        return Some(Question {
            text,
            cut: long || questions.is_none(),
            on_machine: true,
            questions: questions.unwrap_or_default(),
            ..Question::default()
        });
    }
    let options: Vec<String> = input["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| option.as_str().map(str::to_owned))
        .collect();
    let many = options.iter().map(|o| o.chars().count()).sum::<usize>() > OPTIONS_MAX;
    Some(Question {
        text,
        multiple: input["multiple"] == true && !many,
        options: if many { vec![] } else { options },
        cut: long || many,
        on_machine: answer.is_none(),
        ..Question::default()
    })
}

/// The kind of input that several questions asked at once take.
pub(crate) const SEVERAL: &str = "questions";

/// Several questions asked at once. They are answered together, so they go whole or not at all.
fn several(asked: &Value) -> Option<Vec<OneOf>> {
    let asked: Vec<AttentionQuestion> = serde_json::from_value(asked.clone()).ok()?;
    let questions: Vec<OneOf> = asked
        .into_iter()
        .map(|one| OneOf {
            header: clean(&one.header).trim().to_owned(),
            text: clean(&one.question).trim().to_owned(),
            // The label is the answer, in its exact words.
            options: one
                .options
                .into_iter()
                .map(|option| AttentionOption {
                    description: option.description.map(|text| clean(&text)),
                    ..option
                })
                .collect(),
            multiple: one.multiple,
            free_text: one.free_text,
        })
        .collect();
    let size = |text: &str| text.chars().count();
    let texts: usize = questions
        .iter()
        .map(|one| size(&one.header) + size(&one.text))
        .sum();
    let options: usize = questions
        .iter()
        .flat_map(|one| &one.options)
        .map(|o| size(&o.label) + o.description.as_deref().map_or(0, size))
        .sum();
    (!questions.is_empty() && texts <= QUESTION_MAX && options <= OPTIONS_MAX).then_some(questions)
}

/// The approvals and questions among what was just told, to be looked at after it.
pub fn new_in(emits: &[Emit]) -> Vec<String> {
    let of = |emit: &Emit| {
        let said = &emit.payload;
        let asks = matches!(said["kind"].as_str(), Some("approval" | "question"));
        (emit.function == ATTENTION && said["op"] == "set" && asks)
            .then(|| said["item_id"].as_str().map(str::to_owned))?
    };
    emits.iter().filter_map(of).collect()
}

/// Learns what there is to learn of an open item, once, without holding anybody.
pub fn look(ctx: &Arc<Ctx>, id: String) {
    let looking = || ctx.asked.looking.lock().unwrap_or_else(|e| e.into_inner());
    if !looking().insert(id.clone()) {
        return;
    }
    let ctx = ctx.clone();
    tokio::spawn(async move {
        learn(&ctx, &id).await;
        let mut looking = ctx.asked.looking.lock().unwrap_or_else(|e| e.into_inner());
        looking.remove(&id);
    });
}

struct Open {
    kind: String,
    activity: Option<String>,
    since: i64,
    heard: bool,
    counted: bool,
}

async fn learn(ctx: &Arc<Ctx>, id: &str) {
    let open = ctx.store.with_conn(|c| {
        c.query_row(
            "SELECT kind, activity_id, COALESCE(created_at, 0),
                    EXISTS (SELECT 1 FROM asked_why w WHERE w.item_id = t.id),
                    EXISTS (SELECT 1 FROM asked k WHERE k.item_id = t.id)
             FROM attention t WHERE id = ?1 AND state = 'open'",
            [id],
            |r| {
                Ok(Open {
                    kind: r.get(0)?,
                    activity: r.get(1)?,
                    since: r.get(2)?,
                    heard: r.get(3)?,
                    counted: r.get(4)?,
                })
            },
        )
        .optional()
    });
    let Ok(Some(open)) = open else {
        return;
    };
    let held = open.kind == "approval";
    if (held && held_ids(id).is_none()) || (open.heard && (open.counted || !held)) {
        return;
    }
    let (mut why, mut removes, mut sends) = (None, None, None);
    if held {
        let Some(pending) = held_here(ctx, id).await else {
            return;
        };
        why = pending["why"].as_str().and_then(told);
        removes = Removes::of(&pending["removes"]);
        sends = Sends::of(&pending["sends"]);
    }
    if why.is_none()
        && let Some(activity) = &open.activity
    {
        why = last_words(ctx, activity, open.since).await;
    }
    let count = match removes {
        _ if !held || open.counted => return keep(ctx, id, (&why, &sends), None).await,
        // Its own words say what can be taken back.
        None if sends.is_some() => {
            return keep(ctx, id, (&why, &sends), Some(&Asked::default())).await;
        }
        None => {
            let unknown = Asked {
                undo: Some(Undo::Unknown),
                ..Asked::default()
            };
            return keep(ctx, id, (&why, &sends), Some(&unknown)).await;
        }
        Some(removes) => removes,
    };
    let Ok(_turn) = ctx.asked.disk.acquire().await else {
        return;
    };
    let mut counting = tokio::task::spawn_blocking(move || count.count());
    let counted = match tokio::time::timeout(SOON, &mut counting).await {
        Ok(counted) => counted,
        Err(_) => {
            keep(ctx, id, (&why, &sends), None).await;
            counting.await
        }
    };
    if let Ok(counted) = counted {
        keep(ctx, id, (&why, &sends), Some(&counted)).await;
    }
}

/// The call of the item as the gate holds it. `None` when it is held no more, or the gate is gone.
async fn held_here(ctx: &Ctx, id: &str) -> Option<Value> {
    for again in 0..TRIES {
        match pending_of(ctx, id).await {
            Pending::Held(pending) => return Some(pending),
            Pending::Gone => return None,
            Pending::NoAnswer => tokio::time::sleep(Duration::from_secs(1 << again)).await,
        }
    }
    None
}

/// Keeps what was learnt and tells it, unless the item was answered meanwhile.
async fn keep(
    ctx: &Ctx,
    id: &str,
    (why, sends): (&Option<String>, &Option<Sends>),
    counted: Option<&Asked>,
) {
    let told = sends.as_ref().map(|sends| json!(sends).to_string());
    let written = ctx.store.with_tx(|c| {
        let open = "FROM attention WHERE id = ?1 AND state = 'open'";
        let heard = c.execute(
            &format!(
                "INSERT OR REPLACE INTO asked_why (item_id, why, sends) SELECT id, ?2, ?3 {open}"
            ),
            params![id, why, told],
        )?;
        if let Some(counted) = counted {
            c.execute(
                &format!("INSERT OR IGNORE INTO asked (item_id, counted) SELECT id, ?2 {open}"),
                params![id, json!(counted).to_string()],
            )?;
        }
        Ok(heard > 0)
    });
    match written {
        Ok(true) if why.is_some() || sends.is_some() || counted.is_some() => {
            // The names of a machine with much work are told every 30 seconds: a person who decides now
            // does not wait for the next.
            ctx.federation.names.renew();
            touch(ctx, id).await;
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "could not keep what a request says"),
    }
}

/// What the gate is certain that a call deletes.
#[derive(Debug, Deserialize)]
struct Removes {
    paths: Vec<String>,
    target: String,
    #[serde(default)]
    recursive: bool,
}

impl Removes {
    fn of(said: &Value) -> Option<Self> {
        let removes: Self = serde_json::from_value(said.clone()).ok()?;
        (!removes.paths.is_empty()).then_some(removes)
    }

    fn count(self) -> Asked {
        let unknown = Asked {
            undo: Some(Undo::Unknown),
            ..Asked::default()
        };
        let seen_at = now_ms();
        let Some(loss) = loss::count(&self.paths, self.recursive, Instant::now() + COUNTED_IN)
        else {
            return unknown;
        };
        Asked {
            lost: Some(Lost {
                kind: loss.kind,
                target: self.target,
                count: loss.count,
                bytes: loss.bytes,
            }),
            undo: loss.undo,
            not_in_git: loss.not_in_git,
            seen_at: Some(seen_at),
            ..Asked::default()
        }
    }
}

// --- the agent's words --------------------------------------------------------------------------

/// The last thing the agent said before it asked, in the same turn: never across what somebody wrote
/// to it, which it may not have answered.
async fn last_words(ctx: &Ctx, activity: &str, asked_at: i64) -> Option<String> {
    let request = TranscriptRequest {
        newest: true,
        limit: Some(MESSAGES),
        ..Default::default()
    };
    let page = transcript(ctx, activity, request).await.ok()??;
    // A provider that does not know `newest` answers with the beginning, and does not say `earlier`.
    page.earlier.as_ref()?;
    last_said(&page.messages, asked_at)
}

fn last_said(messages: &[TranscriptMessage], asked_at: i64) -> Option<String> {
    messages
        .iter()
        .rev()
        .take_while(|message| message.role == "agent")
        .filter(|message| message.at <= asked_at)
        .find_map(|message| ending(&message.text))
}

/// What the agent wrote to say why it makes a call, or what a change of its fix does.
pub(crate) fn told(text: &str) -> Option<String> {
    let line = plain_lines(&clean(text)).collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then(|| shorten(&line))
}

/// The end of what it said, in the whole lines that fit: that is what comes right before the call.
fn ending(text: &str) -> Option<String> {
    let text = clean(text);
    let mut lines = plain_lines(&text).rev();
    let mut said = shorten(&lines.next()?);
    for line in lines {
        if said.chars().count() + 1 + line.chars().count() > WHY_MAX {
            break;
        }
        said = format!("{line} {said}");
    }
    Some(said)
}

fn shorten(line: &str) -> String {
    match line.chars().count() > WHY_MAX {
        true => format!("{}…", cut_words(line, WHY_MAX - 1)),
        false => line.to_owned(),
    }
}

/// The text without the secrets that have a known shape, and without what draws nothing or turns the
/// text around.
pub(crate) fn clean(text: &str) -> String {
    let mut text: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .filter(|c| {
            !matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}' | '\u{FEFF}')
        })
        .collect();
    for shape in SHAPES.iter() {
        for span in shape.find(&text).into_iter().rev() {
            text.replace_range(span, "[redacted]");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D-236: a commit of the person's goes by its name; with nothing of the agent's to commit, no message is told.
    #[test]
    fn a_sending_of_the_persons_commits_says_their_names_and_no_message() {
        let sends = Sends::of(&json!({
            "title": "Send your commit “Set the lead time” to GitHub", "undo": "Nothing goes live.",
            "changes": [{ "what": "Set the lead time", "yours": true, "files": [{ "file": "frete.py" }] }],
            "repository": "ada/loja-api", "branch": "iii-cloud/x",
        }));
        let sends = sends.unwrap();
        assert_eq!(sends.lines(), ["Set the lead time · frete.py"]);
        let labelled: Value = serde_json::from_str(&sends.labelled()).unwrap();
        assert_eq!(
            labelled,
            json!({ "What changes": "Set the lead time · frete.py", "Repository": "ada/loja-api",
                "Branch": "iii-cloud/x" })
        );
    }

    fn message(role: &str, text: &str, at: i64) -> TranscriptMessage {
        TranscriptMessage {
            id: format!("m{at}"),
            role: role.into(),
            text: text.into(),
            told: None,
            at,
            calls: vec![],
            failed: vec![],
        }
    }

    fn four() -> Value {
        json!([
            { "header": "Health route", "question": "Should I add a /health route? carga has none.",
              "options": [{ "label": "Add  /health", "description": "One route.\u{202E}" }, { "label": "Use /total" }] },
            { "header": "Environments", "question": "Which ones?", "multiple": true,
              "options": [{ "label": "production" }, { "label": "staging" }] },
            { "header": "TLS", "question": "Use TLS?", "free_text": false,
              "options": [{ "label": "Yes" }, { "label": "No" }] },
            { "header": "PR title", "question": "What should it be called?" },
        ])
    }

    fn at_once(questions: Value) -> Option<Question> {
        let actions = json!([
            { "id": "answer", "label": "Answer", "input": { "type": "questions", "questions": questions } },
            { "id": "dismiss", "label": "Dismiss" }
        ]);
        question(
            "4 questions: Health route, Environments and 2 more",
            &actions,
        )
    }

    #[test]
    fn several_questions_go_whole_and_an_older_browser_leaves_them_to_the_machine() {
        assert_eq!(
            json!(at_once(four())),
            json!({
                "text": "4 questions: Health route, Environments and 2 more",
                "options": [], "multiple": false, "on_machine": true,
                "questions": [
                    { "header": "Health route", "text": "Should I add a /health route? carga has none.",
                      "options": [{ "label": "Add  /health", "description": "One route." }, { "label": "Use /total" }],
                      "multiple": false },
                    { "header": "Environments", "text": "Which ones?",
                      "options": [{ "label": "production" }, { "label": "staging" }], "multiple": true },
                    { "header": "TLS", "text": "Use TLS?", "free_text": false,
                      "options": [{ "label": "Yes" }, { "label": "No" }], "multiple": false },
                    { "header": "PR title", "text": "What should it be called?", "options": [], "multiple": false },
                ]
            })
        );
        // What is told is read back as it is.
        let told = at_once(four()).unwrap();
        assert_eq!(
            serde_json::from_value::<Question>(json!(told)).unwrap(),
            told
        );
    }

    #[test]
    fn several_questions_that_do_not_fit_together_are_left_to_the_machine() {
        let whole = |questions: Value| {
            let asked = at_once(questions).unwrap();
            assert!(asked.on_machine && asked.options.is_empty());
            assert_eq!(asked.cut, asked.questions.is_empty());
            !asked.cut
        };
        // Each of them would fit alone.
        let long = |chars: usize| json!([{ "header": "A", "question": "x".repeat(chars) }, { "header": "B", "question": "y".repeat(1_000) }]);
        assert!(whole(long(998)));
        assert!(!whole(long(999)));
        let wordy = |chars: usize| {
            let option = json!({ "label": "x".repeat(80), "description": "y".repeat(chars) });
            let one = json!({ "header": "A", "question": "?", "options": [option, option] });
            json!([one, one])
        };
        assert!(whole(wordy(920)));
        assert!(!whole(wordy(921)));
        // What this version cannot read is not half read.
        assert!(!whole(json!([{ "header": "A" }])) && !whole(json!([])) && !whole(Value::Null));
    }

    /// iii cloud's web opens the same items.
    #[test]
    fn a_request_says_what_the_fixture_says() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/names-v1-details.json"))
                .unwrap();
        let told = |map: &str| fixture["joined"][map].as_object().unwrap().iter();
        let decided = told("decided").map(|(id, one)| (id, &one["what"]));
        for (id, item) in told("items").chain(decided) {
            let mut item = item.clone();
            item.as_object_mut().unwrap().remove("words");
            let asked: Asked = serde_json::from_value(item.clone()).unwrap();
            assert_eq!(json!(asked), item, "{id}");
        }
    }

    #[test]
    fn the_agents_words_are_one_plain_line_without_a_secret() {
        assert_eq!(
            told("**Old** build files:\n\n- the new one is in `dist`\u{202E}").as_deref(),
            Some("Old build files: the new one is in dist")
        );
        assert_eq!(told(" \n---\n"), None);
        let key = format!("ghp_{}", "a1B2c3D4e5".repeat(4).get(..36).unwrap());
        assert_eq!(
            told(&format!("Push with {key} now")).as_deref(),
            Some("Push with [redacted] now")
        );
        // Of one line, the secret of two is not left behind.
        assert_eq!(
            told("Use password: \"hunter2 123\"").as_deref(),
            Some("Use password: \"[redacted]\"")
        );
        let long = told(&"word ".repeat(100)).unwrap();
        assert!(
            long.chars().count() <= WHY_MAX && long.ends_with("word…"),
            "{long}"
        );
    }

    #[test]
    fn without_a_reason_it_is_the_last_thing_the_agent_said_in_that_turn() {
        let said = |messages: &[TranscriptMessage]| last_said(messages, 50);
        let turn = [
            message("agent", "Of the turn before.", 1),
            message("person", "Clean it up", 10),
            message(
                "agent",
                "Let me see.\n\nThese are old files.\nI will delete them.",
                20,
            ),
            message("agent", "", 30),
        ];
        assert_eq!(
            said(&turn).as_deref(),
            Some("Let me see. These are old files. I will delete them.")
        );
        // What was said after it asked is not why it asked.
        let mut later = turn.to_vec();
        later.push(message("agent", "While that waits, the tests.", 60));
        assert_eq!(said(&later), said(&turn));
        // It said nothing since the person wrote: the turn before is of something else.
        assert_eq!(said(&turn[..2]), None);
        // Of a long one, the whole lines of the end.
        let long = format!("{}\nThe old route is still called.", "word ".repeat(80));
        assert_eq!(
            said(&[message("agent", &long, 20)]).as_deref(),
            Some("The old route is still called.")
        );
    }

    #[test]
    fn a_question_goes_whole_with_the_exact_words_of_its_options() {
        let answer = |options: Value| {
            json!([{ "id": "answer", "label": "Answer",
                     "input": { "kind": "choice", "options": options, "multiple": true } }])
        };
        assert_eq!(
            question(
                "Keep the old route?\nIt is `GET /v1`.",
                &answer(json!(["Keep  it", "Remove it"]))
            ),
            Some(Question {
                text: "Keep the old route?\nIt is `GET /v1`.".into(),
                options: vec!["Keep  it".into(), "Remove it".into()],
                multiple: true,
                ..Question::default()
            })
        );
        // Free text, and several at once from a harness that takes no answer to them.
        let free = question("Why?", &json!([{ "id": "answer", "label": "Answer" }])).unwrap();
        assert_eq!(
            (free.options.len(), free.cut, free.on_machine),
            (0, false, false)
        );
        let several = question("The first", &json!([{ "id": "dismiss" }])).unwrap();
        assert!(several.on_machine && several.options.is_empty());
        // What does not fit is said, and no option is half an answer.
        let long = question(&"word ".repeat(1_000), &answer(json!(["a"]))).unwrap();
        assert!(long.cut && long.text.chars().count() <= QUESTION_MAX);
        assert_eq!(long.options, ["a"]);
        let many = question("Which?", &answer(json!(vec!["x".repeat(500); 9]))).unwrap();
        assert_eq!(
            (many.cut, many.options.len(), many.multiple),
            (true, 0, false)
        );
    }
}
