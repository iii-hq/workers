//! What the agent of any conversation is told of the person's words that ask to put a fix live (`src/heard.rs`), or to
//! publish their commits (`src/publish.rs`), before the first step of its turn: a machine with two linked projects, and
//! what waits for the person in it.

mod support;

use std::sync::{Arc, Mutex};

use iii_cloud::types::*;
use serde_json::{Value, json};
use support::repo::{Repo, git, repo};
use support::{Fake, Harness, harness};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACME: &str = "11111111-1111-4111-8111-111111111111";

/// A machine whose folder is linked to the projects of its iii cloud, and a conversation on it.
struct Talk {
    h: Harness,
    /// What waits for the person, as the control plane lists it.
    open: Arc<Mutex<Value>>,
    server: MockServer,
    _repo: Repo,
}

/// A project with one environment, `production`, and its newest deployment.
fn project(name: &str, latest: Value) -> Value {
    json!({
        "id": format!("p-{name}"), "name": name, "endpoint_slug": name,
        "repository": { "id": 1, "full_name": "ada/hello-iii", "default_branch": "main" },
        "environments": [{
            "id": format!("e-{name}"), "name": "production", "production": true, "branch": "main",
            "status": "active", "url": null, "current": null, "latest": latest, "needs": [],
        }],
    })
}

async fn get(server: &MockServer, route: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v1{route}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn serve(server: &MockServer, projects: Vec<Value>) {
    let teams = json!([{ "id": ACME, "name": "Acme", "slug": "acme" }]);
    get(server, "/me", json!({ "id": "u1", "teams": teams })).await;
    let board = format!("/teams/{ACME}/projects/summary");
    get(server, &board, json!({ "projects": projects })).await;
}

/// `from`: where the person opened the conversation.
async fn talk(from: &str, projects: Vec<Value>) -> Talk {
    let (server, repo) = (MockServer::start().await, repo());
    serve(&server, projects).await;
    let fake = Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_test");
    let h = harness(&server.uri(), fake);
    h.ctx.store.update(|s| {
        s.connection = Some(Connection {
            status: ConnStatus::Connected,
            method: Some(Method::Browser),
            ..Connection::signed_out(&server.uri())
        });
    });
    *h.ctx.cred.lock().unwrap() = Some(iii_cloud::ctx::Credential {
        method: Method::Browser,
        token: "iiia_test".into(),
    });
    let folders = json!({ "folders": [repo.checkout.to_string_lossy()] });
    let folders = serde_json::from_value(folders).unwrap();
    iii_cloud::linked::status(&h.ctx, folders).await.unwrap();
    let reference = (from == "cloud").then_some("m1");
    let context = json!({ "started_from": from, "started_from_ref": reference });
    let chat = json!({ "meta": { "metadata": { "activity_context": context } } });
    h.fake.on("session::get", move |_| Ok(chat.clone()));
    let open = Arc::new(Mutex::new(json!([])));
    let all = open.clone();
    h.fake.on("control-plane::attention::list", move |_| {
        Ok(json!({ "items": *all.lock().unwrap() }))
    });
    Talk {
        h,
        open,
        server,
        _repo: repo,
    }
}

impl Talk {
    /// These fixes wait for the person, each with what its button does.
    fn waits(&self, fixes: &[(u32, &str, &str)]) {
        let item = |(number, project, action): &(u32, &str, &str)| {
            let name = format!("Fix #{number} \u{b7} production");
            let of =
                json!({ "environment": format!("e-{project}"), "about": format!("d{number}") });
            json!({
                "id": format!("control-plane:fix:{number}"), "kind": "action_required", "state": "open",
                "title": "Fix ready \u{b7} 1 file", "name": name, "project": project,
                "subject": { "type": "fix", "value": of.to_string() },
                "actions": [{ "id": action, "label": "x" }],
            })
        };
        *self.open.lock().unwrap() = fixes.iter().map(item).collect();
    }

    /// The person writes: what the agent is told, or nothing.
    async fn hears(&self, text: &str) -> String {
        let entry = json!({ "entry_id": "e_idem_u1", "message": {
            "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 1,
        } });
        self.h.fake.on("session::messages-tail", move |_| {
            Ok(json!({ "messages": [entry.clone()] }))
        });
        let step = json!({ "session_id": "talk", "turn_id": "t1", "step": 0, "depth": 0 });
        let answer = iii_cloud::heard::before_first_step(&self.h.ctx, &step).await;
        assert_eq!(answer["decision"], "continue");
        let told = answer.pointer("/mutations/append_messages/0/content");
        let told = told.and_then(Value::as_array).into_iter().flatten();
        let told: Vec<&str> = told.filter_map(|part| part["text"].as_str()).collect();
        told.join("\n")
    }
}

/// D-234: the press is answered seconds after it, with the deploy on its way for a while yet, and the chat said
/// "put live (status: completed)".
#[tokio::test]
async fn the_agent_says_that_a_fix_is_going_live_and_never_that_it_is() {
    let (here, there) = ("Activity on this machine", "My work in iii cloud");
    for (from, shows, not) in [("chat", here, there), ("cloud", there, here)] {
        let t = talk(from, vec![project("loja-api", Value::Null)]).await;
        let one = (13, "loja-api", "deploy");
        for ready in [&[one][..], &[one, (6, "site-loja", "deploy")]] {
            t.waits(ready);
            let told = t.hears("Deploy the fix").await;
            for says in [
                "attention::respond",
                "what is going live now, by its name and its project",
                "has only begun",
                "never say that it is live, done or completed",
                "quote no status",
                "If the answer is a refusal",
                shows,
            ] {
                assert!(told.contains(says), "{from} {says}: {told}");
            }
            assert!(!told.contains(not), "{from}: {told}");
        }
    }
}

/// What the agent is told of the language: one line, after the orders that go by it.
fn language(told: &str) -> &str {
    let mut all = told
        .lines()
        .filter(|line| line.contains("The language they write in is"));
    let one = all.next().unwrap_or_else(|| panic!("{told}"));
    assert_eq!(all.next(), None, "{told}");
    assert!(told.contains("in the language they write in"), "{told}");
    for says in [
        "the response language that the session context names",
        "Never take it from a name",
    ] {
        assert!(one.contains(says), "{one}");
    }
    one
}

/// D-235: "Deploy the fix" was answered in Spanish and in Portuguese, by the names of the projects.
#[tokio::test]
async fn every_order_says_in_which_language_by_the_persons_own_words() {
    let shops = || {
        vec![
            project("loja-api", Value::Null),
            project("docs", Value::Null),
        ]
    };
    let t = talk("chat", shops()).await;
    let ready = [(13, "loja-api", "deploy"), (6, "docs", "deploy")];
    for (waits, text) in [
        (&ready[..1], "Deploy the fix"),
        (&ready[..], "Deploy the fix"),
        (&[], "Deploy the fix"),
        (&[], "Publique o conserto"),
        // Which one it is, asked of them.
        (&[], "Fix deployment #9"),
    ] {
        t.waits(waits);
        let told = t.hears(text).await;
        let of = format!("it is the one of these words of theirs: \u{201c}{text}\u{201d}.");
        assert!(language(&told).contains(&of), "{told}");
    }
    assert_eq!(
        t.hears("What is live now?").await,
        "",
        "nothing is said of the rest"
    );

    // In a channel too.
    let t = talk("slack", shops()).await;
    let told = t.hears("Conserte o deploy #9").await;
    assert!(
        language(&told).contains("\u{201c}Conserte o deploy #9\u{201d}"),
        "{told}"
    );
}

/// Only what they typed, on one short line, and with no secret in it.
#[tokio::test]
async fn the_words_that_say_the_language_are_theirs_and_short_and_hold_no_secret() {
    let t = talk("chat", vec![project("loja-api", Value::Null)]).await;
    let on_top = "<iii-context scope=\"machine\">\nSobre o trabalho dela.\n</iii-context>\n\n";
    let url = "postgres://ada:hunter2@db.test/shop";
    let told = t
        .hears(&format!("{on_top}Deploy the fix\nof {url}, please"))
        .await;
    let said = language(&told);
    assert!(
        said.contains("\u{201c}Deploy the fix of postgres://"),
        "{said}"
    );
    for not in ["Sobre o trabalho", "iii-context", "hunter2"] {
        assert!(!said.contains(not), "{not}: {said}");
    }
    let told = t
        .hears(&format!("Deploy the fix {}", "now ".repeat(400)))
        .await;
    assert!(language(&told).len() < 500, "{told}");
}

/// In the chat of a fix, what comes after the person's answer about a risk goes by the same line.
#[tokio::test]
async fn the_order_after_an_answer_about_a_risk_says_the_language_too() {
    use support::fixes::{asked, in_line, is, nobody_reads_the_chats, world};
    let s = world().await;
    let id = asked(&s, in_line(&s, support::fixes::FAILED))
        .await
        .unwrap()
        .id;
    nobody_reads_the_chats(&s).await;
    is(&s, &id, |h| {
        let study = h.fix.as_mut().unwrap().study.as_mut().unwrap();
        study.asked_at_ms = Some(0);
        study.risk = Some(Risk {
            kind: "destructive".into(),
            reason: "The log asks to drop a table.".into(),
            quotes: vec![],
        });
    });
    let session = s.handoff(&id).agent.session_id.unwrap();
    for (key, text, of) in [
        (
            "e_idem_u1",
            "Qual linha do log?",
            "\u{201c}Qual linha do log?\u{201d}",
        ),
        // The answer to a question holds the agent's own words.
        (
            "e_idem_ask~3Aq1",
            "Risk: Fix it anyway",
            "the one you have written to them in",
        ),
    ] {
        s.h.fake.on("session::messages-tail", move |_| {
            let content = json!([{ "type": "text", "text": text }]);
            let said = json!({ "role": "user", "content": content, "timestamp": 1 });
            Ok(json!({ "messages": [{ "entry_id": key, "message": said }] }))
        });
        let step = json!({ "session_id": session, "turn_id": "t9", "step": 0, "depth": 0 });
        let answer = iii_cloud::heard::before_step(&s.h.ctx, &step).await;
        let told = answer.pointer("/mutations/append_messages/0/content");
        let told = told.and_then(Value::as_array).into_iter().flatten();
        let told: Vec<&str> = told.filter_map(|part| part["text"].as_str()).collect();
        let told = told.join("\n");
        assert!(language(&told).contains(of), "{told}");
    }
}

/// The newest deployment of a project, that failed.
fn failed(number: u32) -> Value {
    json!({ "id": format!("d{number}"), "number": number, "status": "failed" })
}

/// With no fix to put live, the chat said that and stopped, with two deployments failed on the screen.
#[tokio::test]
async fn with_nothing_to_put_live_the_person_is_told_what_failed_and_how_a_fix_begins() {
    let shops = [
        ("loja-api", 13),
        ("site-loja", 6),
        ("docs", 2),
        ("blog", 21),
    ];
    let shops = |n: usize| {
        shops[..n]
            .iter()
            .map(|(name, n)| project(name, failed(*n)))
            .collect()
    };
    let t = talk("chat", shops(2)).await;
    let told = t.hears("Deploy the fix").await;
    for says in [
        "No fix is ready or being made.",
        "Failed, and with no fix yet: #13 of loja-api \u{b7} production; #6 of site-loja \u{b7} production.",
        "writing \u{201c}fix #13 of loja-api\u{201d} here, in these very words",
        "begin no fix",
        "in two short sentences",
    ] {
        assert!(told.contains(says), "{says}: {told}");
    }
    assert!(!told.contains("attention::respond"), "{told}");
    // The one they spoke of goes first.
    let told = t.hears("Deploy the fix of site-loja").await;
    assert!(told.contains("no fix yet: #6 of site-loja"), "{told}");
    assert!(
        told.contains("\u{201c}fix #6 of site-loja\u{201d}"),
        "{told}"
    );
    // One that waits for something else has its fix.
    t.waits(&[(13, "loja-api", "review")]);
    let told = t.hears("Deploy the fix").await;
    assert!(told.contains("no fix yet: #6 of site-loja"), "{told}");
    assert!(!told.contains("#13 of loja-api"), "{told}");
    // Nothing began, and nothing is offered of what is none of theirs to ask.
    let began = |s: &iii_cloud::store::State| s.handoffs.len() + s.fix_queue.len();
    assert_eq!(t.h.ctx.store.read(began), 0);

    // Of many, three.
    let t = talk("chat", shops(4)).await;
    let told = t.hears("Deploy the fix").await;
    assert!(
        told.contains("#2 of docs \u{b7} production; and 1 more."),
        "{told}"
    );
    assert!(!told.contains("blog"), "{told}");

    // With none failed there is nothing to offer.
    let live = json!({ "id": "d14", "number": 14, "status": "in_progress" });
    let t = talk("chat", vec![project("loja-api", live)]).await;
    let told = t.hears("Deploy the fix").await;
    assert!(
        told.contains("No fix is ready or being made. Say so in one short sentence"),
        "{told}"
    );
}

/// iii cloud's conversation is told how, and of no project: this worker does not know which are shared with it.
#[tokio::test]
async fn the_conversation_of_iii_cloud_is_told_how_a_fix_begins_and_not_what_failed() {
    let t = talk("cloud", vec![project("loja-api", failed(13))]).await;
    let told = t.hears("Deploy the fix").await;
    assert!(
        told.contains("\u{201c}fix #<number> of <project>\u{201d}"),
        "{told}"
    );
    assert!(
        !told.contains("loja-api") && !told.contains("#13"),
        "{told}"
    );
}

/// The words they are given are the ones that begin it; from then on it is not one that has no fix.
#[tokio::test]
async fn the_words_the_person_is_given_begin_the_fix() {
    let t = talk("chat", vec![project("loja-api", failed(13))]).await;
    let route = format!("/teams/{ACME}/environments/e-loja-api/deployments");
    get(&t.server, &route, json!({ "deployments": [failed(13)] })).await;
    let told = t.hears("fix #13 of loja-api").await;
    assert!(
        told.contains("The fix of #13 of loja-api \u{b7} production begins now"),
        "{told}"
    );
    // In line again, whatever became of its start, which has no agent here.
    t.h.ctx.store.update(|s| {
        for q in &mut s.fix_queue {
            q.left_at_ms = None;
        }
        assert_eq!(s.fix_queue.len() + s.handoffs.len(), 1);
    });
    let told = t.hears("Deploy the fix").await;
    assert!(!told.contains("no fix yet"), "{told}");
}

/// A fix of a deployment in the store of this machine, with its agent in this state.
fn a_fix(number: u32, project: &str, agent: &str, also: &[&str]) -> Handoff {
    let checkout = json!({
        "branch": "main", "head": "x", "dirty": false, "changed_files": [], "ahead": 0, "behind": 0,
    });
    let of = json!({
        "path": "/x", "repository": "ada/hello-iii", "checkout": checkout, "teams": [],
        "cloud_projects": [], "other_cloud_projects": [], "environments": [], "default_branch": "main",
        "environment": null, "importable": null, "github_access": null, "workspace": null,
        "fell_back_from": null, "cloud_project": null, "team": null,
    });
    let id = format!("h{number}");
    serde_json::from_value(json!({
        "id": id, "marker": "", "environment_id": format!("e-{project}"), "check_id": null,
        "kind": "deploy_fix", "deployment_id": format!("d{number}"), "asked_at_ms": 1,
        "agent": {
            "handoff_id": id, "session_id": format!("s{number}"), "state": agent, "started_at": "x",
            "last_activity_at": null, "steps": 0, "current": null, "question": null,
            "question_source": "approval",
        },
        "fix": {
            "project": of, "project_id": null, "deployment_number": number, "incident_id": null,
            "errors_since": null, "worker": null, "evidence": [], "study": null, "pull": null, "also": also,
        },
    }))
    .unwrap()
}

/// A fix that an agent is at, or that waits for the person's answer, or that a ready one brings along, is there.
#[tokio::test]
async fn a_failure_whose_fix_is_on_its_way_is_not_said_to_have_none() {
    let shops = [("loja-api", 13), ("site-loja", 6), ("docs", 2)];
    let shops = shops.iter().map(|(name, n)| project(name, failed(*n)));
    let t = talk("chat", shops.collect()).await;
    for (agent, says) in [
        (
            "working",
            "the fix of #13 of loja-api \u{b7} production. Failed",
        ),
        (
            "waiting_for_you",
            "the fix of #13 of loja-api \u{b7} production, which waits for their answer in its chat. Failed",
        ),
        // It gave up: that deployment has no fix.
        ("stopped", "no fix yet: #13 of loja-api"),
    ] {
        t.h.ctx.store.update(|s| {
            s.handoffs = vec![a_fix(13, "loja-api", agent, &[])];
            s.ready_fixes = vec![a_fix(5, "site-loja", "done", &["d6"])];
        });
        let told = t.hears("Deploy the fix").await;
        assert!(told.contains(says), "{agent}: {told}");
        assert!(told.contains("#2 of docs"), "{agent}: {told}");
        assert!(!told.contains("#6 of site-loja"), "{agent}: {told}");
    }
}

// --- "Publish my commits", of which project (D-243) ---------------------------------------------------------------

impl Talk {
    /// The person's folder has this commit, and GitHub does not.
    fn commits(&self, message: &str) -> String {
        let dir = &self._repo.checkout;
        std::fs::write(dir.join("more"), message).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", message]);
        git(dir, &["rev-parse", "HEAD"])
    }

    /// The projects of their iii cloud, as it says them now.
    async fn shows(&self, projects: Vec<Value>) {
        self.server.reset().await;
        serve(&self.server, projects).await;
        self.h.ctx.linked.forget();
        let folders = json!({ "folders": [self._repo.checkout.to_string_lossy()] });
        let folders = serde_json::from_value(folders).unwrap();
        iii_cloud::linked::status(&self.h.ctx, folders)
            .await
            .unwrap();
    }

    /// The control plane says what of this machine a conversation of iii cloud hears of.
    fn shares(&self, projects: &'static [&str]) {
        self.h.fake.on("control-plane::summary::get", move |_| {
            let by = iii_activity::ExecutionContext::current().session_id;
            assert_eq!(by.as_deref(), Some("talk"), "asked as that conversation");
            let linked = projects.iter().map(|name| {
                json!({ "project_id": name, "cloud": { "projects": [{ "id": format!("p-{name}") }] } })
            });
            Ok(json!({ "projects": linked.collect::<Vec<_>>() }))
        });
    }

    /// These are the machine's projects, with their folders, and the conversation is about the one of `about`.
    fn machine_has(&self, projects: Value, about: Option<&str>, from: &str) {
        let about = json!(about);
        self.h.fake.on("harness::projects::list", move |_| {
            Ok(json!({ "projects": projects }))
        });
        let from = json!({ "started_from": from, "started_from_ref": null });
        self.h.fake.on("session::get", move |_| {
            Ok(json!({ "meta": { "metadata": { "activity_context": from, "project_id": about } } }))
        });
    }

    /// The conversation so far, the newest last: what the agent is told of its last words.
    async fn hears_after(&self, said: &[(&str, &str, &str)]) -> String {
        let entries = said.iter().map(|(id, role, text)| {
            json!({ "entry_id": id, "message": {
                "role": role, "content": [{ "type": "text", "text": text }], "timestamp": 1,
            } })
        });
        let entries: Vec<Value> = entries.collect();
        self.h.fake.on("session::messages-tail", move |_| {
            Ok(json!({ "messages": entries }))
        });
        let step = json!({ "session_id": "talk", "turn_id": "t1", "step": 0, "depth": 0 });
        let answer = iii_cloud::heard::before_first_step(&self.h.ctx, &step).await;
        let told = answer.pointer("/mutations/append_messages/0/content");
        let told = told.and_then(Value::as_array).into_iter().flatten();
        let told: Vec<&str> = told.filter_map(|part| part["text"].as_str()).collect();
        told.join("\n")
    }

    /// What was asked for in this test, each with its project and the words that go with it.
    fn asked_for(&self) -> Vec<(String, String)> {
        let queue = self.h.ctx.store.read(|s| s.fix_queue.clone());
        let of = |q: QueuedFix| {
            assert_eq!(q.request.kind, HandoffKind::Ready);
            let project = q.request.target.unwrap().cloud_project_id;
            (project, q.request.text.unwrap_or_default())
        };
        queue.into_iter().map(of).collect()
    }
}

fn has(told: &str, says: &[&str]) {
    for says in says {
        assert!(told.contains(says), "no {says:?} in {told}");
    }
}

/// A project whose production serves this commit.
fn live(name: &str, sha: &str) -> Value {
    let mut project = project(name, Value::Null);
    project["environments"][0]["current"] = json!({
        "id": format!("d-{name}"), "number": 4, "status": "ready", "type": "push",
        "commit": { "sha": sha, "message": "The first" }, "finished_at": "2026-12-22T10:05:00Z",
    });
    project
}

/// Two projects with commits to go, one that has them all, and one that serves what this machine can't have.
async fn four(from: &str) -> Talk {
    let t = talk(from, vec![]).await;
    let first = git(&t._repo.checkout, &["rev-parse", "HEAD"]);
    let last = t.commits("Explain the swaps");
    let away = "c".repeat(40);
    let all = [
        ("site-loja", &first),
        ("loja-api", &first),
        ("docs", &last),
        ("courier", &away),
    ];
    t.shows(all.map(|(name, sha)| live(name, sha)).into()).await;
    t
}

/// The agent asked for the folder, the remote and the branch, which this worker knows. What it does not know is which
/// project they mean.
#[tokio::test]
async fn in_doubt_of_which_project_the_person_is_asked_by_name_and_the_name_is_enough() {
    let t = four("chat").await;
    let told = t.hears("Publish my commits").await;
    has(
        &told,
        &[
            "Nothing began: they do not say of which project.",
            "With commits that are not live: loja-api (“Explain the swaps”); site-loja (“Explain the swaps”).",
            "Not known now: courier.",
            "as in “Publish my commits of loja-api”",
            "ask for no folder, path, remote or branch",
            "Never push, merge or deploy their commits yourself",
        ],
    );
    assert!(!told.contains("docs"), "{told}");
    let told = t
        .hears("Publique os meus commits do site-loja e da loja-api")
        .await;
    has(
        &told,
        &["Nothing began: they may mean more than one project"],
    );
    assert!(t.asked_for().is_empty());

    let asked = ("e_idem_u1", "user", "Publish my commits");
    let agent = (
        "a1",
        "assistant",
        "Of which project: loja-api or site-loja?",
    );
    // The name says of what only when that was asked for, and only in their own words.
    let other = ("e_idem_u1", "user", "Read the README");
    let name = ("e_idem_u2", "user", "O site-loja, por favor");
    let picked = ("e_idem_ask~3Aq1", "user", "site-loja");
    let more = ("e_idem_u2", "user", "Read the code of site-loja");
    for said in [
        [other, agent, name],
        [asked, agent, picked],
        [asked, agent, more],
    ] {
        assert_eq!(t.hears_after(&said).await, "", "{said:?}");
    }
    assert!(t.asked_for().is_empty());
    let told = t.hears_after(&[asked, agent, name]).await;
    has(
        &told,
        &["“Publish commits \u{b7} production” of site-loja begins now"],
    );
    let words = "Publish my commits\n\nO site-loja, por favor";
    assert_eq!(t.asked_for(), [("p-site-loja".into(), words.into())]);
}

#[tokio::test]
async fn a_conversation_of_iii_cloud_hears_only_of_the_projects_that_are_shared_with_it() {
    let t = four("cloud").await;
    t.shares(&["loja-api", "docs"]);
    let told = t.hears("Publish my commits").await;
    has(
        &told,
        &["With commits that are not live: loja-api (“Explain the swaps”)."],
    );
    let hidden = |told: &str| !told.contains("site-loja") && !told.contains("courier");
    assert!(hidden(&told), "{told}");
    // Nor by its name, nor what it has.
    let told = t.hears("Publish my commits of site-loja").await;
    has(
        &told,
        &[
            "Nothing began: no project that is shared with this conversation has that name.",
            "loja-api",
        ],
    );
    assert!(
        hidden(told.split("The language they write in is").next().unwrap()),
        "{told}"
    );

    // Which ones are shared is not known: none is named, and the name they write is enough.
    t.h.fake.on("control-plane::summary::get", |_| {
        Err(iii_cloud::error::CloudError::invalid("not now"))
    });
    let told = t.hears("Publish my commits").await;
    has(&told, &["as in “Publish my commits of <project>”"]);
    assert!(hidden(&told) && !told.contains("loja-api"), "{told}");
    assert!(t.asked_for().is_empty());
    let told = t.hears("Publique os meus commits do site-loja").await;
    has(&told, &["of site-loja begins now"]);
    assert_eq!(t.asked_for().len(), 1);
}

/// "Send work" goes with a project, and a card says one: it is that one, of the many this machine has.
#[tokio::test]
async fn the_project_of_the_conversation_says_which_of_many_it_is() {
    let t = talk("cloud", vec![]).await;
    let api = repo();
    let other = "https://github.com/ada/loja-api.git";
    git(&api.checkout, &["config", "remote.origin.url", other]);
    let first = |repo: &Repo| git(&repo.checkout, &["rev-parse", "HEAD"]);
    let site = live("site-loja", &first(&t._repo));
    let mut loja = live("loja-api", &first(&api));
    loja["repository"]["full_name"] = json!("ada/loja-api");
    for (repo, name) in [(&t._repo, "Explain the swaps"), (&api, "Round the total")] {
        std::fs::write(repo.checkout.join("more"), name).unwrap();
        git(&repo.checkout, &["add", "."]);
        git(&repo.checkout, &["commit", "-qm", name]);
    }
    t.server.reset().await;
    serve(&t.server, vec![site, loja]).await;
    t.h.ctx.linked.forget();
    let folder = |repo: &Repo| repo.checkout.to_string_lossy().into_owned();
    let folders = json!({ "folders": [folder(&t._repo), folder(&api)] });
    let folders = serde_json::from_value(folders).unwrap();
    iii_cloud::linked::status(&t.h.ctx, folders).await.unwrap();
    t.shares(&["site-loja", "loja-api"]);
    let projects = json!([
        { "id": "prj_site", "name": "site", "folders": [folder(&t._repo)] },
        { "id": "prj_api", "name": "api", "folders": [folder(&api)] },
    ]);

    t.machine_has(projects.clone(), None, "cloud");
    let told = t.hears("Ponha no ar o que eu commitei").await;
    has(
        &told,
        &["loja-api (“Round the total”); site-loja (“Explain the swaps”)"],
    );
    assert!(t.asked_for().is_empty());
    let card = "<iii-context scope=\"project\" project=\"prj_site\">\nx\n</iii-context>\n\nPublish my commits";
    for (about, text, name, commit) in [
        (
            Some("prj_api"),
            "Ponha no ar o que eu commitei",
            "loja-api",
            "Round the total",
        ),
        (None, card, "site-loja", "Explain the swaps"),
    ] {
        t.machine_has(projects.clone(), about, "cloud");
        let told = t.hears(text).await;
        let begins = format!("of {name} begins now");
        has(&told, &[&begins, &format!("It takes “{commit}”.")]);
        let of = t.asked_for().pop().unwrap().0;
        assert_eq!(of, format!("p-{name}"));
    }
}

/// In a project that iii cloud does not have, to publish the commits is to push them, and that is its agent's.
#[tokio::test]
async fn the_commits_of_a_project_that_iii_cloud_does_not_have_are_not_taken_for_another() {
    let t = talk("chat", vec![]).await;
    let first = git(&t._repo.checkout, &["rev-parse", "HEAD"]);
    t.commits("Explain the swaps");
    // With no project of iii cloud here, nothing is asked of this worker.
    assert_eq!(t.hears("Publish my commits").await, "");
    t.shows(vec![live("site-loja", &first)]).await;
    let folder = t._repo.checkout.to_string_lossy().into_owned();
    let projects = json!([
        { "id": "prj_shop", "name": "The shop", "folders": [folder] },
        { "id": "prj_notes", "name": "notes", "folders": ["/nowhere/notes"] },
        { "id": "prj_iii", "name": "iii", "folders": ["/nowhere/iii"] },
    ]);
    t.machine_has(projects.clone(), Some("prj_notes"), "chat");
    assert_eq!(t.hears("Publish my commits").await, "");
    t.machine_has(projects.clone(), Some("prj_shop"), "chat");
    assert_eq!(t.hears("Publish my commits of notes").await, "");
    // Which project the conversation is of can't be told.
    t.h.fake.on("harness::projects::list", |_| {
        Err(iii_cloud::error::CloudError::invalid("not now"))
    });
    has(
        &t.hears("Publish my commits").await,
        &["so nothing began", "ask again in a moment"],
    );
    assert!(t.asked_for().is_empty());
    // The name wins over the conversation, and "iii cloud" is no project of theirs.
    t.machine_has(projects, Some("prj_notes"), "chat");
    has(
        &t.hears("Publish my commits of the shop on iii cloud").await,
        &["of site-loja begins now"],
    );
}

#[tokio::test]
async fn words_take_commits_to_production_alone() {
    let t = talk("chat", vec![]).await;
    let first = git(&t._repo.checkout, &["rev-parse", "HEAD"]);
    let mut site = live("site-loja", &first);
    let staging = json!({
        "id": "e-staging", "name": "staging", "production": false, "branch": "iii-cloud/staging",
        "status": "active", "url": null, "current": null, "latest": null, "needs": [],
    });
    let mut lab = project("lab", Value::Null);
    lab["environments"] = json!([staging]);
    let environments = site["environments"].as_array_mut().unwrap();
    environments.push(staging);
    t.commits("Explain the swaps");
    t.shows(vec![site, lab]).await;
    let told = t.hears("Publish my commits of site-loja to staging").await;
    has(
        &told,
        &["Nothing began: they name staging, and this only takes commits to production."],
    );
    let told = t.hears("Publish my commits of lab").await;
    has(
        &told,
        &["Nothing began: lab has no production in iii cloud"],
    );
    assert!(t.asked_for().is_empty());
    let told = t
        .hears("Publish my commits of site-loja to production, not to staging")
        .await;
    has(&told, &["of site-loja begins now"]);
}

/// Both in one message: each is heard as if it were alone.
#[tokio::test]
async fn publishing_and_putting_a_fix_live_are_two_orders() {
    let t = four("chat").await;
    t.waits(&[(10, "loja-api", "deploy")]);
    let told = t
        .hears("Publish my commits of site-loja. Deploy the fix.")
        .await;
    has(
        &told,
        &[
            "of site-loja begins now",
            "Then go on with what you were doing.",
            "One fix is ready to go live: “Fix #10",
        ],
    );
    // Alone, the commits put no ready fix live.
    let told = t.hears("Publish my commits of loja-api").await;
    has(&told, &["of loja-api begins now"]);
    assert!(
        !told.contains("control-plane::attention::respond"),
        "{told}"
    );
}
