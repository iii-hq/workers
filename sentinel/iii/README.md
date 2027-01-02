# sentinel, in iii

The sentinel worker written in the iii language. It keeps the same function ids, arguments, answers, error texts, settings and events, and
reads and writes the same tables of `database`: a store of the original opens here, and the other way round. Groups keep their
fingerprints.

`build.sh` copies what the original builds (`ui/dist`, `native-ui/dist`) to `dist/` and builds the worker.

It was checked and its tests pass. It has never run against an engine.

## What is not there yet

- **The commit of a checkout.** The language can't run `git` yet. A worker that tells no version of its own has none here, where the
  original has `git:<commit>`, and the first message names no checkout. The function that waits is `rev_parse` in `src/checkouts.iii`.
  A resolve "until the version changes" is refused for such a worker.
- **The turn of a diagnosis.** The harness says it in the baggage, which the language can't read. A diagnosis has no `turn_id`, and it
  counts as the first pass as long as the investigation runs, also when a person wrote in between. The function is `calling_turn` in
  `src/agent_writes.iii`.
- **The tag `iii.tag.hidden` on this worker's own calls.** They show up among the traces. Their own failures are still left alone.
- `--manifest` and `--url` are the language's own, and so is `sentinel::on-config-change`.

## What differs

- **A redaction pattern of your own** takes out the whole line it is found in, and not only the place. More is hidden than in the original,
  never less. The patterns that are built in take out only the place.
- **The session of a caller** is the mark that the harness leaves in the metadata of a call, and not the baggage. An agent can write
  neither. A call that came through another function has no session, and is refused where one is needed.
- **The observers are always there** and look at the settings when they are called. The original takes them away when a source is off.
- **The daily prune** is looked at each minute, so it may begin up to a minute after the time of `retention.cron`. A wrong expression is
  only found when `cron` is asked.
- **Reading source** looks at each folder on the way for links before it opens the file. The original opens without following links, so
  here a very short moment stays open in which somebody who can write in the project could put one there.
- A wrong redaction pattern is told without the reason.
- Loops that the original wakes look a few times each second here.
- A field of a wrong type is refused in the language's words.
