# memory, in iii

The `memory` worker written in the iii language: the same functions, settings, routes, prompts, screens and files as the Rust
worker in the folder above, which stays the one that is released.

**It does not start yet.** `start()` in `src/main.iii` refuses, because the language does not give it three things that guard
what one bank may see of another:

- the baggage of a call, which says whose turn a call belongs to;
- whether an observer made a call or a caller did;
- traces without the values of calls.

`Baggage` in `src/scope.iii` and `delivered` in `src/seams.iii` stand in those places. Only tests fill them.

```bash
iiic check .
iiic test .
tests/run.sh    # whole passes, with a state, sessions and a router that only play their parts
```

What is not there:

- `--config`, `--manifest` and `III_MEMORY_UI_WATCH`.
- The lock file `vectors.lock`, which keeps two processes from writing the vectors at once. Do not run two on one folder.
- A stable id for the observer of the extraction queue, and observing again when the engine reports a conflict of ids.

What differs:

- A change of `data_dir` is rejected until the next start.
- A REST route calls its function over the mesh, with 60 s. Observers of that function see those calls too. A failure with a code
  that is not known answers 500 `storage`.
- A reply of a model that is both broken and cut keeps its whole items. The other one fails there.
- Some errors about a reply or a file lack the details of the Rust parser.
- The time zone of the host comes from `TZ` or the link `/etc/localtime`. Where that link is a copy, it is UTC.
- The count of superseded pieces joins the tally at once.

The screens in `dist` are those that the original builds (`build.sh`).

It was never run against an engine or a model, nor beside the Rust worker on one folder.
