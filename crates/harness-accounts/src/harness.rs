//! What a harness says about itself and its CLI: the only part an owner
//! writes.

use std::path::PathBuf;
use std::time::Duration;

use crate::printed::Printed;
use crate::terminal::Command;
use crate::wire::{AccountUsage, CredentialResponse, PinKind, Refusal, Shape};

/// The fixed facts of an account family.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    /// The family's id: `codex`.
    pub id: &'static str,
    /// Its name, and its built-in account's: `Codex`.
    pub name: &'static str,
    /// The worker that holds the accounts.
    pub worker: &'static str,
    /// The Chat harnesses that run on them.
    pub runs: &'static [&'static str],
    /// How a person signs in, the default first: `paste_code`,
    /// `device_code` or `api_key`. (`page_address`, `terminal` and choosing a
    /// method are not run here yet.)
    pub shapes: &'static [Shape],
    /// What can be pinned to an account of this family.
    pub pin: &'static [PinKind],
    /// The CLI keeps one sign-in for the whole computer, whatever folder it
    /// is pointed at (one entry in the keyring): a second account would
    /// overwrite the first one's, so there is only the built-in one.
    pub one_store: bool,
    /// How old a usage reading may be before `list` reads it again; `None`
    /// when the harness tells no usage.
    pub usage_every: Option<Duration>,
    /// How long a sign-in's page works, unless the CLI says
    /// ([`Page::expires_in`]).
    pub expires: Duration,
    /// Whether `remove` signs out where there is only one account
    /// ([`Harness::sign_out`]).
    pub sign_out: bool,
    /// Whether to register `credential` ([`Harness::credential`]).
    pub credential: bool,
}

/// An account and where its CLI keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub account: String,
    /// The folder the CLI is pointed at; the built-in account's is
    /// [`Harness::builtin_folder`].
    pub folder: Option<PathBuf>,
    /// The account the CLI has when nothing points it elsewhere.
    pub builtin: bool,
}

/// Whether an account holds a sign-in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Held {
    /// It couldn't be told: a file that can't be read or is half written, a
    /// locked keyring. An account is never deleted on this.
    #[default]
    Unknown,
    /// None, for sure: every place the CLI may keep one was looked at. The
    /// account made for a sign-in that failed is deleted on this.
    Nothing,
    SignIn,
    /// One the provider refused to renew: only signing in again helps.
    Refused,
}

/// Who an account is signed in as. The default one is [`Held::Unknown`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    pub held: Held,
    pub email: Option<String>,
    pub organization: Option<String>,
    /// Which of the person's workspaces it is, where the CLI has no more than
    /// an id for it. Nobody is told; the same e-mail in another one is another
    /// sign-in, with another plan and another usage.
    pub workspace: Option<String>,
    pub plan: Option<String>,
    pub tier: Option<String>,
    /// Its access token expired and is renewed on its next use.
    pub token_expired: bool,
}

impl Identity {
    /// No sign-in, for sure ([`Held::Nothing`]).
    pub fn signed_out() -> Self {
        Self {
            held: Held::Nothing,
            ..Self::default()
        }
    }
}

/// What a sign-in waits on. No `Debug`: it is the link and the code.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// The page to open; `None` for `api_key`, where the CLI just waits for
    /// the key. Checking that it is the provider's is the adapter's: only
    /// `https` (`http` for this computer) is ever given to a person.
    pub url: Option<String>,
    /// `device_code`: what the person types on it.
    pub user_code: Option<String>,
    /// `device_code`: how often the CLI asks whether they did.
    pub interval_s: Option<u32>,
    /// How long it works, from now, when the CLI says.
    pub expires_in: Option<Duration>,
}

/// What a CLI said, in what it printed so far ([`Harness::read`]). The texts
/// are for the person: plain words, or the CLI's own line, from which what
/// they typed, the code and any link's query are taken out.
#[derive(Clone, PartialEq, Eq)]
pub enum Said {
    /// Nothing to act on (yet).
    Nothing,
    /// It asks something first (a menu, `Continue?`): type these keys as they
    /// are, `\r` for Enter. Look for the question in [`Printed::answer`],
    /// which starts anew after them.
    Press(String),
    /// The page is there. Said again with another link or code, the sign-in
    /// moves to that one.
    Page(Page),
    /// The value typed is no good and the CLI asks for another.
    TryAgain(String),
    /// The provider refused the sign-in: a new page is needed.
    Refused(String),
    /// The page or its code ran out.
    Expired,
    /// This account can't sign in this way (device code is turned off);
    /// `next` is the shape to offer instead, if there is one.
    ShapeOff {
        message: String,
        next: Option<Shape>,
    },
    Failed(String),
    /// Signed in. The CLI may go on running: it is stopped.
    Done,
}

/// One harness's accounts, as [`Accounts`](crate::Accounts) drives them.
/// The functions that read an account are asked often and from several tasks.
/// None is waited for without end ([`Clocks`](crate::Clocks)): an identity
/// that takes too long is unknown.
pub trait Harness: Send + Sync + 'static {
    fn spec(&self) -> Spec;

    /// Where the accounts people add live (see
    /// [`data_root`](crate::data_root)); `None` for a harness with only its
    /// built-in account.
    fn root(&self) -> Option<PathBuf>;

    /// The CLI's own folder, which the built-in account keeps. Never inside
    /// [`Harness::root`]: then every function is refused.
    fn builtin_folder(&self) -> Option<PathBuf> {
        None
    }

    /// Whether the CLI is on this computer; `Err` tells the person what is
    /// missing. This, `identity`, `usage` and `in_use` only ask: one that
    /// takes too long is dropped where it is, so none of them may change
    /// anything.
    fn installed(&self) -> Result<(), String>;

    /// Who `place` is signed in as, from what the CLI keeps. Read-only.
    /// What can't be read is [`Held::Unknown`], never [`Held::Nothing`].
    fn identity(&self, place: &Place) -> impl Future<Output = Identity> + Send;

    /// How much of its usage is used, read now; `None` when nothing tells.
    fn usage(&self, _place: &Place) -> impl Future<Output = Option<AccountUsage>> + Send {
        async { None }
    }

    /// The command that signs `place` in with `shape`. `email`: who it was
    /// signed in as, for a CLI that fills its page with it.
    fn command(&self, place: &Place, shape: Shape, email: Option<&str>)
    -> Result<Command, Refusal>;

    /// What the CLI said. Asked whenever it printed more, and once after it
    /// ended ([`Printed::exit`]). Look for how it ended before the page, which
    /// stays in the text. After its end `Nothing` means what the exit status
    /// means: `0` is `Done`, else it failed with its last line. `Done` is
    /// checked against [`Harness::cli_identity`]. Under endless output it is
    /// asked a few times a second. It looks at `printed` and nothing else: it
    /// must not block, no file and no network, as the sign-in waits for it.
    fn read(&self, shape: Shape, printed: &Printed) -> Said;

    /// What the CLI itself keeps at `place`, by which a sign-in is measured:
    /// [`Harness::identity`], unless an account can also run as somebody who
    /// did not sign in to the CLI.
    fn cli_identity(&self, place: &Place) -> impl Future<Output = Identity> + Send {
        self.identity(place)
    }

    /// A sign-in on `place` is done ([`Harness::cli_identity`] says so too),
    /// and nobody heard of it yet: for an adapter that writes something down
    /// about that. One that failed or was cancelled is never told. One that
    /// takes too long is dropped where it is.
    fn signed_in(&self, _place: &Place) -> impl Future<Output = ()> + Send {
        async {}
    }

    /// What the person sent, as the CLI takes it; `Err` when it can't be the
    /// code or the key, which then never reaches the CLI. Told to the person
    /// without the value.
    fn input(&self, _shape: Shape, value: &str) -> Result<String, String> {
        Ok(value.to_string())
    }

    /// Why the account's folder can't be deleted now: what runs on it. When
    /// this takes too long it isn't deleted either.
    fn in_use(&self, _place: &Place) -> impl Future<Output = Option<String>> + Send {
        async { None }
    }

    /// Sign the one account out ([`Spec::sign_out`]). It is never dropped
    /// half way: whoever asked is told `busy` after 20 s, and it goes on alone
    /// with the account. Give what it waits for limits of its own: one that
    /// hangs is dropped after 2 min.
    fn sign_out(&self, _place: &Place) -> impl Future<Output = Result<(), Refusal>> + Send {
        async {
            Err(crate::not_supported(
                "This account can't be signed out from here.",
            ))
        }
    }

    /// The account's access token, for another worker ([`Spec::credential`]).
    /// Only with `renew` may it renew one: without it a sign-in may be writing
    /// the same files, so it answers the token that is there while that works,
    /// and else is `busy` ([`Refusal::busy`]). An adapter with only its built-in
    /// account hears nothing of a sign-in on another engine: whether it may
    /// renew is its own to find out. It is never dropped half way either.
    fn credential(
        &self,
        _place: &Place,
        _renew: bool,
    ) -> impl Future<Output = Result<CredentialResponse, Refusal>> + Send {
        async { Err(crate::not_supported("These accounts give out no token.")) }
    }
}
