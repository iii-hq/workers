//! The sign-in machine and the accounts over the stand-in CLI of
//! `examples/demo-owner/acme.sh`, in a real terminal.
#![cfg(all(unix, feature = "owner"))]

#[path = "../examples/demo-owner/acme.rs"]
mod acme;

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use acme::Acme;
use iii_harness_accounts::wire::{
    AccountState, AddRequest, ChangeKind, CredentialRequest, FamilyState, InputAs, ListRequest,
    OwnerEvent, Refusal, RemoveRequest, Retry, RetryHint, SetDefaultRequest, Shape, SignIn,
    SignInCancelRequest, SignInInputRequest, SignInStartRequest, SignInState, SignInStatusRequest,
    SwitchState, UpdateRequest, UsageReadRequest,
};
use iii_harness_accounts::{
    Accounts, Clocks, Command, DEFAULT, Harness, Identity, Page, Place, Printed, Said, Spec,
    catalog,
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
        ..Clocks::default()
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

fn removal(account: &str) -> RemoveRequest {
    RemoveRequest {
        harness: "acme".into(),
        account: account.into(),
        delete_files: Some(true),
    }
}

fn to_default(account: &str) -> SetDefaultRequest {
    SetDefaultRequest {
        harness: "acme".into(),
        account: account.into(),
    }
}

fn named(name: &str) -> AddRequest {
    AddRequest {
        harness: "acme".into(),
        name: Some(name.into()),
        color: None,
    }
}

async fn ids<H: Harness>(accounts: &Accounts<H>) -> Vec<String> {
    let list = accounts.list(ListRequest::default()).await.unwrap();
    let accounts = &list.harnesses[0].accounts;
    accounts.iter().map(|account| account.id.clone()).collect()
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
        ids(&self.accounts).await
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

/// Whether it runs: a dead one that nobody reaped yet doesn't.
fn alive(pid: i32) -> bool {
    let state = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8(state.stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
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
        assert!(!refusal.message.contains(wrong), "{}", refusal.message);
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
    use std::os::unix::fs::PermissionsExt;
    // Openers that would tell, first on the PATH the adapter gives.
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("bin");
    std::fs::create_dir(&real).unwrap();
    let opened = root.path().join("opened");
    let tells = format!("#!/bin/sh\necho \"$0\" >>'{}'\n", opened.display());
    for name in ["xdg-open", "open", "browser"] {
        std::fs::write(real.join(name), &tells).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(real.join(name), mode).unwrap();
    }
    let path = format!("{}:/usr/bin:/bin", real.display());
    let browser = real.join("browser").display().to_string();
    let odd = Odd {
        env: vec![("PATH", Some(path)), ("BROWSER", Some(browser))],
        ..Odd::from(acme_in(root.path()))
    };
    *odd.acme.play.lock().unwrap() = "opens".into();
    let accounts = Accounts::with_clocks(odd, clocks());
    let sign_in = ok(accounts.start(on(DEFAULT, Shape::PasteCode)).await);
    assert_eq!(sign_in.url.as_deref(), Some(PAGE));
    let used = std::fs::read_to_string(root.path().join("own/openers")).unwrap();
    let used: Vec<&Path> = used.lines().map(Path::new).collect();
    assert_eq!(used.len(), 3);
    for opener in &used {
        assert_eq!(opener.parent(), used[0].parent());
        assert!(!opener.starts_with(root.path()), "{opener:?}");
    }
    assert!(!opened.exists(), "a real opener ran");
    accounts.shutdown().await;
}

#[tokio::test]
async fn what_the_adapter_sets_or_leaves_out_reaches_the_cli() {
    let root = tempfile::tempdir().unwrap();
    let odd = Odd {
        env: vec![("ACME_MODE", Some("demo".into())), ("HOME", None)],
        ..Odd::from(acme_in(root.path()))
    };
    *odd.acme.play.lock().unwrap() = "env".into();
    let accounts = Accounts::with_clocks(odd, clocks());
    let own = root.path().join("own");
    std::fs::create_dir(&own).unwrap();
    let auth = r#"{"email":"ana@studio.example"}"#;
    std::fs::write(own.join("auth.json"), auth).unwrap();
    let sign_in = ok(accounts.start(on(DEFAULT, Shape::DeviceCode)).await);
    // Who it was signed in as goes to the CLI, for its page.
    assert_eq!(sign_in.email.as_deref(), Some("ana@studio.example"));
    let env = std::fs::read_to_string(own.join("env")).unwrap();
    let env: Vec<&str> = env.lines().collect();
    assert!(env.contains(&"ACME_EMAIL=ana@studio.example"));
    assert!(env.contains(&"ACME_MODE=demo"));
    assert!(!env.iter().any(|line| line.starts_with("HOME=")));
    assert!(!env.iter().any(|line| line.starts_with("CARGO_")));
    // Where the keyring lives, a browser can be opened too.
    let bus = |env: &[&str]| {
        env.iter()
            .any(|line| line.starts_with("DBUS_SESSION_BUS_ADDRESS="))
    };
    assert!(!bus(&env));
    accounts.shutdown().await;

    let odd = Odd {
        keyring: true,
        ..Odd::from(acme_in(root.path()))
    };
    *odd.acme.play.lock().unwrap() = "env".into();
    let accounts = Accounts::with_clocks(odd, clocks());
    ok(accounts.start(on(DEFAULT, Shape::DeviceCode)).await);
    let env = std::fs::read_to_string(own.join("env")).unwrap();
    let env: Vec<&str> = env.lines().collect();
    assert_eq!(
        bus(&env),
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
    );
    accounts.shutdown().await;
}

#[tokio::test]
async fn a_cli_that_never_stops_printing_is_read_now_and_then() {
    let root = tempfile::tempdir().unwrap();
    let odd = Odd::from(acme_in(root.path()));
    *odd.acme.play.lock().unwrap() = "chatty".into();
    let accounts = Accounts::with_clocks(odd, clocks());
    let began = Instant::now();
    let sign_in = ok(accounts.start(on(DEFAULT, Shape::DeviceCode)).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let read = accounts.harness().read.load(Ordering::SeqCst) as u128;
    let most = began.elapsed().as_millis() / 300 + 2;
    assert!((2..=most).contains(&read), "{read} times, at most {most}");
    assert_eq!(sign_in.user_code.as_deref(), Some("WXYZ-1234"));
    accounts.shutdown().await;
}

#[tokio::test]
async fn an_address_that_is_no_web_page_is_never_shown() {
    let root = tempfile::tempdir().unwrap();
    for page in ["file:///etc/passwd", "https://acme.example@evil.example/"] {
        let odd = Odd {
            page: Some(page),
            ..Odd::from(acme_in(root.path()))
        };
        let accounts = Accounts::with_clocks(odd, clocks());
        let refusal = refused(accounts.start(on(DEFAULT, Shape::DeviceCode)).await);
        assert_eq!(refusal.code, "failed");
        assert_eq!(
            refusal.message,
            "Acme gave an address that isn't a web page's."
        );
    }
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
    // The same client goes on with it: no page was shown, so nothing to answer.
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
    let short = Odd {
        expires: Some(Duration::from_millis(500)),
        ..Odd::from(acme_in(root.path()))
    };
    let accounts = Accounts::with_clocks(short, clocks());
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
    // It is that sign-in's: neither another shape's nor another account's.
    for other in [
        request(Shape::PasteCode),
        SignInStartRequest {
            account: Some(DEFAULT.into()),
            ..request(Shape::DeviceCode)
        },
    ] {
        let refusal = refused(demo.accounts.start(other).await);
        assert_eq!(refusal.code, "invalid_input");
    }
    // The answer of a start that came late, or twice, after it is done.
    demo.approve("account-2");
    assert_eq!(demo.ended(&first).await.state, SignInState::Done);
    let late = demo.start(request(Shape::DeviceCode)).await;
    assert_eq!(
        (late.login_id, late.state),
        (first.login_id, SignInState::Done)
    );
    assert_eq!(demo.ids().await, [DEFAULT, "account-2"]);

    // One that was cancelled isn't started again by its own retry either.
    let again = SignInStartRequest {
        client_ref: Some("window-2".into()),
        ..request(Shape::DeviceCode)
    };
    let third = demo.start(again.clone()).await;
    assert_eq!(demo.cancel(&third).await, SignInState::Cancelled);
    assert_eq!(refused(demo.accounts.start(again).await).code, "gone");
    assert_eq!(demo.ids().await, [DEFAULT, "account-2"]);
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
    // However slow this computer is, one of these is long enough to try again.
    for linger in [1, 4, 16, 64].map(Duration::from_secs) {
        let demo = demo_with(Clocks { linger, ..clocks() }, "");
        let first = demo.start(request(Shape::PasteCode)).await;
        refused(demo.accounts.input(value(&first, "used-code")).await);
        // Try again on the same account; the first one's end doesn't take it.
        let second = match demo.accounts.start(on("account-2", Shape::PasteCode)).await {
            Ok(second) => second,
            Err(late) if late.code == "unknown_account" => continue,
            Err(refusal) => panic!("{refusal}"),
        };
        assert!(second.new);
        demo.forgotten(&first).await;
        assert_eq!(demo.ids().await, [DEFAULT, "account-2"]);
        refused(demo.accounts.input(value(&second, "used-code")).await);
        demo.forgotten(&second).await;
        assert_eq!(demo.ids().await, [DEFAULT]);
        assert!(!demo.folder("account-2").exists());
        return;
    }
    panic!("never fast enough");
}

#[tokio::test]
async fn an_account_removed_while_its_failure_is_told_leaves_its_id_to_others() {
    let demo = demo();
    let folder = demo.folder("account-2");
    // Another engine takes the id, for an account, then for a sign-in.
    for signs_in in [false, true] {
        let other = accounts_in(demo.root.path(), clocks());
        let accounts = accounts_in(demo.root.path(), clocks());
        let failed = ok(accounts.start(request(Shape::PasteCode)).await);
        assert_eq!(failed.account, "account-2");
        refused(accounts.input(value(&failed, "used-code")).await);
        assert!(accounts.remove(removal("account-2")).await.unwrap().removed);
        assert!(!folder.exists());
        if signs_in {
            let theirs = ok(other.start(request(Shape::DeviceCode)).await);
            assert_eq!(theirs.account, "account-2");
        } else {
            assert_eq!(other.add(named("Account 2")).await.unwrap().id, "account-2");
        }
        std::fs::write(folder.join("theirs"), "").unwrap();
        // The failure is told no more: its account is long gone.
        accounts.shutdown().await;
        assert!(folder.join("theirs").exists());
        assert_eq!(ids(&other).await, [DEFAULT, "account-2"]);
        other.shutdown().await;
        assert_eq!(folder.exists(), !signs_in);
        let _ = other.remove(removal("account-2")).await;
    }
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
    // Not a moment later: the answer waits for them.
    assert!(!running.iter().any(|pid| alive(*pid)), "{running:?}");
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

/// Not a test: what [`a_cli_that_outlives_its_worker_is_ended_first`] runs in
/// a process of its own, to kill it.
#[test]
#[ignore = "a worker for another test"]
fn a_worker_to_kill() {
    let Some(root) = std::env::var_os("ACME_TEST_ROOT") else {
        return;
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let accounts = accounts_in(Path::new(&root), clocks());
        *accounts.harness().play.lock().unwrap() = "stubborn".into();
        ok(accounts.start(on(DEFAULT, Shape::DeviceCode)).await);
        ok(accounts.start(request(Shape::DeviceCode)).await);
        std::fs::write(Path::new(&root).join("started"), "").unwrap();
        std::future::pending::<()>().await;
    });
}

#[tokio::test]
async fn a_cli_that_outlives_its_worker_is_ended_first() {
    let root = tempfile::tempdir().unwrap();
    let mut worker = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "a_worker_to_kill"])
        .env("ACME_TEST_ROOT", root.path())
        .stdout(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while !root.path().join("started").exists() {
        assert!(Instant::now() < until, "the worker started nothing");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let folder = root.path().join("accounts/account-2");
    let mut running = pids(&folder).await;
    running.extend(pids(&root.path().join("own")).await);
    worker.kill().unwrap();
    worker.wait().unwrap();
    // It ignores its terminal going, too.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(running.iter().all(|pid| alive(*pid)), "{running:?}");

    let accounts = accounts_in(root.path(), clocks());
    assert_eq!(ids(&accounts).await, [DEFAULT]);
    assert!(!running.iter().any(|pid| alive(*pid)), "{running:?}");
    assert!(!folder.exists());
}

// ── what nobody can tell ──

#[tokio::test]
async fn a_sign_in_that_cannot_be_read_is_never_deleted() {
    // The CLI says it signed in, and wrote something this owner can't read.
    let demo = demo_with(clocks(), "unreadable");
    let sign_in = demo.start(request(Shape::DeviceCode)).await;
    demo.approve("account-2");
    let done = demo.ended(&sign_in).await;
    assert_eq!(done.state, SignInState::Done);
    assert!(done.result.unwrap().email.is_none());
    let problem = done.problem.unwrap();
    assert_eq!(
        (problem.code.as_str(), problem.retry),
        ("unreadable", RetryHint::None)
    );
    // Asked again it is an answer, not an error.
    assert_eq!(
        demo.start(request(Shape::DeviceCode)).await.state,
        SignInState::Done
    );
    demo.accounts.shutdown().await;
    let auth = demo.folder("account-2").join("auth.json");
    assert!(auth.exists());
    let after = accounts_in(demo.root.path(), clocks());
    assert_eq!(ids(&after).await, [DEFAULT, "account-2"]);
    // It isn't told to be signed out, and it can be the default.
    let list = after.list(ListRequest::default()).await.unwrap();
    assert_eq!(list.harnesses[0].accounts[1].state, AccountState::Ok);
    assert!(after.set_default(to_default("account-2")).await.is_ok());
}

#[tokio::test]
async fn an_unfinished_sign_in_nobody_can_tell_stays_until_somebody_can() {
    let demo = demo_with(clocks(), "half");
    let sign_in = demo.start(request(Shape::DeviceCode)).await;
    // It can't confirm that it signed in.
    assert_eq!(demo.cancel(&sign_in).await, SignInState::Cancelled);
    let auth = demo.folder("account-2").join("auth.json");
    assert!(auth.exists());
    demo.accounts.shutdown().await;
    let looks = || async { ids(&accounts_in(demo.root.path(), clocks())).await };
    assert_eq!(looks().await, [DEFAULT, "account-2"]);
    assert!(auth.exists());
    // Certainly none.
    std::fs::remove_file(&auth).unwrap();
    assert_eq!(looks().await, [DEFAULT]);
    assert!(!demo.folder("account-2").exists());
}

#[tokio::test]
async fn an_adapter_that_hangs_holds_up_nobody_else() {
    let root = tempfile::tempdir().unwrap();
    let hanging = |answer| {
        let odd = Odd {
            hangs: Some("client"),
            ..Odd::from(acme_in(root.path()))
        };
        let quick = Clocks {
            answer,
            act: answer,
            ..clocks()
        };
        Accounts::with_clocks(odd, quick)
    };
    accounts_in(root.path(), clocks())
        .add(named("Client"))
        .await
        .unwrap();

    // As long as it hangs, everybody else goes on.
    let accounts = hanging(Duration::from_secs(600));
    let hung = {
        let accounts = accounts.clone();
        tokio::spawn(async move { accounts.start(on("client", Shape::DeviceCode)).await })
    };
    let sign_in = ok(accounts.start(on(DEFAULT, Shape::DeviceCode)).await);
    assert_eq!(sign_in.state, SignInState::Waiting);
    let team = accounts.start(SignInStartRequest {
        name: Some("Team".into()),
        ..request(Shape::DeviceCode)
    });
    assert_eq!(ok(team.await).account, "team");
    assert!(!hung.is_finished());
    hung.abort();
    assert!(hung.await.is_err());
    accounts.shutdown().await;

    // And it isn't waited for without end.
    let accounts = hanging(Duration::from_millis(100));
    let sign_in = ok(accounts.start(on("client", Shape::DeviceCode)).await);
    let folder = root.path().join("accounts/client");
    std::fs::write(folder.join("approved"), "").unwrap();
    let done = accounts
        .status(SignInStatusRequest {
            harness: "acme".into(),
            login_id: sign_in.login_id.clone(),
            version: Some(sign_in.version),
            wait_ms: Some(20_000),
        })
        .await;
    let done = ok(done);
    assert_eq!(done.state, SignInState::Done);
    assert_eq!(done.problem.unwrap().code, "unreadable");
    // Nor is anything deleted that may be in use.
    let refusal = accounts.remove(removal("client")).await.unwrap_err();
    assert_eq!(refusal.code, "in_use");
    assert!(folder.join("auth.json").exists());
    accounts.shutdown().await;
}

#[tokio::test]
async fn a_store_all_accounts_share_holds_one_account() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("own")).unwrap();
    let auth = root.path().join("own/auth.json");
    std::fs::write(&auth, r#"{"email":"ana@studio.example"}"#).unwrap();
    let shared = |one_store| {
        let odd = Odd {
            one_store,
            shared: true,
            ..Odd::from(acme_in(root.path()))
        };
        Accounts::with_clocks(odd, clocks())
    };
    // An adapter that says so has one.
    let accounts = shared(true);
    let family = &accounts.describe().families[0];
    assert!(!family.multi && !family.can.add);
    assert_eq!(
        accounts.add(named("Client")).await.unwrap_err().code,
        "not_supported"
    );
    // One that doesn't is caught before its CLI signs over the first one.
    let accounts = shared(false);
    let refusal = refused(accounts.start(request(Shape::DeviceCode)).await);
    assert_eq!(refusal.code, "not_supported");
    assert_eq!(ids(&accounts).await, [DEFAULT]);
    assert!(!root.path().join("accounts/account-2").exists());
    accounts.add(named("Client")).await.unwrap();
    let refusal = refused(accounts.start(on("client", Shape::DeviceCode)).await);
    assert_eq!(refusal.code, "not_supported");
    assert!(auth.exists());
}

#[tokio::test]
async fn a_cancelled_sign_in_is_done_only_when_the_account_is_another() {
    let demo = demo();
    demo.sign_in_on_disk(DEFAULT);
    let sign_in = demo.start(on(DEFAULT, Shape::DeviceCode)).await;
    assert_eq!(demo.cancel(&sign_in).await, SignInState::Cancelled);
    let sign_in = demo.start(on(DEFAULT, Shape::DeviceCode)).await;
    let auth = r#"{"email":"ana@studio.example"}"#;
    std::fs::write(demo.folder(DEFAULT).join("auth.json"), auth).unwrap();
    assert_eq!(demo.cancel(&sign_in).await, SignInState::Done);
}

#[tokio::test]
async fn the_clis_own_folder_is_never_among_the_accounts() {
    let root = tempfile::tempdir().unwrap();
    let odd = Acme {
        own: root.path().join("accounts/client"),
        ..acme_in(root.path())
    };
    std::fs::create_dir_all(&odd.own).unwrap();
    let accounts = Accounts::with_clocks(odd, clocks());
    let list = accounts.list(ListRequest::default()).await.unwrap();
    assert_eq!(list.harnesses[0].state, FamilyState::Unavailable);
    let message = accounts.add(named("Client")).await.unwrap_err().message;
    assert!(message.contains("own folder"), "{message}");
    assert!(refused(accounts.start(request(Shape::DeviceCode)).await).code == "failed");
    assert!(accounts.remove(removal("client")).await.is_err());
    assert!(root.path().join("accounts/client").is_dir());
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
    // The only account signed in can go too: nobody is in the built-in one.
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
    demo.sign_in_on_disk(DEFAULT);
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
    // Nor is it the default: it may still go.
    demo.sign_in_on_disk(&sign_in.account);
    let default = demo.accounts.set_default(to_default(&sign_in.account));
    assert_eq!(default.await.unwrap_err().code, "signing_in");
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

/// Acme, odd in one way.
struct Odd {
    acme: Acme,
    expires: Option<Duration>,
    /// Every folder reads the CLI's own.
    shared: bool,
    one_store: bool,
    /// The account nobody gets an answer about.
    hangs: Option<&'static str>,
    env: Vec<(&'static str, Option<String>)>,
    keyring: bool,
    /// The address it says its page has.
    page: Option<&'static str>,
    /// How often it was asked what the CLI said.
    read: AtomicUsize,
}

impl From<Acme> for Odd {
    fn from(acme: Acme) -> Self {
        Self {
            acme,
            expires: None,
            shared: false,
            one_store: false,
            hangs: None,
            env: Vec::new(),
            keyring: false,
            page: None,
            read: AtomicUsize::new(0),
        }
    }
}

impl Odd {
    async fn answer(&self, place: &Place) {
        if self.hangs == Some(place.account.as_str()) {
            std::future::pending::<()>().await;
        }
    }
}

impl Harness for Odd {
    fn spec(&self) -> Spec {
        let spec = self.acme.spec();
        Spec {
            expires: self.expires.unwrap_or(spec.expires),
            one_store: self.one_store,
            ..spec
        }
    }

    fn root(&self) -> Option<PathBuf> {
        self.acme.root()
    }

    fn builtin_folder(&self) -> Option<PathBuf> {
        self.acme.builtin_folder()
    }

    fn installed(&self) -> Result<(), String> {
        self.acme.installed()
    }

    async fn identity(&self, place: &Place) -> Identity {
        self.answer(place).await;
        let mut place = place.clone();
        if self.shared {
            place.folder = self.builtin_folder();
        }
        self.acme.identity(&place).await
    }

    fn command(
        &self,
        place: &Place,
        shape: Shape,
        email: Option<&str>,
    ) -> Result<Command, Refusal> {
        let mut command = self.acme.command(place, shape, email)?;
        command.keyring = self.keyring;
        Ok(self
            .env
            .iter()
            .fold(command, |command, (name, value)| match value {
                Some(value) => command.env(*name, value),
                None => command.unset(*name),
            }))
    }

    fn read(&self, shape: Shape, printed: &Printed) -> Said {
        self.read.fetch_add(1, Ordering::SeqCst);
        match (self.page, self.acme.read(shape, printed)) {
            (Some(page), Said::Page(_)) => Said::Page(Page {
                url: Some(page.into()),
                ..Page::default()
            }),
            (_, said) => said,
        }
    }

    async fn in_use(&self, place: &Place) -> Option<String> {
        self.answer(place).await;
        self.acme.in_use(place).await
    }
}
