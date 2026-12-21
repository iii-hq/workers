use std::sync::atomic::Ordering;
use std::time::Instant;

use iii_harness_accounts::wire::{
    AccountState, AddRequest, FamilyState, ListRequest, RemoveRequest, SetDefaultRequest, SignIn,
    SignInCancelRequest, SignInStartRequest, SignInState, SignInStatusRequest, WindowKind,
};
use llm_router::types::events::ErrorKind;
use serde_json::json;
use tempfile::TempDir;

use super::file::tests::signed_in;
use super::*;
use crate::credential_store::SessionRecord;
use crate::session::tests::{
    FakeLegacy, MemoryStore, STREAM_OK, UNAUTHORIZED, credential, setup, stream_requests,
};

/// A computer with a Codex that signs nobody in (`tests/fixtures/codex`).
struct Demo {
    root: TempDir,
    auth: CodexAuth,
    store: Arc<MemoryStore>,
    legacy: Arc<FakeLegacy>,
}

fn demo() -> Demo {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::create_dir(root.path().join("codex")).unwrap();
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex");
    std::os::unix::fs::symlink(fake, bin.join("codex")).unwrap();
    let (session, store, _, legacy) = setup();
    let codex = Codex {
        home: Some(root.path().join("codex")),
        home_is_set: true,
        root: Some(root.path().join("accounts")),
        program: Some(bin.join("codex")),
        session: session.clone(),
        last_session: Mutex::new(Identity::signed_out()),
        calls: Arc::default(),
    };
    Demo {
        root,
        auth: CodexAuth::new(session, Accounts::new(codex)),
        store,
        legacy,
    }
}

impl Demo {
    fn accounts(&self) -> &Accounts<Codex> {
        self.auth.accounts().unwrap()
    }

    fn home(&self, account: &str) -> PathBuf {
        match account {
            DEFAULT => self.root.path().join("codex"),
            id => self.root.path().join("accounts").join(id),
        }
    }

    fn play(&self, how: &str) {
        std::fs::write(self.root.path().join("bin/play"), how).unwrap();
    }

    /// Its `auth.json`, for an hour.
    fn sign_in(&self, account: &str, email: &str, chatgpt: &str) -> String {
        self.write(account, signed_in(email, chatgpt, 3600))
    }

    fn write(&self, account: &str, auth: Value) -> String {
        let auth = auth.to_string();
        std::fs::write(self.home(account).join("auth.json"), &auth).unwrap();
        auth
    }

    async fn add(&self, name: &str) {
        let add = AddRequest {
            harness: "codex".into(),
            name: Some(name.into()),
            color: None,
        };
        self.accounts().add(add).await.unwrap();
    }

    async fn start(&self, account: Option<&str>) -> Result<SignIn, Refusal> {
        let start = SignInStartRequest {
            harness: "codex".into(),
            account: account.map(str::to_string),
            name: account.is_none().then(|| "Studio".into()),
            color: None,
            shape: None,
            browser: None,
            make_default: None,
            client_ref: Some(uuid::Uuid::new_v4().to_string()),
        };
        self.accounts().start(start).await
    }

    async fn ended(&self, sign_in: &SignIn) -> SignIn {
        let status = SignInStatusRequest {
            harness: "codex".into(),
            login_id: sign_in.login_id.clone(),
            version: Some(sign_in.version),
            wait_ms: Some(20_000),
        };
        self.accounts().status(status).await.ok().unwrap()
    }

    async fn default_is(&self, account: &str) {
        let to = SetDefaultRequest {
            harness: "codex".into(),
            account: account.into(),
        };
        self.accounts().set_default(to).await.unwrap();
    }

    async fn remove(&self, account: &str) -> Result<bool, Refusal> {
        let remove = RemoveRequest {
            harness: "codex".into(),
            account: account.into(),
            delete_files: Some(true),
        };
        Ok(self.accounts().remove(remove).await?.removed)
    }

    /// The ChatGPT account a call on `account` runs on.
    async fn runs_on(&self, account: Option<&str>) -> Result<String, SessionError> {
        let credential = self.auth.on(account).await?.resolve(None).await?;
        let credential = credential.expect("a credential").value;
        Ok(account_id(&credential).expect("its account"))
    }
}

fn refused(started: Result<SignIn, Refusal>) -> Refusal {
    match started {
        Ok(sign_in) => panic!("no refusal, but {:?}", sign_in.state),
        Err(refusal) => refusal,
    }
}

// ── signing in ──

#[tokio::test]
async fn codex_signs_a_new_account_in_and_writes_its_own_file() {
    let demo = demo();
    let sign_in = demo.start(None).await.ok().unwrap();
    assert_eq!(sign_in.state, SignInState::Waiting);
    assert_eq!(sign_in.url.as_deref(), Some(DEVICE_PAGE));
    assert_eq!(sign_in.user_code.as_deref(), Some("WXYZ-12345"));
    assert_eq!((sign_in.account.as_str(), sign_in.new), ("studio", true));
    let home = demo.home("studio");
    let calls = std::fs::read_to_string(demo.root.path().join("bin/calls")).unwrap();
    let calls: Vec<&str> = calls.lines().collect();
    assert_eq!(calls[0], home.to_str().unwrap());
    let args = [
        "login",
        "--device-auth",
        "-c",
        "cli_auth_credentials_store=\"file\"",
    ];
    assert_eq!(calls[1..], args);

    let auth = signed_in("ana@studio.example", "acc-studio", 3600).to_string();
    std::fs::write(home.join("part"), &auth).unwrap();
    std::fs::rename(home.join("part"), home.join("approved")).unwrap();
    let done = demo.ended(&sign_in).await;
    assert_eq!(done.state, SignInState::Done);
    let result = done.result.unwrap();
    assert_eq!(result.email.as_deref(), Some("ana@studio.example"));
    assert_eq!(result.plan.as_deref(), Some("plus"));
    // As the CLI wrote it, and nothing beside it.
    assert_eq!(
        std::fs::read_to_string(home.join("auth.json")).unwrap(),
        auth
    );
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1);
    assert_eq!(demo.runs_on(Some("studio")).await.unwrap(), "acc-studio");

    let list = demo.accounts().list(ListRequest::default()).await.unwrap();
    let family = &list.harnesses[0];
    assert_eq!(
        (family.id.as_str(), family.state),
        ("codex", FamilyState::Ready)
    );
    assert_eq!(family.accounts[1].state, AccountState::Ok);
    let told = serde_json::to_string(&list).unwrap();
    for secret in ["demo-refresh", "WXYZ", "auth.openai.com", "acc-studio"] {
        assert!(!told.contains(secret), "{secret} in {told}");
    }
}

#[tokio::test]
async fn a_cancelled_sign_in_leaves_the_clis_own_as_it_was() {
    let demo = demo();
    let auth = demo.sign_in(DEFAULT, "ana@studio.example", "acc-1");
    let sign_in = demo.start(Some(DEFAULT)).await.ok().unwrap();
    assert_eq!(sign_in.email.as_deref(), Some("ana@studio.example"));
    // On its own settings: they say where it keeps its sign-in.
    let calls = std::fs::read_to_string(demo.root.path().join("bin/calls")).unwrap();
    assert!(calls.ends_with("login\n--device-auth\n"), "{calls}");
    let cancel = SignInCancelRequest {
        harness: "codex".into(),
        login_id: sign_in.login_id,
    };
    let cancelled = demo.accounts().cancel(cancel).await.unwrap();
    assert_eq!(cancelled.state, SignInState::Cancelled);
    let after = std::fs::read_to_string(demo.home(DEFAULT).join("auth.json")).unwrap();
    assert_eq!(after, auth);
}

#[tokio::test]
async fn what_goes_wrong_is_said_in_plain_words() {
    let demo = demo();
    for (play, code, says) in [
        ("off", "shape_unavailable", "ChatGPT's security settings"),
        ("offline", "failed", "check this computer's connection"),
        ("old", "failed", "update it"),
    ] {
        demo.play(play);
        let refusal = refused(demo.start(None).await);
        assert_eq!(refusal.code, code, "{play}");
        assert!(refusal.message.contains(says), "{}", refusal.message);
        assert_eq!(refusal.next, None);
        assert!(!demo.home("studio").exists(), "{play}");
    }
    demo.play("refused");
    let ended = match demo.start(None).await {
        Ok(sign_in) => demo.ended(&sign_in).await.problem.unwrap().code,
        Err(refusal) => refusal.code,
    };
    assert_eq!(ended, "rejected");
}

#[test]
fn a_page_is_openais_and_comes_with_its_code() {
    let page = "1. Open this link\n\n   \u{1b}[94mhttps://auth.openai.com/codex/device\u{1b}[0m\n";
    let code = "2. Enter this one-time code\n\n   \u{1b}[94mWXYZ-12345\u{1b}[0m\n";
    let is_page = |text: &str| matches!(said(&Printed::of(text)), Said::Page(_));
    assert!(is_page(&format!("{page}{code}")));
    assert!(!is_page(page) && !is_page(code));
    let elsewhere = page.replace("auth.openai.com", "auth.openai.com.example");
    assert!(!is_page(&format!("{elsewhere}{code}")));
    let timed_out = "Error logging in with device code: device auth timed out after 15 minutes\n";
    assert!(said(&Printed::of(timed_out)) == Said::Expired);
}

// ── who an account is ──

#[tokio::test]
async fn the_built_in_account_is_also_who_signed_in_to_the_provider() {
    let demo = demo();
    let state = || async {
        let list = demo.accounts().list(ListRequest::default()).await.unwrap();
        list.harnesses[0].accounts[0].state
    };
    assert_eq!(state().await, AccountState::SignedOut);
    // A vault that isn't there: nobody, or who it held last.
    let vault_is_down = |down| demo.store.fail.store(down, Ordering::SeqCst);
    vault_is_down(true);
    assert_eq!(state().await, AccountState::SignedOut);
    vault_is_down(false);
    let mut record = SessionRecord::connected(credential("acc-own", 3600));
    *demo.store.value.lock().await = Some(record.clone());
    assert_eq!(state().await, AccountState::Ok);
    vault_is_down(true);
    assert_eq!(state().await, AccountState::Ok);
    vault_is_down(false);
    record.needs_login = true;
    *demo.store.value.lock().await = Some(record);
    assert_eq!(state().await, AccountState::NeedsSignIn);
    // The CLI's own sign-in goes first; one that can't be read is no
    // sign-out.
    demo.sign_in(DEFAULT, "ana@studio.example", "acc-1");
    assert_eq!(state().await, AccountState::Ok);
    std::fs::write(demo.home(DEFAULT).join("auth.json"), "{ half").unwrap();
    let place = demo.accounts().place(Some(DEFAULT)).await.unwrap();
    let identity = demo.accounts().harness().identity(&place).await;
    assert_eq!(identity.held, Held::Unknown);
}

#[tokio::test]
async fn each_account_has_the_usage_of_its_own_rollouts() {
    let demo = demo();
    demo.add("Studio").await;
    demo.sign_in("studio", "ana@studio.example", "acc-1");
    demo.sign_in(DEFAULT, "bia@studio.example", "acc-2");
    let day = demo.home("studio").join("sessions/2026/10/23");
    std::fs::create_dir_all(&day).unwrap();
    // Full, for a long time yet.
    let line = usage::tests::PRO.replace("16.0", "100.0");
    let line = line.replace("1793303337", "4102444800");
    std::fs::write(day.join("rollout-2026-10-23T11-25-28-a.jsonl"), line).unwrap();
    let list = demo.accounts().list(ListRequest::default()).await.unwrap();
    let [default, studio] = list.harnesses[0].accounts.as_slice() else {
        panic!("two accounts");
    };
    assert!(default.usage.is_none());
    assert_eq!(studio.state, AccountState::AtLimit);
    let usage = studio.usage.as_ref().unwrap();
    assert_eq!(usage.windows[0].kind, WindowKind::Week);
    assert_eq!(usage.plan.as_deref(), Some("pro"));
}

// ── the credential of a call ──

#[tokio::test]
async fn without_an_account_a_call_runs_as_it_always_did() {
    let demo = demo();
    // The CLI's sign-in is the session's last resort, read by itself.
    demo.sign_in(DEFAULT, "ana@studio.example", "acc-1");
    for account in [
        json!({}),
        json!({ "account": "" }),
        json!({ "account": " global " }),
    ] {
        let account = requested_account(Some(&account));
        assert_eq!(demo.runs_on(account).await.unwrap(), "legacy");
    }
    assert_eq!(demo.legacy.reads.load(Ordering::SeqCst), 3);
    *demo.store.value.lock().await = Some(SessionRecord::connected(credential("acc-own", 3600)));
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-own");
    assert!(!demo.root.path().join("accounts").exists());
}

#[tokio::test]
async fn a_call_runs_on_the_account_it_names_or_the_default_one() {
    let demo = demo();
    *demo.store.value.lock().await = Some(SessionRecord::connected(credential("acc-own", 3600)));
    demo.add("Studio").await;
    demo.add("Personal").await;
    demo.sign_in("studio", "ana@studio.example", "acc-studio");
    let expired = signed_in("ana@studio.example", "acc-personal", -5);
    demo.write("personal", expired);
    let options = json!({ "account": " studio ", "reasoning_effort": "high" });
    let asked = requested_account(Some(&options));
    assert_eq!(demo.runs_on(asked).await.unwrap(), "acc-studio");
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-own");
    demo.default_is("studio").await;
    let frozen = demo.auth.on(None).await.unwrap();
    demo.default_is(DEFAULT).await;
    // A call stays where it began.
    let credential = frozen.resolve(None).await.unwrap().unwrap();
    assert_eq!(account_id(&credential.value).as_deref(), Some("acc-studio"));
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-own");

    let error = demo.runs_on(Some("personal")).await.unwrap_err();
    assert_eq!(error.error_kind(), ErrorKind::AuthExpired);
    assert!(
        error.message.contains("\"personal\" has expired"),
        "{error}"
    );
    demo.write("personal", json!({ "tokens": null }));
    let error = demo.runs_on(Some("personal")).await.unwrap_err();
    assert_eq!(error.code, "not_signed_in");
    assert_eq!(error.error_kind(), ErrorKind::AuthExpired);
    std::fs::write(demo.home("personal").join("auth.json"), "{ half").unwrap();
    let error = demo.runs_on(Some("personal")).await.unwrap_err();
    assert_eq!(error.error_kind(), ErrorKind::Transient);
    let error = demo.runs_on(Some("client")).await.unwrap_err();
    assert_eq!(error.error_kind(), ErrorKind::Permanent);
    // Which account is the default can't be told: never another one's.
    std::fs::write(demo.root.path().join("accounts/accounts.json"), "{ half").unwrap();
    let error = demo.runs_on(None).await.unwrap_err();
    assert_eq!(error.error_kind(), ErrorKind::Transient);
}

#[tokio::test]
async fn the_built_in_account_by_name_is_the_clis_person() {
    let demo = demo();
    let by_name = || demo.runs_on(Some(DEFAULT));
    // The CLI has nobody: who signed in to the provider.
    *demo.store.value.lock().await = Some(SessionRecord::connected(credential("acc-own", 3600)));
    assert_eq!(by_name().await.unwrap(), "acc-own");
    demo.sign_in(DEFAULT, "ana@studio.example", "acc-1");
    assert_eq!(by_name().await.unwrap(), "acc-1");
    // Its token expired: the provider's, only when it is the same person's.
    demo.write(DEFAULT, signed_in("ana@studio.example", "acc-1", -5));
    assert_eq!(by_name().await.unwrap_err().code, "auth_expired");
    demo.write(DEFAULT, signed_in("ana@studio.example", "acc-own", -5));
    let own = demo.auth.on(Some(DEFAULT)).await.unwrap();
    let own = own.resolve(None).await.unwrap().unwrap();
    assert_eq!(own.source, CredentialSource::Managed);
}

#[tokio::test]
async fn a_refused_token_is_refused_until_codex_writes_another() {
    let demo = demo();
    demo.add("Studio").await;
    demo.sign_in("studio", "ana@studio.example", "acc-1");
    let call = demo.auth.on(Some("studio")).await.unwrap();
    let first = call.resolve(None).await.unwrap().unwrap();
    let token = crate::config::extract_access_token(&first.value).unwrap();
    let state = || async {
        let list = demo.accounts().list(ListRequest::default()).await.unwrap();
        list.harnesses[0].accounts[1].state
    };
    // Another token is there already: worth another call.
    demo.write("studio", signed_in("ana@studio.example", "acc-1", 7200));
    let fresh = call.resolve(Some(&token)).await.unwrap().unwrap();
    assert!(call.renewed(&fresh));
    assert_eq!(state().await, AccountState::Ok);
    let token = crate::config::extract_access_token(&fresh.value).unwrap();
    let error = call.resolve(Some(&token)).await.err().unwrap();
    assert_eq!(error.error_kind(), ErrorKind::AuthExpired);
    assert_eq!(state().await, AccountState::NeedsSignIn);
    assert!(demo.runs_on(Some("studio")).await.is_err());
    demo.write("studio", signed_in("ana@studio.example", "acc-1", 9000));
    assert_eq!(state().await, AccountState::Ok);
    assert!(demo.runs_on(Some("studio")).await.is_ok());
}

#[tokio::test]
async fn a_turn_refused_goes_on_with_the_token_codex_wrote_meanwhile() {
    let demo = demo();
    demo.add("Studio").await;
    // The turn began with another token, on the same ChatGPT account.
    demo.sign_in("studio", "ana@studio.example", "account");
    let call = demo.auth.on(Some("studio")).await.unwrap();
    let now = call.resolve(None).await.unwrap().unwrap();
    let token = crate::config::extract_access_token(&now.value).unwrap();
    let (_, requests) = stream_requests(call, vec![UNAUTHORIZED, STREAM_OK]).await;
    assert_eq!(requests.len(), 2);
    assert!(requests[1].contains(&format!("Bearer {token}")));
    // Somebody signed another person in: this turn isn't theirs.
    demo.sign_in("studio", "bia@studio.example", "another");
    let call = demo.auth.on(Some("studio")).await.unwrap();
    let (_, requests) = stream_requests(call, vec![UNAUTHORIZED, STREAM_OK]).await;
    assert_eq!(requests.len(), 1);
}

// ── what runs on an account ──

#[tokio::test]
async fn an_account_something_runs_on_is_not_deleted() {
    let demo = demo();
    demo.add("Studio").await;
    demo.sign_in("studio", "ana@studio.example", "acc-1");
    let home = demo.home("studio");
    let turn = demo.auth.on(Some("studio")).await.unwrap();
    let another = turn.clone();
    drop(turn);
    let refusal = demo.remove("studio").await.unwrap_err();
    assert_eq!(refusal.code, "in_use");
    assert!(refusal.message.contains("turn"), "{}", refusal.message);
    drop(another);

    // A Codex somebody opened on it, through another path to the folder.
    let link = demo.root.path().join("link");
    std::os::unix::fs::symlink(&home, &link).unwrap();
    let mut codex = std::process::Command::new("sleep")
        .arg("600")
        .env("CODEX_HOME", &link)
        .spawn()
        .unwrap();
    // It has its environment once it runs its program.
    let until = Instant::now() + Duration::from_secs(10);
    while processes_on(&home) == 0 {
        assert!(Instant::now() < until, "it is not seen");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let refusal = demo.remove("studio").await;
    codex.kill().unwrap();
    codex.wait().unwrap();
    assert_eq!(refusal.unwrap_err().code, "in_use");
    assert!(home.join("auth.json").exists());
    assert!(demo.remove("studio").await.unwrap());
    assert!(!home.exists());
}

#[tokio::test]
async fn a_user_with_no_home_folder_has_the_providers_own_session() {
    let demo = demo();
    let (session, store, _, _) = setup();
    *store.value.lock().await = Some(SessionRecord::connected(credential("acc-own", 3600)));
    let codex = Codex {
        home: None,
        home_is_set: false,
        root: None,
        program: Some(demo.root.path().join("bin/codex")),
        session: session.clone(),
        last_session: Mutex::new(Identity::signed_out()),
        calls: Arc::default(),
    };
    let auth = CodexAuth::new(session, Accounts::new(codex));
    for account in [None, Some(DEFAULT)] {
        let own = auth.on(account).await.unwrap().resolve(None).await.unwrap();
        assert_eq!(own.unwrap().source, CredentialSource::Managed);
    }
    let accounts = auth.accounts().unwrap();
    let list = accounts.list(ListRequest::default()).await.unwrap();
    assert_eq!(list.harnesses[0].accounts[0].state, AccountState::Ok);
    let demo = Demo { auth, ..demo };
    let refusal = refused(demo.start(Some(DEFAULT)).await);
    assert!(
        refusal.message.contains("no home folder"),
        "{}",
        refusal.message
    );
}

#[test]
fn an_account_is_one_folder_of_codex() {
    let demo = demo();
    let codex = demo.accounts().harness();
    let place = |builtin| Place {
        account: "any".into(),
        folder: Some(demo.home(DEFAULT)),
        builtin,
    };
    let command = |builtin| {
        codex
            .command(&place(builtin), Shape::DeviceCode, None)
            .unwrap()
    };
    assert!(!command(true).keyring && !command(false).keyring);
    // The CLI's own settings say it keeps its sign-in in the keyring.
    let settings = "cli_auth_credentials_store = \"keyring\"\n";
    std::fs::write(demo.home(DEFAULT).join("config.toml"), settings).unwrap();
    assert!(command(true).keyring && !command(false).keyring);
}
