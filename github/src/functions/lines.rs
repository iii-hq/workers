//! A comment on lines of a pull request's diff: as GitHub takes it, or by the
//! line as a page has it, the same for every service
//! (docs/sops/items-for-pages.md).

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::writes::whole_commit;
use crate::reads::gh::failure;

/// Which file of a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum Side {
    Left,
    Right,
}

/// A line of a diff, or several. An added one has `new_line`, a removed one
/// `old_line`, one that is only shown for context both.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct On {
    /// The file, by the name it has now.
    pub path: String,
    /// Its name before, when it moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// The line in the file before the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_line: Option<u64>,
    /// The line in the file after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_line: Option<u64>,
    /// The first line, when there are several: `old_line` or `new_line` is
    /// then the last one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_old_line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_new_line: Option<u64>,
    /// True of a thread whose lines are gone: these are then the ones it was
    /// written on, and nothing new can be written there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outdated: Option<bool>,
    /// The newest commit when this was read.
    pub head_sha: String,
    /// Which diff these lines are of, where the commit alone does not say it: a
    /// pull request that goes into another branch has other old lines. Opaque:
    /// it goes back as it came.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// A comment on lines of a pull request's diff: `path` and `line`, or `on`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct LineComment {
    /// File the comment is on. Required without `on`.
    pub path: Option<String>,
    /// Its line, in the new file (or in the old one, with `side: LEFT`). It
    /// has to be in the diff. Required without `on`.
    pub line: Option<u64>,
    /// `RIGHT` for the new file (default), `LEFT` for the old one.
    pub side: Option<Side>,
    /// First line, for a comment on several.
    pub start_line: Option<u64>,
    /// In place of the four above: the line as `github::items::files` or
    /// `github::items::read` gave it, with its `head_sha` and `version`. The
    /// review fails with `version_needed` without a `version`, with
    /// `head_moved` when there is a newer commit, and with `base_moved` when
    /// the pull request goes into another branch by now.
    pub on: Option<On>,
    /// Comment body (markdown).
    pub body: String,
}

/// The number of a line, in the file of that side.
type Line = (u64, Side);

fn refused(why: &str) -> Error {
    failure("invalid_comment", format!("{why} Nothing was sent."))
}

impl On {
    /// The last line, and the first one when there are several, each with its
    /// side. GitHub counts a line that did not change to the new file.
    fn lines(&self) -> Result<(Line, Option<Line>), Error> {
        let new = |line: Option<u64>| line.map(|line| (line, Side::Right));
        let old = |line: Option<u64>| line.map(|line| (line, Side::Left));
        if self.outdated == Some(true) {
            return Err(refused("The lines in `on` are no longer in the diff."));
        }
        let last = new(self.new_line).or(old(self.old_line));
        let last = last.ok_or_else(|| refused("`on` takes `new_line`, `old_line` or both."))?;
        let (from_new, from_old) = (new(self.start_new_line), old(self.start_old_line));
        // On the same side where it has one there.
        let first = match last.1 {
            Side::Right => from_new.or(from_old),
            Side::Left => from_old.or(from_new),
        };
        Ok((last, first.filter(|first| *first != last)))
    }
}

impl LineComment {
    /// As GitHub's REST API takes it.
    fn sent(&self) -> Result<Value, Error> {
        let own = self.path.is_some()
            || self.line.is_some()
            || self.side.is_some()
            || self.start_line.is_some();
        let Some(on) = &self.on else {
            let (Some(path), Some(line)) = (&self.path, self.line) else {
                return Err(refused("A comment takes `path` and `line`, or `on`."));
            };
            let mut sent = json!({ "path": path, "line": line, "body": self.body });
            if let Some(side) = self.side {
                sent["side"] = json!(side);
            }
            if let Some(start) = self.start_line {
                sent["start_line"] = json!(start);
            }
            return Ok(sent);
        };
        if own {
            let why = "A comment takes `on`, or `path` and `line`, and not both.";
            return Err(refused(why));
        }
        let ((line, side), first) = on.lines()?;
        if on.version.is_none() {
            return Err(failure(
                "version_needed",
                "`on` has no `version`, so nothing says which diff its line is of. Send `on` as `github::items::files` gave it, with its `head_sha` and `version`. Nothing was sent.",
            ));
        }
        let mut sent = json!({ "path": on.path, "line": line, "side": side, "body": self.body });
        if let Some((line, side)) = first {
            sent["start_line"] = json!(line);
            sent["start_side"] = json!(side);
        }
        Ok(sent)
    }
}

/// `comments` as GitHub's REST API takes them.
pub(crate) fn sent(comments: &[LineComment]) -> Result<Vec<Value>, Error> {
    comments.iter().map(LineComment::sent).collect()
}

/// The commits that the lines of `comments` were read at, by their whole ids.
pub(crate) fn read_at(comments: &[LineComment]) -> Result<Vec<String>, Error> {
    let mut all = Vec::new();
    for on in comments.iter().filter_map(|c| c.on.as_ref()) {
        all.extend(whole_commit("on.head_sha", Some(&on.head_sha))?);
    }
    Ok(all)
}

/// Whether one of `comments` is on a line of another diff: of the pull request
/// while it went into another branch than `base`.
pub(crate) fn is_of_another(comments: &[LineComment], base: &str) -> bool {
    let mut of = comments.iter().filter_map(|c| c.on.as_ref());
    of.any(|on| on.version.as_deref() != Some(base))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(comment: Value) -> Result<Value, Error> {
        serde_json::from_value::<LineComment>(comment)
            .unwrap()
            .sent()
    }

    fn on(lines: Value) -> Value {
        let mut on = json!({ "path": "b.ts", "old_path": "a.ts", "head_sha": "9f2c1ab",
            "version": "main" });
        on.as_object_mut()
            .unwrap()
            .extend(lines.as_object().unwrap().clone());
        json!({ "on": on, "body": "Why?" })
    }

    #[test]
    fn a_line_as_a_page_has_it_goes_to_its_side() {
        for (lines, wants) in [
            // Added, removed, and shown for context.
            (
                json!({ "new_line": 9 }),
                json!({ "line": 9, "side": "RIGHT" }),
            ),
            (
                json!({ "old_line": 7 }),
                json!({ "line": 7, "side": "LEFT" }),
            ),
            (
                json!({ "old_line": 7, "new_line": 9 }),
                json!({ "line": 9, "side": "RIGHT" }),
            ),
            // Several, on the side of the last one.
            (
                json!({ "new_line": 9, "start_new_line": 6, "start_old_line": 4 }),
                json!({ "line": 9, "side": "RIGHT", "start_line": 6, "start_side": "RIGHT" }),
            ),
            (
                json!({ "old_line": 7, "start_new_line": 6, "start_old_line": 4 }),
                json!({ "line": 7, "side": "LEFT", "start_line": 4, "start_side": "LEFT" }),
            ),
            // From a removed line to an added one, as GitHub's own page can.
            (
                json!({ "new_line": 9, "start_old_line": 4 }),
                json!({ "line": 9, "side": "RIGHT", "start_line": 4, "start_side": "LEFT" }),
            ),
            // The first is the last.
            (
                json!({ "new_line": 9, "start_new_line": 9 }),
                json!({ "line": 9, "side": "RIGHT" }),
            ),
        ] {
            let mut sent = one(on(lines.clone())).unwrap();
            let sent = sent.as_object_mut().unwrap();
            assert_eq!(sent.remove("path"), Some(json!("b.ts")));
            assert_eq!(sent.remove("body"), Some(json!("Why?")));
            assert_eq!(Value::Object(sent.clone()), wants, "{lines}");
        }
    }

    #[test]
    fn a_comment_says_its_line_in_one_way() {
        let mut both = on(json!({ "new_line": 9 }));
        both["line"] = json!(9);
        for (comment, says) in [
            (json!({ "path": "a.ts", "body": "?" }), "`path` and `line`"),
            (json!({ "line": 9, "body": "?" }), "`path` and `line`"),
            (json!({ "body": "?" }), "`path` and `line`"),
            (both, "not both"),
            (on(json!({})), "`new_line`"),
            (on(json!({ "new_line": 9, "outdated": true })), "no longer"),
        ] {
            let Err(Error::Remote { code, message, .. }) = one(comment.clone()) else {
                panic!("{comment} was taken");
            };
            assert_eq!(code, "invalid_comment");
            assert!(message.contains(says), "{message}");
        }
    }

    #[test]
    fn a_line_says_which_diff_it_is_of() {
        let mut comment = on(json!({ "new_line": 9 }));
        let taken: LineComment = serde_json::from_value(comment.clone()).unwrap();
        assert!(!is_of_another(std::slice::from_ref(&taken), "main"));
        assert!(is_of_another(&[taken], "release"));
        comment["on"].as_object_mut().unwrap().remove("version");
        let Err(Error::Remote { code, message, .. }) = one(comment) else {
            panic!("a line of no diff was taken");
        };
        assert_eq!(code, "version_needed");
        assert!(message.contains("`github::items::files`"), "{message}");
        assert!(message.ends_with("Nothing was sent."), "{message}");
    }
}
