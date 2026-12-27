//! One conversation, thread or person that is read: what to ask Slack for next
//! and what its answer means.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::ask::Refusal;
use super::look::{Look, News, earlier, text};
use super::search::{Question, Theirs, mentions, takes_part, thread_of};
use crate::httpio::now_unix;

/// Between two looks at one conversation, when the pace leaves room.
pub const INTERVAL: Duration = Duration::from_secs(15);
/// The same while the bridge is on: Slack then sends what the app subscribes
/// to where the bot is a member, and the reading finds the rest.
pub const BESIDE_EVENTS: Duration = Duration::from_secs(300);
/// Between two searches with one question.
const SEARCH_INTERVAL: Duration = Duration::from_secs(30);
/// Several matches this close together may be listed as one.
const CLOSE_SECS: i64 = 300;
/// More conversations than this are not read for what lies beside a match.
const MAX_BESIDE: usize = 20;
/// After failed reads: 15 s, 30 s, 1 min … up to this.
const MAX_BACKOFF: Duration = Duration::from_secs(900);
/// Slack gives at most 15 to an app under its lower limit, whatever is asked.
const PAGE: u32 = 50;
/// The most Slack gives of a thread at once, to see who takes part in it.
const WHOLE_THREAD: u32 = 1000;

pub const HISTORY: &str = "conversations.history";
pub const REPLIES: &str = "conversations.replies";
pub const SEARCH: &str = "search.messages";

/// At most one request of `method` in this time: 20 a minute for reading and
/// 10 for searching, half or less of what Slack allows (50 and 20), so a chat
/// that uses the same workspace is not refused because of this worker.
pub fn distance(method: &str) -> Duration {
    Duration::from_secs(if method == SEARCH { 6 } else { 3 })
}

/// What is read as one thing.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    Channel {
        workspace: String,
        channel: String,
        /// Not to be read as the person when the bot cannot: a watch that does
        /// not say so.
        bot_only: bool,
    },
    Thread {
        workspace: String,
        channel: String,
        thread_ts: String,
        bot_only: bool,
    },
    /// What one person writes, wherever the user token can read.
    Person { workspace: String, user: String },
    /// What others write to the person behind the user token, wherever that is.
    ForMe { workspace: String },
}

impl Place {
    pub fn workspace(&self) -> &str {
        match self {
            Self::Channel { workspace, .. }
            | Self::Thread { workspace, .. }
            | Self::Person { workspace, .. }
            | Self::ForMe { workspace } => workspace,
        }
    }

    pub fn channel(&self) -> Option<&str> {
        match self {
            Self::Channel { channel, .. } | Self::Thread { channel, .. } => Some(channel),
            Self::Person { .. } | Self::ForMe { .. } => None,
        }
    }

    pub fn bot_only(&self) -> bool {
        match self {
            Self::Channel { bot_only, .. } | Self::Thread { bot_only, .. } => *bot_only,
            Self::Person { .. } | Self::ForMe { .. } => false,
        }
    }
}

/// A conversation, or one thread of it, that a search found something in.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Beside {
    pub channel: String,
    pub thread_ts: Option<String>,
}

/// What to read of it.
#[derive(Debug, Clone)]
struct Around {
    from: String,
    to: String,
    theirs: Theirs,
    /// Matches that are for the person only if they take part in the thread.
    waiting: Vec<Value>,
}

/// Asking everything there is to ask of the search once.
#[derive(Debug)]
struct Round {
    /// The newest message found before it.
    known: String,
    /// All questions are answered. What lies beside the matches may be unread.
    asked: bool,
}

/// Slack's no to reading a conversation, by the token that got it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub method: &'static str,
    pub bot: Option<String>,
    pub person: Option<String>,
}

/// How the reading of one place stands.
#[derive(Debug)]
pub struct Reading {
    pub look: Look,
    /// Reads that failed in a row.
    pub failures: u32,
    /// How many of them Slack itself refused. A service that is down, or a
    /// machine without a network, says nothing about the conversation.
    pub refusals: u32,
    pub last_error: Option<String>,
    /// Kept until a read works, also while Slack is down in between.
    pub refused: Option<Refused>,
    /// Why the bot could not read it, while the person is asked.
    bot_refused: Option<String>,
    /// Whether anything was read yet.
    pub looked: bool,
    /// The thread is deleted.
    pub gone: bool,
    /// The bot is not in the conversation, the person is.
    pub use_user_token: bool,
    /// When to look for something new again.
    pub due: Instant,
    /// Nothing is read before this, after a failure.
    pub not_before: Instant,
    /// The last read. What it left over has waited since then.
    read_at: Instant,
    /// Where a search found something, to read what it may have left out.
    beside: BTreeMap<Beside, Around>,
    /// Of the two questions for what is for the person, the second is next.
    second: bool,
    round: Option<Round>,
    /// Why a thread could not be read to see whether the person takes part.
    pub unchecked: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Newest,
    Stretch((String, String)),
    Thread(String),
    OwnThread,
    Search(Question),
    Beside(Beside),
}

impl Job {
    pub fn method(&self) -> &'static str {
        match self {
            Self::Newest | Self::Stretch(_) => HISTORY,
            Self::Thread(_) | Self::OwnThread => REPLIES,
            Self::Search(_) => SEARCH,
            Self::Beside(beside) => match beside.thread_ts {
                Some(_) => REPLIES,
                None => HISTORY,
            },
        }
    }
}

impl Reading {
    pub fn new(look: Look, now: Instant) -> Self {
        Self {
            look,
            failures: 0,
            refusals: 0,
            last_error: None,
            refused: None,
            bot_refused: None,
            looked: false,
            gone: false,
            use_user_token: false,
            due: now,
            not_before: now,
            read_at: now,
            beside: BTreeMap::new(),
            second: false,
            round: None,
            unchecked: None,
        }
    }

    /// The question for what is new in `place`.
    fn newest(&self, place: &Place) -> Job {
        match place {
            Place::Channel { .. } => Job::Newest,
            Place::Thread { .. } => Job::OwnThread,
            Place::Person { user, .. } => Job::Search(Question::By(user.clone())),
            Place::ForMe { .. } if self.second => Job::Search(Question::MentionsMe),
            Place::ForMe { .. } => Job::Search(Question::WithMe),
        }
    }

    /// What to ask Slack next, each with when it became due.
    pub fn jobs(&self, place: &Place, now: Instant) -> Vec<(Instant, Job)> {
        if now < self.not_before {
            return Vec::new();
        }
        let mut jobs = Vec::new();
        if now >= self.due {
            jobs.push((self.due, self.newest(place)));
        }
        jobs.extend(
            self.look
                .gaps
                .last()
                .map(|gap| (self.read_at, Job::Stretch(gap.clone()))),
        );
        jobs.extend(
            self.look
                .owed
                .keys()
                .next()
                .map(|t| (self.read_at, Job::Thread(t.clone()))),
        );
        // A thread that a match waits for goes first.
        let beside = self.beside.iter();
        let beside = beside.min_by_key(|(_, around)| around.waiting.is_empty());
        jobs.extend(beside.map(|(b, _)| (self.read_at, Job::Beside(b.clone()))));
        jobs
    }

    /// Reads only the threads a match waits for, not what else lies beside one.
    pub fn leave_out_extras(&mut self) {
        self.beside.retain(|_, around| !around.waiting.is_empty());
        self.end_round();
    }

    /// Only once all of a round is read: an older message may still be found.
    fn end_round(&mut self) {
        if self.beside.is_empty()
            && let Some(round) = self.round.take_if(|round| round.asked)
        {
            self.look.searched(&round.known);
        }
    }

    /// Slack does not let `beside` be read. Matches that waited for it are not
    /// told: nothing says that they are for the person.
    pub fn give_up(&mut self, beside: &Beside, why: &Refusal) {
        let Some(around) = self.beside.remove(beside) else {
            return;
        };
        if !around.waiting.is_empty() && why.is_about_access() {
            self.unchecked = Some(why.to_string());
        }
        let waiting: Vec<&Value> = around.waiting.iter().collect();
        self.look.beside(&beside.channel, &waiting);
        self.end_round();
    }

    /// Slack's search lists only one of several matches close together, and
    /// does not say which. So where it found something, the conversation is
    /// read too, again and again while the match is recent. A match that `waits`
    /// is told once its thread says that the person takes part.
    fn note_beside(&mut self, question: &Question, found: &Value, waits: bool) {
        let (Some(channel), Some(ts)) = (text(&found["channel"], "id"), text(found, "ts")) else {
            return;
        };
        let recent = ts > earlier(&now_unix().to_string(), CLOSE_SECS).as_str();
        let is_new = self.look.is_new(channel, found);
        if ts <= self.look.since.as_str() || !(recent || is_new) {
            return;
        }
        let beside = Beside {
            channel: channel.to_string(),
            thread_ts: thread_of(found).map(str::to_string),
        };
        let (from, to) = (earlier(ts, CLOSE_SECS), earlier(ts, -CLOSE_SECS));
        let theirs = question.theirs(found);
        let around = self.beside.entry(beside).or_insert_with(|| Around {
            from: from.clone(),
            to: to.clone(),
            theirs,
            waiting: Vec::new(),
        });
        around.theirs = around.theirs.max(theirs);
        let known = around.waiting.iter().any(|m| text(m, "ts") == Some(ts));
        if waits && is_new && !known {
            around.waiting.push(found.clone());
        }
        if from < around.from {
            around.from = from;
        }
        if to > around.to {
            around.to = to;
        }
        if self.beside.len() > MAX_BESIDE {
            let all = self.beside.iter();
            let first = all.min_by_key(|(_, a)| (!a.waiting.is_empty(), a.to.clone()));
            let first = first.map(|(beside, _)| beside.clone());
            let gone = first.and_then(|beside| self.beside.remove(&beside));
            if gone.is_some_and(|around| !around.waiting.is_empty()) {
                // The next round finds its matches again.
                self.round = None;
            }
        }
    }

    /// Forgets what failed so far, for somebody who asks only now.
    pub fn start_over(&mut self, now: Instant) {
        self.failures = 0;
        self.refusals = 0;
        self.last_error = None;
        self.not_before = now;
    }

    /// Reads at once from where `look` had got to, for a watch that had got
    /// less far than who else has this place read.
    pub fn go_back(&mut self, look: &Look, now: Instant) {
        self.look.back_to(look);
        // Its end would skip what is searched for again.
        self.round = None;
        self.start_over(now);
        self.due = now;
    }

    pub fn failed(&mut self, now: Instant, why: &Refusal) {
        self.failures += 1;
        self.refusals += u32::from(matches!(why, Refusal::Refused(_)));
        let wait = INTERVAL * 2u32.saturating_pow(self.failures.min(10) - 1);
        self.not_before = now + wait.min(MAX_BACKOFF);
        self.last_error = Some(why.to_string());
    }

    /// The bot may not read it, so the person is asked next.
    pub fn ask_the_person(&mut self, why: &Refusal) {
        self.use_user_token = true;
        self.bot_refused = Some(why.to_string());
    }

    /// Slack said no to `method`, and nobody else is left to ask.
    pub fn refuse(&mut self, method: &'static str, code: &str, has_bot: bool) {
        let as_person = self.use_user_token || !has_bot;
        let code = Some(code.to_string());
        let (bot, person) = match as_person {
            true => (self.bot_refused.take(), code),
            false => (code, None),
        };
        self.refused = Some(Refused {
            method,
            bot,
            person,
        });
        // By the next time somebody may have invited the bot.
        self.use_user_token = false;
    }

    /// `job` worked. What another method was refused stays, unless there is
    /// nothing left to ask it for.
    fn worked(&mut self, job: &Job) {
        let nothing_owed = *job == Job::Newest && self.look.owed.is_empty();
        self.refused
            .take_if(|refused| refused.method == job.method() || nothing_owed);
    }

    /// What is new in Slack's answer. `me` is the person behind the user token.
    pub fn take(
        &mut self,
        job: &Job,
        place: &Place,
        answer: &Value,
        now: Instant,
        next: Duration,
        me: &str,
    ) -> Vec<News> {
        let none = Vec::new();
        let listed = match job {
            Job::Search(_) => &answer["messages"]["matches"],
            _ => &answer["messages"],
        };
        let page = listed.as_array().unwrap_or(&none);
        let more = answer["has_more"] == true;
        self.looked = true;
        self.failures = 0;
        self.refusals = 0;
        self.last_error = None;
        self.read_at = now;
        let for_me = matches!(place, Place::ForMe { .. });
        let mut news = match (job, place) {
            (Job::Newest, _) => {
                self.due = now + next;
                self.look.newest(page, more)
            }
            (Job::Stretch(gap), _) => self.look.stretch(gap, page, more),
            (Job::Thread(thread), _) => self.look.thread(thread, page, more),
            (Job::OwnThread, Place::Thread { thread_ts, .. }) => {
                self.gone = is_deleted(thread_ts, page);
                let news = self.look.own_thread(thread_ts, page);
                // A full page of a long thread: go on where it ended.
                self.due = if more && !news.is_empty() {
                    now
                } else {
                    now + next
                };
                news
            }
            (Job::OwnThread, _) => Vec::new(),
            (Job::Search(question), _) => {
                if !self.second && self.round.is_none() {
                    self.round = Some(Round {
                        known: self.look.top.clone(),
                        asked: false,
                    });
                }
                let mut matches: Vec<&Value> = Vec::new();
                for found in page {
                    let answers = question.is_answered_by(found, me);
                    if answers != Some(false) {
                        self.note_beside(question, found, answers.is_none());
                    }
                    if answers == Some(true) {
                        matches.push(found);
                    }
                }
                // Two questions in turns.
                self.second = for_me && !self.second;
                if let Some(round) = &mut self.round {
                    round.asked |= !self.second;
                }
                self.due = now + SEARCH_INTERVAL / if for_me { 2 } else { 1 };
                self.look.search(&matches)
            }
            (Job::Beside(beside), _) => {
                let around = self.beside.remove(beside);
                let (theirs, waiting) = around.map_or((Theirs::Mentions, Vec::new()), |around| {
                    (around.theirs, around.waiting)
                });
                let all = match theirs {
                    Theirs::Mentions => false,
                    Theirs::IfTheyTakePart => {
                        self.unchecked = None;
                        takes_part(page, me)
                    }
                    Theirs::All => true,
                };
                let mut messages: Vec<&Value> = page.iter().collect();
                messages.retain(|message| match place {
                    Place::Person { user, .. } => text(message, "user") == Some(user.as_str()),
                    // Slack puts the message a thread hangs on in front of it.
                    _ => {
                        let answer = beside.thread_ts.is_none() || thread_of(message).is_some();
                        (all && answer) || mentions(message, me)
                    }
                });
                let mut news = self.look.beside(&beside.channel, &messages);
                // Known now either way: Slack's search lists them again.
                let waiting: Vec<&Value> = waiting.iter().collect();
                let waited = self.look.beside(&beside.channel, &waiting);
                if all {
                    news.extend(waited);
                }
                news
            }
        };
        self.end_round();
        self.worked(job);
        for news in &mut news {
            news.theirs = for_me;
        }
        news
    }

    pub fn params(&self, job: &Job, place: &Place, me: &str) -> Value {
        let mut params = match place {
            Place::Channel { channel, .. } => json!({ "channel": channel, "limit": PAGE }),
            Place::Thread {
                channel, thread_ts, ..
            } => {
                json!({ "channel": channel, "limit": PAGE, "ts": thread_ts, "oldest": self.look.top })
            }
            Place::Person { .. } | Place::ForMe { .. } => json!({}),
        };
        match job {
            Job::Stretch((after, before)) => {
                params["oldest"] = json!(after);
                params["latest"] = json!(before);
            }
            Job::Thread(thread) => {
                params["ts"] = json!(thread);
                params["oldest"] = json!(self.look.replies_after(thread));
            }
            Job::Search(question) => {
                params = json!({ "query": question.query(me), "sort": "timestamp", "count": PAGE });
            }
            Job::Beside(beside) => {
                params = json!({ "channel": beside.channel, "limit": PAGE, "inclusive": true });
                if let Some(thread_ts) = &beside.thread_ts {
                    params["ts"] = json!(thread_ts);
                }
                if let Some(around) = self.beside.get(beside) {
                    params["latest"] = json!(around.to);
                    match around.theirs {
                        Theirs::IfTheyTakePart => params["limit"] = json!(WHOLE_THREAD),
                        Theirs::Mentions | Theirs::All => params["oldest"] = json!(around.from),
                    }
                }
            }
            Job::Newest | Job::OwnThread => {}
        }
        params
    }
}

/// Whether the message a thread hangs on is deleted: Slack leaves a tombstone in
/// front of the replies.
pub fn is_deleted(thread_ts: &str, page: &[Value]) -> bool {
    page.iter().any(|message| {
        text(message, "subtype") == Some("tombstone") && text(message, "ts") == Some(thread_ts)
    })
}

#[cfg(test)]
#[path = "reading_tests.rs"]
mod tests;
