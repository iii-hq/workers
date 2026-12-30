# identity

`identity` says who is on a team, for the workers that serve one engine's data
to other people's machines, such as the team board of
[`kanban`](https://github.com/iii-hq/workers/tree/main/kanban). One invite lets
a person into all of them, removing the person closes all of them, and what
someone writes is signed with a name that nobody else can take. It needs no
account anywhere: members come with an invite. Next to that, a provider
can vouch for the accounts of another service, as the
[`iii-cloud`](https://github.com/iii-hq/workers/tree/main/iii-cloud) worker does
for those of iii cloud.

## Install

```bash
iii call compose::add worker=identity
```

Install it on the machine the team is on and on each member's. Compose starts
it with its [`secrets`](https://github.com/iii-hq/workers/tree/main/secrets)
dependency, which keeps a member's token.

## Quickstart

On the machine the team is on, say what the others call you and where they
reach this engine (`wss://`, or `ws://` inside a private network), then invite
somebody:

```bash
iii call identity::team::setup name=clara url=wss://team.example.com
iii call identity::member::invite name=ana
```

```json
{ "id": "0b9c…", "name": "ana", "invite": "wss://team.example.com#idi_4f1c…",
  "expires_at": "2027-01-03T10:00:00.000Z", "existing": false }
```

With `existing: true` the name is of somebody who is on the team already, or was:
whoever uses the invite is that person, on one more machine. Give somebody new a
name of their own.

Send the invite to Ana as you would a password: it works once, for a week. She
passes it on her own machine:

```bash
iii call identity::join invite='wss://team.example.com#idi_4f1c…'
```

Her workers now reach the team, and both machines can read who is on it:

```bash
iii call identity::team::get                          # the team of this engine
iii call identity::team::get server=team.example.com  # a team this machine joined
```

### One link for everybody

An invite without a name is for the whole team, to post where only the team
reads it:

```bash
iii call identity::member::invite
```

Whoever opens it says what the team calls them and is in. The name has to be new:
not that of somebody there or of an agent, nor one that reads like it. It works for a week and for up to 100 machines, never makes an admin, and
stops when an admin takes it back (`identity::member::remove who=<id>`) or
removes anybody: the person removed may still have it.

With an [`invite_door`](#a-link-to-click) every invite also comes as `link`,
which opens in a browser. `identity::join` takes either form:

```bash
iii call identity::join invite='https://team.example.com/#idl_9d2e…' name=bruno
```

### Leave and remove

`identity::member::remove who=ana` takes her off the team, with all her machines
and the invites she made that nobody used yet. Whoever used one stays until you
remove them too. An admin (`identity::member::invite … admin=true`) can invite
and remove from their own machine, with `server`; anyone who came with an invite
can invite another machine of their own. Somebody who was removed comes back with a new invite, on the same
machine too: it takes the place of what that machine had.

### The door

An engine answers whoever reaches its port, so put an
[`rbac-proxy`](https://github.com/iii-hq/workers/tree/main/rbac-proxy) in front
of it and give the others the proxy's address, behind TLS. This is what it needs
in its configuration:

```yaml
rbac:
  auth_function_id: identity::authenticate
  session_max_age_ms: 3600000   # ask again who is there every hour
```

The proxy looks at a token when a machine connects. Without the second line, a
connection that is open when its person is removed stays open; the workers
behind it still stop answering that person at once.

A member then reaches the functions in `member_functions` and nothing else, and
an open invite only the function that exchanges it. What a member's machine
registers on the engine is under `member-<machine>::`, so it cannot take the
place of a worker of yours.

Without the proxy the workers still know who is who, but anybody who reaches
the port can call every function there. Do that only where everyone who can
connect may do that already.

### A link to click

Let the same proxy show browsers a page, and tell `identity` its address:

```yaml
# rbac-proxy, next to the rbac settings above
page_function_id: identity::invite-page
```

```yaml
# identity
invite_door: https://team.example.com   # or tunnel:<target>
```

The page has a button that opens the reader's own iii, at `localhost:3113`,
where they press **Join**; it also says what to do when there is no iii there
yet. The code is behind the `#` of the link, which a browser sends to no server.

A machine without a public address can use the
[`tunnel`](https://github.com/iii-hq/workers/tree/main/tunnel) worker with
`provider: opentunnel`, whose address stays the same after a restart: point a
target of it at the proxy and set `invite_door: tunnel:<target>`. `identity`
keeps that tunnel open and makes the links with its address. Give this door a
proxy of its own, which trusts no caller for coming from the same machine
(`loopback_auth`): through a tunnel everybody does.

`invite_door` is for people with an invite, and `url` of the team stays the
address for those a provider vouches for. They can be two doors.

## Configuration

```yaml
provider: ""            # on the team's engine: iii-cloud also lets in who the iii-cloud worker vouches for; empty: invites only
invite_door: ""         # https://… or tunnel:<target>: makes invites links; empty: they are pasted
member_functions:       # what a member may call through the proxy: ids, or <worker>::*
  - kanban::team::hello
  - kanban::team::call
  - chat-server::team::hello
  - chat-server::team::call
token_consumers:        # the workers here that get this machine's token of a team
  - kanban
  - chat-client
data_path: data/identity          # team.json and servers.json, in the Compose project
```

`team.json` holds hashes of the tokens and codes, never themselves.

## Serve a team from a worker

A worker that serves a team never keeps a list of people, a token or an invite.

**On the team's engine** it registers `<worker>::team::hello` and
`<worker>::team::call`, named in `member_functions`, both with
`.observable(false)`: through the proxy a member may observe what they may call,
and an observer sees what the others send. `identity::verify` refuses to answer
a function that can be observed. A machine says hello with its token. Ask whose
it is:

```rust
let person = iii.call(CallRequest::new(
    "identity::verify",
    json!({ "token": hello.token }),
)).await?;
// { "name": "ana", "display_name": "ana", "avatar_url": null, "admin": false,
//   "joined_at": "…", "machine": "7f8c…", "since": "…", "provider": "invite",
//   "expires_at": null }
```

- Tie the answer to the connection that said hello
  (`iii_sdk::current_invocation()`, `caller.worker_id`), and take who calls
  from there, never from a field of a payload.
- Store `name`. It is unique, never changes and is never given to anybody else,
  also after the person left. `display_name` is for showing.
- Let the connection go at `expires_at`, unless another hello came, and when
  `identity::on-change` says the person was removed or the machine left.
- To tell a machine of a change, call a function it registered. Behind the
  proxy its id begins with `member-<machine>::`. The machine learns that prefix
  from `rbac-proxy::session` and sends it in its hello; accept only the one of
  the machine you verified.

Where your worker keeps names of its own next to those of people, such as
agents, register `<worker>::team::names`, which answers `{ "names": ["…"] }`:
nobody new can pick one of them for themselves.

**On a member's machine** it reads `identity::servers::list`, connects to a
server's `url`, and asks `identity::token { server }` before every connection
and every hello. The token goes in `Authorization: Bearer` and in the hello,
and is kept nowhere else.

| Code | Means |
|---|---|
| `NOT_A_MEMBER` | The token is nobody's, or its person was removed |
| `NOT_JOINED` | This machine is not on that team; it needs an invite |
| `SIGN_IN_REQUIRED` | The person has to sign in with the provider |
| `IDENTITY_UNAVAILABLE` | Nobody can say now; the same call may work later. Also what a join says when the proxy closes the door on an invite that is no good any more: from outside, that looks like a server that is away |
| `INVITE_REFUSED` | The invite was used, taken back or is older than a week |
| `NAME_REFUSED` | Somebody has that name, or it cannot be one; the message has one that is free. The invite is not used |
| `NO_ACCOUNT` | No provider's worker is on this machine, so there is no account to come with |
| `ALREADY_JOINED` | This machine is on that team already; the invite is not used |
| `LEFT_HERE` | A worker joined with `unasked: true`, and the person had left that team on this machine |
| `CANNOT_KEEP_TOKEN` | The `secrets` worker of this machine is missing or cannot open its vault; the message says what to do, and the invite is not used |
| `NOT_ALLOWED` | Only an admin, or only a worker in `token_consumers`, may; or the function that asked `identity::verify` can be observed |
| `PERSON_ONLY` | An agent asked for what only a person does |

To save people from being told an address, a worker's page may ask
`identity::servers::find { having: "<worker>::status" }`: the teams that this
person's account opens and this machine is not on, on engines that have that
function. `name` is set on one the person is on already from another machine, and
`left` on one they left here. It joins nothing, and the servers put nobody on a
team for being asked. Which one to join is for the person to say, except one they
are on already and did not leave here.

```json
{ "teams": [{ "server": "team-box.iii.cloud", "url": "wss://team-box.iii.cloud/_iii/ws",
              "computer": "team-box", "host": "clara", "name": "ana", "left": false }] }
```

## Agents

An agent may read who is on a team. Setting a team up, inviting, removing,
joining and leaving are a person's: this worker answers `PERSON_ONLY` to a call
made in an agent's turn, through another worker too, whatever the chat's
permissions are. It cannot tell an agent that runs `iii call` in a terminal from
you, so keep that in mind where an agent has one.

## Add a provider

A provider is two or three functions that a worker registers, and `provider` in the
configuration of the team's engine names it. A member then joins with the
server's address instead of an invite: `identity::join url=wss://…`. Their
machine takes the one provider whose worker is there; with several, `provider`
says which. `accounts` in `identity::team::get` tells which one a team takes.

| Function | Runs on | Input | Output |
|---|---|---|---|
| `identity-<provider>::token` | the member's machine | `{ audience }` | `{ token, expires_at }` |
| `identity-<provider>::verify` | the team's engine | `{ token, audience }` | `{ subject, handle, display_name?, avatar_url?, machine, admin, expires_at }` |
| `identity-<provider>::servers`, optional | the member's machine | `{}` | `{ servers: [{ url, name }] }` |

`audience` is the server's `host[:port]`: a token is for one server, and
`verify` refuses another's with `NOT_A_MEMBER`. `verify` also refuses who the
team's owner did not let in; `identity` takes everybody it accepts. `subject` is
the account's id and `machine` the sign-in's (letters, digits and hyphens); both
stay the same when a token is renewed. The team's name for the person is made
from `handle` the first time and stays. Register both with
`.observable(false)`: tokens go through them.

Being an admin by `admin` ends when `verify` stops saying it. When the provider
does not let somebody in any more, their machines are out as their tokens end.
Nobody tells `identity` that they are gone, so remove them too: that also takes
back the invites they made.

`servers` says where the account leads, for `identity::servers::find`. List only
engines whose door takes the account's token by itself: each of them is sent one.
When nobody is signed in, fail with `SIGN_IN_REQUIRED`.

An invite and a provider work side by side, and a person removed from the team
stays out whatever the provider says, until somebody invites them again.

## Event functions

| Function | Args | Called when | Event (what observers receive as `input`) |
|---|---|---|---|
| `identity::on-change` | none; filter on `input.event`, `input.name`, `input.server` | The team of this engine changed, or this machine joined or left another one | `{ event, name, server, at }`: `team.setup`, `member.invited`, `member.joined`, `member.left` and `member.removed` with `name`; `server.joined` and `server.left` with `server` |

A machine that came with an account and stops renewing its token is in no
event: its `expires_at` passes.
