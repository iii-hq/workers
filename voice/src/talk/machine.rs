//! What a talk does next. It has no clock and calls nothing: the driver tells
//! it what happened and when, and takes the events and the effects.

use std::collections::{HashMap, HashSet, VecDeque};

use base64::Engine as _;

use super::mouth::{Mouth, Said};
use super::prompt;
use super::{Bill, Line, LookUp, LookUpStep, Speaker, TalkEvent, TalkOver, TalkState};
use crate::call::Approval;
use crate::call::machine::Message;
use crate::call::sentences::Reader;
use crate::problem::Problem;

/// Seconds without a word of the person after which what they said is whole:
/// until then nothing that acts runs for it ("at 10... no, at 12").
pub const SETTLE_SECS: f64 = 1.0;
/// The same when the microphone heard something since, whose words may still
/// come ("at 10... no," and a breath): a room is never quiet.
const LOUD_SETTLE_SECS: f64 = 2.5;
/// Seconds that the words of a request may come after the request.
const LATE_WORDS_SECS: f64 = 1.5;
/// Seconds after a word of the person in which the next still goes on with it,
/// though the voice has begun: their words are written down a moment after they
/// are said, and the voice begins sooner than that.
const TRAILING_WORDS_SECS: f64 = 1.5;
/// Seconds after which the person's last words are of no new request.
const OLD_WORDS_SECS: f64 = 15.0;
/// Seconds after which words that could not be written are tried again.
const WRITE_AGAIN_SECS: f64 = 2.0;
/// Seconds that the next turn may take to begin, after one that said that the
/// work goes on.
const NEXT_TURN_SECS: f64 = 10.0;
/// Seconds without a word of the voice after which its speech is over.
const SPEECH_OVER_SECS: f64 = 2.0;
/// Seconds of silence of the voice after which it stopped, once told to.
const HUSHED_SECS: f64 = 0.5;
/// Seconds between two looks at what the conversation did meanwhile.
pub const NEWS_SECS: f64 = 20.0;
/// Seconds without a sign of the agent after which its work holds the link open
/// no more: a harness that went away in the middle ends no turn.
const LOST_WORK_SECS: f64 = 300.0;
/// Seconds between two words on what a look-up does.
const PROGRESS_SECS: f64 = 10.0;
/// Seconds without a push.
pub const NO_AUDIO_SECS: f64 = 15.0;
/// How long before its limit the person is told that a talk ends.
pub const NOTICE_SECS: f64 = 300.0;
/// A link that lasted this long may be replaced by another when it breaks; one
/// that didn't ends the talk, or a service that hangs up would be called for
/// ever.
const LASTED_SECS: f64 = 60.0;
/// Characters of an answer told at a time, after its first sentence.
const PIECE_CHARS: usize = 400;
/// Characters of any text told in a talk that goes on. A text of theirs has 500
/// tokens at most, and a token three characters or more in most languages.
const MOST_TOLD: usize = 1_500;

/// `text`, cut between two words where it is longer than they take.
fn fitting(text: &str) -> String {
    let Some((end, _)) = text.char_indices().nth(MOST_TOLD) else {
        return text.to_string();
    };
    let room = text
        .char_indices()
        .nth(MOST_TOLD - 2)
        .map_or(end, |(at, _)| at);
    let kept = &text[..room];
    let kept = kept
        .rfind(char::is_whitespace)
        .map_or(kept, |at| &kept[..at]);
    format!("{} …", kept.trim_end())
}

/// What the driver has to do, in this order.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Give the model that talks a text.
    Tell {
        id: String,
        how: How,
        /// The request of its own that this answers.
        of: Option<String>,
        text: String,
    },
    /// Write words in the side chat.
    Write {
        id: String,
        who: Speaker,
        text: String,
        /// The message they answer.
        answers: Option<String>,
    },
    /// Give words to the side chat's agent.
    Send {
        number: u64,
        text: String,
    },
    /// The person said no more: what send `number` wants may run.
    Settle(u64),
    TakeBack(u64),
    /// Read the whole reply of a turn that ended.
    Fetch(String),
    /// Ask what waits for the person.
    Look,
    /// Ask what the conversation did meanwhile.
    News,
    /// Open another link, in place of the one that broke.
    Link,
    CloseLink,
}

/// How the model takes a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// It says it, in its own words.
    Answer,
    /// It knows it.
    Progress,
    /// It does it.
    Instruct,
}

impl How {
    /// As `router::talk` names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Answer => "answer",
            Self::Progress => "progress",
            Self::Instruct => "instruct",
        }
    }
}

/// The settings of one talk.
#[derive(Debug, Clone, Copy)]
pub struct Rules {
    pub sample_rate: u32,
    /// Seconds nobody speaks and nothing is looked up.
    pub idle_secs: f64,
    pub limit_secs: f64,
    pub usd_per_minute: Option<f64>,
    /// Seconds billed in the talk that this one goes on from.
    pub before_secs: f64,
    /// The talk is in a conversation of the person's own, and not in a side
    /// chat that can take back what was half said: its agent gets words only
    /// once they are whole.
    pub own: bool,
}

/// Why words did not go to the agent.
#[derive(Debug, Clone, PartialEq)]
pub enum NotSent {
    /// Something waits for a tap.
    Waits,
    /// The side chat is gone.
    Gone,
    Failed(Box<Problem>),
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    Whole,
    Failed,
    /// Another turn goes on with what it began.
    GoesOn,
    /// On something that waits for the person: the turn after their tap goes
    /// on with it, whatever this one said before.
    Asks,
}

/// How a link ended.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkEnd {
    /// Seconds the service billed, when it said them.
    pub seconds: Option<f64>,
    /// It said that nothing more comes.
    pub settled: bool,
    /// Its safety filter closed it.
    pub refused: bool,
    pub problem: Option<Box<Problem>>,
}

/// Where words are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Here alone.
    Open,
    /// On their way to the side chat, as a line of the talk.
    Writing,
    Written,
    /// In a message for the agent.
    Sent(u64),
    /// Nowhere: something waited for a tap.
    Dropped,
}

#[derive(Debug)]
struct Stretch {
    who: Speaker,
    id: String,
    text: String,
    place: Place,
    /// Bytes of `text` that the message has.
    sent: usize,
    /// The message that it answers.
    answers: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The words went, and the person may still go on.
    Sent,
    /// They went on: what was sent comes back.
    TakingBack,
    /// It is back, and goes again once they are quiet.
    Again,
    /// They said no more: it runs to its end.
    Settled,
}

/// What a request without a turn waits for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Waits {
    /// The turn its message starts, once those before it have ended.
    ItsTurn,
    /// The turn that goes on with the one that took its message, since when.
    NextTurn(f64),
}

/// Something the agent looks up, from the request to its answer.
#[derive(Debug)]
struct Asked {
    number: u64,
    /// The requests of the model it answers; the last gets the answer.
    of: Vec<String>,
    step: Step,
    /// `None`: its send was not answered, or it `waits`.
    turn: Option<String>,
    waits: Option<Waits>,
    /// What to tell, once the person said no more.
    held: Vec<(How, String)>,
    /// Sentences for the next piece.
    piece: String,
    answered: bool,
    /// The turn that has it now said something.
    said: bool,
    /// The messages of its turn that began.
    messages: Vec<String>,
    progress_at: f64,
    /// Its turn ended.
    ended: Option<TurnEnd>,
}

impl Asked {
    /// Nobody knows yet which turn has it, or goes on with it after a tap: the
    /// one that asked for it is still to be read, and the next may be over by
    /// then.
    fn unanswered(&self) -> bool {
        self.turn.is_none() && self.waits.is_none() || self.ended == Some(TurnEnd::Asks)
    }
}

pub struct Machine {
    talk_id: String,
    session_id: String,
    rules: Rules,
    now: f64,
    seq: u64,
    state: TalkState,
    events: Vec<TalkEvent>,
    effects: Vec<Effect>,

    /// Since when the link is open.
    linked: Option<f64>,
    /// Seconds billed by the links before it.
    billed_before: f64,
    /// Seconds billed by it, as the service said last, and when it did.
    billed: Option<(f64, f64)>,
    settled: bool,
    /// Since when the limit counts.
    limit_from: f64,
    noticed: bool,

    mouth: Mouth,
    /// Until when the voice plays, if it plays as it comes.
    plays_until: f64,
    /// The person pressed "Stop talking": nothing of the voice passes until it
    /// was silent. When it last was not.
    hushed: Option<f64>,

    said: Vec<Stretch>,
    lines: u64,
    last_heard: f64,
    /// What the service wrote between two words of the person: the spaces that
    /// it ends a phrase with, and marks that came after their request left.
    gap: String,
    last_loud: f64,
    last_spoken: f64,
    last_activity: f64,
    last_push: f64,

    /// Requests of the model whose words have not come, and since when.
    wants: Option<(Vec<String>, f64)>,
    asked: VecDeque<Asked>,
    /// Sends that the end came in the middle of: their words come back, or stay
    /// a message.
    leaving: Vec<u64>,
    sends: u64,
    tells: u64,
    /// What there was to tell while no link was open.
    untold: Vec<(How, String)>,
    readers: HashMap<String, Reader>,
    /// Messages that the person stopped the voice in: the screen has the rest.
    cut: HashSet<String>,
    called: HashSet<String>,
    /// Messages of a turn that nobody here knows yet: its send was not
    /// answered.
    strays: Vec<Message>,
    /// Turns that ended before their send was answered.
    early_ends: HashMap<String, TurnEnd>,
    /// The turn that began last.
    began: Option<String>,
    /// The message that the voice tells the answer of.
    answers: Option<String>,

    waiting: Vec<Approval>,
    news_at: f64,
    /// No words are written before this.
    write_at: f64,
    over: Option<TalkOver>,
}

impl Machine {
    pub fn new(talk_id: String, session_id: String, rules: Rules) -> Self {
        Self {
            talk_id,
            session_id,
            rules,
            now: 0.0,
            seq: 0,
            state: TalkState::Connecting,
            events: Vec::new(),
            effects: vec![Effect::Look],
            linked: None,
            billed_before: rules.before_secs,
            billed: None,
            settled: false,
            limit_from: 0.0,
            noticed: false,
            mouth: Mouth::new(rules.sample_rate),
            plays_until: 0.0,
            hushed: None,
            said: Vec::new(),
            lines: 0,
            last_heard: f64::NEG_INFINITY,
            gap: String::new(),
            last_loud: f64::NEG_INFINITY,
            last_spoken: f64::NEG_INFINITY,
            last_activity: 0.0,
            last_push: 0.0,
            wants: None,
            asked: VecDeque::new(),
            leaving: Vec::new(),
            sends: 0,
            tells: 0,
            untold: Vec::new(),
            readers: HashMap::new(),
            cut: HashSet::new(),
            called: HashSet::new(),
            strays: Vec::new(),
            early_ends: HashMap::new(),
            began: None,
            answers: None,
            waiting: Vec::new(),
            news_at: 0.0,
            write_at: 0.0,
            over: None,
        }
    }

    pub fn state(&self) -> TalkState {
        self.state
    }

    pub fn over(&self) -> Option<TalkOver> {
        self.over
    }

    pub fn is_own(&self) -> bool {
        self.rules.own
    }

    pub fn talk_id(&self) -> &str {
        &self.talk_id
    }

    fn words(&self) -> &'static prompt::Words {
        match self.rules.own {
            true => &prompt::OWN,
            false => &prompt::SIDE_CHAT,
        }
    }

    /// The message of a send: `e_idem_<key>`, as the harness names it, and its
    /// key is the talk and the number.
    fn entry(&self, number: u64) -> String {
        format!("e_idem_{}-{number}", self.talk_id)
    }

    /// The events and the effects of what was told since, the state after it in
    /// each event.
    pub fn take(&mut self) -> (Vec<TalkEvent>, Vec<Effect>) {
        let state = self.stands();
        if self.events.is_empty() && state != self.state {
            self.events.push(TalkEvent::default());
        }
        self.state = state;
        let mut events = std::mem::take(&mut self.events);
        for event in &mut events {
            self.seq += 1;
            event.talk_id.clone_from(&self.talk_id);
            event.session_id.clone_from(&self.session_id);
            event.seq = self.seq;
            event.state = state;
        }
        (events, std::mem::take(&mut self.effects))
    }

    fn stands(&self) -> TalkState {
        if self.over.is_some() {
            TalkState::Ended
        } else if self.linked.is_none() {
            TalkState::Connecting
        } else if !self.waiting.is_empty() {
            TalkState::NeedsTap
        } else if self.plays_until > self.now {
            TalkState::Speaking
        } else if self.asked.is_empty() && self.wants.is_none() {
            TalkState::Listening
        } else {
            TalkState::LookingUp
        }
    }

    /// Time went by.
    pub fn at(&mut self, now: f64) {
        self.now = self.now.max(now);
    }

    // -- the link ----------------------------------------------------------

    pub fn linked(&mut self) {
        self.linked = Some(self.now);
        self.settled = false;
        self.active();
        for (how, text) in std::mem::take(&mut self.untold) {
            self.tell(how, None, &text);
        }
    }

    /// What was said in it, oldest first, without what reached nobody.
    pub fn tail(&self) -> Vec<(Speaker, String)> {
        let said = self.said.iter().filter(|it| it.place != Place::Dropped);
        said.map(|it| (it.who, it.text.trim().to_string()))
            .filter(|(_, text)| !text.is_empty())
            .collect()
    }

    pub fn link_ended(&mut self, end: LinkEnd) {
        let Some(since) = self.linked.take() else {
            // It never opened: the talk ends with why.
            if self.over.is_none() {
                self.finish(TalkOver::Lost, end.problem);
            }
            return;
        };
        let last = self.billed.map(|(seconds, _)| seconds);
        self.billed_before += end.seconds.or(last).unwrap_or(self.now - since);
        self.billed = None;
        self.settled = end.settled;
        self.hush_sound();
        if self.over.is_some() {
            let bill = Some(self.bill());
            self.events.push(TalkEvent {
                bill,
                ..TalkEvent::default()
            });
            return;
        }
        if end.refused {
            return self.finish(TalkOver::Refused, end.problem);
        }
        if self.now - since < LASTED_SECS {
            return self.finish(TalkOver::Lost, end.problem);
        }
        // Another one knows none of the requests of this one.
        for asked in &mut self.asked {
            asked.of.clear();
        }
        self.effects.push(Effect::Link);
    }

    /// The service's own count of the open link.
    pub fn used(&mut self, seconds: f64) {
        self.billed = Some((seconds, self.now));
        let bill = Some(self.bill());
        self.events.push(TalkEvent {
            bill,
            ..TalkEvent::default()
        });
    }

    pub fn bill(&self) -> Bill {
        let open = match (self.linked, self.billed) {
            // It goes on since the service said so.
            (Some(_), Some((seconds, at))) => seconds + (self.now - at),
            (Some(since), None) => self.now - since,
            (None, _) => 0.0,
        };
        let seconds = self.billed_before + open;
        let cents = |usd: f64| (usd * 10_000.0).round() / 10_000.0;
        Bill {
            seconds: (seconds * 10.0).round() / 10.0,
            usd: self.rules.usd_per_minute.map(|a| cents(a * seconds / 60.0)),
            settled: self.over.is_some() && self.linked.is_none() && self.settled,
        }
    }

    /// Something of the service failed and the talk goes on.
    pub fn troubled(&mut self, problem: Problem) {
        self.events.push(TalkEvent {
            problem: Some(problem),
            ..TalkEvent::default()
        });
    }

    // -- the sound ---------------------------------------------------------

    /// A chunk of the microphone came. `loud`: somebody is heard in it.
    pub fn pushed(&mut self, loud: bool, more: bool) {
        self.last_push = self.now;
        if loud {
            self.last_loud = self.now;
        }
        // A tap on what `noticed` shows: a push that always asks for more moves
        // no limit, and one tap is one more.
        if more && self.noticed {
            self.limit_from = self.now;
            self.noticed = false;
            self.active();
        }
    }

    /// The voice, as it came.
    pub fn sound(&mut self, pcm: Vec<u8>) {
        let sound = self.give(pcm);
        if !sound.is_empty() {
            self.events.push(TalkEvent {
                sound_base64: Some(base64::engine::general_purpose::STANDARD.encode(sound)),
                ..TalkEvent::default()
            });
        }
    }

    /// What the app gets of it.
    fn give(&mut self, pcm: Vec<u8>) -> Vec<u8> {
        let Said { sound, secs, voice } = self.mouth.say(pcm);
        if let Some(last) = &mut self.hushed {
            if voice && self.now - *last < HUSHED_SECS {
                *last = self.now;
                return Vec::new();
            }
            if !voice {
                return Vec::new();
            }
            self.hushed = None;
        }
        if self.over.is_some() || sound.is_empty() {
            return Vec::new();
        }
        self.plays_until = self.plays_until.max(self.now) + secs;
        if voice {
            self.active();
        }
        sound
    }

    fn hush_sound(&mut self) {
        self.plays_until = self.now;
        self.mouth = Mouth::new(self.rules.sample_rate);
    }

    /// "Stop talking". The app has emptied its queue already. An answer that is
    /// being told ends here, however much of it is still to be written; what
    /// the agent says after it is told. Answers the last event with sound that
    /// may still be on its way to it.
    pub fn hush(&mut self) -> u64 {
        if self.over.is_some() || self.linked.is_none() {
            return self.seq;
        }
        self.hush_sound();
        self.hushed = Some(self.now);
        let told = |asked: &&mut Asked| asked.answered && asked.step == Step::Settled;
        for asked in self.asked.iter_mut().filter(told) {
            asked.piece.clear();
            self.cut.extend(asked.messages.iter().cloned());
        }
        self.active();
        self.tell(How::Instruct, None, prompt::HUSH);
        self.seq
    }

    // -- the words ---------------------------------------------------------

    fn active(&mut self) {
        self.last_activity = self.now;
    }

    fn stretch(&mut self, who: Speaker, place: Place) -> usize {
        self.lines += 1;
        self.said.push(Stretch {
            who,
            id: format!("{}-w{}", self.talk_id, self.lines),
            text: String::new(),
            place,
            sent: 0,
            answers: None,
        });
        self.said.len() - 1
    }

    fn line(&mut self, index: usize) {
        let said = &self.said[index];
        let line = Line {
            who: said.who,
            id: said.id.clone(),
            text: said.text.trim().to_string(),
            not_delivered: said.place == Place::Dropped,
        };
        self.events.push(TalkEvent {
            line: Some(line),
            ..TalkEvent::default()
        });
    }

    /// The person says this, next.
    pub fn heard(&mut self, text: &str) {
        if self.over.is_some() || text.is_empty() {
            return;
        }
        let trails = self.now - self.last_heard < TRAILING_WORDS_SECS;
        let word = text.contains(char::is_alphanumeric);
        if word || trails {
            self.last_heard = self.now;
        }
        // Said over what waits for a tap: nobody gets it, whatever it is.
        let waits = !self.waiting.is_empty();
        let person = |said: &Stretch| said.who == Speaker::Person;
        let last = self.said.iter().rposition(person);
        let last = last.filter(|&at| trails || at + 1 == self.said.len());
        // A space or a full stop is nobody speaking: it holds no link open,
        // changes no request, and stands in no line of its own.
        if !word {
            self.gap.push_str(text);
            let marks = !text.trim().is_empty() && trails && !waits;
            if let Some(at) = last.filter(|&at| marks && self.said[at].place == Place::Open) {
                let marks = std::mem::take(&mut self.gap);
                self.said[at].text.push_str(marks.trim_start());
                self.line(at);
            }
            return;
        }
        self.active();
        let (goes_on, new) = match (last.map(|at| self.said[at].place), waits) {
            (Some(Place::Dropped), true) | (Some(Place::Open), false) => (true, Place::Open),
            (Some(Place::Sent(number)), false) if self.goes_on(number) => (true, Place::Open),
            (_, true) => (false, Place::Dropped),
            // A pause of the voice in between, and the same request.
            (_, false) => match self.unsettled() {
                Some(number) => (false, Place::Sent(number)),
                None => (false, Place::Open),
            },
        };
        let index = match last.filter(|_| goes_on) {
            Some(at) => at,
            None => self.stretch(Speaker::Person, new),
        };
        let gap = std::mem::take(&mut self.gap);
        if goes_on {
            // What follows brings a space of its own, or needs none ("?").
            let own = text.starts_with(char::is_alphanumeric);
            let gap = if own { &gap } else { gap.trim_end() };
            self.said[index].text.push_str(gap);
        }
        self.said[index].text.push_str(text);
        self.line(index);
        if let Some(asked) = self.asked.back_mut()
            && asked.step == Step::Sent
            && !waits
        {
            asked.step = Step::TakingBack;
            let number = asked.number;
            self.effects.push(Effect::TakeBack(number));
        }
    }

    /// The request whose words may still change.
    fn unsettled(&self) -> Option<u64> {
        let asked = self.asked.back()?;
        (asked.step != Step::Settled).then_some(asked.number)
    }

    fn goes_on(&self, number: u64) -> bool {
        self.unsettled() == Some(number)
    }

    /// The voice says this, next.
    pub fn spoken(&mut self, text: &str) {
        if self.over.is_some() || self.hushed.is_some() || text.is_empty() {
            return;
        }
        let open = |said: &&Stretch| said.who == Speaker::Voice && said.place == Place::Open;
        let index = match self.said.last().filter(open) {
            Some(_) => self.said.len() - 1,
            None if text.trim().is_empty() => return,
            None => self.stretch(Speaker::Voice, Place::Open),
        };
        let answers = self.answers.take();
        let said = &mut self.said[index];
        said.answers = answers.or(said.answers.take());
        said.text.push_str(text);
        self.last_spoken = self.now;
        self.active();
        self.line(index);
    }

    /// The model hands a request over. What it is about is in what the person
    /// just said.
    pub fn asks(&mut self, id: String) {
        if self.over.is_some() {
            return;
        }
        self.active();
        if !self.waiting.is_empty() {
            return self.tell(How::Answer, Some(id), prompt::STILL_WAITS);
        }
        if let Some(asked) = self.asked.back_mut().filter(|a| a.step != Step::Settled) {
            // The same one, changed while it was said.
            asked.of.push(id);
            return;
        }
        match &mut self.wants {
            Some((ids, _)) => ids.push(id),
            None => self.wants = Some((vec![id], self.now)),
        }
        // Already said, most times: they come before the request.
        if let Some(words) = self.request()
            && (!self.rules.own || self.quiet())
        {
            self.ask(words);
        }
    }

    /// The person's last words, if no message has them. The voice may have said
    /// "let me see" after them.
    fn request(&self) -> Option<std::ops::Range<usize>> {
        let ours = |said: &Stretch| {
            said.who == Speaker::Person
                && matches!(said.place, Place::Open | Place::Writing | Place::Written)
        };
        if self.now - self.last_heard > OLD_WORDS_SECS {
            return None;
        }
        let end = self.said.iter().rposition(|s| s.who == Speaker::Person)? + 1;
        let start = self.said[..end].iter().rposition(|said| !ours(said));
        let start = start.map_or(0, |before| before + 1);
        (start < end).then_some(start..end)
    }

    /// Give the words of a request to the side chat's agent.
    fn ask(&mut self, words: std::ops::Range<usize>) {
        let Some((of, _)) = self.wants.take() else {
            return;
        };
        // What was said before them is there first.
        self.write_until(words.start);
        self.asked.push_back(Asked {
            number: 0,
            of,
            step: Step::Sent,
            turn: None,
            waits: None,
            held: Vec::new(),
            piece: String::new(),
            answered: false,
            said: false,
            messages: Vec::new(),
            progress_at: self.now,
            ended: None,
        });
        self.send(words.collect());
    }

    /// Send, or send again, the words of the last request.
    fn send(&mut self, words: Vec<usize>) {
        self.sends += 1;
        let number = self.sends;
        let mut text = String::new();
        for &index in &words {
            let said = &mut self.said[index];
            said.place = Place::Sent(number);
            said.sent = said.text.len();
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(said.text.trim());
        }
        let asked = self.asked.back_mut().expect("one was asked");
        asked.number = number;
        asked.step = match self.rules.own {
            true => Step::Settled,
            false => Step::Sent,
        };
        self.effects.push(Effect::Send { number, text });
        self.looks_up(number, LookUpStep::Started);
    }

    fn words_of(&self, number: u64) -> Vec<usize> {
        (0..self.said.len())
            .filter(|&index| self.said[index].place == Place::Sent(number))
            .collect()
    }

    fn looks_up(&mut self, number: u64, step: LookUpStep) {
        let words = self.words_of(number);
        let look_up = LookUp {
            step,
            entry_id: self.entry(number),
            words: words.iter().map(|&i| self.said[i].id.clone()).collect(),
        };
        self.events.push(TalkEvent {
            look_up: Some(look_up),
            ..TalkEvent::default()
        });
    }

    /// Whether what send `number` began was undone.
    pub fn took_back(&mut self, number: u64, taken: bool) {
        if self.over.is_some() {
            // Half a phrase, and the talk is over: words of it, or the message
            // that it became after all.
            self.leaving.retain(|it| *it != number);
            if taken {
                self.move_words(number, Place::Open);
            } else {
                self.part_rest(number);
                self.move_words(number, Place::Written);
            }
            return;
        }
        let Some(at) = self.asked.iter().position(|asked| asked.number == number) else {
            return;
        };
        if self.asked[at].step != Step::TakingBack {
            return;
        }
        if taken {
            let asked = &mut self.asked[at];
            asked.step = Step::Again;
            asked.held.clear();
            asked.piece.clear();
            asked.ended = None;
            asked.turn = None;
            self.looks_up(number, LookUpStep::TakenBack);
            return;
        }
        // Too late for it: what came after is another request, if the model
        // makes one of it.
        self.part_rest(number);
        let of = &mut self.asked[at].of;
        let again = (of.len() > 1).then(|| of.split_off(1));
        self.settle(at);
        if let Some(of) = again {
            self.wants = Some((of, self.now));
        }
    }

    /// What was said after a message left is no part of it.
    fn part_rest(&mut self, number: u64) {
        for index in self.words_of(number) {
            let said = &mut self.said[index];
            let rest = said.text.split_off(said.sent);
            if said.sent == 0 {
                said.text = rest;
                said.place = Place::Open;
            } else if !rest.trim().is_empty() {
                self.line(index);
                let new = self.stretch(Speaker::Person, Place::Open);
                self.said[new].text = rest;
                self.line(new);
            }
        }
    }

    fn move_words(&mut self, number: u64, place: Place) {
        for index in self.words_of(number) {
            self.said[index].place = place;
        }
    }

    /// The person said no more: what was held is told.
    fn settle(&mut self, at: usize) {
        self.asked[at].step = Step::Settled;
        let of = self.asked[at].of.last().cloned();
        for (how, text) in std::mem::take(&mut self.asked[at].held) {
            self.tell(how, of.clone(), &text);
        }
        if self.asked[at].ended.is_some() {
            self.answered(at);
        }
    }

    // -- the agent ---------------------------------------------------------

    pub fn sent(&mut self, number: u64, result: Result<String, NotSent>) {
        let Some(at) = self.asked.iter().position(|asked| asked.number == number) else {
            return;
        };
        match result {
            Ok(turn) => self.has_turn(at, turn),
            Err(NotSent::Gone) => self.end(TalkOver::ChatGone),
            Err(NotSent::Waits) => self.held_back(at),
            Err(NotSent::Failed(problem)) => {
                let of = self.asked[at].of.last().cloned();
                self.looks_up(number, LookUpStep::Failed);
                self.asked.remove(at);
                self.move_words(number, Place::Open);
                self.tell(How::Answer, of, self.words().failed);
                self.troubled(*problem);
            }
        }
    }

    fn has_turn(&mut self, at: usize, turn: String) {
        // What it wrote before anybody knew that it is ours.
        let (ours, strays) = std::mem::take(&mut self.strays)
            .into_iter()
            .partition(|message| message.turn_id.as_ref() == Some(&turn));
        self.strays = strays;
        self.asked[at].turn = Some(turn.clone());
        self.asked[at].waits = None;
        self.messages(ours);
        if let Some(end) = self.early_ends.remove(&turn) {
            self.turn_ended(&turn, end);
        }
    }

    /// The message of send `number` waits behind other work, for a turn of its
    /// own.
    pub fn queued(&mut self, number: u64) {
        let ours = |asked: &&mut Asked| asked.number == number && asked.turn.is_none();
        if let Some(asked) = self.asked.iter_mut().find(ours) {
            asked.waits = Some(Waits::ItsTurn);
        }
    }

    /// A turn began, with the message `entry` where its harness says it.
    pub fn turn_began(&mut self, turn: &str, entry: Option<&str>) {
        self.began = Some(turn.to_string());
        for at in 0..self.asked.len() {
            let asked = &self.asked[at];
            let own = entry.is_some_and(|entry| self.entry(asked.number) == entry);
            let next = matches!(asked.waits, Some(Waits::NextTurn(_)));
            if asked.turn.is_none() && (own || next) {
                self.has_turn(at, turn.to_string());
            }
        }
    }

    /// The harness gave a message back: something began to wait for a tap before
    /// the agent read it.
    pub fn returned(&mut self, entry: &str) {
        let ours = |asked: &Asked| self.entry(asked.number) == entry;
        if let Some(at) = self.asked.iter().position(ours) {
            self.held_back(at);
        }
    }

    /// Words that met something that waits for a tap reach nobody.
    fn held_back(&mut self, at: usize) {
        let number = self.asked[at].number;
        let of = self.asked[at].of.last().cloned();
        let words = self.words_of(number);
        self.looks_up(number, LookUpStep::TakenBack);
        self.asked.remove(at);
        for index in words {
            self.said[index].place = Place::Dropped;
            self.line(index);
        }
        self.tell(How::Answer, of, prompt::STILL_WAITS);
        self.effects.push(Effect::Look);
    }

    /// What the agent writes.
    pub fn messages(&mut self, messages: Vec<Message>) {
        for message in messages {
            let turn = message.turn_id.as_ref();
            let ours = |asked: &Asked| turn.is_some() && asked.turn.as_ref() == turn;
            match self.asked.iter().rposition(ours) {
                Some(at) => self.message(at, message),
                None if self.asked.iter().any(Asked::unanswered) => {
                    self.strays.retain(|it| it.entry_id != message.entry_id);
                    self.strays.push(message);
                }
                // Typed in the side chat: its answer is on the screen.
                None => {}
            }
        }
    }

    fn message(&mut self, at: usize, message: Message) {
        self.active();
        let id = &message.entry_id;
        let reader = self.readers.entry(id.clone()).or_default();
        let mut sentences = reader.read(&message.text, message.complete);
        if self.cut.contains(id) {
            sentences.clear();
        } else if !self.asked[at].messages.contains(id) {
            self.asked[at].messages.push(id.clone());
        }
        for sentence in sentences {
            let asked = &mut self.asked[at];
            if !asked.piece.is_empty() {
                asked.piece.push(' ');
            }
            asked.piece.push_str(&sentence.text);
            // The first as soon as it is there: somebody waits.
            if !asked.said || asked.piece.chars().count() >= PIECE_CHARS {
                self.piece(at);
            }
        }
        if message.complete {
            self.piece(at);
        }
        let mut news = None;
        for (call_id, function_id) in message.calls {
            if self.called.insert(call_id) {
                news = Some(function_id);
            }
        }
        if let Some(function_id) = news
            && self.now - self.asked[at].progress_at >= PROGRESS_SECS
        {
            self.asked[at].progress_at = self.now;
            let doing = match self.rules.own {
                true => prompt::doing_own(&function_id),
                false => prompt::doing(&function_id),
            };
            self.tell_for(at, How::Progress, doing.to_string());
        }
    }

    fn piece(&mut self, at: usize) {
        let piece = std::mem::take(&mut self.asked[at].piece);
        if !piece.is_empty() {
            self.asked[at].answered = true;
            self.asked[at].said = true;
            self.answers = Some(self.entry(self.asked[at].number));
            self.tell_for(at, How::Answer, piece);
        }
    }

    pub fn turn_ended(&mut self, turn: &str, end: TurnEnd) {
        if !self.asked.iter().any(|a| a.turn.as_deref() == Some(turn)) {
            if self.asked.iter().any(Asked::unanswered) {
                self.early_ends.insert(turn.to_string(), end);
            } else if end != TurnEnd::Failed {
                // Typed on the screen meanwhile.
                self.effects.push(Effect::Fetch(turn.to_string()));
            }
            return;
        }
        for asked in &mut self.asked {
            if asked.turn.as_deref() == Some(turn) {
                asked.ended = Some(end);
            }
        }
        // An event of it may still be on its way, or lost.
        self.effects.push(Effect::Fetch(turn.to_string()));
    }

    /// The whole reply of a turn that ended.
    pub fn fetched(&mut self, turn: &str, messages: Vec<Message>) {
        let ours = |asked: &Asked| asked.turn.as_deref() == Some(turn);
        if !self.asked.iter().any(ours) {
            let answer = messages.iter().rev().find(|m| !m.text.trim().is_empty());
            if let Some(answer) = answer {
                let answer: String = answer.text.chars().take(600).collect();
                self.tell(
                    How::Progress,
                    None,
                    &format!("{} {answer}", self.words().typed),
                );
            }
            return;
        }
        self.messages(messages);
        while let Some(at) = self
            .asked
            .iter()
            .position(|a| ours(a) && a.step == Step::Settled)
        {
            self.answered(at);
        }
    }

    /// A look-up that ended leaves the list.
    fn answered(&mut self, at: usize) {
        let asked = &self.asked[at];
        let goes_on = match asked.ended {
            Some(TurnEnd::GoesOn) => !asked.said,
            Some(TurnEnd::Asks) => true,
            _ => false,
        };
        if goes_on {
            return self.goes_on_with(at);
        }
        let failed = asked.ended == Some(TurnEnd::Failed);
        // A message that joined the turn may have got the answer to both.
        let turn = asked.turn.as_ref();
        let joined = |it: &Asked| turn.is_some() && it.turn.as_ref() == turn && it.answered;
        let answered = asked.answered || self.asked.iter().any(joined);
        if failed {
            self.tell_for(at, How::Answer, self.words().failed.to_string());
        } else if !answered {
            self.tell_for(at, How::Answer, self.words().nothing_found.to_string());
        }
        let number = self.asked[at].number;
        self.looks_up(
            number,
            match failed {
                true => LookUpStep::Failed,
                false => LookUpStep::Answered,
            },
        );
        self.asked.remove(at);
        self.active();
    }

    /// The turn that took a message ended before it read it, or waits for work
    /// of its own or for the person: the next one has the answer. It may have
    /// begun already.
    fn goes_on_with(&mut self, at: usize) {
        let asked = &mut self.asked[at];
        let ended = asked.turn.take();
        asked.ended = None;
        asked.said = false;
        asked.waits = Some(Waits::NextTurn(self.now));
        if let Some(next) = self.began.clone().filter(|_| self.began != ended) {
            self.has_turn(at, next);
        }
    }

    /// Tell what belongs to a look-up; what its words may still change waits.
    fn tell_for(&mut self, at: usize, how: How, text: String) {
        let asked = &mut self.asked[at];
        if asked.step != Step::Settled {
            asked.held.push((how, text));
            return;
        }
        let of = asked.of.last().cloned();
        self.tell(how, of, &text);
    }

    fn tell(&mut self, how: How, of: Option<String>, text: &str) {
        if self.over.is_some() {
            return;
        }
        if self.linked.is_none() {
            self.untold.push((how, text.to_string()));
            return;
        }
        self.tells += 1;
        self.effects.push(Effect::Tell {
            id: format!("t{}", self.tells),
            how,
            of,
            text: fitting(text),
        });
    }

    /// What waits for the person.
    pub fn waiting(&mut self, waiting: Vec<Approval>) {
        if self.over.is_some() || waiting == self.waiting {
            return;
        }
        let waited = !std::mem::replace(&mut self.waiting, waiting).is_empty();
        let approval = self.waiting.first().cloned();
        let more = self.waiting.len().saturating_sub(1);
        self.events.push(TalkEvent {
            approval,
            more_approvals: (more > 0).then_some(more),
            ..TalkEvent::default()
        });
        match (waited, self.waiting.is_empty()) {
            (false, false) => {
                let of = self.asked.back().and_then(|asked| asked.of.last().cloned());
                self.wants = None;
                self.active();
                self.tell(How::Answer, of, prompt::WAITS_FOR_TAP);
            }
            (true, true) => {
                self.active();
                self.tell(How::Progress, None, prompt::TAPPED);
            }
            _ => {}
        }
    }

    /// What the conversation did meanwhile.
    pub fn news(&mut self, text: &str) {
        self.tell(How::Progress, None, text);
    }

    // -- the side chat's own record -----------------------------------------

    /// Words were written in the side chat, or could not be now: a turn runs.
    pub fn wrote(&mut self, id: &str, written: bool) {
        if let Some(said) = self.said.iter_mut().find(|said| said.id == id)
            && said.place == Place::Writing
        {
            said.place = match written {
                true => Place::Written,
                false => Place::Open,
            };
            if !written {
                self.write_at = self.now + WRITE_AGAIN_SECS;
            }
        }
    }

    /// Write what is open of the first `end` stretches.
    fn write_until(&mut self, end: usize) {
        for said in &mut self.said[..end] {
            if said.place == Place::Open && !said.text.trim().is_empty() {
                said.place = Place::Writing;
                self.effects.push(Effect::Write {
                    id: said.id.clone(),
                    who: said.who,
                    text: said.text.trim().to_string(),
                    answers: said.answers.clone(),
                });
            }
        }
    }

    /// After the end: whether words are still only here.
    pub fn owes(&self) -> bool {
        let here = |said: &Stretch| {
            matches!(said.place, Place::Open | Place::Writing) && !said.text.trim().is_empty()
        };
        // One that was deleted takes no words, and must not come back for them.
        let gone = self.over == Some(TalkOver::ChatGone);
        !gone && (!self.leaving.is_empty() || self.said.iter().any(here))
    }

    /// After the end: write what is left.
    pub fn write_rest(&mut self) {
        if self.owes() {
            self.write_until(self.said.len());
        }
    }

    // -- time --------------------------------------------------------------

    /// Call it a few times a second.
    pub fn tick(&mut self) {
        if self.over.is_some() {
            return;
        }
        if self.now - self.last_push >= NO_AUDIO_SECS {
            return self.end(TalkOver::AppGone);
        }
        let Some(_) = self.linked else { return };
        self.look_ups();
        self.record();
        if !self.rules.own && self.now - self.news_at >= NEWS_SECS {
            self.news_at = self.now;
            self.effects.push(Effect::News);
        }
        let left = self.limit_from + self.rules.limit_secs - self.now;
        if left <= 0.0 {
            return self.end(TalkOver::TimeLimit);
        }
        if left <= NOTICE_SECS.min(self.rules.limit_secs / 2.0) && !self.noticed {
            self.noticed = true;
            self.events.push(TalkEvent {
                ends_in_secs: Some(left.round() as u32),
                ..TalkEvent::default()
            });
        }
        // What waits, for a tap or behind other work, holds no link open: it is
        // there without it.
        let works = self.asked.iter().any(|a| a.waits.is_none()) && self.waiting.is_empty();
        let silent = self.now - self.last_activity.max(self.plays_until);
        if silent >= self.rules.idle_secs && (!works || silent >= LOST_WORK_SECS) {
            self.end(TalkOver::Idle);
        }
    }

    fn quiet(&self) -> bool {
        let heard = self.now - self.last_heard;
        let loud = self.last_loud > self.last_heard;
        heard >= if loud { LOUD_SETTLE_SECS } else { SETTLE_SECS }
    }

    fn look_ups(&mut self) {
        if let Some((_, since)) = self.wants {
            let late = self.now - since >= LATE_WORDS_SECS;
            match self.request() {
                // They come in pieces.
                Some(words) if self.quiet() || late && !self.rules.own => self.ask(words),
                None if late => {
                    let (of, _) = self.wants.take().expect("just seen");
                    self.tell(
                        How::Instruct,
                        of.last().cloned(),
                        self.words().nothing_asked,
                    );
                }
                _ => {}
            }
        }
        if !self.waiting.is_empty() {
            // The next turn begins with the tap, and has its time from there.
            for asked in &mut self.asked {
                if let Some(Waits::NextTurn(since)) = &mut asked.waits {
                    *since = self.now;
                }
            }
        }
        let late = |asked: &Asked| matches!(asked.waits, Some(Waits::NextTurn(since)) if self.now - since >= NEXT_TURN_SECS);
        if let Some(at) = self.asked.iter().position(late) {
            self.answered(at);
        }
        if !self.quiet() {
            return;
        }
        let Some(asked) = self.asked.back() else {
            return;
        };
        let (at, number) = (self.asked.len() - 1, asked.number);
        match asked.step {
            Step::Sent => {
                self.effects.push(Effect::Settle(number));
                self.settle(at);
            }
            Step::Again => {
                let words = self.words_of(number);
                self.send(words);
            }
            Step::TakingBack | Step::Settled => {}
        }
    }

    /// Exchanges that are over go to the side chat. The person's last words
    /// wait: the model may still make a request of them.
    fn record(&mut self) {
        let speech_over = self.now - self.last_spoken >= SPEECH_OVER_SECS;
        let free = self.asked.is_empty() && self.wants.is_none();
        let early = self.now < self.write_at;
        if !free || early || !speech_over || self.plays_until > self.now {
            return;
        }
        let spoken = |said: &Stretch| said.who == Speaker::Voice;
        if let Some(last) = self.said.iter().rposition(spoken) {
            self.write_until(last + 1);
        }
    }

    // -- the end -----------------------------------------------------------

    pub fn end(&mut self, reason: TalkOver) {
        self.finish(reason, None);
    }

    fn finish(&mut self, reason: TalkOver, problem: Option<Box<Problem>>) {
        if self.over.is_some() {
            return;
        }
        // Half a phrase starts nothing.
        for at in 0..self.asked.len() {
            let number = self.asked[at].number;
            match self.asked[at].step {
                Step::Settled => {}
                Step::TakingBack => self.leaving.push(number),
                Step::Sent => {
                    self.leaving.push(number);
                    self.effects.push(Effect::TakeBack(number));
                }
                Step::Again => self.move_words(number, Place::Open),
            }
        }
        self.asked.retain(|asked| asked.step == Step::Settled);
        self.wants = None;
        self.hush_sound();
        self.over = Some(reason);
        if self.linked.is_some() {
            self.effects.push(Effect::CloseLink);
        }
        let bill = Some(self.bill());
        self.events.push(TalkEvent {
            reason: Some(reason),
            bill,
            problem: problem.map(|problem| *problem),
            ..TalkEvent::default()
        });
    }
}

#[cfg(test)]
mod tests;
