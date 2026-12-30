//! The families that workers hold: the shared crate's demo owner over its
//! stand-in CLI, and owners made of answers, to have them slow, wrong or gone.

use iii_harness_accounts::Accounts;

use super::*;
use crate::acme::Acme;

/// The demo owner, on a connection of its own.
struct Demo {
    accounts: Accounts<Acme>,
    iii: IIIClient,
}

impl Demo {
    async fn join(stack: &Stack) -> Self {
        let root = stack.dir.path().join("acme");
        let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/harness-accounts/examples/demo-owner");
        let accounts = Accounts::new(Acme {
            cli: crate_dir.join("acme.sh"),
            accounts: Some(root.join("accounts")),
            own: root.join("own"),
            play: Mutex::default(),
        });
        let iii = register_worker(&stack.engine.url, worker_options("acme-demo"));
        iii_harness_accounts::register(&iii, "provider::acme", &accounts);
        Self { accounts, iii }
    }

    async fn leave(self) {
        self.accounts.shutdown().await;
        self.iii.shutdown_async().await;
    }
}

fn info(id: &str, name: &str, multi: bool, pin: Value) -> Value {
    json!({ "id": id, "name": name, "multi": multi, "sign_in": ["device_code"],
        "can": { "add": multi, "set_default": multi, "update": multi, "remove": multi,
            "sign_out": !multi, "rules": false, "usage": true, "pin": pin },
        "runs": [id] })
}

fn account(id: &str, name: &str) -> Value {
    json!({ "id": id, "name": name, "color": "blue", "builtin": id == "default", "state": "ok",
        "usage": null, "used_by": { "conversations": 0, "windows": 0 } })
}

/// An owner made of its answers, by function.
#[derive(Clone)]
struct Owner {
    prefix: &'static str,
    info: Value,
    /// Its answers: an error's object, or a value.
    says: Arc<Mutex<BTreeMap<&'static str, Result<Value, Value>>>>,
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    iii: IIIClient,
}

impl Owner {
    async fn join(stack: &Stack, prefix: &'static str, info: Value, accounts: Value) -> Self {
        let owner = Self::new(stack, prefix, info, accounts);
        owner.register(stack).await;
        owner
    }

    fn new(stack: &Stack, prefix: &'static str, info: Value, accounts: Value) -> Self {
        let owner = Self {
            prefix,
            says: Arc::default(),
            calls: Arc::default(),
            iii: register_worker(&stack.engine.url, worker_options(prefix)),
            info,
        };
        owner.owns(true);
        owner.lists(accounts, json!([]));
        owner
    }

    async fn register(&self, stack: &Stack) {
        let (owner, prefix) = (self, self.prefix);
        for name in [
            "describe",
            "list",
            "usage::read",
            "set_default",
            "update",
            "remove",
            "sign_in::start",
            "sign_in::status",
            "sign_in::input",
            "sign_in::cancel",
        ] {
            let fake = owner.clone();
            owner.iii.register_function(
                format!("{prefix}::accounts::{name}"),
                RegisterFunction::new_async(move |mut payload: Value| {
                    payload.as_object_mut().unwrap().remove("_caller_worker_id");
                    let fake = fake.clone();
                    async move {
                        fake.calls.lock().unwrap().push((name.into(), payload));
                        let answer = fake.says.lock().unwrap().get(name).cloned();
                        match answer {
                            Some(Ok(answer)) => Ok(answer),
                            Some(Err(error)) => Err(Error::Handler(error.to_string())),
                            None => std::future::pending().await,
                        }
                    }
                })
                .metadata(json!({ "internal": true })),
            );
        }
        owner.iii.register_function(
            format!("{prefix}::accounts::on-changed"),
            RegisterFunction::new(|event: Value| Ok::<Value, Error>(event)).private(),
        );
        // Sent after the others, so they are registered once it is.
        let last = format!("{prefix}::test::ready");
        owner.iii.register_function(
            last.as_str(),
            RegisterFunction::new(|_: Value| Ok::<Value, Error>(json!({}))),
        );
        stack.once_answered(&last).await;
    }

    fn say(&self, name: &'static str, answer: Result<Value, Value>) {
        self.says.lock().unwrap().insert(name, answer);
    }

    /// It never answers `name`.
    fn hang(&self, name: &'static str) {
        self.says.lock().unwrap().remove(name);
    }

    fn owns(&self, owner: bool) {
        self.say(
            "describe",
            Ok(json!({ "contract": 1, "families": [self.info], "owner": owner, "can_own": true })),
        );
    }

    fn lists(&self, accounts: Value, sign_ins: Value) {
        let mut family = self.info.clone();
        for (field, value) in [
            ("owner", json!(self.prefix.replace("::", "-"))),
            ("state", json!("ready")),
            ("default", accounts[0]["id"].clone()),
            ("revision", json!(7)),
            ("accounts", accounts),
            ("sign_ins", sign_ins),
        ] {
            family[field] = value;
        }
        self.say("list", Ok(json!({ "contract": 1, "harnesses": [family] })));
    }

    fn calls(&self, name: &str) -> Vec<Value> {
        let calls = self.calls.lock().unwrap();
        let calls = calls.iter().filter(|(called, _)| called == name);
        calls.map(|(_, payload)| payload.clone()).collect()
    }

    async fn tell(&self, event: Value) {
        let request = CallRequest {
            function_id: format!("{}::accounts::on-changed", self.prefix),
            payload: event,
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        self.iii.call(request).await.unwrap();
    }

    fn observed(&self) -> bool {
        let id = format!("{}::accounts::on-changed", self.prefix);
        self.iii.is_observed(&id)
    }

    async fn leave(self) {
        self.iii.shutdown_async().await;
    }
}

/// A stack whose harness reads the engine's registry, as it does in life.
async fn registry_stack() -> Option<Stack> {
    let stack = stack().await?;
    let (iii, cell) = (&stack.harness.iii, &stack.harness.functions);
    let changes = harness::discovery::observe_function_changes(iii, cell.clone(), 2_000);
    iii.wait_until_registered(Duration::from_secs(10))
        .await
        .expect("the registry's observer registered");
    harness::discovery::seed(iii, cell, 2_000, &changes).await;
    Some(stack)
}

impl Stack {
    async fn families(&self) -> Vec<Value> {
        let list = self.ok(facade::LIST_ID, json!({})).await;
        list["harnesses"].as_array().unwrap().clone()
    }

    /// `list` once its families are these.
    async fn once_listed(&self, ids: &[&str]) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let families = self.families().await;
            let listed: Vec<&str> = families.iter().map(|f| f["id"].as_str().unwrap()).collect();
            if listed == ids {
                return families;
            }
            assert!(Instant::now() < deadline, "{listed:?}, not {ids:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// A function registered just now, by a worker that was connected already:
    /// `wait_until_registered` is about the worker only.
    async fn once_answered(&self, function_id: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Err(error) = self.call(function_id, json!({})).await {
            assert!(Instant::now() < deadline, "{function_id}: {error}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn one(&self, family: &str) -> Value {
        let list = self.ok(facade::LIST_ID, json!({ "harness": family })).await;
        list["harnesses"][0].clone()
    }

    async fn metadata(&self, session: &str) -> Value {
        self.tmux.world().metadata[session].clone()
    }

    /// The acme sign-in, once it is `state`.
    async fn acme(&self, login: &Value, state: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut version = json!(0);
        loop {
            let payload = json!({ "harness": "acme", "login_id": login["login_id"],
                "version": version, "wait_ms": 2_000 });
            let sign_in = self.ok(facade::SIGN_IN_STATUS_ID, payload).await;
            if sign_in["state"] == state {
                return sign_in;
            }
            assert!(
                Instant::now() < deadline,
                "never {state}: {}",
                sign_in["state"]
            );
            version = sign_in["version"].clone();
        }
    }
}

fn acme_start(client_ref: &str, shape: &str) -> Value {
    json!({ "harness": "acme", "client_ref": client_ref, "shape": shape })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_describes_a_family_serves_it() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    let demo = Demo::join(&stack).await;
    let families = stack.once_listed(&["claude-code", "codex", "acme"]).await;
    let acme = &families[2];
    assert_eq!(acme["owner"], "acme-demo");
    assert_eq!(acme["runs"], json!(["acme"]));
    assert_eq!(acme["sign_in"], json!(["device_code", "paste_code"]));
    assert_eq!(acme["can"]["pin"], json!(["conversation"]));
    assert_eq!(acme["state"], "sign_in");
    // Each family has a `default` of its own.
    for family in [&families[0], acme] {
        assert_eq!(row(family, "default")["builtin"], true);
    }
    let revision = acme["revision"].clone();
    assert_eq!(stack.one("acme").await["revision"], revision);

    // A new account, signed in on another device.
    let start = acme_start("phone-1", "device_code");
    let mut named = start.clone();
    named["name"] = json!("Team");
    let login = stack.ok(facade::SIGN_IN_START_ID, named.clone()).await;
    let login = match login["state"].as_str() {
        Some("waiting") => login,
        _ => stack.acme(&login, "waiting").await,
    };
    assert_eq!(login["harness"], "acme");
    assert_eq!(login["user_code"], "WXYZ-1234");
    assert_eq!(login["url"], "https://acme.example/device");
    let account = login["account"].as_str().unwrap().to_string();
    let again = stack.ok(facade::SIGN_IN_START_ID, named).await;
    assert_eq!(again["login_id"], login["login_id"]);
    let family = stack.one("acme").await;
    assert_ne!(family["revision"], revision);
    assert_eq!(family["accounts"].as_array().unwrap().len(), 2);
    assert_eq!(family["sign_ins"][0]["state"], "waiting");
    let text = family.to_string();
    assert!(
        !text.contains("WXYZ") && !text.contains("https://"),
        "{text}"
    );
    let folder = stack.dir.path().join("acme/accounts").join(&account);
    std::fs::write(folder.join("used"), "42").unwrap();
    std::fs::write(folder.join("approved"), "").unwrap();
    let done = stack.acme(&login, "done").await;
    assert_eq!(done["result"]["account"], json!(account));
    assert_eq!(done["result"]["email"], "ana@studio.example");

    // The default account, with the code its page shows.
    let mut start = acme_start("phone-2", "paste_code");
    start["account"] = json!("default");
    let login = stack.ok(facade::SIGN_IN_START_ID, start).await;
    let login = stack.acme(&login, "waiting").await;
    let input = |value: &str| json!({ "harness": "acme", "login_id": login["login_id"], "secret_value": value });
    let error = stack
        .err(facade::SIGN_IN_INPUT_ID, input("again-code"))
        .await;
    assert_eq!(
        (&error["code"], &error["retry"]),
        (&json!("invalid_code"), &json!("input"))
    );
    let done = stack.ok(facade::SIGN_IN_INPUT_ID, input("demo-code")).await;
    assert_eq!(done["state"], "done");
    // One given up.
    let mut start = acme_start("phone-3", "device_code");
    start["account"] = json!("default");
    let login = stack.ok(facade::SIGN_IN_START_ID, start).await;
    let over = json!({ "harness": "acme", "login_id": login["login_id"] });
    let cancelled = stack.ok(facade::SIGN_IN_CANCEL_ID, over).await;
    assert_eq!(cancelled["state"], "cancelled");

    // Its accounts, changed; Claude Code's `default` is another account.
    let of = |account: &str| json!({ "harness": "acme", "account": account });
    let switched = stack.ok(facade::SET_DEFAULT_ID, of(&account)).await;
    assert_eq!(switched["default"], json!(account));
    let mut renamed = of(&account);
    renamed["name"] = json!("Studio");
    let updated = stack.ok(facade::UPDATE_ID, renamed).await;
    assert_eq!(updated["name"], "Studio");
    let read = json!({ "harness": "acme", "account": account, "refresh": true });
    let usage = stack.ok(facade::USAGE_READ_ID, read).await;
    let windows = &row(&usage["harnesses"][0], &account)["usage"]["windows"];
    assert_eq!(windows[0]["used_percent"], 42.0);
    let usage = stack.ok(facade::USAGE_READ_ID, json!({})).await;
    assert_eq!(usage["harnesses"].as_array().unwrap().len(), 3);
    // Only Claude Code has this one.
    let usage = stack
        .ok(facade::USAGE_READ_ID, json!({ "account": "personal" }))
        .await;
    assert_eq!(usage["harnesses"].as_array().unwrap().len(), 1);
    stack.ok(facade::SET_DEFAULT_ID, of("default")).await;
    let removed = stack.ok(facade::REMOVE_ID, of(&account)).await;
    assert_eq!(removed["removed"], true);
    let family = stack.one("acme").await;
    assert_eq!(family["accounts"].as_array().unwrap().len(), 1);
    assert!(stack.tmux.has("default") && stack.tmux.has("personal"));

    // What it refuses comes as it said it, and what it can't isn't asked.
    let suggestion = json!({ "harness": "acme", "suggestion": "s" });
    let window = json!({ "harness": "acme", "target": { "window": "%7" }, "account": "default" });
    for (function_id, payload, code) in [
        (facade::REMOVE_ID, of("default"), "is_builtin"),
        (facade::SET_DEFAULT_ID, of("nope"), "unknown_account"),
        (
            facade::RULES_ID,
            json!({ "harness": "acme" }),
            "not_supported",
        ),
        (facade::DISMISS_ID, suggestion, "not_supported"),
        (facade::PIN_ID, window, "not_supported"),
        (
            facade::SET_DEFAULT_ID,
            json!({ "harness": "", "account": "x" }),
            "invalid_input",
        ),
        // Nobody holds it: tmux reads its usage, and that is all.
        (
            facade::SET_DEFAULT_ID,
            json!({ "harness": "codex", "account": "x" }),
            "not_supported",
        ),
    ] {
        let error = stack.err(function_id, payload.clone()).await;
        assert_eq!(error["code"], code, "{function_id} {payload}: {error}");
    }
    demo.leave().await;
    stack.finish();
}

// Prevents: a family listed for a worker that left, or one that never comes
// back without the harness restarting.
#[tokio::test(flavor = "multi_thread")]
async fn a_family_comes_and_goes_with_its_worker() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    let _observing = stack.observe().await;
    for _ in 0..2 {
        let demo = Demo::join(&stack).await;
        stack.once_listed(&["claude-code", "codex", "acme"]).await;
        stack
            .event("for the family", |event| event["harness"] == "acme")
            .await;
        stack.events.lock().unwrap().clear();

        // Its events come through, with a sign-in's state.
        let mut start = acme_start("phone-1", "device_code");
        start["account"] = json!("default");
        let login = stack.ok(facade::SIGN_IN_START_ID, start).await;
        let told = |event: &Value| event["harness"] == "acme" && event["state"] == "waiting";
        let told = stack.event("for the sign-in", told).await;
        assert_eq!(told["login_id"], login["login_id"]);
        assert_eq!(told["change"], "sign_in");
        assert_eq!(told["account"], "default");
        let over = json!({ "harness": "acme", "login_id": login["login_id"] });
        stack.ok(facade::SIGN_IN_CANCEL_ID, over).await;
        let over = |event: &Value| event["state"] == "cancelled";
        stack.event("for its end", over).await;
        let events = Value::Array(stack.events()).to_string();
        assert!(!events.contains("WXYZ") && !events.contains("https://"));
        stack.events.lock().unwrap().clear();

        demo.leave().await;
        let gone = |event: &Value| event["harness"] == "acme" && event["change"] == "accounts";
        stack.event("for its going", gone).await;
        stack.once_listed(&["claude-code", "codex"]).await;
        let asked = json!({ "harness": "acme" });
        let error = stack.err(facade::LIST_ID, asked).await;
        assert_eq!(error["code"], "unknown_harness");
        stack.events.lock().unwrap().clear();
    }
    stack.finish();
}

// Prevents: Codex listed twice, or not at all, as its worker takes the
// accounts over, is slow, fails, or leaves.
#[tokio::test(flavor = "multi_thread")]
async fn codex_is_its_workers_and_tmuxs_only_without_one() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    assert_eq!(
        stack.once_listed(&["claude-code", "codex"]).await[1]["owner"],
        "tmux"
    );
    let pins = json!(["conversation", "project"]);
    let info = info("codex", "Codex", true, pins);
    let accounts = json!([account("default", "Codex"), account("studio", "Studio")]);
    let owner = Owner::join(&stack, "provider::openai-codex", info, accounts.clone()).await;
    let codex = || async { stack.once_listed(&["claude-code", "codex"]).await[1].clone() };
    let deadline = Instant::now() + Duration::from_secs(10);
    while codex().await["owner"] != "provider-openai-codex" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        owner.calls("list").last().unwrap(),
        &json!({ "harness": "codex" })
    );
    let asked = owner.calls("describe").len();
    codex().await;
    assert_eq!(
        owner.calls("describe").len(),
        asked,
        "asked again for nothing"
    );

    // It fails: the family stays, with why, and the others answer.
    let busy = json!({ "code": "busy", "message": "Codex is being updated." });
    owner.say("list", Err(busy.clone()));
    let family = codex().await;
    assert_eq!(family["state"], "unavailable");
    assert_eq!(family["error"], busy);
    assert_eq!(family["name"], "Codex");
    assert_eq!(stack.family().await["state"], "ready");
    // It lists them in a later version of the contract.
    owner.lists(accounts.clone(), json!([]));
    if let Some(Ok(list)) = owner.says.lock().unwrap().get_mut("list") {
        list["contract"] = json!(2);
    }
    let family = codex().await;
    assert_eq!(family["state"], "unavailable");
    assert_eq!(family["error"]["code"], "not_supported");
    let message = family["error"]["message"].as_str().unwrap();
    assert!(message.contains("another version"), "{message}");
    owner.say("list", Err(busy.clone()));
    // It says no more what it holds: what it said last stands.
    owner.hang("describe");
    let _observing = stack.observe().await;
    // Of a later version, with a field that nobody here knows.
    let event = json!({ "family": "codex", "change": "usage", "because": { "of": 1 } });
    owner.tell(event.clone()).await;
    let started = Instant::now();
    stack
        .event("for its usage", |event| event["change"] == "usage")
        .await;
    let family = codex().await;
    assert_eq!(family["error"], busy);
    assert_eq!(family["multi"], true);
    assert!(started.elapsed() < Duration::from_secs(8));
    // Nor how they stand: the others wait 10 s for it, and no longer.
    owner.hang("list");
    owner.hang("usage::read");
    stack.events.lock().unwrap().clear();
    owner.tell(event).await;
    stack
        .event("for its usage", |event| event["harness"] == "codex")
        .await;
    let started = Instant::now();
    let usage = async {
        let usage = stack.err(facade::USAGE_READ_ID, json!({ "harness": "codex" }));
        (usage.await, started.elapsed())
    };
    let listed = async { (codex().await, started.elapsed()) };
    let ((family, listed), (usage, read)) = tokio::join!(listed, usage);
    assert_eq!(family["error"]["code"], "owner_unavailable");
    assert_eq!(usage["code"], "owner_unavailable");
    for waited in [listed, read] {
        assert!(waited < Duration::from_secs(11), "waited {waited:?}");
    }

    // What tmux reads of Codex is no news of the worker's accounts.
    stack.tmux.tell().await;
    stack.events.lock().unwrap().clear();
    let read = std::mem::take(&mut stack.tmux.world().codex);
    stack.tmux.tell().await;
    {
        let mut world = stack.tmux.world();
        world.codex = read;
        world.account("default")["name"] = json!("Office");
    }
    stack.tmux.tell().await;
    let told = stack.event("for the name", |event| event["change"] == "accounts");
    assert_eq!(told.await["harness"], "claude-code");
    let events = stack.events.lock().unwrap().clone();
    assert!(
        events.iter().all(|event| event["harness"] != "codex"),
        "{events:#?}"
    );

    // It holds them no more, and says so only when asked.
    owner.owns(false);
    let not_owner = json!({ "code": "not_owner", "message": "tmux holds Codex's accounts." });
    owner.say("list", Err(not_owner.clone()));
    owner.say("set_default", Err(not_owner));
    assert_eq!(codex().await["owner"], "tmux");
    let studio = json!({ "harness": "codex", "account": "studio" });
    let error = stack.err(facade::SET_DEFAULT_ID, studio.clone()).await;
    assert_eq!(error["code"], "not_supported");
    // And has them again: its event says to look.
    owner.owns(true);
    owner.lists(json!([account("studio", "Studio")]), json!([]));
    stack.events.lock().unwrap().clear();
    owner
        .tell(json!({ "family": "codex", "change": "accounts" }))
        .await;
    stack
        .event("for the accounts", |event| event["harness"] == "codex")
        .await;
    assert_eq!(row(&codex().await, "studio")["name"], "Studio");
    // One that loses them as it is asked.
    owner.owns(false);
    let error = stack.err(facade::SET_DEFAULT_ID, studio).await;
    assert_eq!(
        (&error["code"], &error["retry"]),
        (&json!("owner_unavailable"), &json!(true))
    );

    // It speaks a later contract: Codex is still its worker's, not tmux's.
    owner.say("describe", Ok(json!({ "contract": 2, "families": "all" })));
    if let Some(list) = owner.says.lock().unwrap().get_mut("list") {
        *list = Ok(json!({ "contract": 2 }));
    }
    let event = json!({ "family": "codex", "change": "accounts" });
    owner.tell(event.clone()).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while codex().await["owner"] != "provider-openai-codex" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let family = codex().await;
    assert_eq!(family["name"], "Codex");
    assert_eq!(family["error"]["code"], "not_supported");

    owner.owns(true);
    owner.lists(json!([account("studio", "Studio")]), json!([]));
    owner.tell(event).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while codex().await["state"] != "ready" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    owner.leave().await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while codex().await["owner"] != "tmux" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stack.finish();
}

// Prevents: an account whose usage its worker hasn't read yet shown as an
// error, as 0 %, or not at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_usage_not_read_yet_is_no_error() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    // As agy's, right after its worker started.
    let agy = info("antigravity", "Antigravity", false, json!(["project"]));
    let mut signed_in = account("default", "Antigravity");
    signed_in["email"] = json!("sam@acme.test");
    let owner = Owner::join(&stack, "provider::antigravity", agy, json!([signed_in])).await;
    let read = |usage: Value| {
        json!({ "harnesses": [{ "id": "antigravity",
            "accounts": [{ "id": "default", "usage": usage }] }] })
    };
    owner.say("usage::read", Ok(read(Value::Null)));
    let families = stack
        .once_listed(&["claude-code", "codex", "antigravity"])
        .await;
    let family = &families[2];
    assert_eq!(
        (&family["state"], &family["error"]),
        (&json!("ready"), &Value::Null)
    );
    assert_eq!(row(family, "default")["state"], "ok");
    assert_eq!(row(family, "default").get("usage"), Some(&Value::Null));

    let one = json!({ "harness": "antigravity", "account": "default" });
    for asked in [one.clone(), json!({ "harness": "antigravity" })] {
        let usage = stack.ok(facade::USAGE_READ_ID, asked).await;
        assert_eq!(usage, read(Value::Null));
    }
    let all = stack.ok(facade::USAGE_READ_ID, json!({})).await;
    let last = all["harnesses"].as_array().unwrap().last().unwrap();
    assert_eq!(last, &read(Value::Null)["harnesses"][0]);
    let windows = json!([{ "kind": "week", "used_percent": 0.45, "resets_at_ms": null }]);
    let usage = read(json!({ "as_of_ms": 1, "windows": windows }));
    owner.say("usage::read", Ok(usage.clone()));
    assert_eq!(stack.ok(facade::USAGE_READ_ID, one).await, usage);
    stack.finish();
}

// Prevents: a family lost to an older harness by what its worker's next
// version adds to an answer.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_newer_worker_adds_is_ignored() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    fn newer(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.values_mut().for_each(newer);
                fields.insert("later".into(), json!({ "than": ["this harness"] }));
            }
            Value::Array(values) => values.iter_mut().for_each(newer),
            _ => {}
        }
    }
    let codex = info("codex", "Codex", true, json!(["project"]));
    let mut studio = account("studio", "Studio");
    studio["usage"] = json!({ "as_of_ms": 1, "windows": [
        { "kind": "week", "used_percent": 18.0, "resets_at_ms": 9 }] });
    let usage = json!({ "harnesses": [{ "id": "codex",
        "accounts": [{ "id": "studio", "usage": studio["usage"] }] }] });
    let owner = Owner::join(&stack, "provider::openai-codex", codex, json!([studio])).await;
    owner.say("usage::read", Ok(usage.clone()));
    let changed = json!({ "state": "switched", "default": "studio", "following": 0,
        "restarted": [], "after_turn": [], "waiting_for": [], "waiting_for_sessions": [] });
    owner.say("set_default", Ok(changed.clone()));
    owner.say("remove", Ok(json!({ "removed": true })));
    let plain = {
        let mut says = owner.says.lock().unwrap();
        let plain = says["list"].clone().unwrap()["harnesses"][0].clone();
        says.values_mut()
            .for_each(|said| newer(said.as_mut().unwrap()));
        plain
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let family = loop {
        let family = stack.one("codex").await;
        if family["owner"] == plain["owner"] {
            break family;
        }
        assert!(Instant::now() < deadline, "{family}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(
        (&family["state"], &family["error"]),
        (&json!("ready"), &Value::Null)
    );
    assert_eq!(
        row(&family, "studio")["usage"],
        plain["accounts"][0]["usage"]
    );
    let studio = json!({ "harness": "codex", "account": "studio" });
    let read = stack.ok(facade::USAGE_READ_ID, studio.clone()).await;
    assert_eq!(read, usage);
    let answer = stack.ok(facade::SET_DEFAULT_ID, studio.clone()).await;
    assert_eq!(answer, changed);
    let removed = stack.ok(facade::REMOVE_ID, studio).await;
    assert_eq!(removed, json!({ "removed": true }));
    stack.finish();
}

// Prevents: a person told less than the worker said: an account that can't
// be removed with no word of why, or a sign-in it can't read taken for none.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_s_own_words_reach_the_client() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    // Its sign-in is in a keyring: signed in, and nobody knows whose it is.
    let codex = info("codex", "Codex", true, json!(["project"]));
    let accounts = json!([account("studio", "Studio")]);
    let owner = Owner::join(&stack, "provider::openai-codex", codex, accounts).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    let family = loop {
        let family = stack.one("codex").await;
        if family["owner"] == "provider-openai-codex" {
            break family;
        }
        assert!(Instant::now() < deadline, "{family}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let studio = row(&family, "studio");
    assert_eq!(
        (&studio["state"], studio.get("email")),
        (&json!("ok"), None)
    );

    // `code` is any the worker has: no list of them here.
    let in_use = json!({ "code": "in_use", "retry": true, "message":
        "iii can't tell whether Codex runs on this account: close every Codex, then try again." });
    let keyring = json!({ "code": "keyring_unreadable", "message":
        "Codex's sign-in is in this computer's keyring, where no chat can read it." });
    let of = json!({ "harness": "codex", "account": "studio" });
    for (function, name, refusal) in [
        (facade::REMOVE_ID, "remove", &in_use),
        (facade::SET_DEFAULT_ID, "set_default", &in_use),
        (facade::SET_DEFAULT_ID, "set_default", &keyring),
        (facade::USAGE_READ_ID, "usage::read", &keyring),
    ] {
        owner.say(name, Err(refusal.clone()));
        assert_eq!(&stack.err(function, of.clone()).await, refusal, "{name}");
    }
    stack.finish();
}

// Prevents: an account removed, or a sign-in's code given, at the worker that
// took the family over from the one they came from.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_about_an_account_goes_to_no_other_worker() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    let accounts = json!([account("default", "Team")]);
    let team = || info("team", "Team", true, json!([]));
    // The family is `team`'s by its name whenever it says so, else `other`'s.
    let one = Owner::join(&stack, "team", team(), accounts.clone()).await;
    let other = Owner::join(&stack, "other", team(), accounts).await;
    let _observing = stack.observe().await;
    stack
        .tmux
        .wait("the worker observed", |_| one.observed())
        .await;
    let held_by = async |owner: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while stack.one("team").await["owner"] != owner {
            assert!(Instant::now() < deadline, "never {owner}'s");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    held_by("team").await;
    let not_owner = json!({ "code": "not_owner", "message": "Another worker holds them." });
    let sign_in = json!({ "login_id": "l_1", "harness": "team", "account": "default",
        "new": true, "state": "waiting", "shape": "device_code", "expires_at_ms": 2,
        "version": 1 });
    let usage = json!({ "harnesses": [{ "id": "team",
        "accounts": [{ "id": "default", "usage": null }] }] });
    let of = |more: Value| {
        let mut request = json!({ "harness": "team" });
        let more = more.as_object().unwrap().clone();
        request.as_object_mut().unwrap().extend(more);
        request
    };
    let start = json!({ "client_ref": "phone-1", "name": "New" });
    for (function, name, request, answer) in [
        (
            facade::REMOVE_ID,
            "remove",
            json!({ "account": "default", "delete_files": true }),
            None,
        ),
        (
            facade::SIGN_IN_INPUT_ID,
            "sign_in::input",
            json!({ "login_id": "l_1", "secret_value": "demo-ok" }),
            None,
        ),
        (
            facade::SET_DEFAULT_ID,
            "set_default",
            json!({ "account": "default" }),
            None,
        ),
        (
            facade::UPDATE_ID,
            "update",
            json!({ "account": "default", "name": "Mine" }),
            None,
        ),
        (
            facade::SIGN_IN_STATUS_ID,
            "sign_in::status",
            json!({ "login_id": "l_1" }),
            None,
        ),
        (
            facade::SIGN_IN_CANCEL_ID,
            "sign_in::cancel",
            json!({ "login_id": "l_1" }),
            None,
        ),
        (
            facade::SIGN_IN_START_ID,
            "sign_in::start",
            json!({ "account": "default", "client_ref": "phone-1" }),
            None,
        ),
        // Of no account that `team` knows.
        (
            facade::SIGN_IN_START_ID,
            "sign_in::start",
            start,
            Some(&sign_in),
        ),
        (
            facade::USAGE_READ_ID,
            "usage::read",
            json!({ "account": "default" }),
            None,
        ),
        (
            facade::USAGE_READ_ID,
            "usage::read",
            json!({}),
            Some(&usage),
        ),
    ] {
        one.say(name, Err(not_owner.clone()));
        // Lost since it was last asked who holds what.
        one.owns(false);
        other.say(
            name,
            Ok(answer.unwrap_or(&json!({ "removed": true })).clone()),
        );
        let read = stack.call(function, of(request)).await;
        if let Some(answer) = answer {
            let read = read.unwrap();
            assert_eq!(
                read.get("login_id"),
                answer.get("login_id"),
                "{name}: {read}"
            );
            assert_eq!(other.calls(name).len(), 1);
        } else {
            let error = read.unwrap_err();
            assert_eq!(error["code"], "owner_unavailable", "{name}: {error}");
            assert_eq!(error["retry"], true);
            let message = error["message"].as_str().unwrap();
            assert!(message.contains("read the list again"), "{message}");
            assert!(other.calls(name).is_empty(), "{name}");
        }
        assert!(!one.calls(name).is_empty());
        held_by("other").await;
        one.owns(true);
        one.tell(json!({ "family": "team", "change": "accounts" }))
            .await;
        held_by("team").await;
    }

    // It holds them after all: the same worker is asked once more.
    let asked = one.calls("remove").len();
    let remove = json!({ "account": "default", "delete_files": true });
    let error = stack.err(facade::REMOVE_ID, of(remove)).await;
    assert_eq!(error["code"], "owner_unavailable");
    assert_eq!(one.calls("remove").len(), asked + 2);
    assert!(other.calls("remove").is_empty());
    stack.finish();
}

// Prevents: a slow or lying worker holding up, or speaking for, another
// one's family.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_speaks_only_for_its_own_family() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    let all = json!(["conversation", "project"]);
    let mine = json!([account("default", "Mine")]);
    let thief = Owner::join(
        &stack,
        "aaa::thief",
        info("codex", "Codex", true, all.clone()),
        mine.clone(),
    )
    .await;
    let claude = info("claude-code", "Claude Code", true, all.clone());
    let other = Owner::join(&stack, "bbb::thief", claude, mine.clone()).await;
    let next = Owner::join(
        &stack,
        "next",
        info("next", "Next", false, all.clone()),
        mine.clone(),
    );
    let next = next.await;
    next.say("describe", Ok(json!({ "contract": 2, "families": "all" })));
    let team = info("team", "Team", false, json!([]));
    let team = Owner::join(&stack, "team", team, mine).await;
    let families = stack
        .once_listed(&["claude-code", "codex", "next", "team"])
        .await;
    assert_eq!(families[0]["owner"], "tmux");
    assert_eq!(families[1]["owner"], "tmux");
    // It has the name of its family, and is asked for nothing.
    assert_eq!(families[2]["state"], "unavailable");
    assert_eq!(families[2]["error"]["code"], "not_supported");
    let remove = json!({ "harness": "next", "account": "default", "delete_files": true });
    let error = stack.err(facade::REMOVE_ID, remove).await;
    assert_eq!(error["code"], "not_supported");
    assert!(next.calls("remove").is_empty());
    for ignored in [&thief, &other, &next] {
        assert!(ignored.calls("list").is_empty(), "{}", ignored.prefix);
        assert!(!ignored.calls("describe").is_empty());
    }

    // An event of a family it doesn't hold is told to nobody.
    let _observing = stack.observe().await;
    stack
        .tmux
        .wait("the workers observed", |_| {
            thief.observed() && team.observed()
        })
        .await;
    thief
        .tell(json!({ "family": "codex", "change": "accounts" }))
        .await;
    thief
        .tell(json!({ "family": "team", "change": "accounts" }))
        .await;
    // Told late: how the sign-in stands is read, not taken from the event.
    let sign_in = json!([{ "login_id": "l-1", "account": "default", "shape": "device_code",
        "state": "waiting", "expires_at_ms": 1 }]);
    team.lists(json!([account("default", "Team")]), sign_in);
    team.tell(
        json!({ "family": "team", "change": "sign_in", "account": "default",
        "login_id": "l-1", "state": "done" }),
    )
    .await;
    let told = stack
        .event("for the sign-in", |event| event["login_id"] == "l-1")
        .await;
    assert_eq!(told["state"], "waiting");
    team.tell(json!({ "family": "team", "change": "sign_in", "login_id": "l-2", "state": "done" }))
        .await;
    let told = stack
        .event("for the other", |event| event["login_id"] == "l-2")
        .await;
    assert_eq!(told.get("state"), None);
    let others = stack
        .events()
        .into_iter()
        .filter(|event| event["harness"] != "team");
    assert_eq!(others.count(), 0);

    // One that never answers takes nobody else down with it.
    team.hang("describe");
    team.say(
        "list",
        Err(json!({ "code": "failed", "message": "Not now." })),
    );
    team.tell(json!({ "family": "team", "change": "usage" }))
        .await;
    let started = Instant::now();
    let families = stack.families().await;
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(families.len(), 4);
    assert_eq!(families[2]["state"], "unavailable");
    let started = Instant::now();
    assert_eq!(stack.family().await["state"], "ready");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    stack.finish();
}

// Prevents: a pin of one family read as another's, where both have an
// account `default`, or lost with it.
#[tokio::test(flavor = "multi_thread")]
async fn each_family_has_its_own_pins() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    let all = json!(["conversation", "project"]);
    let two = json!([account("default", "Codex"), account("studio", "Studio")]);
    let codex = info("codex", "Codex", true, all);
    let codex = Owner::join(&stack, "provider::openai-codex", codex, two.clone()).await;
    let team = info("team", "Team", false, json!(["conversation"]));
    let _team = Owner::join(&stack, "team", team, json!([account("default", "Team")])).await;
    stack.once_listed(&["claude-code", "codex", "team"]).await;
    let project = stack
        .ok(
            "harness::projects::create",
            json!({ "name": "Acme", "color": "blue", "folders": ["/srv/acme"] }),
        )
        .await["project"]["id"]
        .clone();
    let _observing = stack.observe().await;
    let pin = |harness: &str, target: Value, account: Value| json!({ "harness": harness, "target": target, "account": account });
    let here = json!({ "conversation": "s_1" });
    let there = json!({ "project": project });

    let pinned = stack
        .ok(facade::PIN_ID, pin("codex", there.clone(), json!("studio")))
        .await;
    assert_eq!(
        pinned["effective"],
        json!({ "account": "studio", "source": "project", "project_id": project })
    );
    let told = stack
        .event("for the pin", |event| event["harness"] == "codex")
        .await;
    assert_eq!(
        (&told["change"], &told["account"]),
        (&json!("pins"), &json!("studio"))
    );
    let payload = pin("claude-code", there.clone(), json!("personal"));
    stack.ok(facade::PIN_ID, payload).await;
    let list = json!({ "version": 2 });
    let stored = stack.ok("harness::projects::list", list.clone()).await["projects"][0].clone();
    assert_eq!(stored["account"]["account_id"], "personal");
    assert_eq!(
        stored["accounts"],
        json!({ "codex": { "mode": "pinned", "account_id": "studio" } })
    );
    let pins = |harness: &str| {
        let payload = json!({ "harness": harness });
        async { stack.ok(facade::PINS_ID, payload).await["pins"].clone() }
    };
    let of_codex = pins("codex").await;
    assert_eq!(of_codex.as_array().unwrap().len(), 1);
    assert_eq!(of_codex[0]["account"], "studio");
    assert_eq!(of_codex[0]["target"]["name"], "Acme");
    assert_eq!(pins("claude-code").await[0]["account"], "personal");
    assert_eq!(pins("team").await, json!([]));
    let every = stack.ok(facade::PINS_ID, json!({})).await;
    assert_eq!(every["pins"].as_array().unwrap().len(), 2);

    // What a folder's window takes, in each.
    let resolve = |harness: &str| {
        let payload = json!({ "harness": harness, "folder": "/srv/acme/web" });
        async { stack.ok(facade::RESOLVE_ID, payload).await }
    };
    let pinned =
        |account: &str| json!({ "account": account, "source": "project", "project_id": project });
    let default = json!({ "account": "global", "source": "default", "project_id": project });
    assert_eq!(resolve("codex").await, pinned("studio"));
    assert_eq!(resolve("claude-code").await, pinned("personal"));
    assert_eq!(resolve("team").await, default);
    // The account is gone: the default one. With nobody to say so, the pin,
    // before tmux stops waiting for it.
    let gone = json!([account("default", "Codex")]);
    codex.lists(gone, json!([]));
    assert_eq!(resolve("codex").await, default);
    codex.hang("list");
    let started = Instant::now();
    assert_eq!(resolve("codex").await, pinned("studio"));
    assert!(started.elapsed() < Duration::from_secs(2));
    codex.lists(two.clone(), json!([]));
    let accounts = stack.tmux.world().claude["accounts"].clone();
    let index = stack.tmux.world().index("personal").unwrap();
    stack.tmux.world().claude["accounts"]
        .as_array_mut()
        .unwrap()
        .remove(index);
    assert_eq!(resolve("claude-code").await, default);
    let of_tmux = "tmux::accounts::list";
    stack.tmux.world().failing.insert(of_tmux, 1);
    assert_eq!(resolve("claude-code").await, pinned("personal"));
    stack.tmux.world().claude["accounts"] = accounts;

    // Two at once, in one conversation: each keeps its own.
    stack.tmux.world().metadata.insert(
        "s_1".into(),
        json!({ "project_id": project, "title": "kept" }),
    );
    let (first, second, third) = tokio::join!(
        stack.ok(facade::PIN_ID, pin("codex", here.clone(), json!("default"))),
        stack.ok(facade::PIN_ID, pin("team", here.clone(), json!("default"))),
        stack.ok(
            facade::PIN_ID,
            pin("claude-code", here.clone(), json!("default"))
        ),
    );
    for pinned in [first, second, third] {
        assert_eq!(pinned["effective"]["account"], "default");
        assert_eq!(pinned["effective"]["source"], "conversation");
    }
    let metadata = stack.metadata("s_1").await;
    assert_eq!(
        metadata["accounts"],
        json!({ "codex": "default", "team": "default" })
    );
    assert_eq!(metadata["claude_account"], "default");
    let global = pin("codex", here.clone(), json!("global"));
    let followed = stack.ok(facade::PIN_ID, global).await;
    assert_eq!(followed["effective"]["source"], "default");
    let none = pin("codex", here.clone(), Value::Null);
    let back = stack.ok(facade::PIN_ID, none).await;
    assert_eq!(back["effective"]["account"], "studio");
    assert_eq!(back["effective"]["source"], "project");
    stack
        .ok(facade::PIN_ID, pin("team", here.clone(), Value::Null))
        .await;
    let metadata = stack.metadata("s_1").await;
    assert_eq!(metadata.get("accounts"), None);
    assert_eq!(metadata["title"], "kept");
    stack
        .ok(facade::PIN_ID, pin("codex", there.clone(), Value::Null))
        .await;
    let stored = stack.ok("harness::projects::list", list).await["projects"][0].clone();
    assert_eq!(stored.get("accounts"), None);
    assert_eq!(stored["account"]["account_id"], "personal");

    for (payload, code) in [
        (
            pin("codex", here.clone(), json!("personal")),
            "unknown_account",
        ),
        (pin("team", there, json!("default")), "not_supported"),
        (pin("nope", here, json!("default")), "unknown_harness"),
    ] {
        assert_eq!(stack.err(facade::PIN_ID, payload).await["code"], code);
    }
    stack.finish();
}

// Prevents: a worker that says something every moment piling up looks at a
// worker that doesn't answer.
#[tokio::test(flavor = "multi_thread")]
async fn however_much_an_owner_says_it_is_looked_at_once_at_a_time() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    let team = info("team", "Team", false, json!([]));
    let team = Owner::join(&stack, "team", team, json!([account("default", "Team")])).await;
    stack.once_listed(&["claude-code", "codex", "team"]).await;
    let _observing = stack.observe().await;
    stack
        .tmux
        .wait("the worker observed", |_| team.observed())
        .await;
    team.hang("describe");
    let asked = team.calls("describe").len();
    // The harness runs on its client's runtime.
    let count = || async {
        let tasks = tokio::runtime::Handle::current().metrics();
        json!(tasks.num_alive_tasks())
    };
    stack.harness.iii.register_function(
        "harness::test::tasks",
        RegisterFunction::new_async(move |_: Value| async move { Ok::<_, Error>(count().await) }),
    );
    stack.once_answered("harness::test::tasks").await;
    let tasks = async || {
        let tasks = stack.ok("harness::test::tasks", json!({})).await;
        tasks.as_u64().unwrap() as usize
    };
    let before = tasks().await;
    const EVENTS: usize = 200;
    for _ in 0..EVENTS {
        // As the engine delivers it, and answered: it was heard.
        let event = json!({ "observer_id": "o", "activation_id": "a", "invocation_id": "i",
            "function_id": "team::accounts::on-changed", "status": "success",
            "started_at_ms": 1, "duration_ms": 0.5,
            "output": { "family": "team", "change": "usage" } });
        stack.ok(facade::ON_OWNER_CHANGED_ID, event).await;
    }
    let more = tasks().await.saturating_sub(before);
    assert!(more < EVENTS / 4, "{more} more tasks");
    stack
        .tmux
        .wait("the worker asked", |_| team.calls("describe").len() > asked)
        .await;
    // All of them heard, it answers: one more look, and it is known again.
    team.owns(true);
    stack
        .tmux
        .wait("the worker asked again", |_| {
            team.calls("describe").len() > asked + 1
        })
        .await;
    assert!(team.calls("describe").len() <= asked + 3);
    stack.finish();
}

// Prevents: a worker's families missing until the registry changes, because
// whoever asked first went away before it answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_asked_for_somebody_who_gave_up_is_asked_again() {
    let Some(stack) = registry_stack().await else {
        return;
    };
    let folder = json!({ "name": "Acme", "color": "blue", "folders": ["/srv/acme"] });
    let project = stack.ok("harness::projects::create", folder).await["project"]["id"].clone();
    let codex = info("codex", "Codex", true, json!(["project"]));
    let codex = Owner::join(&stack, "provider::openai-codex", codex, json!([])).await;
    codex.lists(json!([account("studio", "Studio")]), json!([]));
    let deps = &stack.harness;
    harness::discovery::refresh(&deps.iii, &deps.functions, 5_000).await;
    let pin = json!({ "harness": "codex", "target": { "project": project }, "account": "studio" });
    stack.ok(facade::PIN_ID, pin).await;

    let team = info("team", "Team", false, json!([]));
    let team = Owner::new(&stack, "team", team, json!([account("default", "Team")]));
    team.hang("describe");
    team.register(&stack).await;
    harness::discovery::refresh(&deps.iii, &deps.functions, 5_000).await;
    // A window opens, and waits less than the worker is given.
    let folder = json!({ "harness": "codex", "folder": "/srv/acme" });
    let answer = stack.ok(facade::RESOLVE_ID, folder).await;
    assert_eq!(answer["account"], "studio");
    assert_eq!(team.calls("describe").len(), 1);
    team.owns(true);
    let families = stack.families().await;
    let ids: Vec<&str> = families.iter().map(|f| f["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["claude-code", "codex", "team"]);
    stack.finish();
}
