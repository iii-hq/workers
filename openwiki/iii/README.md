# openwiki in iii

The functions, settings, texts, state keys and page of `../`. What each function does is in `../README.md`. It was never run against
an engine.

## Not there yet

- **A cron string as a schedule.** `off`, `3h`, `6h`, `12h`, `daily` and `weekly` work. A cron string is refused, and one that is
  stored from before does not run, which the log says at the start. It needs `observe(..)` with what only the running program knows.
- **The live feed.** `GET /openwiki/api/wikis/:id/events` answers 501, and the page then asks for the status every 1.5 seconds, as it
  does in the original when nothing streams. The lines about what an agent reads are missing.
- `openwiki::on-turn-started` and `openwiki::on-turn-completed`, which only fed that feed.
- The environment variables `OPENWIKI_MODEL`, `OPENWIKI_MAX_PARALLEL` and `OPENWIKI_REFRESH_DEFAULT`, which gave the first settings.

## What differs

- Git runs only through the worker `shell`. Without it the original runs git itself. `OPENWIKI_DATA` has to be inside of its
  `fs.host_roots`.
- The schemas show `wiki_id` beside `id`, and the other names that a function takes (`query`, `file`, ..). The original takes them and
  does not say so. `id` is not marked as required for that reason. `wikiId` and `wikiID` are not taken.
- A model that answers with fewer fields than it should loses only that page or section, and not the whole plan.
- A file that a citation names is read only inside of the clone, also by `lint`.
- A schedule that is set while a wiki is refreshed stays.

`sh build.sh` builds it, with the page out of `../src/lib/ui.mjs`. The texts for the models are in `text/`.
