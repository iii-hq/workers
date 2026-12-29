//! The bot notices of T3 Code's tests, through the `agent_actionable` rules.
use super::notifications::{DigestItem, NotificationPolicy, NotificationProfile, route};
use super::review_bots::SUMMARY;
use super::*;

const LIMITED: &str = "<!-- This is an auto-generated comment: rate limited by coderabbit.ai -->";

fn limit() -> String {
    format!("{LIMITED}\n\n> [!WARNING]\n> ## Review limit reached\n")
}
fn reply(status: &str, action: &str) -> String {
    format!(
        "<!-- coderabbit-ai-generated:v1 -->\n\n<!-- This is an auto-generated reply by CodeRabbit -->\n<!-- CodeRabbit review command invocation: test -->\n<details>\n<summary>{action}</summary>\n<dl>\n<dd>\n<br>\n\n{status}\n\n</dd>\n</dl>\n</details>"
    )
}
fn codex(status: &str, findings: Value, heading: &str) -> String {
    let state = json!({
        "code_review": { "commit_sha": "aaaaaaaaaa", "has_any_findings": findings,
            "has_unresolved_findings": findings, "status": status },
        "security_review": { "commit_sha": null, "has_any_findings": null,
            "has_unresolved_findings": null, "status": null },
    });
    format!(
        "<!-- codex-pull-request-review-summary -->\n<!-- codex-review-state:v1 {state} -->\n\n<details>\n<summary><strong>Codex Review Summary</strong>: {heading}</summary>"
    )
}

/// One observer, and how often each new state of the comment `42` is told.
struct Told {
    data: Data,
    policy: NotificationPolicy,
    count: usize,
    /// The last item told.
    last: Option<DigestItem>,
}
impl Told {
    fn new(policy: NotificationPolicy) -> Self {
        Self {
            data: Data::default(),
            policy,
            count: 0,
            last: None,
        }
    }
    fn says(&mut self, actor: &str, action: &str, body: &str) -> usize {
        self.count += 1;
        let event = PrEvent {
            event_id: format!("event-{}", self.count),
            watch_id: "w".into(),
            topic: Default::default(),
            repo: "owner/repo".into(),
            number: 1,
            category: Category::Comments,
            kind: format!("issue_comment:{action}"),
            entity: "42".into(),
            attempt: 0,
            snapshot: Snapshot::default(),
            final_event: false,
            changed_at: None,
            detail: EventDetail {
                actor: Some(actor.into()),
                body: Some(body.into()),
                ..Default::default()
            },
        };
        let sub = Subscriber {
            id: "s".into(),
            topic: Default::default(),
            filter: EventFilter::default(),
        };
        route(&mut self.data, &event, &sub, &self.policy, 0);
        let told = self.data.jobs.values().map(|job| match job {
            Job::ReviewNotify { payload, .. } => payload.items.len(),
            _ => 1,
        });
        let told = told.sum();
        self.last = self.data.jobs.values().find_map(|job| match job {
            Job::ReviewNotify { payload, .. } => payload.items.last().cloned(),
            _ => None,
        });
        self.data.jobs.clear();
        told
    }
}
fn told(actor: &str, body: &str) -> usize {
    Told::new(NotificationPolicy::actionable()).says(actor, "created", body)
}

#[test]
fn a_running_codex_review_is_quiet_and_its_result_is_told() {
    let bot = "chatgpt-codex-connector[bot]";
    // Also for who asked for this profile before: the result replaces the notice.
    let before = NotificationPolicy {
        profile: NotificationProfile::AgentActionable,
        ..Default::default()
    };
    for policy in [NotificationPolicy::actionable(), before] {
        let mut told = Told::new(policy);
        let running = codex("running", Value::Null, "🔄 Running");
        assert_eq!(told.says(bot, "created", &running), 0);
        let completed = codex("completed", json!(false), "✅ Completed");
        assert_eq!(told.says(bot, "edited", &completed), 1);
        assert_eq!(told.says(bot, "edited", &completed), 0, "once");
    }
    // Findings while it runs, and a state it does not know, are told.
    assert_eq!(told(bot, &codex("running", json!(true), "🔄 Running")), 1);
    assert_eq!(told(bot, &codex("paused", Value::Null, "🔄 Running")), 1);
    assert_eq!(
        told("reviewer", &codex("running", Value::Null, "🔄 Running")),
        1
    );
}

#[test]
fn coderabbit_progress_and_limits_are_quiet_and_everything_else_is_told() {
    let bot = "coderabbitai[bot]";
    for quiet in [
        reply("Review triggered.", "Action performed"),
        reply("Full review triggered.", "✅ Actions performed"),
        format!("{} > \n> Wait.", limit()),
    ] {
        assert_eq!(told(bot, &quiet), 0, "{quiet}");
        assert_eq!(told("unknown[bot]", &quiet), 1, "an unknown bot is told");
        assert_eq!(told("reviewer", &quiet), 1);
    }
    for news in [
        format!(
            "{:<2500}\n<summary>❌ Failed checks (1 warning)</summary>",
            limit()
        ),
        format!("{LIMITED}\n\n> [!IMPORTANT]\n> ## Review skipped\n> \n> Too many files!"),
        reply("Unable to review.", "Action not completed"),
        reply("Here is the answer to your question.", "Action performed"),
        "Review triggered.".into(),
    ] {
        assert_eq!(told(bot, &news), 1, "{news}");
    }
}

#[test]
fn failed_pre_merge_checks_are_told_when_they_are_news() {
    let docs = "Failed checks (1 warning)\n| Docstring Coverage |";
    let title = "Failed checks (1 warning)\n| Title check |";
    let mut told = Told::new(NotificationPolicy::actionable());
    let bodies = [
        (format!("{SUMMARY}\n{docs}"), 1),
        (limit() + docs, 0),
        (limit() + title, 1),
        (limit() + title, 0),
        ("All passed".into(), 1),
        (limit() + title, 1),
        (limit() + docs, 1),
    ];
    for (n, (body, times)) in bodies.into_iter().enumerate() {
        assert_eq!(
            told.says("coderabbitai[bot]", "edited", &body),
            times,
            "{n}"
        );
    }
    // Beside a summary that is noise without them, and only their part of it.
    let summary =
        format!("{SUMMARY}\nWalkthrough\n{docs}\n<!-- pre_merge_checks_walkthrough_end -->\nmore");
    assert_eq!(
        told.says("coderabbitai[bot]", "created", &summary),
        0,
        "the same list"
    );
    let quiet = summary.replace(docs, "");
    assert_eq!(told.says("coderabbitai[bot]", "edited", &quiet), 0);
    assert_eq!(told.says("coderabbitai[bot]", "edited", &summary), 1);
}

#[test]
fn a_remark_that_mentions_failed_checks_is_told_whole() {
    let mut told = Told::new(NotificationPolicy::actionable());
    let mut says = |body: &str| {
        assert_eq!(told.says("coderabbitai[bot]", "created", body), 1);
        let item = told.last.take().unwrap();
        (item.detail.unwrap().body.unwrap(), item.body_truncated)
    };
    let remark = "Rename this first. Failed checks come from the old name.";
    assert_eq!(says(remark), (remark.to_string(), false));
    // Of a summary only their part is told, and that it is a part.
    let list = "Failed checks (1 warning)";
    let summary = format!("{SUMMARY}\nWalkthrough\n{list}");
    assert_eq!(says(&summary), (list.to_string(), true));
}

#[test]
fn edits_are_told_for_bots_only_and_only_when_asked() {
    let mut new = Told::new(NotificationPolicy::actionable());
    assert_eq!(new.says("coverage[bot]", "edited", "coverage fell"), 1);
    assert_eq!(new.says("reviewer", "edited", "typo"), 0);
    let mut before = Told::new(NotificationPolicy {
        notify_bot_edits: false,
        ..NotificationPolicy::actionable()
    });
    assert_eq!(before.says("coverage[bot]", "edited", "coverage fell"), 0);
}
