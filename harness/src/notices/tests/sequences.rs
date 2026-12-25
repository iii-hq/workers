//! Many made-up sequences: devices come, go silent and come back, notices settle,
//! the phone says each of its answers, goes away and comes back, the harness
//! restarts, also between writing something down and doing it, and the clock is
//! set back. The seed is fixed, so a failure is the same one the next time.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

const SEQUENCES: u64 = 3_000;
const STEPS: usize = 40;
const DEVICES: [&str; 3] = ["d0", "d1", "d2"];
const CHATS: [&str; 3] = ["a", "b", "c"];
const PAUSES: [i64; 9] = [
    500,
    2 * SECOND,
    5 * SECOND,
    11 * SECOND,
    31 * SECOND,
    61 * SECOND,
    125 * SECOND,
    10 * MINUTE,
    3 * HOUR,
];
/// How long ago a device that says something was used.
const AGO: [i64; 3] = [0, 30 * SECOND, 10 * MINUTE];

/// Xorshift: enough to make things up.
struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

struct Story {
    w: World,
    dice: Dice,
    waits: BTreeMap<&'static str, Items>,
    asked: i64,
    /// Approvals and permissions are questions here.
    plain: bool,
    /// The latest it ever was.
    latest: i64,
    /// Up to here the log was looked at.
    seen: usize,
    /// What a console that hears every change has.
    known: BTreeMap<String, Notice>,
    pending: Vec<phone::Call>,
    /// What rang on a console that said so.
    rang: BTreeSet<Told>,
    /// What the phone was sent, or may have been.
    sent: BTreeSet<Told>,
    /// The turns that are done and rang on a console that said so, or on the
    /// phone; and those the phone is being asked to ring for.
    heard: Turns,
    asking: BTreeMap<Told, Turns>,
}

/// A notice, and a revision of it.
type Told = (String, u64);
/// Conversations, and when their turn ended.
type Turns = BTreeSet<(String, i64)>;

impl Story {
    fn new(number: u64, plain: bool) -> Self {
        Self {
            w: world(),
            dice: Dice(number.wrapping_mul(0x9E37_79B9_7F4A_7C15).max(1)),
            waits: BTreeMap::new(),
            asked: 0,
            plain,
            latest: 0,
            seen: 0,
            known: BTreeMap::new(),
            pending: Vec::new(),
            rang: BTreeSet::new(),
            sent: BTreeSet::new(),
            heard: Turns::new(),
            asking: BTreeMap::new(),
        }
    }

    /// The turns that are done which notice `id` tells of; none for any other.
    fn turns(&self, id: &str) -> Turns {
        let of_this = self.w.state.open.iter().filter(|open| open.notice.id == id);
        let ends = of_this.flat_map(|open| &open.ends);
        ends.map(|(chat, end)| (chat.clone(), *end)).collect()
    }

    /// One sound for what is done: on a console or on the phone.
    fn is_news(&self, turns: &Turns) -> bool {
        let told = |turn: &(String, i64)| {
            self.heard.contains(turn) || self.asking.values().any(|t| t.contains(turn))
        };
        turns.is_empty() || !turns.iter().all(told)
    }

    /// What rang does not again for the same news, nor is it sent again for the
    /// same revision, whatever happened since. And who heard every change knows
    /// what the harness would answer.
    fn look(&mut self) {
        for (at, action) in self.w.log[self.seen..].iter().cloned() {
            match &action {
                Action::Show { notice, .. } => {
                    self.is_in_order(notice, false);
                    self.known.insert(notice.id.clone(), notice.clone());
                }
                Action::TakeBack { notice } => {
                    self.is_in_order(notice, true);
                    self.known.remove(&notice.id);
                }
                Action::Phone(_) => {}
            }
            match action {
                Action::Show {
                    notice,
                    ring: Some(device),
                    ..
                } => {
                    let turns = self.turns(&notice.id);
                    let told = (notice.id.clone(), notice.news);
                    assert!(
                        !self.rang.contains(&told),
                        "rang twice, at {at}: {notice:?}"
                    );
                    assert!(self.is_news(&turns), "told already, at {at}: {notice:?}");
                    if self.w.awake.contains(&device.as_str()) {
                        self.rang.insert(told);
                        self.heard.extend(turns);
                    }
                }
                Action::Phone(call) => {
                    let told = (call.id.clone(), call.revision);
                    if call.op == Op::Send {
                        let turns = self.turns(&call.id);
                        assert!(!self.sent.contains(&told), "sent twice, at {at}: {call:?}");
                        assert!(self.is_news(&turns), "told already, at {at}: {call:?}");
                        self.asking.insert(told, turns);
                    }
                    self.pending.push(call);
                }
                _ => {}
            }
        }
        self.seen = self.w.log.len();
        for notice in self.w.state.notices() {
            assert_eq!(notice.asks.is_some(), notice.kind == Kind::NeedsYou);
            let known = self.known.get(&notice.id);
            let known = known.map(|known| (known.asks, known.news, known.revision));
            let is = (notice.asks, notice.news, notice.revision);
            assert_eq!(known, Some(is), "{notice:?}");
        }
    }

    /// `news` is a revision that was there, never an earlier one than before. It
    /// rises with the revision that brings it, and not when the notice goes.
    fn is_in_order(&self, notice: &Notice, goes: bool) {
        assert!(notice.news <= notice.revision, "{notice:?}");
        match self.known.get(&notice.id).map(|known| known.news) {
            Some(before) if before != notice.news => {
                let rises = before < notice.news && notice.news == notice.revision;
                assert!(rises && !goes, "after {before}: {notice:?}");
            }
            Some(_) => {}
            None => assert!(!goes, "nobody knows it: {notice:?}"),
        }
    }

    fn say(&mut self, event: Event) {
        self.w.hear(event);
        self.look();
    }

    fn time_passes(&mut self, by: i64) {
        let until = self.w.now + by;
        // One timer after the other, to see what each of them did.
        while let Some(due) = self.w.state.next_due().filter(|due| *due <= T0 + until) {
            let at = self.w.now.max(due - T0);
            self.w.at(at);
            self.look();
        }
        self.w.at(until);
        self.look();
    }

    fn waiting(&self) -> Vec<(String, Items)> {
        CHATS
            .iter()
            .map(|chat| {
                let items = self.waits.get(chat).cloned().unwrap_or_default();
                ((*chat).to_owned(), items)
            })
            .collect()
    }

    fn tell_waits(&mut self) {
        for (chat, items) in self.waiting() {
            self.say(Event::Waits { chat, items });
        }
    }

    fn one_more(&mut self, chat: &'static str, kind: ItemKind) {
        self.asked += 1;
        let (id, raised_at) = (format!("q{}", self.asked), T0 + self.w.now);
        let kind = if self.plain { as_question(kind) } else { kind };
        let items = self.waits.entry(chat).or_default();
        items.insert(id, Waiting { kind, raised_at });
    }

    /// The phone answers the oldest call.
    fn answer(&mut self, answer: Answer) {
        let call = self.pending.remove(0);
        if call.op == Op::Send {
            let told = (call.id.clone(), call.revision);
            let turns = self.asking.remove(&told).unwrap_or_default();
            if answer == Answer::Sent {
                self.heard.extend(turns);
            }
            if answer != Answer::Refused {
                self.sent.insert(told);
            }
        }
        self.say(Event::Phone {
            id: call.id,
            call: (call.op, call.revision),
            answer,
        });
    }

    fn present(&mut self, device: &str, ago: i64, chats: &[&str]) {
        self.w.present(device, ago, chats);
        self.look();
    }

    /// The answers that were on their way never come. Now and then the state is
    /// lost with the process.
    fn restart(&mut self) {
        self.pending.clear();
        self.sent
            .extend(std::mem::take(&mut self.asking).into_keys());
        let waits = self.waiting();
        if self.dice.below(8) == 0 {
            self.latest = self.latest.max(self.w.now) + SECOND;
            self.w.now = self.latest;
            let index = self.waits.values();
            self.w.state = State::unknown_past(index, T0 + self.w.now);
        }
        // They ask what is open then.
        let open = self.w.state.notices().into_iter();
        self.known = open.map(|notice| (notice.id.clone(), notice)).collect();
        self.w.restart_with(waits);
        self.look();
        for device in self.w.awake.clone() {
            let ago = self.dice.pick(&AGO);
            self.present(device, ago, &[]);
        }
    }

    /// `chat` is done and that is told, and the phone may answer.
    fn done(&mut self, chat: &str) {
        self.w.ended(chat, Kind::Done);
        self.look();
        self.time_passes(4_100);
        let answer = match self.dice.below(4) {
            0 => Answer::Sent,
            1 => Answer::Refused,
            2 => Answer::Unknown,
            _ => return,
        };
        if !self.pending.is_empty() {
            self.answer(answer);
        }
    }

    /// The harness writes down what it is about to do, and is gone.
    fn lost(&mut self, event: Event) {
        let mut state = std::mem::take(&mut self.w.state);
        state.rules = self.w.rules;
        self.w.state = decide(state, event, T0 + self.w.now).0;
    }

    fn step(&mut self) {
        let what = self.dice.below(20);
        let chat = self.dice.pick(&CHATS);
        let device = self.dice.pick(&DEVICES);
        match what {
            0..=2 => {
                let pause = self.dice.pick(&PAUSES);
                self.time_passes(pause);
            }
            3 | 4 => {
                if what == 3 && !self.w.awake.contains(&device) {
                    self.w.awake.push(device);
                    self.w.awake.sort_unstable();
                }
                let ago = self.dice.pick(&AGO);
                let on_screen = usize::from(self.dice.below(2) == 0);
                self.present(device, ago, &[chat][..on_screen]);
            }
            5 => self.w.awake.retain(|awake| *awake != device),
            6 => {
                self.w.awake.retain(|awake| *awake != device);
                self.w.gone(device);
                self.look();
            }
            7 | 8 => {
                let kind = match self.dice.below(4) {
                    0 => ItemKind::RelayFailed,
                    1 => ItemKind::Approval,
                    2 => ItemKind::Permission,
                    _ => ItemKind::Question,
                };
                self.one_more(chat, kind);
                self.tell_waits();
            }
            9 => {
                if self.dice.below(2) == 0 {
                    self.waits.remove(chat);
                } else if let Some(items) = self.waits.get_mut(chat) {
                    items.pop_first();
                }
                self.waits.retain(|_, items| !items.is_empty());
                self.tell_waits();
            }
            10 => {
                let kind = self.dice.pick(&[Kind::Done, Kind::Failed, Kind::Limit]);
                self.w.ended(chat, kind);
                self.look();
            }
            11 => {
                let (chat, at) = (chat.to_owned(), T0 + self.w.now);
                let event = match self.dice.below(2) {
                    0 => Event::Started { chat, at },
                    _ => Event::Wrote { chat, at },
                };
                self.say(event);
            }
            12 => {
                if !self.pending.is_empty() {
                    let answers = [Answer::Sent, Answer::Refused, Answer::Unknown];
                    let answer = self.dice.pick(&answers);
                    self.answer(answer);
                }
            }
            13 => {
                let choices = [PhoneChoice::Off, PhoneChoice::NeedsYou, PhoneChoice::All];
                self.w.rules = PhoneRules {
                    wants: self.dice.pick(&choices),
                    there: self.dice.below(2) == 0,
                    quiet: self.dice.below(3) == 0,
                };
            }
            14 => {
                if self.dice.below(2) == 0 {
                    self.one_more(chat, ItemKind::Approval);
                    let items = self.waits[chat].clone();
                    let chat = chat.to_owned();
                    self.lost(Event::Waits { chat, items });
                    self.w.now += 2 * SECOND;
                    self.lost(Event::Tick);
                }
                self.restart();
            }
            15 => {
                let by = self.dice.pick(&[SECOND, 5 * MINUTE, 2 * HOUR]);
                self.latest = self.latest.max(self.w.now);
                self.w.set_back(by);
                let asking = self.asking.values_mut();
                for turns in asking.chain([&mut self.heard]) {
                    *turns = std::mem::take(turns)
                        .into_iter()
                        .map(|(chat, end)| (chat, end - by))
                        .collect();
                }
                self.look();
            }
            16 | 17 => {
                // Two things wait, and one of them is settled.
                self.one_more(chat, ItemKind::Approval);
                let approval = format!("q{}", self.asked);
                self.one_more(chat, ItemKind::Question);
                self.tell_waits();
                let pauses = [2 * SECOND, 5 * SECOND, 61 * SECOND, 125 * SECOND];
                let pause = self.dice.pick(&pauses);
                self.time_passes(pause);
                if let Some(items) = self.waits.get_mut(chat) {
                    items.remove(&approval);
                }
                self.tell_waits();
                let pause = self.dice.pick(&pauses);
                self.time_passes(pause);
            }
            _ => {
                // One is told, another joins it and is opened before anybody
                // hears of it.
                let at = CHATS.iter().position(|other| *other == chat).unwrap_or(0);
                let other = CHATS[(at + 1) % CHATS.len()];
                self.done(chat);
                self.done(other);
                let (chat, at) = (other.to_owned(), T0 + self.w.now);
                self.say(Event::Wrote { chat, at });
                let pause = self.dice.pick(&[2 * SECOND, 21 * SECOND, 61 * SECOND]);
                self.time_passes(pause);
            }
        }
    }

    /// A console is there and says what it shows: nothing that waits is told to
    /// nobody.
    fn somebody_is_there(&mut self) {
        self.w.awake = vec!["d0"];
        for _ in 0..6 {
            while !self.pending.is_empty() {
                self.answer(Answer::Unknown);
            }
            self.present("d0", 0, &[]);
            let pause = self.dice.pick(&[25 * SECOND, 45 * SECOND, 125 * SECOND]);
            self.time_passes(pause);
        }
        let state = &self.w.state;
        for (chat, items) in &self.waits {
            let open = state.needs_you(chat).expect("a notice of what waits");
            let is_one = |item: &Waiting| as_question(item.kind) != item.kind;
            let asks = match items.values().any(is_one) {
                true => Asks::Approval,
                false => Asks::Input,
            };
            assert_eq!(state.open[open].notice.asks, Some(asks), "{items:?}");
        }
        for (at, open) in state.open.iter().enumerate() {
            let told = !open.out || !state.nobody_heard(at);
            assert!(told, "told to nobody: {open:?}");
        }
    }

    /// All is settled, and three days go by: nothing is left.
    fn all_is_settled(&mut self) {
        self.waits.clear();
        self.tell_waits();
        for _ in 0..12 {
            while !self.pending.is_empty() {
                self.answer(Answer::Sent);
            }
            self.time_passes(6 * HOUR);
        }
        self.say(Event::Tick);
        let state = &self.w.state;
        let nothing = state.open.is_empty()
            && state.phone.is_empty()
            && state.waits.is_empty()
            && state.told.is_empty()
            && state.patience.is_empty()
            && state.ended.is_empty()
            && state.devices.is_empty();
        assert!(nothing, "something is left: {state:?}");
    }
}

/// An approval or a permission as a question; the others as they are.
fn as_question(kind: ItemKind) -> ItemKind {
    match kind {
        ItemKind::Approval | ItemKind::Permission => ItemKind::Question,
        other => other,
    }
}

/// All that rang, showed and went, and when, without what a console only learns
/// silently of something that needs the person, and without the revisions. Of the
/// `news` is left whether it is the same as before.
fn told(log: &[(i64, Action)]) -> Vec<(i64, Action)> {
    let mut told = log.to_vec();
    told.retain(|(_, action)| {
        !matches!(action, Action::Show { notice, ring: None, all: false }
            if notice.kind == Kind::NeedsYou)
    });
    let mut all_news = Vec::new();
    for (_, action) in &mut told {
        match action {
            Action::Show { notice, .. } | Action::TakeBack { notice } => {
                let news = (std::mem::take(&mut notice.id), notice.news);
                let before = all_news.iter().position(|known| *known == news);
                notice.news = before.unwrap_or(all_news.len()) as u64;
                all_news.push(news);
                notice.revision = 0;
                notice.asks = None;
            }
            Action::Phone(call) => {
                call.id.clear();
                call.revision = 0;
                for item in call.items.iter_mut().flatten() {
                    item.kind = as_question(item.kind);
                }
            }
        }
    }
    told
}

/// Each is run a second time with nothing but questions: what a notice asks for
/// changes nothing about who is told, and when.
#[test]
fn whatever_happens_it_is_told_once_and_then_forgotten() {
    for number in 1..=SEQUENCES {
        let run = std::panic::catch_unwind(|| {
            let [with, without] = [false, true].map(|plain| {
                let mut story = Story::new(number, plain);
                for _ in 0..STEPS {
                    story.step();
                }
                story.somebody_is_there();
                story.all_is_settled();
                told(&story.w.log)
            });
            assert_eq!(with, without);
        });
        assert!(run.is_ok(), "in sequence {number}");
    }
}
