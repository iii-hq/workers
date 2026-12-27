# home

The Home of the [iii app](https://github.com/iii-hq/app), kept on the engine: its views ("Today", "Release 2.4") and the
widgets in each, the same on every phone, tablet and computer that opens it. A change on one device is on the others at
once; one made offline joins when the device is back. Agents take part: they read Home in words, build a view for what
you asked, and point at a widget while they speak of it. Every change says who made it, and any of the last 200 can be
undone.

## Install

```bash
iii call compose::add worker=home
```

It needs the [`state`](https://github.com/iii-hq/workers/tree/main/state) worker, which comes with it. The first device
that connects brings the Home it had; the others open the same one, and a layout you had arranged on another device
becomes a view with that device's name.

## Quickstart

```rust
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let found = iii.call(CallRequest::new("home::widgets", json!({ "search": "messages that failed" }))).await?;
    println!("{}", found["widgets"][0]["kind"]); // "queue/needs"

    let done = iii.call(CallRequest::new("home::apply", json!({
        "note": "A view for the night shift",
        "ops": [{
            "op": "add_view",
            "name": "Night shift",
            "items": [{ "kind": "queue/needs" }, { "kind": "system/machine", "size": "M" }],
        }],
    }))).await?;
    println!("{}", done["change"]["id"]); // what home::undo takes
    Ok(())
}
```

The ops are `add`, `remove`, `move`, `resize`, `params`, `add_view`, `set_view`, `remove_view` and `move_view`. All of a
call are done together or not at all, and one `home::undo` takes the call back: the one whose `change.id` you give, else the
last of your own chat or device. What somebody changed after it stays as they left it, and `skipped` says so. What a
refused call says is what to do about it: `HOME_UNKNOWN_KIND` names the nearest widgets, `HOME_BAD_PARAMS` the settings one
has, and an undo with nothing left to take back the change that can be: its `change_id` is in the error's `stacktrace`, as
JSON (`{"earlier": {"change_id": "…"}}`), and for an agent in the message's last line too.

`home::look` says what is there in words, with every id that `home::apply` takes:

```text
Home, revision 1798318824366.

Ana's Mac (computer, id mac-1) shows "Today".

Views, in order:
- Today (id wa06l3ow): 3 widgets, described below
- Night shift (id v8gbmvo1): 2 widgets

"Today", its widgets in reading order (id | widget | size | settings | fed by):
1. chat | Chat (chat) | M | as it comes | harness
2. n9o9gbnl | Live (queue/live) | M | queue: orders | queue
3. engine | Engine (engine) | S | as it comes | the iii app
```

`home::show { "view": "Night shift" }` opens a view on the device that is looking, and with `widgets` lights those for a
few seconds.

### A view that answers

`add_view` with `temp: true` makes a view for one question: only the device that is looking shows it, and it goes by
itself after a day, unless you keep it (`set_view` with `temp: false`).

### Widgets of your own worker

They come from its native UI for the iii app
([`@iii-dev/native-ui`](https://github.com/iii-hq/workers/tree/main/packages/native-ui)); `home::widgets` finds them as
soon as the worker connects, by the words of their title and blurb: write the blurb with the words somebody would look
for.

## Configuration

None. The limits: 24 views and 60 widgets in each, 3 temporary views for each device and 24 in all, 8 KB of settings for a
widget, 1 MB for Home, 200 ops in a call, 200 changes to undo.

Home is in [`state`](https://github.com/iii-hq/workers/tree/main/state), in scopes that only this worker reads. While
State is away Home is still read, and a change is refused with `HOME_STATE_UNAVAILABLE`; the iii app sends it again. Run
one instance of this worker on an engine. If what is stored can't be read one day, Home is made again of its last changes,
and what was there is kept in `home_board` under the key `unreadable`. With a `state` that keeps everything in memory
(`store_method: in_memory`) Home works too, and is lost when both workers have stopped: the log says so once.

## Event functions

| Function | Args | Called when | Event (what observers receive) |
|---|---|---|---|
| `home::on-changed` | none | After every change | `{ rev, prev_rev, change_id, by, note?, undo?, ops, views, removed, order, at }`: the views that changed, whole, and the ids of all there are, in order. Observe it with `max_in_flight: 1` to hear the changes in their order. The last one may be told again after this worker restarts |
| `home::on-show` | none | Something is pointed at | `{ device, view?, widgets?, for_ms, clear, by }`, for the one device it names |

`by.kind` is `person`, `agent` (with its `session_id`, when it is known) or `worker`. The harness marks the calls it makes
for an agent, and the rest go by the name the caller has on the engine: the person is only who has the name of one of the
person's apps, and `iii call` is an agent's. A client chooses its name, so read `by` as a courtesy to the person and not as a
permission.

## Agents

The rules in
[`iii-permissions.yaml`](https://github.com/iii-hq/workers/blob/main/home/iii-permissions.yaml) let agents look, arrange,
undo and point without asking, and keep `home::import` and `home::here`, where a device speaks for itself, from them. The
worker refuses those two to whoever is not one of the person's apps.
[`skills/SKILL.md`](https://github.com/iii-hq/workers/blob/main/home/skills/SKILL.md) tells them how.
