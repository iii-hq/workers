//! What a call does next. It has no clock and calls nothing: the driver
//! tells it what happened and when, and takes the events and the effects.

use std::collections::{HashMap, HashSet, VecDeque};

use super::sentences::{Reader, Sentence, heard_part};
use super::{
    Approval, CallEvent, CallState, CallTurn, EndReason, NotSent, Playing, SaidSentence, ToolUse,
    Who, Words,
};

/// Seconds nobody speaks and the agent has nothing to do.
pub const SILENCE_SECS: f64 = 120.0;
/// The same while something waits for the person: who reads what the agent
/// wants to do is there, only quiet.
pub const WAITING_SILENCE_SECS: f64 = 300.0;
/// Seconds without a push.
pub const NO_AUDIO_SECS: f64 = 15.0;
/// The longest a call may take: a television beside a forgotten phone would
/// keep talking to the agent for ever.
pub const LONGEST_SECS: f64 = 3600.0;
/// Seconds of speech made ahead of the speaker. More would be paid for and
/// thrown away when the person cuts in.
const AHEAD_SECS: f64 = 8.0;
/// Seconds a sentence of the person may take to be written.
const UNWRITTEN_SECS: f64 = 35.0;
/// Seconds after which a turn nobody hears of is asked about.
const CHECK_SECS: f64 = 10.0;
/// Reading speed for a sound that does not say how long it is.
const CHARS_A_SEC: f64 = 15.0;
/// A report this close to the end of a sentence that ended is only late.
const TAIL_SECS: f64 = 0.3;
/// Most of the heard text a cut tells the agent, in characters: the end of
/// it says where.
const HEARD_CHARS: usize = 400;

/// What the driver has to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Send the person's words to the side chat, after the effects before it.
    Send {
        number: u64,
        text: String,
        /// How far the agent was heard before it was cut.
        heard: Option<String>,
    },
    /// Stop a turn, and only then go on with the next `Send`.
    StopTurn(String),
    /// Stop the turn that takes `Send` number so, once it is known.
    StopSend(u64),
    /// Make the sound of a sentence.
    Speak { index: u64, text: String },
    /// Read the whole reply of a turn that ended.
    Fetch(String),
    /// Ask what runs and what waits.
    Check,
}

/// An assistant message as it stands.
#[derive(Debug, Clone, Default)]
pub struct Message {
    pub entry_id: String,
    pub turn_id: Option<String>,
    pub text: String,
    /// Nothing more will be added to it.
    pub complete: bool,
    /// The functions it calls: call id and function id.
    pub calls: Vec<(String, String)>,
    /// It was appended just now, or is being written.
    pub fresh: bool,
}

/// The sound of a sentence.
#[derive(Debug, Clone, Default)]
pub struct Sound {
    pub mime: Option<String>,
    pub audio_base64: Option<String>,
    pub duration_secs: Option<f64>,
}

/// A sentence the speaker has, on the call's clock.
struct Delivered {
    index: u64,
    entry_id: String,
    /// Said by the call itself: it is in no message.
    own: bool,
    text: String,
    starts: f64,
    secs: f64,
    /// How much of it was heard, once it was thrown away.
    dropped: Option<f64>,
}

impl Delivered {
    fn ends(&self) -> f64 {
        self.starts + self.secs
    }

    fn heard_secs(&self, now: f64) -> f64 {
        self.dropped
            .unwrap_or_else(|| (now - self.starts).clamp(0.0, self.secs))
    }

    fn heard(&self, now: f64) -> &str {
        heard_part(&self.text, self.heard_secs(now) / self.secs.max(0.001))
    }
}

struct Queued {
    entry_id: String,
    own: bool,
    sentence: Sentence,
}

struct Making {
    index: u64,
    entry_id: String,
    own: bool,
    sentence: Sentence,
}

struct Tool {
    call_id: String,
    function_id: String,
    turn: usize,
}

pub struct Machine {
    call_id: String,
    session_id: String,
    now: f64,
    seq: u64,
    state: CallState,
    events: Vec<CallEvent>,
    effects: Vec<Effect>,

    /// The person is audible right now.
    audible: bool,
    /// When they started, until what they said is written.
    hearing: Option<f64>,
    last_audible: f64,
    sent: u64,
    /// The last send that was answered: they are, one after the other.
    answered: u64,
    /// The last send whose turn must not run: the person cut it.
    stopped: u64,
    /// What was heard of a speech cut with no words after it yet.
    cut_at: Option<String>,
    /// What went with the words of a send: how far the speech before them was
    /// heard.
    cuts: HashMap<u64, String>,

    turn: Option<String>,
    /// When something was last heard of the turn.
    turn_news: f64,
    ended_turns: HashSet<String>,
    /// Turns cut off: nothing more of them is said.
    muted: HashSet<String>,
    readers: HashMap<String, Reader>,
    /// Function calls already seen.
    called: HashSet<String>,
    tools: Vec<Tool>,
    waiting: Vec<Approval>,
    /// When the last of them stopped waiting.
    waited: Option<f64>,
    /// What says aloud that something waits for a tap.
    tap: Option<String>,
    /// The approvals that were there already.
    met: HashSet<String>,
    /// The last message of the agent.
    last_entry: String,

    queue: VecDeque<Queued>,
    making: Option<Making>,
    said: Vec<Delivered>,
    /// First sentence of the reply to the person's last words.
    reply_from: usize,
    next_index: u64,
    /// When the speaker paused, while the person may be talking over it.
    paused: Option<f64>,

    turns: Vec<CallTurn>,
    last_push: f64,
    last_activity: f64,
    /// It ends, for this reason, and its last words may still be written.
    ending: Option<EndReason>,
    /// The speaker is to be emptied with the next event of the end.
    empties: bool,
    ended: Option<EndReason>,
    /// It broke before it ended: `turns` may lack something.
    broken: bool,
}

impl Machine {
    pub fn new(call_id: String, session_id: String) -> Self {
        Self {
            call_id,
            session_id,
            now: 0.0,
            seq: 0,
            state: CallState::Ended,
            events: Vec::new(),
            effects: vec![Effect::Check],
            audible: false,
            hearing: None,
            last_audible: 0.0,
            sent: 0,
            answered: 0,
            stopped: 0,
            cut_at: None,
            cuts: HashMap::new(),
            turn: None,
            turn_news: 0.0,
            ended_turns: HashSet::new(),
            muted: HashSet::new(),
            readers: HashMap::new(),
            called: HashSet::new(),
            tools: Vec::new(),
            waiting: Vec::new(),
            waited: None,
            tap: None,
            met: HashSet::new(),
            last_entry: String::new(),
            queue: VecDeque::new(),
            making: None,
            said: Vec::new(),
            reply_from: 0,
            next_index: 0,
            paused: None,
            turns: Vec::new(),
            last_push: 0.0,
            last_activity: 0.0,
            ending: None,
            empties: false,
            ended: None,
            broken: false,
        }
    }

    /// Say `tap` aloud when something begins to wait for the person.
    pub fn saying(mut self, tap: Option<String>) -> Self {
        self.tap = tap;
        self
    }

    /// One that panics when its functions end, at the next turn or with the
    /// call: one of them is of a turn that is not there.
    #[cfg(test)]
    pub fn with_a_lost_tool(mut self) -> Self {
        self.tools.push(Tool {
            call_id: "f_1".into(),
            function_id: "shell::exec".into(),
            turn: usize::MAX,
        });
        self
    }

    /// Everything after this happens `now` seconds into the call.
    pub fn at(&mut self, now: f64) -> &mut Self {
        self.now = self.now.max(now);
        self
    }

    pub fn state(&self) -> CallState {
        if self.ended.is_some() {
            CallState::Ended
        } else if self.ending.is_some() {
            // Only its last words and its end are told now.
            self.state
        } else if !self.waiting.is_empty() {
            CallState::NeedsApproval
        } else if self.hearing.is_some() {
            CallState::Hearing
        } else if self.outstanding() {
            CallState::Speaking
        } else if !self.tools.is_empty() {
            CallState::Tool
        } else if self.working() {
            CallState::Thinking
        } else {
            CallState::Listening
        }
    }

    pub fn ended(&self) -> Option<EndReason> {
        self.ended
    }

    /// Whether it ends: nothing is sent or said any more.
    pub fn ending(&self) -> bool {
        self.ending.is_some()
    }

    pub fn call_id(&self) -> &str {
        &self.call_id
    }

    /// Whether something waits for the person.
    pub fn waits(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub fn secs(&self) -> f64 {
        self.now
    }

    /// Whether the call has a turn to stop, as far as it knows.
    pub fn working(&self) -> bool {
        self.sending() || self.turn.is_some()
    }

    /// Words are on their way to the agent.
    fn sending(&self) -> bool {
        self.sent > self.answered.max(self.stopped)
    }

    /// Words that were cut are on their way to the agent: the turn that takes
    /// them is not known yet, and is stopped when it is.
    fn stopping(&self) -> bool {
        self.stopped > self.answered
    }

    // -- the person ------------------------------------------------------

    /// A chunk of audio came, maybe an empty one.
    pub fn audio(&mut self, audible: bool, playing: Option<Playing>) {
        self.last_push = self.now;
        if let Some(playing) = playing {
            self.playing(playing);
        }
        self.audible = audible;
        if audible {
            self.last_audible = self.now;
            self.starts_talking(String::new());
        }
    }

    /// The words in progress.
    pub fn words(&mut self, text: String) {
        if self.ending() || text.trim().is_empty() {
            return;
        }
        self.last_audible = self.now;
        if !self.starts_talking(text.clone()) {
            self.push(CallEvent {
                words: Some(Words {
                    text,
                    ..Words::default()
                }),
                ..CallEvent::default()
            });
        }
    }

    /// Whether it says so now: it was not known yet.
    fn starts_talking(&mut self, text: String) -> bool {
        if self.hearing.is_some() || self.ending() {
            return false;
        }
        self.hearing = Some(self.now);
        let interrupts = self.playing_now();
        if interrupts {
            self.paused = Some(self.now);
        }
        self.push(CallEvent {
            words: Some(Words {
                text,
                ..Words::default()
            }),
            interrupts,
            ..CallEvent::default()
        });
        true
    }

    /// A sentence of the person that `began` so many seconds into the call,
    /// written. Empty: it was a noise. One that is written while the call ends
    /// is shown, and goes nowhere.
    pub fn said(&mut self, text: &str, began: Option<f64>) {
        let text = text.trim();
        if self.ended.is_some() {
            return;
        }
        if text.is_empty() {
            if !self.ending() {
                self.noise();
            }
            return;
        }
        let hearing = self.hearing.take();
        let (from, secs) = match began.or(hearing) {
            Some(from) => (from, (self.last_audible - from).max(0.0)),
            // It came whole, with nobody heard before: about this long.
            None => {
                let secs = (text.chars().count() as f64 / CHARS_A_SEC).min(self.now);
                (self.now - secs, secs)
            }
        };
        // Whoever goes on talking is heard with the next chunk.
        self.audible = false;
        // While something waits, what is said is shown and goes nowhere. It is
        // written later than it is said, and the tap may come in between.
        let waits = !self.waiting.is_empty();
        let late = !waits && self.waited.is_some_and(|waited| from <= waited);
        let not_sent = match (waits || late, self.ending()) {
            (true, _) => Some(NotSent::WaitedForTap),
            (false, true) => Some(NotSent::CallEnded),
            (false, false) => None,
        };
        // By then the agent answers the tap, and these words change nothing.
        let resume = late && !self.ending() && self.goes_on();
        let discard = match self.ending() {
            true => std::mem::take(&mut self.empties),
            false => !late && self.outstanding(),
        };
        let cuts = !late && !self.ending() && (self.reply_outstanding() || self.mid_reply());
        if !self.ending() && (discard || cuts) {
            self.cut_speech();
        }
        self.paused = None;
        let entry_id = not_sent.is_none().then(|| self.send(text, cuts));
        self.turns.push(CallTurn {
            who: Who::You,
            at_secs: from,
            duration_secs: secs,
            text: text.to_string(),
            entry_id: entry_id.clone(),
            not_sent,
            function_call_id: None,
            cut: false,
        });
        self.push(CallEvent {
            words: Some(Words {
                text: text.to_string(),
                is_final: true,
                not_sent,
                entry_id,
                takes_back: None,
            }),
            resume,
            discard,
            ..CallEvent::default()
        });
    }

    /// The agent has begun to answer and goes on writing.
    fn mid_reply(&self) -> bool {
        self.turn.is_some()
            && self.tools.is_empty()
            && self.said[self.reply_from..].iter().any(|s| !s.own)
    }

    fn send(&mut self, text: &str, cuts: bool) -> String {
        // The rest of a reply nobody will hear is not worth its tokens. A
        // function that runs is left alone: the words join that turn.
        if cuts
            && self.tools.is_empty()
            && let Some(turn) = self.turn.take()
        {
            self.muted.insert(turn.clone());
            self.effects.push(Effect::StopTurn(turn));
        }
        self.sent += 1;
        self.reply_from = self.said.len();
        let heard = self.cut_at.take();
        if let Some(heard) = &heard {
            self.cuts.insert(self.sent, heard.clone());
        }
        self.effects.push(Effect::Send {
            number: self.sent,
            text: text.to_string(),
            heard,
        });
        entry_id(&self.call_id, self.sent)
    }

    /// A sentence of the person that could not be written.
    pub fn unheard(&mut self, error: String) {
        if self.ending() {
            return;
        }
        self.error(error);
        self.noise();
    }

    /// Something the person should know, that loses nothing.
    pub fn notice(&mut self, error: String) {
        if !self.ending() {
            self.error(error);
        }
    }

    /// Nothing more comes of what was said so far.
    pub fn flushed(&mut self) {
        if self.hearing.is_some() && !self.audible {
            self.noise();
        }
    }

    /// What was heard had no words: the agent goes on.
    fn noise(&mut self) {
        self.hearing = None;
        self.audible = false;
        if self.goes_on() {
            self.push(CallEvent {
                resume: true,
                ..CallEvent::default()
            });
        }
    }

    /// The speaker goes on from where it paused, if it did.
    fn goes_on(&mut self) -> bool {
        let Some(paused) = self.paused.take() else {
            return false;
        };
        let pause = self.now - paused;
        for sentence in self.said.iter_mut().filter(|s| s.dropped.is_none()) {
            if sentence.ends() > paused {
                sentence.starts += pause;
            }
        }
        true
    }

    /// "Cut in": the speech and the turn stop. Answers how far it was heard.
    pub fn cut(&mut self, playing: Option<Playing>) -> Option<String> {
        if self.ending() {
            return None;
        }
        if let Some(playing) = playing {
            self.playing(playing);
        }
        self.last_activity = self.now;
        let discard = self.outstanding();
        if discard || self.mid_reply() {
            self.cut_speech();
            self.paused = None;
        }
        // What waits for the person stays answerable, so its turn stays.
        let turn = self.turn.take_if(|_| self.waiting.is_empty());
        if let Some(turn) = &turn {
            self.muted.insert(turn.clone());
            self.effects.push(Effect::StopTurn(turn.clone()));
            self.end_tools();
        }
        let sending = self.sending() && self.waiting.is_empty();
        if sending {
            self.stopped = self.sent;
            self.effects.push(Effect::StopSend(self.sent));
            // Nothing of the reply was heard, unless one before it was cut.
            self.cut_at.get_or_insert_default();
        }
        if discard || turn.is_some() || sending {
            self.push(CallEvent {
                discard,
                ..CallEvent::default()
            });
        }
        self.cut_at
            .clone()
            .filter(|heard| discard && !heard.is_empty())
    }

    // -- the agent -------------------------------------------------------

    /// Send `number` was taken into a turn.
    pub fn sent(&mut self, number: u64, turn_id: String) {
        self.answered = number;
        if number <= self.stopped {
            self.mute(turn_id);
        } else {
            // Words said after a cut are answered, even in a turn that did
            // not stop in time.
            self.muted.remove(&turn_id);
            self.turn_started(turn_id);
        }
    }

    /// Nothing more of this turn is said.
    fn mute(&mut self, turn_id: String) {
        if self.turn.take_if(|turn| *turn == turn_id).is_some() {
            self.end_tools();
        }
        self.muted.insert(turn_id);
    }

    pub fn send_failed(&mut self, number: u64, error: String) {
        self.answered = number;
        self.unsent(number, None);
        // At the end, its turn tells.
        if !self.ending() {
            self.error(format!(
                "Your words may not have reached the agent: {error}"
            ));
        }
    }

    /// The harness refused send `number`: something waits for the person.
    pub fn held(&mut self, number: u64, waits: Option<Vec<Approval>>) {
        self.answered = number;
        self.returned(&entry_id(&self.call_id, number), waits);
    }

    /// Something began to wait for the person before the agent read these
    /// words: it never will, and they come back as said while it waits.
    pub fn returned(&mut self, entry: &str, waits: Option<Vec<Approval>>) {
        if let Some(waits) = waits {
            self.waiting(waits);
        }
        let Some(number) = (1..=self.sent).find(|n| entry_id(&self.call_id, *n) == entry) else {
            return;
        };
        let Some(text) = self.unsent(number, Some(NotSent::WaitedForTap)) else {
            return;
        };
        if self.ended.is_some() || number <= self.stopped {
            return;
        }
        if let Some(heard) = self.cuts.remove(&number) {
            self.cut_at = Some(heard);
        }
        let discard = std::mem::take(&mut self.empties);
        self.push(CallEvent {
            discard,
            words: Some(Words {
                text,
                is_final: true,
                not_sent: Some(NotSent::WaitedForTap),
                takes_back: Some(entry.to_string()),
                ..Words::default()
            }),
            ..CallEvent::default()
        });
    }

    /// The call ended before any send after `last` left: they never will.
    pub fn sent_until(&mut self, last: u64) {
        for number in last + 1..=self.sent {
            let Some(text) = self.unsent(number, Some(NotSent::CallEnded)) else {
                continue;
            };
            let discard = std::mem::take(&mut self.empties);
            self.push(CallEvent {
                words: Some(Words {
                    text,
                    is_final: true,
                    not_sent: Some(NotSent::CallEnded),
                    takes_back: Some(entry_id(&self.call_id, number)),
                    ..Words::default()
                }),
                discard,
                ..CallEvent::default()
            });
        }
    }

    /// Whether a send that left has yet to be answered, once the call ends.
    pub fn unanswered(&self) -> bool {
        (self.answered + 1..=self.sent).any(|number| {
            let entry = entry_id(&self.call_id, number);
            self.turns
                .iter()
                .any(|turn| turn.entry_id.as_ref() == Some(&entry))
        })
    }

    /// Send `number` is no message after all, as far as is known. Answers its
    /// words, once.
    fn unsent(&mut self, number: u64, why: Option<NotSent>) -> Option<String> {
        let entry = entry_id(&self.call_id, number);
        let turn = self
            .turns
            .iter_mut()
            .find(|turn| turn.entry_id.as_ref() == Some(&entry))?;
        turn.entry_id = None;
        turn.not_sent = why;
        Some(turn.text.clone())
    }

    pub fn turn_started(&mut self, turn_id: String) {
        if self.ended_turns.contains(&turn_id) || self.muted.contains(&turn_id) {
            return;
        }
        if self.stopping() {
            // The turn of the words that were cut, told before its send
            // answered.
            self.mute(turn_id);
            return;
        }
        if self.turn.as_ref() != Some(&turn_id) {
            self.end_tools();
            // A reply to words typed in the side chat.
            if !self.sending() && !self.outstanding() {
                self.reply_from = self.said.len();
            }
        }
        self.turn = Some(turn_id);
        self.turn_news = self.now;
    }

    pub fn turn_ended(&mut self, turn_id: &str, error: Option<String>) {
        let first = self.ended_turns.insert(turn_id.to_string());
        if !first || self.muted.contains(turn_id) || self.ending() {
            return;
        }
        if self.turn.as_deref() == Some(turn_id) {
            self.turn = None;
            self.end_tools();
            self.last_activity = self.now;
        }
        // An update may have been lost, and the last sentence with it.
        self.effects.push(Effect::Fetch(turn_id.to_string()));
        if let Some(error) = error {
            self.error(error);
        }
    }

    /// What the harness says runs, asked at `asked` seconds.
    pub fn running(&mut self, turn_id: Option<String>, asked: f64) {
        match (turn_id, self.turn.clone()) {
            (Some(running), Some(known)) if running == known => self.turn_news = self.now,
            (Some(running), _) if !self.sending() => self.turn_started(running),
            (None, Some(known)) if !self.sending() && self.turn_news <= asked => {
                self.turn_ended(&known, None);
            }
            _ => {}
        }
    }

    pub fn message(&mut self, message: Message) {
        let muted = message
            .turn_id
            .as_ref()
            .is_some_and(|turn| self.muted.contains(turn));
        // An old message somebody edits is not read aloud.
        let ours = message.fresh
            || self.readers.contains_key(&message.entry_id)
            || (message.turn_id.is_some() && message.turn_id == self.turn);
        let cut = self.stopping() && message.turn_id != self.turn;
        if muted || cut || !ours || self.ending() {
            return;
        }
        if message.turn_id == self.turn {
            self.turn_news = self.now;
        }
        let sentences = self
            .readers
            .entry(message.entry_id.clone())
            .or_default()
            .read(&message.text, message.complete);
        self.last_entry.clone_from(&message.entry_id);
        self.queue
            .extend(sentences.into_iter().map(|sentence| Queued {
                entry_id: message.entry_id.clone(),
                own: false,
                sentence,
            }));
        if !message.complete {
            return;
        }
        for (call_id, function_id) in message.calls {
            if self.turn.is_none() || !self.called.insert(call_id.clone()) {
                continue;
            }
            self.tools.push(Tool {
                call_id: call_id.clone(),
                function_id: function_id.clone(),
                turn: self.turns.len(),
            });
            self.turns.push(CallTurn {
                who: Who::Tool,
                at_secs: self.now,
                duration_secs: 0.0,
                text: function_id.clone(),
                entry_id: None,
                not_sent: None,
                function_call_id: Some(call_id.clone()),
                cut: false,
            });
            self.push(CallEvent {
                tool: Some(ToolUse {
                    function_id,
                    function_call_id: call_id,
                    running: true,
                }),
                ..CallEvent::default()
            });
        }
    }

    pub fn tool_done(&mut self, call_id: &str) {
        // Answered before its message was read: it never shows as running.
        self.called.insert(call_id.to_string());
        self.turn_news = self.now;
        if let Some(at) = self.tools.iter().position(|tool| tool.call_id == call_id) {
            let tool = self.tools.remove(at);
            self.tool_ended(tool);
        }
    }

    fn end_tools(&mut self) {
        for tool in std::mem::take(&mut self.tools) {
            self.tool_ended(tool);
        }
    }

    fn tool_ended(&mut self, tool: Tool) {
        let turn = &mut self.turns[tool.turn];
        turn.duration_secs = self.now - turn.at_secs;
        self.push(CallEvent {
            tool: Some(ToolUse {
                function_id: tool.function_id,
                function_call_id: tool.call_id,
                running: false,
            }),
            ..CallEvent::default()
        });
    }

    /// Everything that waits for the person.
    pub fn waiting(&mut self, items: Vec<Approval>) {
        if self.waiting == items || self.ending() {
            return;
        }
        let begins = self.waiting.is_empty();
        let mut news = false;
        for item in &items {
            news |= self.met.insert(item.item_id.clone());
        }
        if begins || news || items.is_empty() {
            self.last_activity = self.now;
            self.turn_news = self.now;
        }
        self.waiting = items;
        if self.waiting.is_empty() {
            self.waited = Some(self.now);
            // Answered: nobody needs to hear of it any more.
            self.queue.retain(|queued| !queued.own);
        } else if let Some(tap) = self.tap.clone().filter(|_| begins && news) {
            self.queue.push_back(Queued {
                entry_id: self.last_entry.clone(),
                own: true,
                sentence: Sentence {
                    text: tap,
                    refs: Vec::new(),
                },
            });
        }
        if let Some(first) = self.waiting.first().cloned() {
            self.push(CallEvent {
                approval: Some(first),
                more_approvals: Some(self.waiting.len() - 1),
                ..CallEvent::default()
            });
        }
    }

    // -- the speech ------------------------------------------------------

    /// The sound of sentence `index` is ready.
    pub fn spoken(&mut self, index: u64, sound: Sound) {
        let Some(made) = self.making.take_if(|made| made.index == index) else {
            return;
        };
        if made.own && self.waiting.is_empty() {
            return;
        }
        let secs = sound
            .duration_secs
            .filter(|secs| *secs > 0.0)
            .unwrap_or_else(|| made.sentence.text.chars().count() as f64 / CHARS_A_SEC);
        // The agent speaks again: an earlier cut is old news.
        self.cut_at.take_if(|_| !made.own);
        let starts = self.speech_ends().max(self.clock());
        self.said.push(Delivered {
            index,
            entry_id: made.entry_id.clone(),
            own: made.own,
            text: made.sentence.text.clone(),
            starts,
            secs,
            dropped: None,
        });
        self.push(CallEvent {
            sentence: Some(SaidSentence {
                index,
                entry_id: made.entry_id,
                text: made.sentence.text,
                refs: made.sentence.refs,
                mime: sound.mime,
                audio_base64: sound.audio_base64,
                duration_secs: sound.duration_secs,
            }),
            ..CallEvent::default()
        });
    }

    pub fn speak_failed(&mut self, index: u64, error: String) {
        let Some(made) = self.making.take_if(|made| made.index == index) else {
            return;
        };
        // The state says it too.
        if made.own {
            return;
        }
        // The rest of this message would fail the same way, one error a
        // sentence. Its text is in the side chat.
        self.queue.retain(|queued| queued.entry_id != made.entry_id);
        self.silence_reader(&made.entry_id);
        let error = format!("The reply could not be read aloud: {error}");
        self.error_of(Some(made.entry_id), error);
    }

    /// The speaker's clock, which stands still while it is paused.
    fn clock(&self) -> f64 {
        self.paused.unwrap_or(self.now)
    }

    /// Where the speech the app has ends.
    fn speech_ends(&self) -> f64 {
        self.said
            .last()
            .filter(|sentence| sentence.dropped.is_none())
            .map_or(0.0, Delivered::ends)
    }

    fn playing_now(&self) -> bool {
        self.speech_ends() > self.clock()
    }

    /// Something of the agent was not heard yet.
    fn outstanding(&self) -> bool {
        self.playing_now() || self.making.is_some() || !self.queue.is_empty()
    }

    /// Something of the reply itself was not heard yet.
    fn reply_outstanding(&self) -> bool {
        let clock = self.clock();
        let said = self.said[self.reply_from..].iter();
        said.filter(|s| !s.own && s.dropped.is_none())
            .any(|s| s.ends() > clock)
            || self.making.as_ref().is_some_and(|made| !made.own)
            || self.queue.iter().any(|queued| !queued.own)
    }

    /// The speaker says where it is.
    fn playing(&mut self, playing: Playing) {
        let clock = self.clock();
        let Some(at) = self
            .said
            .iter()
            .position(|s| s.index == playing.sentence && s.dropped.is_none())
        else {
            return;
        };
        let ms = (playing.ms as f64 / 1000.0).min(self.said[at].secs);
        // Its last word, told a moment after it: not worth going back for.
        if self.said[at].ends() <= clock && self.said[at].secs - ms < TAIL_SECS {
            return;
        }
        self.said[at].starts = clock - ms;
        let mut ends = self.said[at].starts;
        for earlier in self.said[..at].iter_mut().rev() {
            if earlier.dropped.is_some() || earlier.ends() <= ends {
                break;
            }
            earlier.starts = ends - earlier.secs;
            ends = earlier.starts;
        }
        let mut ends = self.said[at].ends();
        for later in &mut self.said[at + 1..] {
            later.starts = ends;
            ends = later.ends();
        }
    }

    /// Throw away what was not heard, and remember how far it was.
    fn cut_speech(&mut self) {
        let clock = self.clock();
        if self.reply_outstanding() || self.mid_reply() {
            self.cut_at = Some(self.heard_of_reply());
        }
        let mut silenced: Vec<String> = Vec::new();
        for sentence in &mut self.said {
            if sentence.dropped.is_none() && sentence.ends() > clock {
                sentence.dropped = Some(sentence.heard_secs(clock));
                silenced.extend((!sentence.own).then(|| sentence.entry_id.clone()));
            }
        }
        let queue = self.queue.drain(..).filter(|queued| !queued.own);
        silenced.extend(queue.map(|queued| queued.entry_id));
        let making = self.making.take().filter(|made| !made.own);
        silenced.extend(making.map(|made| made.entry_id));
        for entry in silenced {
            self.silence_reader(&entry);
        }
    }

    fn silence_reader(&mut self, entry_id: &str) {
        self.readers
            .entry(entry_id.to_string())
            .or_default()
            .read("", true);
    }

    /// The end of what was heard of the reply in progress.
    fn heard_of_reply(&self) -> String {
        let clock = self.clock();
        let heard = self.said[self.reply_from..]
            .iter()
            .filter(|sentence| !sentence.own)
            .map(|sentence| sentence.heard(clock))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let skip = heard.chars().count().saturating_sub(HEARD_CHARS);
        if skip == 0 {
            return heard;
        }
        let tail: String = heard.chars().skip(skip).collect();
        format!("…{}", tail.split_once(' ').map_or("", |(_, rest)| rest))
    }

    // -- the end ---------------------------------------------------------

    /// It ends: nothing is sent or said any more. What the person was saying
    /// may still be written, until [`Self::close`].
    pub fn end(&mut self, reason: EndReason) {
        if self.ending() {
            return;
        }
        self.empties = self.outstanding();
        if self.empties {
            self.cut_speech();
        }
        for tool in std::mem::take(&mut self.tools) {
            let turn = &mut self.turns[tool.turn];
            turn.duration_secs = self.now - turn.at_secs;
        }
        self.effects.clear();
        self.ending = Some(reason);
    }

    /// Something broke in it, so it ends, unless it has ended already.
    pub fn broke(&mut self) {
        self.broken = self.ended.is_none();
        self.end(EndReason::Failed);
    }

    /// Whether [`Self::turns`] has every message that was sent.
    pub fn complete(&self) -> bool {
        self.ended.is_some() && !self.broken
    }

    /// Say that it ended. Nothing follows.
    pub fn close(&mut self) {
        let Some(reason) = self.ending.filter(|_| self.ended.is_none()) else {
            return;
        };
        self.ended = Some(reason);
        // Nobody can tell whether these arrived.
        for number in self.answered + 1..=self.sent {
            self.unsent(number, None);
        }
        let discard = std::mem::take(&mut self.empties);
        self.push(CallEvent {
            discard,
            reason: Some(reason),
            duration_secs: Some(tenths(self.now)),
            turns: Some(self.turns()),
            complete: Some(self.complete()),
            ..CallEvent::default()
        });
    }

    /// What was said and done so far, in order.
    pub fn turns(&self) -> Vec<CallTurn> {
        let clock = self.clock();
        let mut turns = self.turns.clone();
        let mut last: Option<&str> = None;
        for sentence in &self.said {
            let heard = sentence.heard(clock);
            let secs = sentence.heard_secs(clock);
            let cut = sentence.dropped.is_some();
            if !sentence.own
                && last == Some(sentence.entry_id.as_str())
                && let Some(turn) = turns.last_mut().filter(|turn| turn.who == Who::Agent)
            {
                if !heard.is_empty() {
                    turn.text = format!("{} {heard}", turn.text);
                }
                turn.duration_secs += secs;
                turn.cut |= cut;
            } else if !heard.is_empty() {
                turns.push(CallTurn {
                    who: Who::Agent,
                    at_secs: sentence.starts,
                    duration_secs: secs,
                    text: heard.to_string(),
                    entry_id: (!sentence.own).then(|| sentence.entry_id.clone()),
                    not_sent: None,
                    function_call_id: None,
                    cut,
                });
                last = (!sentence.own).then_some(sentence.entry_id.as_str());
            }
        }
        turns.sort_by(|a, b| a.at_secs.total_cmp(&b.at_secs));
        for turn in &mut turns {
            turn.at_secs = tenths(turn.at_secs);
            turn.duration_secs = tenths(turn.duration_secs);
        }
        turns
    }

    // -- taking stock ----------------------------------------------------

    /// What follows from everything told since the last time: the events to
    /// send, in order, and what to do.
    pub fn settle(&mut self) -> (Vec<CallEvent>, Vec<Effect>) {
        if !self.ending() {
            self.pass_time();
        }
        let state = self.state();
        if self.events.is_empty() && state != self.state {
            self.push(CallEvent::default());
        }
        self.state = state;
        let mut events = std::mem::take(&mut self.events);
        for event in &mut events {
            self.seq += 1;
            event.seq = self.seq;
            event.state = state;
            event.call_id.clone_from(&self.call_id);
            event.session_id.clone_from(&self.session_id);
        }
        (events, std::mem::take(&mut self.effects))
    }

    fn pass_time(&mut self) {
        if self.hearing.is_some() && !self.audible && self.now - self.last_audible > UNWRITTEN_SECS
        {
            self.noise();
        }
        if self.making.is_none()
            && self.hearing.is_none()
            && self.speech_ends() - self.clock() < AHEAD_SECS
            && let Some(next) = self.queue.pop_front()
        {
            let index = self.next_index;
            self.next_index += 1;
            self.effects.push(Effect::Speak {
                index,
                text: next.sentence.text.clone(),
            });
            self.making = Some(Making {
                index,
                entry_id: next.entry_id,
                own: next.own,
                sentence: next.sentence,
            });
        }
        // A lost event would leave the call waiting for a turn that ended, or
        // for an approval somebody answered.
        let watches = self.turn.is_some() || !self.waiting.is_empty();
        if watches && self.now - self.turn_news >= CHECK_SECS {
            self.turn_news = self.now;
            self.effects.push(Effect::Check);
        }
        // An agent that waits for the person does nothing.
        let busy = self.working() && self.waiting.is_empty();
        if self.hearing.is_some() || self.outstanding() || busy {
            self.last_activity = self.now;
        }
        let silence = if self.waiting.is_empty() {
            SILENCE_SECS
        } else {
            WAITING_SILENCE_SECS
        };
        if self.now - self.last_push >= NO_AUDIO_SECS {
            self.end(EndReason::AppGone);
        } else if self.now - self.last_activity >= silence {
            self.end(EndReason::Silence);
        } else if self.now >= LONGEST_SECS {
            self.end(EndReason::TimeLimit);
        }
    }

    fn error(&mut self, error: String) {
        self.error_of(None, error);
    }

    fn error_of(&mut self, entry_id: Option<String>, error: String) {
        let (error, problem) = crate::problem::told(&error);
        self.push(CallEvent {
            error: Some(error),
            problem,
            entry_id,
            ..CallEvent::default()
        });
    }

    fn push(&mut self, event: CallEvent) {
        self.events.push(event);
    }
}

/// The message the harness makes of the person's words number `number`: the
/// send carries [`idempotency_key`].
fn entry_id(call_id: &str, number: u64) -> String {
    format!("e_idem_{}", idempotency_key(call_id, number))
}

pub fn idempotency_key(call_id: &str, number: u64) -> String {
    format!("{call_id}-{number}")
}

fn tenths(secs: f64) -> f64 {
    (secs * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call driven by hand: each step says when, and what happened.
    struct Call {
        machine: Machine,
        last_seq: u64,
    }

    type Step = (Vec<CallEvent>, Vec<Effect>);

    impl Call {
        fn new() -> Self {
            let mut call = Self {
                machine: Machine::new("c_1".into(), "s_side".into()),
                last_seq: 0,
            };
            let (events, effects) = call.step(0.0, |_| {});
            assert_eq!(events[0].state, CallState::Listening);
            assert_eq!(effects, [Effect::Check]);
            call
        }

        fn step(&mut self, at: f64, what: impl FnOnce(&mut Machine)) -> Step {
            // The app is there, whatever else happens.
            self.machine.at(at).last_push = at;
            self.quiet_step(at, what)
        }

        fn quiet_step(&mut self, at: f64, what: impl FnOnce(&mut Machine)) -> Step {
            what(self.machine.at(at));
            let mut step = self.machine.settle();
            if self.machine.ending() {
                // Nothing was being said.
                self.machine.close();
                step.0.extend(self.machine.settle().0);
            }
            for event in &step.0 {
                self.last_seq += 1;
                assert_eq!(event.seq, self.last_seq, "no gap and no repeat");
                assert_eq!(event.session_id, "s_side");
            }
            step
        }

        /// The person says `text` over a second that ends at `at`.
        fn says(&mut self, at: f64, text: &str) -> Step {
            self.step(at - 1.0, |m| {
                m.words(text.split(' ').next().unwrap().to_string());
                m.audio(true, None);
            });
            self.step(at - 0.1, |m| m.audio(false, None));
            self.step(at, |m| m.said(text, None))
        }

        /// The harness takes send `number` into `turn`.
        fn accepted(&mut self, at: f64, turn: &str) {
            self.step(at, |m| {
                let number = m.answered + 1;
                m.sent(number, turn.into());
            });
        }

        /// The agent's message as it stands.
        fn writes(&mut self, at: f64, entry: &str, turn: &str, text: &str, done: bool) -> Step {
            self.step(at, |m| m.message(message(entry, turn, text, done)))
        }

        fn sound(&mut self, at: f64, index: u64, secs: f64) -> Step {
            self.step(at, |m| {
                m.spoken(
                    index,
                    Sound {
                        duration_secs: Some(secs),
                        audio_base64: Some("UklG".into()),
                        mime: Some("audio/wav".into()),
                    },
                );
            })
        }
    }

    fn message(entry: &str, turn: &str, text: &str, complete: bool) -> Message {
        Message {
            entry_id: entry.into(),
            turn_id: Some(turn.into()),
            text: text.into(),
            complete,
            calls: Vec::new(),
            fresh: true,
        }
    }

    fn approval(id: &str) -> Approval {
        Approval {
            item_id: id.into(),
            kind: "approval".into(),
            summary: "Run inventory::sync".into(),
            risk: "normal".into(),
            session_id: "s_side".into(),
            ..Approval::default()
        }
    }

    fn speak(index: u64, text: &str) -> Effect {
        Effect::Speak {
            index,
            text: text.into(),
        }
    }

    fn send(number: u64, text: &str, heard: Option<&str>) -> Effect {
        Effect::Send {
            number,
            text: text.into(),
            heard: heard.map(str::to_string),
        }
    }

    /// A call in which the agent says one sentence of four seconds, which
    /// started at 5, and still writes.
    fn speaking() -> Call {
        let mut call = Call::new();
        call.says(3.0, "Why five tries?");
        call.accepted(3.1, "t_1");
        call.writes(4.0, "e_1", "t_1", "The wait doubles each time. So", false);
        call.sound(5.0, 0, 4.0);
        assert_eq!(call.machine.state(), CallState::Speaking);
        call
    }

    #[test]
    fn a_round_goes_from_the_words_to_the_voice_and_back() {
        let mut call = Call::new();
        let (events, _) = call.step(1.0, |m| m.words("Why".into()));
        assert_eq!(events[0].state, CallState::Hearing);
        assert!(!events[0].interrupts);
        assert_eq!(events[0].words.as_ref().unwrap().text, "Why");
        call.step(2.9, |m| m.audio(false, None));

        let (events, effects) = call.step(3.0, |m| m.said("Why five tries?", None));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].state, CallState::Thinking);
        let words = events[0].words.clone().unwrap();
        assert!(words.is_final);
        assert_eq!(words.entry_id.as_deref(), Some("e_idem_c_1-1"));
        assert_eq!(effects, [send(1, "Why five tries?", None)]);

        call.accepted(3.1, "t_1");
        let (events, effects) = call.writes(
            4.0,
            "e_1",
            "t_1",
            "The wait doubles (src/a.ts:42). So",
            false,
        );
        assert_eq!(events[0].state, CallState::Speaking);
        assert_eq!(effects, [speak(0, "The wait doubles.")]);
        let (events, _) = call.sound(4.5, 0, 2.0);
        let sentence = events[0].sentence.clone().unwrap();
        assert_eq!(sentence.text, "The wait doubles.");
        assert_eq!(sentence.refs[0].line, 42);
        assert_eq!(sentence.entry_id, "e_1");
        assert!(
            events[0]
                .clone()
                .without_sound()
                .sentence
                .unwrap()
                .audio_base64
                .is_none()
        );

        call.writes(
            5.0,
            "e_1",
            "t_1",
            "The wait doubles (src/a.ts:42). So five.",
            true,
        );
        call.sound(5.2, 1, 1.0);
        let (_, effects) = call.step(5.5, |m| m.turn_ended("t_1", None));
        assert_eq!(effects, [Effect::Fetch("t_1".into())]);
        assert_eq!(
            call.machine.state(),
            CallState::Speaking,
            "until it was heard"
        );
        let (events, _) = call.step(7.6, |_| {});
        assert_eq!(events[0].state, CallState::Listening);

        call.step(8.0, |m| m.end(EndReason::Stopped));
        let turns = call.machine.turns();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].who, Who::You);
        assert_eq!((turns[0].at_secs, turns[0].duration_secs), (1.0, 0.0));
        assert_eq!(turns[1].text, "The wait doubles. So five.");
        assert_eq!((turns[1].at_secs, turns[1].duration_secs), (4.5, 3.0));
        assert!(!turns[1].cut);
    }

    #[test]
    fn talking_over_the_agent_pauses_it_and_then_cuts_it() {
        let mut call = speaking();
        let (events, _) = call.step(7.0, |m| m.audio(true, None));
        assert!(events[0].interrupts);
        assert!(!events[0].discard);
        assert_eq!(events[0].state, CallState::Hearing);

        call.step(8.0, |m| m.audio(false, None));
        let (events, effects) = call.step(8.5, |m| m.said("And the last one?", None));
        assert!(events[0].discard);
        assert_eq!(events[0].state, CallState::Thinking);
        // Two of its four seconds were heard: the pause does not count.
        assert_eq!(
            effects,
            [
                Effect::StopTurn("t_1".into()),
                send(2, "And the last one?", Some("The wait")),
            ]
        );

        // The rest of the cut turn is not read, whatever still arrives.
        let (events, effects) = call.writes(
            8.6,
            "e_1",
            "t_1",
            "The wait doubles each time. So five. Then",
            false,
        );
        assert!(events.is_empty() && effects.is_empty());
        let (_, effects) = call.step(8.7, |m| m.turn_ended("t_1", None));
        assert!(effects.is_empty());

        call.accepted(8.8, "t_2");
        let (_, effects) = call.writes(9.0, "e_2", "t_2", "Two minutes. It", false);
        assert_eq!(effects, [speak(1, "Two minutes.")]);
        let turns = call.machine.turns();
        assert_eq!(turns[1].text, "The wait");
        assert!(turns[1].cut);
        assert_eq!(turns[1].duration_secs, 2.0);
    }

    #[test]
    fn the_speaker_says_how_far_it_was() {
        let mut call = speaking();
        // The app started a second late.
        let playing = Playing {
            sentence: 0,
            ms: 1000,
        };
        call.step(7.0, |m| m.audio(true, Some(playing)));
        call.step(7.5, |m| m.audio(false, None));
        let (_, effects) = call.step(8.0, |m| m.said("Wait", None));
        assert_eq!(effects[1], send(2, "Wait", Some("The")));
        assert_eq!(call.machine.turns()[1].duration_secs, 1.0);
    }

    #[test]
    fn a_sentence_nobody_heard_coming_has_a_length() {
        let mut call = Call::new();
        call.step(5.0, |m| m.said("Run the stock sync, please.", None));
        let turn = &call.machine.turns()[0];
        assert_eq!((turn.at_secs, turn.duration_secs), (3.2, 1.8));
    }

    #[test]
    fn a_late_report_of_the_last_word_does_not_start_it_again() {
        let mut call = speaking();
        call.step(8.0, |m| m.turn_ended("t_1", None));
        let at = |ms| Some(Playing { sentence: 0, ms });
        call.step(8.9, |m| m.audio(false, at(3900)));
        assert_eq!(call.machine.state(), CallState::Speaking);
        call.step(9.05, |_| {});
        assert_eq!(call.machine.state(), CallState::Listening);
        let (events, _) = call.step(9.1, |m| m.audio(false, at(3900)));
        assert!(events.is_empty(), "{events:?}");
        // One that is really behind is believed.
        call.step(9.2, |m| m.audio(false, at(3000)));
        assert_eq!(call.machine.state(), CallState::Speaking);
    }

    #[test]
    fn a_noise_lets_the_agent_go_on() {
        let mut call = speaking();
        call.step(7.0, |m| m.audio(true, None));
        call.step(7.4, |m| m.audio(false, None));
        let (events, effects) = call.step(10.0, |m| m.said("  ", None));
        assert!(events[0].resume);
        assert_eq!(events[0].state, CallState::Speaking);
        assert!(effects.is_empty());
        // Two seconds were left when it paused.
        assert_eq!(call.machine.state(), CallState::Speaking);
        call.step(11.9, |m| m.turn_ended("t_1", None));
        assert_eq!(call.machine.state(), CallState::Speaking);
        call.step(12.1, |_| {});
        assert_eq!(call.machine.state(), CallState::Listening);
    }

    #[test]
    fn a_noise_nobody_writes_does_not_hang_the_call() {
        let mut call = speaking();
        call.step(7.0, |m| m.audio(true, None));
        call.step(7.4, |m| m.audio(false, None));
        assert_eq!(call.machine.state(), CallState::Hearing);
        let (events, _) = call.step(7.5, |m| m.flushed());
        assert!(events[0].resume);

        call.step(8.0, |m| m.audio(true, None));
        call.step(8.1, |m| m.audio(false, None));
        let (events, _) = call.step(8.1 + UNWRITTEN_SECS, |_| {});
        assert!(events[0].resume);
    }

    #[test]
    fn words_while_the_agent_only_thinks_join_its_turn() {
        let mut call = Call::new();
        call.says(3.0, "Why five tries?");
        call.accepted(3.1, "t_1");
        let (_, effects) = call.says(5.0, "In the sync, I mean.");
        assert_eq!(effects, [send(2, "In the sync, I mean.", None)]);
    }

    #[test]
    fn words_between_two_sentences_stop_a_reply_still_being_written() {
        let mut call = speaking();
        // It said four seconds and has nothing else ready.
        let (events, effects) = call.says(11.0, "Got it.");
        assert!(!events[0].discard);
        assert_eq!(effects[0], Effect::StopTurn("t_1".into()));
        assert_eq!(
            effects[1],
            send(2, "Got it.", Some("The wait doubles each time."))
        );
    }

    #[test]
    fn a_function_that_runs_is_not_stopped_by_words() {
        let mut call = speaking();
        call.step(6.0, |m| {
            m.message(Message {
                calls: vec![("fc_1".into(), "ide::read".into())],
                ..message("e_1", "t_1", "The wait doubles each time.", true)
            });
        });
        let (_, effects) = call.says(8.0, "And the last one?");
        assert_eq!(effects, [send(2, "And the last one?", Some("The wait"))]);
        // What the same turn says next answers the new words.
        call.accepted(8.1, "t_1");
        let (events, _) = call.step(8.5, |m| m.tool_done("fc_1"));
        assert_eq!(events[0].state, CallState::Thinking);
        assert!(!events[0].tool.as_ref().unwrap().running);
        let (_, effects) = call.writes(9.0, "e_2", "t_1", "Two minutes. It", false);
        assert_eq!(effects, [speak(1, "Two minutes.")]);
        let tool = &call.machine.turns()[2];
        assert_eq!((tool.who, tool.text.as_str()), (Who::Tool, "ide::read"));
        assert_eq!(tool.duration_secs, 2.5);
    }

    #[test]
    fn an_approval_is_never_given_by_voice() {
        let mut call = Call::new();
        call.says(3.0, "Run the sync.");
        call.accepted(3.1, "t_1");
        let (events, _) = call.step(4.0, |m| m.waiting(vec![approval("ny_1"), approval("ny_2")]));
        assert_eq!(events[0].state, CallState::NeedsApproval);
        assert_eq!(events[0].approval.as_ref().unwrap().item_id, "ny_1");
        assert_eq!(events[0].more_approvals, Some(1));

        let (events, effects) = call.says(6.0, "Yes, go ahead.");
        let words = events[0].words.clone().unwrap();
        assert_eq!(words.text, "Yes, go ahead.");
        assert!(words.is_final && words.entry_id.is_none());
        assert_eq!(events[0].state, CallState::NeedsApproval);
        assert!(effects.is_empty(), "nothing said goes to the agent");
        // Not even a cut stops a turn that waits.
        let (_, effects) = call.step(7.0, |m| {
            m.cut(None);
        });
        assert!(effects.is_empty());

        let (events, _) = call.step(9.0, |m| m.waiting(Vec::new()));
        assert_eq!(events[0].state, CallState::Thinking);
        assert_eq!(call.machine.turns()[1].entry_id, None);
    }

    #[test]
    fn cutting_in_stops_the_turn_and_the_next_words_say_where() {
        let mut call = speaking();
        let mut heard = None;
        let (events, effects) = call.step(7.0, |m| heard = m.cut(None));
        assert_eq!(heard.as_deref(), Some("The wait"));
        assert!(events[0].discard);
        assert_eq!(events[0].state, CallState::Listening);
        assert_eq!(effects, [Effect::StopTurn("t_1".into())]);
        let (_, effects) = call.says(9.0, "Never mind.");
        assert_eq!(effects, [send(2, "Never mind.", Some("The wait"))]);
        // With nothing to cut it does nothing.
        let mut call = Call::new();
        let (events, effects) = call.step(1.0, |m| assert!(m.cut(None).is_none()));
        assert!(events.is_empty() && effects.is_empty());
    }

    #[test]
    fn words_given_back_leave_the_cut_to_the_next_ones() {
        let mut call = speaking();
        call.step(7.0, |m| {
            m.cut(None);
        });
        let (_, effects) = call.says(9.0, "Yes, go ahead.");
        assert_eq!(effects, [send(2, "Yes, go ahead.", Some("The wait"))]);
        let waits = Some(vec![approval("ny_1")]);
        let (events, _) = call.step(9.1, |m| m.held(2, waits));
        let back = events.last().unwrap();
        assert_eq!(back.state, CallState::NeedsApproval);
        assert_eq!(back.words.as_ref().unwrap().entry_id, None);
        call.step(10.0, |m| m.waiting(Vec::new()));
        let (_, effects) = call.says(12.0, "Never mind.");
        assert_eq!(effects, [send(3, "Never mind.", Some("The wait"))]);
        // Somebody else's message in the side chat is not the call's.
        let (events, _) = call.step(12.1, |m| m.returned("e_idem_app-1", None));
        assert!(events.is_empty(), "{events:?}");
    }

    #[test]
    fn words_taken_back_name_their_message_not_another_of_the_same_words() {
        let mut call = Call::new();
        let mut entry_ids = Vec::new();
        for at in [2.0, 6.0] {
            let (events, _) = call.says(at, "Yes, go ahead.");
            let words = events.last().unwrap().words.clone().unwrap();
            assert_eq!(words.takes_back, None);
            entry_ids.push(words.entry_id.unwrap());
        }
        for entry_id in entry_ids.iter().rev() {
            let waits = Some(vec![approval("ny_1")]);
            let (events, _) = call.step(7.0, |m| m.returned(entry_id, waits));
            let words = events.last().unwrap().words.clone().unwrap();
            assert_eq!(words.text, "Yes, go ahead.");
            assert_eq!(words.entry_id, None);
            assert_eq!(words.takes_back.as_ref(), Some(entry_id));
        }
        // Said while it waits, they never were a message.
        let (events, _) = call.says(9.0, "Yes, go ahead.");
        let words = events.last().unwrap().words.clone().unwrap();
        assert!(words.not_sent.is_some() && words.takes_back.is_none());
    }

    #[test]
    fn sound_is_made_only_a_little_ahead() {
        let mut call = speaking();
        let text = "The wait doubles each time. Two. Three. Four.";
        let (_, effects) = call.writes(5.1, "e_1", "t_1", text, true);
        assert_eq!(effects, [speak(1, "Two.")], "one at a time");
        let (_, effects) = call.sound(5.2, 1, 6.0);
        assert!(effects.is_empty(), "nearly ten seconds are ready");
        let (_, effects) = call.step(7.2, |_| {});
        assert_eq!(effects, [speak(2, "Three.")]);
    }

    #[test]
    fn a_voice_that_fails_is_said_once() {
        let mut call = Call::new();
        call.says(3.0, "Why?");
        call.accepted(3.1, "t_1");
        call.writes(4.0, "e_1", "t_1", "One. Two. Three. Fo", false);
        let (events, effects) = call.step(4.5, |m| m.speak_failed(0, "no Piper".into()));
        assert_eq!(events.len(), 1);
        assert!(events[0].error.as_ref().unwrap().contains("no Piper"));
        assert_eq!(events[0].entry_id.as_deref(), Some("e_1"));
        assert!(effects.is_empty());
        let (_, effects) = call.writes(5.0, "e_1", "t_1", "One. Two. Three. Four. ", true);
        assert!(effects.is_empty());
    }

    /// Two answers in a row: the second is there before the first fails.
    #[test]
    fn an_answer_that_is_not_read_is_named() {
        let mut call = Call::new();
        call.says(3.0, "Why?");
        call.accepted(3.1, "t_1");
        call.writes(4.0, "e_1", "t_1", "One. Two.", true);
        call.writes(4.1, "e_2", "t_1", "Three.", true);
        let failed = |events: Vec<CallEvent>| {
            let failed = events.into_iter().filter(|event| event.error.is_some());
            failed.map(|event| event.entry_id).collect::<Vec<_>>()
        };
        let (events, effects) = call.step(4.5, |m| m.speak_failed(0, "no Piper".into()));
        assert_eq!(failed(events), [Some("e_1".to_string())]);
        assert_eq!(effects, [speak(1, "Three.")]);
        let (events, _) = call.step(4.9, |m| m.speak_failed(1, "no Piper".into()));
        assert_eq!(failed(events), [Some("e_2".to_string())]);
        // What fails of the person's own words names no answer.
        let (events, _) = call.step(5.0, |m| m.notice("no words".into()));
        assert_eq!(failed(events), [None]);
    }

    #[test]
    fn live_words_that_stop_are_said_and_the_sentence_goes_on() {
        let mut call = Call::new();
        call.step(1.0, |m| m.words("Why five".into()));
        let service = crate::problem::Service::of("elevenlabs");
        let problem = crate::problem::Problem::live_words_stopped(service);
        let (events, effects) = call.step(1.5, |m| m.notice(problem.clone().into()));
        assert_eq!(events[0].error.as_ref(), Some(&problem.message));
        assert_eq!(events[0].problem, Some(problem));
        assert!(effects.is_empty() && !events[0].resume);
        let (_, effects) = call.step(3.0, |m| m.said("Why five tries?", None));
        assert_eq!(effects, [send(1, "Why five tries?", None)]);
    }

    #[test]
    fn words_that_could_not_be_sent_say_so() {
        let mut call = Call::new();
        call.says(3.0, "Why?");
        let (events, _) = call.step(3.5, |m| m.send_failed(1, "no engine".into()));
        assert!(events[0].error.is_some());
        assert_eq!(events[0].state, CallState::Listening);
        assert_eq!(call.machine.turns()[0].entry_id, None);
    }

    #[test]
    fn a_forgotten_call_ends() {
        let mut call = Call::new();
        call.says(3.0, "Why?");
        call.accepted(3.1, "t_1");
        // The agent works for long: that is not silence.
        for at in (5..200).step_by(5) {
            call.step(f64::from(at), |_| {});
        }
        call.step(200.0, |m| m.turn_ended("t_1", None));
        call.step(319.0, |_| {});
        assert_eq!(call.machine.ended(), None);
        let (events, effects) = call.step(320.1, |_| {});
        let last = events.last().unwrap();
        assert_eq!(last.state, CallState::Ended);
        assert_eq!(last.reason, Some(EndReason::Silence));
        assert_eq!(last.complete, Some(true));
        assert_eq!(last.turns.as_ref().unwrap().len(), 1);
        assert!(effects.is_empty());
        // Nothing comes after the end.
        let (events, effects) = call.says(330.0, "Hello?");
        assert!(events.is_empty() && effects.is_empty());
    }

    #[test]
    fn an_approval_nobody_answers_is_silence() {
        let mut call = Call::new();
        call.says(3.0, "Run it.");
        call.accepted(3.1, "t_1");
        call.step(10.0, |m| m.waiting(vec![approval("ny_1")]));
        call.step(10.0 + WAITING_SILENCE_SECS - 0.1, |_| {});
        assert_eq!(call.machine.ended(), None);
        call.step(10.0 + WAITING_SILENCE_SECS, |_| {});
        assert_eq!(call.machine.ended(), Some(EndReason::Silence));
    }

    #[test]
    fn an_answered_approval_brings_the_short_silence_back_from_zero() {
        let mut call = Call::new();
        call.step(10.0, |m| m.waiting(vec![approval("ny_1")]));
        call.step(250.0, |m| m.waiting(Vec::new()));
        call.step(250.0 + SILENCE_SECS - 0.1, |_| {});
        assert_eq!(call.machine.ended(), None);
        call.step(250.0 + SILENCE_SECS, |_| {});
        assert_eq!(call.machine.ended(), Some(EndReason::Silence));
    }

    #[test]
    fn an_answer_nobody_told_the_call_of_is_asked_for() {
        // The agent's turn is over, or never was the call's.
        let mut call = Call::new();
        call.step(10.0, |m| m.waiting(vec![approval("ny_1")]));
        let (_, effects) = call.step(10.0 + CHECK_SECS - 0.1, |_| {});
        assert!(effects.is_empty());
        for at in [10.0 + CHECK_SECS, 10.0 + 2.0 * CHECK_SECS] {
            let (_, effects) = call.step(at, |_| {});
            assert_eq!(effects, [Effect::Check]);
        }
        call.step(31.0, |m| m.waiting(Vec::new()));
        assert_eq!(call.machine.state(), CallState::Listening);
        let (_, effects) = call.step(60.0, |_| {});
        assert!(effects.is_empty(), "nothing is waited for");
    }

    #[test]
    fn an_app_that_went_away_ends_a_call_that_waits_too() {
        let mut call = Call::new();
        call.step(10.0, |m| m.waiting(vec![approval("ny_1")]));
        call.quiet_step(10.0 + NO_AUDIO_SECS, |_| {});
        assert_eq!(call.machine.ended(), Some(EndReason::AppGone));
    }

    const TAP: &str = "This one needs your answer on the screen.";

    /// The agent said "I will run it." (one second, heard by 5.0) and its
    /// function waits for a tap since 6.0.
    fn waiting_for_a_tap() -> (Call, Step) {
        let mut call = Call::new();
        call.machine = std::mem::replace(
            &mut call.machine,
            Machine::new(String::new(), String::new()),
        )
        .saying(Some(TAP.into()));
        call.says(3.0, "Run it.");
        call.accepted(3.1, "t_1");
        call.writes(3.9, "e_1", "t_1", "I will run it.", true);
        call.sound(4.0, 0, 1.0);
        let step = call.step(6.0, |m| m.waiting(vec![approval("ny_1")]));
        (call, step)
    }

    #[test]
    fn what_waits_for_a_tap_is_said_once() {
        let (mut call, (events, effects)) = waiting_for_a_tap();
        assert_eq!(events[0].state, CallState::NeedsApproval);
        assert_eq!(effects, [speak(1, TAP)]);
        let (events, _) = call.sound(6.5, 1, 2.0);
        assert_eq!(events[0].state, CallState::NeedsApproval);
        let sentence = events[0].sentence.clone().unwrap();
        assert_eq!((sentence.index, sentence.text.as_str()), (1, TAP));
        assert_eq!(sentence.entry_id, "e_1");
        assert!(sentence.audio_base64.is_some());

        // A second one beside it, and the first one answered.
        let both = vec![approval("ny_1"), approval("ny_2")];
        let (_, effects) = call.step(10.0, |m| m.waiting(both));
        assert!(effects.is_empty());
        let (_, effects) = call.step(11.0, |m| m.waiting(vec![approval("ny_2")]));
        assert!(effects.is_empty());
        // The same one after a list that missed it, then a new one.
        call.step(12.0, |m| m.waiting(Vec::new()));
        let (_, effects) = call.step(12.1, |m| m.waiting(vec![approval("ny_2")]));
        assert!(effects.is_empty());
        call.step(13.0, |m| m.waiting(Vec::new()));
        let (_, effects) = call.step(14.0, |m| m.waiting(vec![approval("ny_3")]));
        assert_eq!(effects[0], speak(2, TAP));

        // In the record, and in no message of the side chat.
        let turns = call.machine.turns();
        assert_eq!(
            (turns[1].text.as_str(), turns[1].entry_id.as_deref()),
            ("I will run it.", Some("e_1"))
        );
        assert_eq!((turns[2].who, turns[2].text.as_str()), (Who::Agent, TAP));
        assert_eq!((turns[2].at_secs, turns[2].duration_secs), (6.5, 2.0));
        assert_eq!(turns[2].entry_id, None);
    }

    #[test]
    fn an_approval_answered_first_needs_no_sentence() {
        let (mut call, _) = waiting_for_a_tap();
        call.step(6.2, |m| m.waiting(Vec::new()));
        let (events, _) = call.sound(6.5, 1, 2.0);
        assert!(events.iter().all(|event| event.sentence.is_none()));
        assert_eq!(call.machine.state(), CallState::Thinking);
        // The reply goes on, with the next number.
        let (_, effects) = call.writes(7.0, "e_2", "t_1", "Done.", true);
        assert_eq!(effects, [speak(2, "Done.")]);
    }

    #[test]
    fn a_tap_that_cannot_be_said_is_no_error() {
        let (mut call, _) = waiting_for_a_tap();
        let (events, _) = call.step(6.5, |m| m.speak_failed(1, "no voice".into()));
        assert!(events.is_empty());
        assert_eq!(call.machine.state(), CallState::NeedsApproval);
        // It came after e_1, which was read.
        call.step(7.0, |m| m.waiting(Vec::new()));
        call.writes(7.1, "e_2", "t_1", "Done.", true);
        let (events, _) = call.step(7.5, |m| m.speak_failed(2, "no voice".into()));
        assert_eq!(events[0].entry_id.as_deref(), Some("e_2"));
    }

    #[test]
    fn words_said_before_the_tap_are_not_sent_when_they_are_written_after_it() {
        for began in [None, Some(6.8)] {
            let (mut call, _) = waiting_for_a_tap();
            call.sound(6.5, 1, 2.0);
            // Heard while it waits, over the sentence that asks for the tap.
            call.step(7.0, |m| m.words("Yes, go".into()));
            // Denied by touch, and the agent goes on at once.
            call.step(7.5, |m| m.waiting(Vec::new()));
            call.writes(7.8, "e_2", "t_1", "Then I leave it.", true);
            let (events, effects) = call.step(8.4, |m| m.said("Yes, go ahead.", began));
            let words = events[0].words.as_ref().unwrap();
            assert_eq!(words.text, "Yes, go ahead.");
            assert_eq!(words.entry_id, None);
            assert_eq!(words.not_sent, Some(NotSent::WaitedForTap));
            assert!(events[0].resume && !events[0].discard, "{:?}", events[0]);
            assert_eq!(
                effects,
                [speak(2, "Then I leave it.")],
                "and the agent goes on"
            );
            assert_eq!(call.machine.turns().last().unwrap().entry_id, None);
            // What began after the tap is a message as ever.
            let (events, effects) = call.step(12.0, |m| m.said("Thanks.", Some(9.0)));
            assert_eq!(events[0].words.as_ref().unwrap().not_sent, None);
            assert!(matches!(effects.last(), Some(Effect::Send { text, .. }) if text == "Thanks."));
        }
    }

    #[test]
    fn talking_over_the_tap_sentence_is_not_cutting_the_reply() {
        let (mut call, _) = waiting_for_a_tap();
        call.sound(6.5, 1, 2.0);
        let (events, _) = call.step(7.0, |m| m.words("Yes".into()));
        assert!(events[0].interrupts);
        let (events, effects) = call.step(8.0, |m| m.said("Yes, go.", None));
        assert!(events[0].discard, "the speaker drops the sentence");
        assert!(effects.is_empty(), "and the turn that waits stays");
        // Answered by touch: the rest of the reply is read, and the next
        // words were not said over anything.
        call.step(9.0, |m| m.waiting(Vec::new()));
        let (_, effects) = call.writes(9.5, "e_2", "t_1", "Done.", true);
        assert_eq!(effects, [speak(2, "Done.")]);
        call.sound(9.6, 2, 0.5);
        call.step(11.0, |m| m.turn_ended("t_1", None));
        let (_, effects) = call.says(13.0, "Thanks.");
        assert_eq!(effects.last(), Some(&send(2, "Thanks.", None)));
    }

    #[test]
    fn an_app_that_went_away_ends_the_call() {
        let mut call = speaking();
        call.quiet_step(5.0 + NO_AUDIO_SECS - 0.1, |_| {});
        assert_eq!(call.machine.ended(), None);
        call.quiet_step(5.0 + NO_AUDIO_SECS, |_| {});
        assert_eq!(call.machine.ended(), Some(EndReason::AppGone));
    }

    #[test]
    fn words_written_while_the_call_ends_are_shown_and_go_nowhere() {
        // While the agent speaks, and the person has just begun to.
        let mut call = speaking();
        call.step(6.0, |m| m.audio(true, None));
        let machine = &mut call.machine;
        let state = machine.at(7.0).state();
        machine.end(EndReason::Stopped);
        assert_eq!((machine.ending(), machine.ended()), (true, None));
        // Whatever else is told from here on says nothing.
        machine.words("And the la".into());
        machine.audio(true, None);
        machine.said("  ", None);
        assert_eq!(machine.settle(), (vec![], vec![]));
        machine.said("And the last one?", Some(6.0));
        let (events, effects) = machine.settle();
        assert_eq!((events.len(), effects), (1, vec![]));
        assert_eq!(events[0].state, state, "it has not ended yet");
        assert!(events[0].discard, "what was being said is over");
        let words = events[0].words.as_ref().unwrap();
        assert_eq!(words.text, "And the last one?");
        assert!(words.is_final && words.entry_id.is_none());
        assert_eq!(words.not_sent, Some(NotSent::CallEnded));
        machine.close();
        let (events, _) = machine.settle();
        assert_eq!((events.len(), events[0].state), (1, CallState::Ended));
        assert!(!events[0].discard, "once is enough");
        let turns = events[0].turns.as_ref().unwrap();
        let last = turns.last().unwrap();
        assert_eq!((last.who, last.at_secs), (Who::You, 6.0));
        assert_eq!(last.text, "And the last one?");
        assert_eq!(
            (last.entry_id.as_ref(), last.not_sent),
            (None, words.not_sent)
        );
        assert!(turns.iter().filter(|turn| turn.not_sent.is_some()).count() == 1);
        // It ended when it was asked to, not when the words were written.
        assert_eq!(events[0].duration_secs, Some(7.0));
    }

    #[test]
    fn last_words_said_while_something_waits_say_that() {
        let (mut call, _) = waiting_for_a_tap();
        let machine = &mut call.machine;
        machine.end(EndReason::Stopped);
        machine.said("Yes, go ahead.", None);
        let (events, _) = machine.settle();
        let words = events[0].words.as_ref().unwrap();
        assert_eq!(words.not_sent, Some(NotSent::WaitedForTap));
        assert_eq!(machine.turns().last().unwrap().not_sent, words.not_sent);
    }

    #[test]
    fn no_call_goes_on_for_ever() {
        let mut call = Call::new();
        let mut at = 0.0;
        while call.machine.ended().is_none() {
            at += 60.0;
            call.step(at, |m| m.audio(true, None));
            call.step(at + 1.0, |m| m.audio(false, None));
            call.step(at + 2.0, |m| m.said("", None));
        }
        assert_eq!(call.machine.ended(), Some(EndReason::TimeLimit));
    }

    #[test]
    fn a_turn_whose_end_was_lost_is_asked_about() {
        let mut call = Call::new();
        call.says(3.0, "Why?");
        call.accepted(3.1, "t_1");
        let (_, effects) = call.step(3.1 + CHECK_SECS, |_| {});
        assert_eq!(effects, [Effect::Check]);
        let (events, effects) = call.step(14.0, |m| m.running(None, 13.2));
        assert_eq!(events[0].state, CallState::Listening);
        assert_eq!(effects, [Effect::Fetch("t_1".into())]);
        // An answer older than the news does not end a turn.
        call.says(20.0, "And?");
        call.accepted(20.5, "t_2");
        call.step(20.6, |m| m.running(None, 20.4));
        assert_eq!(call.machine.state(), CallState::Thinking);
    }

    #[test]
    fn a_turn_that_ended_before_its_send_answered_is_over() {
        let mut call = Call::new();
        call.says(3.0, "Why?");
        call.step(3.2, |m| m.turn_ended("t_1", Some("rate limited".into())));
        call.accepted(3.3, "t_1");
        assert_eq!(call.machine.state(), CallState::Listening);
    }

    #[test]
    fn an_old_message_is_not_read_aloud() {
        let mut call = Call::new();
        let (events, effects) = call.step(1.0, |m| {
            m.message(Message {
                fresh: false,
                ..message("e_0", "t_0", "An older reply.", true)
            });
        });
        assert!(events.is_empty() && effects.is_empty());
    }

    #[test]
    fn what_was_heard_is_told_by_its_end() {
        let mut call = Call::new();
        call.says(3.0, "Why?");
        call.accepted(3.1, "t_1");
        let long = "one two three four five six seven eight nine ten ".repeat(4);
        let text = format!("{}. {}. {}. Mo", long.trim(), long.trim(), long.trim());
        call.writes(4.0, "e_1", "t_1", &text, false);
        call.sound(4.1, 0, 1.0);
        call.sound(4.2, 1, 1.0);
        call.sound(4.3, 2, 1.0);
        let (_, effects) = call.step(8.0, |m| m.said("Stop.", None));
        let Effect::Send {
            heard: Some(heard), ..
        } = &effects[1]
        else {
            panic!("{effects:?}");
        };
        assert!(heard.starts_with('…') && heard.ends_with("ten."));
        assert!(heard.chars().count() <= HEARD_CHARS + 1);
    }
}
