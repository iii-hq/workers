//! The adapter of the Acme CLI (`acme.sh`): everything an owner writes.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use iii_harness_accounts::wire::{
    AccountUsage, CredentialResponse, PinKind, Refusal, Shape, UsageWindow, WindowKind,
};
use iii_harness_accounts::{Command, Harness, Held, Identity, Page, Place, Printed, Said, Spec};

pub struct Acme {
    pub cli: PathBuf,
    /// Where the accounts people add live.
    pub accounts: Option<PathBuf>,
    /// The CLI's own folder.
    pub own: PathBuf,
    /// How the stand-in behaves (`ACME_PLAY`).
    pub play: Mutex<String>,
}

/// The account's folder. One without any (no home) is never the folder the
/// worker happens to run in.
fn folder(place: &Place) -> Result<&Path, Refusal> {
    place
        .folder
        .as_deref()
        .ok_or_else(|| Refusal::new("failed", "This account has no folder on this computer."))
}

impl Harness for Acme {
    fn spec(&self) -> Spec {
        Spec {
            id: "acme",
            name: "Acme",
            worker: "acme-demo",
            runs: &["acme"],
            shapes: &[Shape::DeviceCode, Shape::PasteCode],
            pin: &[PinKind::Conversation],
            one_store: false,
            usage_every: Some(Duration::from_secs(60)),
            expires: Duration::from_secs(15 * 60),
            sign_out: self.accounts.is_none(),
            credential: true,
        }
    }

    fn root(&self) -> Option<PathBuf> {
        self.accounts.clone()
    }

    fn builtin_folder(&self) -> Option<PathBuf> {
        Some(self.own.clone())
    }

    fn installed(&self) -> Result<(), String> {
        match self.cli.is_file() {
            true => Ok(()),
            false => Err("Acme isn't on this computer.".into()),
        }
    }

    async fn identity(&self, place: &Place) -> Identity {
        let Ok(folder) = folder(place) else {
            return Identity::default();
        };
        let auth: serde_json::Value = match std::fs::read_to_string(folder.join("auth.json")) {
            // One half written is `Null`, which has none of the fields.
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            // The only proof that there is none.
            Err(error) if error.kind() == ErrorKind::NotFound => return Identity::signed_out(),
            // There may be one that can't be read.
            Err(_) => return Identity::default(),
        };
        let field = |name: &str| auth[name].as_str().map(str::to_string);
        Identity {
            held: match (auth["refused"].as_bool(), field("email")) {
                (Some(true), _) => Held::Refused,
                (_, Some(_)) => Held::SignIn,
                // Another version's, or no sign-in at all: nobody can tell.
                _ => Held::Unknown,
            },
            email: field("email"),
            workspace: field("workspace"),
            plan: field("plan"),
            ..Identity::default()
        }
    }

    async fn usage(&self, place: &Place) -> Option<AccountUsage> {
        let text = std::fs::read_to_string(place.folder.as_ref()?.join("used")).ok()?;
        Some(AccountUsage {
            as_of_ms: 1_790_000_000_000,
            windows: vec![UsageWindow {
                kind: WindowKind::FiveHour,
                model: None,
                group: None,
                used_percent: text.trim().parse().ok()?,
                resets_at_ms: Some(4_102_444_800_000),
                reset_since_read: None,
            }],
            plan: None,
            extra: None,
            credits: None,
            error: None,
        })
    }

    fn command(
        &self,
        place: &Place,
        shape: Shape,
        email: Option<&str>,
    ) -> Result<Command, Refusal> {
        let command = Command::new(&self.cli)
            .args(["login"])
            .env("ACME_HOME", folder(place)?)
            .env("ACME_PLAY", self.play.lock().unwrap().clone())
            .env("ACME_EMAIL", email.unwrap_or_default());
        Ok(match shape {
            Shape::DeviceCode => command.args(["--device"]),
            _ => command,
        })
    }

    fn read(&self, shape: Shape, printed: &Printed) -> Said {
        let answer = printed.answer();
        // From those words on: a question it asks on the same line is no part.
        let line = |words: &str| {
            let at = answer.rfind(words)?;
            answer[at..].lines().next()
        };
        if answer.contains("Successfully logged in") {
            return Said::Done;
        }
        if answer.contains("device code login is turned off") {
            return Said::ShapeOff {
                message: "Signing in with a code is turned off for this account.".into(),
                next: Some(Shape::PasteCode),
            };
        }
        if let Some(line) = line("Login failed") {
            return Said::Refused(line.into());
        }
        if let Some(line) = line("Invalid code") {
            return Said::TryAgain(line.into());
        }
        if answer.trim_end().ends_with("Continue? [y/N]") {
            return Said::Press("y\r".into());
        }
        // A page that isn't whole signs nobody in: the last thing it needs is
        // there.
        let url = printed.link(|link| match shape {
            Shape::DeviceCode => link == "https://acme.example/device",
            _ => link.starts_with("https://accounts.acme.example/") && link.contains("&state="),
        });
        let user_code = printed.user_code();
        if url.is_none() || (shape == Shape::DeviceCode && user_code.is_none()) {
            return Said::Nothing;
        }
        Said::Page(Page {
            url,
            user_code,
            ..Page::default()
        })
    }

    fn input(&self, _shape: Shape, value: &str) -> Result<String, String> {
        match value.contains("code") {
            true => Ok(value.into()),
            false => Err(format!(
                "{value} isn't the code the page shows: copy it again."
            )),
        }
    }

    async fn in_use(&self, place: &Place) -> Option<String> {
        let busy = place.folder.as_ref()?.join("busy").exists();
        busy.then(|| "Acme is running on this account: close it first.".into())
    }

    async fn sign_out(&self, place: &Place) -> Result<(), Refusal> {
        std::fs::remove_file(folder(place)?.join("auth.json"))
            .map_err(|_| Refusal::new("failed", "Acme could not be signed out."))
    }

    async fn credential(&self, place: &Place, renew: bool) -> Result<CredentialResponse, Refusal> {
        // One that ran out is renewed by taking its file away.
        let ran_out = folder(place)?.join("ran-out");
        if ran_out.exists() {
            if !renew {
                return Err(Refusal::busy("This account is signing in: try again."));
            }
            let renewed = std::fs::remove_file(ran_out);
            if renewed.is_err_and(|error| error.kind() != ErrorKind::NotFound) {
                return Err(Refusal::new("failed", "A new token could not be kept."));
            }
        }
        match self.identity(place).await.held {
            Held::SignIn => Ok(CredentialResponse {
                account: place.account.clone(),
                access_token: "demo-token".into(),
                expires_at_ms: 4_102_444_800_000,
                email: None,
                plan: None,
            }),
            _ => Err(Refusal::new(
                "not_signed_in",
                "This account isn't signed in.",
            )),
        }
    }
}
