//! `session::tool-output::report` — what cutting old tool output would free.
//!
//! It reads every chat, applies the rules of [`crate::cleanup`] and reports
//! what they would let go. It writes and deletes nothing. Only the nightly
//! pass deletes, while it is switched on ([`crate::nightly`]); the report says
//! so, and how the last one went.
//!
//! The report also counts a chat whose file has a line that is no JSON, by what
//! could be read of it. The pass leaves such a chat alone, and one with a
//! question card nobody closed. So it can cut less than the report counts.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use super::mention::rfc3339_from_ms;
use crate::cleanup::{DAY_MS, LIMITS, MIN_TRANSCRIPT_BYTES, Rule, Skip, Survey};
use crate::error::SessionError;

pub const FUNCTION_ID: &str = "session::tool-output::report";

/// How many chats [`ToolOutputReportResponse::largest`] names.
pub const LARGEST_CHATS: usize = 10;

/// How many functions [`ToolOutputReportResponse::unlisted_by_function`]
/// names.
pub const LARGEST_FUNCTIONS: usize = 10;

/// Takes no arguments.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ToolOutputReportRequest {}

/// Tool results whose output would go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OutputAmount {
    pub results: u64,
    /// What their content and details take in the files. A short note would
    /// stay in the place of each.
    pub bytes: u64,
}

impl OutputAmount {
    pub(crate) fn count(&mut self, bytes: u64) {
        self.results += 1;
        self.bytes += bytes;
    }
}

/// Results by the rule that would let them go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OutputByRule {
    /// The chat was compacted past them more than 2 days ago.
    pub compacted: OutputAmount,
    /// Their chat has been idle for more than 30 days, a sub-agent's for
    /// more than 2.
    pub idle: OutputAmount,
}

/// Chats left out, by reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SkippedChats {
    /// A turn runs, or waits for an approval.
    pub working: u64,
    /// The chat waits for the person's answer.
    pub awaiting_answer: u64,
    /// A chat above it works or waits for an answer.
    pub parent_busy: u64,
    /// The chat of an end-to-end test.
    pub e2e: u64,
    /// The file could not be read, or holds something this version does not
    /// know.
    pub unreadable: u64,
    /// Deleted while this ran.
    pub gone: u64,
}

impl SkippedChats {
    fn count(&mut self, skip: Skip) {
        *match skip {
            Skip::Working => &mut self.working,
            Skip::AwaitingAnswer => &mut self.awaiting_answer,
            Skip::ParentBusy => &mut self.parent_busy,
            Skip::E2e => &mut self.e2e,
            Skip::Unreadable => &mut self.unreadable,
            Skip::Gone => &mut self.gone,
        } += 1;
    }
}

/// One chat, by itself: its sub-agents and side chats are chats of their own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LargeChat {
    pub session_id: String,
    /// The length of its file.
    pub transcript_bytes: u64,
    /// The part of it that is superseded lines.
    pub dead_bytes: u64,
    /// The results of it whose output would go.
    pub output: OutputAmount,
    /// Why it was left out; absent when it was checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<Skip>,
}

/// One pass of the nightly clean-up, which deletes what this report counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DeletionPass {
    /// When it began, epoch ms.
    pub at: i64,
    /// Chats that lost output.
    pub chats: u64,
    pub results: u64,
    pub bytes: u64,
    /// Why it did nothing, or ended before the last chat; absent when it went
    /// through all of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

const MEGABYTE: u64 = 1_000_000;

/// What the rules would let go by one count. The function that switches the
/// nightly clean-up on takes it as its arguments, as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToEnable {
    /// Chats that would lose output.
    pub chats: u64,
    /// Tool results whose output would go.
    pub results: u64,
    /// What that output takes in the files, rounded up.
    pub megabytes: u64,
    /// Output goes when its chat was compacted past it more than this many days
    /// ago.
    pub since_compacted_days: i64,
    /// It also goes when its chat was not used for more than this many days.
    pub unused_days: i64,
    /// The same for the chat of a sub-agent.
    pub unused_days_sub_agents: i64,
    /// When this was counted, in UTC. It can be used for a day.
    pub counted_at: String,
}

/// One count, as the worker keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Count {
    pub numbers: ToEnable,
    /// When it was made, epoch ms.
    pub at: i64,
    /// See [`ToolOutputReportResponse::large_enough`].
    pub large_enough: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ToolOutputReportResponse {
    /// The arguments that switch the nightly clean-up on, as they are.
    pub to_enable: ToEnable,
    /// Whether the nightly clean-up is switched on now.
    pub deletion_on: bool,
    /// When it was switched on, epoch ms; absent while it is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deletion_on_since: Option<i64>,
    /// The last pass since the worker started, across storage reloads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_deletion: Option<DeletionPass>,
    /// Chats read and checked.
    pub checked: u64,
    pub skipped: SkippedChats,
    /// The length of every chat's file, the skipped ones' included.
    pub transcript_bytes: u64,
    /// Whether the files take 1 GiB or more in all. Below that a clean-up
    /// would leave everything as it is.
    pub large_enough: bool,
    /// Everything that would go.
    pub output: OutputAmount,
    pub by_rule: OutputByRule,
    /// By the function that was called.
    pub by_function: BTreeMap<String, OutputAmount>,
    /// What would go too, but stays because its function is not on the list
    /// of functions that only read.
    pub unlisted: OutputAmount,
    /// The ten functions with the most of it.
    pub unlisted_by_function: BTreeMap<String, OutputAmount>,
    /// Inline picture data in tool results, which always stays. Counted on
    /// the active path of the chats checked, in results of 4 KB and more.
    pub image_bytes: u64,
    /// Superseded lines still in the files of the chats checked.
    pub dead_bytes: u64,
    /// The ten chats with the largest files, largest first.
    pub largest: Vec<LargeChat>,
}

impl ToolOutputReportResponse {
    /// Add one chat: what a clean-up would do to it, or why it is left out.
    pub fn count(&mut self, mut chat: LargeChat, found: Result<Survey, Skip>) {
        self.transcript_bytes += chat.transcript_bytes;
        match found {
            Ok(survey) => {
                self.checked += 1;
                self.dead_bytes += survey.dead_bytes;
                self.image_bytes += survey.image_bytes;
                chat.dead_bytes = survey.dead_bytes;
                self.to_enable.chats += u64::from(!survey.cuts.is_empty());
                for cut in survey.cuts {
                    chat.output.count(cut.bytes);
                    self.output.count(cut.bytes);
                    match cut.rule {
                        Rule::Compacted => self.by_rule.compacted.count(cut.bytes),
                        Rule::Idle => self.by_rule.idle.count(cut.bytes),
                    }
                    self.by_function
                        .entry(cut.function_id)
                        .or_default()
                        .count(cut.bytes);
                }
                for kept in survey.unlisted {
                    self.unlisted.count(kept.bytes);
                    self.unlisted_by_function
                        .entry(kept.function_id)
                        .or_default()
                        .count(kept.bytes);
                }
            }
            Err(skip) => {
                self.skipped.count(skip);
                chat.skipped = Some(skip);
            }
        }
        self.largest.push(chat);
        self.largest.sort_by(|a, b| {
            b.transcript_bytes
                .cmp(&a.transcript_bytes)
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        self.largest.truncate(LARGEST_CHATS);
    }

    /// What only every chat together tells. Call it once, after the last, at
    /// `now`.
    pub fn finish(&mut self, now: i64) {
        self.large_enough = self.transcript_bytes >= MIN_TRANSCRIPT_BYTES;
        let to_the_second = rfc3339_from_ms(now.div_euclid(1_000) * 1_000);
        self.to_enable = ToEnable {
            chats: self.to_enable.chats,
            results: self.output.results,
            megabytes: self.output.bytes.div_ceil(MEGABYTE),
            since_compacted_days: LIMITS.compacted_ms / DAY_MS,
            unused_days: LIMITS.idle_ms / DAY_MS,
            unused_days_sub_agents: LIMITS.subagent_idle_ms / DAY_MS,
            counted_at: to_the_second.replace(".000Z", "Z"),
        };
        let mut functions: Vec<_> = std::mem::take(&mut self.unlisted_by_function)
            .into_iter()
            .collect();
        functions.sort_by_key(|(_, amount)| std::cmp::Reverse(amount.bytes));
        functions.truncate(LARGEST_FUNCTIONS);
        self.unlisted_by_function = functions.into_iter().collect();
    }
}

pub async fn handle(
    deps: &Deps,
    _req: ToolOutputReportRequest,
) -> Result<ToolOutputReportResponse, SessionError> {
    deps.service.report_tool_output().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::Cut;

    #[test]
    fn the_ten_functions_with_the_most_unlisted_output_are_named() {
        let unlisted = (1..=12)
            .map(|n| Cut {
                rule: Rule::Idle,
                function_id: format!("some::f{n:02}"),
                bytes: n * 5_000,
            })
            .collect();
        let survey = Survey {
            unlisted,
            ..Survey::default()
        };
        let mut report = ToolOutputReportResponse::default();
        report.count(LargeChat::default(), Ok(survey));
        report.finish(0);
        assert_eq!(report.unlisted.results, 12);
        assert_eq!(report.output, OutputAmount::default());
        let named: Vec<&str> = report
            .unlisted_by_function
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(named.len(), LARGEST_FUNCTIONS);
        assert_eq!((named[0], named[9]), ("some::f03", "some::f12"));
    }

    /// Prevents: numbers a person cannot read at a glance.
    #[test]
    fn the_numbers_are_whole_and_short() {
        let cut = |bytes| Cut {
            rule: Rule::Idle,
            function_id: "shell::exec".into(),
            bytes,
        };
        let mut report = ToolOutputReportResponse::default();
        for cuts in [vec![cut(1_999_999), cut(5_000)], vec![], vec![cut(5_000)]] {
            let survey = Survey {
                cuts,
                ..Survey::default()
            };
            report.count(LargeChat::default(), Ok(survey));
        }
        report.finish(1_798_288_800_999);
        let numbers = serde_json::to_value(&report.to_enable).unwrap();
        assert_eq!(
            numbers,
            serde_json::json!({
                "chats": 2,
                "results": 3,
                "megabytes": 3,
                "since_compacted_days": 2,
                "unused_days": 30,
                "unused_days_sub_agents": 2,
                "counted_at": "2026-12-26T12:40:00Z",
            })
        );
        for (name, value) in numbers.as_object().unwrap() {
            let line = format!("{name}: {value}");
            assert!(line.len() <= 35, "{line}");
        }
    }
}
