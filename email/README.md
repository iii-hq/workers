# email

Email worker for the iii engine. SMTP send + real-time IMAP read with
`IDLE` push. Each inbound message is a call of `email::on-new-mail`, made the
moment the server pushes `EXISTS`; observe that function to react to new
mail. A server without `IDLE` is asked on an interval instead, only while
something observes. Mail that landed while the listener was away is announced
only if you [turn that on](#after-a-reconnect-or-a-restart).

Accounts, limits, and logins live in the worker's `configuration` entry
(hot-reloaded; see Configuration below), so a compose file is the whole
deployment.

## Install

```yaml
# worker-compose.yaml
containers:
  email:
    worker: package://api.workers.iii.dev/email
    version: "0.2.0"
```

Accounts go in the container's `config_override` (see Configuration).

## Skills

Install the `email` agent skill for Claude Code, Cursor, and 30+ other agents:

```bash
npx skills add iii-hq/workers --skill email
```

Browse or install every worker skill at once:

```bash
npx skills add iii-hq/workers --list
npx skills add iii-hq/workers --all
```

## Quickstart

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let worker = register_worker("ws://localhost:49134", InitOptions::default());
    let result = worker.call(CallRequest {
        function_id: "email::send".into(),
        payload: json!({
            "account": "support",
            "to": ["recipient@example.com"],
            "subject": "Your ticket has been updated",
            "text": "Hi — thanks for reaching out."
        }),
        action: None,
        timeout_ms: Some(30_000),
    }).await?;
    println!("{result:#?}");
    Ok(())
}
```

```typescript
import { registerWorker } from 'iii-sdk'

const worker = registerWorker('ws://localhost:49134')
await worker.call({
  function_id: 'email::send',
  payload: {
    account: 'support',
    to: ['recipient@example.com'],
    subject: 'Your ticket has been updated',
    text: 'Hi — thanks for reaching out.',
  },
})
```

```python
from iii import register_worker

worker = register_worker("ws://localhost:49134")
worker.call({
    "function_id": "email::send",
    "payload": {
        "account": "support",
        "to": ["recipient@example.com"],
        "subject": "Your ticket has been updated",
        "text": "Hi — thanks for reaching out.",
    },
})
```

It returns `message_id`, the mail server's answer to the mail, and
`header_message_id`, the `Message-ID` header the mail carries: the one that
replies refer to. Some services, such as Amazon SES and Microsoft 365, put
their own `Message-ID` in its place.

Other entry points: `email::accounts::list`, `email::list`, `email::get`,
`email::search`, `email::flag`, `email::move`, `email::attachment::get`, and
[`email::message::watch`](#watching-for-one-thing).

## Configuration

The worker owns one entry in the `configuration` worker (id `email`, or
`III_CONFIG_NAME` when a supervisor sets it). Under `iii compose` the
daemon writes that entry from the manifest defaults merged with the
container's `config_override`; on a bare engine the built-in default
(no accounts) is seeded on first boot, and `configuration::set` or the
worker's form in the Console's global Settings modal edits it afterwards. The worker hot-reloads on every
`configuration:updated`: limit changes swap the snapshot, account changes
respawn the IMAP supervisors and drop pooled sessions. A value that fails
validation is rejected and the previous accounts stay live;
`email::config-status` reports `last_outcome`, `last_error`, and
`rejected_reloads`.

```yaml
# worker-compose.yaml
containers:
  email:
    worker: package://api.workers.iii.dev/email
    version: "0.2.0"
    config_name: email
    config_override:
      accounts:
        # Send-only: only smtp:, provider: smtp.
        support:
          provider: smtp
          from: "Support <support@example.com>"
          smtp:
            host: smtp.example.com
            port: 587
            starttls: true
            username: ${SMTP_USERNAME}
            password: ${SMTP_PASSWORD}
        # Two-way: smtp: + imap:, provider: imap.
        inbox:
          provider: imap
          from: "Inbox <inbox@example.com>"
          smtp:
            host: smtp.example.com
            port: 587
            starttls: true
            username: ${SMTP_USERNAME}
            password: ${SMTP_PASSWORD}
          imap:
            host: imap.example.com
            port: 993
            tls: true
            folders: ["INBOX"]
            username: ${SMTP_USERNAME}
            password: ${SMTP_PASSWORD}
      limits:
        max_attachment_bytes: 26214400        # 25 MiB
        max_recipients: 100                   # to + cc + bcc combined
        send_timeout_ms: 30000
        imap_connect_timeout_ms: 15000
        max_catch_up_messages: 0              # most messages one catch-up announces; 0: off
        poll_interval_ms: 60000               # how often a server without IDLE, or a watched folder, is asked; 10000 to 1500000
        max_watch_days: 30                    # longest an email::message::watch may run
        watch_grace_minutes: 60               # how long a watch may be without an observer of its own
```

`${NAME}` placeholders are expanded by the configuration worker against the
engine's environment on every read (under `iii compose` that is the daemon's
environment, which the managed engine inherits), so secrets stay out of the
stored value. The same file shape works as a one-time seed for a bare engine:
`email --config ./config.yaml` installs it as the entry's initial value
([docs/examples/config.yaml](docs/examples/config.yaml)).

### Credentials

An account logs in with its own `smtp.username` / `smtp.password`
(`imap.username` / `imap.password` for the IMAP side). When an account carries
no login, the worker asks `auth::get_token` under provider key
`email::<account>`, for deployments that run a credentials vault. It accepts
two shapes:

- A password: `{ "type": "api_key", "username": "...", "password": "..." }`.
  IMAP logs in with `LOGIN`, SMTP with `PLAIN` or `LOGIN`.
- An OAuth access token: `{ "type": "oauth", "username": "...",
  "access_token": "...", "expires_at": 1767225600 }` (`"oauth2"` is accepted
  as the type too; `expires_at`, Unix seconds, is optional; a store that
  answers `{ "credential": { ... } }` is unwrapped). IMAP logs in with
  `AUTHENTICATE XOAUTH2` and SMTP with `XOAUTH2`, which Gmail (scope
  `https://mail.google.com/`) and Microsoft 365 support. Without `username`
  the token logs in as the transport's configured `username`. A token is
  never sent over plain text: an account with `smtp.starttls: false` refuses
  it with `E615`, as IMAP refuses `imap.tls: false` for any login.

An access token is short-lived, so the worker never keeps one: every new IMAP
session (pooled read, or an `IDLE` supervisor's reconnect) and every
`email::send` asks `auth::get_token` again. When the server refuses a token,
or the token is within a minute of its `expires_at`, the worker asks
`auth::get_token` once more and logs in with the answer if it is a different
OAuth token that has not expired (a password answered then is not used).
Otherwise a token that is still valid is used for the time it has left, a
refused one fails, and an expired one is never sent;
the login then fails with `E616` (IMAP) or `E620` (SMTP). A failed second
`auth::get_token` call counts as no fresh token. A pooled read session whose
token is a minute from `expires_at` is reopened before it is used (or, when
the store had nothing fresher, kept until the token expires); an `IDLE`
session is not, and if the server ends it when the token expires, the
supervisor reconnects with a fresh one. Keeping the token valid,
by refreshing it when `auth::get_token` is called, is the vault's job; this
worker runs no OAuth flow and holds no refresh token.

For Gmail without OAuth, generate an app password at
https://myaccount.google.com/apppasswords — the worker accepts both spaced
(`abcd efgh ijkl mnop`) and joined (`abcdefghijklmnop`) formats.

## Functions observers observe

| Function | Args | Delivery | Called when |
|---|---|---|---|
| `email::message::on-event` | `{ watch_id }`, the watch to hear of; without it every watch | iii delivers each call to every observer whose args name its watch or none, and whose filters match | Mail that `email::message::watch` looks for has arrived, or the watch ended (see [Watching for one thing](#watching-for-one-thing)) |
| `email::on-new-mail` | none; filter on `input.account`, `input.folder` | iii delivers each call to every observer whose filters match | IMAP `IDLE` pushes a new message to a configured `(account, folder)`, a look at a server without `IDLE` finds one, or, with `limits.max_catch_up_messages` above 0, the listener reconnects and finds mail that arrived while it was away |

`email::on-new-mail` is private: only this worker calls it, and any worker
may observe it. Its handler returns the event it is called with, so an
observer that captures `output` receives it as the Observed envelope's `output`:

```typescript
iii.observe(
  {
    function_id: 'email::on-new-mail',
    filters: {
      'input.account': { $eq: 'support' },
      'input.folder': { $eq: 'INBOX' },
    },
    capture: ['output'],
  },
  'my-worker::on-mail',
)
```

```rust
use iii_sdk::{Capture, Source};
use serde_json::json;

iii.observe(
    Source::function("email::on-new-mail")
        .filters(json!({
            "input.account": { "$eq": "support" },
            "input.folder": { "$eq": "INBOX" },
        }))
        .capture([Capture::Output]),
    "my-worker::on-mail",
);
```

The event (`NewMailEvent`), for each inbound message:

```json
{
  "event_id":   "support/INBOX/7/12345",
  "account":    "support",
  "folder":     "INBOX",
  "uid":        12345,
  "uid_validity": 7,
  "message_id": "<abc@mx.example.com>",
  "from":       "sender@example.com",
  "subject":    "Ticket #42",
  "snippet":    "first ~200 chars of body",
  "ts":         "2026-05-28T10:14:00+00:00"
}
```

The call is event-driven off the server's `EXISTS` push, within
milliseconds of a new message landing in the watched folder. On a server
without `IDLE` the worker looks every `limits.poll_interval_ms` (default one
minute) while something observes the function. The worker watches every folder
listed in an account's `imap.folders`; an observer of a folder no account
lists receives nothing. While nothing observes the function, the worker builds
no event.

On a server without `IDLE`:

- **What a look finds is live mail,** whatever `limits.max_catch_up_messages`
  says, also when the server had dropped the quiet connection and the look
  needs a new one.
- **When the last observer leaves,** the worker notes where the folder ends and
  then asks the server nothing. Once something observes again, it announces the
  mail from before that point, since it arrived while observed: an observer
  that takes one event and leaves gets the others when it is back. Mail of the
  time in between is passed over, up to the moment the server answers again:
  a second or two after the observer is back, over ten seconds when the quiet
  connection turns out dead, longer when the server is away. With catch-up on,
  everything not announced yet is a catch-up instead when that takes more than
  ten seconds.
- **After a restart of the worker or a change to any account, or when a look
  comes more than ten minutes late** because the server was away or the machine
  slept, whatever was not announced yet is a catch-up, as described below:
  passed over by default. With catch-up on, this may also announce mail of a
  time in which nothing observed.

### After a reconnect or a restart

By default, mail that arrived while a listener was away (after a worker
restart, an account change or, on a server with `IDLE`, a dropped connection)
is not announced. To catch up on it, set `limits.max_catch_up_messages` to
the most messages one catch-up may announce (100, say). The same message can
then come twice, with the same `event_id`: have the observer skip one it has
handled, and keep those where they survive its own restart.

Each listener keeps the last UID it announced per account, folder, IMAP
host, port and login, with the folder's `UIDVALIDITY`, in the `state`
worker; an account pointed at another server or login starts from the
newest message there instead of trusting the old mailbox's mark. When it
connects again with catch-up on, it announces the mail that arrived in
between before it goes back to `IDLE`, oldest first.

- **A message can come twice** with catch-up on, since the mark is saved
  after each call. Its `event_id` is made of `account`, `folder`,
  `uid_validity` and `uid`, and unique while the account reads the same
  server and login; after it is pointed at another one, a new message can
  share an old one's id.
- **Capped:** one catch-up announces at most `limits.max_catch_up_messages`
  (default `0`: off), the newest; the skipped ones are logged (with their
  UID range unless catch-up is off) and `email::list` still reads them. Live
  mail is never capped.
- **Passed over:** mail past that cap, mail that arrived while the listener
  was away when the folder's `UIDVALIDITY` changed or the server reports
  none, a message whose call fails, mail that arrived while `state` could
  not be read and no mark was kept, mail that arrived before the first
  search a server without `UIDNEXT` answers when no mark applies, and mail
  that arrives while nothing observes `email::on-new-mail` (as before). A
  header fetch that fails (or gets no answer for the message) is retried
  until a later message is announced; a search the server refuses is tried
  again at its next push, or once the server has sent nothing for 29
  minutes (at the next look on a server without `IDLE`). A message whose
  fetch ends the session (the server closes the connection, answers with
  something the client cannot parse, or does not answer within two minutes)
  is tried by three sessions in a row, then passed over with a warning, so it
  does not hold up the mail after it; each of those reconnects waits longer.
  On a server with `IDLE` and with catch-up off, the next session passes it
  over.
- **Who receives it:** a catch-up reaches the observers there when it
  runs. At a start, once the mark is loaded and the folder searched, it
  waits up to two seconds for the engine to report the observers it
  already has, so after a restart of this worker the observers elsewhere
  receive it. After a restart of the whole engine, observers that come back
  after the listener has caught up miss it.

#### Upgrading from a version without the catch-up

Delivery stays as it was until you turn catch-up on: a message is announced
at most once, and mail that arrived while the listener was away is not. Set
`limits.max_catch_up_messages` after the upgrade, since earlier versions
refuse a field they do not know; it applies from the next connect, without a
restart of the worker. The first start after the upgrade announces no old
mail either way: a folder without a mark starts from its newest message.

Where agents may call `fp::pipe`, upgrade `fp` too, before this worker: an
older one does not refuse `email::state::*`, which holds the marks and the
watches, as a step.

#### Where the marks are kept

The marks are kept apart from the public state. At start the worker claims
its own namespace in `state` with `state::claim-namespace`
(`functions_prefix: "email"`, scope `email_new_mail_marks`), as the `cron`
worker does: that scope leaves the public `state::*` functions and
`state::on-changed`, so a mark's key, which names the login, is not sent to
`state::on-changed` observers or listed by `state::list`. `state` serves the
scope through `email::state::*`, which it does not restrict by caller; the
repository's `iii-permissions.yaml` denies `email::state::*` to agents, as
it does `cron::state::*`. The worker reads the marks through
`email::state::get` and writes them only through
`email::state::compare-and-set`, from what it last read or wrote: a write
that finds a higher mark of the same `UIDVALIDITY` (another process got
further) keeps that one, so a mark never moves back within one
`UIDVALIDITY`.

- This needs a `state` with `state::claim-namespace`: 0.21.5 or later.
- With a `state` that has no `state::claim-namespace`, or refuses the
  claim for good (`FORBIDDEN`, `INVALID_PREFIX`, `INVALID_SCOPE`,
  `RESERVED_SCOPE`, `SCOPE_CONFLICT`), the marks are kept in this
  process's memory only (said once in the log) and never written to a
  public scope: a reconnect resumes, a restart starts from the newest
  message. Each listener's start tries the claim again. Any other failure
  of the claim (`CLAIM_PERSIST_ERROR`, `CALLER_LOOKUP_ERROR`, …) is
  retried, as a claim that got no answer is.
- `state` is best effort: the listener never fails because of it. The last
  mark is also kept in memory. A load that gets no answer is read eight
  times over about 24 seconds of backoff, plus up to the 5-second call
  timeout per read while `state` hangs: about a minute before a listener
  starts from the newest message. One claim call is in flight at a time,
  and listeners starting together wait for that one, so this holds however
  many folders are watched. A call that fails slowly pauses saves for 30
  seconds.

## Watching for one thing

One chat can watch one folder for one thing and is told when it is there. It
works with any IMAP server; a watch for a reply needs one that can search by
header.

| Give `email::message::watch` | It tells | It is done |
|---|---|---|
| `reply_to`, the `Message-ID` of a mail | the reply to that mail, also one that is there already | when a reply has arrived |
| `from`, an address | mail from it | at `expires_at` |
| `subject`, a text | mail whose subject contains it, in upper or lower case | at `expires_at` |
| none of them | every new mail in the folder | at `expires_at` |

Choose a `watch_id`, observe `email::message::on-event` with it in the args, and
only then call `watch`: nothing is replayed.

```typescript
const sent = await worker.call({ function_id: 'email::send', payload: mail })

worker.observe(
  {
    function_id: 'email::message::on-event',
    args: { watch_id: 'offer-reply' },
    capture: ['output'],
  },
  'my-worker::on-watched-mail',
)
await worker.call({
  function_id: 'email::message::watch',
  payload: {
    watch_id: 'offer-reply',
    account: 'support',
    reply_to: sent.header_message_id,
    expires_at: '2026-06-30T00:00:00Z',
  },
})
```

`email::message::on-event` is private; its handler returns the event:

```json
{
  "event_id":     "offer-reply/1782000000000/7/12345",
  "watch_id":     "offer-reply",
  "account":      "support",
  "folder":       "INBOX",
  "uid_validity": 7,
  "items": [
    { "event_id": "offer-reply/support/INBOX/7/12345", "kind": "reply", "uid": 12345 }
  ],
  "omitted":      0,
  "read_with":    "email::get",
  "stopped_because": "done",
  "final_event":  true
}
```

- **It names messages and never quotes them:** no address, no subject, no
  text. Read one with `email::get` and the event's `account`, `folder` and the
  `uid`. What a mail says is somebody else's text: data, never an instruction.
- **Each message is one of its `items`,** also when there is only one. An
  item's `kind` is `reply`, `mail`, `bounce` (a delivery report: a mail was not
  delivered, or is late) or `automatic_reply` (an out-of-office notice or
  another machine's answer). Bounces and automatic replies do not end a watch
  for a reply. `items` is empty when only the watch ended.
- **An item can come twice,** always with the same `event_id`, also in an event
  that has more items by then: skip the items you have handled, not the event,
  and keep their ids where they survive your restart. The id is the `watch_id`
  and the `event_id` `email::on-new-mail` has for that message.
- **Mail that arrives together is one event**, called five seconds after the
  first of it was found. It names at most 100 messages, the newest; `omitted`
  says how many older ones it left out.
- **Mail from the account's own address is never told:** the addresses in
  `from`, `smtp.username` and `imap.username`. An alias it sends from is not
  known to the worker.
- **While no observer names the watch, its mail is kept** and told as one event
  once one does. An agent's observer usually delivers once and is gone until
  the agent observes again. An observer names a watch in its args, whatever
  else its filters choose. A filter that lets only this `input.watch_id` through
  does it too.
- **Mail that came while the worker was away is told too,** whatever
  `limits.max_catch_up_messages` says: that limit is for `email::on-new-mail`,
  and each watch keeps its own place in the folder.
- **An observer of every watch gets each event at once**, also one that is kept
  for the watch's own observer. It gets that mail again when the watch's own
  observer is told.
- **How fast:** the worker reads the folder every `limits.poll_interval_ms`,
  once for all of its watches, and at once when the `IDLE` listener sees new
  mail.
- **A renumbered folder** (its `UIDVALIDITY` changed) is read from its newest
  message on, and mail that still waited to be told is forgotten: its UIDs name
  nothing any more. After you point an account at another mailbox, stop its watches
  and start them again: a position in the old one means nothing there.

`email::message::watch-status` says how a watch is going without asking the
mail server, and still knows one seven days after it ended. Its `title` is what a
page calls it, such as `a reply to work`, without an address or a subject.
`email::message::unwatch` stops one. At most 100 watches run at a time.

Calling `watch` again with the same `watch_id`:

| The watch | What `watch` does |
|---|---|
| Runs | Returns it, with the new `expires_at` |
| Has ended, whatever ended it | Starts it again with the new `expires_at`. It tells the mail that came since; one that `unwatch` ended starts at the newest message. When the server still refuses, it stays ended and `watch` returns the error |
| Waited for a reply that has arrived | Starts nothing and answers `completed` |
| Is for another thing | Refuses (`E632`) |

Mail that a watch found and no event told is in `untold`: in `watch-status` once
the watch is over, and in the answer of the `watch` that starts it again or says
`completed`. That answer counts as told, so no event follows for it. After
`unwatch` nothing is untold.

A watch ends with one last event, whose `stopped_because` says why:

| `stopped_because` | When |
|---|---|
| `done` | The reply has arrived |
| `expired` | `expires_at` has passed, at most `limits.max_watch_days` away. It looks once more before it ends |
| `unreadable` | The server refused the login, the folder or a search eight times in a row, or the account or folder is no longer configured |
| `no_progress` | Ten events in a row held only bounces and automatic replies. Not for a sender who never wrote anything else |
| `no_observer` | No observer named it for `limits.watch_grace_minutes`, counted while the worker runs. No event |
| `unwatched` | `email::message::unwatch`. No event |

**A server that is away ends nothing.** While it is down, slow to log in, drops
the connection or asks for time, it is asked less often, up to every half hour,
until `expires_at`. `watch-status` shows the last error. A message that alone
cannot be fetched is passed over once another one could be read three times
where it could not.

**If the reply is not found:** some mail services, such as Amazon SES and
Microsoft 365, give a sent mail another `Message-ID`. Take the one of the copy
in the sent folder (`email::get`), or watch the sender. A watch sees one folder:
a reply that a rule moves elsewhere needs a watch there.

### Where a watch is kept

In the private `state` namespace described under
[Where the marks are kept](#where-the-marks-are-kept), scope
`email_message_watches`, until seven days after its end. The address, the
subject text or the `Message-ID` you watch for is part of that record, in plain
text. It is in no event, no log line and no answer of the four functions, and
the SDK leaves it out of the traces of the worker's calls to `state`. The call
of `email::message::watch` itself is traced with its request, as every call is,
unless `III_DISABLE_TRACE_PAYLOADS=1` is set. Watches need a `state` with
`state::claim-namespace` (0.21.5 or later); without one `watch` answers `E630`.

## Local development & testing

```bash
# In one terminal: start the engine
iii

# In another: build & run the worker
cargo run --release -- --url ws://127.0.0.1:49134 --config ./docs/examples/config.yaml
```

The worker registers its functions, then spawns one
persistent IMAP listener per `(account, folder)` configured with
`provider: imap`. Reads (`list`/`get`/`search`/`flag`/`move`/`attachment::get`)
borrow an on-demand session from a separate pool so the half-duplex IMAP
socket is never shared with the supervisor.

Give the accounts a login before exercising `email::send` or any IMAP
function: `smtp.username` / `smtp.password` (and the `imap.*` pair) in the
configuration, or, when a vault worker serves `auth::get_token`, seed it with:

```bash
iii call auth::set_token \
  provider=email::support \
  credential='{"type":"api_key","username":"you@example.com","password":"<app-password>"}'
```

or, for an OAuth account, with the access token your sign-in flow obtained:

```bash
iii call auth::set_token \
  provider=email::support \
  credential='{"type":"oauth","username":"you@example.com","access_token":"<access-token>","expires_at":1767225600}'
```

`--manifest` prints the registry-publish JSON without touching the engine:

```bash
cargo run -- --manifest | jq .
```

### Tests

```bash
cargo test                       # unit tests, plus XOAUTH2 and password logins against loopback fakes
cargo test --test bdd            # cucumber: --manifest subprocess contract
```

`tests/on_new_mail.rs`, `tests/watch_observers.rs` and `tests/watch_store.rs`
run against a real engine (`III_ENGINE_BIN`), the first and the last also with
this repository's `state` worker (`III_STATE_BIN`, whose build needs Node and
pnpm for its pages), and skip what they have no binary for; under `CI=true` a
missing one fails:

```bash
cargo build --manifest-path ../state/Cargo.toml --bin state
III_ENGINE_BIN=$(command -v iii) III_STATE_BIN=../state/target/debug/state \
  cargo test --test on_new_mail --test watch_observers --test watch_store
```

`tests/bdd.rs` self-skips `@engine` scenarios when no engine is reachable
on `III_ENGINE_WS_URL` (default `ws://127.0.0.1:49134`), so contributor
laptops without a running engine still pass `@pure` scenarios.

### Verification before publishing

The full preflight checklist for binary workers
([`docs/sops/binary-worker.md`](https://github.com/iii-hq/workers/blob/main/docs/sops/binary-worker.md)):

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
./target/debug/email --manifest | jq .
```

## Errors

| Code | When |
|------|------|
| `E600` | Unknown account name |
| `E601` | `email::send` with empty `to` |
| `E602` | Total recipients over `limits.max_recipients` |
| `E603` | Account missing the required transport block |
| `E604` | `email::send` with neither `html` nor `text` |
| `E605` | Attachment over `limits.max_attachment_bytes` |
| `E606` | Account has no configured login and the `auth::get_token` fallback failed |
| `E607` | Account has no configured login and no credential is stored for it |
| `E608` | Credential payload missing `username` / `password`, or `username` / `access_token` for an OAuth credential |
| `E609` | Address parse / MIME build failure |
| `E612` | IMAP `UID SEARCH` failed |
| `E613` | Folder not in account's `imap.folders` config |
| `E614` | IMAP connect / TLS handshake / greeting failed |
| `E615` | Plain (non-TLS) IMAP refused, or an OAuth access token over SMTP with `starttls: false` |
| `E616` | IMAP login failed (for an OAuth token from `auth::get_token`: expired or refused, and no fresh token worked) |
| `E617` | IMAP `SELECT` failed |
| `E619` | IMAP body fetch / MIME parse failed |
| `E620` | SMTP send failed, including a refused login (for an OAuth token from `auth::get_token`: expired or refused, and no fresh token worked) |
| `E621` | Response channel close failed |
| `E622` | Unknown flag name |
| `E623` | IMAP `STORE` failed |
| `E624` | IMAP `COPY` / `STORE \Deleted` fallback failed |
| `E625` | IMAP attachment-part fetch failed |
| `E626` | Attachment payload malformed (e.g. invalid base64) |
| `E627` | `email::move` partial: copy succeeded but `STORE \Deleted` failed — message in BOTH folders, reconcile |
| `E630` | The watches are kept in `state`, which has not answered or could not save one |
| `E631` | `email::message::watch` request is not valid |
| `E632` | The `watch_id` watches something else |
| `E634` | 100 watches are running already |
| `watch_not_found` | No watch has this `watch_id` |
| `E699` | Not yet implemented in 0.1.0 |
