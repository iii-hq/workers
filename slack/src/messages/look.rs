//! How far one conversation has been read, and what is new in the next page.
//!
//! `conversations.history` gives the newest messages first and leaves out the
//! replies in threads; `conversations.replies` gives a thread's oldest first.
//! So a [`Look`] keeps three things besides the newest message it has read:
//! the stretches a full page left unread, the edits it has seen on the last
//! page, and the threads whose newest reply it has not read yet.
//!
//! Slack's `ts` is seconds and microseconds with a fixed number of digits, so
//! two of them compare as text.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Slack's search lists a message some time after it was written, so one a
/// little older than the newest found may still be new.
const SEARCH_LAG_SECS: i64 = 900;

/// More unread stretches than this are not kept: the oldest go first.
const MAX_GAPS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Look {
    /// Where the reading began. Nothing older is ever new.
    pub since: String,
    /// The newest message read.
    pub top: String,
    /// Stretches still to read, `(after, before)`, both exclusive.
    #[serde(default)]
    pub gaps: Vec<(String, String)>,
    /// The edit last seen on each message of the newest page.
    #[serde(default)]
    pub edits: BTreeMap<String, String>,
    /// The newest reply read in each thread of the newest page.
    #[serde(default)]
    pub replies: BTreeMap<String, String>,
    /// Threads with replies still to read, by the newest one Slack names.
    #[serde(default)]
    pub owed: BTreeMap<String, String>,
    /// What a search found lately, as `channel:ts`, by `ts`.
    #[serde(default)]
    pub found: BTreeMap<String, String>,
}

/// A message that is new, or known and edited since.
#[derive(Debug, Clone, PartialEq)]
pub struct News {
    pub raw: Value,
    pub edited: bool,
    /// Found by asking for what is for the person behind the user token.
    pub theirs: bool,
}

pub fn text<'a>(message: &'a Value, field: &str) -> Option<&'a str> {
    message.get(field)?.as_str().filter(|s| !s.is_empty())
}

pub fn edit_ts(message: &Value) -> Option<&str> {
    text(message.get("edited")?, "ts")
}

fn ts(message: &Value) -> &str {
    text(message, "ts").unwrap_or_default()
}

fn fresh(message: &Value) -> News {
    News {
        raw: message.clone(),
        edited: false,
        theirs: false,
    }
}

impl Look {
    /// Reads from `now` (a Slack `ts`) on.
    pub fn from(now: &str) -> Self {
        Self {
            since: now.to_string(),
            top: now.to_string(),
            ..Self::default()
        }
    }

    /// The newest page of a conversation.
    pub fn newest(&mut self, page: &[Value], has_more: bool) -> Vec<News> {
        let mut news = Vec::new();
        for message in page {
            let (at, edit) = (ts(message), edit_ts(message));
            if at > self.top.as_str() {
                news.push(fresh(message));
            } else if edit.is_some_and(|edit| {
                edit > self.since.as_str() && self.edits.get(at).is_none_or(|seen| seen != edit)
            }) {
                news.push(News {
                    edited: true,
                    ..fresh(message)
                });
            }
        }
        let oldest = page.iter().map(ts).min().unwrap_or_default();
        if has_more && oldest > self.top.as_str() {
            self.gaps.push((self.top.clone(), oldest.to_string()));
            if self.gaps.len() > MAX_GAPS {
                self.gaps.remove(0);
            }
        }
        if let Some(newest) = page.iter().map(ts).max()
            && newest > self.top.as_str()
        {
            self.top = newest.to_string();
        }
        self.edits = page
            .iter()
            .filter_map(|m| Some((ts(m).to_string(), edit_ts(m)?.to_string())))
            .collect();
        self.note_threads(page);
        let on_page = |thread: &String| page.iter().any(|m| ts(m) == thread);
        let owed = &self.owed;
        self.replies
            .retain(|thread, _| on_page(thread) || owed.contains_key(thread));
        news
    }

    /// A page of the stretch `gap`; what is left of it stays to be read.
    pub fn stretch(&mut self, gap: &(String, String), page: &[Value], has_more: bool) -> Vec<News> {
        self.gaps.retain(|g| g != gap);
        let inside: Vec<&Value> = page
            .iter()
            .filter(|m| ts(m) > gap.0.as_str() && ts(m) < gap.1.as_str())
            .collect();
        if has_more && let Some(oldest) = inside.iter().map(|m| ts(m)).min() {
            self.gaps.push((gap.0.clone(), oldest.to_string()));
        }
        self.note_threads(page);
        inside.into_iter().map(fresh).collect()
    }

    /// Where to read `thread` of this conversation from.
    pub fn replies_after(&self, thread: &str) -> String {
        self.replies.get(thread).unwrap_or(&self.since).clone()
    }

    /// Replies of `thread`, one of this conversation's.
    pub fn thread(&mut self, thread: &str, page: &[Value], has_more: bool) -> Vec<News> {
        let after = self.replies_after(thread);
        let news = replies_newer_than(&after, thread, page);
        let mut read = news
            .iter()
            .map(|n| ts(&n.raw))
            .max()
            .unwrap_or(&after)
            .to_string();
        // A page without anything new cannot get further, whatever Slack says is left.
        if !has_more || news.is_empty() {
            // The newest reply Slack named may be deleted by now.
            read = self.owed.remove(thread).into_iter().fold(read, String::max);
        }
        self.replies.insert(thread.to_string(), read);
        news
    }

    /// Replies of the thread this look follows by itself.
    pub fn own_thread(&mut self, thread: &str, page: &[Value]) -> Vec<News> {
        let news = replies_newer_than(&self.top, thread, page);
        if let Some(newest) = news.iter().map(|n| ts(&n.raw)).max() {
            self.top = newest.to_string();
        }
        news
    }

    /// Whether a match, or a message beside one, is new to this look.
    pub fn is_new(&self, channel: &str, message: &Value) -> bool {
        ts(message) > self.since.as_str() && !self.found.contains_key(&found_id(channel, message))
    }

    /// Messages of `channel` beside a match, of which Slack's search lists only
    /// one when several lie close together.
    pub fn beside(&mut self, channel: &str, messages: &[&Value]) -> Vec<News> {
        let mut news = Vec::new();
        for message in messages {
            if self.is_new(channel, message) {
                let id = found_id(channel, message);
                self.found.insert(id, ts(message).to_string());
                if ts(message) > self.top.as_str() {
                    self.top = ts(message).to_string();
                }
                news.push(fresh(message));
            }
        }
        news
    }

    /// The matches of a search. Each names its conversation itself.
    pub fn search(&mut self, matches: &[&Value]) -> Vec<News> {
        let mut news = Vec::new();
        for found in matches {
            let channel = text(&found["channel"], "id").unwrap_or_default();
            news.extend(self.beside(channel, &[*found]));
        }
        news
    }

    /// Everything was asked for since `known` was the newest message found:
    /// what Slack lists only now from long before it is not waited for.
    pub fn searched(&mut self, known: &str) {
        let floor = earlier(known, SEARCH_LAG_SECS).max(std::mem::take(&mut self.since));
        self.found.retain(|_, at| *at > floor);
        self.since = floor;
    }

    /// Goes back to where `other` had got to, wherever that is less far, so
    /// that what either has not read is read for both. Whoever hears of a
    /// message skips one they know.
    pub fn back_to(&mut self, other: &Self) {
        let threads: BTreeSet<&String> = self.replies.keys().chain(other.replies.keys()).collect();
        self.replies = threads
            .into_iter()
            .map(|thread| {
                let after = self.replies_after(thread).min(other.replies_after(thread));
                (thread.clone(), after)
            })
            .collect();
        if other.since < self.since {
            self.since.clone_from(&other.since);
        }
        if other.top < self.top {
            self.top.clone_from(&other.top);
        }
        for gap in &other.gaps {
            if !self.gaps.contains(gap) {
                self.gaps.push(gap.clone());
            }
        }
        for (thread, latest) in &other.owed {
            let owed = self.owed.entry(thread.clone()).or_default();
            if *owed < *latest {
                owed.clone_from(latest);
            }
        }
        self.found.retain(|id, _| other.found.contains_key(id));
    }

    fn note_threads(&mut self, page: &[Value]) {
        for message in page {
            let Some(latest) = text(message, "latest_reply") else {
                continue;
            };
            if latest > self.replies_after(ts(message)).as_str() {
                self.owed
                    .insert(ts(message).to_string(), latest.to_string());
            }
        }
    }
}

fn found_id(channel: &str, message: &Value) -> String {
    format!("{channel}:{}", ts(message))
}

/// A Slack `ts` some seconds before another.
pub fn earlier(ts: &str, seconds: i64) -> String {
    let whole = ts.split('.').next().and_then(|s| s.parse::<i64>().ok());
    format!("{}.000000", whole.unwrap_or_default() - seconds)
}

/// Slack puts the message a thread hangs on in front of every page of it.
fn replies_newer_than(after: &str, thread: &str, page: &[Value]) -> Vec<News> {
    page.iter()
        .filter(|m| ts(m) > after && ts(m) != thread)
        .map(fresh)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(n: u32) -> String {
        format!("1700000{n:03}.000000")
    }

    fn message(n: u32) -> Value {
        json!({ "type": "message", "user": "U1", "ts": at(n) })
    }

    fn new(news: Vec<News>) -> Vec<String> {
        news.iter().map(|n| ts(&n.raw).to_string()).collect()
    }

    #[test]
    fn only_what_came_after_the_start_is_new_and_only_once() {
        let mut look = Look::from(&at(10));
        assert_eq!(new(look.newest(&[message(11), message(9)], true)), [at(11)]);
        assert!(look.newest(&[message(11), message(9)], true).is_empty());
        assert!(
            look.gaps.is_empty(),
            "the page reached what was read before"
        );
    }

    #[test]
    fn what_a_full_page_leaves_out_is_read_afterwards() {
        let mut look = Look::from(&at(10));
        look.newest(&[message(20), message(19)], true);
        let gap = look.gaps[0].clone();
        assert_eq!(gap, (at(10), at(19)));
        assert_eq!(
            new(look.stretch(&gap, &[message(18), message(17)], true)),
            [at(18), at(17)]
        );
        let gap = look.gaps[0].clone();
        assert_eq!(gap, (at(10), at(17)));
        assert_eq!(new(look.stretch(&gap, &[message(16)], false)), [at(16)]);
        assert!(look.gaps.is_empty());
        assert_eq!(look.top, at(20));
    }

    #[test]
    fn an_edit_is_new_once_and_one_from_before_the_start_never() {
        let mut look = Look::from(&at(10));
        let edited = |n: u32, edit: u32| {
            let mut m = message(n);
            m["edited"] = json!({ "user": "U1", "ts": at(edit) });
            m
        };
        assert!(look.newest(&[edited(5, 7)], false).is_empty());
        let news = look.newest(&[edited(5, 12)], false);
        assert_eq!(news.len(), 1);
        assert!(news[0].edited);
        assert!(look.newest(&[edited(5, 12)], false).is_empty());
        assert_eq!(look.newest(&[edited(5, 13)], false).len(), 1);
    }

    #[test]
    fn a_reply_in_a_recent_thread_is_owed_until_it_is_read() {
        let mut look = Look::from(&at(10));
        let parent = |latest: u32| {
            let mut m = message(3);
            m["latest_reply"] = json!(at(latest));
            m
        };
        look.newest(&[parent(8)], false);
        assert!(
            look.owed.is_empty(),
            "a reply from before the start is not new"
        );
        look.newest(&[parent(14)], false);
        assert_eq!(look.owed.keys().collect::<Vec<_>>(), [&at(3)]);
        // Slack repeats the parent in front of the replies.
        let news = look.thread(&at(3), &[parent(14), message(12)], true);
        assert_eq!(new(news), [at(12)]);
        assert_eq!(look.owed.len(), 1, "there is more of it");
        assert_eq!(
            new(look.thread(&at(3), &[parent(14), message(14)], false)),
            [at(14)]
        );
        assert!(look.owed.is_empty());
        look.newest(&[parent(14)], false);
        assert!(look.owed.is_empty(), "read replies are not owed again");
    }

    #[test]
    fn a_thread_that_answers_nothing_new_is_not_asked_for_ever() {
        let mut look = Look::from(&at(10));
        look.owed.insert(at(3), at(14));
        assert!(look.thread(&at(3), &[message(3)], true).is_empty());
        assert!(look.owed.is_empty());
    }

    #[test]
    fn a_search_finds_what_slack_lists_late_and_nothing_twice() {
        let mut look = Look::from(&at(10));
        let found = |n: u32| json!({ "channel": { "id": "C1" }, "user": "U1", "ts": at(n) });
        assert_eq!(new(look.search(&[&found(30), &found(5)])), [at(30)]);
        assert_eq!(new(look.search(&[&found(30), &found(20)])), [at(20)]);
        assert!(look.search(&[&found(30), &found(20)]).is_empty());
        look.search(&[&json!({ "channel": { "id": "C1" }, "ts": "1700002000.000000" })]);
        assert_eq!(look.since, at(10), "other questions are still to be asked");
        look.searched("1700002000.000000");
        assert!(
            look.search(&[&found(30), &found(20)]).is_empty(),
            "too long ago to be listed late"
        );
        assert_eq!(look.found.len(), 1);
    }

    #[test]
    fn what_lies_beside_a_match_is_new_once_and_not_a_match_again() {
        let mut look = Look::from(&at(10));
        let found = |n: u32| json!({ "channel": { "id": "C1" }, "ts": at(n) });
        look.search(&[&found(30)]);
        let beside = [&message(9), &message(29), &message(30)];
        assert_eq!(new(look.beside("C1", &beside)), [at(29)]);
        assert!(look.beside("C1", &beside).is_empty());
        assert!(look.search(&[&found(29)]).is_empty());
        assert_eq!(new(look.beside("C2", &[&message(29)])), [at(29)]);
    }

    #[test]
    fn going_back_reads_what_either_had_not_and_changes_nothing_between_equals() {
        let mut one = Look::from(&at(10));
        one.top = at(30);
        one.replies = BTreeMap::from([(at(3), at(28)), (at(4), at(12))]);
        one.found = BTreeMap::from([("C1:1".into(), at(1)), ("C1:2".into(), at(2))]);
        let mut other = Look::from(&at(5));
        other.top = at(20);
        other.replies = BTreeMap::from([(at(4), at(18)), (at(6), at(19))]);
        other.gaps = vec![(at(7), at(9))];
        other.owed = BTreeMap::from([(at(6), at(20))]);
        other.found = BTreeMap::from([("C1:2".into(), at(2))]);

        let mut both = one.clone();
        both.back_to(&other);
        assert_eq!((&both.since, &both.top), (&at(5), &at(20)));
        // Nobody had read thread 3 for the other, nor thread 6 for the one.
        let replies = [(at(3), at(5)), (at(4), at(12)), (at(6), at(10))];
        assert_eq!(both.replies, BTreeMap::from(replies));
        assert_eq!((&both.gaps, &both.owed), (&other.gaps, &other.owed));
        assert_eq!(both.found, other.found);
        let mut same = both.clone();
        same.back_to(&both);
        assert_eq!(same, both);
        one.back_to(&both);
        assert_eq!(one, both, "nothing goes forward");
    }

    #[test]
    fn a_thread_followed_by_itself_moves_on_with_its_replies() {
        let mut look = Look::from(&at(10));
        let page = [message(3), message(11), message(12)];
        assert_eq!(new(look.own_thread(&at(3), &page)), [at(11), at(12)]);
        assert!(look.own_thread(&at(3), &page).is_empty());
    }
}
