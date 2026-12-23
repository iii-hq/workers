use std::sync::atomic::Ordering;
use std::time::Instant;

use iii_harness_accounts::wire::{
    Account, AccountState, AddRequest, FamilyState, ListRequest, RemoveRequest, SetDefaultRequest,
    SignIn, SignInCancelRequest, SignInStartRequest, SignInState, SignInStatusRequest, WindowKind,
};
use iii_harness_accounts::{Accounts, Clocks, DEFAULT};
use llm_router::types::events::ErrorKind;
use llm_router::types::router::ProviderResolveResponse;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::file::tests::signed_in;
use super::*;
use crate::credential_store::SessionRecord;
use crate::session::tests::{
    FakeLegacy, MemoryStore, STREAM_OK, UNAUTHORIZED, credential, openai, setup, stream_requests,
};
use crate::session::{CredentialSource, SessionError, account_id};

/// Codex has no reason to renew a token for so long.
const LONG: i64 = 10 * 24 * 60 * 60;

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
    let auth = codex_in(root.path(), session);
    Demo {
        root,
        auth,
        store,
        legacy,
    }
}

fn on_computer(root: &Path, session: &Arc<AuthManager>) -> Codex {
    Codex::on_computer(
        Some(root.join("codex")),
        true,
        Some(root.join("accounts")),
        Some(root.join("bin/codex")),
        session.clone(),
    )
}

/// This worker, just started.
fn codex_in(root: &Path, session: Arc<AuthManager>) -> CodexAuth {
    let codex = on_computer(root, &session);
    CodexAuth::new(session, Accounts::new(codex))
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

    /// Its `auth.json`, as a sign-in in a terminal leaves it.
    fn sign_in(&self, account: &str, email: &str, chatgpt: &str) -> String {
        self.write(account, signed_in(email, chatgpt, LONG))
    }

    /// What Codex writes when it is asked to renew.
    fn renews_as(&self, account: &str, auth: Value) {
        std::fs::write(self.home(account).join("renewed"), auth.to_string()).unwrap();
    }

    fn renewals(&self) -> usize {
        let renewals = std::fs::read_to_string(self.root.path().join("bin/renewals"));
        renewals.map_or(0, |renewals| renewals.len())
    }

    /// Somebody signs in through the accounts.
    async fn signs_in(&self, account: &str, email: &str, chatgpt: &str) {
        let auth = signed_in(email, chatgpt, LONG);
        let (_, done) = self.codex_signs_in_and_writes(account, &auth).await;
        assert_eq!(done.state, SignInState::Done);
        assert_eq!(done.result.unwrap().email.as_deref(), Some(email));
    }

    /// How that began and ended.
    async fn codex_signs_in_and_writes(&self, account: &str, auth: &Value) -> (SignIn, SignIn) {
        let sign_in = self.start(Some(account)).await.ok().unwrap();
        let (part, approved) = (
            self.home(account).join("part"),
            self.home(account).join("approved"),
        );
        std::fs::write(&part, auth.to_string()).unwrap();
        std::fs::rename(part, approved).unwrap();
        let ended = self.ended(&sign_in).await;
        (sign_in, ended)
    }

    /// Somebody signs in to the provider, in the console.
    async fn signs_in_to_the_provider(&self, email: &str, chatgpt: &str) {
        let now = crate::now_ms() as u64;
        self.providers(email, chatgpt, Some(now)).await;
    }

    async fn providers(&self, email: &str, chatgpt: &str, signed_in_ms: Option<u64>) {
        let tokens = &signed_in(email, chatgpt, LONG)["tokens"];
        let text = |name: &str| tokens[name].as_str().unwrap().to_string();
        let mut credential = credential(chatgpt, LONG);
        credential.access_token = text("access_token");
        credential.id_token = Some(text("id_token"));
        let record = SessionRecord::connected(credential).since(signed_in_ms);
        *self.store.value.lock().await = Some(record);
    }

    async fn row(&self, account: &str) -> Account {
        let list = self.accounts().list(ListRequest::default()).await.unwrap();
        let mut rows = list.harnesses.into_iter().flat_map(|one| one.accounts);
        rows.find(|row| row.id == account).unwrap()
    }

    /// Who a turn on `account` runs as; `None` while nobody is signed in.
    async fn turn(&self, account: Option<&str>) -> Result<Option<String>, SessionError> {
        let credential = self.auth.on(account).await?.resolve(None).await?;
        Ok(credential.map(|credential| {
            let person = crate::auth::Person::of(&credential.value);
            person.email.expect("an e-mail")
        }))
    }

    async fn is(&self, who: Option<&str>) {
        let person = self.default_person().await.unwrap();
        assert_eq!(person.as_deref(), who);
    }

    /// Who the built-in account is, which its row and every call say alike.
    async fn default_person(&self) -> Result<Option<String>, SessionError> {
        let turn = self.turn(None).await;
        let named = self.turn(Some(DEFAULT)).await;
        match (&turn, &named) {
            (Ok(turn), Ok(named)) => assert_eq!(turn, named),
            (Err(turn), Err(named)) => assert_eq!(turn.code, named.code),
            _ => panic!("two people"),
        }
        let place = self.accounts().place(Some(DEFAULT)).await.unwrap();
        let identity = self.accounts().harness().identity(&place).await;
        match &turn {
            Ok(person) => {
                assert_eq!(&identity.email, person);
                assert_eq!(&self.row(DEFAULT).await.email, person);
                let held = person.as_ref().map_or(Held::Nothing, |_| Held::SignIn);
                assert_eq!(identity.held, held);
            }
            Err(_) => {
                assert_eq!(identity.email, None);
                assert!(matches!(identity.held, Held::Unknown | Held::Refused));
            }
        }
        turn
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

    let auth = signed_in("ana@studio.example", "acc-studio", LONG).to_string();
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
        // Nobody knows what this is: what it said, without its secrets.
        ("odd", "failed", "on hold, see https://example.test/hold?…"),
        ("old", "failed", "update it"),
    ] {
        demo.play(play);
        let refusal = refused(demo.start(None).await);
        assert_eq!(refusal.code, code, "{play}");
        assert!(refusal.message.contains(says), "{}", refusal.message);
        assert_eq!(refusal.next, None);
        assert_eq!(play == "offline", refusal.message.contains("connection"));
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

const ANA: &str = "ana@studio.example";
const BIA: &str = "bia@studio.example";

/// The built-in account is one person: the last who signed in through iii.
#[tokio::test]
async fn the_built_in_account_is_one_person() {
    // Nobody signed in through the accounts: as it always was.
    let demo = demo();
    demo.is(None).await;
    assert_eq!(demo.row(DEFAULT).await.state, AccountState::SignedOut);
    demo.sign_in(DEFAULT, ANA, "acc-ana");
    demo.is(Some(ANA)).await;
    // One of an earlier version says no time.
    demo.providers(BIA, "acc-bia", None).await;
    demo.is(Some(BIA)).await;
    // A sign-in in a terminal is none through iii.
    demo.sign_in(DEFAULT, ANA, "acc-ana");
    demo.is(Some(BIA)).await;
    // On its row is: it takes effect at once, also on another engine's worker
    // and after this one starts again.
    demo.signs_in(DEFAULT, ANA, "acc-ana").await;
    demo.is(Some(ANA)).await;
    let again = codex_in(demo.root.path(), demo.auth.session().clone());
    let turn = again.on(None).await.unwrap().resolve(None).await.unwrap();
    assert_eq!(account_id(&turn.unwrap().value).as_deref(), Some("acc-ana"));
    // Then whoever signs in to the provider later, until one signs in on the
    // row again.
    demo.signs_in_to_the_provider(BIA, "acc-bia").await;
    demo.is(Some(BIA)).await;
    demo.signs_in(DEFAULT, ANA, "acc-ana").await;
    demo.is(Some(ANA)).await;
    // Both the same person.
    demo.signs_in_to_the_provider(ANA, "acc-ana").await;
    demo.is(Some(ANA)).await;
}

#[tokio::test]
async fn a_sign_in_that_did_not_hold_changes_nobody() {
    let demo = demo();
    demo.signs_in_to_the_provider(BIA, "acc-bia").await;
    let ana = signed_in(ANA, "acc-ana", LONG);
    let token = ana["tokens"]["access_token"].as_str().unwrap().to_string();
    let codex = demo.accounts().harness();
    locked(&codex.calls.refused).insert(DEFAULT.into(), token);
    // Codex says it signed in, and there is no sign-in, an API key, or one
    // OpenAI refuses.
    let key = json!({ "auth_mode": "apikey", "OPENAI_API_KEY": "k" });
    for auth in [json!({}), key, ana] {
        let (sign_in, ended) = demo.codex_signs_in_and_writes(DEFAULT, &auth).await;
        // Whom the row shows, not who the CLI's file is.
        assert_eq!(sign_in.email.as_deref(), Some(BIA));
        assert_eq!(ended.state, SignInState::Failed, "{auth}");
        assert_eq!(codex.notes.signed_in().await, None, "{auth}");
        demo.is(Some(BIA)).await;
    }
}

#[tokio::test]
async fn a_sign_out_takes_only_its_own_sign_in() {
    let demo = demo();
    // Out of the CLI, whose person it was: the provider's.
    demo.providers(BIA, "acc-bia", None).await;
    demo.signs_in(DEFAULT, ANA, "acc-ana").await;
    std::fs::remove_file(demo.home(DEFAULT).join("auth.json")).unwrap();
    demo.is(Some(BIA)).await;
    // An API key there is nobody's either.
    demo.write(
        DEFAULT,
        json!({ "auth_mode": "apikey", "OPENAI_API_KEY": "k" }),
    );
    demo.is(Some(BIA)).await;
    // Out of the provider, whose person it is: nobody, as ever.
    demo.sign_in(DEFAULT, ANA, "acc-ana");
    demo.signs_in_to_the_provider(BIA, "acc-bia").await;
    demo.is(Some(BIA)).await;
    demo.auth.session().logout().await.unwrap();
    demo.is(None).await;
    assert_eq!(demo.row(DEFAULT).await.state, AccountState::SignedOut);
    // Out of the provider, while it is the CLI's person: still theirs.
    demo.signs_in(DEFAULT, ANA, "acc-ana").await;
    demo.auth.session().logout().await.unwrap();
    demo.is(Some(ANA)).await;
    // The row itself is never removed.
    assert_eq!(demo.remove(DEFAULT).await.unwrap_err().code, "is_builtin");
}

#[tokio::test]
async fn the_vault_goes_before_the_cli_as_it_did() {
    let demo = demo();
    let vault = signed_in(BIA, "acc-bia", LONG)["tokens"].take();
    *demo.legacy.vault.lock().unwrap() = Some(vault.clone());
    demo.is(Some(BIA)).await;
    demo.sign_in(DEFAULT, ANA, "acc-ana");
    demo.is(Some(BIA)).await;
    demo.signs_in(DEFAULT, ANA, "acc-ana").await;
    demo.is(Some(ANA)).await;
    // A token of the vault's that OpenAI refused.
    let demo = self::demo();
    *demo.legacy.vault.lock().unwrap() = Some(vault.clone());
    let call = demo.auth.on(None).await.unwrap();
    let refused = call.resolve(vault["access_token"].as_str()).await;
    assert_eq!(refused.err().unwrap().code, "auth_expired");
    let row = demo.row(DEFAULT).await;
    assert_eq!(
        (row.state, row.email.as_deref()),
        (AccountState::NeedsSignIn, Some(BIA))
    );
}

/// One that can't be read is never another person.
#[tokio::test]
async fn while_one_cannot_be_read_nobody_runs_as_the_other() {
    let demo = demo();
    let half = || std::fs::write(demo.home(DEFAULT).join("auth.json"), "{ half").unwrap();
    // The CLI's, with nobody else: "try again".
    half();
    let error = demo.default_person().await.unwrap_err();
    assert_eq!(error.error_kind(), ErrorKind::Transient);
    // The CLI's isn't who it is.
    demo.providers(BIA, "acc-bia", None).await;
    demo.is(Some(BIA)).await;
    // The provider's.
    demo.store.fail.store(true, Ordering::SeqCst);
    let error = demo.turn(None).await.unwrap_err();
    assert_eq!(error.error_kind(), ErrorKind::Transient);
    // Its row stays who it was.
    assert_eq!(demo.row(DEFAULT).await.email.as_deref(), Some(BIA));
    demo.store.fail.store(false, Ordering::SeqCst);
    // The CLI's, whose person it is.
    demo.signs_in(DEFAULT, ANA, "acc-ana").await;
    half();
    let error = demo.default_person().await;
    assert_eq!(error.unwrap_err().error_kind(), ErrorKind::Transient);
}

#[tokio::test]
async fn an_api_key_and_a_keyring_are_no_chats_sign_in() {
    let demo = demo();
    demo.add("Studio").await;
    let key = json!({ "auth_mode": "apikey", "OPENAI_API_KEY": "demo-key" });
    demo.write("studio", key.clone());
    demo.write(DEFAULT, key);
    let error = demo.default_person().await.unwrap_err();
    assert_eq!(error.code, "not_signed_in");
    assert!(error.message.contains("is an API key"), "{error}");
    let error = demo.turn(Some("studio")).await.unwrap_err();
    assert!(
        error.message.contains("\"studio\" is an API key"),
        "{error}"
    );
    // Nobody's row says it is ready.
    for account in [DEFAULT, "studio"] {
        assert_eq!(demo.row(account).await.state, AccountState::NeedsSignIn);
    }
    // Who asks for a token has none.
    let token = crate::token::token(&demo.auth, Some("judge-openai"), None).await;
    assert_eq!(token.unwrap().access_token, None);
    // The provider's person has a chat's.
    demo.providers(BIA, "acc-bia", None).await;
    demo.is(Some(BIA)).await;

    let demo = self::demo();
    let settings = "cli_auth_credentials_store = \"keyring\"\n";
    std::fs::write(demo.home(DEFAULT).join("config.toml"), settings).unwrap();
    let error = demo.default_person().await.unwrap_err();
    assert_eq!(error.code, "keyring_unreadable");
    assert_eq!(error.error_kind(), ErrorKind::Permanent);
    assert!(!error.message.contains("ry again"), "{error}");
    let token = crate::token::token(&demo.auth, Some("judge-openai"), None).await;
    assert_eq!(token.unwrap().access_token, None);
}

#[tokio::test]
async fn each_account_has_the_usage_of_its_own_rollouts() {
    let demo = demo();
    demo.add("Studio").await;
    demo.sign_in("studio", ANA, "acc-1");
    demo.sign_in(DEFAULT, BIA, "acc-2");
    // Full, for a long time yet.
    demo.runs_a_session("studio", "a", "100.0");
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

impl Demo {
    /// Codex does something on `account` just now, and is told how much it
    /// used of a week that ends in years.
    fn runs_a_session(&self, account: &str, name: &str, used: &str) {
        let now = chrono::DateTime::from_timestamp_millis(crate::now_ms()).unwrap();
        let now = format!("{now:?}");
        let line = usage::tests::PRO.replace("16.0", used);
        let line = line.replace("1793303337", "4102444800");
        let line = line.replace("2026-10-23T14:26:00.000Z", &now);
        let line = line.replace("2026-10-23T14:26:30.073Z", &now);
        let day = self.home(account).join("sessions/2026/12/21");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join(format!("rollout-{name}.jsonl")), line).unwrap();
    }

    async fn used(&self, account: &str) -> Option<f64> {
        let place = self.accounts().place(Some(account)).await.unwrap();
        let usage = self.accounts().harness().usage(&place).await?;
        Some(usage.windows[0].used_percent)
    }
}

#[tokio::test]
async fn nobody_has_the_usage_of_another() {
    let demo = demo();
    demo.sign_in(DEFAULT, ANA, "team");
    // Seen there before the session.
    assert_eq!(demo.used(DEFAULT).await, None);
    let soon = || tokio::time::sleep(Duration::from_millis(5));
    soon().await;
    demo.runs_a_session(DEFAULT, "a", "10.0");
    assert_eq!(demo.used(DEFAULT).await, Some(10.0));
    // The provider's person is another, of the same workspace.
    demo.providers(BIA, "team", None).await;
    assert_eq!(demo.used(DEFAULT).await, None);
    // The same one.
    demo.providers(ANA, "team", None).await;
    assert_eq!(demo.used(DEFAULT).await, Some(10.0));
    *demo.store.value.lock().await = None;
    // Another in the CLI's file, whoever wrote it.
    soon().await;
    demo.sign_in(DEFAULT, BIA, "acc-bia");
    assert_eq!(demo.used(DEFAULT).await, None);
    soon().await;
    demo.runs_a_session(DEFAULT, "b", "20.0");
    assert_eq!(demo.used(DEFAULT).await, Some(20.0));
    // A renewed token is no other person.
    demo.write(DEFAULT, signed_in(BIA, "acc-bia", 2 * LONG));
    assert_eq!(demo.used(DEFAULT).await, Some(20.0));
    // Who signs in begins without any, also when they were there.
    demo.signs_in(DEFAULT, BIA, "acc-bia").await;
    assert_eq!(demo.used(DEFAULT).await, None);
}

/// The list keeps a reading for a while, but not over a change of person.
#[tokio::test]
async fn the_same_e_mail_in_another_workspace_is_somebody_else() {
    let demo = demo();
    demo.add("Studio").await;
    let shown = || async {
        let row = demo.row("studio").await;
        assert_eq!(row.email.as_deref(), Some(ANA));
        assert_eq!(row.organization, None);
        let used = row.usage.map(|usage| usage.windows[0].used_percent);
        (row.state, used)
    };
    demo.sign_in("studio", ANA, "ws-one");
    demo.runs_a_session("studio", "a", "100.0");
    assert_eq!(shown().await, (AccountState::AtLimit, Some(100.0)));
    // In a terminal, a moment later.
    tokio::time::sleep(Duration::from_millis(5)).await;
    demo.sign_in("studio", ANA, "ws-two");
    assert_eq!(shown().await, (AccountState::Ok, None));
    // So it is with the provider's own sign-in.
    demo.providers(ANA, "ws-one", None).await;
    let place = demo.accounts().place(Some(DEFAULT)).await.unwrap();
    let identity = demo.accounts().harness().identity(&place).await;
    assert_eq!(identity.workspace.as_deref(), Some("ws-one"));
    let list = demo.accounts().list(ListRequest::default()).await.unwrap();
    assert!(!serde_json::to_string(&list).unwrap().contains("ws-"));
}

// ── the credential of a call ──

/// Whoever never signs in through the accounts.
#[tokio::test]
async fn without_an_account_a_call_runs_as_it_always_did() {
    let demo = demo();
    // The CLI's sign-in is the last resort.
    demo.sign_in(DEFAULT, ANA, "acc-1");
    for account in [
        json!({}),
        json!({ "account": "" }),
        json!({ "account": " global " }),
    ] {
        let account = requested_account(Some(&account));
        assert_eq!(demo.runs_on(account).await.unwrap(), "acc-1");
    }
    let vault = signed_in(BIA, "acc-vault", LONG)["tokens"].take();
    *demo.legacy.vault.lock().unwrap() = Some(vault);
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-vault");
    *demo.store.value.lock().await = Some(SessionRecord::connected(credential("acc-own", 3600)));
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-own");
    // Once signed out nobody else is asked.
    demo.auth.session().logout().await.unwrap();
    let nobody = demo.auth.on(None).await.unwrap().resolve(None).await;
    assert!(nobody.unwrap().is_none());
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
}

/// A call that names no account runs on nobody but the default one.
#[tokio::test]
async fn while_the_list_cannot_be_read_no_call_guesses_whose_it_is() {
    let demo = demo();
    demo.add("Studio").await;
    demo.add("Client").await;
    demo.sign_in(DEFAULT, ANA, "acc-1");
    demo.sign_in("studio", ANA, "acc-studio");
    demo.default_is("studio").await;
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-studio");
    let list = demo.root.path().join("accounts/accounts.json");
    let text = std::fs::read(&list).unwrap();
    std::fs::write(&list, "{ half").unwrap();
    // The default one as this worker knows it.
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-studio");
    assert_eq!(demo.runs_on(Some(DEFAULT)).await.unwrap(), "acc-1");
    // One that just started doesn't: the CLI's own may be another person.
    let again = |demo: Demo| Demo {
        auth: codex_in(demo.root.path(), demo.auth.session().clone()),
        ..demo
    };
    let demo = again(demo);
    for account in [None, Some("studio")] {
        let error = demo.runs_on(account).await.unwrap_err();
        assert_eq!(error.code, "accounts_unavailable");
        assert_eq!(error.error_kind(), ErrorKind::Transient);
    }
    let token = || crate::token::token(&demo.auth, Some("judge-openai"), None);
    assert_eq!(token().await.err().unwrap().code, "accounts_unavailable");
    assert_eq!(demo.runs_on(Some(DEFAULT)).await.unwrap(), "acc-1");
    std::fs::write(&list, &text).unwrap();
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-studio");
    assert!(token().await.unwrap().access_token.is_some());
    // The built-in one, when that is what the list said last.
    demo.default_is(DEFAULT).await;
    std::fs::write(&list, "{ half").unwrap();
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-1");
    // And when no other can be, as the CLI's own folder is among theirs.
    std::fs::write(&list, &text).unwrap();
    std::fs::remove_dir_all(demo.home(DEFAULT)).unwrap();
    std::os::unix::fs::symlink(demo.home("client"), demo.home(DEFAULT)).unwrap();
    demo.sign_in(DEFAULT, ANA, "acc-1");
    let demo = again(demo);
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-1");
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
    demo.write("studio", signed_in("ana@studio.example", "acc-1", LONG + 1));
    let fresh = call.resolve(Some(&token)).await.unwrap().unwrap();
    assert!(call.renewed(&fresh));
    assert_eq!(state().await, AccountState::Ok);
    let token = crate::config::extract_access_token(&fresh.value).unwrap();
    let error = call.resolve(Some(&token)).await.err().unwrap();
    assert_eq!(error.error_kind(), ErrorKind::AuthExpired);
    assert_eq!(state().await, AccountState::NeedsSignIn);
    assert!(demo.runs_on(Some("studio")).await.is_err());
    demo.write("studio", signed_in("ana@studio.example", "acc-1", LONG + 2));
    assert_eq!(state().await, AccountState::Ok);
    assert!(demo.runs_on(Some("studio")).await.is_ok());

    // The built-in one's doesn't come back by another way, though its person
    // signed in to the provider too.
    demo.signs_in(DEFAULT, ANA, "acc-1").await;
    demo.providers(ANA, "acc-1", None).await;
    let call = demo.auth.on(None).await.unwrap();
    let first = call.resolve(None).await.unwrap().unwrap();
    assert_eq!(first.source, CredentialSource::Local);
    let token = crate::config::extract_access_token(&first.value).unwrap();
    let error = call.resolve(Some(&token)).await.err().unwrap();
    assert_eq!(error.code, "auth_expired");
    assert!(
        error
            .message
            .starts_with("Codex's sign-in on this computer")
    );
    for account in [None, Some(DEFAULT)] {
        assert!(demo.runs_on(account).await.is_err());
    }
    assert_eq!(demo.row(DEFAULT).await.state, AccountState::NeedsSignIn);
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
}

/// Somebody else signs in before OpenAI refuses the token: what began isn't
/// theirs, though a workspace has one ChatGPT account for all of its people.
#[tokio::test]
async fn nothing_goes_on_as_another_person() {
    let demo = demo();
    demo.add("Studio").await;
    demo.sign_in("studio", ANA, "team");
    demo.default_is("studio").await;
    let http = reqwest::Client::new();
    for (email, chatgpt) in [(ANA, "team"), (BIA, "team"), (ANA, "own")] {
        let same = (email, chatgpt) == (ANA, "team");
        let later = signed_in(email, chatgpt, LONG + 100);
        let auth = demo.home("studio").join("auth.json");
        let signs_in = {
            let later = later.to_string();
            move || std::fs::write(&auth, &later).unwrap()
        };
        let began = || async {
            demo.sign_in("studio", ANA, "team");
            demo.auth.on(None).await.unwrap()
        };
        let changed = |text: &str| {
            let changed = text.contains("Codex account changed. Send the request again.");
            assert_eq!(changed, !same, "{email} {chatgpt}: {text}");
        };
        let replies = || vec![UNAUTHORIZED, STREAM_OK];

        let turn = began().await;
        assert!(turn.resolve(None).await.unwrap().is_some());
        signs_in();
        let (events, requests) = stream_requests(turn, replies()).await;
        assert_eq!(requests.len(), if same { 2 } else { 1 });
        changed(&serde_json::to_string(&events).unwrap());

        let image = began().await;
        let (api_url, requests) = openai(replies(), signs_in.clone()).await;
        let settings = ProviderResolveResponse {
            configured: false,
            source: llm_router::types::router::CredentialSource::None,
            credential: None,
            api_url: Some(api_url),
            max_tokens: None,
        };
        let image = crate::image::request(&http, &image, &settings, "gpt-6", &json!({})).await;
        changed(&image.map_or_else(|error| error.to_string(), |_| String::new()));
        assert_eq!(requests.lock().await.len(), if same { 2 } else { 1 });

        let catalog = began().await;
        let (api_url, requests) = openai(replies(), signs_in.clone()).await;
        let settings = ProviderResolveResponse {
            api_url: Some(api_url),
            ..settings
        };
        // No catalog is in that reply, for whomever it is.
        let error = crate::discovery::catalog(&http, &catalog, &settings).await;
        changed(&error.err().unwrap().to_string());
        assert_eq!(requests.lock().await.len(), if same { 2 } else { 1 });

        // The judge sends its calls itself, and says which token was refused.
        demo.sign_in("studio", ANA, "team");
        let judge = Some("judge-openai");
        let token = async |rejected: Option<&str>| {
            let token = crate::token::token(&demo.auth, judge, rejected).await;
            token.map(|token| token.access_token.unwrap())
        };
        let first = token(None).await.unwrap();
        signs_in();
        let now = later["tokens"]["access_token"].as_str().unwrap();
        match token(Some(&first)).await {
            Ok(fresh) => assert!(same && fresh == now),
            Err(error) => {
                assert_eq!(error.code, "account_changed");
                changed(&error.message);
            }
        }
        assert_eq!(token(None).await.unwrap(), now);
    }
}

/// A sign-in that ends while somebody asks who the account is.
#[tokio::test]
async fn nobody_is_who_the_account_was_before() {
    let demo = demo();
    demo.signs_in(DEFAULT, ANA, "team").await;
    // The provider's own session takes its time.
    let store = demo.store.value.lock().await;
    let turn = demo.turn(None);
    let bia = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        demo.sign_in(DEFAULT, BIA, "team");
        demo.accounts().harness().notes.just_signed_in().await;
        drop(store);
    };
    let (turn, ()) = tokio::join!(turn, bia);
    assert_eq!(turn.unwrap().as_deref(), Some(BIA));
}

// ── a sign-in Codex renews ──

#[tokio::test]
async fn codex_renews_a_sign_in_that_ran_out() {
    let demo = demo();
    demo.add("Studio").await;
    demo.write("studio", signed_in(ANA, "acc-1", -5));
    demo.renews_as("studio", signed_in(ANA, "acc-1", LONG));
    // Two at once: one renews, and the other waits for it.
    let run = || demo.runs_on(Some("studio"));
    let (one, other) = tokio::join!(run(), run());
    assert_eq!(
        (one.unwrap(), other.unwrap()),
        ("acc-1".into(), "acc-1".into())
    );
    assert_eq!(demo.renewals(), 1);
    let calls = std::fs::read_to_string(demo.root.path().join("bin/calls")).unwrap();
    let home = demo.home("studio");
    let calls: Vec<&str> = calls.lines().collect();
    let args = ["app-server", "-c", "cli_auth_credentials_store=\"file\""];
    assert_eq!((calls[0], &calls[1..]), (home.to_str().unwrap(), &args[..]));
    // Once an hour at most, also when this worker starts again.
    demo.write("studio", signed_in(ANA, "acc-1", -4));
    demo.renews_as("studio", signed_in(ANA, "acc-1", LONG + 1));
    let auth = codex_in(demo.root.path(), demo.auth.session().clone());
    let demo = Demo { auth, ..demo };
    let error = demo.runs_on(Some("studio")).await.unwrap_err();
    assert_eq!(error.code, "auth_expired");
    assert!(error.message.contains("\"studio\" has expired"), "{error}");
    assert_eq!(demo.renewals(), 1);
    // Another account's hour is its own; here Codex has nothing new.
    demo.add("Client").await;
    demo.sign_in("client", BIA, "acc-2");
    let call = demo.auth.on(Some("client")).await.unwrap();
    let now = call.resolve(None).await.unwrap().unwrap();
    let token = crate::config::extract_access_token(&now.value);
    let error = call.resolve(token.as_deref()).await.err().unwrap();
    assert!(error.message.contains("\"client\" was refused"), "{error}");
    assert_eq!(demo.renewals(), 2);
}

#[tokio::test]
async fn a_token_in_its_last_day_is_renewed_behind_a_turn() {
    let demo = demo();
    demo.sign_in(DEFAULT, ANA, "acc-1");
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-1");
    let old = demo.write(DEFAULT, signed_in(ANA, "acc-1", 3600));
    demo.renews_as(DEFAULT, signed_in(ANA, "acc-1", LONG));
    let auth = demo.home(DEFAULT).join("auth.json");
    let read = || std::fs::read_to_string(&auth).unwrap();
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-1");
    let until = Instant::now() + Duration::from_secs(10);
    while read() == old {
        assert!(Instant::now() < until, "nobody renewed it");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(demo.renewals(), 1);

    // Not the CLI's while the account is the provider's person.
    let demo = self::demo();
    demo.write(DEFAULT, signed_in(ANA, "acc-1", 3600));
    demo.providers(BIA, "acc-bia", None).await;
    assert_eq!(demo.runs_on(None).await.unwrap(), "acc-bia");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(demo.renewals(), 0);
}

#[tokio::test]
async fn a_renewal_takes_its_time_and_no_more() {
    let demo = demo();
    demo.add("Studio").await;
    demo.write("studio", signed_in(ANA, "acc-1", -5));
    let mut codex = on_computer(demo.root.path(), demo.auth.session());
    codex.renew_within = Duration::from_millis(300);
    let auth = CodexAuth::new(demo.auth.session().clone(), Accounts::new(codex));
    let demo = Demo { auth, ..demo };
    demo.play("hangs");
    let began = Instant::now();
    let error = demo.runs_on(Some("studio")).await.unwrap_err();
    assert_eq!(error.code, "auth_expired");
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(demo.renewals(), 1);
    // Nothing of it is left on the account.
    let until = Instant::now() + Duration::from_secs(10);
    while runs_on(&demo.home("studio"), "codex", false) != Runs::Nothing {
        assert!(Instant::now() < until, "it is still there");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// OpenAI may have taken the refresh token already: what it gives for it is
/// lost with a Codex that is ended before it wrote it down.
#[tokio::test]
async fn a_renewal_is_not_cut_short() {
    let demo = demo();
    demo.add("Studio").await;
    let old = demo.write("studio", signed_in(ANA, "acc-1", -5));
    demo.renews_as("studio", signed_in(ANA, "acc-1", LONG));
    let mut codex = on_computer(demo.root.path(), demo.auth.session());
    codex.renew_within = Duration::from_millis(300);
    let short = Clocks {
        act: Duration::from_millis(500),
        alone: Duration::from_millis(500),
        ..Clocks::default()
    };
    let accounts = Accounts::with_clocks(codex, short);
    let auth = CodexAuth::new(demo.auth.session().clone(), accounts);
    let demo = Demo { auth, ..demo };
    // Longer than one that answered has to go.
    demo.play("late7");
    let began = Instant::now();
    // The turn waits as long as it does, and is told to try again, like one
    // that begins meanwhile.
    for _ in 0..2 {
        let error = demo.runs_on(Some("studio")).await.unwrap_err();
        assert_eq!(error.error_kind(), ErrorKind::Transient, "{error}");
        assert!(error.message.contains("still renewing"), "{error}");
    }
    // A sign-in and a removal are told why they wait.
    let (start, remove) = tokio::join!(demo.start(Some("studio")), demo.remove("studio"));
    for refusal in [refused(start), remove.unwrap_err()] {
        assert_eq!(refusal.code, "busy");
        let why = "Codex is still renewing its sign-in";
        assert!(refusal.message.contains(why), "{}", refusal.message);
    }
    let auth = demo.home("studio").join("auth.json");
    assert_eq!(std::fs::read_to_string(&auth).unwrap(), old, "too late");
    while demo.runs_on(Some("studio")).await.is_err() {
        assert!(began.elapsed() < Duration::from_secs(60), "it is lost");
    }
    assert!(began.elapsed() > Duration::from_secs(7));
    assert_eq!(demo.renewals(), 1);
    assert!(demo.remove("studio").await.unwrap());
}

#[tokio::test]
async fn a_worker_that_stops_lets_codex_finish_first() {
    let demo = demo();
    demo.add("Studio").await;
    let old = demo.write("studio", signed_in(ANA, "acc-1", -5));
    demo.renews_as("studio", signed_in(ANA, "acc-1", LONG));
    demo.play("late1");
    let began = Instant::now();
    let turn = async { demo.runs_on(Some("studio")).await };
    let stop = async {
        while demo.renewals() == 0 {
            assert!(began.elapsed() < Duration::from_secs(60), "it never began");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let stopping = Instant::now();
        demo.accounts().shutdown().await;
        stopping.elapsed()
    };
    let (_, took) = tokio::join!(turn, stop);
    let auth = std::fs::read_to_string(demo.home("studio").join("auth.json")).unwrap();
    assert!(auth != old, "it is lost");
    // Codex is told at once, not when the worker has waited for long enough.
    assert!(took < Duration::from_secs(15), "{took:?}");
}

/// Also when its conversation ended before, and its input with it: then it
/// has as long as ever to go, up to when the worker stops.
#[tokio::test]
async fn a_worker_that_stops_after_codex_was_told_to_go_leaves_it_to() {
    let demo = demo();
    demo.add("Studio").await;
    let old = demo.write("studio", signed_in(ANA, "acc-1", -5));
    demo.renews_as("studio", signed_in(ANA, "acc-1", LONG));
    let mut codex = on_computer(demo.root.path(), demo.auth.session());
    codex.renew_within = Duration::from_millis(300);
    codex.on_stop = Duration::from_secs(1);
    let auth = CodexAuth::new(demo.auth.session().clone(), Accounts::new(codex));
    let demo = Demo { auth, ..demo };
    demo.play("late6");
    let turn = async { demo.runs_on(Some("studio")).await };
    let stop = async {
        tokio::time::sleep(Duration::from_millis(1300)).await;
        let stopping = Instant::now();
        demo.accounts().shutdown().await;
        stopping.elapsed()
    };
    let (_, took) = tokio::join!(turn, stop);
    // It isn't waited for past the worker's own end,
    assert!(took < Duration::from_secs(3), "{took:?}");
    let auth = demo.home("studio").join("auth.json");
    assert_eq!(std::fs::read_to_string(&auth).unwrap(), old);
    // and it isn't ended.
    let until = Instant::now() + Duration::from_secs(20);
    while std::fs::read_to_string(&auth).unwrap() == old {
        assert!(Instant::now() < until, "it is lost");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Nor begun by a worker that stops, an hour later.
    demo.write("studio", signed_in(ANA, "acc-1", -4));
    let asked = demo.root.path().join("accounts/studio.renewal.json");
    std::fs::remove_file(asked).unwrap();
    let place = demo.accounts().place(Some("studio")).await.unwrap();
    let AuthFile::ChatGpt(now) = file::read(&demo.home("studio")).await else {
        panic!("it is signed in")
    };
    let asked = renew::ask_the_cli(demo.accounts(), &place, now.token()).await;
    assert_eq!((asked, demo.renewals()), ("this worker stops", 1));
}

#[tokio::test]
async fn a_codex_that_runs_all_day_is_not_looked_for_on_each_turn() {
    let demo = demo();
    demo.add("Studio").await;
    demo.write("studio", signed_in(ANA, "acc-1", 3600));
    demo.renews_as("studio", signed_in(ANA, "acc-1", LONG));
    let mut codex = std::process::Command::new(program(demo.root.path(), "codex-runs"));
    codex.env("CODEX_HOME", demo.home("studio"));
    let codex = Running::on(&demo.home("studio"), codex, true).await;
    let turns = || async {
        for _ in 0..3 {
            assert_eq!(demo.runs_on(Some("studio")).await.unwrap(), "acc-1");
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    turns().await;
    drop(codex);
    // It is gone, and nobody looks again yet.
    turns().await;
    assert_eq!(demo.renewals(), 0);
    // A few minutes later.
    locked(&demo.accounts().harness().tried)
        .values_mut()
        .for_each(|at| *at -= renew::AGAIN);
    turns().await;
    assert_eq!(demo.renewals(), 1);
}

#[tokio::test]
async fn nothing_renews_what_a_codex_runs_on() {
    let demo = demo();
    demo.add("Studio").await;
    let user = demo.root.path();
    let runs = program(user, "codex-runs");
    std::os::unix::fs::symlink(demo.home(DEFAULT), user.join(".codex")).unwrap();
    for (account, name, folder) in [
        ("studio", "CODEX_HOME", demo.home("studio")),
        // One nobody told where its folder is.
        (DEFAULT, "HOME", user.to_path_buf()),
    ] {
        demo.write(account, signed_in(ANA, "acc-1", -5));
        demo.renews_as(account, signed_in(ANA, "acc-1", LONG));
        let mut running = std::process::Command::new(&runs);
        running.env_remove("CODEX_HOME").env(name, folder);
        let running = Running::on(&demo.home(account), running, true).await;
        assert!(demo.runs_on(Some(account)).await.is_err());
        assert_eq!(demo.renewals(), 0, "{account}");
        drop(running);
    }
    // It was never asked: nothing waits for an hour. A shell somebody opened
    // on the account renews nothing.
    let mut shell = std::process::Command::new(program(user, "shell"));
    shell.env("CODEX_HOME", demo.home("studio"));
    let shell = Running::on(&demo.home("studio"), shell, false).await;
    assert_eq!(demo.runs_on(Some("studio")).await.unwrap(), "acc-1");
    assert_eq!(demo.renewals(), 1);
    drop(shell);
    // Nor is it asked for what is there by now.
    demo.sign_in(DEFAULT, ANA, "acc-1");
    let place = demo.accounts().place(Some(DEFAULT)).await.unwrap();
    let renewed = renew::renew(demo.accounts(), &place, Some("an-older-token".into())).await;
    assert!(renewed.is_ok());
    assert_eq!(demo.renewals(), 1);
}

// ── what runs on an account ──

/// A program that waits until nobody speaks to it any more, signed as Codex is
/// where that matters: macOS shows no environment of the system's own.
fn program(folder: &Path, name: &str) -> PathBuf {
    use std::io::Write;
    let path = folder.join(name);
    let mut cc = std::process::Command::new("cc");
    cc.args(["-x", "c", "-", "-o"]).arg(&path);
    let mut cc = cc.stdin(std::process::Stdio::piped()).spawn().unwrap();
    let code = b"#include <unistd.h>\nint main(void) { char c; return (int)read(0, &c, 1); }\n";
    cc.stdin.take().unwrap().write_all(code).unwrap();
    assert!(cc.wait().unwrap().success());
    signed(&path, "runtime");
    path
}

fn signed(path: &Path, options: &str) {
    if cfg!(target_os = "macos") {
        let mut codesign = std::process::Command::new("codesign");
        codesign.args(["--force", "--sign", "-", "--options", options]);
        assert!(codesign.arg(path).output().unwrap().status.success());
    }
}

/// A process that ends with this.
struct Running(std::process::Child);

impl Running {
    /// Once it is seen to run on `home`: it has its environment when it runs
    /// its program.
    async fn on(home: &Path, mut command: std::process::Command, codex: bool) -> Self {
        command.stdin(std::process::Stdio::piped());
        let running = Self(command.spawn().unwrap());
        let until = Instant::now() + Duration::from_secs(10);
        while runs_on(home, "codex", codex) != Runs::Something {
            assert!(Instant::now() < until, "it is not seen");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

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
    let mut codex = std::process::Command::new(program(demo.root.path(), "anything"));
    codex.env("CODEX_HOME", &link);
    let codex = Running::on(&home, codex, false).await;
    let refusal = demo.remove("studio").await;
    drop(codex);
    assert_eq!(refusal.unwrap_err().code, "in_use");
    assert!(home.join("auth.json").exists());
    assert!(demo.remove("studio").await.unwrap());
    assert!(!home.exists());
    let error = demo.runs_on(Some("studio")).await.unwrap_err();
    assert_eq!(error.code, "unknown_account");
}

/// Whose program can't be told where it runs may run on any account.
#[tokio::test]
async fn nobody_is_sure_of_what_hides_its_folder() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::process::CommandExt;
    let demo = demo();
    demo.add("Studio").await;
    demo.write("studio", signed_in(ANA, "acc-1", -5));
    demo.renews_as("studio", signed_in(ANA, "acc-1", LONG));
    let mut codex = on_computer(demo.root.path(), demo.auth.session());
    // Not a name another test looks for at this moment.
    codex.named = String::leak(format!("w{}-", std::process::id()));
    let named = codex.named;
    let auth = CodexAuth::new(demo.auth.session().clone(), Accounts::new(codex));
    let demo = Demo { auth, ..demo };

    let hidden = program(demo.root.path(), &format!("{named}x"));
    signed(&hidden, "restrict");
    let mut command = std::process::Command::new(&hidden);
    command.stdin(std::process::Stdio::piped());
    let home = demo.home("studio");
    if std::fs::metadata(&hidden).unwrap().uid() == 0 {
        // Nothing hides from root but, in a container, what is somebody
        // else's, who has no way into the folder.
        let open = PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(demo.root.path(), open).unwrap();
        let _codex = Running(command.uid(65534).spawn().unwrap());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(runs_on(&home, named, false), Runs::Nothing);
        return;
    }
    // Linux shows none of a program its user can't read.
    std::fs::set_permissions(&hidden, PermissionsExt::from_mode(0o111)).unwrap();
    let mut codex = Running(command.env("CODEX_HOME", &home).spawn().unwrap());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(runs_on(&home, named, false), Runs::Unknown);
    let refusal = demo.remove("studio").await.unwrap_err();
    assert_eq!(refusal.code, "in_use");
    assert!(
        refusal.message.contains("can't tell"),
        "{}",
        refusal.message
    );
    assert!(home.join("auth.json").exists());
    assert!(demo.runs_on(Some("studio")).await.is_err());
    assert_eq!(demo.renewals(), 0);

    // One that ended is on nothing, although nobody asked how it ended.
    codex.0.kill().unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while runs_on(&home, named, false) != Runs::Nothing {
        assert!(Instant::now() < until, "it is still there");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(demo.remove("studio").await.unwrap());
    assert!(!home.exists());
}

#[tokio::test]
async fn a_user_with_no_home_folder_has_the_providers_own_session() {
    let demo = demo();
    let (session, store, _, _) = setup();
    *store.value.lock().await = Some(SessionRecord::connected(credential("acc-own", 3600)));
    let program = demo.root.path().join("bin/codex");
    let codex = Codex::on_computer(None, false, None, Some(program), session.clone());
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

#[test]
fn codex_is_where_it_is_said_to_be_or_on_the_path() {
    let root = tempfile::tempdir().unwrap();
    let folder = |name: &str| root.path().join(name);
    for name in ["one", "two"] {
        std::fs::create_dir(folder(name)).unwrap();
    }
    let program = folder("two").join("codex");
    std::fs::write(&program, "").unwrap();
    let folders = || ["relative".into(), folder("one"), folder("two")];
    let found = |set: Option<&Path>| program_in(set.map(Path::to_path_buf), folders());
    assert_eq!(found(None).as_deref(), Some(program.as_path()));
    let other = folder("one").join("my-codex");
    // It isn't there: what is on the path does.
    assert_eq!(found(Some(&other)).as_deref(), Some(program.as_path()));
    assert_eq!(found(Some(Path::new(""))), found(None));
    assert_eq!(found(Some(&folder("one"))), found(None));
    std::fs::write(&other, "").unwrap();
    assert_eq!(found(Some(&other)), Some(other));
    assert_eq!(program_in(None, [folder("one")]), None);
}

// ── where Codex runs on an account (harness-hub W8) ──

async fn home_of(demo: &Demo, account: Option<&str>) -> Result<home::HomeResponse, Refusal> {
    let request = home::HomeRequest {
        account: account.map(str::to_string),
    };
    home::home(demo.accounts(), request).await
}

#[tokio::test]
async fn an_account_runs_in_its_own_folder_and_none_runs_in_another() {
    let demo = demo();
    demo.add("Studio").await;
    let studio = home_of(&demo, Some("studio")).await.unwrap();
    assert_eq!(studio.account, "studio");
    assert!(!studio.builtin);
    let folder = demo.home("studio").display().to_string();
    assert_eq!(studio.codex_home.as_deref(), Some(folder.as_str()));
    // The default account is a pointer (D125): what names none runs there.
    assert_eq!(home_of(&demo, None).await.unwrap().account, DEFAULT);
    demo.sign_in("studio", "ana@studio.example", "acc-1");
    demo.default_is("studio").await;
    assert_eq!(home_of(&demo, None).await.unwrap(), studio);
    assert_eq!(home_of(&demo, Some("global")).await.unwrap(), studio);
    // The built-in one, told where it is (`CODEX_HOME` set for this worker).
    let builtin = home_of(&demo, Some(DEFAULT)).await.unwrap();
    let own = demo.home(DEFAULT).display().to_string();
    assert_eq!((builtin.builtin, builtin.codex_home), (true, Some(own)));

    // Never another account's folder, nor the built-in one's.
    assert_eq!(
        home_of(&demo, Some("client")).await.unwrap_err().code,
        "unknown_account"
    );
    std::fs::remove_dir_all(demo.home("studio")).unwrap();
    let gone = home_of(&demo, Some("studio")).await.unwrap_err();
    assert_eq!(gone.code, "failed");
    assert!(gone.message.contains("no folder"), "{}", gone.message);
}

#[tokio::test]
async fn the_built_in_account_nothing_points_elsewhere_leaves_codex_home_out() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("codex")).unwrap();
    let (session, ..) = setup();
    let codex = Codex::on_computer(
        Some(root.path().join("codex")),
        false,
        Some(root.path().join("accounts")),
        None,
        session,
    );
    let accounts = Accounts::new(codex);
    let builtin = home::home(&accounts, home::HomeRequest::default())
        .await
        .unwrap();
    assert_eq!((builtin.account.as_str(), builtin.builtin), (DEFAULT, true));
    assert_eq!(builtin.codex_home, None);
}

#[tokio::test]
async fn an_added_account_gets_the_persons_settings_once_and_never_a_sign_in() {
    let demo = demo();
    let own = demo.home(DEFAULT);
    std::fs::write(own.join("config.toml"), "model = \"gpt-demo\"\n").unwrap();
    std::fs::write(own.join("AGENTS.md"), "# Demo instructions\n").unwrap();
    std::fs::create_dir_all(own.join("prompts")).unwrap();
    std::fs::create_dir_all(own.join("sessions/2026/12/22")).unwrap();
    std::fs::write(own.join("history.jsonl"), "{}\n").unwrap();
    demo.sign_in(DEFAULT, "ana@studio.example", "acc-1");
    demo.add("Studio").await;
    let studio = demo.home("studio");
    std::fs::write(studio.join("AGENTS.md"), "# Studio's own\n").unwrap();

    home_of(&demo, Some("studio")).await.unwrap();
    for name in ["config.toml", "prompts"] {
        let to = std::fs::read_link(studio.join(name)).unwrap();
        assert_eq!(to, own.join(name), "{name}");
    }
    // What the account has stays its own; what isn't the person's settings
    // never comes.
    assert_eq!(
        std::fs::read_to_string(studio.join("AGENTS.md")).unwrap(),
        "# Studio's own\n"
    );
    for never in ["auth.json", "sessions", "history.jsonl", "skills", "rules"] {
        assert!(
            std::fs::symlink_metadata(studio.join(never)).is_err(),
            "{never}"
        );
    }
    // Once: what the person takes out stays out.
    std::fs::remove_file(studio.join("prompts")).unwrap();
    home_of(&demo, Some("studio")).await.unwrap();
    assert!(std::fs::symlink_metadata(studio.join("prompts")).is_err());

    // Removed with its files: the links go, never what they point at.
    assert!(demo.remove("studio").await.unwrap());
    assert!(!studio.exists());
    assert_eq!(
        std::fs::read_to_string(own.join("config.toml")).unwrap(),
        "model = \"gpt-demo\"\n"
    );
    assert!(own.join("prompts").is_dir() && own.join("auth.json").is_file());

    // Added again under the same id: a new account, which gets them again
    // (CodeRabbit on #2495).
    demo.add("Studio").await;
    assert!(studio.is_dir(), "the id is taken again");
    home_of(&demo, Some("studio")).await.unwrap();
    let to = std::fs::read_link(studio.join("prompts")).unwrap();
    assert_eq!(to, own.join("prompts"));
}

#[tokio::test]
async fn a_config_that_keeps_sign_ins_in_the_keyring_is_not_shared() {
    let demo = demo();
    let own = demo.home(DEFAULT);
    let keyring = "cli_auth_credentials_store = \"keyring\"\n";
    std::fs::write(own.join("config.toml"), keyring).unwrap();
    std::fs::write(own.join("AGENTS.md"), "# Demo instructions\n").unwrap();
    demo.add("Studio").await;
    home_of(&demo, Some("studio")).await.unwrap();
    let studio = demo.home("studio");
    assert!(std::fs::symlink_metadata(studio.join("config.toml")).is_err());
    assert!(std::fs::read_link(studio.join("AGENTS.md")).is_ok());

    // Linked while it kept them in files, taken back once it doesn't.
    demo.add("Client").await;
    std::fs::write(own.join("config.toml"), "model = \"gpt-demo\"\n").unwrap();
    home_of(&demo, Some("client")).await.unwrap();
    let client = demo.home("client").join("config.toml");
    assert!(std::fs::read_link(&client).is_ok());
    std::fs::write(own.join("config.toml"), keyring).unwrap();
    home_of(&demo, Some("client")).await.unwrap();
    assert!(std::fs::symlink_metadata(&client).is_err());
    assert_eq!(
        std::fs::read_to_string(own.join("config.toml")).unwrap(),
        keyring
    );
}
