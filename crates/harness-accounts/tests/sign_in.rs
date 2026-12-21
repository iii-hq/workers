//! The sign-in machine and the accounts over the stand-in CLI of
//! `examples/demo-owner/acme.sh`, in a real terminal.
#![cfg(all(unix, feature = "owner"))]

#[path = "../examples/demo-owner/acme.rs"]
mod acme;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use acme::Acme;
use iii_harness_accounts::wire::{
    AccountState, AddRequest, ChangeKind, CredentialRequest, FamilyState, InputAs, ListRequest,
    OwnerEvent, Refusal, RemoveRequest, Retry, RetryHint, SetDefaultRequest, Shape, SignIn,
    SignInCancelRequest, SignInInputRequest, SignInStartRequest, SignInState, SignInStatusRequest,
    SwitchState, UpdateRequest, UsageReadRequest,
};
use iii_harness_accounts::{
    Accounts, Clocks, Command, DEFAULT, Harness, Identity, Place, Printed, Said, Spec, catalog,
};
use tempfile::TempDir;

const PAGE: &str = "https://accounts.acme.example/oauth/authorize?client_id=acme-cli&response_type=code&scope=profile%20usage&code_challenge=Zm9vYmFyYmF6&state=7hQk2mTn9wXy";

struct Demo {
    root: TempDir,
    accounts: Accounts<Acme>,
}

fn acme_in(root: &Path) -> Acme {
    Acme {
        cli: Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/demo-owner/acme.sh"),
        accounts: Some(root.join("accounts")),
        own: root.join("own"),
        play: Mutex::default(),
    }
}

fn accounts_in(root: &Path, clocks: Clocks) -> Accounts<Acme> {
    Accounts::with_clocks(acme_in(root), clocks)
}

fn clocks() -> Clocks {
    Clocks {
        page: Duration::from_secs(10),
        check: Duration::from_secs(10),
        linger: Duration::from_secs(60),
        stop: Duration::from_millis(500),
    }
}

fn demo_with(clocks: Clocks, play: &str) -> Demo {
    let root = tempfile::tempdir().unwrap();
    let accounts = accounts_in(root.path(), clocks);
    *accounts.harness().play.lock().unwrap() = play.into();
    Demo { root, accounts }
}

fn demo() -> Demo {
    demo_with(clocks(), "")
}

fn request(shape: Shape) -> SignInStartRequest {
    SignInStartRequest {
        harness: "acme".into(),
        account: None,
        name: None,
        color: None,
        shape: Some(shape),
        browser: None,
        make_default: None,
        client_ref: Some("window-1".into()),
    }
}

fn on(account: &str, shape: Shape) -> SignInStartRequest {
    SignInStartRequest {
        account: Some(account.into()),
        client_ref: None,
        ..request(shape)
    }
}

fn value(sign_in: &SignIn, value: &str) -> SignInInputRequest {
    SignInInputRequest {
        harness: "acme".into(),
        login_id: sign_in.login_id.clone(),
        secret_value: value.into(),
        input_as: None,
    }
}

impl Demo {
    fn folder(&self, account: &str) -> PathBuf {
        match account {
            DEFAULT => self.root.path().join("own"),
            id => self.root.path().join("accounts").join(id),
        }
    }

    async fn start(&self, request: SignInStartRequest) -> SignIn {
        ok(self.accounts.start(request).await)
    }

    async fn status(&self, sign_in: &SignIn, version: Option<u64>) -> Result<SignIn, Refusal> {
        let request = SignInStatusRequest {
            harness: "acme".into(),
            login_id: sign_in.login_id.clone(),
            version,
            wait_ms: Some(20_000),
        };
        self.accounts.status(request).await
    }

    async fn ended(&self, sign_in: &SignIn) -> SignIn {
        let mut now = ok(self.status(sign_in, None).await);
        while !now.state.ended() {
            now = ok(self.status(sign_in, Some(now.version)).await);
        }
        now
    }

    /// Waits until an ended sign-in is told no more.
    async fn forgotten(&self, sign_in: &SignIn) {
        let until = Instant::now() + Duration::from_secs(10);
        while self.status(sign_in, None).await.is_ok() {
            assert!(Instant::now() < until, "it is still told");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn cancel(&self, sign_in: &SignIn) -> SignInState {
        let request = SignInCancelRequest {
            harness: "acme".into(),
            login_id: sign_in.login_id.clone(),
        };
        self.accounts.cancel(request).await.unwrap().state
    }

    async fn ids(&self) -> Vec<String> {
        let list = self.accounts.list(ListRequest::default()).await.unwrap();
        let accounts = &list.harnesses[0].accounts;
        accounts.iter().map(|account| account.id.clone()).collect()
    }

    fn approve(&self, account: &str) {
        std::fs::write(self.folder(account).join("approved"), "").unwrap();
    }

    fn sign_in_on_disk(&self, account: &str) {
        std::fs::create_dir_all(self.folder(account)).unwrap();
        let auth = r#"{"email":"bia@studio.example"}"#;
        std::fs::write(self.folder(account).join("auth.json"), auth).unwrap();
    }
}

/// Neither `SignIn` nor its results have a `Debug` to unwrap with.
fn ok(result: Result<SignIn, Refusal>) -> SignIn {
    match result {
        Ok(sign_in) => sign_in,
        Err(refusal) => panic!("{refusal}"),
    }
}

fn refused(result: Result<SignIn, Refusal>) -> Refusal {
    match result {
        Ok(sign_in) => panic!("no refusal, but {:?}", sign_in.state),
        Err(refusal) => refusal,
    }
}

fn alive(pid: i32) -> bool {
    // A zombie of ours would answer too: none is, its parent reaps it.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// The CLI's pid and its child's, once the stubborn one wrote them.
async fn pids(folder: &Path) -> Vec<i32> {
    let text = std::fs::read_to_string(folder.join("pids")).unwrap();
    text.split_whitespace()
        .map(|pid| pid.parse().unwrap())
        .collect()
}

async fn all_gone(pids: &[i32]) {
    let until = Instant::now() + Duration::from_secs(5);
    while pids.iter().any(|pid| alive(*pid)) {
        assert!(Instant::now() < until, "{pids:?} still run");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// ── signing in ──

#[tokio::test]
async fn a_device_code_signs_a_new_account_in() {
    let demo = demo();
    let mut changes = demo.accounts.changes();
    let sign_in = demo
        .start(SignInStartRequest {
            name: Some("Studio".into()),
            make_default: Some(true),
            ..request(Shape::DeviceCode)
        })
        .await;
    assert_eq!(sign_in.state, SignInState::Waiting);
    assert_eq!(sign_in.url.as_deref(), Some("https://acme.example/device"));
    assert_eq!(sign_in.user_code.as_deref(), Some("WXYZ-1234"));
    assert_eq!((sign_in.account.as_str(), sign_in.new), ("studio", true));
    assert!(sign_in.expires_at_ms > 0);
    // It is on the list meanwhile, signed out, without the link.
    let list = demo.accounts.list(ListRequest::default()).await.unwrap();
    let family = &list.harnesses[0];
    assert_eq!(family.state, FamilyState::SignIn);
    assert_eq!(family.accounts[1].state, AccountState::SignedOut);
    assert_eq!(family.sign_ins[0].state, SignInState::Waiting);
    let listed = serde_json::to_string(&list).unwrap();
    assert!(!listed.contains("acme.example") && !listed.contains("WXYZ"));

    demo.approve("studio");
    let done = demo.ended(&sign_in).await;
    assert_eq!(done.state, SignInState::Done);
    let result = done.result.unwrap();
    assert_eq!(
        (result.name.as_str(), result.created, result.default),
        ("Studio", true, true)
    );
    assert_eq!(result.email.as_deref(), Some("ana@studio.example"));
    assert_eq!(demo.ids().await, [DEFAULT, "studio"]);
    let place = demo.accounts.place(None).await.unwrap();
    assert_eq!(place.folder, Some(demo.folder("studio")));

    let mut told: Vec<OwnerEvent> = Vec::new();
    while let Ok(event) = changes.try_recv() {
        told.push(event);
    }
    let states: Vec<_> = told.iter().filter_map(|event| event.state).collect();
    assert_eq!(
        states,
        [
            SignInState::Starting,
            SignInState::Waiting,
            SignInState::Done
        ]
    );
    let has = |kind| told.iter().any(|event| event.change == kind);
    assert!(has(ChangeKind::Accounts) && has(ChangeKind::Default));
    let told = serde_json::to_string(&told).unwrap();
    assert!(
        !told.contains("acme.example") && !told.contains("WXYZ"),
        "{told}"
    );
}

#[tokio::test]
async fn a_pasted_code_is_checked_and_can_be_tried_again() {
    let demo = demo();
    let sign_in = demo.start(on(DEFAULT, Shape::PasteCode)).await;
    // Through colours and the CLI's own wrapping.
    assert_eq!(sign_in.url.as_deref(), Some(PAGE));
    assert!(!sign_in.new);

    // One that can't be it never reaches the CLI.
    for wrong in ["nonsense", "demo\u{1b}code", &"code".repeat(2000)] {
        let refusal = refused(demo.accounts.input(value(&sign_in, wrong)).await);
        assert_eq!(refusal.code, "invalid_code");
        assert_eq!(refusal.retry, Some(Retry::How(RetryHint::Input)));
    }
    let as_key = SignInInputRequest {
        input_as: Some(InputAs::Key),
        ..value(&sign_in, "demo-code")
    };
    assert_eq!(
        refused(demo.accounts.input(as_key).await).code,
        "invalid_input"
    );
    assert_eq!(
        demo.status(&sign_in, None)
            .await
            .unwrap_or_else(|e| panic!("{e}"))
            .version,
        sign_in.version
    );

    let refusal = refused(demo.accounts.input(value(&sign_in, "again-code")).await);
    assert_eq!(
        (refusal.code.as_str(), refusal.retry),
        ("invalid_code", Some(Retry::How(RetryHint::Input)))
    );
    assert_eq!(refusal.message, "Invalid code: …. Please try again.");
    let waiting = ok(demo.status(&sign_in, None).await);
    assert_eq!(waiting.state, SignInState::Waiting);
    assert_eq!(waiting.problem.unwrap().code, "invalid_code");

    let done = ok(demo.accounts.input(value(&sign_in, " demo-code\n")).await);
    assert_eq!(done.state, SignInState::Done);
    assert!(done.problem.is_none());
    let result = done.result.unwrap();
    assert_eq!(
        (result.account.as_str(), result.created, result.default),
        (DEFAULT, false, true)
    );
    assert!(demo.folder(DEFAULT).join("auth.json").exists());
    // Once more: it is over, and how.
    let again = ok(demo.accounts.input(value(&sign_in, "demo-code")).await);
    assert_eq!(again.state, SignInState::Done);
}

#[tokio::test]
async fn a_refused_code_ends_it_and_says_nothing_secret() {
    let demo = demo();
    let sign_in = demo.start(on(DEFAULT, Shape::PasteCode)).await;
    let refusal = refused(demo.accounts.input(value(&sign_in, "secret-code-9")).await);
    assert_eq!(
        (refusal.code.as_str(), refusal.retry),
        ("rejected", Some(Retry::How(RetryHint::NewLink)))
    );
    assert!(
        refusal.message.starts_with("Login failed: … was refused"),
        "{}",
        refusal.message
    );
    assert!(
        !refusal.message.contains("secret-code-9"),
        "{}",
        refusal.message
    );
    assert!(
        !refusal.message.contains("challenge"),
        "{}",
        refusal.message
    );
    let ended = ok(demo.status(&sign_in, None).await);
    assert_eq!(ended.state, SignInState::Failed);
}

#[tokio::test]
async fn a_check_that_takes_too_long_ends_it() {
    let demo = demo_with(
        Clocks {
            check: Duration::from_millis(400),
            ..clocks()
        },
        "",
    );
    let sign_in = demo.start(on(DEFAULT, Shape::PasteCode)).await;
    // Two at once wait for the same outcome.
    let (first, second) = tokio::join!(
        demo.accounts.input(value(&sign_in, "slow-code")),
        demo.accounts.input(value(&sign_in, "demo-code")),
    );
    assert_eq!(refused(first), refused(second));
    assert_eq!(
        ok(demo.status(&sign_in, None).await).state,
        SignInState::Failed
    );
}

#[tokio::test]
async fn nothing_goes_back_to_a_device_code() {
    let demo = demo();
    let sign_in = demo.start(on(DEFAULT, Shape::DeviceCode)).await;
    let refusal = refused(demo.accounts.input(value(&sign_in, "demo-code")).await);
    assert_eq!(refusal.code, "not_supported");
    demo.accounts.shutdown().await;
}

#[tokio::test]
async fn what_it_asks_before_its_page_is_answered() {
    let demo = demo_with(clocks(), "asks");
    let sign_in = demo.start(on(DEFAULT, Shape::DeviceCode)).await;
    assert_eq!(sign_in.user_code.as_deref(), Some("WXYZ-1234"));
    demo.approve(DEFAULT);
    assert_eq!(demo.ended(&sign_in).await.state, SignInState::Done);
}

#[tokio::test]
async fn what_it_opens_here_opens_nothing() {
    let demo = demo_with(clocks(), "opens");
    let sign_in = demo.start(on(DEFAULT, Shape::PasteCode)).await;
    assert_eq!(sign_in.url.as_deref(), Some(PAGE));
    demo.accounts.shutdown().await;
}

// ── when it doesn't work ──

#[tokio::test]
async fn a_cli_that_shows_no_page_fails_and_leaves_no_account() {
    let demo = demo_with(
        Clocks {
            page: Duration::from_millis(400),
            ..clocks()
        },
        "no-page",
    );
    let refusal = refused(demo.accounts.start(request(Shape::DeviceCode)).await);
    assert_eq!(refusal.code, "failed");
    assert_eq!(
        refusal.message,
        "Acme showed no page to sign in on: Connecting to Acme..."
    );
    assert_eq!(demo.ids().await, [DEFAULT]);
    assert!(!demo.folder("account-2").exists());
}

#[tokio::test]
async fn a_cli_that_dies_says_why() {
    let demo = demo_with(clocks(), "dies");
    let refusal = refused(demo.accounts.start(request(Shape::DeviceCode)).await);
    assert_eq!(
        refusal.message,
        "Acme's sign-in ended: Error: could not reach acme.example"
    );
    assert_eq!(demo.ids().await, [DEFAULT]);
}

#[tokio::test]
async fn a_shape_that_is_off_names_the_next_one() {
    let demo = demo_with(clocks(), "device-off");
    let refusal = refused(demo.accounts.start(request(Shape::DeviceCode)).await);
    assert_eq!(refusal.code, "shape_unavailable");
    assert_eq!(refusal.next, Some(Shape::PasteCode));
    assert_eq!(demo.ids().await, [DEFAULT]);
    // The same client goes on with it.
    let sign_in = demo.start(request(Shape::PasteCode)).await;
    assert_eq!(sign_in.account, "account-2");
    demo.accounts.shutdown().await;
}

#[tokio::test]
async fn what_it_cannot_do_is_refused_before_anything_starts() {
    let demo = demo();
    let start = |request| async { refused(demo.accounts.start(request).await).code };
    assert_eq!(start(request(Shape::PageAddress)).await, "not_supported");
    let no_ref = SignInStartRequest {
        client_ref: None,
        ..request(Shape::DeviceCode)
    };
    assert_eq!(start(no_ref).await, "invalid_input");
    assert_eq!(
        start(on("client", Shape::DeviceCode)).await,
        "unknown_account"
    );
    let other = SignInStartRequest {
        harness: "codex".into(),
        ..request(Shape::DeviceCode)
    };
    assert_eq!(start(other).await, "unknown_harness");
    let same_name = SignInStartRequest {
        name: Some("acme".into()),
        ..request(Shape::DeviceCode)
    };
    assert_eq!(start(same_name).await, "invalid_input");
    assert_eq!(demo.ids().await, [DEFAULT]);

    let root = tempfile::tempdir().unwrap();
    let missing = Acme {
        cli: root.path().join("nowhere"),
        ..acme_in(root.path())
    };
    let accounts = Accounts::with_clocks(missing, clocks());
    let refusal = refused(accounts.start(request(Shape::DeviceCode)).await);
    assert_eq!(refusal.code, "not_installed");
    let list = accounts.list(ListRequest::default()).await.unwrap();
    assert_eq!(list.harnesses[0].state, FamilyState::Install);
}

#[tokio::test]
async fn a_page_runs_out() {
    let root = tempfile::tempdir().unwrap();
    let accounts = Accounts::with_clocks(Short(acme_in(root.path())), clocks());
    let sign_in = ok(accounts.start(request(Shape::DeviceCode)).await);
    let ended = accounts
        .status(SignInStatusRequest {
            harness: "acme".into(),
            login_id: sign_in.login_id.clone(),
            version: Some(sign_in.version),
            wait_ms: Some(20_000),
        })
        .await;
    let ended = ok(ended);
    assert_eq!(ended.state, SignInState::Expired);
    let problem = ended.problem.unwrap();
    assert_eq!(
        (problem.code.as_str(), problem.retry),
        ("expired", RetryHint::NewLink)
    );
    accounts.shutdown().await;
}

// ── one at a time, and again ──

#[tokio::test]
async fn a_retry_with_its_client_ref_makes_no_second_account() {
    let demo = demo();
    let (first, second) = tokio::join!(
        demo.start(request(Shape::DeviceCode)),
        demo.start(request(Shape::DeviceCode)),
    );
    assert_eq!(first.login_id, second.login_id);
    assert_eq!(demo.ids().await, [DEFAULT, "account-2"]);
    assert_eq!(demo.cancel(&first).await, SignInState::Cancelled);
    // That one is over: the same ref starts another.
    let third = demo.start(request(Shape::DeviceCode)).await;
    assert_ne!(third.login_id, first.login_id);
    demo.accounts.shutdown().await;
}

#[tokio::test]
async fn a_new_start_replaces_the_one_under_way() {
    let demo = demo_with(clocks(), "stubborn");
    let first = demo.start(request(Shape::DeviceCode)).await;
    let running = pids(&demo.folder(&first.account)).await;
    let second = demo.start(on(&first.account, Shape::PasteCode)).await;
    assert_ne!(first.login_id, second.login_id);
    all_gone(&running).await;
    assert_eq!(demo.ended(&first).await.state, SignInState::Cancelled);
    // The account is still the one made for a sign-in.
    assert!(second.new);
    assert_eq!(demo.ids().await, [DEFAULT, "account-2"]);
    assert_eq!(demo.cancel(&second).await, SignInState::Cancelled);
    assert_eq!(demo.ids().await, [DEFAULT]);
}

#[tokio::test]
async fn a_failed_new_account_waits_for_another_try_then_goes() {
    let demo = demo_with(
        Clocks {
            linger: Duration::from_millis(1500),
            ..clocks()
        },
        "",
    );
    let first = demo.start(request(Shape::PasteCode)).await;
    refused(demo.accounts.input(value(&first, "used-code")).await);
    assert_eq!(demo.ids().await, [DEFAULT, "account-2"]);
    // Try again on the same account; the first one's end doesn't take it.
    let second = demo.start(on("account-2", Shape::PasteCode)).await;
    assert!(second.new);
    demo.forgotten(&first).await;
    assert_eq!(demo.ids().await, [DEFAULT, "account-2"]);
    refused(demo.accounts.input(value(&second, "used-code")).await);
    demo.forgotten(&second).await;
    assert_eq!(demo.ids().await, [DEFAULT]);
    assert!(!demo.folder("account-2").exists());
}

#[tokio::test]
async fn status_waits_for_news_and_not_longer_than_asked() {
    let demo = demo();
    let sign_in = demo.start(on(DEFAULT, Shape::DeviceCode)).await;
    let began = Instant::now();
    let same = demo
        .accounts
        .status(SignInStatusRequest {
            harness: "acme".into(),
            login_id: sign_in.login_id.clone(),
            version: Some(sign_in.version),
            wait_ms: Some(300),
        })
        .await;
    assert_eq!(ok(same).version, sign_in.version);
    assert!(began.elapsed() >= Duration::from_millis(300));
    let (news, ()) = tokio::join!(demo.status(&sign_in, Some(sign_in.version)), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        demo.approve(DEFAULT);
    });
    assert_eq!(ok(news).state, SignInState::Done);
}

// ── ending ──

#[tokio::test]
async fn cancel_ends_the_whole_group() {
    let demo = demo_with(clocks(), "stubborn");
    let sign_in = demo.start(request(Shape::DeviceCode)).await;
    let running = pids(&demo.folder(&sign_in.account)).await;
    assert_eq!(running.len(), 2);
    assert!(running.iter().all(|pid| alive(*pid)));
    assert_eq!(demo.cancel(&sign_in).await, SignInState::Cancelled);
    all_gone(&running).await;
    // And its account went with it, the answer stays.
    assert_eq!(demo.ids().await, [DEFAULT]);
    assert!(!demo.folder(&sign_in.account).exists());
    assert_eq!(demo.cancel(&sign_in).await, SignInState::Cancelled);
}

#[tokio::test]
async fn one_that_finished_before_its_cancel_is_done_but_not_the_default() {
    let demo = demo();
    let sign_in = demo
        .start(SignInStartRequest {
            make_default: Some(true),
            ..request(Shape::DeviceCode)
        })
        .await;
    // The CLI wrote its files and had no time to say so.
    demo.sign_in_on_disk(&sign_in.account);
    assert_eq!(demo.cancel(&sign_in).await, SignInState::Done);
    assert_eq!(demo.ids().await, [DEFAULT, "account-2"]);
    assert!(!demo.ended(&sign_in).await.result.unwrap().default);
}

#[tokio::test]
async fn a_worker_that_stops_leaves_nothing() {
    let demo = demo_with(clocks(), "stubborn");
    let sign_in = demo.start(request(Shape::DeviceCode)).await;
    let running = pids(&demo.folder(&sign_in.account)).await;
    demo.accounts.shutdown().await;
    all_gone(&running).await;
    assert_eq!(demo.ids().await, [DEFAULT]);
    assert_eq!(
        refused(demo.accounts.start(request(Shape::DeviceCode)).await).code,
        "busy"
    );
}

#[test]
fn a_worker_that_was_killed_is_cleaned_up_after() {
    let root = tempfile::tempdir().unwrap();
    let running = {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let accounts = accounts_in(root.path(), clocks());
        *accounts.harness().play.lock().unwrap() = "stubborn".into();
        let folders = root.path().join("accounts");
        // Everything stops where it is, as a runtime that goes does.
        runtime.block_on(async {
            for name in ["Lost", "Finished"] {
                let request = SignInStartRequest {
                    name: Some(name.into()),
                    client_ref: Some(name.into()),
                    ..request(Shape::DeviceCode)
                };
                ok(accounts.start(request).await);
            }
            std::fs::write(folders.join("finished/auth.json"), "{}").unwrap();
            let mut running = pids(&folders.join("lost")).await;
            running.extend(pids(&folders.join("finished")).await);
            running
        })
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        all_gone(&running).await;
        let accounts = accounts_in(root.path(), clocks());
        let list = accounts.list(ListRequest::default()).await.unwrap();
        let ids: Vec<_> = list.harnesses[0]
            .accounts
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(ids, [DEFAULT, "finished"]);
        assert!(!root.path().join("accounts/lost").exists());
        assert!(list.harnesses[0].sign_ins.is_empty());
    });
}

#[tokio::test]
async fn another_process_signing_in_is_left_alone() {
    let demo = demo();
    let sign_in = demo.start(request(Shape::DeviceCode)).await;
    // The same accounts, from another engine on this computer.
    let other = accounts_in(demo.root.path(), clocks());
    let list = other.list(ListRequest::default()).await.unwrap();
    assert_eq!(list.harnesses[0].accounts.len(), 2);
    let refusal = refused(other.start(on(&sign_in.account, Shape::DeviceCode)).await);
    assert_eq!(refusal.code, "busy");
    let remove = RemoveRequest {
        harness: "acme".into(),
        account: sign_in.account.clone(),
        delete_files: Some(true),
    };
    assert_eq!(other.remove(remove).await.unwrap_err().code, "signing_in");
    demo.approve(&sign_in.account);
    assert_eq!(demo.ended(&sign_in).await.state, SignInState::Done);
}

// ── the accounts ──

#[tokio::test]
async fn accounts_are_added_renamed_defaulted_and_removed() {
    let demo = demo();
    let accounts = &demo.accounts;
    let account = accounts
        .add(AddRequest {
            harness: "acme".into(),
            name: Some("Client".into()),
            color: None,
        })
        .await
        .unwrap();
    assert_eq!(
        (account.id.as_str(), account.state),
        ("client", AccountState::SignedOut)
    );
    let default = |account: &str| {
        accounts.set_default(SetDefaultRequest {
            harness: "acme".into(),
            account: account.into(),
        })
    };
    assert_eq!(default("client").await.unwrap_err().code, "not_signed_in");
    demo.sign_in_on_disk("client");
    assert_eq!(
        default("client").await.unwrap().state,
        SwitchState::Switched
    );
    assert_eq!(
        default("client").await.unwrap().state,
        SwitchState::Unchanged
    );

    let renamed = accounts
        .update(UpdateRequest {
            harness: "acme".into(),
            account: "client".into(),
            name: Some("Team".into()),
            color: Some("violet".into()),
            shared: None,
        })
        .await
        .unwrap();
    assert_eq!(
        (renamed.id.as_str(), renamed.name.as_str()),
        ("client", "Team")
    );
    assert_eq!(renamed.email.as_deref(), Some("bia@studio.example"));

    let remove = |account: &str| {
        accounts.remove(RemoveRequest {
            harness: "acme".into(),
            account: account.into(),
            delete_files: Some(true),
        })
    };
    assert_eq!(remove(DEFAULT).await.unwrap_err().code, "is_builtin");
    assert_eq!(remove("client").await.unwrap_err().code, "is_default");
    demo.sign_in_on_disk(DEFAULT);
    default(DEFAULT).await.unwrap();
    std::fs::write(demo.folder("client").join("busy"), "").unwrap();
    let refusal = remove("client").await.unwrap_err();
    assert_eq!(
        (refusal.code.as_str(), refusal.retry),
        ("in_use", Some(Retry::Again(true)))
    );
    std::fs::remove_file(demo.folder("client").join("busy")).unwrap();
    assert!(remove("client").await.unwrap().removed);
    assert!(!remove("client").await.unwrap().removed);
    assert!(!demo.folder("client").exists());

    let credential = |account: &str| {
        accounts.credential(CredentialRequest {
            account: account.into(),
        })
    };
    assert!(credential(DEFAULT).await.is_ok());
    assert!(credential("client").await.is_err());
}

#[tokio::test]
async fn an_account_signing_in_is_not_removed() {
    let demo = demo();
    let sign_in = demo.start(request(Shape::DeviceCode)).await;
    let remove = RemoveRequest {
        harness: "acme".into(),
        account: sign_in.account.clone(),
        delete_files: None,
    };
    assert_eq!(
        demo.accounts.remove(remove).await.unwrap_err().code,
        "signing_in"
    );
    demo.accounts.shutdown().await;
}

#[tokio::test]
async fn usage_and_state_are_the_harnesss() {
    let demo = demo();
    demo.sign_in_on_disk(DEFAULT);
    std::fs::write(demo.folder(DEFAULT).join("used"), "100").unwrap();
    let list = demo.accounts.list(ListRequest::default()).await.unwrap();
    let family = &list.harnesses[0];
    assert_eq!(
        (family.state, family.accounts[0].state),
        (FamilyState::Ready, AccountState::AtLimit)
    );
    assert_eq!(
        family.accounts[0].usage.as_ref().unwrap().windows[0].used_percent,
        100.0
    );
    // Read again only when it is old.
    std::fs::write(demo.folder(DEFAULT).join("used"), "5").unwrap();
    let read = UsageReadRequest {
        refresh: Some(true),
        ..UsageReadRequest::default()
    };
    let read = demo.accounts.usage_read(read).await.unwrap();
    let usage = read.harnesses[0].accounts[0].usage.as_ref().unwrap();
    assert_eq!(usage.windows[0].used_percent, 100.0);

    let refused = r#"{"email":"ana@studio.example","refused":true}"#;
    std::fs::write(demo.folder(DEFAULT).join("auth.json"), refused).unwrap();
    let list = demo.accounts.list(ListRequest::default()).await.unwrap();
    assert_eq!(
        list.harnesses[0].accounts[0].state,
        AccountState::NeedsSignIn
    );
}

#[tokio::test]
async fn a_family_of_one_account() {
    let root = tempfile::tempdir().unwrap();
    let harness = Acme {
        accounts: None,
        ..acme_in(root.path())
    };
    let accounts = Accounts::with_clocks(harness, clocks());
    let family = &accounts.describe().families[0];
    assert!(!family.multi && !family.can.add && family.can.sign_out);
    // No account to name, and none made.
    let sign_in = ok(accounts
        .start(SignInStartRequest {
            client_ref: None,
            ..request(Shape::DeviceCode)
        })
        .await);
    assert_eq!((sign_in.account.as_str(), sign_in.new), (DEFAULT, false));
    std::fs::write(root.path().join("own/approved"), "").unwrap();
    let done = accounts
        .status(SignInStatusRequest {
            harness: "acme".into(),
            login_id: sign_in.login_id,
            version: Some(sign_in.version),
            wait_ms: Some(20_000),
        })
        .await;
    assert!(ok(done).result.unwrap().default);
    let add = AddRequest {
        harness: "acme".into(),
        name: None,
        color: None,
    };
    assert_eq!(accounts.add(add).await.unwrap_err().code, "not_supported");
    // Removing it signs it out.
    let remove = || {
        accounts.remove(RemoveRequest {
            harness: "acme".into(),
            account: DEFAULT.into(),
            delete_files: None,
        })
    };
    assert!(remove().await.unwrap().removed);
    assert!(!remove().await.unwrap().removed);
    assert!(!root.path().join("own/auth.json").exists());
    assert!(!root.path().join("accounts").exists());
}

#[test]
fn an_owner_registers_the_contracts_functions() {
    let root = tempfile::tempdir().unwrap();
    let functions = catalog(&acme_in(root.path()));
    let names: Vec<_> = functions.iter().map(|function| function.name).collect();
    assert_eq!(
        names,
        [
            "describe",
            "list",
            "usage::read",
            "sign_in::start",
            "sign_in::status",
            "sign_in::input",
            "sign_in::cancel",
            "set_default",
            "add",
            "update",
            "remove",
            "credential",
            "on-changed",
        ]
    );
}

// ── another adapter ──

/// Acme, whose pages work for half a second.
struct Short(Acme);

impl Harness for Short {
    fn spec(&self) -> Spec {
        Spec {
            expires: Duration::from_millis(500),
            ..self.0.spec()
        }
    }

    fn root(&self) -> Option<PathBuf> {
        self.0.root()
    }

    fn installed(&self) -> Result<(), String> {
        self.0.installed()
    }

    async fn identity(&self, place: &Place) -> Identity {
        self.0.identity(place).await
    }

    fn command(&self, place: &Place, shape: Shape) -> Result<Command, Refusal> {
        self.0.command(place, shape)
    }

    fn read(&self, shape: Shape, printed: &Printed) -> Said {
        self.0.read(shape, printed)
    }
}
