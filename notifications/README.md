# notifications

Tells you something, on the one device you are at. An agent, a schedule, an observer or a worker calls
`notifications::send` with a few words; this worker picks the device, makes one sound, and takes the notification off
every device once you closed it on one. Whether you are told is a setting for each chat, each project and everything:
on, off, or only for what you named. It reaches you and nobody else: a call cannot name a recipient or a device.

A console shows them once it knows this worker: it says that it is there with `notifications::present`. With an older
one, notifications wait.

## Install

```bash
iii call compose::add worker=notifications
```

It needs the [`state`](https://github.com/iii-hq/workers/tree/main/state) worker, which comes with it.

## Quickstart

```bash
iii call notifications::send title='The build failed' text='Two tests in the payment worker' topic=build-red
# { "id": "0f3c…", "state": "told" }
```

`state` says what became of it: `told` (a device was asked to show it, or your way), `waiting` (nobody is there; it rings on the
first device that is), `seen` (it stands in the chat, which you have before you), `over` (you closed or saw the same one
today) or `off` (you switched it off).

With an `id` of your own, the same words never ring twice, other words replace them without a sound, and
`notifications::withdraw` takes it back when what it was about is over; sent again after that, it rings again. An `id`
belongs to whoever sent it, a chat or a worker by its name, so nobody takes back another's:

```bash
iii call notifications::send id=disk title='The disk is almost full' urgency=urgent
iii call notifications::withdraw id=disk
```

An `urgent` one stays until you close it or it is withdrawn. A `low` one makes no sound.

## Each time something happens

Nothing here knows what a build is. Whatever happens on the engine is a function that ran, and an observer sends the
notification:

```json
{
  "function_id": "cron::on-run",
  "filters": { "input.run.status": { "$eq": "failed" } },
  "target": {
    "function_id": "notifications::send",
    "payload": { "topic": "job-failed", "title": "A scheduled job failed" }
  }
}
```

That is what `harness::observe` takes (an observer with a `target` stays until it is removed), so telling an agent "let me know when a scheduled job fails" is enough. Leave
`id` out there: with a fixed one, the same words ring only once. The event itself never gets into the notification.

## Configuration

In **Settings → Workers → Notifications**, **Keep questions loud** is off at first. Save a change and it holds at once.
The `configuration` worker keeps `questions_stay_loud` in the `notifications` entry (or the name in `III_CONFIG_NAME`).
Starting with `NOTIFICATIONS_QUESTIONS_STAY_LOUD=true` or `--questions-stay-loud` keeps it on even when the switch is
off. It leaves the saved setting alone.

Notices still have to reach you when `configuration` is away, so the worker starts anyway and keeps
[questions](#questions) loud until it can read the setting. If a later read fails, the last setting holds.

What you are told is an entry for a chat, a project or everything:

```bash
# Nothing from this chat but a failed build, and its questions.
iii call notifications::settings::set --json \
  '{"session_id":"s_1","mode":"off","except":[{"topic":"build-red","says":"unless the build fails"}]}'

# Everything, but not each finished turn.
iii call notifications::settings::set --json '{"all":true,"mode":"on","except":[{"topic":"done"}]}'
```

| `mode` | What comes through | `except` |
| --- | --- | --- |
| `on` | everything | these topics don't |
| `off` | nothing, but see [Questions](#questions) | only these topics do |
| `inherit` | what the level above says | these topics do in any case |

The chat decides before its project, and the project before everything. At first everything is on. Side chats and
sub-agents follow their main chat. A notification without a `topic` never counts as an exception, so one that forgot it
stays silent where only named ones get through.

An agent switches its own chat with `notifications::chat::set` when you tell it to, and can undo what an agent set. What
you set or took back yourself only you change, and other chats, projects and everything are yours too. Each entry keeps
who set it, and when. After you took back what an agent set, `"agent_may": true` lets it decide again. The worker knows a
chat by the mark the harness puts on a call. When a project's or everything's notifications go off, every open console
says so.

### Questions

`needs-you`, `failed`, `limit` and `done` are the topics for what iii itself tells of: that a chat needs you, that its
turn failed or stands at a usage limit, that it is finished. An agent names its own. The harness asks this worker before
it tells you of a chat, so "off" covers those too:

| Switched off | Finished turns | Questions, approvals, failures, usage limits |
| --- | --- | --- |
| with **Off** in the console | silent | silent |
| by an agent for its chat, or in the console by taking an exception away | silent | shown in an open console, with sound if **Keep questions loud** is on |
| in any other way | silent | as ever |

An approval that nobody hears of holds up the work, so those are only silent when the console says so. After an agent
switched its chat off, the line over the message box asks whether you mean them too. The chat's row says that it needs
you all the same, and what still waits when you switch it on again is told then. With [Keep questions loud](#configuration)
or the start option, questions, approvals, failures and usage limits still ring until you silence them too in the console.
Without this worker, or when it does not answer, the harness tells you of everything.

## Which device

The one in use rings, else your way if one is on, else the one used last. A device has ten seconds to say that it showed the notification; without that
the next one is asked. For what stands in the chat anyway, like a finished turn, nothing rings while you have that chat on
screen. After five sounds for one chat's agents in ten
minutes there is one every two minutes, and callers that aren't an agent share such a limit; the notifications are still
shown.

What is decided is stored before it is done, so a restart loses nothing, and what a device said it showed does not ring
again.

## Away from every console

A *way* reaches you when you are at no console: on a phone, say. It is a function of another worker, and this worker knows
none by name. None is on by itself.

```bash
iii call notifications::ways::list
iii call notifications::ways::set --json '{"on":true,"function_id":"my-phone::tell"}'
iii call notifications::ways::quiet --json \
  '{"quiet":{"from":"22:00","to":"07:00","time_zone":"Europe/Lisbon","but":["needs-you"]}}'
```

- **One way at a time.** Once it is on it sends "This device now gets notices from iii", whoever switched it on. Nothing
  else goes there before that arrived.
- **When:** at once if you are at no device, or after two minutes if something urgent rings on one and you don't react.
  After a start it waits 90 seconds for your devices to say that they are there.
- **What it says:** fixed words like "A chat needs you". With `"titles": true`, once the way is on, the titles go there
  too. An agent may have written them, they lie on the way's server, and they may show on a locked phone.
- **Quiet hours** hold for the way only. Just the topics in `but` get through, not what a sender calls urgent.
- **What is over** is taken back there, if the way can do that.
- **It belongs to one worker.** When another one answers under the function, the way is off, and so are its titles.
- What is switched off is never sent there, and neither is a take-back. Agents can't list, switch or test a way here.

### Offering one

Give a function `"notification_way": { "name": "My phone" }` in its metadata, and `"titles": false` in there if it shows
words of its own whatever it is given: then nobody is asked about titles. Register it with `observable: false`, or it is
not offered: whoever observes it would read what goes there. Take calls from this worker only, by who the engine says is
calling. It is called with

```json
{ "op": "send", "id": "5f1c…", "revision": 7, "kind": "needs-you", "title": "A chat needs you", "urgent": true }
```

and answers `{ "result": "sent" }`, `"refused"` when it surely did nothing, or `"unknown"`. What is refused is tried again
for two minutes, then a device rings. What is unknown may have rung, so it is not sent again. `op: "take-back"` has no
`title`: remove what was sent under that `id`. It is tried for a day, so answer `sent` if you can't take anything back. The
same `id` sent again replaces the one before.

`kind` is `needs-you`, `failed`, `limit`, `done`, `told` for what somebody sent, or `hello` and `test` for the way itself.
**These fields are all that may leave the machine:** what to do, a random id, a revision (at least the time in
milliseconds), the kind, the words, and whether it is urgent. No chat is named in them. They do say when something
happened while you were away.

## What is kept

The words of a notification are stored while it is open, for a day at most unless it is urgent. After that a hash stays
for a day, so that the same one does not ring again. What still has to be taken back from your way keeps the chat's id and
the topic until it is, for a day at most. They are cut to 80 and 240 characters, characters nobody sees are
taken out, and what looks like a key or a password is hidden. That cannot catch every secret, so don't put any there.

## Event functions

`notifications::on-changed` tells the consoles what to show and what to take back. It carries the words of every chat's
notifications, so agents can't observe it. A console says that it is there with `notifications::present`, and that it
showed one with `notifications::shown`.

`notifications::on-settings-changed` tells them what was switched for a chat, a project or everything.
`notifications::on-ways-changed` tells them when a way changes. All three carry an `event_id` that stays the same
when the same change is delivered again.
