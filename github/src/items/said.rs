//! What can be done with one thing that somebody said: a comment, a review, a
//! thread on the code, an answer in it.

use serde_json::json;

use super::can::{Action, Blocked, Of};
use super::talk::Room;
use crate::functions::{attention, comments, pulls};
use crate::reads::item::{Entry, Thread, ThreadComment};

/// The reactions of `github::comment::react`, for a person.
pub(super) const REACTIONS: [(&str, &str); 8] = [
    ("thumbs_up", "Thumbs up"),
    ("thumbs_down", "Thumbs down"),
    ("laugh", "Laugh"),
    ("hooray", "Hooray"),
    ("confused", "Confused"),
    ("heart", "Heart"),
    ("rocket", "Rocket"),
    ("eyes", "Eyes"),
];

/// A comment or a review, as the other read has it.
struct Said<'a> {
    node_id: &'a str,
    can_edit: bool,
    can_delete: bool,
    body: &'a str,
    cut: bool,
}

fn said(c: &Said, room: &Room) -> Vec<Action> {
    let this = json!({ "repo": room.repo, "number": room.number, "node_id": c.node_id });
    let to = |action: &str, id: &str| {
        let silenced = room.silenced.clone();
        Action::new(action, id)
            .with(this.clone())
            .blocked_by(silenced)
    };
    // What it says goes along, so that no other one is meant.
    let was = json!({ "was": c.body });
    let mut all = Vec::new();
    if c.can_edit {
        let mut edit = to("edit", comments::EDIT_ID).with(was.clone());
        if c.cut {
            edit = edit.blocked_by(Some(Blocked::new("It is too long to be read whole here.")));
        }
        all.push(edit.needs("body", "Text", true));
    }
    if c.can_delete {
        all.push(to("delete", comments::DELETE_ID).with(was).asks());
    }
    // Without the names, which the item's own `react` has: this one is there
    // for each of a thousand comments.
    let react = to("react", comments::REACT_ID).needs("reaction", "Reaction", true);
    let react = react.values(&REACTIONS);
    all.push(react.takes("on", "Give it, or take it back", true, Of::Boolean));
    all
}

/// With an entry of the conversation: a comment or a review.
pub(super) fn on_entry(e: &Entry, room: &Room) -> Vec<Action> {
    let Some(node_id) = e.node_id.as_deref() else {
        return Vec::new();
    };
    let what = Said {
        node_id,
        can_edit: e.can_edit,
        can_delete: e.can_delete,
        body: e.body.as_deref().unwrap_or_default(),
        cut: e.cut,
    };
    said(&what, room)
}

/// With an answer in a thread.
pub(super) fn on_answer(c: &ThreadComment, room: &Room) -> Vec<Action> {
    let Some(node_id) = c.node_id.as_deref() else {
        return Vec::new();
    };
    let what = Said {
        node_id,
        can_edit: c.can_edit,
        can_delete: c.can_delete,
        body: &c.body,
        cut: c.cut,
    };
    said(&what, room)
}

/// With a thread: answer it, resolve it or open it again, and what can be done
/// with its first comment, which is its text.
pub(super) fn on_thread(t: &Thread, room: &Room) -> Vec<Action> {
    let this = json!({ "repo": room.repo, "number": room.number });
    let answer = Action::new("comment", attention::REPLY_ID)
        .with(this.clone())
        .with(json!({ "comment_id": t.comment_id }))
        .needs("body", "Answer", true)
        .blocked_by(room.no_review.clone());
    let mut all = vec![answer];
    if let Some(node_id) = t.node_id.as_deref().filter(|_| t.can_turn) {
        let input = json!({ "node_id": node_id, "path": t.path, "resolved": !t.resolved });
        let turn = Action::new("resolve", pulls::RESOLVE_ID).with(this);
        // It can be the last thing that auto-merge waits for.
        all.push(turn.with(input).asks_if(room.auto_merge && !t.resolved));
    }
    let first = t.comments.first();
    all.extend(first.into_iter().flat_map(|c| on_answer(c, room)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reaction_is_one_that_the_function_takes() {
        for (id, _) in REACTIONS {
            let taken = serde_json::from_value::<comments::Reaction>(json!(id));
            assert!(taken.is_ok(), "{id}");
        }
    }
}
