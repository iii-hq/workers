# chat-server

`chat-server` keeps a team's chat on one engine: channels, direct messages,
threads, reactions and files, with nothing at a third party. People use it from
their own machines with
[`chat-client`](https://github.com/iii-hq/workers/tree/main/chat-client), which
has the screens. Private channels and direct messages arrive here encrypted and
stay so: whoever runs this engine cannot read them.

## Install

```bash
iii call compose::add worker=chat-server
```

Install it on the one computer that is always on, such as a computer of iii
cloud. Compose starts it with
[`identity`](https://github.com/iii-hq/workers/tree/main/identity), which knows
who is on the team.

## Quickstart

Name the team's computer and say where the others reach it, then invite
somebody:

```bash
iii call identity::team::setup name=team-server url=wss://team.example.com
iii call identity::member::invite name=ana admin=true
```

The name is the computer's, not yours: you get an invite like everybody else.
Every invite carries the address. If it was wrong, or changed, run
`identity::team::setup` again with the same name and the right one, or press
**Change** in Team chat on this computer, and make the open invites again.
Send each invite as you would a password, since it works once. The person pastes it
into **Team chat** on their own machine, and lands in `#general`.

```bash
iii call chat-server::status
```

```json
{ "members": 4, "people": 3, "connected_machines": 5, "conversations": 6,
  "messages": 412, "files": 9 }
```

### The door

An engine answers whoever reaches its port. Put an
[`rbac-proxy`](https://github.com/iii-hq/workers/tree/main/rbac-proxy) in front
of it, behind TLS, and give the others the proxy's address:

```yaml
rbac:
  auth_function_id: identity::authenticate
  session_max_age_ms: 3600000   # ask again who is there every hour
```

A member's machine then reaches two functions of this worker,
`chat-server::team::hello` and `chat-server::team::call`, and nothing else on
the engine. Somebody removed with `identity::member::remove` is out at once, on
all their machines.

### On a computer of iii cloud

iii cloud is the door there, and it knows people by their account: no proxy, no
invites. Set `provider: iii-cloud` in the settings of `identity`, use
`wss://<address>.iii.cloud/_iii/ws` in `identity::team::setup`, and share the
computer with the team there. Whoever opens Team chat signed in to iii cloud finds
it and presses **Join**. More in
[`iii-cloud`](https://github.com/iii-hq/workers/tree/main/iii-cloud).

## Configuration

```yaml
data_path: data/chat-server   # messages, sealed keys and files, in the Compose project
max_file_mb: 25               # the largest file a person can send, 1 to 200
host_can_chat: false          # let who works at this machine chat from this same engine, without a token
```

- **Back `data_path` up.** It is the only complete copy. A person's machines
  keep what they have read, not everybody's messages.
- The data has a version: an older chat-server may not open that of a newer
  one.
- Update the server before the people if you can: what a newer chat-client can
  write in an open channel is not offered while the server would refuse it.
- A machine with chat-client 0.1.3 or before makes no private channel here and
  renames none, for it would tell the server the name. It is asked to update. The
  rest goes on, and it shows the name of digits for the new ones.
- Leave `host_can_chat` off on a computer several people reach directly: any
  of them could be the host. It takes effect at once; the other two are read when
  the worker starts.

## What the server can and cannot see

| | Open channels | Private channels and direct messages |
|---|---|---|
| Text, file names and contents | Yes | No |
| What the channel is called and what it is for | Yes | No |
| Who talks to whom, when, how much, and what each has read | Yes | Yes |
| What a person keeps for themselves, such as a star | – | Only that it changed, and when |
| Changing a message without being noticed | No, each is signed | No |
| Holding a message back, or not delivering it | Yes | Yes |

- "The server" here is also whoever reads its disk, its database or a copy of
  them, such as the company that runs the computer: what it can not see is
  encrypted on people's machines and has no key there.
- **A private channel has a name of digits here**, such as
  `private-3f9a0c…`. What its people call it is encrypted like a message. One
  that was made with chat-client 0.1.3 or before keeps, in its signed history,
  the names and topics it had until then, and the server could read those. To
  be rid of them, make a new channel.
- **What people say of themselves is not encrypted**: their status, their title,
  the time zone of the machine they are at, and until when they paused their
  notices, which is how the others see the small moon. The server keeps it until
  it is changed or over, and gives it to everybody in the chat. It does not learn
  what a person keeps for themselves: what they star or save, their reminders,
  the words they want to be told of, their quiet hours.
- **Who is active** is what each connected machine says: that it was used in the
  last 10 minutes. The server has it in memory only, forgets a machine that went
  away within a minute, and does not write down when somebody was there. "Show me
  as away" looks to it like nobody being there.
- Whoever comes in as somebody on the team, with an invite or their account,
  reads the open channels at once, on a new machine too, and learns how many
  private conversations the person has. Their private messages, and writing as
  them, need one of their own machines or their recovery code.
- Keys are made on people's machines and are never sent here unsealed. Each
  person's machines are a chain of signatures that others check, so this worker
  cannot add a machine to somebody.
- The team's own emoji belong to everybody, so the server sees their names,
  their pictures and who added them. In which private messages they are, it is not told.
- When a person or a machine leaves a private conversation, the next message
  uses a new key that they do not get. What they had read before, they may
  have kept.
- There is no forward secrecy: who takes a machine's keys can read what that
  machine could.
- A deleted message is erased from the disk, with its files. So is a file that
  was never sent, once the machine that put it there says so: at once, or after
  7 days.
