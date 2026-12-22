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
        // Exactly this page: half a link is worse than none.
        let page = printed.link(|url| url == "https://auth.openai.com/codex/device");
        match (page, printed.user_code()) {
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

How long `shutdown` takes: a moment as a rule. Added to it are 3 s for a CLI
that ignores being asked to go (then it is killed, and the system may need 2 s
more to let go of it), 5 s for each question the adapter leaves unanswered and
for a sign-in that is done and can't be written down, and up to 20 s for a
sign-out or a token under way. A worker that can't wait that long puts a limit
of its own around it: the next one cleans up what is left.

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
the problem `unreadable`, and the account isn't made the default. A file that
parses and isn't what the CLI writes is `Unknown` too, and so is an account
without a folder: never look in the folder the worker runs in instead.

A CLI that keeps one sign-in for the whole computer, whatever folder it is
pointed at (one entry in the keyring), says `one_store: true` and has one
account. An adapter that doesn't say so is stopped before its CLI signs over
the first one's: when the account just made for the sign-in reads as signed in
already, when it does at another try and is the same person as the built-in
one, and when its folder is empty.

### What `command` may set

`Command::env` and `Command::unset` go over what the CLI inherits. The keyring
of the session (Linux) is out of its reach until `Command::keyring`: through
the same bus it could open a browser. `BROWSER` stays the crate's, and a `PATH`
comes after its stand-ins. `email` is who the account was signed in as, for a
CLI that fills its page with it.

### What `read` says

`read` gets everything the CLI printed, without colours and one line per
line, whenever there is more, and once after the CLI ended. It looks for how
the sign-in ended first and for the page last, as the page stays in the text. It
answers from what it is given: it **must not block** (no file, no network), as
the sign-in's task waits for it.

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
them, and its scheme comes in small letters; a `Page` with any other address
fails. A link that may still go on is waited for until the CLI is quiet, at
most 5 s when it never is.

**That the link is the provider's and is whole is for the adapter to check**:
compare it with the one page the CLI has, or ask for its host, its path and the
parameters the page can't do without. The hidden terminal has 2000 columns, so
no CLI that asks it wraps a link. One that wraps its own text at 60 columns or
more, whatever it is told, has its link joined again when a second line is full,
or when the width is a usual one (64 to 80, 100, 120) and the next word looks
like a piece of a query. Else, as with a last piece of letters alone, the link
is offered as far as its line goes. Nothing here can tell: an adapter that takes
any `https` link would hand that one out.

`Printed::user_code` finds a code like `ABCD-EFGH`. `Printed::answer` is what
came after the person's last value.

### What else an adapter can use

- `Harness::cli_identity` is what a sign-in is measured by: what the CLI itself
  keeps. It is `identity` unless the adapter has it, for an account that can
  also run as somebody who didn't sign in to the CLI (Codex's `default`).
- `Harness::signed_in` tells it that a sign-in is done, before anybody else
  hears of it; never one that failed or was cancelled. Codex writes down there
  who signed in last. It does nothing unless the adapter has it.
- `Harness::credential` gives another worker the account's token
  (`Spec::credential`). It is told whether it may renew one: not while a sign-in
  may write the same files, on any engine. Then it answers the token that is
  there while that works, and else `busy`.
- `Accounts::with_account` does something to what the CLI keeps of an account
  while no sign-in and no removal can, on any engine of this computer (on this
  one alone, for a family of one account). It goes on to its end like a
  sign-out, or to the limit it gives: whoever asked is told `busy` after 20 s,
  and so is a sign-in or a removal meanwhile, with what is being done. What must
  not be cut short hears from `Accounts::closed` that the worker stops, which
  waits 20 s for it.
- `Accounts::place` says where a run goes. For one that names no account while
  `accounts.json` can't be read, that is the default account it named last, and
  an error when this process never read it: never the built-in account on a
  guess, who may be another person.
- `Identity::workspace` tells two sign-ins of one e-mail apart where the CLI has
  no more than an id for it. Nobody is told that id.
- `Command::pipe` runs a CLI without a terminal, spoken to in lines, for one
  with a protocol for programs (`codex app-server`). It has a sign-in's
  environment and a process group that goes with it, unless it was told to go
  (`stop`): then it is left to, as it may still write something. One that says
  a line of more than 4 MB, or takes none for 10 s, is ended. It isn't written
  down: when the worker is killed, its input ends, and that must be what makes
  it go.

## What it guarantees

- **The CLI writes its own files.** The crate reads no token and writes none.
- **Nothing is deleted without proof.** This is about what the crate deletes by
  itself: the account made for a sign-in that didn't finish goes with its folder
  only when it certainly holds none and nothing of its CLI may still run. Before
  that the account is held, and is checked to be still the one that was made.
  `remove` with `delete_files` is a person's own request: it deletes a signed-in
  account's folder too, once nothing runs on it. The built-in account's folder
  is never deleted; a CLI whose own folder is inside the accounts', also through
  a link and also through one made later, gets no accounts at all.
- **What couldn't be deleted is tried again.** The account is off the list,
  `remove` answers `failed` and says that its folder is still there and why, and
  every look at the accounts (at most one in 30 s) tries again, once nothing
  runs on it. So it is while a process of an earlier sign-in may still write in it. Nobody gets its id
  meanwhile.
- **Nothing secret leaves.** Links, codes, keys and tokens are in no log, no
  event, no `list`, and their types have no `Debug`. A CLI's own words reach
  people as one line, without what was typed and without a link's query,
  fragment or user name.
- **One sign-in per account**, also across two engines on one computer; a new
  start replaces it. One with the `client_ref` of a sign-in still told, also
  one that ended a moment ago, answers that one; for another account or shape
  it is refused (where there is one account, naming it or not is the same). When
  the account of a start that failed had to stay, another start with its
  `client_ref` goes on with that account, also after the worker restarted: a
  retry never makes a second one. On another engine it is `busy` until that
  sign-in is over.
- **No CLI is left behind.** It is written down that one starts before it does,
  and then as what it runs; one that can't be written down doesn't run
  (`failed`). A sign-in has ended only once its CLI's process group is gone
  (SIGTERM, 3 s, SIGKILL). The CLI of a worker that was killed is ended when its
  account is looked at next, told by its process number and when it and the
  computer started. A group whose first process is gone is never
  signalled, as its number may be another's; until nothing of it runs nobody
  signs in on its account or makes it the default (`busy`). The same goes for
  one whose worker was killed before it knew the group, until the sign-in would
  have run out or the computer starts again.
- **No account is left behind.** One made for a sign-in that ends without
  `done` goes at once when cancelled, after 60 s when it failed, and at the
  next look after its worker was killed. One that reached `done` stays: when that
  can't be written down at first it is tried again, and `result.default` says
  whether the account is the default, not whether that was asked.
- **No change goes untold** while the accounts are watched. One made here may be
  told twice: nobody can say that another process changed nothing in the same
  moment.
- **An adapter that hangs holds up its own account only**: a question is
  dropped after 5 s, then nobody knows. Signing out and fetching a token are
  not dropped half way: whoever asked is told `busy` after 20 s, and they go on,
  alone with the account. One that still hangs after 2 min is given up.
- **The CLI sees little of the worker**: its environment is an allow-list
  (home, locale, XDG folders, proxy, certificates) and what the adapter sets;
  `open`, `xdg-open` and `$BROWSER` are stand-ins that open nothing. One that
  asks the desktop in another way (a full path, the session's bus) still can.
- **An account's folder** is `<root>/<id>`, `0700`; `<root>/accounts.json` is
  written whole, under a lock, and what this version doesn't know in it, fields
  or whole accounts, stays as it was; so it is with `<root>/provisional.json`,
  the accounts whose sign-in isn't done and the folders still to delete.
  `<id>.signing-in` are lock files, which stay; `<id>.running` is the CLI's
  process group, while it runs.

## Limits

- **Windows**: accounts, usage and the default work; signing in does not
  (`sign_in: []`), as ending every process of a CLI there needs a job object.
- Shapes run here: `device_code`, `paste_code`, `api_key`. Not yet:
  `page_address`, `terminal` and choosing a method (`choosing`).
- One family per prefix.
- A sign-in that is done is known by its `client_ref` for 60 s and only to the
  engine that ran it: on another one the same start makes a second account.
- A family of one account keeps no files of its own, so nothing is held over two
  engines on one computer: each can start its sign-in, and `Harness::credential`
  may be told to renew a token, or `Accounts::with_account` act, while the other
  one signs in. An adapter that must not do that finds a way of its own.
- A CLI that was started in the moment its worker was killed, and that ignores its
  terminal going, may outlive the time its account is kept from others: nobody
  knows its number, so nothing but a restart could prove that it is gone.
- A process that leaves the CLI's group on purpose (`setsid`) outlives a
  cancel, and nobody knows of it. After a worker was killed, one whose CLI is
  gone is left running, until it ends or the computer starts again.
- `list` shows an account nobody could read just now as it was known last; the
  contract has no place on the row to say so.
- The traces iii keeps of every call mask a field by its name:
  `sign_in::input`'s `secret_value` is masked, a sign-in's `url` and
  `user_code` are not.
