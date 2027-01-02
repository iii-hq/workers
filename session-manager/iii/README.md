# session-manager, in iii

The `session-manager` worker written in the iii language: the same functions, events, settings and files as the Rust
worker in the folder above, which stays the one that is released. Each one reads what the other has written.

```bash
iiic build .
iiic test .
```

What is not there yet:

- The adapter `bridge`. It needs a second connection to another engine. The worker does not start when its settings ask
  for it. The other side of a bridge is there: all 29 `session::store::*` functions and `session::store::on-events`.
- A change of `adapter` while the worker runs. It takes effect at the next start, and until then `session::config-status`
  says `rejected`. So nothing is told to observers again after such a change. All other settings apply at once.
- `~/` in `data_dir`, and the option `--manifest`.

The 251 scenarios of the Rust worker run against it, each with a worker of its own:

```bash
cd tests/rust && III_ENGINE_WS_URL=ws://127.0.0.1:49134 cargo test
```

239 pass. Nine of the others sort sessions of the same millisecond by ids that only the library of the Rust worker counts up,
and three are about what is not there yet, or differs, below.

What differs:

- A name of a file is not brought into the Unicode form NFC, so `e` with a separate accent and `é` are two names.
- A fork copies the bytes of its attachments, where the Rust worker links them.
- A piece of an upload that was written halfway is taken back by writing the file anew.
- After a write that was cut off, the log keeps the piece of a line, and the next line starts after it. Both workers leave
  such a piece out.
- The answers with messages and entries say in their schema one record with optional fields, not one for each role. The
  values are the same.
- An error of base64 says that it is not valid, not at which character.
