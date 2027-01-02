# control-plane, in iii

The same worker as `..`, written in iii: the same functions, event, settings and state. What is stored by one is read by the other, and a summary that one wrote stays valid for the other.

- `src/board.iii`, `runs.iii`, `questions.iii`, `pulls.iii` read the other workers, and `portrait.iii` works out one scope from it.
- `src/keeper.iii` keeps the portraits and says when they are read again.
- `src/summary.iii`, `digest.iii`, `writer.iii` are the summary, and `controller.iii` the controller chat.
- `src/life.iii` has the event, the observers and the start, `functions.iii` what others can ask.

Build it with `build.sh`, which builds the page of `../ui` first. Until then `dist/` has an empty page, and the page shows nothing.

## What differs

- Texts are cut by characters, and not by UTF-16 units. An emoji counts once.
- A wrong request gets the message of iii, and not the one of zod.
- The engine address is the one of iii: `--url` and its environment. The change of `0.0.0.0` into `127.0.0.1` is not in this worker.
- `control-plane::config-updated` can still be called, and only looks at everything again: iii itself reads the settings.
- The answer schemas say each field, where the other ones say `object`.
- Two who ask for a scope that fails to be read each try it, one after the other. In the other worker they share one failure.

## Not tried

It was checked and its tests ran with the other workers played. It did not run with an engine, with the page, or with real agents.
