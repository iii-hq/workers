# devices

Simulators and emulators of other computers on the iii bus. Open a fresh iPhone,
iPad or Android device, watch it live, touch it, type, start apps, and give it
back. Agents use the same functions as you do in the console.

The devices come from a [Simlock](https://github.com/callstackincubator/simlock)
pool, a computer that lends its simulators to one user at a time, from
[a machine over SSH](#a-machine-over-ssh), such as your Mac, or from an
[Expo](https://expo.dev) account, [for money](#expo-simulators). This worker runs
anywhere, on a Linux server too. For simulators
of the Mac it runs on, use
[`ios-simulator`](https://github.com/iii-hq/workers/tree/main/ios-simulator).

## Install

```bash
iii call compose::add worker=devices
```

For a pool: on the computer that lends (Simlock 0.11.0 or newer), turn on the screen and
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
  `code-runner`, counts as an agent's, and closes only what that worker opened.
- **It goes back by itself** when nobody used or watched it for a while, and one
  of a pool after `max_minutes`.
- **What becomes of it then** is its `closing` in `devices::list`. A pool's is
  `deleted` with all that is on it. One of a machine is `shut_down`, or
  `left_running` if it ran before.
- **A gesture takes 10 seconds at most.** On one device, gestures and the finger
  of the live view take turns.
- **`localhost` on a device is its own computer's,** not this server's.
  `devices::open-url` opens it and says so.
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
- ties it to one address: after a change of the address, it is stored again while
  this worker runs. A change of who may read it doesn't count as that;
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

## A machine over SSH

A Mac or a Linux computer that this server gets into with a key, and without a
question. It needs Node.js 22.12 or newer with npm, and Xcode, Android Studio with
its command-line tools, or both. Windows doesn't work.

```yaml
machines:
  - id: studio
    name: Mac Studio
    target: me@studio.local     # or an alias from this server's SSH settings
    identity_file: ~/.ssh/studio  # optional
    port: 22                      # optional
    max_devices: 2                # at once, for this server
```

Connect once with `ssh` from this server first: a new or changed host key is never
accepted for you. `devices::sources::test` says what the machine has and what is
missing, and puts nothing on it.

- **These are the machine's own simulators and emulators,** one by one in
  `devices::models`. Nothing is made, erased or deleted. One that was off is shut
  down when it is closed, or after 30 minutes without use. One that ran goes on
  running.
- **What lands there:** when its devices are first listed, npm installs
  [`expo-device-hub`](https://github.com/expo/expo-device-hub) 0.26.1 into
  `~/.iii/devices/tools`. Its log and state are in `~/.iii/devices/hosts`. It
  listens on that machine's own address only and wants a token made for each run.
  When you remove the machine from the settings, also while this worker is off,
  its devices go back and the helper is ended; the folder stays.
- **The line goes one way.** Nobody there gets to this server: no SSH agent,
  screen or port is handed on. An alias that forwards ports of its own is refused.
- **When the line breaks,** the devices stay in the list as `reconnecting` until it
  is back.
- **Phones plugged in there** are listed and can't be opened.
- **This same machine** is refused: its devices are listed already.

## Expo Simulators

**They cost money.** Expo bills the account for every minute one runs, and wants
a paid plan. Nobody has tried this with a real account yet: it is tested against
a made-up Expo only.

```yaml
expo:
  - id: expo
    name: Expo Simulators
    token: secret://DEVICES_EXPO_TOKEN   # an access token from expo.dev, in the `secrets` worker
    project: d763fcb8-d37c-41ea-a773-b54a0ab4a454   # its account pays
    max_devices: 2      # at once, 1 to 20
    max_minutes: 30     # then Expo ends one, 1 to 115
    idle_minutes: 10    # or after so long without use, 1 to 60
    cents_per_minute: 10  # what people are told it costs, in US cents
    max_cents_per_day: 600  # what this source may cost in 24 hours, whoever asks
```

`devices::expo::account` says whose the token is and which projects there are,
also before a project is chosen. No other token is ever used, neither
`EXPO_TOKEN` nor an `eas login` on the server.

- **Nobody but a person says yes to one,** on the Devices page or in the iii app,
  after a question that names the price. `devices::open` wants its `source` and
  `pay=true` for it, and takes them from a screen only: scripts and `iii call` are
  refused, and so is a worker that takes a screen's name. No list, check or restart
  starts any. A program that connects to iii by itself and does all that a screen
  does gets through: iii tells no app from a script. So does an agent that clicks
  through the Devices page in a browser it drives.
- **A day has a limit:** `max_cents_per_day`, for everything that starts at this
  source, yours too. Each one counts with all it can cost until it
  is over, also after a restart. When the count is gone or damaged, nothing starts
  until you start it again on the Devices page. Expo's documentation names no
  spending limit of its own; what an account really used is on expo.dev, under
  Usage.
- **The limit in the settings can be changed by every program on the engine,** and so
  can the price and the list of sources. The ceiling in a file can't: **60 minutes
  in 24 hours, all Expo sources together**, $6.00 at 10 cents a minute. Only
  somebody at the computer of this worker changes it, with
  [`devices allow`](#what-only-you-allow-at-the-computer). The smaller of the two
  holds.
- **Every open page of the console says at once** that one was started, by whom as
  far as that can be told, and closes it with one click. The iii apps don't show it
  yet. Your own code observes `devices::on-paid`.
- **An agent asks with `devices::open-paid`,** and the person reads on the
  permission card what it costs at most. The worker refuses any other price than
  the one in these settings, and starts nothing unless `approval-gate` has a
  receipt for a yes to exactly this call, given in the console. For that the gate
  needs `devices::open-paid` in `always_ask`, and `browser:` in `deciders`; the
  iii apps can't be named there yet. A rule, a grant or "Full access" that lets
  the call through counts for nothing here, nor does a yes from `iii call`.
- **For several in one chat** the card can ask for a sum: `chat_minutes`, with
  what they cost at most. After that, `devices::open` starts them until the
  minutes are gone, for a day, as long as the price and the account stay the same.
  What one that is closed early didn't use is there for the next. Sub-agents and
  scripts use their chat's sum.
- **Closing stops it.** If Expo doesn't confirm that, or never said whether one
  started, it is looked for until that is settled, for a day at most.
  Until then `may_still_cost` is true for the source in `devices::list`. If Expo
  refuses a new token, one that runs is stopped with the token before it, as long
  as the worker wasn't restarted since.
- **After a restart** the worker goes on with those that run. If you take the
  worker or the source away while one runs, Expo's own limits end it.
- **The picture** goes straight from Expo to your browser (WebRTC).
- Starting and stopping apps works on both kinds. Web addresses open on an
  iPhone only, an app's own addresses on neither.

## What only you allow, at the computer

Whoever connects to iii as a program of its own can change this worker's
settings, and nobody is asked. What has to hold all the same lies in a file in
the worker's data folder, `allowed.json`. No setting, page or function writes it,
only this command does, on the computer the worker runs on:

```bash
devices allow --folder /path/to/data/devices                    # what holds now
devices allow --folder /path/to/data/devices expo-minutes 120   # Expo, in 24 hours
devices allow --folder /path/to/data/devices phone R5CT10 --pool https://studio.example.com
devices allow --folder /path/to/data/devices no-phone R5CT10
```

The worker writes this line into its log when it starts, with the right path to
the program and the folder, and the Devices page shows it at each phone. It goes
by a change at once. When the file can't be read, is a link, or somebody else may
read or write it, nothing it is about is allowed, and the page says why.

**It protects from programs that only reach iii, not from those that run on this
computer.** Whoever can run commands there as the same user can run this one too,
and so can an agent with a shell there.

## Real phones of a pool

The Devices page lists them, and nobody can open one until somebody allows that
phone at the computer of this worker, by its serial number:

```bash
devices allow --folder /path/to/data/devices phone R5CT10 --pool https://studio.example.com
```

**While this is on, programs on this computer and on the engine can use this phone
too, not only you. The phone itself doesn't show that it is being used.**

- **It ends by itself** eight hours after the command, or earlier: when the phone
  is unplugged, or nobody used it for two hours. The page says since when it is
  allowed, and ten minutes before the eight hours are over that it ends. An open
  phone then goes back within half a minute, and needs the command again. For a
  phone you keep for testing, `--until-i-say-no` leaves it on until `no-phone`.
- **No agent uses one.** Every call of a chat is refused in every mode, also while
  you have the phone open: looking, touching, typing, apps and closing. So is a
  script. Neither is told of them: not as something to open, and not in
  `devices::list` or `devices::on-changed` while you have one open.
- **Only the phone you mean.** A pool is asked for a model. When it lends another
  phone of the same kind, that one goes back.
- **It isn't erased here when you close it.** It goes back to the pool as you leave
  it. Sign out of what you signed in to.

Nobody has tried this with a real pool yet: it is tested against a made-up one.

## What it doesn't do yet

| | |
| --- | --- |
| Install your own app | Only what comes with the device, and web pages. |
| Real phones | A pool's only for a person, one by one, once somebody allows it. A machine's can't be opened. |
| Two fingers | One works. |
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
| `devices::open-paid` | An agent asks for one that costs money: a person has to say yes |
| `devices::close-any` | Give back any device, also one a person opened. An agent needs approval for it, in every mode only with `always_ask` |
| `devices::screenshot` | The screen, with its size in pixels |
| `devices::gesture`, `button`, `type`, `key` | Touch, press and type |
| `devices::apps::launch`, `apps::terminate`, `open-url` | Apps and addresses |

Observe `devices::on-changed` to hear when the list changes, and
`devices::on-paid`. An event delivered again keeps its `event_id`. No other call here can be observed (`NOT_OBSERVABLE`): each
can carry what somebody types, their screen or their phone. `devices::touch`,
`devices::watch`, `devices::webrtc::*`, `devices::sources::test` and
`devices::expo::*` belong to the page; agents are denied them.
