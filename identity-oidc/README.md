# identity-oidc

`identity-oidc` lets people onto a team with the account they already have at
your company's sign-in: Keycloak, Authentik, Entra ID, Okta or any other OpenID
Connect provider that lists a person's groups in its ID tokens. Nobody needs an
invite, and whoever leaves the group is off the team as their token ends.

It is a provider for the
[`identity`](https://github.com/iii-hq/workers/tree/main/identity) worker, which
keeps the team. Workers that serve a team notice nothing of it.

## Install

```bash
iii call compose::add worker=identity-oidc
```

Install it on the machine the team is on and on each member's. A member's
machine also needs the [`oauth`](https://github.com/iii-hq/workers/tree/main/oauth)
worker, which signs in there and keeps the sign-in fresh.

## Quickstart

### At the provider

Register a client for this team's server:

- A public client with the authorization code flow and PKCE.
- The redirect address `http://127.0.0.1:3111/oauth/callback/team`. `team` is
  the provider's name in the settings of `oauth` below.
- **Only register redirect addresses for a team's client id that lead back to the
  browser's own machine (`http://127.0.0.1:…`), or to a machine that whoever runs
  the team runs.** Whoever runs a registered address can receive another member's
  sign-in there.
- The ID token has to list the person's groups. At Keycloak, add a mapper of the
  type **Group Membership** with **Full group path** off. People need its role
  `offline_access` too, which they have by default.

### On the machine the team is on

Set the team up as the README of `identity` says, then
**Settings → Workers → identity-oidc**:

```yaml
issuer: https://login.example.com/realms/work
client_id: iii-team
allowed_groups: [iii-users]
admin_groups: [iii-admins]   # may invite and remove others
```

And in the settings of `identity`:

```yaml
provider: oidc
```

### On a member's machine

In the settings of `oauth` the provider, and a token with the address of the
team's server in its name:

```yaml
providers:
  team:
    issuer: https://login.example.com/realms/work
    client_id: iii-team
tokens:
  identity-oidc::team.example.com:
    provider: team
    scopes: [openid, profile, offline_access]
    readers: [identity-oidc]
```

Sign in, open the address it answers, and join:

```bash
iii call identity-oidc::sign_in server=team.example.com
iii call identity::join url=wss://team.example.com
```

Check before you sign in that the server is the one you mean to join and that the
page names the provider you know. `identity-oidc` itself needs no settings here,
and `identity` finds it. Only if another provider's worker is here too, such as
`iii-cloud`, set `provider: oidc` in the settings of `identity`.

## Configuration

| Setting | Default | |
|---|---|---|
| `issuer` | none | The provider's issuer URL, exactly as its tokens name it. `https://`, or `http://` on this computer |
| `client_id` | none | The client registered for this team's server |
| `groups_claim` | `groups` | The claim that lists a person's groups |
| `allowed_groups` | none | Whose people may come in. Empty: nobody |
| `admin_groups` | none | Whose people are admins of the team. They also have to be let in |
| `everyone` | `false` | Anybody with an account there gets in, instead of `allowed_groups`. Only for a provider that has nobody but your people |
| `max_token_age_s` | `3600` | How long a token counts after it was issued, at most: 60 to 86400 |

While `issuer`, `client_id` or the groups are missing, or the settings can't be
read, nobody comes in with an account. Invites keep working.

**If your provider's ID tokens last longer than an hour,** shorten them there or
raise `max_token_age_s`. Otherwise a member is turned away from the first hour
until their token ends.

## Who somebody is

- **A person is the issuer's `sub`,** never an email address: addresses change
  and are given to somebody else.
- **The team's name for them** is made from `preferred_username`, without what
  follows an `@`. `identity` keeps the first one for good.
- **A machine is its key.** The first sign-in makes one. It lies in the machine's
  `secrets`, which hands it to `identity-oidc`.

## Why a token is worth nothing elsewhere

An ID token names the client it was made for and no server. Shown as it is, it
could be used by the server that got it to be that person at another team. So a
member's machine never shows the ID token alone:

- The sign-in is tied to the machine's key, by the `nonce` in the ID token.
- What the machine shows is signed with that key, for one server, and counts for
  five minutes. Another server refuses it, and nobody else can sign a new one.

[OpenPubkey](https://github.com/openpubkey/openpubkey) does the same for SSH. All
the same, give each team's server a client of its own: the provider's own log and
rules then tell the teams apart. `oauth` wants that too: a token that
`identity-oidc` reads shares its client with no other token.

## What it accepts

Two ID tokens that the provider signed for `client_id` alone, for the same
person: the one of the sign-in, which may have ended, and the newest one, which
has to be valid and no older than `max_token_age_s`. It refuses access
tokens, logout tokens, tokens with which somebody acts for the person (`act`), and
tokens that leave the groups out because there are too many. The refused read one
short sentence; which check it was is in this worker's log, without the token.

When the provider drops the key that signed the first one, the server goes by what
it checked before: `data/identity-oidc/ties.json` in the project folder says which
person signed in on which machine. It holds no token and no key, and forgets a
machine that wasn't there for 90 days. A machine it doesn't know signs in again.

The provider's keys come over `https://`. They are kept for an hour and read
again when a token names an unknown one, and only from the issuer's own host or a
public address. If the provider can't be asked, the last ones count for six hours
at most.

## Tried with

Keycloak and Authentik, with made-up people who join, change groups and leave.
[`tests/providers`](https://github.com/iii-hq/workers/tree/main/identity-oidc/tests/providers)
does it each Monday, and what it found last is in
[its runs](https://github.com/iii-hq/workers/actions/workflows/identity-oidc-providers.yml).
Entra ID and Okta haven't been tried.

## Limits

- **Somebody you take out of the group stays until their token ends,** at most
  `max_token_age_s`. `iii call identity::member::remove who=…` takes them off at
  once.
- **Signing out at the provider doesn't end it.** At Keycloak and Authentik a
  machine stays on the team, because `offline_access` outlives signing out.
  Turning the account off or taking it out of the group does end it. At Keycloak
  you can also revoke the person's access under **Users → Consents**. All of that
  counts when a machine's current token ends, at most `max_token_age_s`. To sign
  out one machine, call
  `oauth::tokens::remove token=identity-oidc::team.example.com` on it.
- **Signing in again leaves the earlier sign-in in the provider's list.** To have
  it ended there, remove it as above before you sign in again.
- **A member's token goes to the worker that holds the name `identity`,** and
  the engine gives a name to one running worker at a time. On iii's default
  listener, which trusts every worker that reaches it, another worker can take
  the name while `identity` isn't running.
- **Nobody tells `identity` that they left the company.** The invites they made
  stay good for up to a week, so remove them there too.
- **One provider for a team.**
