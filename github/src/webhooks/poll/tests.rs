//! Watching without webhooks, against `tests/fixtures/graph-gh.py`.
use super::*;
use std::path::PathBuf;

/// A worker without webhooks, a fake GitHub, and one observer of `w1`.
pub(super) struct Fake {
    pub s: Service,
    state: PathBuf,
    _dir: tempfile::TempDir,
}

pub(super) fn pr(number: u64) -> Value {
    json!({
        "number": number, "title": "Add a cache", "url": format!("https://github.com/owner/repo/pull/{number}"),
        "state": "OPEN", "isDraft": false, "merged": false,
        "updatedAt": "2026-01-01T00:00:00Z", "headRefOid": "head-1", "baseRefName": "main",
        "author": { "__typename": "User", "login": "me" },
        "commits": { "nodes": [{ "commit": { "oid": "head-1", "statusCheckRollup": null } }] },
        "comments": { "nodes": [] }, "reviews": { "nodes": [] },
    })
}
pub(super) fn comment(id: u64, at: &str, body: &str) -> Value {
    json!({ "fullDatabaseId": id.to_string(), "url": format!("https://github.com/owner/repo/pull/1#issuecomment-{id}"),
        "body": body, "createdAt": at, "lastEditedAt": null, "author": { "__typename": "User", "login": "reviewer" } })
}
pub(super) fn check(id: u64, name: &str, conclusion: Option<&str>) -> Value {
    json!({ "__typename": "CheckRun", "databaseId": id, "name": name,
        "status": if conclusion.is_some() { "COMPLETED" } else { "IN_PROGRESS" }, "conclusion": conclusion,
        "startedAt": "2026-01-01T00:00:00Z", "completedAt": conclusion.map(|_| "2026-01-01T00:05:00Z"),
        "url": format!("https://github.com/owner/repo/runs/{id}") })
}
pub(super) fn set_checks(pr: &mut Value, checks: Value) {
    let head = pr["headRefOid"].clone();
    pr["commits"]["nodes"][0]["commit"] = json!({ "oid": head, "statusCheckRollup": { "contexts": {
        "pageInfo": { "hasNextPage": false, "endCursor": null }, "nodes": checks } } });
}

impl Fake {
    pub(super) async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::webhooks::tests::service(dir.path()).await;
        let state = dir.path().join("github.json");
        std::fs::write(
            &state,
            json!({ "nodes": { "owner/repo#1": pr(1) } }).to_string(),
        )
        .unwrap();
        s.config.enabled = false;
        s.bus = Some(lifecycle_tests::MockBus::agreeing());
        let fixture = "tests/fixtures/graph-gh.py";
        let cfg = crate::config::Config {
            gh_executable: format!("{}/{fixture}", env!("CARGO_MANIFEST_DIR")),
            token: state.display().to_string(),
            webhooks: WebhookConfig {
                notifications: notifications::NotificationPolicy::default(),
                ..Default::default()
            },
            ..Default::default()
        };
        *s.cell.write().await = Arc::new(cfg);
        let fake = Self {
            s,
            state,
            _dir: dir,
        };
        fake.observe("w1");
        fake
    }
    pub(super) fn observe(&self, watch: &str) {
        let id = format!("observer-of-{watch}");
        let filter = EventFilter {
            watch_id: Some(watch.into()),
            ..Default::default()
        };
        self.change(|d| {
            d.subscribers.insert(
                id.clone(),
                Subscriber {
                    id,
                    topic: Default::default(),
                    filter,
                },
            )
        });
    }
    pub(super) fn change(&self, f: impl FnOnce(&mut Data)) {
        let change = |d: &mut Data| {
            f(d);
            Ok(())
        };
        self.s.store().unwrap().change(change).unwrap();
    }
    fn github(&self) -> Value {
        serde_json::from_slice(&std::fs::read(&self.state).unwrap()).unwrap()
    }
    pub(super) fn edit(&self, f: impl FnOnce(&mut Value)) {
        let mut state = self.github();
        f(&mut state);
        std::fs::write(&self.state, state.to_string()).unwrap();
    }
    pub(super) fn pr(&self, f: impl FnOnce(&mut Value)) {
        self.edit(|state| f(&mut state["nodes"]["owner/repo#1"]));
    }
    pub(super) fn calls(&self) -> Vec<Value> {
        self.github()["calls"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }
    pub(super) async fn watch(&self, id: &str, number: u64) -> Result<WatchResponse> {
        let request = json!({ "watch_id": id, "repo": "Owner/Repo", "number": number,
            "expires_at": Utc::now() + chrono::Duration::days(1) });
        self.s.watch(serde_json::from_value(request).unwrap()).await
    }
    /// What there is to tell since the last call, acknowledged.
    pub(super) fn told(&self) -> Vec<PrEvent> {
        let jobs = self.s.store().unwrap().read().unwrap().jobs;
        let events = jobs.values().filter_map(|job| match job {
            Job::Notify { event, .. } => Some((**event).clone()),
            _ => None,
        });
        let events = events.collect();
        self.change(|d| d.jobs.clear());
        events
    }
    pub(super) fn kinds(&self) -> Vec<String> {
        let mut kinds: Vec<_> = self.told().into_iter().map(|e| e.kind).collect();
        kinds.sort();
        kinds
    }
    /// Runs `call` until it has asked GitHub and stops it there, as a worker that
    /// ends does.
    pub(super) async fn stopped_while_asking<T>(&self, call: impl Future<Output = T>) {
        self.stopped_at(json!(true), call).await;
    }
    /// `pause`: at which request, as the fixture has it.
    pub(super) async fn stopped_at<T>(&self, pause: Value, call: impl Future<Output = T>) {
        self.edit(|state| state["pause"] = pause);
        let asked = self.state.with_extension("asked");
        let has_asked = async {
            while !asked.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        tokio::select! {
            _ = call => panic!("GitHub has not answered yet"),
            () = has_asked => {}
        }
        std::fs::write(self.state.with_extension("answer"), "").unwrap();
        self.edit(|state| state["pause"] = json!(false));
    }
    /// Looks at everything so often, each a minute after the one before.
    pub(super) async fn look_each_minute(&self, looks: usize) {
        for _ in 0..looks {
            self.change(|d| {
                let ids: Vec<_> = d.watches.keys().cloned().collect();
                for id in ids {
                    let limits = &mut d.watches.get_mut(&id).unwrap().limits;
                    limits.failed_at = limits.failed_at.map(|at| at - chrono::Duration::minutes(1));
                }
            });
            self.s.poll(true).await.unwrap();
        }
    }
    /// What is on disk is all a new process has.
    pub(super) async fn restart(&self) {
        let kept = Store::inspect(&self._dir.path().join("store.sqlite3")).unwrap();
        self.change(|d| d.watches = kept.watches);
        *self.s.clock.lock().await = Clock::default();
    }
    pub(super) async fn started() -> Self {
        let fake = Self::new().await;
        fake.watch("w1", 1).await.unwrap();
        assert_eq!(fake.kinds(), ["snapshot"]);
        fake
    }
}

#[tokio::test]
async fn a_watch_works_without_webhooks_and_says_so() {
    let fake = Fake::new().await;
    fake.pr(|pr| {
        set_checks(pr, json!([check(7, "tests", Some("FAILURE"))]));
        pr["comments"]["nodes"] = json!([comment(1, "2026-01-01T00:00:00Z", "from before")]);
    });
    let watch = fake.watch("w1", 1).await.unwrap();
    assert_eq!(watch.status, WatchState::Active);
    assert_eq!(watch.title, "owner/repo#1");
    assert_eq!(watch.via, WatchVia::Polling);
    assert_eq!(watch.snapshot.head_sha.as_deref(), Some("head-1"));
    assert_eq!(
        watch.snapshot.ci["check_run:7"].conclusion.as_deref(),
        Some("failure")
    );
    // What was there before is the state it starts from, not news.
    assert_eq!(fake.kinds(), ["snapshot"]);
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), [""; 0]);
    // No hook, no tunnel: only the queue was asked.
    let data = fake.s.store().unwrap().read().unwrap();
    assert!(data.repos.is_empty() && data.watches["w1"].lease_id.is_none());
    let calls = fake.s.bus.as_ref().unwrap().calls();
    assert!(calls.iter().all(|c| c.function == "iii::durable::publish"));
}

#[tokio::test]
async fn a_look_brings_what_webhooks_would_have_sent_once() {
    let fake = Fake::started().await;
    fake.pr(|pr| {
        pr["headRefOid"] = json!("head-2");
        pr["updatedAt"] = json!("2026-01-01T01:00:00Z");
        set_checks(pr, json!([
            check(7, "tests", Some("FAILURE")),
            { "__typename": "StatusContext", "context": "ci/build", "state": "EXPECTED", "targetUrl": null,
              "createdAt": "2026-01-01T00:59:00Z", "updatedAt": "2026-01-01T00:59:00Z" },
        ]));
        pr["comments"]["nodes"] = json!([comment(1, "2026-01-01T00:58:00Z", "Ação ☃")]);
        pr["reviews"]["nodes"] = json!([{
            "fullDatabaseId": "2", "url": "https://github.com/owner/repo/pull/1#pullrequestreview-2", "body": "",
            "state": "CHANGES_REQUESTED", "createdAt": "2026-01-01T00:30:00Z", "submittedAt": "2026-01-01T00:59:00Z",
            "lastEditedAt": null, "updatedAt": "2026-01-01T00:59:00Z",
            "author": { "__typename": "Bot", "login": "reviewbot" },
            "comments": { "nodes": [{ "fullDatabaseId": "3", "url": "https://github.com/x", "body": "why?",
                "path": "src/a.rs", "line": 4, "originalLine": 4, "createdAt": "2026-01-01T00:31:00Z",
                "lastEditedAt": null, "author": { "__typename": "Bot", "login": "reviewbot" } }] },
        }]);
    });
    fake.s.poll(true).await.unwrap();
    let told = fake.told();
    let of = |kind: &str| {
        let mut found = told.iter().filter(|e| e.kind == kind);
        let event = found
            .next()
            .unwrap_or_else(|| panic!("no {kind} in {told:?}"));
        assert!(found.next().is_none(), "{kind} twice");
        event
    };
    assert_eq!(told.len(), 6, "{told:?}");
    of("pull_request:synchronize");
    assert_eq!(
        of("check_run:completed").detail.conclusion.as_deref(),
        Some("failure")
    );
    assert_eq!(
        of("status:updated").detail.state.as_deref(),
        Some("pending")
    );
    let comment = &of("issue_comment:created").detail;
    assert_eq!(
        (comment.actor.as_deref(), comment.body.as_deref()),
        (Some("reviewer"), Some("Ação ☃"))
    );
    let review = &of("pull_request_review:submitted").detail;
    // As a webhook writes a bot, which is what the noise filter knows.
    assert_eq!(review.actor.as_deref(), Some("reviewbot[bot]"));
    assert_eq!(review.state.as_deref(), Some("changes_requested"));
    let line = &of("pull_request_review_comment:created").detail;
    assert_eq!(
        (line.path.as_deref(), line.line),
        (Some("src/a.rs"), Some(4))
    );
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), [""; 0], "the same look twice is news once");
}

#[tokio::test]
async fn a_run_that_waits_for_approval_is_seen_without_any_check() {
    let fake = Fake::started().await;
    let suite = |run: Value, status: &str, conclusion: Option<&str>| {
        json!({ "status": status, "conclusion": conclusion, "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:01:00Z", "workflowRun": run })
    };
    let run = json!({ "databaseId": 5, "runAttempt": 1, "url": "https://github.com/owner/repo/actions/runs/5",
        "workflow": { "name": "CI" } });
    fake.pr(|pr| {
        pr["commits"]["nodes"][0]["commit"]["checkSuites"] = json!({ "nodes": [
            suite(run, "COMPLETED", Some("ACTION_REQUIRED")),
            // An app that never reports anything.
            suite(Value::Null, "QUEUED", None),
        ] });
    });
    fake.s.poll(true).await.unwrap();
    let told = fake.told();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].kind, "workflow_run:completed");
    assert_eq!(
        told[0].detail.conclusion.as_deref(),
        Some("action_required")
    );
}

#[tokio::test]
async fn comments_of_one_second_are_told_apart_and_an_edit_is_an_edit() {
    let fake = Fake::started().await;
    let at = "2026-01-01T02:00:00Z";
    fake.pr(|pr| pr["comments"]["nodes"] = json!([comment(1, at, "one")]));
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
    fake.pr(|pr| pr["comments"]["nodes"] = json!([comment(1, at, "one"), comment(2, at, "two")]));
    fake.s.poll(true).await.unwrap();
    let told = fake.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].detail.body.as_deref(), Some("two"));
    fake.pr(|pr| {
        pr["comments"]["nodes"][0]["body"] = json!("one, better");
        pr["comments"]["nodes"][0]["lastEditedAt"] = json!("2026-01-01T02:05:00Z");
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:edited"]);
}

#[tokio::test]
async fn a_merge_is_the_last_event_and_ends_the_looks() {
    let fake = Fake::started().await;
    fake.pr(|pr| {
        pr["state"] = json!("MERGED");
        pr["merged"] = json!(true);
        pr["updatedAt"] = json!("2026-01-01T03:00:00Z");
    });
    fake.s.poll(true).await.unwrap();
    let told = fake.told();
    assert_eq!(told.len(), 1);
    assert!(told[0].final_event && told[0].kind == "merged");
    let status = fake.s.status("w1").unwrap();
    assert_eq!(status.status, WatchState::Completed);
    assert_eq!(status.stopped_because, Some(ends::StoppedBecause::Done));
    let asked = fake.calls().len();
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.calls().len(), asked);
}

#[tokio::test]
async fn a_comment_right_before_the_merge_is_not_lost() {
    let fake = Fake::started().await;
    fake.pr(|pr| {
        pr["comments"]["nodes"] = json!([comment(1, "2026-01-01T02:59:00Z", "one more thing")]);
        pr["state"] = json!("MERGED");
        pr["merged"] = json!(true);
        pr["updatedAt"] = json!("2026-01-01T03:00:00Z");
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created", "merged"]);
}

#[tokio::test]
async fn the_same_thing_again_is_the_running_watch_and_another_is_refused() {
    let fake = Fake::started().await;
    // Another expiry, as an agent that asks again sends it.
    assert_eq!(
        fake.watch("w1", 1).await.unwrap().status,
        WatchState::Active
    );
    assert_eq!(fake.kinds(), [""; 0]);
    assert!(matches!(fake.watch("w1", 2).await, Err(Failure::Conflict)));
}

/// Asks for `w1` again, with these fields instead of the usual ones.
pub(super) async fn again(fake: &Fake, fields: Value) -> Result<WatchResponse> {
    let mut request = json!({ "watch_id": "w1", "repo": "owner/repo", "number": 1,
        "expires_at": Utc::now() + chrono::Duration::days(1) });
    for (key, value) in fields.as_object().unwrap() {
        request[key] = value.clone();
    }
    fake.s.watch(serde_json::from_value(request).unwrap()).await
}
fn stored(fake: &Fake) -> Watch {
    fake.s.store().unwrap().read().unwrap().watches["w1"].clone()
}

#[tokio::test]
async fn asked_again_a_running_watch_takes_the_new_values() {
    let fake = Fake::started().await;
    fake.pr(|pr| {
        pr["state"] = json!("CLOSED");
        pr["updatedAt"] = json!("2026-01-01T01:00:00Z");
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["pull_request:closed"]);
    let later = Utc::now() + chrono::Duration::days(9);
    let fields = json!({ "expires_at": later, "events": ["reviews"] });
    let watch = again(&fake, fields).await.unwrap();
    assert_eq!(watch.status, WatchState::Active);
    let spec = stored(&fake).spec;
    assert_eq!(spec.expires_at, later);
    assert!(spec.events.iter().eq([&Category::Reviews]));
    // An expiry that no new watch could have is refused, and changes nothing.
    let past = Utc::now() - chrono::Duration::days(1);
    let refused = again(&fake, json!({ "expires_at": past })).await;
    assert!(matches!(refused, Err(Failure::Invalid(_))));
    assert_eq!(stored(&fake).spec, spec);
    // It is closed already, which is now the end of it, after what somebody
    // wrote since.
    let why = comment(1, "2026-01-01T02:00:00Z", "not needed any more");
    fake.pr(|pr| pr["comments"]["nodes"] = json!([why]));
    let watch = again(&fake, json!({ "stop_on": "closed" })).await.unwrap();
    assert_eq!(watch.status, WatchState::Completed);
    let mut told = fake.told();
    told.sort_by_key(|e| e.final_event);
    let kinds: Vec<_> = told.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["issue_comment:created", "closed"]);
    assert_eq!(told[0].snapshot.state.as_deref(), Some("closed"));
}

#[tokio::test]
async fn a_call_that_cannot_read_changes_nothing() {
    let fake = Fake::started().await;
    let before = stored(&fake).spec;
    fake.edit(|state| state["nodes"].as_object_mut().unwrap().clear());
    let later = Utc::now() + chrono::Duration::days(9);
    let failed = again(&fake, json!({ "expires_at": later })).await;
    assert!(failed.is_err());
    let watch = stored(&fake);
    assert!(watch.live() && watch.error.is_some());
    assert_eq!(watch.spec, before);
    // Nor does it let a stopped one go on.
    let request = serde_json::from_value(json!({ "watch_id": "w1" })).unwrap();
    fake.s.unwatch(request).await.unwrap();
    assert!(again(&fake, json!({ "expires_at": later })).await.is_err());
    let watch = stored(&fake);
    assert_eq!((watch.status, watch.spec), (WatchState::Stopped, before));
}

#[tokio::test]
async fn asked_again_without_an_observer_it_says_how_it_is_now() {
    let fake = Fake::started().await;
    let gone = ["observer-of-w1".to_string()];
    fake.s.drop_subscribers(&gone).await.unwrap();
    fake.pr(|pr| {
        pr["headRefOid"] = json!("head-2");
        pr["updatedAt"] = json!("2026-01-01T01:00:00Z");
        pr["comments"]["nodes"] = json!([comment(1, "2026-01-01T01:00:00Z", "hello?")]);
    });
    let watch = fake.watch("w1", 1).await.unwrap();
    assert_eq!(watch.snapshot.head_sha.as_deref(), Some("head-2"));
    assert_eq!(
        (watch.health.observed, watch.health.held_events),
        (false, 2)
    );
    assert_eq!(fake.kinds(), [""; 0]);
    // What it brought is not lost.
    fake.observe("w1");
    fake.s.maintain().await.unwrap();
    let news = ["issue_comment:created", "pull_request:synchronize"];
    assert_eq!(fake.kinds(), news);
}

/// The observer of `w1` gets digests, and asks when all checks have passed.
async fn asked_for_all_passed() -> Fake {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    fake
}
pub(super) fn ask_for_all_passed(fake: &Fake) {
    let asks = notifications::NotificationPolicy {
        ignore_self: false,
        notify_all_passed: true,
        ..notifications::NotificationPolicy::actionable()
    };
    fake.change(|d| {
        let sub = d.subscribers.get_mut("observer-of-w1").unwrap();
        sub.filter.notifications = Some(asks);
    });
}
/// The kinds in the digests that wait to be delivered.
pub(super) fn waiting(fake: &Fake) -> Vec<String> {
    items(fake).into_iter().map(|item| item.kind).collect()
}
pub(super) fn items(fake: &Fake) -> Vec<notifications::DigestItem> {
    let jobs = fake.s.store().unwrap().read().unwrap().jobs;
    let digests = jobs.values().filter_map(|job| match job {
        Job::ReviewNotify { payload, .. } => Some(payload.items.clone()),
        _ => None,
    });
    digests.flatten().collect()
}

#[tokio::test]
async fn nobody_says_all_passed_of_checks_that_cannot_be_read() {
    let fake = asked_for_all_passed().await;
    let passed = check(7, "tests", Some("SUCCESS"));
    fake.pr(|pr| set_checks(pr, json!([null, passed])));
    fake.s.poll(true).await.unwrap();
    assert_eq!(waiting(&fake), [""; 0]);
    // Nor when GitHub keeps all checks back, and only their run is there.
    fake.edit(|state| state["kept"]["owner/repo#1"] = json!("not accessible"));
    fake.pr(|pr| {
        let run = json!({ "databaseId": 5, "runAttempt": 1, "url": "https://github.com/owner/repo/actions/runs/5",
            "workflow": { "name": "CI" } });
        let commit = &mut pr["commits"]["nodes"][0]["commit"];
        commit["statusCheckRollup"] = Value::Null;
        commit["checkSuites"] = json!({ "nodes": [{ "status": "COMPLETED", "conclusion": "SUCCESS",
            "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:01:00Z", "workflowRun": run }] });
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(waiting(&fake), [""; 0]);
    fake.edit(|state| state["kept"] = json!({}));
    fake.pr(|pr| set_checks(pr, json!([check(8, "lint", Some("SUCCESS")), passed])));
    fake.s.poll(true).await.unwrap();
    assert_eq!(waiting(&fake), [standing::ALL_PASSED]);
}

#[tokio::test]
async fn two_jobs_of_one_name_are_told_apart() {
    let fake = asked_for_all_passed().await;
    let job = |id: u64, conclusion: &str, done: &str| {
        let mut job = check(id, "test", Some(conclusion));
        job["detailsUrl"] = json!(format!(
            "https://github.com/owner/repo/actions/runs/{id}0/job/{id}"
        ));
        job["completedAt"] = json!(done);
        job
    };
    // The one that failed is the older of the two.
    let failed = job(7, "FAILURE", "2026-01-01T00:05:00Z");
    let passed = job(8, "SUCCESS", "2026-01-01T00:06:00Z");
    fake.pr(|pr| set_checks(pr, json!([failed, passed])));
    fake.s.poll(true).await.unwrap();
    assert_eq!(waiting(&fake), ["ci.failed"]);
    let again = job(9, "SUCCESS", "2026-01-01T00:07:00Z");
    fake.pr(|pr| set_checks(pr, json!([again, passed])));
    fake.s.poll(true).await.unwrap();
    assert_eq!(waiting(&fake), ["ci.failed", standing::ALL_PASSED]);
}

/// A check of an app, by the number of that app.
pub(super) fn of_app(app: u64, mut check: Value) -> Value {
    check["checkSuite"] = json!({ "app": { "databaseId": app } });
    check
}

// Prevents: a failed check that a later one of another app hides.
#[tokio::test]
async fn two_apps_with_a_check_of_one_name_are_told_apart() {
    let fake = asked_for_all_passed().await;
    let failed = of_app(5, check(7, "build", Some("FAILURE")));
    let mut passed = of_app(6, check(8, "build", Some("SUCCESS")));
    passed["completedAt"] = json!("2026-01-01T00:06:00Z");
    fake.pr(|pr| set_checks(pr, json!([failed, passed])));
    fake.s.poll(true).await.unwrap();
    assert_eq!(waiting(&fake), ["ci.failed"]);
    let again = of_app(5, check(9, "build", Some("SUCCESS")));
    fake.pr(|pr| set_checks(pr, json!([again, passed])));
    fake.s.poll(true).await.unwrap();
    assert_eq!(waiting(&fake), ["ci.failed", standing::ALL_PASSED]);
}

// Prevents: every check told again after an update, because now it says whose it is,
// or when GitHub leaves that out once.
#[tokio::test]
async fn a_check_that_now_says_its_app_is_no_news() {
    let fake = Fake::started().await;
    let failed = check(7, "build", Some("FAILURE"));
    fake.pr(|pr| set_checks(pr, json!([failed])));
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["check_run:completed"]);
    for now in [of_app(5, failed.clone()), failed] {
        fake.pr(|pr| set_checks(pr, json!([now])));
        fake.s.poll(true).await.unwrap();
        assert_eq!(fake.kinds(), [""; 0]);
        let ci = &stored(&fake).snapshot.ci;
        assert_eq!(ci["check_run:7"].source, Some(5));
    }
}

#[tokio::test]
async fn progress_nobody_is_told_of_is_not_kept() {
    let fake = Fake::started().await;
    let actionable = notifications::NotificationPolicy {
        profile: notifications::NotificationProfile::AgentActionable,
        ..Default::default()
    };
    fake.change(|d| {
        let sub = d.subscribers.get_mut("observer-of-w1").unwrap();
        sub.filter.notifications = Some(actionable);
        d.event_history.clear();
    });
    fake.pr(|pr| {
        set_checks(
            pr,
            json!([check(7, "tests", None), check(8, "lint", Some("FAILURE"))]),
        )
    });
    fake.s.poll(true).await.unwrap();
    let kept = fake.s.store().unwrap().read().unwrap().event_history;
    let kinds: Vec<_> = kept
        .values()
        .map(|e| e.event.detail.name.clone().unwrap())
        .collect();
    assert_eq!(kinds, ["lint"]);
}

#[tokio::test]
async fn many_pull_requests_are_one_request_and_only_while_observed() {
    let fake = Fake::started().await;
    fake.edit(|state| state["nodes"]["owner/repo#2"] = pr(2));
    fake.watch("w2", 2).await.unwrap();
    let asked = fake.calls().len();
    fake.s.poll(true).await.unwrap();
    let calls = fake.calls().split_off(asked);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["variables"]["p0"], 1);
    assert!(
        calls[0]["variables"].get("p1").is_none(),
        "nobody observes w2"
    );
    fake.observe("w2");
    fake.s.poll(true).await.unwrap();
    let calls = fake.calls().split_off(asked + 1);
    assert_eq!(calls.len(), 1, "one request for both");
    assert_eq!(calls[0]["variables"]["p1"], 2);
    // Nobody observes: GitHub is not asked, and what happens is told later.
    fake.change(|d| d.subscribers.clear());
    fake.pr(|pr| pr["comments"]["nodes"] = json!([comment(1, "2026-01-01T04:00:00Z", "hello?")]));
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.calls().len(), asked + 2);
    fake.observe("w1");
    fake.s.poll(true).await.unwrap();
    assert!(fake.kinds().contains(&"issue_comment:created".to_string()));
}

#[tokio::test]
async fn one_that_is_gone_does_not_stop_the_others() {
    let fake = Fake::started().await;
    fake.edit(|state| state["nodes"]["owner/repo#2"] = pr(2));
    fake.observe("w2");
    fake.watch("w2", 2).await.unwrap();
    fake.told();
    fake.edit(|state| {
        state["nodes"]
            .as_object_mut()
            .unwrap()
            .remove("owner/repo#2");
        state["nodes"]["owner/repo#1"]["comments"]["nodes"] =
            json!([comment(1, "2026-01-01T04:00:00Z", "hi")]);
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
    let health = fake.s.status("w2").unwrap().health;
    assert!(health.last_error.unwrap().contains("not_found"));
    assert!(fake.watch("w3", 9).await.is_err());
    assert!(
        matches!(fake.s.status("w3"), Err(Failure::NotFound)),
        "a watch that never started is not kept"
    );
}

#[tokio::test]
async fn one_that_github_gives_up_on_does_not_stop_the_others() {
    let fake = Fake::started().await;
    fake.edit(|state| state["nodes"]["owner/repo#2"] = pr(2));
    fake.observe("w2");
    fake.watch("w2", 2).await.unwrap();
    fake.told();
    fake.edit(|state| {
        state["heavy"] = json!("owner/repo#2");
        state["nodes"]["owner/repo#1"]["comments"]["nodes"] =
            json!([comment(1, "2026-01-01T04:00:00Z", "hi")]);
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
    assert!(fake.s.status("w1").unwrap().health.last_error.is_none());
    assert!(fake.s.status("w2").unwrap().health.last_error.is_some());
}

#[tokio::test]
async fn one_that_cannot_be_read_waits_its_turn_like_the_others() {
    let fake = Fake::started().await;
    fake.edit(|state| state["nodes"]["owner/repo#2"] = pr(2));
    fake.observe("w2");
    fake.watch("w2", 2).await.unwrap();
    fake.edit(|state| state["heavy"] = json!("owner/repo#2"));
    // Both are due.
    fake.s.clock.lock().await.looked.clear();
    fake.s.poll(false).await.unwrap();
    assert!(fake.s.status("w2").unwrap().health.last_error.is_some());
    let asked = fake.calls().len();
    // The next tick, ten seconds later.
    fake.s.poll(false).await.unwrap();
    assert_eq!(fake.calls().len(), asked);
}

#[tokio::test]
async fn more_checks_than_it_reads_are_said_in_health() {
    let fake = Fake::started().await;
    let failed = || json!([check(8, "lint", Some("FAILURE"))]);
    fake.pr(|pr| {
        set_checks(pr, failed());
        pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]["pageInfo"] =
            json!({ "hasNextPage": true, "endCursor": "next" });
    });
    fake.edit(|state| {
        state["pages"]["next"] = json!({ "pageInfo": { "hasNextPage": true, "endCursor": "next" },
            "nodes": [] });
    });
    let error = || fake.s.status("w1").unwrap().health.last_error;
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), [""; 0]);
    assert!(error().unwrap().contains("more than 500 checks"));
    fake.pr(|pr| set_checks(pr, failed()));
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["check_run:completed"]);
    assert_eq!(error(), None);
}

#[tokio::test]
async fn checks_the_login_may_not_read_are_said_in_health() {
    let fake = Fake::started().await;
    fake.edit(|state| state["nodes"]["owner/repo#2"] = pr(2));
    fake.observe("w2");
    fake.watch("w2", 2).await.unwrap();
    fake.told();
    // GitHub answers with nothing in the place of such a check, and an error.
    let status = json!({ "__typename": "StatusContext", "context": "ci/build", "state": "PENDING",
        "targetUrl": null, "createdAt": "2026-01-01T00:59:00Z", "updatedAt": null });
    fake.pr(|pr| set_checks(pr, json!([null, status])));
    fake.edit(|state| {
        state["kept"]["owner/repo#1"] = json!("Resource not accessible by personal access token")
    });
    let error = |id: &str| fake.s.status(id).unwrap().health.last_error;
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["status:updated"], "the rest is told");
    assert!(error("w1").unwrap().contains("not accessible"));
    assert_eq!(error("w2"), None, "not of the one beside it");
    fake.edit(|state| state["kept"] = json!({}));
    fake.pr(|pr| set_checks(pr, json!([check(8, "lint", Some("FAILURE")), status])));
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["check_run:completed"]);
    assert_eq!(error("w1"), None);
}

#[tokio::test]
async fn checks_past_the_first_hundred_are_read_too() {
    let fake = Fake::started().await;
    fake.pr(|pr| {
        set_checks(pr, json!([check(7, "tests", None)]));
        pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]["pageInfo"] =
            json!({ "hasNextPage": true, "endCursor": "next" });
    });
    fake.edit(|state| {
        state["pages"]["next"] = json!({ "pageInfo": { "hasNextPage": false, "endCursor": null },
            "nodes": [check(8, "lint", Some("FAILURE"))] });
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["check_run:completed", "check_run:created"]);
    // Run again under a new id: the old result is gone from the state.
    fake.pr(|pr| set_checks(pr, json!([check(9, "tests", Some("SUCCESS"))])));
    fake.s.poll(true).await.unwrap();
    let ci = fake.s.status("w1").unwrap().snapshot.ci;
    assert_eq!(ci.keys().collect::<Vec<_>>(), ["check_run:9"]);
}

#[tokio::test]
async fn a_rate_limit_keeps_the_watch_and_says_why() {
    let fake = Fake::started().await;
    fake.edit(|state| {
        state["fail"] = json!("gh: API rate limit exceeded for user ID 1. (HTTP 403)")
    });
    assert!(fake.s.poll(false).await.is_ok(), "nothing is due yet");
    assert!(fake.s.poll(true).await.is_err());
    let status = fake.s.status("w1").unwrap();
    assert_eq!(status.status, WatchState::Active);
    let error = status.health.last_error.unwrap();
    assert!(error.contains("rate_limited"), "{error}");
    assert!(error.contains("No look at GitHub until"), "{error}");
    let asked = fake.calls().len();
    fake.s.clock.lock().await.looked.clear();
    fake.s.poll(false).await.unwrap();
    assert_eq!(fake.calls().len(), asked, "it waits after a refusal");
}

#[tokio::test]
async fn a_restarted_worker_tells_nothing_twice_and_loses_nothing() {
    let fake = Fake::started().await;
    fake.pr(|pr| pr["comments"]["nodes"] = json!([comment(1, "2026-01-01T04:00:00Z", "one")]));
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
    fake.restart().await;
    fake.pr(|pr| {
        let comments = pr["comments"]["nodes"].as_array_mut().unwrap();
        comments.push(comment(2, "2026-01-01T04:10:00Z", "while it was down"));
    });
    fake.s.recover_polling(false).await.unwrap();
    let told = fake.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].detail.body.as_deref(), Some("while it was down"));
}

#[tokio::test]
async fn eight_failed_looks_in_a_row_end_it_and_a_passing_trouble_never_does() {
    let fake = Fake::started().await;
    let because = || fake.s.status("w1").unwrap().stopped_because;
    fake.edit(|state| state["fail"] = json!("error connecting to api.github.com"));
    for _ in 0..12 {
        assert!(fake.s.poll(true).await.is_err());
    }
    assert_eq!(because(), None, "a lost connection comes back");
    let gone = |state: &mut Value| state["nodes"].as_object_mut().unwrap().clear();
    fake.edit(|state| {
        state["fail"] = Value::Null;
        gone(state);
    });
    fake.look_each_minute(7).await;
    assert_eq!(because(), None);
    fake.edit(|state| state["nodes"]["owner/repo#1"] = pr(1));
    fake.s.poll(true).await.unwrap();
    fake.edit(gone);
    fake.look_each_minute(7).await;
    assert_eq!(because(), None, "one good look starts over");
    assert_eq!(fake.kinds(), [""; 0]);
    fake.look_each_minute(1).await;
    assert_eq!(because(), Some(ends::StoppedBecause::Unreadable));
    let told = fake.told();
    assert_eq!(told.len(), 1);
    assert!(told[0].final_event && told[0].kind == "unreadable");
    // A call that cannot read it either leaves it as it ended.
    assert!(fake.watch("w1", 1).await.is_err());
    fake.look_each_minute(8).await;
    assert_eq!(because(), Some(ends::StoppedBecause::Unreadable));
    assert_eq!(fake.kinds(), [""; 0], "it ends once");
    let past = Utc::now() - chrono::Duration::days(1);
    let refused = again(&fake, json!({ "expires_at": past })).await;
    assert!(matches!(refused, Err(Failure::Invalid(_))));
    // It can be read again: the same call lets it go on.
    fake.edit(|state| state["nodes"]["owner/repo#1"] = pr(1));
    let again = fake.watch("w1", 1).await.unwrap();
    assert_eq!(
        (again.status, again.stopped_because),
        (WatchState::Active, None)
    );
}

#[tokio::test]
async fn failed_looks_within_a_minute_count_as_one() {
    let fake = Fake::started().await;
    fake.edit(|state| state["nodes"].as_object_mut().unwrap().clear());
    let because = || fake.s.status("w1").unwrap().stopped_because;
    fake.look_each_minute(6).await;
    // As many as observers that come back, or a recovery, bring at once.
    for _ in 0..12 {
        fake.s.poll(true).await.unwrap();
    }
    fake.look_each_minute(1).await;
    assert_eq!(because(), None, "that was the seventh");
    fake.look_each_minute(1).await;
    assert_eq!(because(), Some(ends::StoppedBecause::Unreadable));
}

#[tokio::test]
async fn a_watch_that_goes_on_does_not_tell_its_end_any_more() {
    // While the end is on its way, and once it is held for the next observer.
    for leaves in [false, true] {
        let fake = Fake::started().await;
        let nodes = fake.github()["nodes"].clone();
        fake.edit(|state| state["nodes"].as_object_mut().unwrap().clear());
        fake.look_each_minute(8).await;
        let because = fake.s.status("w1").unwrap().stopped_because;
        assert_eq!(because, Some(ends::StoppedBecause::Unreadable));
        if leaves {
            let gone = ["observer-of-w1".to_string()];
            fake.s.drop_subscribers(&gone).await.unwrap();
            assert_eq!(fake.s.status("w1").unwrap().health.held_events, 1);
            fake.observe("w1");
        }
        fake.edit(|state| state["nodes"] = nodes);
        let again = fake.watch("w1", 1).await.unwrap();
        assert_eq!(again.status, WatchState::Active);
        fake.s.maintain().await.unwrap();
        assert_eq!(fake.kinds(), [""; 0], "{leaves}");
    }
}

#[tokio::test]
async fn a_watch_nobody_ever_observes_ends_after_the_grace() {
    let fake = Fake::started().await;
    fake.edit(|state| state["nodes"]["owner/repo#2"] = pr(2));
    fake.watch("w2", 2).await.unwrap();
    let marked = |id: &str| fake.s.store().unwrap().read().unwrap().watches[id].orphaned_at;
    assert!(marked("w1").is_none() && marked("w2").is_some());
    let past = Some(Utc::now() - chrono::Duration::minutes(61));
    fake.change(|d| d.watches.get_mut("w2").unwrap().orphaned_at = past);
    fake.s.maintain().await.unwrap();
    let status = fake.s.status("w2").unwrap();
    assert_eq!(
        status.stopped_because,
        Some(ends::StoppedBecause::NoObserver)
    );
    assert_eq!(
        fake.kinds(),
        [""; 0],
        "nobody is there to hear a last event"
    );
}

// Prevents: a pull request that stays open for more than a month and has to be
// watched anew, for a tunnel that nothing here uses.
#[tokio::test]
async fn without_webhooks_a_watch_can_last_ninety_days() {
    let mut fake = Fake::started().await;
    let days = |days: i64| json!({ "expires_at": Utc::now() + chrono::Duration::days(days) });
    again(&fake, days(89)).await.unwrap();
    let error = again(&fake, days(91)).await.unwrap_err().to_string();
    assert!(error.contains("at most 90 days"), "{error}");
    assert!(!error.contains("tunnel"), "{error}");
    // GitHub calls the worker instead.
    fake.s.config.enabled = true;
    let error = again(&fake, days(31)).await.unwrap_err().to_string();
    assert!(error.contains("at most 30 days"), "{error}");
    assert!(error.contains("tunnel lease limit"), "{error}");
}
