//! A person's yes to a script, on the mock engine of `ext_turn_tests.rs`.
use super::*;
use crate::functions::ext_turn::tests::Stack;
use crate::functions::projects::{self, ProjectsListRequest, ProjectsListResponse};

struct Shop {
    stack: Stack,
    /// Holds the projects file.
    _dir: tempfile::TempDir,
    id: String,
}

fn script(id: &str, command: &str) -> Value {
    json!({ "id": id, "name": id, "command": command })
}

fn invocation(worker: Option<&str>, metadata: Option<Value>) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: CONFIRM_ID.into(),
        invocation_id: "inv".into(),
        caller: worker.map(|name| iii_sdk::protocol::Caller {
            worker_name: Some(name.into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata,
        traceparent: None,
        baggage: None,
    }
}

/// A press on a page of the ADE.
pub(crate) fn a_press() -> iii_sdk::InvocationCtx {
    invocation(Some("browser:0a1b2c3d"), None)
}

impl Shop {
    /// A project with the scripts `setup` (`make`) and `bye` (`make down`).
    async fn new() -> Self {
        let stack = Stack::new().await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = (*stack.deps.cfg().await).clone();
        cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
        crate::configuration::apply_config(&stack.deps.config, cfg).await;
        let request = json!({ "name": "shop", "color": "teal", "folders": ["/w/shop"],
            "scripts": [script("setup", "make"), script("bye", "make down")] });
        let request = serde_json::from_value(request).unwrap();
        let made = projects::create(&stack.deps, request).await.unwrap();
        Self {
            stack,
            _dir: dir,
            id: made.project.id,
        }
    }

    async fn confirm(&self, seen: &[(&str, &str)]) -> Result<Project, HarnessError> {
        let seen = seen.iter().map(|(id, command)| SeenScript {
            id: id.to_string(),
            command: command.to_string(),
            on_worktree_create: false,
            on_done: false,
        });
        self.confirm_as(a_press(), seen.collect()).await
    }

    async fn confirm_as(
        &self,
        ctx: iii_sdk::InvocationCtx,
        scripts: Vec<SeenScript>,
    ) -> Result<Project, HarnessError> {
        let request = ConfirmScriptsRequest {
            project_id: self.id.clone(),
            scripts,
        };
        let yes = projects::confirm_scripts(&self.stack.deps, request);
        Ok(iii_sdk::scope(ctx, yes).await?.project)
    }

    /// Store `scripts` as the project's, and answer the confirmed ones.
    async fn update(&self, scripts: Vec<Value>) -> Vec<String> {
        let request = json!({ "id": self.id, "scripts": scripts });
        let request = serde_json::from_value(request).unwrap();
        let updated = projects::update(&self.stack.deps, request).await.unwrap();
        let listed = self.listed().await;
        assert_eq!(confirmed(&updated.project), listed);
        listed
    }

    async fn listed(&self) -> Vec<String> {
        let request = ProjectsListRequest { version: Some(2) };
        let list = projects::list(&self.stack.deps, request).await.unwrap();
        let ProjectsListResponse::Projects(list) = list else {
            panic!("the projects were asked for");
        };
        confirmed(&list.projects[0])
    }

    fn unreadable(&self) {
        let key = (SCOPE.to_string(), self.id.clone());
        let mut data = self.stack.data.lock().unwrap();
        data.state.insert(key, json!("unreadable"));
    }

    fn row(&self) -> Value {
        let key = (SCOPE.to_string(), self.id.clone());
        let data = self.stack.data.lock().unwrap();
        data.state.get(&key).cloned().unwrap_or_default()
    }
}

/// The scripts that say `confirmed: true`. No other says anything about it.
fn confirmed(project: &Project) -> Vec<String> {
    let said = |script: &&Value| match script.get(FLAG) {
        None => false,
        Some(flag) => {
            assert_eq!(flag, &json!(true));
            true
        }
    };
    let ids = project.scripts.iter().filter(said);
    ids.map(|script| script["id"].as_str().unwrap().to_string())
        .collect()
}

// Prevents: a yes that covers a command nobody saw, and one asked for again
// because the script got another name or place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_holds_for_the_very_command_it_was_given_for() {
    let shop = Shop::new().await;
    assert!(shop.listed().await.is_empty());
    let project = shop.confirm(&[("setup", "make")]).await.unwrap();
    assert_eq!(confirmed(&project), ["setup"]);
    shop.confirm(&[("bye", "make down")]).await.unwrap();
    assert_eq!(shop.listed().await, ["setup", "bye"]);
    assert!(!shop.row().to_string().contains("make"), "only digests");

    let renamed = json!({ "id": "setup", "name": "Get ready", "command": "make", "icon": "build" });
    let moved = vec![script("bye", "make down"), renamed.clone()];
    assert_eq!(shop.update(moved).await, ["bye", "setup"]);

    // Changed, and changed back: asked again all the same.
    let changed = vec![script("bye", "make down --all"), renamed.clone()];
    assert_eq!(shop.update(changed).await, ["setup"]);
    let back = vec![script("bye", "make down"), renamed];
    assert_eq!(shop.update(back).await, ["setup"]);

    // Removed scripts and projects take it along.
    shop.confirm(&[("bye", "make down")]).await.unwrap();
    let left = vec![script("bye", "make down")];
    assert_eq!(shop.update(left).await, ["bye"]);
    assert_eq!(shop.row()["scripts"].as_object().unwrap().len(), 1);
    let gone = serde_json::from_value(json!({ "id": shop.id })).unwrap();
    projects::delete(&shop.stack.deps, gone).await.unwrap();
    assert!(shop.row().is_null());
}

// Prevents: a yes to what the person saw stored for what somebody made of it
// in the meantime.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_kept_when_one_command_differs() {
    let shop = Shop::new().await;
    let seen = [("setup", "make"), ("bye", "make  down"), ("gone", "ls")];
    let refused = shop.confirm(&seen).await.unwrap_err();
    assert_eq!(refused.rejected_code().as_deref(), Some("scripts_changed"));
    let refused = refused.to_string();
    let body: Value = serde_json::from_str(&refused).unwrap();
    assert_eq!(body["scripts"], json!(["bye", "gone"]));
    assert!(!refused.contains("make"), "{refused}");
    assert!(shop.row().is_null());

    let request = json!({ "project_id": "prj_none", "scripts": [] });
    let request = serde_json::from_value(request).unwrap();
    let unknown = projects::confirm_scripts(&shop.stack.deps, request);
    let unknown = iii_sdk::scope(a_press(), unknown).await;
    let code = unknown.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("not_found"));
}

// Prevents: a late yes to an old command that is kept, or that takes the place of
// the yes to the new one, and one an edit's clean-up has missed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_and_an_edit_at_the_same_time_end_with_what_the_project_holds() {
    let shop = Shop::new().await;
    let deps = &shop.stack.deps;
    let old = SeenScript::of(&script("setup", "make")).unwrap();
    shop.update(vec![script("setup", "make all")]).await;
    shop.confirm(&[("setup", "make all")]).await.unwrap();
    // The person's other page had shown the project from before that edit.
    let late = keep(deps, &shop.id, std::slice::from_ref(&old)).await;
    let code = late.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("scripts_changed"));
    assert_eq!(shop.listed().await, ["setup"]);

    // Stored after the edit's own clean-up was through.
    let key = (SCOPE.to_string(), shop.id.clone());
    let row = json!({ "project_id": shop.id, "scripts": { "setup": old.digest() } });
    shop.stack.data.lock().unwrap().state.insert(key, row);
    prune(deps, &shop.id).await.unwrap();
    assert!(shop.row().is_null());
}

// Prevents: a yes that stays because something else about the edit failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_script_loses_its_yes_when_the_chats_cannot_be_moved() {
    let shop = Shop::new().await;
    shop.confirm(&[("setup", "make")]).await.unwrap();
    {
        let mut data = shop.stack.data.lock().unwrap();
        let none = json!({ "sessions": "none" });
        data.answers.insert("session::list".into(), none);
    }
    let request = json!({ "id": shop.id, "folders": ["/w/shop", "/w/api"],
        "bring_existing": true, "scripts": [script("setup", "make all")] });
    let request = serde_json::from_value(request).unwrap();
    let failed = projects::update(&shop.stack.deps, request).await;
    assert!(failed.is_err());
    assert!(shop.row().is_null());
}

// Prevents: a script confirmed as a button that somebody makes run by itself,
// in each new worktree or when a chat is archived.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_covers_when_the_script_runs() {
    let shop = Shop::new().await;
    shop.confirm(&[("bye", "make down")]).await.unwrap();
    for flag in ["on_done", "on_worktree_create"] {
        let mut by_itself = script("bye", "make down");
        by_itself[flag] = json!(true);
        assert!(shop.update(vec![by_itself.clone()]).await.is_empty());

        // What the person saw did not say so: it is not what the record holds.
        let refused = shop.confirm(&[("bye", "make down")]).await.unwrap_err();
        assert_eq!(refused.rejected_code().as_deref(), Some("scripts_changed"));
        let seen = SeenScript::of(&by_itself).unwrap();
        let project = shop.confirm_as(a_press(), vec![seen]).await.unwrap();
        assert_eq!(confirmed(&project), ["bye"]);
    }
    // `false` and no flag are the same.
    let mut button = script("bye", "make down");
    assert!(shop.update(vec![button.clone()]).await.is_empty());
    shop.confirm(&[("bye", "make down")]).await.unwrap();
    button["on_done"] = json!(false);
    assert_eq!(shop.update(vec![button]).await, ["bye"]);
}

// Prevents: an agent that says yes to a command in the person's name, by a
// function call or with the iii command line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_persons_own_clients_say_yes() {
    let shop = Shop::new().await;
    let page = "browser:0a1b2c3d";
    let stamp = crate::clients::engine::session_stamp("s1");
    let mut observer = a_press();
    observer.activation = Some(iii_sdk::protocol::Activation {
        observer_id: "obs".into(),
        activation_id: None,
    });
    let mut refused = vec![
        invocation(Some(page), Some(stamp)),
        observer,
        invocation(None, None),
    ];
    let others = [
        "iii-cli:call",
        "laptop:4242",
        "browser",
        "browser:1",
        "browser:0a1b2c3d:x",
        "ide-android-0a1b2c3d",
        "code-runner",
        "sandbox-code-runner:0a1b2c3d",
        "harness",
        "",
    ];
    refused.extend(others.map(|name| invocation(Some(name), None)));
    let seen = SeenScript::of(&script("setup", "make")).unwrap();
    for ctx in refused {
        let who = format!("{:?}", ctx.caller);
        let answer = shop.confirm_as(ctx, vec![seen.clone()]).await;
        let code = answer.unwrap_err().rejected_code();
        assert_eq!(code.as_deref(), Some("person_only"), "{who}");
    }
    assert!(shop.row().is_null());

    for client in [
        page,
        "ide-android-4f2a9c1e7b30-0a1b2c3d",
        "ide-apple-4F2A9C1E7B30-0a1b2c3d",
        "iii-desktop-0a1b2c3d",
    ] {
        let ctx = invocation(Some(client), Some(json!({ "k": 1 })));
        let project = shop.confirm_as(ctx, vec![seen.clone()]).await.unwrap();
        assert_eq!(confirmed(&project), ["setup"], "{client}");
    }
}

// Prevents: a `confirmed` taken for a yes that nobody gave.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_confirmed_in_a_request_or_a_record_counts_for_nothing() {
    let shop = Shop::new().await;
    let mut sent = script("setup", "make");
    sent[FLAG] = json!(true);
    assert!(shop.update(vec![sent.clone()]).await.is_empty());

    let path = shop.stack.deps.cfg().await.projects_file_path.clone();
    let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        file["projects"][0]["scripts"],
        json!([script("setup", "make")])
    );
    file["projects"][0]["scripts"] = json!([sent]);
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(shop.listed().await.is_empty());

    // A store that can't be read confirms nothing, and the list still answers.
    shop.confirm(&[("setup", "make")]).await.unwrap();
    shop.unreadable();
    assert!(shop.listed().await.is_empty());
}
