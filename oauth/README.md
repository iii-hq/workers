# oauth

`oauth` signs in to providers such as Google, Microsoft and Tailscale and keeps
the tokens fresh. Other workers ask it for an access token with
`auth::get_token`:
[`email`](https://github.com/iii-hq/workers/tree/main/email) reads a Gmail or
Microsoft 365 mailbox without an app password, and
[`tailscale`](https://github.com/iii-hq/workers/tree/main/tailscale) manages
your network, without either of them holding a key that lasts. Each token names
the workers that may read it. The renewal token and your app's secret never
leave `oauth`, and an agent gets no token at all.

## Install

```bash
iii call compose::add worker=oauth
```

Compose adds its dependencies too: `secrets` keeps the tokens, and `http`
serves the sign-in link.

## Quickstart

### Gmail for `email`

1. In the [Google Cloud console](https://console.cloud.google.com/apis/credentials),
   create an OAuth client of the type **Web application** with this redirect
   address, exactly:

   ```text
   http://127.0.0.1:3111/oauth/callback/google
   ```

   `google` at the end is the provider's name in the settings below. If iii's
   `http` worker listens on another port (`iii call http::status` says it), use
   that one.
2. Store the client's secret, readable by `oauth` alone. `read` keeps it out of
   your shell history:

   ```bash
   read -rs GOOGLE_CLIENT_SECRET
   iii call secrets::set --json '{"name": "GOOGLE_CLIENT_SECRET", "consumers": ["oauth"]}' \
     value="$GOOGLE_CLIENT_SECRET" manager_token="$(cat ~/.config/iii/secrets/manager.token)"
   ```

3. Put the provider and the token into the settings (**Settings → Workers →
   oauth**, stored in `./config/oauth.yaml`):

   ```yaml
   providers:
     google:
       issuer: https://accounts.google.com
       client_id: 1234.apps.googleusercontent.com
       client_secret: secret://GOOGLE_CLIENT_SECRET
       authorize_params: { access_type: offline, prompt: consent }
   tokens:
     email::support:
       provider: google
       scopes: ["https://mail.google.com/"]
       readers: [email]
   ```

   `email` asks for `email::<account>`, so this token is for its account
   `support`. Give that account a `username` and no `password`.
4. Sign in. The call answers an address; open it in a browser on the same
   computer:

   ```bash
   iii call oauth::sign_in::start token=email::support
   ```

   ```json
   {"login_id": "q3Zf0nJcVtW8xK2a",
    "url": "http://127.0.0.1:3111/oauth/start/…", "expires_at": 1798500600}
   ```

`email` works from here on. Without `access_type: offline` Google gives no
renewal token, and the sign-in ends after an hour. While your Google app is in
testing, Google ends each sign-in after seven days.

### Okta

Create an OIDC **Web Application**, assign the user and enable **Authorization
Code** and **Refresh Token**. For a provider named `okta`, register
`http://127.0.0.1:3111/oauth/callback/okta` (replace the origin if needed).
Set `issuer` to `https://DOMAIN.okta.com` for Okta APIs or to the exact custom
issuer, such as `https://DOMAIN.okta.com/oauth2/default`, for your own API.
Set `token_endpoint_auth_method` to the app's registered method
(`client_secret_basic` by default, or `client_secret_post`). For a Native
Application with PKCE, use `none` and omit `client_secret`. Request `openid`,
`offline_access` and the scopes your reader needs.

### Tailscale without a person

Create an [OAuth client](https://tailscale.com/kb/1215/oauth-clients) in the
Tailscale admin console, store its secret as `TAILSCALE_CLIENT_SECRET` as
above, and add:

```yaml
providers:
  tailscale:
    token_url: https://api.tailscale.com/api/v2/oauth/token
    client_id: k123
    client_secret: secret://TAILSCALE_CLIENT_SECRET
    grant: client_credentials
tokens:
  tailscale:
    provider: tailscale
    scopes: ["devices:core:read"]
    readers: [tailscale]
```

Nobody signs in for it. `tailscale` gets a token when it first asks.

### See how they stand

```bash
iii call oauth::tokens::list
```

```json
{"tokens": [{"name": "email::support", "provider": "google", "state": "works",
  "worked_at": 1798500012, "expires_at": 1798503611,
  "rights": ["https://mail.google.com/"], "missing": [], "readers": ["email"]}]}
```

`needs_sign_in` means that the sign-in has ended: start another one.
`unreachable` means that the provider did not answer; the sign-in is kept.
`blocked` comes with a `reason`, such as `app_secret_missing`. To sign out, call
`oauth::tokens::remove token=email::support`: it ends the token at the provider,
where that is possible, and deletes it. Google then ends every token this account
has for the same Google Cloud project, so other tokens of yours may need a new
sign-in too.

## Configuration

```yaml
public_url: ""       # where a browser reaches iii's http worker; empty: on this machine
providers:
  google:            # your name for it: lower-case letters, digits, - and _
    issuer: https://accounts.google.com   # or authorize_url and token_url
    client_id: 1234.apps.googleusercontent.com
    client_secret: secret://GOOGLE_CLIENT_SECRET   # or env://NAME; never the value
    authorize_params: { access_type: offline }     # more for the sign-in address
    grant: authorization_code             # or client_credentials: no person
tokens:
  email::support:    # the name workers ask for
    provider: google
    scopes: ["https://mail.google.com/"]
    readers: [email] # the workers that may read it; empty: nobody
```

The settings are the entry `oauth` of the `configuration` worker (or
`III_CONFIG_NAME`) and take effect without a restart. Settings that don't hold
change nothing: the last good ones stay in use until `oauth` is started again,
and `oauth::tokens::list` says
what is wrong in `settings_problem`.

- **`readers`** stands only here. Whoever may write iii's configuration decides
  who gets a token, so keep `configuration::set` from your agents: see
  [`approval-gate`](https://github.com/iii-hq/workers/tree/main/approval-gate#agent-exposure).
  `queue`, `fp`, `code-runner`, `workflow`, `cron` and other workers that call
  for others in their own name are refused, since their agents and schedules
  would get the token.
- **`issuer`** has to be written exactly as the provider writes it. Microsoft
  365 needs your tenant's: `https://login.microsoftonline.com/<tenant-id>/v2.0`,
  with the scopes `https://outlook.office.com/IMAP.AccessAsUser.All`,
  `https://outlook.office.com/SMTP.Send` and `offline_access`. `common` in the
  place of the tenant is refused, because its description names another issuer.
  Microsoft takes no redirect address with `127.0.0.1`: set `public_url` to
  `http://localhost:3111` and register that.
- **`public_url`** is an address of your own over https, if you sign in from
  another device than the one iii runs on. The redirect address at the provider
  starts with it then. Empty, the link goes to this machine, on the port the
  `http` worker has.
- **Another address or `client_id`** ends a stored sign-in: it belongs to the
  old one and is never sent to the new one.
- **A token you delete from the settings** answers nobody any more. Its secret
  stays until you call `oauth::tokens::remove` with its name.

### If another worker already answers `auth::get_token`

Start `oauth` with `--hands-out id-tokens`, or `OAUTH_HANDS_OUT=id-tokens`. It
then leaves that function alone and hands out ID tokens only (see below). Each
token in its settings needs `openid` among its `scopes` and a person who signs
in; settings with any other token are refused, with its name. A value it doesn't
know ends the start.

## Who is signed in

A token with `openid` among its `scopes` has an ID token too: the provider's
word for who signed in. The workers in its `readers` get it from
`auth::get_id_token`, with its own end. `oauth` renews it with the access token
and doesn't check its signature. Whoever takes it checks that, the issuer, the
client id and the end.

**An ID token alone doesn't show who sends it.** So such a worker can start the
sign-in itself with `auth::sign_in_for`, and give a public key along. The person
sees which worker asks and where they sign in, and goes on from there. The
provider puts the key into the ID token, as the `nonce`:

```text
base64url(SHA-256("iii-oauth-key-v1\n" + bind_key))
```

`auth::sign_in_result` says how the sign-in stands. `auth::get_id_token` answers
that token as `first_id_token` for as long as the sign-in lasts, also after its
end, and the newest one beside it. Whoever takes them asks for a signature with
that key. If the provider doesn't return the `nonce`, the sign-in fails. With
another key, or without one, somebody signs in again and the old tie is gone.

**Whoever takes both tokens checks both signatures,** and that `iss`, `sub` and
`aud` are the same in both. `oauth` doesn't compare them. The end counts for the
newest only.

**Only register redirect addresses for a team's client id that lead back to the
browser's own machine** (`http://127.0.0.1:…`), or to a machine that whoever runs
the team runs. Whoever runs a registered address can receive another member's
sign-in there.

If a provider sends no new ID token with a renewal, the old one counts until its
end. Then the answer is `NEEDS_SIGN_IN`, and the access token goes on.

A token whose `readers` are `identity` or `identity-…` needs a `client_id` of its
own, and has no other readers. `oauth` refuses settings where it is otherwise.

## Event functions

`oauth::on-changed` is called with `{ token }` after somebody signed in, after a
sign-in has ended, and after a token was removed; not after a renewal. Any
worker may observe it:

```rust
use iii_sdk::{Capture, Source};
use serde_json::json;

iii.observe(
    Source::function("oauth::on-changed")
        .filters(json!({ "input.token": { "$eq": "email::support" } }))
        .capture([Capture::Output]),
    "my-worker::on-token-changed",
);
```

## What it protects, and what it does not

- **The list of readers goes by the name a worker gives itself.** It keeps
  honest workers apart and stops no dishonest one. In the same way `oauth` tells
  your pages and your terminal from a worker by name only, and it can't tell
  whether you or an agent with a shell typed `iii call`. That holds for removing a
  sign-in too, and a removal can't be undone: somebody has to sign in again. Each
  sign-in that is started and each removal is logged, with who asked.
- **`oauth` holds many keys in one place.** Whoever can read its secrets, or run
  code as this worker, has all of them. Whoever can write its settings can name
  the address a provider's `client_secret` is sent to.
- **A token stays out of the traces on both sides of the call.** `oauth` records
  no payloads, and iii's SDK records what a worker's own functions get and answer,
  not what it gets from a call. A reader that hands the token on through a function
  of its own can put it into its own traces; `III_DISABLE_TRACE_PAYLOADS=1` keeps
  payloads out. Never put a token into an error's text or an address.
- **The code of a sign-in, its `state` and its cookie may end up in traces of the
  `http` worker.** Each works once, and the code only together with a value that
  never leaves `oauth` (PKCE).
- **Signing in again doesn't end the earlier sign-in at the provider.** `oauth`
  replaces its tokens and keeps none of them, but the provider may go on listing it.
  Ending it could end the new one too, as it does at Google. To have it ended, remove
  the token before you sign in again, or end it later in your account at the provider.
- **A sign-in under way is lost when `oauth` restarts.** Start it again. Stored
  tokens are not affected.
