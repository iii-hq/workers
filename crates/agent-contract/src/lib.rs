//! Exercise a worker through real chat calls. See README.md for the stand-in script.
mod cards;
mod chat;
mod discovery;
mod evidence;
mod runtime;
mod turns;

use anyhow::{Context, Result, ensure};
use runtime::Stack;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub struct Step {
    say: String,
    expect: String,
    next: String,
    then: String,
    answer: String,
    second: String,
    receipts: bool,
    ready: bool,
    quiet_ms: Option<u64>,
    readings: Option<[[u64; 2]; 2]>,
    resets_at_ms: Option<u64>,
    resume: bool,
}

#[derive(Deserialize)]
pub struct Script {
    settings: Option<Value>,
    #[serde(flatten)]
    cases: BTreeMap<String, Step>,
}

#[derive(Serialize, PartialEq, Eq, Debug, Clone, Copy)]
#[serde(rename_all = "UPPERCASE")]
pub enum Outcome {
    Pass,
    Miss,
    Fail,
    Open,
}
use Outcome::*;

#[derive(Serialize, Debug)]
pub struct Finding {
    pub case: &'static str,
    pub outcome: Outcome,
    pub message: String,
}

impl Finding {
    pub fn blocking(&self) -> bool {
        self.outcome == Fail || self.outcome == Open && matches!(self.case, "discovery" | "reply")
    }
    fn new(case: &'static str, outcome: Outcome, message: impl Into<String>) -> Self {
        Self {
            case,
            outcome,
            message: message.into().replace(['\r', '\n'], " "),
        }
    }
}

pub fn first(findings: &[Finding]) -> String {
    let issue = findings
        .iter()
        .find(|f| f.blocking())
        .or_else(|| findings.iter().find(|f| f.outcome == Open));
    let (action, section) = match issue {
        None => (
            "Required checks passed. Choose the next feature.".into(),
            "the-whole-list",
        ),
        Some(f) => {
            let section = match f.case {
                "discovery" | "failed_start" => "starting-a-turn",
                "slow" | "early_stop" => "stop",
                "queue" | "steer" | "race" => "a-message-while-it-works",
                "reply" | "late" => "writing-the-reply",
                "usage" => "usage-and-limits",
                "plan" => "plan-mode",
                "picture" => "pictures-and-files",
                "effort" => "models-and-effort",
                "restart" => "after-a-restart",
                "hand_over" | "take_over" => "moving-a-chat",
                "chat_key" => "coming",
                _ => "questions-and-permission-cards",
            };
            let verb = if f.outcome == Open {
                "Complete the script for"
            } else {
                "Fix"
            };
            (format!("{verb} {} first.", f.case), section)
        }
    };
    format!("{action} docs/sops/add-an-agent.md#{section}")
}

struct Features {
    stop: bool,
    steer: bool,
    answer: bool,
    effort: bool,
    attachments: bool,
    switch_from: bool,
    switch_to: bool,
}
struct Suite<'a> {
    stack: Stack,
    calls: evidence::Calls,
    id: &'a str,
    features: Features,
}

const CASES: &[&str] = &[
    "discovery",
    "reply",
    "late",
    "queue",
    "failed_start",
    "slow",
    "early_stop",
    "steer",
    "race",
    "ask",
    "dismiss",
    "ask_stop",
    "ask_end",
    "ask_two",
    "allow",
    "deny",
    "plan",
    "usage",
    "effort",
    "picture",
    "hand_over",
    "chat_key",
    "restart",
    "take_over",
];

pub async fn run(worker: &str, id: &str, script: Script) -> Result<Vec<Finding>> {
    ensure!(
        !worker.trim().is_empty() && !id.trim().is_empty(),
        "provide a worker command and agent id"
    );
    for key in script.cases.keys() {
        ensure!(CASES.contains(&key.as_str()), "unknown case {key}")
    }
    let mut stack = Stack::start(worker, script.settings.as_ref()).await?;
    let found = discovery::check(&mut stack, id).await;
    let mut findings = Vec::new();
    let mut suite = match found {
        Ok(features) => Some(Suite {
            calls: evidence::Calls::observe(&stack.client, stack.dir.path(), id).await?,
            stack,
            id,
            features,
        }),
        Err(e) => {
            if script.cases.contains_key("discovery") {
                findings.push(Finding::new("discovery", Fail, format!("{e:#}")));
            }
            None
        }
    };
    for &case in CASES {
        let Some(step) = script.cases.get(case) else {
            findings.push(Finding::new(case, Open, "no script for it"));
            continue;
        };
        let Some(s) = suite.as_mut() else {
            if case != "discovery" {
                findings.push(Finding::new(case, Open, "discovery failed"))
            }
            continue;
        };
        let result = tokio::time::timeout(
            Duration::from_secs(50),
            s.check(case, step, script.cases.get("reply")),
        )
        .await
        .context("the case did not finish in 50 seconds")
        .and_then(|v| v);
        findings.push(match result {
            Ok((outcome, message)) => Finding::new(case, outcome, message),
            Err(error) => Finding::new(case, Fail, format!("{error:#}")),
        });
    }
    Ok(findings)
}

type Verdict = Result<(Outcome, &'static str)>;
impl Suite<'_> {
    async fn check(&mut self, name: &str, step: &Step, reply: Option<&Step>) -> Verdict {
        let cards = matches!(
            name,
            "ask" | "dismiss" | "ask_stop" | "ask_end" | "ask_two" | "allow" | "deny"
        );
        if cards && !self.features.answer {
            return Ok((Miss, "Card answers cannot reach the agent."));
        }
        if matches!(name, "slow" | "early_stop" | "ask_stop") && !self.features.stop {
            return Ok((
                Miss,
                "Stop can end the chat turn while the process keeps running.",
            ));
        }
        if name == "discovery" {
            return Ok((Pass, "The agent is ready and its functions are present."));
        }
        if name == "hand_over" && !self.features.switch_from {
            return Ok((Miss, "The agent can’t hand this chat over."));
        }
        if name == "take_over" && !self.features.switch_to {
            return Ok((Miss, "The agent can’t take over a chat yet."));
        }
        if matches!(name, "hand_over" | "take_over" | "restart" | "chat_key") && !step.receipts {
            return Ok((Open, "the stand-in needs to record what happened"));
        }
        if name == "effort" && !self.features.effort {
            return Ok((Miss, "No effort picker."));
        }
        if name == "picture" && !self.features.attachments {
            return Ok((Miss, "No attachment button."));
        }
        if step.say.is_empty() {
            return Ok((Open, "add the message to send"));
        }
        if matches!(name, "early_stop" | "late" | "race") && !step.receipts {
            return Ok((Open, "the stand-in needs to record what happened"));
        }
        if cards {
            return self.cards(name, step).await;
        }
        match name {
            "reply" | "late" => self.reply(step, name == "late").await,
            "failed_start" => self.failed_start(step).await,
            "slow" | "early_stop" => self.stop(step, reply, name == "early_stop").await,
            "queue" | "steer" | "race" => self.pair(name, step).await,
            "plan" => self.plan(step).await,
            "usage" => self.usage(step).await,
            "effort" => self.effort(step).await,
            "picture" => self.picture(step).await,
            "hand_over" => self.hand_over(step).await,
            "take_over" => self.take_over(step).await,
            "restart" => self.restart(step).await,
            "chat_key" => self.chat_key(step).await,
            _ => unreachable!(),
        }
    }
}
