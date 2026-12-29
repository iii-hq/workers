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

`state` says what became of it: `told` (a device was asked to show it), `waiting` (nobody is there; it rings on the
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

The worker has no configuration file. What you are told is an entry for a chat, a project or everything:

```bash
# Nothing from this chat, unless the build fails.
iii call notifications::settings::set --json \
  '{"session_id":"s_1","mode":"off","except":[{"topic":"build-red","says":"unless the build fails"}]}'

# Everything, but not each finished turn.
iii call notifications::settings::set --json '{"all":true,"mode":"on","except":[{"topic":"done"}]}'
```

| `mode` | What comes through | `except` |
| --- | --- | --- |
| `on` | everything | these topics don't |
| `off` | nothing | only these topics do |
| `inherit` | what the level above says | these topics do in any case |

The chat decides before its project, and the project before everything. At first everything is on. Side chats and
sub-agents follow their main chat. A notification without a `topic` never counts as an exception, so one that forgot it
stays silent where only named ones get through.

An agent switches its own chat with `notifications::chat::set` when you tell it to, and can undo what an agent set. What
you set or took back yourself only you change, and other chats, projects and everything are yours too. Each entry keeps
who set it, and when. After you took back what an agent set, `"agent_may": true` lets it decide again. The worker knows a
chat by the mark the harness puts on a call. When a project's or everything's notifications go off, every open console
says so.

`needs-you`, `failed`, `limit` and `done` are the topics for what iii itself tells of. An agent names its own. iii's own
notices of questions, approvals and finished turns do not go through this worker yet, so these settings do not switch
them.

## Which device

The one in use rings, else the one used last. It has ten seconds to say that it showed the notification; without that
the next one is asked. For what stands in the chat anyway, like a finished turn, nothing rings while you have that chat on
screen. After five sounds for one chat's agents in ten
minutes there is one every two minutes, and callers that aren't an agent share such a limit; the notifications are still
shown.

What is decided is stored before it is done, so a restart loses nothing, and what a device said it showed does not ring
again.

## What is kept

The words of a notification are stored while it is open, for a day at most unless it is urgent. After that a hash stays
for a day, so that the same one does not ring again. They are cut to 80 and 240 characters, characters nobody sees are
taken out, and what looks like a key or a password is hidden. That cannot catch every secret, so don't put any there.

## Event functions

`notifications::on-changed` tells the consoles what to show and what to take back. It carries the words of every chat's
notifications, so agents can't observe it. A console says that it is there with `notifications::present`, and that it
showed one with `notifications::shown`.
