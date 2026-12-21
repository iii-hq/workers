//! The sign-in machine and the accounts over the stand-in CLI of
//! `examples/demo-owner/acme.sh`, in a real terminal.
#![cfg(all(unix, feature = "owner"))]

#[path = "../examples/demo-owner/acme.rs"]
mod acme;

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use acme::Acme;
use iii_harness_accounts::wire::{
    AccountState, AccountUsage, AddRequest, ChangeKind, CredentialRequest, CredentialResponse,
    FamilyState, InputAs, ListRequest, OwnerEvent, Refusal, RemoveRequest, Retry, RetryHint,
    SetDefaultRequest, Shape, SignIn, SignInCancelRequest, SignInInputRequest, SignInStartRequest,
    SignInState, SignInStatusRequest, SwitchState, UpdateRequest, UsageReadRequest,
};
use iii_harness_accounts::{
    Accounts, Clocks, Command, DEFAULT, Harness, Held, Identity, Page, Place, Printed, Said, Spec,
    catalog,
};
use tempfile::TempDir;
use tokio::sync::Notify;

const PAGE: &str = "https://accounts.acme.example/oauth/authorize?client_id=acme-cli&response_type=code&scope=profile%20usage&code_challenge=Zm9vYmFyYmF6&state=7hQk2mTn9wXy";

/// How long anything may take that should happen: a loaded computer is slow.
const SOON: Duration = Duration::from_secs(60);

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
        page: SOON,
        check: SOON,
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

/// The accounts, once they are these: what an earlier worker left is looked
/// after while the first list is already answered.
async fn become_these<H: Harness>(accounts: &Accounts<H>, expected: &[&str]) {
    let until = Instant::now() + SOON;
    loop {
        let now = ids(accounts).await;
        if now == expected {
            return;
        }
        assert!(Instant::now() < until, "{now:?}, not {expected:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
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
        let until = Instant::now() + SOON;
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
#[cfg(target_os = "linux")]
fn alive(pid: i32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    // After its name, which may hold anything.
    stat.rsplit_once(") ")
        .is_some_and(|(_, state)| !state.starts_with(['Z', 'X']))
}

#[cfg(not(target_os = "linux"))]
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
    let until = Instant::now() + SOON;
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
    let read = || accounts.harness().read.load(Ordering::SeqCst) as u128;
    while read() < 4 {
        assert!(began.elapsed() < SOON, "it is read no more");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let read = read();
    let most = began.elapsed().as_millis() / 300 + 2;
    assert!(read <= most, "{read} times, at most {most}");
    assert_eq!(sign_in.user_code.as_deref(), Some("WXYZ-1234"));
    accounts.shutdown().await;
}

#[tokio::test]
async fn a_link_that_may_go_on_is_not_waited_for_without_end() {
    let demo = demo_with(clocks(), "dots");
    let sign_in = demo.start(on(DEFAULT, Shape::PasteCode)).await;
    assert_eq!(sign_in.url.as_deref(), Some(PAGE));
    demo.accounts.shutdown().await;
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
    // However slow this computer is, in one of these it says something.
    for page in [1, 10, 50].map(Duration::from_secs) {
        let demo = demo_with(Clocks { page, ..clocks() }, "no-page");
        let refusal = refused(demo.accounts.start(request(Shape::DeviceCode)).await);
        assert_eq!(refusal.code, "failed");
        assert_eq!(demo.ids().await, [DEFAULT]);
        assert!(!demo.folder("account-2").exists());
        if refusal.message == "Acme showed no page to sign in on: Connecting to Acme..." {
            return;
        }
        let seconds = page.as_secs();
        assert_eq!(
            refusal.message,
            format!("Acme showed no page to sign in on for {seconds} seconds.")
        );
    }
    panic!("it never said anything");
}

#[tokio::test]
async fn a_failed_start_whose_account_stays_goes_on_with_it() {
    let demo = demo_with(clocks(), "half-dies");
    let request = SignInStartRequest {
        name: Some("Studio".into()),
        ..request(Shape::DeviceCode)
    };
    // Nobody can tell what is in its folder: it stays.
    let refusal = refused(demo.accounts.start(request.clone()).await);
    assert_eq!(refusal.code, "failed");
    assert_eq!(demo.ids().await, [DEFAULT, "studio"]);
    // Tried again, by this worker and by the next one, it is the same account.
    let next = accounts_in(demo.root.path(), clocks());
    let refusal = refused(demo.accounts.start(request.clone()).await);
    assert_eq!(refusal.code, "failed");
    let sign_in = ok(next.start(request).await);
    assert_eq!((sign_in.account.as_str(), sign_in.new), ("studio", true));
    assert_eq!(ids(&next).await, [DEFAULT, "studio"]);
    next.shutdown().await;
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
    let sign_in = match accounts.start(request(Shape::DeviceCode)).await {
        Ok(sign_in) => sign_in,
        // Before a slow computer answered.
        Err(refusal) => {
            assert_eq!(refusal.code, "expired");
            return;
        }
    };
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
    // However slow this computer is, one of these is long enough to try again,
    // and all are over within SOON.
    for linger in [1, 5, 25].map(Duration::from_secs) {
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

/// Another process that changes the accounts, as long as this is kept.
fn accounts_taken(root: &Path) -> std::fs::File {
    let lock = std::fs::File::open(root.join("accounts/accounts.lock")).unwrap();
    lock.lock().unwrap();
    lock
}

/// Whether the account is still only made for a sign-in.
fn provisional(root: &Path, account: &str) -> bool {
    let made = std::fs::read(root.join("accounts/provisional.json")).unwrap();
    let made: serde_json::Value = serde_json::from_slice(&made).unwrap();
    made["accounts"].get(account).is_some()
}

#[tokio::test]
async fn a_sign_in_is_done_once_its_account_is_written_down() {
    let clocks = Clocks {
        answer: SOON,
        ..clocks()
    };
    let demo = demo_with(clocks, "");
    let sign_in = demo
        .start(SignInStartRequest {
            make_default: Some(true),
            ..request(Shape::DeviceCode)
        })
        .await;
    // For longer than one try waits.
    let taken = accounts_taken(demo.root.path());
    demo.approve("account-2");
    let (done, ()) = tokio::join!(demo.ended(&sign_in), async {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        drop(taken);
    });
    assert_eq!(done.state, SignInState::Done);
    assert!(done.result.unwrap().default);
    assert!(!provisional(demo.root.path(), "account-2"));
}

#[tokio::test]
async fn an_account_a_sign_in_is_done_on_stays_whatever_it_holds() {
    let clocks = Clocks {
        answer: Duration::from_secs(1),
        linger: Duration::from_secs(5),
        ..clocks()
    };
    let demo = demo_with(clocks, "");
    let sign_in = demo
        .start(SignInStartRequest {
            make_default: Some(true),
            ..request(Shape::DeviceCode)
        })
        .await;
    let taken = accounts_taken(demo.root.path());
    demo.approve("account-2");
    let done = demo.ended(&sign_in).await;
    assert_eq!(done.state, SignInState::Done);
    // It says how it is, not what was asked.
    assert!(!done.result.unwrap().default);
    assert!(provisional(demo.root.path(), "account-2"));
    // Signed out in a terminal: an account made for a sign-in that isn't done
    // would go now.
    std::fs::remove_file(demo.folder("account-2").join("auth.json")).unwrap();
    drop(taken);
    demo.forgotten(&sign_in).await;
    assert!(!provisional(demo.root.path(), "account-2"));
    let after = accounts_in(demo.root.path(), clocks);
    assert_eq!(ids(&after).await, [DEFAULT, "account-2"]);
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

#[tokio::test]
async fn a_start_nobody_waits_for_any_more_is_over_before_the_worker_is() {
    let root = tempfile::tempdir().unwrap();
    let (began, begins) = std::sync::mpsc::channel();
    let (goes_on, waits) = std::sync::mpsc::channel();
    let odd = Odd {
        held_up: Mutex::new(Some((began, waits))),
        ..Odd::from(acme_in(root.path()))
    };
    let clocks = Clocks {
        answer: SOON,
        ..clocks()
    };
    let accounts = Accounts::with_clocks(odd, clocks);
    let start = {
        let accounts = accounts.clone();
        tokio::spawn(async move { accounts.start(request(Shape::DeviceCode)).await })
    };
    let began = tokio::task::spawn_blocking(move || begins.recv_timeout(SOON));
    began.await.unwrap().unwrap();
    start.abort();
    assert!(start.await.is_err());
    let stops = {
        let accounts = accounts.clone();
        tokio::spawn(async move { accounts.shutdown().await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!stops.is_finished(), "a CLI could start after this");
    goes_on.send(()).unwrap();
    stops.await.unwrap();
    // It started nothing, and what it made is gone.
    assert!(!root.path().join("accounts/account-2").exists());
    assert_eq!(ids(&accounts).await, [DEFAULT]);
}

#[tokio::test]
async fn a_cli_that_cannot_be_written_down_does_not_run() {
    let demo = demo_with(clocks(), "stubborn");
    demo.accounts.add(named("Client")).await.unwrap();
    let blocked = demo.root.path().join("accounts/client.running.part");
    std::fs::create_dir(&blocked).unwrap();
    let start = || demo.accounts.start(on("client", Shape::DeviceCode));
    let refusal = refused(start().await);
    assert_eq!(refusal.code, "failed");
    assert!(refusal.message.contains("client.running"), "{refusal}");
    assert!(!demo.folder("client").join("pids").exists());
    std::fs::remove_dir(&blocked).unwrap();
    assert_eq!(ok(start().await).state, SignInState::Waiting);
    demo.accounts.shutdown().await;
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
            let auth = r#"{"email":"bia@studio.example"}"#;
            std::fs::write(folders.join("finished/auth.json"), auth).unwrap();
            let mut running = pids(&folders.join("lost")).await;
            running.extend(pids(&folders.join("finished")).await);
            running
        })
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        all_gone(&running).await;
        let accounts = accounts_in(root.path(), clocks());
        become_these(&accounts, &[DEFAULT, "finished"]).await;
        assert!(!root.path().join("accounts/lost").exists());
        let list = accounts.list(ListRequest::default()).await.unwrap();
        assert!(list.harnesses[0].sign_ins.is_empty());
    });
}

/// Not a test: what [`killed_worker`] runs in a process of its own.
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

/// A worker killed while it signs the built-in and a new account in: the pids
/// of the CLI and its helper of each, all of which outlive it.
async fn killed_worker(root: &Path) -> [Vec<i32>; 2] {
    let mut worker = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "a_worker_to_kill"])
        .env("ACME_TEST_ROOT", root)
        .stdout(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let until = Instant::now() + SOON;
    while !root.join("started").exists() {
        assert!(Instant::now() < until, "the worker started nothing");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let running = [
        pids(&root.join("own")).await,
        pids(&root.join("accounts/account-2")).await,
    ];
    worker.kill().unwrap();
    worker.wait().unwrap();
    // They ignore their terminal going, too.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut all = running.iter().flatten();
    assert!(all.all(|pid| alive(*pid)), "{running:?}");
    running
}

fn kill(pid: i32) {
    // SAFETY: no pointer; a process this test started, still there.
    unsafe { libc::kill(pid, libc::SIGKILL) };
}

#[tokio::test]
async fn what_a_cli_leaves_when_it_is_done_goes_too() {
    let demo = demo_with(clocks(), "stubborn");
    let sign_in = demo.start(request(Shape::DeviceCode)).await;
    let left = pids(&demo.folder(&sign_in.account)).await;
    demo.approve(&sign_in.account);
    assert_eq!(demo.ended(&sign_in).await.state, SignInState::Done);
    all_gone(&left).await;
    // Nothing keeps the account busy.
    demo.accounts
        .remove(removal(&sign_in.account))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_cli_that_outlives_its_worker_is_ended_first() {
    let root = tempfile::tempdir().unwrap();
    let running = killed_worker(root.path()).await.concat();
    let accounts = accounts_in(root.path(), clocks());
    become_these(&accounts, &[DEFAULT]).await;
    all_gone(&running).await;
    assert!(!root.path().join("accounts/account-2").exists());
}

/// [`killed_worker`], after which the CLI of the new account went and its
/// helper stayed: nobody can prove any more whose that one is. `None` where
/// that can't be had.
async fn left_a_helper(root: &Path) -> Option<[Vec<i32>; 2]> {
    let [own, new] = killed_worker(root).await;
    kill(new[0]);
    // As long as nobody reaped the CLI its number is still its own.
    let until = Instant::now() + Duration::from_secs(10);
    // SAFETY: no pointer, and signal 0 sends nothing.
    while unsafe { libc::kill(new[0], 0) } == 0 {
        if Instant::now() > until {
            eprintln!("skipped: nothing here reaps the processes whose parent is gone");
            own.iter().chain(&new[1..]).for_each(|pid| kill(*pid));
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Some([own, new])
}

#[tokio::test]
async fn what_a_gone_cli_left_running_keeps_its_account() {
    let root = tempfile::tempdir().unwrap();
    let Some([own, new]) = left_a_helper(root.path()).await else {
        return;
    };
    let accounts = accounts_in(root.path(), clocks());
    // The other account's CLI is ended meanwhile: everything was looked at.
    ids(&accounts).await;
    all_gone(&own).await;
    accounts.shutdown().await;
    let accounts = accounts_in(root.path(), clocks());
    assert_eq!(ids(&accounts).await, [DEFAULT, "account-2"]);
    assert!(alive(new[1]), "whose it is nobody can prove");
    // It saves a sign-in after all. Until it goes nothing else is to write
    // there, and nobody is to run on what it may still change.
    let auth = root.path().join("accounts/account-2/auth.json");
    std::fs::write(&auth, r#"{"email":"ana@studio.example"}"#).unwrap();
    let refusal = refused(accounts.start(on("account-2", Shape::DeviceCode)).await);
    assert_eq!(refusal.code, "busy", "{refusal}");
    let refusal = accounts.set_default(to_default("account-2")).await;
    assert_eq!(refusal.unwrap_err().code, "busy");
    assert!(accounts.set_default(to_default(DEFAULT)).await.is_ok());

    kill(new[1]);
    all_gone(&new).await;
    accounts.shutdown().await;
    let accounts = accounts_in(root.path(), clocks());
    let list = accounts.list(ListRequest::default()).await.unwrap();
    let account = &list.harnesses[0].accounts[1];
    assert_eq!(account.email.as_deref(), Some("ana@studio.example"));
    assert!(auth.exists());
    // A process that is on its way out may count as one that runs a moment.
    let began = Instant::now();
    while let Err(refusal) = accounts.set_default(to_default("account-2")).await {
        assert!(
            refusal.code == "busy" && began.elapsed() < SOON,
            "{refusal}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let sign_in = ok(accounts.start(on("account-2", Shape::DeviceCode)).await);
    assert_eq!(sign_in.state, SignInState::Waiting);
    accounts.shutdown().await;
}

#[tokio::test]
async fn what_a_gone_cli_left_running_holds_back_the_folder_alone() {
    let root = tempfile::tempdir().unwrap();
    let Some([_, new]) = left_a_helper(root.path()).await else {
        return;
    };
    let folder = root.path().join("accounts/account-2");
    let accounts = accounts_in(root.path(), clocks());
    // What the adapter knows of still refuses it.
    std::fs::write(folder.join("busy"), "").unwrap();
    let refusal = accounts.remove(removal("account-2")).await.unwrap_err();
    assert_eq!(refusal.code, "in_use");
    std::fs::remove_file(folder.join("busy")).unwrap();
    let refusal = accounts.remove(removal("account-2")).await.unwrap_err();
    assert_eq!(refusal.code, "failed");
    let message = &refusal.message;
    assert!(
        message.contains("off the list") && message.contains("still run"),
        "{message}"
    );
    assert_eq!(ids(&accounts).await, [DEFAULT]);
    let namesake = accounts.add(named("Account 2")).await.unwrap();
    assert_eq!(namesake.id, "account-2-2");
    // The next worker leaves it alone too, whatever the helper writes.
    let auth = folder.join("auth.json");
    std::fs::write(&auth, r#"{"email":"ana@studio.example"}"#).unwrap();
    let looks = || async { ids(&accounts_in(root.path(), clocks())).await };
    assert_eq!(looks().await, [DEFAULT, "account-2-2"]);
    assert!(auth.exists() && alive(new[1]));

    kill(new[1]);
    let until = Instant::now() + SOON;
    while folder.exists() {
        assert!(Instant::now() < until, "it is still there");
        assert_eq!(looks().await, [DEFAULT, "account-2-2"]);
    }
}

#[tokio::test]
async fn an_account_off_the_list_is_never_kept() {
    let root = tempfile::tempdir().unwrap();
    // One that was to go: its folder could not be deleted whole, and holds a
    // sign-in all the same.
    let folder = root.path().join("accounts/studio");
    std::fs::create_dir_all(&folder).unwrap();
    let auth = r#"{"email":"ana@studio.example"}"#;
    std::fs::write(folder.join("auth.json"), auth).unwrap();
    let made = root.path().join("accounts/provisional.json");
    std::fs::write(&made, r#"{"accounts":{"studio":{"token":"demo"}}}"#).unwrap();
    let until = Instant::now() + SOON;
    while folder.exists() {
        assert!(Instant::now() < until, "it is still there");
        let accounts = accounts_in(root.path(), clocks());
        assert_eq!(ids(&accounts).await, [DEFAULT]);
    }
    let accounts = accounts_in(root.path(), clocks());
    let studio = accounts.add(named("Studio")).await.unwrap();
    assert_eq!(studio.id, "studio");
}

// ── what nobody can tell ──

#[tokio::test]
async fn a_sign_in_that_cannot_be_read_is_never_deleted() {
    // The CLI says it signed in, and wrote something this owner can't read.
    let demo = demo_with(clocks(), "unreadable");
    let sign_in = demo
        .start(SignInStartRequest {
            make_default: Some(true),
            ..request(Shape::DeviceCode)
        })
        .await;
    demo.approve("account-2");
    let done = demo.ended(&sign_in).await;
    assert_eq!(done.state, SignInState::Done);
    // Nor made the default on its CLI's word alone.
    let result = done.result.unwrap();
    assert!(result.email.is_none() && !result.default);
    assert!(demo.accounts.place(None).await.unwrap().builtin);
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
    become_these(&accounts_in(demo.root.path(), clocks()), &[DEFAULT]).await;
    assert!(!demo.folder("account-2").exists());
}

#[tokio::test]
async fn an_adapter_that_hangs_holds_up_nobody_else() {
    // One account each: the start that hangs keeps its own.
    let roots = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let hanging = async |root: &TempDir, answer| {
        accounts_in(root.path(), clocks())
            .add(named("Client"))
            .await
            .unwrap();
        let odd = Odd {
            hangs: Some("client"),
            ..Odd::from(acme_in(root.path()))
        };
        Accounts::with_clocks(odd, Clocks { answer, ..clocks() })
    };

    // As long as it hangs, everybody else goes on.
    let accounts = hanging(&roots[0], Duration::from_secs(600)).await;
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
    let team = ok(team.await);
    assert_eq!(team.account, "team");
    assert!(!hung.is_finished());
    for sign_in in [sign_in, team] {
        let cancel = SignInCancelRequest {
            harness: "acme".into(),
            login_id: sign_in.login_id,
        };
        accounts.cancel(cancel).await.unwrap();
    }

    // And it isn't waited for without end.
    let accounts = hanging(&roots[1], Duration::from_millis(500)).await;
    let until = Instant::now() + SOON;
    let sign_in = loop {
        match accounts.start(on("client", Shape::DeviceCode)).await {
            Ok(sign_in) => break sign_in,
            // The time is everybody's: a slow computer needs more of it.
            Err(slow) => assert!(slow.code == "busy" && Instant::now() < until, "{slow}"),
        }
    };
    let folder = roots[1].path().join("accounts/client");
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
    let shared = |one_store, prepares| {
        let odd = Odd {
            one_store,
            shared: true,
            prepares,
            ..Odd::from(acme_in(root.path()))
        };
        Accounts::with_clocks(odd, clocks())
    };
    // An adapter that says so has one.
    let accounts = shared(true, false);
    let family = &accounts.describe().families[0];
    assert!(!family.multi && !family.can.add);
    assert_eq!(
        accounts.add(named("Client")).await.unwrap_err().code,
        "not_supported"
    );
    // One that doesn't is caught before its CLI signs over the first one.
    // Also when it puts something in the account's folder first.
    for prepares in [false, true] {
        let accounts = shared(false, prepares);
        let refusal = refused(accounts.start(request(Shape::DeviceCode)).await);
        assert_eq!(refusal.code, "not_supported");
        assert_eq!(ids(&accounts).await, [DEFAULT]);
        assert!(!root.path().join("accounts/account-2").exists());
    }
    // And when the first one's comes between two tries of the second.
    let accounts = shared(false, true);
    let kept = std::fs::read(&auth).unwrap();
    std::fs::remove_file(&auth).unwrap();
    let failed = ok(accounts.start(request(Shape::PasteCode)).await);
    refused(accounts.input(value(&failed, "used-code")).await);
    std::fs::write(&auth, &kept).unwrap();
    let refusal = refused(accounts.start(on("account-2", Shape::PasteCode)).await);
    assert_eq!(refusal.code, "not_supported");
    assert_eq!(std::fs::read(&auth).unwrap(), kept);
    accounts.remove(removal("account-2")).await.unwrap();

    let accounts = shared(false, false);
    accounts.add(named("Client")).await.unwrap();
    let refusal = refused(accounts.start(on("client", Shape::DeviceCode)).await);
    assert_eq!(refusal.code, "not_supported");
    assert!(auth.exists());
}

#[tokio::test]
async fn whose_a_sign_in_is_must_be_told_before_another_goes_over_it() {
    let demo = demo();
    let failed = SignInStartRequest {
        name: Some("Studio".into()),
        ..request(Shape::PasteCode)
    };
    let failed = demo.start(failed).await;
    refused(demo.accounts.input(value(&failed, "used-code")).await);
    let write = |account: &str, auth: &str| {
        std::fs::create_dir_all(demo.folder(account)).unwrap();
        std::fs::write(demo.folder(account).join("auth.json"), auth).unwrap();
    };
    // It has a sign-in since. The built-in one's, on a CLI that has only one?
    write("studio", r#"{"email":"ana@studio.example"}"#);
    write(DEFAULT, "acme2:");
    let again = || demo.accounts.start(on("studio", Shape::DeviceCode));
    let refusal = refused(again().await);
    assert_eq!(refusal.code, "busy", "{refusal}");
    write(DEFAULT, r#"{"email":"ana@studio.example"}"#);
    assert_eq!(refused(again().await).code, "not_supported");
    // Two that are refused and name nobody are not the same one.
    write("studio", r#"{"refused":true}"#);
    write(DEFAULT, r#"{"refused":true}"#);
    assert_eq!(ok(again().await).state, SignInState::Waiting);
    demo.accounts.shutdown().await;
}

#[tokio::test]
async fn an_account_signs_in_again_also_as_the_built_in_ones_person() {
    let demo = demo();
    demo.accounts.add(named("Client")).await.unwrap();
    demo.sign_in_on_disk(DEFAULT);
    demo.sign_in_on_disk("client");
    let sign_in = demo.start(on("client", Shape::DeviceCode)).await;
    demo.approve("client");
    assert_eq!(demo.ended(&sign_in).await.state, SignInState::Done);
}

#[tokio::test]
async fn what_the_adapter_does_is_never_cut_short() {
    let root = tempfile::tempdir().unwrap();
    let auth = root.path().join("own/auth.json");
    std::fs::create_dir(root.path().join("own")).unwrap();
    std::fs::write(&auth, r#"{"email":"ana@studio.example"}"#).unwrap();
    let slow = |act, give_up| {
        let (began, goes_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let acme = Acme {
            accounts: None,
            ..acme_in(root.path())
        };
        let odd = Odd {
            slow: Some((began.clone(), goes_on.clone())),
            ..Odd::from(acme)
        };
        let clocks = Clocks {
            act,
            give_up,
            ..clocks()
        };
        let accounts = Accounts::with_clocks(odd, clocks);
        (accounts, began, goes_on)
    };
    let soon = |notified: Arc<Notify>| async move {
        let notified = tokio::time::timeout(SOON, notified.notified()).await;
        assert!(notified.is_ok(), "it never came to that");
    };
    let token = || CredentialRequest {
        account: DEFAULT.into(),
    };

    // Whoever asked for a token went away, and the worker stops: the one that
    // was renewed is kept all the same.
    let (accounts, began, goes_on) = slow(SOON, SOON);
    let asks = {
        let accounts = accounts.clone();
        tokio::spawn(async move { accounts.credential(token()).await.is_ok() })
    };
    soon(began).await;
    asks.abort();
    assert!(asks.await.is_err());
    tokio::join!(accounts.shutdown(), async { goes_on.notify_one() });
    assert_eq!(accounts.harness().acted.load(Ordering::SeqCst), 1);

    // One that takes too long is told to be, and ends.
    let (accounts, _, goes_on) = slow(Duration::from_millis(100), SOON);
    let list = || accounts.list(ListRequest::default());
    let email = |list: &iii_harness_accounts::wire::ListResponse| {
        list.harnesses[0].accounts[0].email.clone()
    };
    assert!(email(&list().await.unwrap()).is_some());
    let mut changes = accounts.changes();
    let sign_out = || {
        accounts.remove(RemoveRequest {
            delete_files: None,
            ..removal(DEFAULT)
        })
    };
    assert_eq!(sign_out().await.unwrap_err().code, "busy");
    // It is still at it a while later, and nobody was told yet.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(auth.exists() && changes.try_recv().is_err());
    goes_on.notify_one();
    let told = tokio::time::timeout(SOON, changes.recv()).await;
    assert_eq!(told.unwrap().unwrap().change, ChangeKind::Accounts);
    assert!(!auth.exists());
    let after = list().await.unwrap();
    assert!(email(&after).is_none());
    assert_eq!(after.harnesses[0].state, FamilyState::SignIn);
    assert!(!sign_out().await.unwrap().removed);

    // One that hangs lets the account go in the end, and does nothing later.
    let (accounts, began, goes_on) = slow(Duration::from_millis(100), Duration::from_millis(300));
    let refusal = accounts.credential(token()).await.err().unwrap();
    assert_eq!(refusal.code, "busy");
    soon(began.clone()).await;
    let (_, ()) = tokio::join!(accounts.credential(token()), async {
        soon(began).await;
        goes_on.notify_one();
    });
    accounts.shutdown().await;
    assert_eq!(accounts.harness().acted.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_adapter_hears_only_of_a_sign_in_that_is_done() {
    let root = tempfile::tempdir().unwrap();
    let odd = Odd {
        notes: true,
        ..Odd::from(acme_in(root.path()))
    };
    let accounts = Accounts::with_clocks(odd, clocks());
    let noted = || std::fs::read_to_string(root.path().join("own/noted")).unwrap_or_default();
    std::fs::create_dir(root.path().join("own")).unwrap();
    // It runs as nobody until the adapter writes down that somebody signed in.
    let status = |sign_in: &SignIn| {
        accounts.status(SignInStatusRequest {
            harness: "acme".into(),
            login_id: sign_in.login_id.clone(),
            version: Some(sign_in.version),
            wait_ms: Some(20_000),
        })
    };
    let sign_in = ok(accounts.start(on(DEFAULT, Shape::PasteCode)).await);
    let input = accounts.input(value(&sign_in, "used-code")).await;
    assert_eq!(refused(input).code, "rejected");
    assert_eq!(noted(), "", "one that failed is none");
    // Nor is one of which only the CLI says that it is done.
    let sign_in = ok(accounts.start(on(DEFAULT, Shape::PasteCode)).await);
    let input = accounts.input(value(&sign_in, "demo-code"));
    accounts.harness().loses.store(true, Ordering::SeqCst);
    assert_eq!(refused(input.await).code, "failed");
    assert_eq!(noted(), "");
    accounts.harness().loses.store(false, Ordering::SeqCst);
    let sign_in = ok(accounts.start(on(DEFAULT, Shape::DeviceCode)).await);
    std::fs::write(root.path().join("own/approved"), "").unwrap();
    let done = ok(status(&sign_in).await);
    assert_eq!(done.state, SignInState::Done);
    let email = done.result.unwrap().email;
    assert_eq!(email.as_deref(), Some("ana@studio.example"));
    assert_eq!(noted(), "x");
    // Also one the CLI didn't get to say.
    let sign_in = ok(accounts.start(on(DEFAULT, Shape::DeviceCode)).await);
    let auth = r#"{"email":"bia@studio.example"}"#;
    std::fs::write(root.path().join("own/auth.json"), auth).unwrap();
    let cancel = SignInCancelRequest {
        harness: "acme".into(),
        login_id: sign_in.login_id.clone(),
    };
    let ended = accounts.cancel(cancel).await.unwrap();
    assert_eq!((ended.state, noted().as_str()), (SignInState::Done, "xx"));
}

#[tokio::test]
async fn nothing_else_touches_an_account_meanwhile() {
    let clocks = Clocks {
        alone: Duration::from_millis(500),
        ..clocks()
    };
    let demo = demo_with(clocks, "");
    demo.accounts.add(named("Client")).await.unwrap();
    let (began, goes_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let act = {
        let (began, goes_on) = (began.clone(), goes_on.clone());
        async move {
            began.notify_one();
            goes_on.notified().await;
            Ok(7)
        }
    };
    let acting = {
        let accounts = demo.accounts.clone();
        let act = async move { accounts.with_account("client", "thinking", SOON, act).await };
        tokio::spawn(act)
    };
    let soon = tokio::time::timeout(SOON, began.notified()).await;
    assert!(soon.is_ok(), "it never began");
    // Another engine's sign-in and removal are turned away, this one's wait
    // for a while; all are told why.
    let other = accounts_in(demo.root.path(), self::clocks());
    for (accounts, why) in [
        (&other, "Another iii"),
        (&demo.accounts, "Acme is still thinking"),
    ] {
        let start = accounts.start(on("client", Shape::DeviceCode));
        let (start, remove, default) = tokio::join!(
            start,
            accounts.remove(removal("client")),
            accounts.set_default(to_default("client")),
        );
        let (remove, default) = (remove.unwrap_err(), default.unwrap_err());
        for refusal in [refused(start), remove, default] {
            assert_eq!(refusal.code, "busy");
            assert!(refusal.message.contains(why), "{}", refusal.message);
        }
    }
    let start = {
        let accounts = demo.accounts.clone();
        tokio::spawn(async move { accounts.start(on("client", Shape::DeviceCode)).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!start.is_finished());
    goes_on.notify_one();
    assert_eq!(acting.await.unwrap().unwrap(), 7);
    let sign_in = ok(start.await.unwrap());
    // Nor does it go on under a sign-in, or without the account.
    let nothing = || async { Ok(()) };
    let refusal = demo
        .accounts
        .with_account("client", "thinking", SOON, nothing())
        .await;
    assert_eq!(refusal.unwrap_err().code, "signing_in");
    demo.cancel(&sign_in).await;
    demo.accounts.remove(removal("client")).await.unwrap();
    let refusal = demo
        .accounts
        .with_account("client", "thinking", SOON, nothing())
        .await;
    assert_eq!(refusal.unwrap_err().code, "unknown_account");
}

#[tokio::test]
async fn what_was_done_to_an_account_is_no_reason_to_wait() {
    let root = tempfile::tempdir().unwrap();
    let clocks = Clocks {
        answer: Duration::from_secs(600),
        alone: Duration::from_millis(500),
        ..clocks()
    };
    let odd = Odd {
        hangs: Some("client"),
        ..Odd::from(acme_in(root.path()))
    };
    let accounts = Accounts::with_clocks(odd, clocks);
    // Nobody is asked who a new one is.
    let other = accounts_in(root.path(), self::clocks());
    other.add(named("Client")).await.unwrap();
    let nothing = async { Ok(()) };
    let done = accounts.with_account("client", "thinking", SOON, nothing);
    assert!(done.await.is_ok());
    // Something else has it now: a sign-in that asks who it is.
    let start = {
        let accounts = accounts.clone();
        tokio::spawn(async move { accounts.start(on("client", Shape::DeviceCode)).await })
    };
    let until = Instant::now() + SOON;
    while Arc::strong_count(&accounts.harness().asking) == 1 {
        assert!(Instant::now() < until, "it never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let refusal = accounts.set_default(to_default("client")).await;
    let refusal = refusal.unwrap_err();
    assert_eq!(refusal.code, "busy");
    let why = "Something else";
    assert!(refusal.message.contains(why), "{}", refusal.message);
    start.abort();
}

#[tokio::test]
async fn what_is_done_to_an_account_has_a_limit_of_its_own() {
    let clocks = Clocks {
        give_up: Duration::from_millis(100),
        ..clocks()
    };
    let accounts = demo_with(clocks, "").accounts;
    let with = |limit, act| accounts.with_account(DEFAULT, "thinking", limit, act);
    let takes = |time| async move {
        tokio::time::sleep(time).await;
        Ok(())
    };
    // Longer than the owner's own acts may.
    let act = takes(Duration::from_millis(500));
    assert!(with(SOON, act).await.is_ok());
    let act = takes(SOON * 2);
    let refusal = with(Duration::from_millis(100), act).await.unwrap_err();
    assert_eq!(refusal.code, "failed");
    // It hears when the worker stops, which waits for it.
    let (began, ended) = (Arc::new(Notify::new()), Arc::new(AtomicBool::new(false)));
    let act = {
        let (accounts, began, ended) = (accounts.clone(), began.clone(), ended.clone());
        async move {
            began.notify_one();
            accounts.closed().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            ended.store(true, Ordering::SeqCst);
            Ok(())
        }
    };
    let acting = tokio::spawn({
        let accounts = accounts.clone();
        async move { accounts.with_account(DEFAULT, "thinking", SOON, act).await }
    });
    let soon = tokio::time::timeout(SOON, began.notified()).await;
    assert!(soon.is_ok(), "it never began");
    assert!(!ended.load(Ordering::SeqCst));
    accounts.shutdown().await;
    assert!(ended.load(Ordering::SeqCst));
    assert!(acting.await.unwrap().is_ok());
}

/// A shell's script as a CLI with no terminal.
fn script(script: &str) -> Command {
    Command::new("/bin/sh").args(["-c", script])
}

#[tokio::test]
async fn a_cli_without_a_terminal_is_spoken_to_in_lines() {
    let command = script(
        "[ -t 0 ] || [ -t 1 ] && echo terminal; read -r line; echo \"$line $GREETS\"; \
         xdg-open https://acme.example; echo \"$BROWSER $CARGO_MANIFEST_DIR\"; echo no >&2; \
         cat >/dev/null; echo bye",
    );
    let mut cli = command.env("GREETS", "ana").pipe().unwrap();
    let two = cli.say("hello\nhello").await.unwrap_err();
    assert_eq!(two.code, "failed");
    cli.say("hello").await.unwrap();
    assert_eq!(cli.hear().await.unwrap().as_deref(), Some("hello ana"));
    // As a sign-in's: what opens a page opens none, and the worker's own
    // environment stays here.
    let browser = cli.hear().await.unwrap().unwrap();
    assert!(browser.ends_with("/open "), "{browser}");
    // It goes once its input ends.
    let began = Instant::now();
    cli.stop(SOON).await;
    assert!(began.elapsed() < SOON);
    assert!(Command::new("/nowhere/acme").pipe().is_none());
}

#[tokio::test]
async fn a_cli_without_a_terminal_goes_with_its_whole_group() {
    let stubborn = || {
        let mut cli = script("trap '' TERM HUP INT; sleep 600 & echo $$ $!; wait; wait").pipe();
        async move {
            let pids = cli.as_mut().unwrap().hear().await.unwrap().unwrap();
            let pids: Vec<i32> = pids.split(' ').map(|pid| pid.parse().unwrap()).collect();
            assert!(pids.iter().all(|pid| alive(*pid)));
            (cli.unwrap(), pids)
        }
    };
    let (cli, pids) = stubborn().await;
    cli.stop(Duration::from_millis(100)).await;
    all_gone(&pids).await;
    let (cli, pids) = stubborn().await;
    drop(cli);
    all_gone(&pids).await;
    // Its leader goes as it should, and leaves a helper.
    let leaves = "sleep 600 >/dev/null & echo $!; read -r line";
    let mut cli = script(leaves).pipe().unwrap();
    let helper = cli.hear().await.unwrap().unwrap().parse().unwrap();
    cli.stop(SOON).await;
    all_gone(&[helper]).await;
}

#[tokio::test]
async fn a_line_without_an_end_ends_who_says_it() {
    let long = |bytes: usize| format!("head -c {bytes} /dev/zero | tr '\\0' x");
    // What a CLI may well say comes whole, and its last line needs no end.
    let ends = script(&format!(
        "{}; printf '\\r\\n\\n'; printf bye",
        long(1_000_000)
    ));
    let mut cli = ends.pipe().unwrap();
    assert_eq!(cli.hear().await.unwrap().unwrap().len(), 1_000_000);
    assert_eq!(cli.hear().await.unwrap().as_deref(), Some(""));
    assert_eq!(cli.hear().await.unwrap().as_deref(), Some("bye"));
    assert_eq!(cli.hear().await.unwrap(), None);
    assert_eq!(cli.say("more").await.unwrap_err().code, "failed");

    let endless = format!(
        "trap '' PIPE; echo $$; {}; echo; exec sleep 600",
        long(5_000_000)
    );
    let endless = script(&endless);
    let mut cli = endless.pipe().unwrap();
    let pid = cli.hear().await.unwrap().unwrap().parse().unwrap();
    assert_eq!(cli.hear().await.unwrap_err().code, "failed");
    assert_eq!(cli.hear().await.unwrap(), None);
    all_gone(&[pid]).await;
}

/// It may still write something it must not lose.
#[tokio::test]
async fn one_told_to_go_is_left_to_it() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("written");
    let after = |what: &str| {
        format!(
            "echo $$; cat >/dev/null; {what}; touch '{}'",
            file.display()
        )
    };
    // However long a line it says meanwhile.
    let says = after("head -c 5000000 /dev/zero | tr '\\0' x; echo; sleep 1");
    script(&says).pipe().unwrap().stop(SOON).await;
    assert!(file.exists(), "it was ended");
    std::fs::remove_file(&file).unwrap();
    // Also once nobody waits for it.
    let mut cli = script(&after("sleep 1")).pipe().unwrap();
    let pid: libc::pid_t = cli.hear().await.unwrap().unwrap().parse().unwrap();
    let mut stop = Box::pin(cli.stop(SOON));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut stop)
            .await
            .is_err()
    );
    drop(stop);
    let until = Instant::now() + SOON;
    while !file.exists() {
        assert!(Instant::now() < until, "it was ended");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    all_gone(&[pid]).await;
    // One that is still spoken to goes with it.
    let mut cli = script("echo $$; exec sleep 600").pipe().unwrap();
    let pid = cli.hear().await.unwrap().unwrap().parse().unwrap();
    drop(cli);
    all_gone(&[pid]).await;
}

#[tokio::test]
async fn who_takes_no_line_is_not_waited_for_without_end() {
    let mut cli = script("echo $$; exec sleep 600").pipe().unwrap();
    let pid = cli.hear().await.unwrap().unwrap().parse().unwrap();
    tokio::time::pause();
    let began = tokio::time::Instant::now();
    // More than a pipe holds.
    let refusal = cli.say(&"x".repeat(1_000_000)).await.unwrap_err();
    assert_eq!(refusal.code, "failed");
    assert!(began.elapsed() < SOON);
    tokio::time::resume();
    all_gone(&[pid]).await;
    // One that closed its input got none of it, and may have more to say.
    let closes = "exec <&-; echo closed; sleep 1; echo more; exec sleep 600";
    let mut cli = script(closes).pipe().unwrap();
    assert_eq!(cli.hear().await.unwrap().as_deref(), Some("closed"));
    assert_eq!(cli.say("hello").await.unwrap_err().code, "failed");
    assert_eq!(cli.hear().await.unwrap().as_deref(), Some("more"));
}

#[tokio::test]
async fn a_folder_that_could_not_be_deleted_is_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: no pointer, and it can't fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root deletes what nobody may write to");
        return;
    }
    let demo = demo();
    demo.accounts.add(named("Client")).await.unwrap();
    let kept = demo.folder("client").join("kept");
    std::fs::create_dir(&kept).unwrap();
    std::fs::write(kept.join("file"), "").unwrap();
    let mode = |mode| std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    let refusal = demo.accounts.remove(removal("client")).await.unwrap_err();
    let message = &refusal.message;
    assert!(
        message.contains("off the list") && message.contains("try again"),
        "{message}"
    );
    assert_eq!(demo.ids().await, [DEFAULT]);
    // The id is nobody else's meanwhile.
    let namesake = demo.accounts.add(named("Client")).await.unwrap();
    assert_eq!(namesake.id, "client-2");
    mode(0o700).unwrap();
    // Nor is it deleted under a CLI somebody started in it since.
    let busy = demo.folder("client").join("busy");
    std::fs::write(&busy, "").unwrap();
    let looks = accounts_in(demo.root.path(), clocks());
    assert_eq!(ids(&looks).await, [DEFAULT, "client-2"]);
    assert!(kept.join("file").exists());
    std::fs::remove_file(&busy).unwrap();
    let until = Instant::now() + SOON;
    let after = accounts_in(demo.root.path(), clocks());
    while demo.folder("client").exists() {
        assert!(Instant::now() < until, "it is still there");
        assert_eq!(ids(&after).await, [DEFAULT, "client-2"]);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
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
async fn no_link_leads_from_an_account_to_the_clis_own_folder() {
    let link = |to: &Path, from: &Path| std::os::unix::fs::symlink(to, from).unwrap();
    let email = r#"{"email":"ana@studio.example"}"#;
    // The accounts' folder isn't there yet when the worker starts.
    let root = tempfile::tempdir().unwrap();
    link(&root.path().join("accounts"), &root.path().join("alias"));
    let acme = Acme {
        own: root.path().join("alias/client"),
        ..acme_in(root.path())
    };
    let accounts = Accounts::with_clocks(acme, clocks());
    let refusal = accounts.add(named("Client")).await.unwrap_err();
    assert!(refusal.message.contains("own folder"), "{refusal}");

    // The link is made while it runs.
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let own = home.join("client");
    let acme = Acme {
        own: own.clone(),
        ..acme_in(root.path())
    };
    std::fs::create_dir_all(&own).unwrap();
    let accounts = Accounts::with_clocks(acme, clocks());
    accounts.add(named("Client")).await.unwrap();
    std::fs::remove_dir_all(&home).unwrap();
    link(&root.path().join("accounts"), &home);
    std::fs::write(own.join("auth.json"), email).unwrap();
    let refusal = accounts.remove(removal("client")).await.unwrap_err();
    assert!(refusal.message.contains("own folder"), "{refusal}");
    assert!(own.join("auth.json").exists());
}

#[tokio::test]
async fn a_token_is_renewed_only_while_no_sign_in_has_its_account() {
    let demo = demo();
    demo.accounts.add(named("Client")).await.unwrap();
    demo.sign_in_on_disk("client");
    let other = accounts_in(demo.root.path(), clocks());
    let ran_out = demo.folder("client").join("ran-out");
    let token = |accounts: &Accounts<Acme>| {
        let accounts = accounts.clone();
        async move {
            let account = "client".into();
            let answer = accounts.credential(CredentialRequest { account }).await;
            answer.map(|_| ()).map_err(|refusal| refusal.code)
        }
    };
    let sign_in = demo.start(on("client", Shape::DeviceCode)).await;
    // One that works is anybody's, however long the page stays open.
    for engine in [&demo.accounts, &other] {
        assert_eq!(token(engine).await, Ok(()));
    }
    std::fs::write(&ran_out, "").unwrap();
    for engine in [&demo.accounts, &other] {
        assert_eq!(token(engine).await, Err("busy".into()));
        assert!(ran_out.exists(), "the CLI may be writing the same files");
    }
    assert_eq!(demo.cancel(&sign_in).await, SignInState::Cancelled);
    // Nor while something of an earlier one may still run.
    let record = demo.root.path().join("accounts/client.running");
    std::fs::write(&record, "nobody can read this").unwrap();
    assert_eq!(token(&other).await, Err("busy".into()));
    std::fs::remove_file(&record).unwrap();
    assert_eq!(token(&other).await, Ok(()));
    assert!(!ran_out.exists());
}

#[tokio::test]
async fn what_waited_for_an_account_is_not_done_to_another_with_its_id() {
    let root = tempfile::tempdir().unwrap();
    let (began, goes_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let odd = Odd {
        slow: Some((began.clone(), goes_on.clone())),
        ..Odd::from(acme_in(root.path()))
    };
    let accounts = Accounts::with_clocks(odd, clocks());
    let other = accounts_in(root.path(), clocks());
    let folder = root.path().join("accounts/client");
    let signs_in = |email: &str| {
        let auth = format!(r#"{{"email":"{email}"}}"#);
        std::fs::write(folder.join("auth.json"), auth).unwrap();
    };
    other.add(named("Client")).await.unwrap();
    signs_in("ana@studio.example");
    // Another engine signs it in: its token is read here, and held by nobody.
    let sign_in = ok(other.start(on("client", Shape::DeviceCode)).await);
    let token = || CredentialRequest {
        account: "client".into(),
    };
    let code = |refusal: Refusal| refusal.code;
    let reads = {
        let accounts = accounts.clone();
        tokio::spawn(async move { accounts.credential(token()).await.map(|_| ()) })
    };
    let began = tokio::time::timeout(SOON, began.notified()).await;
    assert!(began.is_ok(), "it never began");
    let waiting = {
        let accounts = accounts.clone();
        tokio::spawn(async move {
            tokio::join!(
                accounts.credential(token()),
                accounts.set_default(to_default("client")),
                accounts.with_account("client", "thinking", SOON, async { Ok(()) }),
                accounts.start(on("client", Shape::DeviceCode)),
                accounts.remove(removal("client")),
            )
        })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let cancel = SignInCancelRequest {
        harness: "acme".into(),
        login_id: sign_in.login_id,
    };
    other.cancel(cancel).await.unwrap();
    assert!(other.remove(removal("client")).await.unwrap().removed);
    assert_eq!(other.add(named("Client")).await.unwrap().id, "client");
    signs_in("bia@studio.example");
    goes_on.notify_one();
    let gone = "unknown_account";
    assert_eq!(code(reads.await.unwrap().unwrap_err()), gone);
    let (token, default, acted, start, removal) = waiting.await.unwrap();
    assert_eq!(token.map(|_| ()).map_err(code), Err(gone.into()));
    assert_eq!(default.map(|_| ()).map_err(code), Err(gone.into()));
    assert_eq!(acted.map_err(code), Err(gone.into()));
    assert_eq!(refused(start).code, gone);
    assert!(!removal.unwrap().removed);
    assert!(folder.join("auth.json").exists());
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
    // It may be anything there: nothing here can be cancelled.
    assert_eq!(other.remove(remove).await.unwrap_err().code, "busy");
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
async fn usages_are_read_a_few_at_once_and_not_waited_for_without_end() {
    let root = tempfile::tempdir().unwrap();
    let odd = Odd {
        usage_every: Some(Duration::ZERO),
        ..Odd::from(acme_in(root.path()))
    };
    let clocks = Clocks {
        act: Duration::from_secs(5),
        ..clocks()
    };
    let accounts = Accounts::with_clocks(odd, clocks);
    for n in 0..6 {
        let id = accounts.add(named(&format!("Team {n}"))).await.unwrap().id;
        let folder = root.path().join("accounts").join(id);
        std::fs::write(folder.join("used"), n.to_string()).unwrap();
        let auth = r#"{"email":"ana@studio.example"}"#;
        std::fs::write(folder.join("auth.json"), auth).unwrap();
    }
    let read = async |refresh| {
        let request = UsageReadRequest {
            refresh: Some(refresh),
            ..UsageReadRequest::default()
        };
        let read = accounts.usage_read(request).await.unwrap();
        let rows = read.harnesses[0].accounts.iter();
        rows.map(|row| {
            row.usage
                .as_ref()
                .map(|usage| usage.windows[0].used_percent)
        })
        .collect::<Vec<_>>()
    };
    let every: Vec<_> = std::iter::once(None)
        .chain((0..6).map(|n| Some(f64::from(n))))
        .collect();
    assert_eq!(read(true).await, every);
    // Now none of them answers: the one before is told, in the time of one.
    // One that nobody waits for any more is still read, and keeps its turn.
    let stuck = &accounts.harness().stuck;
    stuck.store(true, Ordering::SeqCst);
    accounts.harness().asked.store(0, Ordering::SeqCst);
    let began = Instant::now();
    assert_eq!(read(false).await, every);
    assert!(began.elapsed() < SOON);
    assert_eq!(accounts.harness().asked.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn a_question_nobody_waits_for_is_not_asked_on() {
    let root = tempfile::tempdir().unwrap();
    let odd = Odd {
        hangs: Some(DEFAULT),
        ..Odd::from(acme_in(root.path()))
    };
    let asking = Arc::downgrade(&odd.asking);
    let clocks = Clocks {
        // The list is read in it too, also on a busy computer.
        act: Duration::from_secs(3),
        // Longer than this test.
        answer: Duration::from_secs(600),
        ..clocks()
    };
    let accounts = Accounts::with_clocks(odd, clocks);
    let read = accounts.usage_read(UsageReadRequest::default());
    let read = tokio::time::timeout(SOON, read).await.expect("no end");
    assert!(read.unwrap().harnesses[0].accounts[0].usage.is_none());
    let until = Instant::now() + SOON;
    while asking.strong_count() > 1 {
        assert!(Instant::now() < until, "it is still asked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_start_that_failed_late_takes_no_sign_in_away() {
    let signed_in = r#"{"email":"ana@studio.example"}"#;
    // Nobody can tell whose the second one is.
    for early in [Some(signed_in), Some("{"), None] {
        let root = tempfile::tempdir().unwrap();
        let odd = Odd {
            early,
            ..Odd::from(acme_in(root.path()))
        };
        let accounts = Accounts::with_clocks(odd, clocks());
        // What its CLI runs as can't be written down.
        let folder = root.path().join("accounts");
        std::fs::create_dir_all(folder.join("studio.running.part")).unwrap();
        let start = SignInStartRequest {
            name: Some("Studio".into()),
            ..request(Shape::DeviceCode)
        };
        assert_eq!(refused(accounts.start(start).await).code, "failed");
        // Also once somebody looks at the accounts.
        for _ in 0..2 {
            let auth = std::fs::read_to_string(folder.join("studio/auth.json")).ok();
            assert_eq!(auth.as_deref(), early);
            assert_eq!(folder.join("studio").exists(), early.is_some(), "{early:?}");
            let stays = if early.is_some() {
                &[DEFAULT, "studio"][..]
            } else {
                &[DEFAULT]
            };
            assert_eq!(ids(&accounts).await, stays);
        }
        // Kept for good, it is no sign-in's any more.
        let made = std::fs::read_to_string(folder.join("provisional.json")).unwrap();
        assert_eq!(made.contains("studio"), early == Some("{"), "{made}");
    }
}

/// Whoever runs on the default account runs on nobody else's instead.
#[tokio::test]
async fn while_the_list_cannot_be_read_nobody_guesses_the_default() {
    let demo = demo();
    let list = demo.root.path().join("accounts/accounts.json");
    let place = |accounts: &Accounts<Acme>, account: Option<&'static str>| {
        let accounts = accounts.clone();
        async move { accounts.place(account).await.map(|place| place.account) }
    };
    // There is none: nobody but the built-in one.
    assert_eq!(place(&demo.accounts, None).await.unwrap(), DEFAULT);
    demo.accounts.add(named("Client")).await.unwrap();
    demo.sign_in_on_disk("client");
    demo.accounts
        .set_default(to_default("client"))
        .await
        .unwrap();
    let text = std::fs::read(&list).unwrap();
    std::fs::write(&list, "{ half").unwrap();
    // As this process knows it last.
    assert_eq!(place(&demo.accounts, None).await.unwrap(), "client");
    assert_eq!(
        place(&demo.accounts, Some(" global ")).await.unwrap(),
        "client"
    );
    // One that just started knows nothing, and the built-in one may be
    // somebody else. By its name it is itself.
    let after = accounts_in(demo.root.path(), clocks());
    assert_eq!(place(&after, None).await.unwrap_err().code, "failed");
    assert_eq!(place(&after, Some(DEFAULT)).await.unwrap(), DEFAULT);
    assert!(place(&after, Some("client")).await.is_err());
    std::fs::write(&list, &text).unwrap();
    assert_eq!(place(&after, None).await.unwrap(), "client");
    // It said that it is the built-in one.
    after.set_default(to_default(DEFAULT)).await.unwrap();
    std::fs::write(&list, "{ half").unwrap();
    assert_eq!(place(&after, None).await.unwrap(), DEFAULT);
    // The CLI's own folder leads among the accounts': there can be no other
    // one, whatever the list says.
    std::os::unix::fs::symlink(demo.folder("client"), demo.root.path().join("own")).unwrap();
    let apart = accounts_in(demo.root.path(), clocks());
    assert!(ids(&apart).await.is_empty());
    assert_eq!(place(&apart, None).await.unwrap(), DEFAULT);
}

/// What touches the disk is done one after the other, in the order it was asked
/// for: once [`done`] is, so is all that was asked before.
fn in_order(test: impl Future<Output = ()>) {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    let runtime = runtime.enable_all().max_blocking_threads(1).build();
    runtime.unwrap().block_on(test);
}

async fn done() {
    tokio::task::spawn_blocking(|| ()).await.unwrap();
}

/// One step of it, up to what it waits for: nothing it asks of the disk is done
/// before the step is.
async fn step<T>(future: &mut (impl Future<Output = T> + Unpin)) {
    let (go, wait) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || wait.recv());
    tokio::select! {
        biased;
        _ = future => panic!("it is through"),
        () = std::future::ready(()) => {}
    }
    drop(go);
}

/// Nor on whoever was the default one before.
#[test]
fn what_was_read_before_another_was_made_the_default_is_forgotten() {
    in_order(async {
        let demo = demo();
        demo.accounts.add(named("Client")).await.unwrap();
        demo.sign_in_on_disk("client");
        let mut before = Box::pin(demo.accounts.place(None));
        // It reads the list, and says what is in it only later.
        step(&mut before).await;
        let default = demo.accounts.set_default(to_default("client"));
        default.await.unwrap();
        assert_eq!(before.await.unwrap().account, DEFAULT);
        std::fs::write(demo.root.path().join("accounts/accounts.json"), "{ half").unwrap();
        let place = demo.accounts.place(None).await.unwrap();
        assert_eq!(place.account, "client");
    });
}

#[test]
fn of_two_defaults_at_once_the_one_in_the_list_is_known() {
    in_order(async {
        let demo = demo();
        for (name, id) in [("Client", "client"), ("Team", "team")] {
            demo.accounts.add(named(name)).await.unwrap();
            demo.sign_in_on_disk(id);
        }
        let list = demo.root.path().join("accounts/accounts.json");
        let in_the_list = || {
            let list = std::fs::read_to_string(&list).unwrap();
            let list: serde_json::Value = serde_json::from_str(&list).unwrap();
            list["default"].as_str().unwrap_or_default().to_string()
        };
        let mut client = Box::pin(demo.accounts.set_default(to_default("client")));
        while in_the_list() != "client" {
            step(&mut client).await;
            done().await;
        }
        // The list has it, and nobody was told yet when the other one comes.
        let mut team = Box::pin(demo.accounts.set_default(to_default("team")));
        let early = tokio::time::timeout(Duration::from_millis(500), &mut team).await;
        client.await.unwrap();
        if early.is_err() {
            team.await.unwrap();
        }
        assert_eq!(in_the_list(), "team");
        std::fs::write(&list, "{ half").unwrap();
        let place = demo.accounts.place(None).await.unwrap();
        assert_eq!(place.account, "team");
    });
}

#[tokio::test]
async fn a_list_that_cannot_be_read_holds_no_usage_up() {
    let clocks = Clocks {
        act: Duration::from_millis(300),
        ..clocks()
    };
    let demo = demo_with(clocks, "");
    demo.accounts.add(named("Client")).await.unwrap();
    // Reading this waits until somebody writes to it.
    let book = demo.root.path().join("accounts/accounts.json");
    let text = std::fs::read(&book).unwrap();
    std::fs::remove_file(&book).unwrap();
    let path = std::ffi::CString::new(book.to_str().unwrap()).unwrap();
    // SAFETY: a string that ends in a zero and outlives the call.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let read = demo.accounts.usage_read(UsageReadRequest::default());
    let read = tokio::time::timeout(SOON, read).await;
    // Whatever came of it: the thread that reads must not stay, and there may
    // be none yet, for which opening it to write alone would wait.
    let mut opened = std::fs::OpenOptions::new();
    let mut writer = opened.read(true).write(true).open(&book).unwrap();
    writer.write_all(&text).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    std::fs::rename(&book, book.with_extension("pipe")).unwrap();
    drop(writer);
    assert_eq!(read.expect("no end").unwrap_err().code, "busy");
}

#[tokio::test]
async fn the_usage_goes_with_the_person() {
    let demo = demo();
    let used = |percent: &str| std::fs::write(demo.folder(DEFAULT).join("used"), percent).unwrap();
    let signs_in = |auth: &str| {
        std::fs::write(demo.folder(DEFAULT).join("auth.json"), auth).unwrap();
    };
    let shown = || async {
        let list = demo.accounts.list(ListRequest::default()).await.unwrap();
        let account = list.harnesses[0].accounts[0].clone();
        let usage = account.usage.unwrap().windows[0].used_percent;
        (account.email, account.state, usage)
    };
    demo.sign_in_on_disk(DEFAULT);
    used("100");
    let bia = Some("bia@studio.example".to_string());
    assert_eq!(shown().await, (bia, AccountState::AtLimit, 100.0));
    // In a terminal: neither her limit nor her usage is somebody else's.
    used("5");
    signs_in(r#"{"email":"ana@studio.example"}"#);
    let ana = Some("ana@studio.example".to_string());
    assert_eq!(shown().await, (ana.clone(), AccountState::Ok, 5.0));
    // Her other workspace has a plan and a limit of its own, and nobody is
    // told its id.
    used("40");
    signs_in(r#"{"email":"ana@studio.example","workspace":"ws-2"}"#);
    assert_eq!(shown().await, (ana.clone(), AccountState::Ok, 40.0));
    let list = demo.accounts.list(ListRequest::default()).await.unwrap();
    assert!(!serde_json::to_string(&list).unwrap().contains("ws-2"));
    used("5");
    signs_in(r#"{"email":"ana@studio.example","refused":true}"#);
    assert_eq!(shown().await, (ana, AccountState::NeedsSignIn, 5.0));
    // A sign-in that is refused now is still the same person's.
    used("70");
    signs_in(r#"{"refused":true}"#);
    assert_eq!(shown().await, (None, AccountState::NeedsSignIn, 5.0));
}

#[tokio::test]
async fn the_demo_adapter_tells_only_what_it_knows() {
    let root = tempfile::tempdir().unwrap();
    let acme = acme_in(root.path());
    let place = |folder| Place {
        account: DEFAULT.into(),
        folder,
        builtin: true,
    };
    let own = place(Some(root.path().to_path_buf()));
    assert_eq!(acme.identity(&own).await.held, Held::Nothing);
    for (auth, held) in [
        ("{}", Held::Unknown),
        ("[]", Held::Unknown),
        (r#"{"email":"#, Held::Unknown),
        (r#"{"token":"x"}"#, Held::Unknown),
        (r#"{"email":"ana@studio.example"}"#, Held::SignIn),
        (r#"{"refused":true}"#, Held::Refused),
    ] {
        std::fs::write(root.path().join("auth.json"), auth).unwrap();
        assert_eq!(acme.identity(&own).await.held, held, "{auth}");
    }
    // Without a folder it is nowhere, not where this runs.
    let nowhere = place(None);
    assert_eq!(acme.identity(&nowhere).await.held, Held::Unknown);
    assert!(acme.command(&nowhere, Shape::DeviceCode, None).is_err());
    assert!(acme.sign_out(&nowhere).await.is_err());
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
    let sign_in = ok(accounts.start(request(Shape::DeviceCode)).await);
    assert_eq!((sign_in.account.as_str(), sign_in.new), (DEFAULT, false));
    // The one there is, named: the same start.
    let named = SignInStartRequest {
        account: Some(DEFAULT.into()),
        ..request(Shape::DeviceCode)
    };
    assert_eq!(ok(accounts.start(named).await).login_id, sign_in.login_id);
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
    /// Something is in an account's folder as soon as it was looked at.
    prepares: bool,
    /// The account nobody gets an answer about.
    hangs: Option<&'static str>,
    /// Says when a sign-out or a token begins, then waits to go on.
    slow: Option<(Arc<Notify>, Arc<Notify>)>,
    /// How many of those came to their end.
    acted: AtomicUsize,
    env: Vec<(&'static str, Option<String>)>,
    keyring: bool,
    /// The address it says its page has.
    page: Option<&'static str>,
    /// How often it was asked what the CLI said.
    read: AtomicUsize,
    /// It writes down each sign-in it hears of, and knows nobody without.
    notes: bool,
    /// Its CLI keeps no sign-in, whatever it says.
    loses: AtomicBool,
    /// What its CLI left in `auth.json` before anything else went wrong.
    early: Option<&'static str>,
    /// One more for each question that hangs.
    asking: Arc<()>,
    /// Its first command says that it is asked for, then waits to go on.
    held_up: Mutex<Option<HeldUp>>,
    usage_every: Option<Duration>,
    /// No usage is answered.
    stuck: AtomicBool,
    /// How often it was asked for one.
    asked: AtomicUsize,
}

type HeldUp = (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);

impl From<Acme> for Odd {
    fn from(acme: Acme) -> Self {
        Self {
            acme,
            expires: None,
            shared: false,
            one_store: false,
            prepares: false,
            hangs: None,
            slow: None,
            acted: AtomicUsize::new(0),
            env: Vec::new(),
            keyring: false,
            page: None,
            read: AtomicUsize::new(0),
            notes: false,
            loses: AtomicBool::new(false),
            early: None,
            asking: Arc::default(),
            held_up: Mutex::default(),
            usage_every: None,
            stuck: AtomicBool::new(false),
            asked: AtomicUsize::new(0),
        }
    }
}

impl Odd {
    async fn answer(&self, place: &Place) {
        if self.hangs == Some(place.account.as_str()) {
            let _asking = self.asking.clone();
            std::future::pending::<()>().await;
        }
    }

    async fn begins(&self) {
        if let Some((began, goes_on)) = &self.slow {
            began.notify_one();
            goes_on.notified().await;
        }
    }
}

impl Harness for Odd {
    fn spec(&self) -> Spec {
        let spec = self.acme.spec();
        Spec {
            expires: self.expires.unwrap_or(spec.expires),
            one_store: self.one_store,
            usage_every: self.usage_every.or(spec.usage_every),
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
        if let (true, Some(folder)) = (self.prepares, &place.folder) {
            let _ = std::fs::write(folder.join("config"), "");
        }
        if self.shared {
            place.folder = self.builtin_folder();
        }
        if self.notes && !self.acme.own.join("noted").exists() {
            return Identity::signed_out();
        }
        self.acme.identity(&place).await
    }

    async fn cli_identity(&self, place: &Place) -> Identity {
        if self.loses.load(Ordering::SeqCst) {
            return Identity::signed_out();
        }
        if self.notes {
            return self.acme.identity(place).await;
        }
        self.identity(place).await
    }

    async fn usage(&self, place: &Place) -> Option<AccountUsage> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if self.stuck.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.acme.usage(place).await
    }

    fn command(
        &self,
        place: &Place,
        shape: Shape,
        email: Option<&str>,
    ) -> Result<Command, Refusal> {
        if let Some((began, waits)) = self.held_up.lock().unwrap().take() {
            began.send(()).unwrap();
            waits.recv().unwrap();
        }
        if let (Some(auth), Some(folder)) = (self.early, &place.folder) {
            std::fs::write(folder.join("auth.json"), auth).unwrap();
        }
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

    async fn signed_in(&self, place: &Place) {
        if let (true, Some(folder)) = (self.notes, &place.folder) {
            let noted = std::fs::read_to_string(folder.join("noted")).unwrap_or_default();
            std::fs::write(folder.join("noted"), noted + "x").unwrap();
        }
    }

    async fn in_use(&self, place: &Place) -> Option<String> {
        self.answer(place).await;
        self.acme.in_use(place).await
    }

    async fn sign_out(&self, place: &Place) -> Result<(), Refusal> {
        self.begins().await;
        let signed_out = self.acme.sign_out(place).await;
        self.acted.fetch_add(1, Ordering::SeqCst);
        signed_out
    }

    async fn credential(&self, place: &Place, renew: bool) -> Result<CredentialResponse, Refusal> {
        self.begins().await;
        let credential = self.acme.credential(place, renew).await;
        self.acted.fetch_add(1, Ordering::SeqCst);
        credential
    }
}
