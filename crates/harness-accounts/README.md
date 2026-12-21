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
    async fn identity(&self, place: &Place) -> Identity { /* read-only */ }

    /// The CLI's own sign-in, on the account's folder.
    fn command(&self, place: &Place, shape: Shape) -> Result<Command, Refusal> {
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
| `Done` | signed in | `done`, once `identity` finds the sign-in |

`Printed::link` takes a link only once it is whole: from the terminal's own
links (OSC 8), or from the text, joined where the CLI wrapped it.
`Printed::user_code` finds a code like `ABCD-EFGH`. `Printed::answer` is what
came after the person's last value.

## What it guarantees

- **The CLI writes its own files.** The crate reads no token and writes none.
- **Nothing secret leaves.** Links, codes, keys and tokens are in no log, no
  event, no `list`, and their types have no `Debug`. A CLI's own words reach
  people as one line, without what was typed and without a link's query.
- **One sign-in per account**, also across two engines on one computer; a new
  start replaces it, and one with the `client_ref` of a sign-in under way
  answers that one.
- **Nothing is left behind.** A sign-in has ended only once its CLI's whole
  process group is gone (SIGTERM, 3 s, SIGKILL). An account made for one that
  ends without `done` goes with its folder: at once when cancelled, after 60 s
  when it failed, and at the next start when the worker was killed.
- **The CLI sees little of the worker**: its environment is an allow-list
  (home, locale, XDG folders, keyring, proxy, certificates), `III_*` never,
  and whatever it opens in a browser here opens nothing.
- **An account's folder** is `<root>/<id>`, `0700`; `<root>/accounts.json` is
  written whole, under a lock, keeping fields it doesn't know. The built-in
  account, `default`, is the CLI's own folder and is never deleted.

## Limits

- **Windows**: accounts, usage and the default work; signing in does not
  (`sign_in: []`), as ending every process of a CLI there needs a job object.
- Shapes run here: `device_code`, `paste_code`, `api_key`. Not yet:
  `page_address`, `terminal` and choosing a method (`choosing`).
- One family per prefix.
- A process that leaves the CLI's group on purpose (`setsid`) outlives a
  cancel.
- The traces iii keeps of every call mask a field by its name. A value sent
  as `secret_value` is masked, one sent as `value` is not, and neither are a
  sign-in's `url` and `user_code`.
