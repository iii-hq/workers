//! Short texts for a repository besides the commit message: a branch's name and
//! a stash's message.
//!
//! Each function brings its kind of text to `router::draft`, which has the
//! model and the person's style, and passes the caller's material on.
//! It stores nothing, and what it writes is only returned.
//!
//! The rules and the clean-up of a branch's name are adapted from T3 Code
//! (`textGenerationPrompts.ts`, `packages/shared/src/git.ts`), Copyright (c)
//! 2026 T3 Tools Inc., MIT License; see NOTICE.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::commit_draft::{Failed, draft};
use super::scm::{MessageChange, Router, clean_message, fail, strip_quotes};

/// `text` was empty or whitespace.
pub const CODE_EMPTY_TEXT: &str = "EMPTY_TEXT";
/// No `router::draft`: no router runs, or an older one.
pub const CODE_NO_WRITER: &str = "NO_WRITER";

/// A kind of text, and the function that writes it.
pub struct Kind {
    pub function: &'static str,
    pub description: &'static str,
    id: &'static str,
    label: &'static str,
    /// What a good one is. The router says itself how to answer.
    rules: &'static str,
    /// How much of the material is read.
    max_input_chars: usize,
    clean: fn(&str) -> String,
}

pub static KINDS: [Kind; 2] = [
    Kind {
        function: "shell::scm::branch-name",
        description: "Console-only: write a name for a git branch from `text`, which says what \
                      the branch is for. Returns { text, model }; the name is a valid one, but \
                      may be taken.",
        id: "branch",
        label: "Branch name",
        rules: "One valid git branch name and nothing else, for the work the material shows.
Short and specific: 2 to 6 words in lowercase English letters, joined by hyphens.
When the material lists recent branch names of the repository, follow their style, such as a prefix and a slash. Never repeat one of them. Without such a list, use no prefix.",
        max_input_chars: 12_000,
        clean: branch_name,
    },
    Kind {
        function: "shell::scm::stash-message",
        description: "Console-only: write the message of a git stash from `text`, the changes it \
                      sets aside. Returns { text, model }.",
        id: "stash",
        label: "Stash message",
        rules: "One line of at most 60 characters that lets the person recognize these unfinished changes in a list weeks later.
Name what was being worked on, not the files and not that it is a stash. No period at the end.",
        max_input_chars: 12_000,
        clean: one_line,
    },
];

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TextRequest {
    /// The material, such as a diff or commit subjects. What the text says
    /// comes from here only. Of a long one, the start and the end are read.
    pub text: String,
    /// Where the text belongs, from general to specific, such as
    /// `["project:prj_1", "repo:owner/name"]`: the router's `writing`
    /// settings for these count.
    #[serde(default)]
    pub scope: Option<Vec<String>>,
    /// A text to change instead of writing a new one.
    #[serde(default)]
    pub previous: Option<String>,
    /// What to do with `previous`; ignored without one.
    #[serde(default)]
    pub change: Option<MessageChange>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct TextResponse {
    pub text: String,
    /// The model that wrote it.
    pub model: String,
}

impl Kind {
    /// The router finds the kind in the engine's list of functions.
    pub fn metadata(&self) -> Value {
        json!({
            "internal": true,
            "writing_kind": {
                "id": self.id,
                "label": self.label,
                "instructions": self.rules,
                "max_input_chars": self.max_input_chars,
            },
        })
    }

    pub async fn write(
        &self,
        router: &dyn Router,
        req: TextRequest,
    ) -> Result<TextResponse, Error> {
        if req.text.trim().is_empty() {
            return Err(fail(
                CODE_EMPTY_TEXT,
                "text is empty: there is nothing to write about",
            ));
        }
        let mut payload = json!({ "kind": self.id, "text": req.text });
        if let Some(scope) = req.scope.filter(|scope| !scope.is_empty()) {
            payload["scope"] = json!(scope);
        }
        if let Some(previous) = req.previous.filter(|text| !text.trim().is_empty()) {
            payload["previous"] = json!(previous);
            if let Some(change) = req.change {
                payload["change"] = json!(change);
            }
        }
        let written = draft(router, payload).await.map_err(|failed| match failed {
            Failed::NoWriter => fail(
                CODE_NO_WRITER,
                "llm-router isn't running or is too old to write this: start or update it, or write \
                 the text yourself",
            ),
            Failed::With(error) => error,
        })?;
        let text = (self.clean)(&clean_message(&written.text));
        if text.is_empty() {
            return Err(super::commit_draft::no_text());
        }
        Ok(TextResponse {
            text,
            model: written.model,
        })
    }
}

/// The first line that says something, without quotes around it.
fn one_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    let line = line.unwrap_or_default().trim_end_matches('.');
    // Only a pair: "Rework `fetchUser`" ends with a quote of its own.
    let inner = line
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .filter(|inner| !inner.contains('`'));
    let line = inner.unwrap_or_else(|| strip_quotes(line));
    line.trim_end_matches('.').to_string()
}

const MAX_BRANCH_CHARS: usize = 64;

/// What git takes as a branch's name. Empty when nothing is left, such as of a
/// name in another script.
fn branch_name(text: &str) -> String {
    let mut name = String::new();
    for c in one_line(text).chars() {
        let c = match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '/' | '_' | '.' => c,
            '\'' | '"' | '`' => continue,
            _ => '-',
        };
        // Two separators in a row are one, the first; a part of the name
        // can't begin with one.
        if is_separator(c) && name.chars().next_back().is_none_or(is_separator) {
            continue;
        }
        name.push(c);
        if name.len() == MAX_BRANCH_CHARS {
            break;
        }
    }
    // Git keeps this ending for its own files, and `HEAD` for itself.
    let name = name
        .trim_end_matches(is_separator)
        .replace(".lock", "-lock");
    if name == "HEAD" { String::new() } else { name }
}

fn is_separator(c: char) -> bool {
    matches!(c, '/' | '-' | '_' | '.')
}

#[cfg(test)]
#[path = "texts_tests.rs"]
mod tests;
