//! What an agent does to an environment, one write at a time: what is sent, what is refused before anything is, and what
//! the hand-off keeps of it.

mod support;

use iii_cloud::error::Res;
use iii_cloud::handoff::stop;
use iii_cloud::power::{ActOutcome, Reach, reach};
use iii_cloud::types::*;
use iii_cloud::{acts, auto};
use serde_json::{Value, json};
use support::live::*;
use support::repo::git;

struct Agent {
    s: Setup,
    id: String,
    chat: String,
}

/// An agent the person let act on production.
async fn trusted() -> Agent {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    Agent { s, id, chat }
}

impl Agent {
    fn on(&self, deployment: &str) -> AutoDeploymentRequest {
        AutoDeploymentRequest {
            handoff_id: self.id.clone(),
            deployment_id: deployment.into(),
            why: "The smaller pool broke orders.".into(),
            expected_serving: Some(V2.into()),
        }
    }
    async fn rollback(&self, to: &str) -> Res<Deploy> {
        as_agent(&self.chat, acts::rollback(&self.s.h.ctx, self.on(to))).await
    }
    async fn retry(&self, of: &str) -> Res<Deploy> {
        as_agent(&self.chat, acts::retry(&self.s.h.ctx, self.on(of))).await
    }
    async fn cancel(&self, of: &str) -> Res<AutoActed> {
        as_agent(&self.chat, acts::cancel(&self.s.h.ctx, self.on(of))).await
    }
    async fn restart(&self, group: Option<&str>, engine: Option<bool>) -> Res<AutoActed> {
        let r = AutoRestartRequest {
            handoff_id: self.id.clone(),
            group: group.map(str::to_owned),
            engine,
            why: "It ran out of connections.".into(),
            expected_serving: Some(V2.into()),
        };
        as_agent(&self.chat, acts::restart(&self.s.h.ctx, r)).await
    }
    async fn set(&self, name: &str, value: &str) -> Res<AutoActed> {
        let r = AutoSetRequest {
            handoff_id: self.id.clone(),
            name: name.into(),
            value: value.into(),
            why: "A pool of 1 is too small.".into(),
            expected_serving: Some(V2.into()),
        };
        as_agent(&self.chat, acts::set(&self.s.h.ctx, r)).await
    }
    async fn deploy(&self) -> Res<Deploy> {
        let r = AutoDeployRequest {
            handoff_id: self.id.clone(),
            why: Some("The pool is 10 again. Fixes #12 for @leo".into()),
            expected_serving: Some(V2.into()),
        };
        as_agent(&self.chat, auto::deploy(&self.s.h.ctx, r)).await
    }
    /// iii cloud deploys what lands on the branch by itself.
    async fn deploy_and_push(&self, branch: &str) -> Res<Deploy> {
        let head = || git(&self.s.origin, &["rev-parse", branch]);
        let was = head();
        let (out, _) = tokio::join!(self.deploy(), async {
            for _ in 0..400 {
                let now = head();
                if now != was {
                    self.s.cloud.lock().unwrap().made("push", &now);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        });
        out
    }
    fn acts(&self) -> Vec<iii_cloud::power::Acted> {
        self.s.handoff(&self.id).live.acts
    }
    fn last(&self) -> iii_cloud::power::Acted {
        self.acts().last().cloned().unwrap()
    }
    /// One that failed, of this commit.
    fn failed(&self, sha: &str) -> String {
        let mut c = self.s.cloud.lock().unwrap();
        let id = c.made("push", sha)["id"].as_str().unwrap().to_string();
        let d = c.deployments.iter_mut().find(|d| d["id"] == *id).unwrap();
        d["status"] = json!("failed");
        id
    }
    async fn reach(&self, to: Reach) {
        let r = HandoffReachRequest {
            handoff_id: self.id.clone(),
            reach: to,
        };
        reach(&self.s.h.ctx, r).await.unwrap();
    }

    // ---- its work, and GitHub

    /// Its fix, committed, pushed and found ready.
    fn fixed(&self) -> String {
        let h = self.s.handoff(&self.id);
        let ws = std::path::Path::new(&h.workspace_path);
        std::fs::write(ws.join("orders.js"), "pool(10)\n").unwrap();
        for (k, v) in [("user.name", "Ana"), ("user.email", "ana@example.test")] {
            git(ws, &["config", k, v]);
        }
        git(ws, &["commit", "-qam", "a pool of 10 again"]);
        git(ws, &["push", "-q", "origin", &h.branch]);
        let sha = git(ws, &["rev-parse", "HEAD"]);
        found_ready(&self.s, &self.id, &sha);
        sha
    }
    fn gh(&self, file: &str, text: &str) {
        std::fs::write(self.s.root.path().join("fakegh").join(file), text).unwrap();
    }
    fn gh_calls(&self, what: &str) -> Vec<String> {
        std::fs::read_to_string(self.s.root.path().join("fakegh/argv.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with(what))
            .map(str::to_owned)
            .collect()
    }
    /// Pull request #7 of its branch, as GitHub has it.
    fn pull(&self, sha: &str, checks: Value) -> Value {
        json!({"number": 7, "url": "https://github.com/acme/courier/pull/7", "state": "OPEN", "headRefOid": sha,
            "isCrossRepository": false, "statusCheckRollup": checks, "baseRefName": "main", "mergeable": "MERGEABLE",
            "mergeCommit": null, "mergedAt": null})
    }
    /// GitHub merges #7 when told to: a merge commit on `main`.
    fn merges(&self, sha: &str) {
        let (work, merged) = (self.s.checkout.display(), {
            let mut v = self.pull(sha, json!([]));
            v["state"] = json!("MERGED");
            v["mergedAt"] = json!(text_of(at(0)));
            v["mergeCommit"] = json!({"oid": "MERGE"});
            v
        });
        self.gh("merged.json", &merged.to_string());
        self.gh(
            "merge.sh",
            &format!(
                "set -e\ncd {work}\ngit fetch -q origin\nT=$(git rev-parse {sha}^{{tree}})\nM=$(git commit-tree $T -p origin/main -p {sha} -m 'Merge #7')\ngit push -q origin $M:refs/heads/main\nsed \"s/MERGE\\\"/$M\\\"/\" $D/merged.json > $D/view.json\n"
            )
            .replace("$D", &self.s.root.path().join("fakegh").display().to_string()),
        );
        self.gh("view.json", &self.pull(sha, json!([])).to_string());
    }
}

fn code<T>(r: Res<T>) -> String {
    match r {
        Ok(_) => "ok".into(),
        Err(e) => e.code,
    }
}

// ------------------------------------------------------------- going back

#[tokio::test]
async fn back_to_a_version_that_served() {
    let a = trusted().await;
    let d = a.rollback(V1).await.unwrap();
    assert_eq!(a.s.writes(), [format!("POST /deployments/{V1}/rollback")]);
    // It says who made it, and whose project it is, whatever the page shows.
    assert_eq!(d.by.as_ref().unwrap().agent, a.id);
    assert!(
        d.console_url.contains("courier") && !d.console_url.contains("shop"),
        "{}",
        d.console_url
    );
    let act = a.last();
    assert_eq!(
        (
            act.outcome,
            act.undo.as_deref(),
            act.deployment_id.as_deref(),
            act.target.as_str()
        ),
        (ActOutcome::Sent, Some(V2), Some(d.id.as_str()), V1)
    );
    // Its own key: the same write sent again by a retry of the network is one.
    let keys: Vec<_> =
        a.s.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.method.as_str() == "POST")
            .map(|r| r.headers["idempotency-key"].to_str().unwrap().to_string())
            .collect();
    assert_eq!(keys, [format!("iii-cloud:act:{}", act.id)]);
    // It is followed, and its end is the act's.
    a.s.cloud.lock().unwrap().serve(&d.id);
    for _ in 0..200 {
        if a.last().outcome == ActOutcome::Done {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(a.last().outcome, ActOutcome::Done);
    let known =
        a.s.h
            .ctx
            .store
            .read(|st| st.deploys.iter().find(|x| x.id == d.id).cloned().unwrap());
    assert_eq!(known.by.unwrap().agent, a.id);
}

#[tokio::test]
async fn only_back_and_only_to_what_served() {
    let a = trusted().await;
    let never = a.failed("abc1234");
    for (to, want) in [
        (V2, "ALREADY_LIVE"),
        (never.as_str(), "NOT_A_ROLLBACK_TARGET"),
        ("dddddddd-0000-4000-8000-000000000009", "INVALID_REQUEST"),
        ("../../../me", "INVALID_REQUEST"),
        (
            "d1d1d1d1-0000-4000-8000-000000000001/rollback",
            "INVALID_REQUEST",
        ),
        ("", "INVALID_REQUEST"),
    ] {
        assert_eq!(code(a.rollback(to).await), want, "{to}");
    }
    assert!(a.s.writes().is_empty() && a.acts().is_empty());
    // Back at #41: #42 is newer, and going there is no way back, so two calls never take turns for ever.
    let back = a.rollback(V1).await.unwrap();
    a.s.cloud.lock().unwrap().serve(&back.id);
    let mut on = a.on(V2);
    on.expected_serving = Some(back.id.clone());
    let e = as_agent(&a.chat, acts::rollback(&a.s.h.ctx, on))
        .await
        .unwrap_err();
    assert_eq!(e.code, "NOT_A_ROLLBACK_TARGET");
    assert_eq!(a.s.writes().len(), 1);
}

#[tokio::test]
async fn a_no_is_not_sent_and_a_lost_answer_is_not_known() {
    let a = trusted().await;
    for (status, outcome) in [
        (403, ActOutcome::NotSent),
        (409, ActOutcome::NotSent),
        (503, ActOutcome::Unknown),
    ] {
        a.s.cloud.lock().unwrap().refuse = Some(status);
        assert!(a.rollback(V1).await.is_err());
        assert_eq!(a.last().outcome, outcome, "{status}");
    }
}

#[tokio::test]
async fn nothing_is_written_without_the_reach() {
    let s = setup().await;
    let made = s.start(fix()).await;
    let a = Agent {
        chat: made.session_id.unwrap(),
        id: made.id,
        s,
    };
    let sha = a.fixed();
    let failed = a.failed(&sha);
    let all = [
        code(a.rollback(V1).await),
        code(a.retry(&failed).await),
        code(a.cancel(&failed).await),
        code(a.restart(Some("web"), None).await),
        code(a.restart(None, Some(true)).await),
        code(a.set("POOL_SIZE", "12").await),
        code(a.deploy().await),
    ];
    assert!(
        all.iter().all(|c| c == "PRODUCTION_IS_THE_PERSONS"),
        "{all:?}"
    );
    a.reach(Reach::Look).await;
    assert_eq!(code(a.rollback(V1).await), "NOT_AUTHORIZED");
    // And with it, from another chat.
    a.reach(Reach::Production).await;
    let other = as_agent("s-other", acts::rollback(&a.s.h.ctx, a.on(V1))).await;
    assert_eq!(code(other), "NOT_YOUR_HANDOFF");
    assert!(a.s.writes().is_empty() && a.gh_calls("pr create").is_empty());
}

// ------------------------------------------------------------- the others

#[tokio::test]
async fn a_failed_one_again_only_of_what_its_check_found_ready() {
    let a = trusted().await;
    let sha = a.fixed();
    let (own, other) = (a.failed(&sha), a.failed("abc1234"));
    assert_eq!(code(a.retry(&other).await), "NOT_READY");
    assert_eq!(code(a.retry(V1).await), "NOT_RETRYABLE");
    // Its commit is only what somebody said of an upload.
    let uploaded = a.failed(&sha);
    {
        let mut c = a.s.cloud.lock().unwrap();
        let d = c.deployments.iter_mut().find(|d| d["id"] == *uploaded);
        d.unwrap()["source"] = json!({"kind": "upload"});
    }
    assert_eq!(code(a.retry(&uploaded).await), "ASK_THE_PERSON");
    assert!(a.s.writes().is_empty());
    let d = a.retry(&own).await.unwrap();
    assert_eq!(a.s.writes(), [format!("POST /deployments/{own}/retry")]);
    assert_eq!(d.by.unwrap().agent, a.id);
}

#[tokio::test]
async fn one_on_its_way_stops() {
    let a = trusted().await;
    assert_eq!(code(a.cancel(V1).await), "NOT_RUNNING");
    let id = a.s.cloud.lock().unwrap().made("push", "abc1234")["id"]
        .as_str()
        .unwrap()
        .to_string();
    let out = a.cancel(&id).await.unwrap();
    assert_eq!(a.s.writes(), [format!("POST /deployments/{id}/cancel")]);
    // Nothing to go back to: what serves is what served.
    assert_eq!((out.act.outcome, out.act.undo), (ActOutcome::Done, None));
    assert_eq!(out.act.note.as_deref(), Some("#43 was stopped."));
}

#[tokio::test]
async fn a_restart_is_of_a_group_there_is() {
    let a = trusted().await;
    for (group, engine) in [
        (None, None),
        (None, Some(false)),
        (Some("web"), Some(true)),
        (Some("iii"), None),
        (Some("jobs"), None),
        (Some("web/../../engine"), None),
    ] {
        assert_eq!(
            code(a.restart(group, engine).await),
            "INVALID_REQUEST",
            "{group:?} {engine:?}"
        );
    }
    assert!(a.s.writes().is_empty());
    a.restart(Some("web"), None).await.unwrap();
    let out = a.restart(None, Some(true)).await.unwrap();
    assert_eq!(
        a.s.writes(),
        [
            "POST /machines/groups/web/restart",
            "POST /machines/engine/restart"
        ]
    );
    assert_eq!(
        (out.environment.as_str(), out.act.target.as_str()),
        ("production", "engine")
    );
}

#[tokio::test]
async fn a_variable_and_never_a_secret() {
    let a = trusted().await;
    a.s.cloud.lock().unwrap().variables.push(
        json!({"name": "ENDPOINT", "type": "variable", "value": "https://u:pw@pay.example.test", "status": "set"}),
    );
    for (name, value, want) in [
        ("PAY_KEY", "1", "SECRET_IS_THE_PERSONS"),
        ("SESSION_TOKEN", "1", "SECRET_IS_THE_PERSONS"),
        // Its value would be readable by the whole team.
        ("POOL_SIZE", SECRET, "SECRET_IS_THE_PERSONS"),
        ("POOL_SIZE", "ghp_abcdefghijklmnop", "SECRET_IS_THE_PERSONS"),
        ("III_ENGINE", "1", "RESERVED_NAME"),
        ("IIICLOUD_X", "1", "RESERVED_NAME"),
        ("DATABASE_URL", "x", "DATABASE_FROM_CLOUD"),
        ("NODE_OPTIONS", "x", "NOT_READ_BY_FILE"),
        ("POOL_SIZE", "10", "ALREADY_SET"),
        ("POOL_SIZE", "", "INVALID_REQUEST"),
        ("POOL_SIZE", "1\nX=2", "INVALID_REQUEST"),
        ("../machines", "1", "INVALID_REQUEST"),
        ("pool", "1", "INVALID_REQUEST"),
    ] {
        assert_eq!(code(a.set(name, value).await), want, "{name}={value}");
    }
    assert!(a.s.writes().is_empty());
    let out = a.set("POOL_SIZE", "12").await.unwrap();
    assert_eq!(
        (out.act.value.as_deref(), out.act.was.as_deref()),
        (Some("12"), Some("10"))
    );
    let (write, body) = a.s.cloud.lock().unwrap().writes[0].clone();
    assert_eq!(write, "PUT /variables/POOL_SIZE");
    assert_eq!(body, json!({"type": "variable", "value": "12"}));
    // The value before reads like a secret: it is not written down.
    let out = a.set("ENDPOINT", "https://pay.example.test").await.unwrap();
    assert_eq!(out.act.was, None);
}

#[tokio::test]
async fn a_name_its_own_copy_reads_is_not_yet_productions() {
    let a = trusted().await;
    let ws = a.s.handoff(&a.id).workspace_path;
    let file = std::path::Path::new(&ws).join("worker-compose.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}      PRELOAD: ${{PRELOAD}}\n")).unwrap();
    assert_eq!(code(a.set("PRELOAD", "x").await), "NOT_READ_BY_FILE");
}

#[tokio::test]
async fn a_variable_of_production_takes_the_persons_role() {
    let a = trusted().await;
    let mut conn = a.s.h.ctx.conn().await;
    conn.teams
        .iter_mut()
        .for_each(|t| t.role = "developer".into());
    a.s.h.ctx.set_connection(conn);
    assert_eq!(code(a.set("POOL_SIZE", "12").await), "ROLE_REQUIRED");
    assert!(a.s.writes().is_empty());
}

// ------------------------------------------------------------- its fix, to production

#[tokio::test]
async fn it_opens_the_pull_request_merges_it_and_deploys_the_merge() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    let f = a.s.root.path().join("fakegh");
    a.gh("one.json", &format!("[{}]", a.pull(&sha, json!([]))));
    a.gh(
        "create.sh",
        &format!(
            "cp {0}/one.json {0}/list.json\necho https://github.com/acme/courier/pull/7\n",
            f.display()
        ),
    );
    let d = a.deploy_and_push("main").await.unwrap();
    let main = git(&a.s.origin, &["rev-parse", "main"]);
    assert_eq!((d.pr, d.commit.sha.as_str()), (Some(7), main.as_str()));
    assert_eq!(d.by.unwrap().agent, a.id);
    let created = a.gh_calls("pr create").join("\n");
    assert!(created.contains("--repo acme/courier") && created.contains("--base main"));
    // What it wrote calls nobody and closes nothing.
    assert!(
        !created.contains("#12") && !created.contains("@leo"),
        "{created}"
    );
    let merged = a.gh_calls("pr merge");
    assert_eq!(merged.len(), 1);
    assert!(merged[0].contains(&format!("--match-head-commit {sha}")));
    assert!(!merged[0].contains("--admin"));
    let act = a.last();
    assert_eq!(
        (act.outcome, act.undo.as_deref(), act.target.as_str()),
        (ActOutcome::Sent, Some(V2), sha.as_str())
    );
    let pr =
        a.s.handoff(&a.id)
            .live
            .changed
            .unwrap()
            .pull_request
            .unwrap();
    assert_eq!(pr.number, 7);
}

#[tokio::test]
async fn the_pull_request_is_its_own_at_the_checked_commit() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    // A fork's branch of the same name, and one of an older commit: neither is it.
    let mut fork = a.pull(&sha, json!([]));
    fork["isCrossRepository"] = json!(true);
    fork["number"] = json!(5);
    let mut old = a.pull(&a.s.v2, json!([]));
    old["number"] = json!(6);
    a.gh("list.json", &json!([fork, old]).to_string());
    a.gh("create.out", "https://github.com/acme/courier/pull/7\n");
    assert_eq!(code(a.deploy().await), "GH_FAILED");
    assert!(a.gh_calls("pr merge").is_empty());
    assert_eq!(a.last().outcome, ActOutcome::NotSent);
    // Not on GitHub: nothing is opened for something else.
    let h = a.s.handoff(&a.id);
    let ws = std::path::Path::new(&h.workspace_path);
    git(
        ws,
        &[
            "push",
            "-q",
            "-f",
            "origin",
            &format!("{}:refs/heads/{}", a.s.v2, h.branch),
        ],
    );
    assert_eq!(code(a.deploy().await), "NOT_PUSHED");
    assert_eq!(a.gh_calls("pr create").len(), 1);
}

#[tokio::test]
async fn it_waits_for_the_checks_of_its_pull_request() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    for checks in [
        json!([{"status": "IN_PROGRESS", "conclusion": ""}]),
        json!([{"status": "COMPLETED", "conclusion": "FAILURE"}]),
    ] {
        a.gh("list.json", &json!([a.pull(&sha, checks)]).to_string());
        assert_eq!(code(a.deploy().await), "PR_CHECKS");
    }
    assert!(a.gh_calls("pr merge").is_empty() && a.s.writes().is_empty());
    // None of it counts as a deployment.
    a.gh("list.json", &json!([a.pull(&sha, json!([]))]).to_string());
    a.deploy_and_push("main").await.unwrap();
}

#[tokio::test]
async fn checks_that_are_slow_to_start_are_not_taken_for_none() {
    let a = trusted().await;
    let sha = a.fixed();
    let ws = a.s.handoff(&a.id).workspace_path;
    std::fs::create_dir_all(std::path::Path::new(&ws).join(".github/workflows")).unwrap();
    a.merges(&sha);
    let f = a.s.root.path().join("fakegh").display().to_string();
    a.gh("one.json", &format!("[{}]", a.pull(&sha, json!([]))));
    a.gh(
        "two.json",
        &format!("[{}]", a.pull(&sha, json!([{"status": "QUEUED"}]))),
    );
    // GitHub lists the pull request at once, and its checks a little later.
    a.gh(
        "create.sh",
        &format!(
            "cp {f}/one.json {f}/list.json\n(sleep 0.25; cp {f}/two.json {f}/list.json) >/dev/null 2>&1 &\n"
        ),
    );
    assert_eq!(code(a.deploy().await), "PR_CHECKS");
    assert!(a.gh_calls("pr merge").is_empty() && a.s.writes().is_empty());
}

#[tokio::test]
async fn the_repositorys_own_rules_stay() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    a.gh("list.json", &json!([a.pull(&sha, json!([]))]).to_string());
    a.gh(
        "merge.sh",
        "echo 'X Pull request #7 is not mergeable: the base branch policy prohibits the merge. To use administrator privileges to immediately merge, add the `--admin` flag.' >&2\nexit 1\n",
    );
    let e = a.deploy().await.unwrap_err();
    assert_eq!(e.code, "ASK_THE_PERSON");
    assert!(!e.message.contains("admin"), "{}", e.message);
    assert_eq!(a.last().outcome, ActOutcome::NotSent);
}

#[tokio::test]
async fn a_stop_while_it_merges_takes_back_nothing_and_says_what_was_sent() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    a.gh("list.json", &json!([a.pull(&sha, json!([]))]).to_string());
    // The merge takes a moment, and the person stops it then.
    let f = a.s.root.path().join("fakegh");
    let script = std::fs::read_to_string(f.join("merge.sh")).unwrap();
    a.gh(
        "merge.sh",
        &format!(
            "touch {0}/merging\nwhile [ ! -f {0}/go ]; do sleep 0.02; done\n{script}",
            f.display()
        ),
    );
    let (out, _) = tokio::join!(a.deploy_and_push("main"), async {
        for _ in 0..1000 {
            if f.join("merging").exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        stop(&a.s.h.ctx, HandoffStopRequest { id: a.id.clone() })
            .await
            .unwrap();
        std::fs::write(f.join("go"), "").unwrap();
    });
    // iii cloud deploys what is merged: that is what happened, and it is shown.
    let act = a.last();
    assert_eq!(
        (act.outcome, act.deployment_id),
        (ActOutcome::Sent, Some(out.unwrap().id))
    );
    assert!(a.s.writes().is_empty());
    assert_eq!(code(a.rollback(V1).await), "HANDOFF_ENDED");
}

#[tokio::test]
async fn a_stop_before_the_merge_merges_nothing() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    a.gh("one.json", &format!("[{}]", a.pull(&sha, json!([]))));
    let f = a.s.root.path().join("fakegh");
    a.gh(
        "create.sh",
        &format!(
            "touch {0}/opening\nwhile [ ! -f {0}/go ]; do sleep 0.02; done\ncp {0}/one.json {0}/list.json\n",
            f.display()
        ),
    );
    let (out, _) = tokio::join!(a.deploy(), async {
        for _ in 0..1000 {
            if f.join("opening").exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        a.reach(Reach::Prepare).await;
        std::fs::write(f.join("go"), "").unwrap();
    });
    assert_eq!(code(out), "PRODUCTION_IS_THE_PERSONS");
    assert!(a.gh_calls("pr merge").is_empty() && a.s.writes().is_empty());
    let act = a.last();
    assert_eq!(act.outcome, ActOutcome::NotSent);
}

#[tokio::test]
async fn a_deploy_that_lost_its_deployment_goes_on_from_the_merge() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    a.gh("list.json", &json!([a.pull(&sha, json!([]))]).to_string());
    // Merged, and iii cloud is late with the deployment.
    let e = a.deploy().await.unwrap_err();
    assert!(
        e.message.contains("#7 is merged into main"),
        "{}",
        e.message
    );
    assert!(
        e.message.contains("iii-cloud::auto::deploy"),
        "{}",
        e.message
    );
    let act = a.last();
    assert_eq!(act.outcome, ActOutcome::Sent);
    assert!(
        act.note
            .unwrap()
            .starts_with("Pull request #7 is merged into main")
    );
    let main = git(&a.s.origin, &["rev-parse", "main"]);
    a.s.cloud.lock().unwrap().made("push", &main);
    let mut merged = a.pull(&sha, json!([]));
    merged["state"] = json!("MERGED");
    a.gh("list.json", &json!([merged]).to_string());
    // The deployment is on its way: the agent waits for it like anybody.
    assert_eq!(code(a.deploy().await), "DEPLOY_BUSY");
    assert_eq!(a.gh_calls("pr merge").len(), 1);
}

#[tokio::test]
async fn what_the_person_confirms_by_pressing_is_asked() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    a.gh("list.json", &json!([a.pull(&sha, json!([]))]).to_string());
    a.s.h.ctx.store.update(|st| {
        let c = st.checks.iter_mut().find(|c| c.commit == sha).unwrap();
        c.plan.confirmations.resources =
            vec![serde_json::from_value(json!({"kind": "database", "alias": "main"})).unwrap()];
    });
    assert_eq!(code(a.deploy().await), "ASK_THE_PERSON");
    a.s.h.ctx.store.update(|st| {
        let c = st.checks.iter_mut().find(|c| c.commit == sha).unwrap();
        c.plan.confirmations.resources.clear();
        c.manifest = Some("other/worker-compose.yaml".into());
    });
    assert_eq!(code(a.deploy().await), "ASK_THE_PERSON");
    assert!(a.gh_calls("pr merge").is_empty() && a.s.writes().is_empty());
}

#[tokio::test]
async fn others_landed_since_so_it_checks_again() {
    let a = trusted().await;
    let sha = a.fixed();
    a.merges(&sha);
    a.gh("list.json", &json!([a.pull(&sha, json!([]))]).to_string());
    let dir = &a.s.checkout;
    git(dir, &["checkout", "-q", "--detach", "origin/main"]);
    std::fs::write(dir.join("mira.txt"), "hers\n").unwrap();
    git(dir, &["add", "mira.txt"]);
    git(dir, &["commit", "-qm", "Mira's"]);
    git(dir, &["push", "-q", "origin", "HEAD:main"]);
    assert_eq!(code(a.deploy().await), "MAIN_MOVED");
    // Merged by hand, and the branch went on after it: the merge is not deployed over what came later.
    git(
        dir,
        &[
            "push",
            "-q",
            "-f",
            "origin",
            &format!("{sha}:refs/heads/main"),
        ],
    );
    git(dir, &["checkout", "-q", "--detach", &sha]);
    std::fs::write(dir.join("leo.txt"), "his\n").unwrap();
    git(dir, &["add", "leo.txt"]);
    git(dir, &["commit", "-qm", "Leo's"]);
    git(dir, &["push", "-q", "origin", "HEAD:main"]);
    a.gh("list.json", "[]");
    assert_eq!(code(a.deploy().await), "MAIN_MOVED");
    assert!(a.gh_calls("pr merge").is_empty() && a.s.writes().is_empty());
}

#[tokio::test]
async fn what_is_not_production_it_deploys_as_before() {
    let s = setup().await;
    let made = s
        .start(HandoffRequest {
            environment_id: Some(STAGING.into()),
            ..fix()
        })
        .await;
    let a = Agent {
        chat: made.session_id.unwrap(),
        id: made.id,
        s,
    };
    let sha = a.fixed();
    let d = a.deploy_and_push("iii-cloud/staging").await.unwrap();
    assert_eq!((d.commit.sha.as_str(), d.pr), (sha.as_str(), None));
    assert_eq!(git(&a.s.origin, &["rev-parse", "iii-cloud/staging"]), sha);
    assert!(a.gh_calls("pr").is_empty());
    assert!(!a.last().production);
}
