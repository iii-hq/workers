//! What an agent reads of an environment's log: the words without what is hidden in them, and none of them when a
//! `.env` of the project couldn't be read, for a value of it may be in any. The person's screens show them all the same,
//! and say so.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::moment::{Evidence, UNHIDDEN};
use crate::pipe::Look;
use crate::place::{self, Here, Hidden, Place, SHOWN};
use crate::redact::{HIDDEN, Hider};
use crate::said::{Said, SaidLines};
use crate::types::{Deploy, Diagnosis, HandoffBrief, Status};

const LEFT_OUT: &str = "so a value kept there can't be hidden: the words of the log are left out here, and the counts stay. The person reads the words on the iii cloud screen.";

/// `Hidden::unread`, as an agent reads it.
pub(crate) fn why(unread: &str) -> String {
    unread.replace(SHOWN, LEFT_OUT)
}

/// The same, in an event of a live log: a screen that anybody can observe has no words of it until it is a newer one.
fn why_live(unread: &str) -> String {
    let what = match unread.is_empty() {
        true => "What to hide in this log isn't known",
        false => unread.trim_end_matches(SHOWN).trim_end_matches([' ', ',']),
    };
    let so = match unread.is_empty() {
        true => ":",
        false => ", so a value kept there can't be hidden:",
    };
    format!(
        "{what}{so} the words of the log are left out here. Update the iii app, or reload the page, to read them."
    )
}

/// `settings::are_open`, on the heap: it is large, and asked from deep.
fn are_open(ctx: &Ctx) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
    Box::pin(crate::settings::are_open(ctx))
}

/// Why this caller reads no words of the log. None: they read them.
async fn withheld(ctx: &Ctx, unhidden: &Option<String>) -> Option<String> {
    let unread = unhidden.as_ref()?;
    (!are_open(ctx).await).then(|| why(unread))
}

pub(crate) async fn said(ctx: &Ctx, mut of: Said) -> Said {
    if let Some(why) = withheld(ctx, &of.unhidden).await {
        for g in &mut of.groups {
            g.say.clear();
            g.holes.clear();
            g.sample.text.clear();
            (g.sample.body, g.sample.trace_id) = (None, None);
        }
        of.unhidden = Some(why);
    }
    of
}

pub(crate) async fn lines(ctx: &Ctx, mut of: SaidLines) -> SaidLines {
    if let Some(why) = withheld(ctx, &of.unhidden).await {
        for l in &mut of.lines {
            l.text.clear();
            (l.body, l.trace_id) = (None, None);
        }
        of.unhidden = Some(why);
    }
    of
}

/// The evidence of a hand-off in its agent's brief. What couldn't be hidden stays in this worker's own record: what the
/// problem said is looked for again by its words.
fn evidence(mut of: Evidence) -> Evidence {
    let Some(unread) = of.unread.iter_mut().find(|u| u.what == UNHIDDEN) else {
        return of;
    };
    unread.why = why(&unread.why);
    let by = &mut of.written_by_others;
    by.trace.clear();
    for l in by.line.iter_mut().chain(&mut by.events) {
        l.text.clear();
    }
    for s in &mut by.said {
        s.say.clear();
        s.sample.clear();
    }
    of
}

/// The lines of a deployment, what quotes them, and the release command that failed.
struct Lines<'a> {
    log: Vec<&'a mut Vec<String>>,
    command: Option<&'a mut String>,
    /// It has the command in it.
    title: Option<&'a mut String>,
    diagnosis: Option<&'a mut Diagnosis>,
    unhidden: &'a mut Option<String>,
}

impl Lines<'_> {
    fn none(&self) -> bool {
        self.no_words() && self.command.is_none()
    }

    /// Nothing of a log.
    fn no_words(&self) -> bool {
        self.log.iter().all(|l| l.is_empty()) && self.diagnosis.is_none()
    }

    fn hide(self, hidden: &Hidden) {
        if !self.no_words() {
            *self.unhidden = hidden.unread.as_deref().map(why);
        }
        // The command is of the project's own settings, not of a log: also when a `.env` can't be read it says what failed.
        if let Some(command) = self.command {
            let all = vec![(None, command.clone())];
            let told = crate::said::hide_all(all, &Hider::new(&hidden.values)).concat();
            if let Some(title) = self.title {
                *title = title.replace(&*command, &told);
            }
            *command = told;
        }
        let mut all: Vec<(Option<String>, &mut String)> = Vec::new();
        for (n, lines) in self.log.into_iter().enumerate() {
            if hidden.unread.is_some() {
                lines.clear();
            }
            // Each is a log of its own.
            all.extend(lines.iter_mut().map(|line| (Some(n.to_string()), line)));
        }
        if let Some(d) = self.diagnosis {
            all.extend([(None, &mut d.cause), (None, &mut d.next_step)]);
            // The others are of a file.
            let of_log = d.evidence.iter_mut().filter(|e| e.starts_with("log: "));
            all.extend(of_log.map(|e| (None, e)));
        }
        let texts = all.iter().map(|(of, text)| (of.clone(), text.to_string()));
        let told = Veil::new(hidden).hide(texts.collect());
        for ((_, text), told) in all.into_iter().zip(told) {
            *text = told;
        }
    }
}

fn of_deploy(d: &mut Deploy) -> Lines<'_> {
    let mut log = vec![&mut d.log_tail];
    let (mut command, mut title, mut diagnosis) = (None, None, None);
    if let Some(f) = &mut d.failure {
        log.push(&mut f.log_tail);
        command = f.release_command.as_mut();
        title = Some(&mut f.title);
        diagnosis = f.diagnosis.as_mut();
    }
    Lines {
        log,
        command,
        title,
        diagnosis,
        unhidden: &mut d.unhidden,
    }
}

/// A deployment as whoever listens to the events may read it: an agent may be among them. Nobody asked for it: it opens
/// no pipe that nobody asked to open.
pub(crate) fn told(ctx: &Ctx, d: &mut Deploy) {
    if of_deploy(d).none() {
        return;
    }
    let here = place::here_known(ctx, &d.environment_id);
    let mut hidden = place::hidden(ctx, &here, Look::by_itself());
    // It couldn't be read when these lines were.
    hidden.unread = d.unhidden.clone().or(hidden.unread);
    of_deploy(d).hide(&hidden);
}

/// The deployments of a status, when it isn't the person who asks. It is asked for all the time: it opens no pipe that
/// nobody asked to open. `iii-cloud::watch` does.
pub(crate) async fn status(ctx: &Ctx, of: &mut Status) {
    let from = of.running_deploys.iter_mut().chain(&mut of.fix_deploys);
    let mut all = of.deploys.iter_mut().chain(from.map(|r| &mut r.deploy));
    let any = all.any(|d| !of_deploy(d).none()) || of.handoff_brief.is_some();
    if !any || are_open(ctx).await {
        return;
    }
    let look = Look::by_itself();
    let mut known: HashMap<String, Hidden> = HashMap::new();
    let from = of.running_deploys.iter_mut().chain(&mut of.fix_deploys);
    for d in of.deploys.iter_mut().chain(from.map(|r| &mut r.deploy)) {
        if !of_deploy(d).none() {
            let environment = d.environment_id.clone();
            let hidden = known.entry(environment).or_insert_with_key(|id| {
                let here = place::here_known(ctx, id);
                place::hidden(ctx, &here, look)
            });
            of_deploy(d).hide(hidden);
        }
    }
    if let Some(b) = &mut of.handoff_brief {
        brief(ctx, b, look);
    }
}

/// A deployment this caller asked for, on the heap as `are_open`. An agent's opens a pipe for what is hidden in it.
pub(crate) fn deploy(
    ctx: &Ctx,
    mut d: Deploy,
) -> Pin<Box<dyn Future<Output = Deploy> + Send + '_>> {
    Box::pin(async move {
        if !of_deploy(&mut d).none() && !are_open(ctx).await {
            let here = place::here_known(ctx, &d.environment_id);
            of_deploy(&mut d).hide(&place::hidden(ctx, &here, Look::to_hide()));
        }
        d
    })
}

/// A brief as its agent reads it.
pub(crate) fn brief(ctx: &Ctx, of: &mut HandoffBrief, look: Look) {
    of.evidence = of.evidence.take().map(evidence);
    let Some(d) = &mut of.deploy else { return };
    let lines = Lines {
        log: vec![&mut d.log_tail],
        command: d.release_command.as_mut(),
        title: d.title.as_mut(),
        diagnosis: d.diagnosis.as_mut(),
        unhidden: &mut d.unhidden,
    };
    if !lines.none() {
        let here = place::here_known(ctx, &of.environment_id);
        lines.hide(&place::hidden(ctx, &here, look));
    }
}

/// The routes of iii cloud that give lines of a log: the log's own, a deployment's events, and what a diagnosis rests on.
pub(crate) fn is_log(route: &[String]) -> bool {
    let of = ["logs", "events", "diagnoses"];
    route.iter().any(|part| of.contains(&part.as_str()))
}

/// Where the words are in the answers of those routes.
const WORDS: [&str; 4] = ["message", "excerpt", "text", "next_step"];

/// A text of an answer, the worker that wrote it, and when.
struct Word<'a> {
    worker: Option<String>,
    time: Option<String>,
    text: &'a mut String,
}

/// Each text of an answer.
fn words<'a>(of: &'a mut Value, out: &mut Vec<Word<'a>>) {
    match of {
        Value::Array(all) => all.iter_mut().for_each(|v| words(v, out)),
        Value::Object(all) => {
            let of = |name: &str| all.get(name).and_then(Value::as_str).map(str::to_owned);
            let (worker, time) = (of("worker"), of("time"));
            for (key, value) in all.iter_mut() {
                match (WORDS.contains(&key.as_str()), value) {
                    (true, Value::String(text)) => out.push(Word {
                        worker: worker.clone(),
                        time: time.clone(),
                        text,
                    }),
                    (_, value) => words(value, out),
                }
            }
        }
        _ => {}
    }
}

/// Whether the newest line comes first, as in iii cloud's log. The lines say so themselves, unless all are of one moment.
fn newest_first(route: &[String], found: &[Word]) -> bool {
    let mut times = found.iter().filter_map(|word| {
        let time = word.time.as_deref()?;
        chrono::DateTime::parse_from_rfc3339(time).ok()
    });
    match (times.next(), times.next_back()) {
        (Some(first), Some(last)) if first != last => first > last,
        _ => route.last().is_some_and(|part| part == "logs"),
    }
}

/// What is hidden in the words of a log.
struct Veil {
    secrets: Hider,
    /// Not all of it is known: every word is.
    unread: Option<String>,
}

impl Veil {
    fn new(of: &Hidden) -> Self {
        Self {
            secrets: Hider::new(&of.values),
            unread: of.unread.clone(),
        }
    }

    /// `texts` are the oldest first.
    fn hide(&self, texts: Vec<(Option<String>, String)>) -> Vec<String> {
        if self.unread.is_none() {
            return crate::said::hide_all(texts, &self.secrets);
        }
        let all = texts.iter().map(|(_, text)| match text.is_empty() {
            true => String::new(),
            false => HIDDEN.to_string(),
        });
        all.collect()
    }
}

/// How long what is hidden in a follow is good for.
const KNOWN: Duration = Duration::from_secs(5);

/// The events of a follow, without what is hidden in the words of the log.
pub(crate) struct Covered {
    /// None: iii cloud didn't say whose the environment is.
    here: Option<Here>,
    veil: Mutex<Option<(Instant, Veil)>>,
}

impl Covered {
    pub(crate) async fn of(ctx: &Ctx, place: &Place) -> Self {
        Self {
            here: place::here(ctx, place).await.ok(),
            veil: Mutex::new(None),
        }
    }

    /// Why the event has no words left, when it had some.
    pub(crate) fn hide(&self, ctx: &Ctx, event: &mut Value) -> Option<String> {
        let mut found = Vec::new();
        words(event, &mut found);
        // A machine that starts, a stage that ends: no pipe is opened for what has no words.
        if found.is_empty() {
            return None;
        }
        let mut kept = self.veil.lock().unwrap();
        let old = |(at, _): &(Instant, Veil)| at.elapsed() >= KNOWN;
        if kept.as_ref().is_none_or(old) {
            // The person asked for the follow, once.
            let look = match *kept {
                None => Look::to_hide(),
                Some(_) => Look::by_itself(),
            };
            let hidden = match &self.here {
                Some(here) => place::hidden(ctx, here, look),
                None => nobody_knows(),
            };
            *kept = Some((Instant::now(), Veil::new(&hidden)));
        }
        let (_, veil) = kept.as_ref()?;
        let texts = found.iter().map(|w| (w.worker.clone(), w.text.to_string()));
        let told = veil.hide(texts.collect());
        let any = told.iter().any(|text| !text.is_empty());
        for (word, told) in found.into_iter().zip(told) {
            *word.text = told;
        }
        let unread = veil.unread.as_deref().filter(|_| any);
        unread.map(why_live)
    }
}

fn nobody_knows() -> Hidden {
    Hidden {
        values: vec![],
        unread: Some(String::new()),
    }
}

/// An agent looks for words in a log whose words are all left out for it: `Hidden::unread` says why.
pub(crate) fn nothing_to_look_in(unread: &str) -> CloudError {
    let why = match unread.is_empty() {
        true => "The words of this log are left out here.".to_string(),
        false => why(unread),
    };
    let message = format!("{why} So nothing can be looked for in them: ask without a search.");
    CloudError::new("SEARCH_HIDDEN", message)
}

/// The words an agent asks a log for (`q`), taken out of what goes to iii cloud. It would find them in what is hidden
/// too: then how many lines have them, or whether there are more, tells that text one letter at a time.
pub(crate) fn search(route: &[String], query: &mut Option<Value>) -> Res<Option<String>> {
    let Some(Value::Object(query)) = query else {
        return Ok(None);
    };
    let Some(words) = query.remove("q") else {
        return Ok(None);
    };
    if route.last().is_none_or(|part| part != "logs") {
        return Err(CloudError::new(
            "PERSON_ONLY",
            "Only the person's screens have iii cloud count or follow the lines with these words: it looks in what is hidden from you too. Ask without `q`, or look for them with iii-cloud::logs::said and its `search`.",
        ));
    }
    let words = crate::api::plain(words);
    Ok(Some(words).filter(|words| !words.is_empty()))
}

/// Hides in an answer of such a route what `logs::lines` hides, and says in how many of its texts. All of each when a
/// `.env` couldn't be read. None: it has no words. `search`: only the lines that have these words then are left.
pub(crate) async fn page(
    ctx: &Ctx,
    route: &[String],
    body: &mut Value,
    search: Option<&str>,
) -> Res<Option<u32>> {
    let mut found = Vec::new();
    match &mut *body {
        // A stream, as it came.
        Value::String(text) => found.push(Word {
            worker: None,
            time: None,
            text,
        }),
        body => words(body, &mut found),
    }
    if found.is_empty() {
        return Ok(None);
    }
    let after = |name: &str| {
        let at = route.iter().position(|part| part == name)?;
        route.get(at + 1).cloned()
    };
    let place = after("teams").zip(after("environments"));
    let place = place.map(|(team, environment)| Place { team, environment });
    let hidden = match &place {
        Some(place) => {
            let here = place::here(ctx, place).await;
            let here = here.unwrap_or_else(|_| place::here_known(ctx, &place.environment));
            place::hidden(ctx, &here, Look::to_hide())
        }
        None => nobody_knows(),
    };
    if let (Some(_), Some(unread)) = (search, &hidden.unread) {
        return Err(nothing_to_look_in(unread));
    }
    if newest_first(route, &found) {
        found.reverse();
    }
    let texts: Vec<(Option<String>, String)> = found
        .iter()
        .map(|word| (word.worker.clone(), word.text.to_string()))
        .collect();
    // It may be a page of long lines: the engine's other calls go on meanwhile.
    let hide = move || Veil::new(&hidden).hide(texts);
    let told = tokio::task::spawn_blocking(hide).await;
    let told = told.unwrap_or_else(|_| vec![HIDDEN.to_string(); found.len()]);
    let has = |text: &str| search.is_none_or(|words| text.contains(words));
    let mut count = 0;
    for (word, told) in found.into_iter().zip(told) {
        if *word.text != told {
            count += u32::from(has(&told));
            *word.text = told;
        }
    }
    if search.is_some()
        && let Some(lines) = body.get_mut("lines").and_then(Value::as_array_mut)
    {
        lines.retain(|line| line.get("message").and_then(Value::as_str).is_some_and(has));
    }
    Ok(Some(count))
}
