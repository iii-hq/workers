# context-manager, in iii

The `context-manager` worker written in the iii language: the same functions, settings, estimates, texts and lease files as
the Rust worker in the folder above, which stays the one that is released.

```bash
sh build.sh          # needs `iiic`, and builds the page of ../ui when it is missing
iiic test .          # estimates, images, results, the kept part, leases, what a failure means
tests/run.sh         # also whole requests, with a router that is played
```

What is different:

- `context::hear-summary` is new, and internal. It takes in the stream of `router::chat`, since in the language only a
  function with a stream as its parameter can read one. It does nothing for anybody else.
- `ui-content` is `context::ui-content`, and was `context-manager::ui-content`.
- When a summary takes too long, the call of the router is not taken back: nobody reads its answer any more.
- The schema of the answered messages has the fields of all roles, and does not say which role has which.
- The arguments of a call keep the order of their fields in the text for the summariser. The original sorts them.
- A stored setting that does not fit ends the worker at the start, as in the original. At a later change a misspelled field
  passes without a word, and the other settings count.

What is not there:

- A new `lease_dir` while the worker runs: it counts from the next start. A `lease_dir` with `~` ends the worker.
- `--config <file>`: the first settings from a file. The worker logs that it does not read it. `--manifest` is not there.
