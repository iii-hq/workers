# palette

What a command palette (⌘K) lists, ranked and grouped the same for every app. The app sends its own rows (its pages,
commands and workspaces) with what the person typed; this worker adds the engine's chats, workers and functions, and
answers the groups to show: the last picks when nothing is typed, the best match first when something is, and then the
kinds in a fixed order. The app draws them and opens what is chosen. The [iii app](https://github.com/iii-hq/app) uses it.

## Install

```bash
iii call compose::add worker=palette
```

It needs the [`state`](https://github.com/iii-hq/workers/tree/main/state) worker, which comes with it, to remember what
was picked. Chats are there with
[`session-manager`](https://github.com/iii-hq/workers/tree/main/session-manager).

## Quickstart

```rust
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    // At each key.
    let list = iii.call(CallRequest::new("palette::search", json!({
        "query": "switch theme",
        "rows": [
            { "id": "page:settings", "kind": "page", "title": "Settings", "keywords": ["preferences"] },
            { "id": "theme", "kind": "command", "title": "Change theme", "detail": "Dark" },
        ],
    }))).await?;
    let group = &list["groups"][0];
    println!("{}: {}", group["title"], group["rows"][0]["title"]); // "Commands: Change theme"

    // When a row is chosen.
    iii.call(CallRequest::new("palette::picked", json!({ "id": "theme" }))).await?;
    Ok(())
}
```

A row's `kind` is `page`, `workspace`, `chat`, `worker`, `file`, `command`, `action`, `item` or `function`, and the groups
come in that order. `title_ranges` is what to light in a title, `[start, end)` in UTF-16 units. A row found here has the
id `chat:<session id>`, `worker:<name>` or `function:<function id>`: the app opens it by that.

## What is listed

| Typed | Listed |
| --- | --- |
| Nothing | **Recent**, the last 10 picks that are offered now, on any device of this engine; then pages, workspaces, chats and the app's commands. |
| Text | The **Best match**, when the order of the kinds would put another row first, then everything that matches but functions. |
| `>` or `/` | Commands and actions. |
| `@` | Chats. |
| `#` | Files, when the app sends them. |

`kinds` lists only those, as a filter of the palette does, and is how functions are asked for. With it a first character
chooses nothing: `/srv` is a path. `counts` says how many rows
of every kind match, listed or not, to show beside each filter.

A row is worth its best match, of these:

| | Points |
| --- | --- |
| The whole title | 100 |
| The start of it | 80 |
| The start of a word | 60 |
| A word that means the same ("switch theme" finds "Change theme") | 45 |
| Anywhere | 40 |
| The letters in order (`ewl` finds `engine::workers::list`), for workers, functions and files | 20 |

A match in the `detail` or the `keywords` counts three quarters, except a word that means the same, worth 45 anywhere. With several words, in any order, each has to be
somewhere, and the row is worth the weakest. Of two rows worth the same, the one that came first stays first.

## Chats by what was said

`messages: true` adds the chats where the words were said, each with the line (`snippet`). It searches every message, which
may take seconds on an engine with many chats, so ask without it at each key, and again with it once typing pauses. The
second answer only adds: every row of the first one stays in its group, in the same order. One such search runs at a time, however many palettes ask, and only
the last one asked for waits for its turn: the others are answered without it.

`missing` names what did not answer in time (`chats`, `workers`, `functions`, `messages`). The rest is listed all the same,
and so are the rows it had the last time.

## Configuration

None.
