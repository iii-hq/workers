//! agy's account: its sign-in in the hidden terminal, its usage and its
//! sign-out, over `tests/fixtures/fake-agy-account.mjs`.

mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iii_harness_accounts::wire::{
    Account, AccountState, Family, FamilyState, ListRequest, Refusal, RemoveRequest, Shape, SignIn,
    SignInCancelRequest, SignInInputRequest, SignInStartRequest, SignInState, SignInStatusRequest,
    UsageErrorCode, UsageReadRequest,
};
use iii_harness_accounts::{Accounts, Clocks, Harness, Held, Place, catalog};
use iii_sdk::IIIClient;
use provider_antigravity::accounts::{ACCOUNTS_PREFIX, AgyAccount, follow};
use provider_antigravity::antigravity::Antigravity;
use provider_antigravity::provider::Provider;
use serde_json::json;
use support::{Engine, Router, agent, fixture, router_answers, script, shared, temp_dir};

const PAGE: &str = "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=demo.apps.googleusercontent.com&code_challenge=Zm9vYmFyYmF6cXV4cXV1eGNvcmdlZ3JhdWx0Z2FycGx5&code_challenge_method=S256&prompt=consent&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fflexible-api&state=ZGVtby1zdGF0ZS0xNi1ieQ";

/// A computer with the fake agy, whose sign-in is a file in `home`.
struct Demo {
    home: PathBuf,
    provider: Arc<Provider>,
    accounts: Accounts<AgyAccount>,
}

/// The fake agy as an executable, keeping its account in a folder of its own.
fn fake() -> (String, PathBuf) {
    let home = temp_dir("provider-antigravity-account");
    let bin = script(&format!(
        "FAKE_AGY_HOME='{}' exec node '{}' \"$@\"",
        home.display(),
        fixture("fake-agy-account.mjs")
    ));
    (bin, home)
}

fn demo(play: &str) -> Demo {
    let (bin, home) = fake();
    std::fs::write(home.join("play"), play).unwrap();
    let provider = support::offline_provider(&bin);
    Demo {
        home,
        accounts: accounts(&provider),
        provider,
    }
}

fn accounts(provider: &Arc<Provider>) -> Accounts<AgyAccount> {
    let clocks = Clocks {
        page: Duration::from_secs(3),
        check: Duration::from_secs(3),
        linger: Duration::from_secs(60),
        stop: Duration::from_millis(500),
        ..Clocks::default()
    };
    Accounts::with_clocks(AgyAccount::new(provider.clone()), clocks)
}

fn place() -> Place {
    Place {
        account: "default".into(),
        folder: None,
        builtin: true,
    }
}

/// A refusal's words; a `SignIn` has no `Debug`, as it holds the link.
fn ok<T>(answer: Result<T, Refusal>) -> T {
    answer.unwrap_or_else(|refusal| panic!("{refusal}"))
}

impl Demo {
    fn signed_in(self, email: &str) -> Self {
        std::fs::write(self.home.join("account"), email).unwrap();
        self
    }

    fn play(&self, play: &str) {
        std::fs::write(self.home.join("play"), play).unwrap();
    }

    fn account_file(&self) -> Option<String> {
        std::fs::read_to_string(self.home.join("account")).ok()
    }

    /// How often the fake ran with `args`.
    fn ran(&self, args: &str) -> usize {
        let ran = std::fs::read_to_string(self.home.join("ran")).unwrap_or_default();
        ran.lines().filter(|line| *line == args).count()
    }

    /// Until the fake began to run with `args`.
    async fn runs(&self, args: &str) {
        for _ in 0..400 {
            if self.ran(args) > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("agy {args} never ran");
    }

    async fn family(&self) -> Family {
        let list = ok(self.accounts.list(ListRequest::default()).await);
        list.harnesses.into_iter().next().unwrap()
    }

    async fn account(&self) -> Account {
        self.family().await.accounts.remove(0)
    }

    async fn start(&self) -> Result<SignIn, Refusal> {
        let request = SignInStartRequest {
            harness: "antigravity".into(),
            account: Some("default".into()),
            name: None,
            color: None,
            shape: None,
            browser: None,
            make_default: None,
            client_ref: None,
        };
        self.accounts.start(request).await
    }

    async fn paste(&self, sign_in: &SignIn, code: &str) -> Result<SignIn, Refusal> {
        let request = SignInInputRequest {
            harness: "antigravity".into(),
            login_id: sign_in.login_id.clone(),
            secret_value: code.into(),
            input_as: None,
        };
        self.accounts.input(request).await
    }

    async fn status(&self, sign_in: &SignIn) -> SignIn {
        let request = SignInStatusRequest {
            harness: "antigravity".into(),
            login_id: sign_in.login_id.clone(),
            version: None,
            wait_ms: None,
        };
        ok(self.accounts.status(request).await)
    }

    async fn cancel(&self, sign_in: &SignIn) -> SignInState {
        let request = SignInCancelRequest {
            harness: "antigravity".into(),
            login_id: sign_in.login_id.clone(),
        };
        ok(self.accounts.cancel(request).await).state
    }

    async fn sign_out(&self) -> Result<bool, Refusal> {
        let request = RemoveRequest {
            harness: "antigravity".into(),
            account: "default".into(),
            delete_files: None,
        };
        let answer = self.accounts.remove(request).await?;
        Ok(answer.removed)
    }

    /// The refusal of a code, and what the sign-in is after it.
    async fn refused(&self, code: &str) -> (Refusal, SignInState) {
        let sign_in = ok(self.start().await);
        let Err(refusal) = self.paste(&sign_in, code).await else {
            panic!("{code} was accepted");
        };
        let now = self.status(&sign_in).await.state;
        (refusal, now)
    }
}

#[tokio::test]
async fn a_signed_out_agy_signs_in_with_a_page_and_a_code() {
    let demo = demo("");
    let family = demo.family().await;
    assert_eq!(family.id, "antigravity");
    assert_eq!(family.owner, "provider-antigravity");
    assert!(family.state == FamilyState::SignIn);
    assert!(!family.multi);
    assert_eq!(family.sign_in, [Shape::PasteCode]);
    let can = &family.can;
    assert!(can.sign_out && can.usage);
    assert!(!(can.add || can.set_default || can.update || can.remove || can.rules));
    assert!(can.pin.is_empty());
    assert_eq!(family.accounts.len(), 1);
    assert_eq!(family.accounts[0].state, AccountState::SignedOut);
    assert!(family.accounts[0].usage.is_none());

    let sign_in = ok(demo.start().await);
    assert!(sign_in.state == SignInState::Waiting);
    assert!(sign_in.url.as_deref() == Some(PAGE));
    assert!(sign_in.user_code.is_none());
    // agy's own five minutes, for the clients to show.
    let left = sign_in.expires_at_ms as i64 - provider_antigravity::now_ms();
    assert!((290_000..=300_000).contains(&left), "{left}");

    // The only plan is chosen for the person.
    let done = ok(demo.paste(&sign_in, "4/0Ademo-ok").await);
    assert!(done.state == SignInState::Done);
    let account = done.result.unwrap();
    assert_eq!(account.email.as_deref(), Some("ana@studio.example"));

    let family = demo.family().await;
    assert!(family.state == FamilyState::Ready);
    let account = &family.accounts[0];
    assert_eq!(account.state, AccountState::Ok);
    assert_eq!(account.email.as_deref(), Some("ana@studio.example"));
    assert_eq!(account.usage.as_ref().unwrap().windows.len(), 4);
}

#[tokio::test]
async fn the_address_of_the_last_page_is_a_code_too() {
    let demo = demo("");
    let sign_in = ok(demo.start().await);
    let address =
        "https://antigravity.google/oauth-callback?state=ZGVtbw&code=4/0Ademo-ok&scope=openid";
    let done = ok(demo.paste(&sign_in, address).await);
    assert!(done.state == SignInState::Done);
}

#[tokio::test]
async fn what_is_no_code_stays_here_and_the_link_still_works() {
    let demo = demo("");
    let sign_in = ok(demo.start().await);
    for wrong in ["4/0A demo ok", PAGE] {
        let refusal = demo.paste(&sign_in, wrong).await.err().unwrap();
        assert_eq!(refusal.code, "invalid_code");
        assert!(demo.status(&sign_in).await.state == SignInState::Waiting);
    }
    let done = ok(demo.paste(&sign_in, "4/0Ademo-ok").await);
    assert!(done.state == SignInState::Done);
}

#[tokio::test]
async fn a_code_google_refuses_ends_the_link() {
    for code in ["4/0Ademo-wrong", "4/0Ademo-other-link"] {
        let demo = demo("");
        let (refusal, now) = demo.refused(code).await;
        assert_eq!(refusal.code, "rejected", "{code}");
        assert_eq!(
            refusal.message,
            "Google didn't accept that code. Get a new link and try again."
        );
        assert!(now == SignInState::Failed);
        assert_eq!(demo.account_file(), None);
        // Another one starts at once.
        assert!(ok(demo.start().await).state == SignInState::Waiting);
    }
}

#[tokio::test]
async fn a_refused_code_leaves_the_sign_in_agy_had() {
    let demo = demo("").signed_in("ana@studio.example");
    assert!(demo.account().await.usage.is_some());
    let (refusal, now) = demo.refused("4/0Ademo-wrong").await;
    assert_eq!(refusal.code, "rejected");
    assert!(now == SignInState::Failed);
    let account = demo.account().await;
    assert_eq!(account.state, AccountState::Ok);
    assert_eq!(account.email.as_deref(), Some("ana@studio.example"));
    // The same person's: not read again.
    assert_eq!(account.usage.unwrap().windows.len(), 4);
    assert_eq!(demo.ran("usage --json"), 1);
}

#[tokio::test]
async fn an_agy_that_hangs_dies_or_asks_for_a_choice_fails_the_sign_in() {
    for (code, words) in [
        ("4/0Ademo-hangs", "took too long"),
        ("4/0Ademo-dies", "stopped before it answered"),
        ("4/0Ademo-offline", "can't reach Google"),
        ("4/0Ademo-no-plan", "no Antigravity plan"),
        ("4/0Ademo-two-plans", "has 2 Antigravity plans"),
        // Its question comes in two writes, the first with "(1-1".
        ("4/0Ademo-twelve-plans", "has 12 Antigravity plans"),
        ("4/0Ademo-other-menu", "only a terminal can answer: run `"),
    ] {
        let demo = demo("");
        let (refusal, now) = demo.refused(code).await;
        assert_eq!(refusal.code, "failed", "{code}");
        assert!(
            refusal.message.contains(words),
            "{code}: {}",
            refusal.message
        );
        assert!(
            !refusal.message.contains("4/0A"),
            "{code}: {}",
            refusal.message
        );
        assert!(now == SignInState::Failed);
        assert_eq!(demo.account_file(), None);
    }
}

#[tokio::test]
async fn an_agy_that_hangs_or_dies_before_its_page_fails_the_start() {
    for play in ["silent", "dies"] {
        let demo = demo(play);
        let refusal = demo.start().await.err().unwrap();
        assert_eq!(refusal.code, "failed", "{play}");
    }
}

#[tokio::test]
async fn a_cancel_leaves_the_sign_in_agy_had() {
    let demo = demo("").signed_in("ana@studio.example");
    assert_eq!(demo.account().await.state, AccountState::Ok);
    let sign_in = ok(demo.start().await);
    assert!(sign_in.state == SignInState::Waiting);
    assert!(demo.cancel(&sign_in).await == SignInState::Cancelled);
    let account = demo.account().await;
    assert_eq!(account.state, AccountState::Ok);
    assert_eq!(account.email.as_deref(), Some("ana@studio.example"));
}

#[tokio::test]
async fn a_cancel_changes_nothing_of_a_sign_in_made_at_a_terminal_meanwhile() {
    let demo = demo("").signed_in("ana@studio.example");
    let sign_in = ok(demo.start().await);
    let demo = demo.signed_in("ana@client.example");
    // What the account holds decides, and the result says who.
    assert!(demo.cancel(&sign_in).await == SignInState::Done);
    let result = demo.status(&sign_in).await.result.unwrap();
    assert_eq!(result.email.as_deref(), Some("ana@client.example"));
    assert!(!result.created);
    assert_eq!(demo.account_file().as_deref(), Some("ana@client.example"));
    assert_eq!(demo.ran("login --no-browser"), 1);
    assert_eq!(demo.ran("logout"), 0);
    let family = demo.family().await;
    assert_eq!(family.accounts.len(), 1);
    assert_eq!(
        family.accounts[0].email.as_deref(),
        Some("ana@client.example")
    );
}

#[tokio::test]
async fn signing_in_as_somebody_else_changes_the_account_and_its_usage() {
    let demo = demo("").signed_in("ana@studio.example");
    assert!(demo.account().await.usage.is_some());
    assert_eq!(demo.ran("usage --json"), 1);
    let sign_in = ok(demo.start().await);
    let done = ok(demo.paste(&sign_in, "4/0Ademo-client").await);
    assert!(done.state == SignInState::Done);
    let account = demo.account().await;
    assert_eq!(account.email.as_deref(), Some("ana@client.example"));
    // Read again, less than a minute after ana@studio.example's.
    assert!(account.usage.is_some());
    assert_eq!(demo.ran("usage --json"), 2);
}

#[tokio::test]
async fn an_agy_that_needs_no_sign_in_says_so() {
    let demo = demo("api-key");
    let family = demo.family().await;
    assert!(family.state == FamilyState::Ready);
    let account = &family.accounts[0];
    assert_eq!(account.plan.as_deref(), Some("Gemini API key"));
    assert!(account.usage.is_none());
    // It has no sign-in to end: agy's own words.
    let refusal = demo.sign_out().await.unwrap_err();
    assert_eq!(refusal.code, "failed");
    assert!(
        refusal.message.contains("Gemini API key mode"),
        "{}",
        refusal.message
    );
}

#[tokio::test]
async fn a_sign_in_made_at_a_terminal_shows_with_its_own_usage() {
    let demo = demo("").signed_in("ana@studio.example");
    let first = demo.account().await;
    assert_eq!(first.email.as_deref(), Some("ana@studio.example"));

    let demo = demo.signed_in("ana@client.example");
    // For the seconds a look is believed, all of it is still the first's.
    let still = demo.account().await;
    assert_eq!(still.email, first.email);
    assert_eq!(demo.ran("usage --json"), 1);
    tokio::time::sleep(Duration::from_millis(5_100)).await;
    let second = demo.account().await;
    assert_eq!(second.email.as_deref(), Some("ana@client.example"));
    let read_at = |account: &Account| account.usage.as_ref().unwrap().as_of_ms;
    assert!(read_at(&second) > read_at(&first));
    assert_eq!(demo.ran("usage --json"), 2);
}

#[tokio::test]
async fn a_usage_read_while_somebody_else_signs_in_is_nobodys() {
    let demo = demo("usage-slow").signed_in("ana@studio.example");
    let harness = demo.accounts.harness();
    let place = place();
    let (usage, ()) = tokio::join!(harness.usage(&place), async {
        demo.runs("usage --json").await;
        std::fs::write(demo.home.join("account"), "ana@client.example").unwrap();
    });
    assert!(usage.is_none());
    let identity = harness.identity(&place).await;
    assert_eq!(identity.email.as_deref(), Some("ana@client.example"));
    assert!(harness.usage(&place).await.is_some());
    assert_eq!(demo.ran("usage --json"), 2);
}

#[tokio::test]
async fn a_quota_status_read_before_the_first_look_is_nobodys() {
    let demo = demo("").signed_in("ana@studio.example");
    demo.provider.quota().await.unwrap();
    // Somebody else signs in at a terminal before anyone asked whose it is.
    let demo = demo.signed_in("ana@client.example");
    let account = demo.account().await;
    assert_eq!(account.email.as_deref(), Some("ana@client.example"));
    assert_eq!(account.usage.unwrap().windows.len(), 4);
    assert_eq!(demo.ran("usage --json"), 2);
}

#[tokio::test]
async fn a_usage_read_before_anyone_was_found_is_read_again_for_them() {
    let demo = demo("status-hangs").signed_in("ana@studio.example");
    let harness = demo.accounts.harness();
    let place = place();
    let (usage, ()) = tokio::join!(harness.usage(&place), async {
        demo.runs("login --status").await;
        demo.play("usage-slow");
        demo.runs("usage --json").await;
        std::fs::write(demo.home.join("account"), "ana@client.example").unwrap();
    });
    assert_eq!(usage.unwrap().windows.len(), 4);
    let identity = harness.identity(&place).await;
    assert_eq!(identity.email.as_deref(), Some("ana@client.example"));
    assert_eq!(demo.ran("usage --json"), 2);
}

#[tokio::test]
async fn a_usage_nobody_can_say_whose_it_is_is_not_shown() {
    // Nobody was ever found.
    let nobody = demo("status-offline").signed_in("ana@studio.example");
    let usage = nobody.accounts.harness().usage(&place()).await;
    assert!(usage.is_none());
    assert_eq!(nobody.ran("usage --json"), 1);

    // Ana was: what she had stays, not what was read since.
    let demo = demo("").signed_in("ana@studio.example");
    let harness = demo.accounts.harness();
    let read_at = async || harness.usage(&place()).await.unwrap().as_of_ms;
    let hers = read_at().await;
    demo.play("status-offline");
    demo.provider.forget_quota();
    tokio::time::sleep(Duration::from_millis(5_100)).await;
    assert_eq!(read_at().await, hers);
    assert_eq!(demo.ran("usage --json"), 2);
}

#[tokio::test]
async fn the_quota_status_shows_goes_with_its_account() {
    let demo = demo("").signed_in("ana@studio.example");
    demo.provider.quota().await.unwrap();
    demo.provider.quota().await.unwrap();
    assert_eq!(demo.ran("usage --json"), 1);
    let sign_in = ok(demo.start().await);
    ok(demo.paste(&sign_in, "4/0Ademo-client").await);
    demo.provider.quota().await.unwrap();
    assert_eq!(demo.ran("usage --json"), 2);

    assert!(ok(demo.sign_out().await));
    // `status` reads it again by itself, and finds nobody's.
    let quota = demo.provider.status().await.quota;
    assert!(quota.is_none_or(|quota| quota.groups.is_empty()));
}

#[tokio::test]
async fn a_sign_out_is_what_agy_says_after_it() {
    for (play, words) in [
        ("logout-keeps-it", "still signed in"),
        ("logout-then-hangs", "can't be read"),
    ] {
        let demo = demo(play).signed_in("ana@studio.example");
        let refusal = demo.sign_out().await.unwrap_err();
        assert!(refusal.message.contains(words), "{}", refusal.message);
        demo.accounts.harness().close();
    }
}

#[tokio::test]
async fn a_logout_killed_at_its_limit_is_what_agy_says_after_it() {
    let gone = demo("logout-hangs-after").signed_in("ana@studio.example");
    let kept = demo("logout-hangs").signed_in("ana@studio.example");
    let (gone, kept) = tokio::join!(gone.sign_out(), kept.sign_out());
    assert!(ok(gone));
    let refusal = kept.unwrap_err();
    assert!(refusal.message.contains("timed out"), "{}", refusal.message);
}

#[tokio::test]
async fn signing_out_ends_the_sign_in_also_where_there_is_no_keyring() {
    for play in ["", "no-keyring"] {
        let demo = demo(play).signed_in("ana@studio.example");
        assert_eq!(demo.account().await.state, AccountState::Ok, "{play}");
        assert!(ok(demo.sign_out().await), "{play}");
        assert_eq!(demo.account_file(), None);
        let family = demo.family().await;
        assert!(family.state == FamilyState::SignIn);
        assert!(family.accounts[0].usage.is_none());
        assert!(!ok(demo.sign_out().await), "{play}: twice");
    }
}

#[tokio::test]
async fn a_locked_keyring_is_not_a_signed_out_agy() {
    let demo = demo("keyring-locked");
    let account = demo.account().await;
    assert_ne!(account.state, AccountState::SignedOut);
    // Signing in writes agy's file, which it reads then.
    let sign_in = ok(demo.start().await);
    let done = ok(demo.paste(&sign_in, "4/0Ademo-ok").await);
    assert!(done.state == SignInState::Done);
    // agy removes the file and can't tell what the keyring has.
    let refusal = demo.sign_out().await.unwrap_err();
    assert!(
        refusal.message.contains("failed to unlock"),
        "{}",
        refusal.message
    );
}

#[tokio::test]
async fn a_revoked_sign_in_asks_for_a_new_one_and_no_network_keeps_it() {
    let demo = demo("").signed_in("ana@studio.example");
    assert_eq!(demo.account().await.state, AccountState::Ok);
    // A start and its cancel make the last look old.
    let turned = async |play| {
        demo.play(play);
        let sign_in = ok(demo.start().await);
        demo.cancel(&sign_in).await;
    };
    turned("offline").await;
    let account = demo.account().await;
    assert_eq!(account.state, AccountState::Ok);
    assert_eq!(account.email.as_deref(), Some("ana@studio.example"));
    turned("revoked").await;
    assert_eq!(demo.account().await.state, AccountState::NeedsSignIn);
    // Still the same person's, so is what was read of the usage.
    let usage = demo.accounts.harness().usage(&place()).await.unwrap();
    assert_eq!(usage.windows.len(), 4);
    assert_eq!(demo.ran("usage --json"), 1);
}

#[tokio::test]
async fn a_sign_in_agy_finished_is_done_also_when_nobody_can_check_it() {
    let demo = demo("");
    let sign_in = ok(demo.start().await);
    demo.play("offline");
    let done = ok(demo.paste(&sign_in, "4/0Ademo-ok").await);
    assert!(done.state == SignInState::Done);
    assert_eq!(done.problem.unwrap().code, "unreadable");
    demo.play("");
    assert_eq!(demo.account_file().as_deref(), Some("ana@studio.example"));
}

#[tokio::test]
async fn an_agy_that_does_not_answer_is_unknown_and_holds_nobody_up() {
    let demo = demo("status-hangs");
    let begun = std::time::Instant::now();
    let identity = demo.accounts.harness().identity(&place()).await;
    assert_eq!(identity.held, Held::Unknown);
    // Not the ten seconds the look itself may take.
    assert!(begun.elapsed() < Duration::from_secs(8));
    demo.accounts.harness().close();
}

#[tokio::test]
async fn a_look_is_shared_until_something_is_done_here() {
    let demo = demo("").signed_in("ana@studio.example");
    let harness = demo.accounts.harness();
    let place = place();
    let (one, two) = tokio::join!(harness.identity(&place), harness.identity(&place));
    assert_eq!((one.held, two.held), (Held::SignIn, Held::SignIn));
    assert_eq!(demo.ran("login --status"), 1);
    assert!(ok(demo.sign_out().await));
    assert_eq!(harness.identity(&place).await.held, Held::Nothing);
    assert_eq!(demo.ran("login --status"), 2);
}

#[tokio::test]
async fn an_agy_without_login_is_to_be_updated() {
    let demo = demo("");
    std::fs::write(demo.home.join("version"), "1.5.22").unwrap();
    let refusal = demo.start().await.err().unwrap();
    assert_eq!(refusal.code, "failed");
    assert!(refusal.message.contains("(1.5.22)"), "{}", refusal.message);
    assert!(refusal.message.contains(" update`"), "{}", refusal.message);
    // Its model listing says whether it is signed in.
    let demo = demo.signed_in("ana@studio.example");
    let bin = demo.provider.agent().binary().path;
    demo.provider.redeclare();
    for _ in 0..400 {
        if demo.provider.proof(&bin).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let agy = AgyAccount::new(demo.provider.clone());
    assert_eq!(agy.identity(&place()).await.held, Held::SignIn);
    // It is never run with words it doesn't know.
    let login = ["login --status", "login --no-browser", "logout"];
    assert_eq!(login.map(|args| demo.ran(args)), [0, 0, 0]);
}

#[tokio::test]
async fn an_agy_replaced_since_the_last_look_is_asked_its_version_again() {
    let demo = demo("");
    assert_eq!(demo.account().await.state, AccountState::SignedOut);
    std::fs::write(demo.home.join("version"), "1.5.22").unwrap();
    let bin = demo.provider.agent().binary().path;
    let file = std::fs::File::open(bin).unwrap();
    file.set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    let refusal = demo.start().await.err().unwrap();
    assert!(refusal.message.contains("(1.5.22)"), "{}", refusal.message);
    assert_eq!(demo.ran("login --no-browser"), 0);
}

#[tokio::test]
async fn a_missing_agy_is_to_be_installed() {
    let provider = support::offline_provider("/nowhere/agy");
    let accounts = accounts(&provider);
    let list = ok(accounts.list(ListRequest::default()).await);
    assert!(list.harnesses[0].state == FamilyState::Install);
    let detail = list.harnesses[0].detail.as_deref().unwrap();
    assert!(
        detail.contains("https://antigravity.google/cli/install.sh"),
        "{detail}"
    );
}

#[tokio::test]
async fn usage_read_answers_the_quota_and_why_it_could_not() {
    let demo = demo("").signed_in("ana@studio.example");
    let read = async |refresh| {
        let request = UsageReadRequest {
            harness: Some("antigravity".into()),
            account: Some("default".into()),
            refresh: Some(refresh),
        };
        let answer = ok(demo.accounts.usage_read(request).await);
        answer.harnesses[0].accounts[0].usage.clone().unwrap()
    };
    assert!(read(false).await.error.is_none());
    // `status` shows the same reading: agy ran once.
    demo.provider.status().await;
    assert_eq!(demo.ran("usage --json"), 1);
    let quota = demo.provider.quota().await.unwrap();
    assert_eq!(quota.groups.len(), 2);

    let offline = self::demo("offline").signed_in("ana@studio.example");
    let account = offline.account().await;
    let error = account.usage.unwrap().error.unwrap();
    assert_eq!(error.code, UsageErrorCode::Network);
}

#[tokio::test]
async fn the_owner_registers_internal_functions_and_a_sign_in_lists_the_models_again() {
    let router = Arc::new(std::sync::Mutex::new(Router::default()));
    let engine = Engine::start(router_answers(router.clone())).await;
    let (bin, _home) = fake();
    let iii = engine.worker();
    let provider = Provider::new(iii.clone(), agent(&shared(&bin)));
    provider.register();
    let accounts = accounts(&provider);
    iii_harness_accounts::register(&iii, ACCOUNTS_PREFIX, &accounts);
    follow(&accounts);
    for function in catalog(accounts.harness()) {
        let id = format!("{ACCOUNTS_PREFIX}::accounts::{}", function.name);
        let registered = engine
            .wait_for(|frame| frame["type"] == "registerfunction" && frame["id"] == id)
            .await;
        assert_eq!(registered["metadata"]["internal"], true, "{id}");
    }
    let started = engine
        .invoke(
            "provider::antigravity::accounts::sign_in::start",
            json!({ "harness": "antigravity" }),
        )
        .await
        .unwrap();
    assert_eq!(started["state"], "waiting");
    let before = router.lock().unwrap().registrations.len();
    let done = engine
        .invoke(
            "provider::antigravity::accounts::sign_in::input",
            json!({ "harness": "antigravity", "login_id": started["login_id"], "secret_value": "4/0Ademo-ok" }),
        )
        .await
        .unwrap();
    assert_eq!(done["state"], "done");
    // The signed-in agy's models reach the router without a Check again.
    for _ in 0..400 {
        if router.lock().unwrap().registrations.len() > before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let models = router.lock().unwrap().registrations.last().unwrap()["models"].clone();
    assert!(models.as_array().unwrap().len() > 1, "{models}");
    accounts.shutdown().await;
    provider.close().await;
}

#[test]
fn agents_get_none_of_it() {
    let rules = include_str!("../iii-permissions.yaml");
    assert!(rules.contains("- '!provider::antigravity::accounts::*'"));
}

/// Reads the page out of what the real agy prints, then cancels: never a
/// sign-in to its end. In a container with an empty home:
/// `AGY_BIN=/opt/agy <this test> --ignored --exact the_real_agy_shows_its_page`.
#[tokio::test]
#[ignore = "runs the real agy (AGY_BIN), only with an empty home and no session bus"]
async fn the_real_agy_shows_its_page() {
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    assert!(!home.join(".gemini").exists(), "a home agy never saw");
    assert!(std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none());
    let agy = Antigravity::new(shared(""));
    let provider = Provider::new(IIIClient::new(support::NOWHERE), agy);
    let accounts = Accounts::new(AgyAccount::new(provider));
    let demo = Demo {
        home,
        provider: accounts.harness().provider().clone(),
        accounts,
    };
    let family = demo.family().await;
    assert!(family.state == FamilyState::SignIn);
    let begun = std::time::Instant::now();
    let sign_in = ok(demo.start().await);
    println!("the page came in {:?}", begun.elapsed());
    assert!(sign_in.state == SignInState::Waiting);
    let page = sign_in.url.clone().unwrap();
    assert!(page.starts_with("https://accounts.google.com/o/oauth2/auth?"));
    for part in ["client_id=", "redirect_uri=", "code_challenge=", "&state="] {
        assert!(page.contains(part), "no {part}");
    }
    assert!(!page.contains(char::is_whitespace));
    let refusal = demo.paste(&sign_in, "not a code").await.err().unwrap();
    assert_eq!(refusal.code, "invalid_code");
    let begun = std::time::Instant::now();
    assert!(demo.cancel(&sign_in).await == SignInState::Cancelled);
    println!("agy was gone in {:?}", begun.elapsed());
    assert_eq!(demo.account().await.state, AccountState::SignedOut);
    // Not even its folder, unless it wrote something else there.
    let kept = std::fs::read_dir(demo.home.join(".gemini/antigravity-cli"));
    let mut kept = kept.into_iter().flatten().flatten();
    assert!(!kept.any(|file| file.file_name().to_string_lossy().contains("oauth-token")));
}
