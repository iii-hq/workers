//! What a column means. A board names its columns as it likes; the screens,
//! the counts and the landing need to know which of them is work not started,
//! work going on, work to be checked and work done.
//!
//! A column says so itself with `stage` in the configuration. One that does
//! not is worked out from its place: see [`Stages::of_columns`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::Column;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// Not started.
    Todo,
    /// Being done.
    Doing,
    /// Done by whoever did it, waiting to be checked.
    Review,
    Done,
    /// Given up: out of every count.
    Canceled,
}

impl Stage {
    pub const ALL: [Self; 5] = [
        Self::Todo,
        Self::Doing,
        Self::Review,
        Self::Done,
        Self::Canceled,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Review => "review",
            Self::Done => "done",
            Self::Canceled => "canceled",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        Self::ALL
            .into_iter()
            .find(|stage| stage.name().eq_ignore_ascii_case(name))
    }

    /// Work that is still to be done: neither done nor canceled.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Todo | Self::Doing | Self::Review)
    }

    /// Work that has begun, or is over.
    pub fn is_started(self) -> bool {
        matches!(self, Self::Doing | Self::Review | Self::Done)
    }
}

/// The stage of every column of a board, by column id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stages(Vec<(String, Stage)>);

/// A column's id or label without its case, spaces, `_` and `-`: `In review`,
/// `in_review` and `IN-REVIEW` are one name.
fn plain(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, ' ' | '_' | '-'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn named(column: &Column, names: &[&str]) -> bool {
    [&column.id, &column.label]
        .into_iter()
        .any(|name| names.contains(&plain(name).as_str()))
}

impl Stages {
    /// Each column's own `stage`, or the one its place gives it:
    /// - `done` and `canceled` are the two columns the configuration names;
    /// - the first of the others is `todo`, and so is one named `todo` with
    ///   everything to its left;
    /// - the last one before `done` is `review` when it is named so, or when
    ///   two or more stand between `todo` and `done`;
    /// - the rest is `doing`.
    pub fn of_columns(columns: &[Column], done: &str, canceled: Option<&str>) -> Self {
        let fixed = |column: &Column| {
            column.stage.or_else(|| {
                if column.id == done {
                    Some(Stage::Done)
                } else if Some(column.id.as_str()) == canceled {
                    Some(Stage::Canceled)
                } else {
                    None
                }
            })
        };
        let open: Vec<usize> = (0..columns.len())
            .filter(|index| fixed(&columns[*index]).is_none_or(Stage::is_open))
            .collect();
        let end = columns
            .iter()
            .position(|column| fixed(column) == Some(Stage::Done))
            .unwrap_or(columns.len());
        // The last column that is work not started; the first open one is, whatever its name.
        let start = open
            .iter()
            .copied()
            .filter(|index| *index < end)
            .rfind(|index| {
                let column = &columns[*index];
                column.stage == Some(Stage::Todo)
                    || (column.stage.is_none() && named(column, &["todo"]))
            })
            .or_else(|| open.first().copied());
        let between: Vec<usize> = open
            .iter()
            .copied()
            .filter(|index| start.is_none_or(|start| *index > start) && *index < end)
            .collect();
        let review = between
            .last()
            .copied()
            .filter(|last| between.len() > 1 || named(&columns[*last], &["review", "inreview"]));
        Self(
            columns
                .iter()
                .enumerate()
                .map(|(index, column)| {
                    let stage = fixed(column).unwrap_or(if Some(index) == review {
                        Stage::Review
                    } else if start.is_some_and(|start| index <= start) {
                        Stage::Todo
                    } else {
                        Stage::Doing
                    });
                    (column.id.clone(), stage)
                })
                .collect(),
        )
    }

    /// The stage of a ticket's status. A status that names no column any more
    /// (the column was removed) is work not started: it stays in the counts.
    pub fn of(&self, status: &str) -> Stage {
        self.known(status).unwrap_or(Stage::Todo)
    }

    /// The stage of a column the board has now.
    pub fn known(&self, status: &str) -> Option<Stage> {
        self.0
            .iter()
            .find(|(id, _)| id == status)
            .map(|(_, stage)| *stage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `id` or `id=stage` per column.
    fn stages(columns: &[&str], done: &str, canceled: Option<&str>) -> Vec<&'static str> {
        let columns: Vec<Column> = columns
            .iter()
            .map(|entry| {
                let (id, stage) = entry
                    .split_once('=')
                    .map_or((*entry, None), |(id, stage)| (id, Stage::parse(stage)));
                Column {
                    id: id.into(),
                    label: id.into(),
                    stage,
                }
            })
            .collect();
        let found = Stages::of_columns(&columns, done, canceled);
        columns
            .iter()
            .map(|column| found.of(&column.id).name())
            .collect()
    }

    #[test]
    fn a_column_without_a_stage_has_the_one_of_its_place() {
        let (done, canceled) = ("done", Some("canceled"));
        for (columns, expected) in [
            // The default board.
            (
                vec![
                    "backlog",
                    "todo",
                    "in_progress",
                    "in_review",
                    "done",
                    "canceled",
                ],
                vec!["todo", "todo", "doing", "review", "done", "canceled"],
            ),
            // One column between: work, unless its name says it is a review.
            (vec!["todo", "wip", "done"], vec!["todo", "doing", "done"]),
            (
                vec!["todo", "In Review", "done"],
                vec!["todo", "review", "done"],
            ),
            // None between, and none after `todo` at all.
            (vec!["open", "done"], vec!["todo", "done"]),
            (vec!["done"], vec!["done"]),
            (vec!["done", "canceled"], vec!["done", "canceled"]),
            // Two unnamed columns: the last one before done is the review.
            (
                vec!["ideas", "build", "check", "done"],
                vec!["todo", "doing", "review", "done"],
            ),
            // Everything left of `todo` is not started either.
            (
                vec!["inbox", "triage", "To-do", "doing", "review", "done"],
                vec!["todo", "todo", "todo", "doing", "review", "done"],
            ),
            // The canceled column first does not take the first one's place.
            (
                vec!["canceled", "backlog", "build", "done"],
                vec!["canceled", "todo", "doing", "done"],
            ),
            // After `done`, by the rule: a person who means something else says it.
            (
                vec!["todo", "wip", "done", "shipped"],
                vec!["todo", "doing", "done", "doing"],
            ),
            (
                vec!["todo", "wip", "done", "shipped=done"],
                vec!["todo", "doing", "done", "done"],
            ),
            // What a column says of itself wins, and counts for its neighbours.
            (
                vec!["a", "b=todo", "c", "d", "done"],
                vec!["todo", "todo", "doing", "review", "done"],
            ),
            (
                vec!["todo", "build", "test=doing", "done"],
                vec!["todo", "doing", "doing", "done"],
            ),
        ] {
            assert_eq!(stages(&columns, done, canceled), expected, "{columns:?}");
        }
    }

    #[test]
    fn a_status_of_no_column_is_work_not_started() {
        let columns = [Column {
            id: "done".into(),
            label: "Done".into(),
            stage: None,
        }];
        let found = Stages::of_columns(&columns, "done", None);
        assert_eq!(found.of("gone"), Stage::Todo);
        assert_eq!(found.known("gone"), None);
        assert_eq!(Stage::parse(" Review "), Some(Stage::Review));
        assert_eq!(Stage::parse("shipped"), None);
    }
}
