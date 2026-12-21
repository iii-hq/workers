# iii-harness-accounts

What a worker needs to hold a harness's accounts: list them, sign them in
from any device, read their usage. The clients talk to
`harness::accounts::*`, one function group for every harness, whose worker
asks each harness's **owner**, `<prefix>::accounts::*`. With this crate an
owner writes one adapter over its CLI and gets the rest.

**Linked by path, never published**:

```toml
# <worker>/Cargo.toml
[dependencies]
iii-harness-accounts = { path = "../crates/harness-accounts" }
```

| Part | What it is |
|---|---|
| `wire` | every message of the contract, for owners, the harness worker and tests |
| `fixtures/*.json` | an example of each message; both sides test against them |
| `Harness` | the adapter: the only part an owner writes |
| `Accounts` | the accounts as folders, the default one, their usage, and the sign-ins |
| `register` | `<prefix>::accounts::*` and its event `on-changed` |

The harness worker takes the types alone: `default-features = false`.

## Writing an owner

```rust
use iii_harness_accounts::{Accounts, Command, Harness, Page, Printed, Said, Spec};

impl Harness for Codex {
    fn spec(&self) -> Spec { /* id, name, shapes, how old usage may be … */ }
    /// Where added accounts live; `None` for a harness with one account.
    fn root(&self) -> Option<PathBuf> {
        data_root("codex-accounts", "III_CODEX_ACCOUNTS_DIR")
    }
    fn builtin_folder(&self) -> Option<PathBuf> { /* ~/.codex */ }
    fn installed(&self) -> Result<(), String> { /* is the CLI here? */ }
    async fn identity(&self, place: &Place) -> Identity { /* read-only, below */ }

    /// The CLI's own sign-in, on the account's folder.
    fn command(
        &self,
        place: &Place,
        shape: Shape,
        email: Option<&str>,
    ) -> Result<Command, Refusal> {
        Ok(Command::new(&self.cli)
            .args(["login", "--device-auth"])
            .env("CODEX_HOME", place.folder.as_deref().unwrap()))
    }

    /// What it said, in what it printed so far.
    fn read(&self, shape: Shape, printed: &Printed) -> Said {
        if printed.answer().contains("Successfully logged in") {
            return Said::Done;
        }
        match (printed.link(|url| url.ends_with("/device")), printed.user_code()) {
            (Some(url), Some(code)) => Said::Page(Page {
                url: Some(url),
                user_code: Some(code),
                ..Page::default()
            }),
            _ => Said::Nothing,
        }
    }
}

let accounts = Accounts::new(codex);
iii_harness_accounts::register(&iii, "provider::openai-codex", &accounts);
// On SIGTERM and SIGINT, before `iii.shutdown_async()`:
accounts.shutdown().await;
```

`examples/demo-owner` is a whole owner over a stand-in CLI (`acme.sh`), and
the tests' subject. `iii-permissions.yaml` must deny
`<prefix>::accounts::*` to agents.

### What `identity` says

| `Held` | When |
|---|---|
| `Unknown` (the default) | it couldn't be told: a file that can't be read or parsed, a locked keyring |
| `Nothing` | there is none, for sure: `Identity::signed_out()` |
| `SignIn` | there is one |
| `Refused` | there is one the provider doesn't take any more |

**Never answer `Nothing` for "I couldn't read it"**: the account made for a
sign-in that didn't finish is deleted on that word, with its folder. After
`Unknown` it stays; when the CLI said it signed in, the sign-in is `done`, with
the problem `unreadable`.

A CLI that keeps one sign-in for the whole computer, whatever folder it is
pointed at (one entry in the keyring), says `one_store: true` and has one
account. An adapter that doesn't say so is stopped when an account whose folder
is empty reads as signed in, before its CLI signs over the first one's.

### What `command` may set

`Command::env` and `Command::unset` go over what the CLI inherits. The keyring
of the session (Linux) is out of its reach until `Command::keyring`: through
the same bus it could open a browser. `BROWSER` stays the crate's, and a `PATH`
comes after its stand-ins. `email` is who the account was signed in as, for a
CLI that fills its page with it.

### What `read` says

`read` gets everything the CLI printed, without colours and one line per
line, whenever there is more, and once after the CLI ended. It looks for how
the sign-in ended first and for the page last, as the page stays in the text.

| `Said` | When | The sign-in |
|---|---|---|
| `Nothing` | nothing to act on | goes on; after the CLI's end, its exit status decides |
| `Press` | it asks something before its page | types those keys |
| `Page` | the page (and the code to type on it) is there | `waiting` |
| `TryAgain` | the pasted code is wrong and it asks again | `waiting`, `invalid_code` |
| `Refused` | the provider refused | `failed`, `rejected`: a new link is needed |
| `Expired` | the page ran out | `expired` |
| `ShapeOff` | this account can't sign in this way | `shape_unavailable`, with the shape to offer next |
| `Failed` | anything else went wrong | `failed` |
| `Done` | signed in | `done`, unless `identity` finds none for sure |

`Printed::link` takes a link only once it is whole: from the terminal's own
links (OSC 8), or from the text, joined where the CLI wrapped it. It offers
only `https` links, and `http` ones to this computer, without a user name in
them; a `Page` with any other address fails. **That the link is the provider's
is for the adapter to check** (its host, its path).
`Printed::user_code` finds a code like `ABCD-EFGH`. `Printed::answer` is what
came after the person's last value.

## What it guarantees

- **The CLI writes its own files.** The crate reads no token and writes none.
- **Nothing is deleted without proof.** An account goes with its folder when a
  person removes it (`delete_files`, and nothing runs on it), or when it was
  made for a sign-in that didn't finish and certainly holds none. Before that
  the account is held, and is checked to be still the one that was made. The
  built-in account's folder is never deleted; a CLI whose own folder is inside
  the accounts' gets no accounts at all.
- **Nothing secret leaves.** Links, codes, keys and tokens are in no log, no
  event, no `list`, and their types have no `Debug`. A CLI's own words reach
  people as one line, without what was typed and without a link's query,
  fragment or user name.
- **One sign-in per account**, also across two engines on one computer; a new
  start replaces it. One with the `client_ref` of a sign-in still told, also
  one that ended a moment ago, answers that one; for another account or shape
  it is refused.
- **No CLI is left behind.** A sign-in has ended only once its CLI's process
  group is gone (SIGTERM, 3 s, SIGKILL). The CLI of a worker that was killed is
  ended when its account is looked at next, told by its process number and
  start time.
- **No account is left behind.** One made for a sign-in that ends without
  `done` goes at once when cancelled, after 60 s when it failed, and at the
  next look after its worker was killed.
- **An adapter that hangs holds up its own account only**: it is waited for
  5 s (20 s to sign out or to fetch a token), then nobody knows.
- **The CLI sees little of the worker**: its environment is an allow-list
  (home, locale, XDG folders, proxy, certificates) and what the adapter sets;
  `open`, `xdg-open` and `$BROWSER` are stand-ins that open nothing. One that
  asks the desktop in another way (a full path, the session's bus) still can.
- **An account's folder** is `<root>/<id>`, `0700`; `<root>/accounts.json` is
  written whole, under a lock, and what this version doesn't know in it, fields
  or whole accounts, stays as it was. `<id>.signing-in` are lock files: they
  stay.

## Limits

- **Windows**: accounts, usage and the default work; signing in does not
  (`sign_in: []`), as ending every process of a CLI there needs a job object.
- Shapes run here: `device_code`, `paste_code`, `api_key`. Not yet:
  `page_address`, `terminal` and choosing a method (`choosing`).
- One family per prefix.
- A family of one account keeps no files of its own, so two engines on one
  computer can each start its sign-in.
- A process that leaves the CLI's group on purpose (`setsid`) outlives a
  cancel. So does, after a worker was killed, one whose CLI is gone.
- The traces iii keeps of every call mask a field by its name:
  `sign_in::input`'s `secret_value` is masked, a sign-in's `url` and
  `user_code` are not.
