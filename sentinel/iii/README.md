# sentinel, in iii

The sentinel worker written in the iii language. It keeps the same function ids, arguments, answers, error texts, settings and events, and
reads and writes the same tables of `database`: a store of the original opens here, and the other way round. Groups keep their
fingerprints.

`build.sh` copies what the original builds (`ui/dist`, `native-ui/dist`) to `dist/` and builds the worker.

It was checked and its tests pass. It has never run against an engine.

## What is not there yet

- `--manifest` and `--url` are the language's own, and so is `sentinel::on-config-change`.

## What differs

- **The observers follow a change of the settings at once**, `retention.cron` too. In the original a new time of the prune counts after a
  restart.
- **Reading source** looks at each folder on the way for links before it opens the file. The original opens without following links, so
  here a very short moment stays open in which somebody who can write in the project could put one there.
- A wrong redaction pattern is told without the reason.
- The queue of what waits for a place looks a few times each second.
- A field of a wrong type is refused in the language's words.
