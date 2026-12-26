# email

Email worker for the iii engine. SMTP send + real-time IMAP read with
`IDLE` push. The worker refuses to fall back to polling: an IMAP server
without `IDLE` fails fast at startup with `E610`. Each inbound message is a
call of `email::on-new-mail`, made the moment the server pushes `EXISTS`;
observe that function to react to new mail.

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

Other entry points: `email::accounts::list`, `email::list`, `email::get`,
`email::search`, `email::flag`, `email::move`, `email::attachment::get`.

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
            sent_folder: "Sent"        # optional, see "Mail addressed to the person"
            username: ${SMTP_USERNAME}
            password: ${SMTP_PASSWORD}
      limits:
        max_attachment_bytes: 26214400        # 25 MiB
        max_recipients: 100                   # to + cc + bcc combined
        send_timeout_ms: 30000
        imap_connect_timeout_ms: 15000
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
| `email::on-new-mail` | none; filter on `input.account`, `input.folder` | iii delivers each call to every observer whose filters match | IMAP `IDLE` pushes a new message to a configured `(account, folder)` |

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

The event (`NewMailEvent`), once per inbound message:

```json
{
  "account":    "support",
  "folder":     "INBOX",
  "uid":        12345,
  "message_id": "<abc@mx.example.com>",
  "from":       "sender@example.com",
  "subject":    "Ticket #42",
  "snippet":    "first ~200 chars of body",
  "ts":         "2026-05-28T10:14:00+00:00",
  "authentication": { "dkim": "pass", "domain": "example.com", "aligned": true }
}
```

`authentication` is what the account's own provider verified about the
sender: the DKIM result read from the topmost `Authentication-Results`
header (the one the receiving server added; any instance below it is never
read). `dkim` is `pass`, `fail` or `none`; `aligned` is true when a passing
signature's domain is the `From` domain or its parent.

The call is event-driven off the server's `EXISTS` push, within
milliseconds of a new message landing in the watched folder. The worker
watches every folder listed in an account's `imap.folders`; an observer of a
folder no account lists receives nothing. While nothing observes the
function, the worker builds no event.

## Attention channel

The worker is also a channel for what needs the person (the control plane's
"needs you"): `email::attention::deliver`, `email::attention::withdraw` and
`email::attention::status`, which answer only the control plane (the worker
that registers `control-plane::status`). The control plane decides when to
deliver and what goes; the worker transports. Every project goes to the
channel, and only the address it sends to answers.

The channel uses the first account (by name) that has both `smtp` and `imap`
with `provider: imap`. Its manifest `pairing` is `config`: the worker calls
`control-plane::channels::pair` with that account's address (its label has the name of `from` too) at
start and whenever the configuration changes. There is no pairing code. Once the
channel sends somewhere, only the person changes it, in the Console: a changed
configuration asks them, and they may write another address there
(`email::attention::connect {sends_to}`), which gets one mail that says so. After the person disconnects the channel in the Console, only
their Connect (`email::attention::connect {connected: true}`) brings it back; mail
to the person is still reported.

- **Delivery.** A mail to that address whose `Message-ID` is
  `<{item_ref}.iii@{domain of the account's from}>`; the subject and body hold
  the machine, the project, the kind and, for an approval, the function id or, of a fix that asks to be sent to
  GitHub, what it does and changes.
  A question always carries its text and its lettered options (`A.`, `B.`, ...).
  `email::attention::status` returns `{ready, account}`, the address mail is
  sent from.
- **Answer.** Reply to the delivery; `In-Reply-To` names the item. The first
  non-quoted line of the text body is `approve` or `deny` for an approval. For
  a question, a letter (`A`, `B`, ...) is sent as `option_index` and the control
  plane maps it to the option; anything else is sent as your own text. A reply
  from any other address, to an old mail too, changes nothing and is told so. The
  worker sends `sender {id, verified, label}` and `given_in`
  (the `From` address; `verified` is true when the provider's
  `Authentication-Results` says `dkim=pass` aligned with the `From` domain, for
  the record only).
- **Terminal wait.** An agent waiting in a terminal (`terminal_wait`) arrives
  as "<agent> waits for you in the terminal." Reply `approve` or `deny` on the
  first line, or write your answer there (sent as `answer` with `text`).
- **Withdraw.** A sent mail cannot be taken back, and a closing mail is noise,
  so nothing is sent (a person who answered by mail already got "Your answer was
  applied."). A later reply is told where the item was resolved. The worker
  remembers the last 256 deliveries and outcomes in memory only.

The worker sends a short answer to whoever replied: applied, already resolved,
"That answer does not fit this item. Nothing was changed." or "That could not
be applied. Try again." A refusal never names the item.

## What arrives while the machine is off

Once the control plane takes this account as a place it sends to, the state
(scope `email`, key `inbound:read:<account>:<folder>`) keeps the last mail handed
over in each watched folder. At each connection the worker hands over what came
since, oldest first: reports and answers alike. A mail nobody took is offered
again every 1 to 60 seconds and holds the ones after it, so nothing is lost,
goes out of order or goes twice. A folder the server numbered again
(`UIDVALIDITY` changed) starts from its newest mail. Without a control plane there
is no mark and nothing older is read, and `email::on-new-mail` keeps telling its
observers only what arrives while the worker is connected.

## Mail addressed to the person

The same account that serves the attention channel (and any other account with
both `smtp` and `imap`) also reports the mail people send the person, so the
control plane can show it and the person can answer it. The manifest carries
`inbound: {reply: "email::inbound::reply", sends_as: "person"}`.

- **What is reported.** A new message in `INBOX` is sent to
  `control-plane::messages::received` with `why: to` when the account's address
  is in `To` or `Cc`; it did not come from the account itself; it has no
  `List-Id` or `List-Unsubscribe`, `Auto-Submitted` is absent or `no`, and
  `Precedence` is not `bulk`, `list` or `junk`; and it is not an answer to a
  delivery of the attention channel (those stay with `channels::reply`).
- **The conversation.** `thread_ref` is the first id of `References`, else the
  `In-Reply-To`, else the message's own `Message-ID`. `where` is
  `{kind: email, label: subject}`; `text` is the text part up to 24 KiB;
  `from.label` is the display name, else the address. Attachments go by name only.
- **The answer.** `email::inbound::reply {thread_ref, text, in_reply_to?}`
  (only the control plane may call it) sends from the same account: To the
  sender, Cc the others of `To` and `Cc` without the account, `Re: <subject>`
  (never `Re: Re:`), `In-Reply-To` and `References`. It answers
  `{message_ref, at}` or `{refused: {reason: "failed"}}`. What it needs
  (sender, Cc, subject, last message id) is kept per `thread_ref` in the
  engine's `state` worker, scope `email`, key `inbound:thread:<thread_ref>`. A
  conversation whose mail is not known to the worker (it was reported by
  another instance, or the state was cleared) cannot be answered.
- **`imap.sent_folder`.** Optional, per account: the folder sent mail lands in
  (`Sent`, `[Gmail]/Sent Mail`). IDLE watches it as well, and a mail there that
  belongs to a conversation already reported is reported as the person's own
  (`from.me`, no `why`), which closes the item. Without it, an answer given in
  another mail program is not seen. Mail the worker sent itself is not reported
  twice. The folder is not one `email::list` and the other reads accept: it is
  only watched.
- **Local mail servers.** `imap.tls: false` is accepted only for a password
  login on a loopback host (`localhost`, `127.0.0.1`, `::1`), for a local test
  server such as GreenMail; anywhere else plain IMAP is refused (`E615`).

## Local development & testing

```bash
# In one terminal: start the engine
iii

# In another: build & run the worker
cargo run --release -- --url ws://127.0.0.1:49134 --config ./docs/examples/config.yaml
```

The worker registers 8 functions, the two `email::attention::*` functions, `email::inbound::reply` and `email::on-new-mail`, then spawns one
persistent IMAP+IDLE supervisor per `(account, folder)` configured with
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
| `E610` | IMAP server lacks IDLE — refusing to fall back to polling |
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
| `E699` | Not yet implemented in 0.1.0 |
