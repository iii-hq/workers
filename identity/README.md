# identity

`identity` tells a listener which person opens a connection. Your people sign
in with the provider you already have (Okta, Entra ID, Google Workspace,
Keycloak, Authentik, or any other that speaks OpenID Connect), and only those
you allow get through that listener. Each person gets a lasting id of iii's
own.

It is a sign-in function, the kind the engine's RBAC listener and
[`rbac-proxy`](https://github.com/iii-hq/workers/tree/main/rbac-proxy) take as
`auth_function_id`, so you don't have to write one. Somebody who uses iii alone
on one computer doesn't need it.

**It guards the listener that names it, and nothing else.** The engine's other
ports stay as open as they are. Whoever reaches the engine's own port
(49134 by default) can still do everything, so keep that port to machines you
trust.

## Install

```bash
iii call compose::add worker=identity
```

## Quickstart

1. **Register a client at your provider,** for this listener alone. Note its
   client id. Have the provider put the person's groups into the ID token.
2. **Fill in the settings,** in the Console under **Settings → Workers →
   identity**, or in `./config/identity.yaml`:

   ```yaml
   issuer: https://login.example.com/realms/work
   client_id: iii-listener
   allowed_groups: [iii-users]
   ```

3. **Begin the list of people.** Only you can, so it takes the manager token.
   `III_CALL_DEFAULTS` hands it over; as an argument, other users of this
   computer could see it while the command runs:

   ```bash
   III_CALL_DEFAULTS='{"default": {"identity::people::create": {"manager_token": "'"$(cat ~/.config/iii/identity/manager.token)"'"}}}' \
     iii call identity::people::create
   ```

   Then see whether everything is there:

   ```bash
   iii call identity::status
   ```

   ```json
   {"ready": true, "issuer": "https://login.example.com/realms/work",
    "client_id": "iii-listener", "people": 0,
    "manager_token": "/home/me/.config/iii/identity/manager.token"}
   ```

4. **Name the function in the listener,** here `rbac-proxy`'s settings:

   ```yaml
   rbac:
     auth_function_id: identity::admit
     session_max_age_ms: 3600000   # sign in again after an hour
     expose_endpoints:
       - match("/")
     expose_functions:
       - match("orders::*")
   ```

5. **Connect with the person's ID token.** `iii call` and the SDKs send
   `III_TOKEN` as `Authorization: Bearer`:

   ```bash
   III_TOKEN="$ID_TOKEN" iii call --engine ws://proxy.example:49200 orders::list
   ```

   This worker doesn't run the sign-in itself. Any OpenID Connect client gets
   you the token, as with `kubectl`.

## Configuration

| Setting | Default | |
|---|---|---|
| `issuer` | none | The provider's issuer URL, exactly as its tokens name it, with or without the slash at the end. `https://`, or `http://` on this computer |
| `client_id` | none | The client registered for this listener. **Use it for nothing else:** whoever gets hold of a token made for it can come in here |
| `groups_claim` | `groups` | The claim that lists a person's groups |
| `allowed_groups` | none | Whose people may come in, spelled as in the claim |
| `everyone` | `false` | Instead of `allowed_groups`: let in everybody the provider signs in for this client. Not for a provider where anybody can get an account |
| `max_token_age_s` | `600` | How long ago the token may have been issued when a connection opens, 60 to 3600 |
| `known_for_s` | `43200` | How long after the sign-in `identity::who` still names a connection's person, 60 to 86400. Then they connect again |
| `data_dir` | `data/identity` | Where `people.json` lies |

**While something is missing or wrong, nobody gets in.** That goes for the
list of people too. `identity::status` says what is missing. A change of the
settings counts from the next connection.

Notes for some providers:

- **Entra ID** leaves the groups out of the token when a person is in too many
  (200), and says so. That person is refused, because nobody can tell whether
  they are still in an allowed group. Assign app roles instead and set
  `groups_claim: roles`, or have it send only the groups assigned to the app.
- **Google** sends no groups. Use a client of the type *Internal*, which only
  your organisation's people can sign in to, and `everyone: true`.
- **Keycloak** and others need a mapper that adds the groups to the ID token.

## What is checked

The signature, with the keys the provider lists; the issuer; the audience,
which must be the client id and nothing beside it; the expiry; how long ago the
token was issued; that it is an ID token and not an access or logout token; that
it is the person's own and not one with which somebody acts for them (`act`); and
the groups. No header but `Authorization` counts, and neither do the address or
the URL.

The provider's keys are fetched on the first sign-in, then once an hour, and
earlier when a token is signed with one that isn't known yet, but not twice
within 30 seconds. If the provider can't be reached, the last ones are used for
up to six hours.

## What the listener gets

```json
{"allow_function_registration": false,
 "context": {"user_id": "per_4f1c0c1e6a5b4b0f9f1f6b0f3d9a7c21", "groups": ["iii-users"]}}
```

- **`context`** goes to the listener's middleware and registration hooks. The
  functions that are called don't see it; they ask `identity::who`.
- **`user_id`** stays the same for a person whatever their name or address
  becomes. It belongs to the issuer and the subject there, so a new provider
  makes new ids.
- **`groups`** is absent when the token names none. That doesn't mean that the
  person is in none.
- **Signed-in people can't register functions.** They call what the listener
  exposes.

## Whom is this call for?

A worker asks with the `caller` of the invocation it handles:

```bash
iii call identity::who --json '{"caller": {"worker_id": "0b7c…"}}'
```

```json
{"person": {"id": "per_4f1c0c1e6a5b4b0f9f1f6b0f3d9a7c21", "groups": ["iii-users"]},
 "proof": "connection"}
```

| Answer | Means |
|---|---|
| a person, `proof: "connection"` | The connection that makes the call was signed in by this person |
| `person: null`, `proof: "none"` | Nobody is known. Refuse what only a person may do |
| `person.id: "local"`, `proof: "none"` | No sign-in was ever set up here: there is one person, whoever uses this computer |

- **`null` is not `local`.** Don't treat a call nobody is known for as the
  owner's.
- **A relay is nobody.** A call that comes through `queue`, `cron`, an observer,
  the harness or any other worker has that worker as its caller, and the answer
  is `null`. Don't guess the person from anything else in the call.
- **The answer is for you.** If you pass it on, it proves nothing to the next
  worker.
- **Turning somebody off counts at once,** also on connections that are open.
- **After a restart of this worker, or a change of its settings, everybody is
  unknown** until they connect again. `identity::status` counts the connections
  it knows and those it doesn't.

If the engine never reports that a connection ended, nothing marks its id as
used. Somebody who knows that id could then sign in under it and have its last
calls count as theirs.

It needs an engine that tells the sign-in function the connection's id
(`connection_id`). With an older one, and behind `rbac-proxy`, people get in and
stay unknown.

## Functions

| Function | Purpose | Agents |
|---|---|---|
| `identity::admit` | The sign-in function | denied |
| `identity::who` | Which person the call you handle is for: `{caller}` | denied |
| `identity::people::create` | Begin an empty list where there is none: `{manager_token}` | denied |
| `identity::people::list` | Everybody who has signed in: id, name, issuer, subject, on or off, first and last seen | ask |
| `identity::people::set` | Turn a person off or on again: `{id, on, manager_token}` | denied |
| `identity::status` | Whether people can sign in and, if not, what is missing | allowed |

None of them can be observed: an observer would get a copy of the token.

Somebody who is refused reads in one sentence whether to sign in again, to try
later, or that they may not come in. For anything wrong with the token itself
it's the same sentence. Which check it was is in this worker's log, without the
token.

### Turning somebody off

```bash
III_CALL_DEFAULTS='{"default": {"identity::people::set": {"manager_token": "'"$(cat ~/.config/iii/identity/manager.token)"'"}}}' \
  iii call identity::people::set id=per_4f1c… on=false
```

The manager token shows that it is you and not some worker. It lies in a file
that only you can read, or in `III_IDENTITY_MANAGER_TOKEN`.

**An open connection stays open,** but `identity::who` no longer names the
person. The token is checked when a connection opens, so somebody turned off,
here or at the provider, keeps theirs until it ends. `rbac-proxy`'s `session_max_age_ms` ends it for you.

## Limits

- **Whoever may change these settings decides who gets in,** through `issuer`
  and `allowed_groups`.
- One provider at a time, and no sign-in page: browsers can't send the header.
- `people.json` says who came in, with names. If it is lost, or you change
  `data_dir`, nobody gets in until you put it back or begin a new list. A new
  one gives everybody a new id and has forgotten who was turned off, so take
  somebody out of the allowed groups at the provider as well.
- **`local` comes back only when both are deleted.** Beginning a list also writes
  `data/identity/sign-in-set-up` in the project folder, wherever `data_dir`
  points. While that file or the list is there, `identity::who` answers `null`
  and not `local`, also when the settings are lost. Whoever can delete both in
  the project folder can bring it back.
