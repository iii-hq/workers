# devices

Simulators and emulators of other computers on the iii bus. Open a fresh iPhone,
iPad or Android device, watch it live, touch it, type, start apps, and give it
back. Agents use the same functions as you do in the console.

The devices come from a [Simlock](https://github.com/callstackincubator/simlock)
pool: a computer that lends its simulators to one user at a time. This worker
runs anywhere, on a Linux server too, and starts nothing itself. For simulators
of the Mac it runs on, use
[`ios-simulator`](https://github.com/iii-hq/workers/tree/main/ios-simulator).

## Install

```bash
iii call compose::add worker=devices
```

On the computer that lends (Simlock 0.11.0 or newer), turn on the screen and
touch, and make a token for this server alone:

```bash
simlock config set capabilities.stream.enabled true
simlock config set capabilities.input.enabled true
simlock daemon restart
simlock token create --role agent --label my-iii-server --expires-in 90d
```

Simlock listens on that computer alone. Give it an HTTPS address only your
server reaches, such as with a private network's proxy.

Then add the pool: [Configuration](#configuration).

## Quickstart

```bash
iii call devices::models
# -> { "models": [{ "source": "mac-mini", "platform": "ios", "model": "iPhone 17 Pro", "version": "27.0" }], … }
iii call devices::open model="iPhone 17 Pro"
# -> { "device": { "id": "mac-mini/iii-19c5a", … } }, or { "coming": { "stage": "queued", "place": 2, … } }

# Look, then act in the screenshot's pixels
iii call devices::screenshot device=mac-mini/iii-19c5a
iii call devices::gesture --json '{"device":"mac-mini/iii-19c5a","kind":"tap","x":600,"y":1200}'
iii call devices::type --json '{"device":"mac-mini/iii-19c5a","text":"hello"}'
iii call devices::open-url device=mac-mini/iii-19c5a url=https://example.com

iii call devices::close-any --json '{"device":"mac-mini/iii-19c5a","model":"iPhone 17 Pro","opened_by":"a person"}'
```

- **Starting takes a while.** `devices::open` waits up to 25 seconds. After that
  it answers with `coming`, and `devices::list` shows how far it is. The id is
  the same before and after.
- **A device belongs to the chat that opened it.** Other chats' agents are
  refused. One that a person opened is for everybody, but an agent closes it
  only with `devices::close-any`. Put that into `approval-gate`'s `always_ask`
  to be asked in every mode. A call by a worker that calls for others, such as
  `code-runner`, counts as an agent's.
- **It goes back by itself** when nobody used or watched it for a while, and
  after `max_minutes`. Then it is deleted with all that is on it.
- **After a restart** the worker finds its devices again, also those still on
  their way.

## Configuration

Add a pool on the page's settings, or by hand:

```yaml
pools:
  - id: mac-mini
    name: Mac mini
    url: https://simlock.example.com
    token: secret://DEVICES_POOL_MAC_MINI   # in the `secrets` worker, readable by `devices`
    max_devices: 1      # at once, for this server
    max_minutes: 120    # then a device goes back
```

For more than one device at once, raise `max_devices` here and
`lease.maxPerRequester` there: Simlock lends one to each token unless told
otherwise.

**An agent token is as good as a shell on that computer,** as the user Simlock
runs as; Simlock [says so itself](https://github.com/callstackincubator/simlock/blob/main/website/src/content/docs/docs/concepts/tokens-and-roles.mdx).
That is why this worker

- reads it from the `secrets` worker only, and refuses one written into the
  settings, or in `.env`;
- keeps it in memory, and never puts it in an answer, the settings or a log at any
  level;
- ties it to one address: after a change of the address, it is stored again;
- refuses a token with any other role, and an address that is neither HTTPS nor
  this same machine;
- runs only a handful of fixed commands there, and offers no function that takes
  a command.

Give Simlock a user of its own on that computer if you can.

**A simulator shares the network of the computer it runs on.** Whoever may use
`devices::open-url` reaches what that computer reaches, its own `localhost`
included.

**The pool learns nothing of your chats.** Every lease is called `iii` there, never
by a chat's name.

## What it doesn't do yet

| | |
| --- | --- |
| Install your own app | Only what comes with the device, and web pages. |
| Real phones plugged in at a pool | Never listed and never asked for. |
| Two fingers | Simlock takes one. |
| A screen turned on its side | Touch lands as if it were upright on iOS. |
| Screenshots where Simlock runs with `ios.sandbox.enabled` | Simlock refuses them. |
| Letters no US keyboard has | iOS gets them by pasting, Android refuses them. |

The live picture is H.264, which browsers decode only on a page with HTTPS (or
on `localhost`). Elsewhere the page shows one picture a second.

## Functions

| Function | |
| --- | --- |
| `devices::list` | What is open, whose chat uses it, and what is on its way |
| `devices::models` | What can be opened, source by source |
| `devices::open`, `close` | Ask for one; give back what this chat opened, or stop waiting |
| `devices::close-any` | Give back any device, also one a person opened. An agent needs approval for it, in every mode only with `always_ask` |
| `devices::screenshot` | The screen, with its size in pixels |
| `devices::gesture`, `button`, `type`, `key` | Touch, press and type |
| `devices::apps::launch`, `apps::terminate`, `open-url` | Apps and addresses |

Observe `devices::on-changed` to hear when the list changes. `devices::touch`,
`devices::watch` and `devices::sources::test` belong to the page; agents are
denied them.
