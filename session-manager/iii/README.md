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
- `~/` in `data_dir`, and the options `--config` and `--manifest`.

What differs:

- A name of a file is not brought into the Unicode form NFC, so `e` with a separate accent and `é` are two names.
- A fork copies the bytes of its attachments, where the Rust worker links them.
- The finish of an upload reads the whole file into memory for its SHA-256, and a piece that was written halfway is taken
  back by writing the file anew.
- After a write that was cut off, the log keeps the piece of a line, and the next line starts after it. Both workers leave
  such a piece out.
- The traces of a turn do not carry `iii.tag.hidden`.
- The answers with messages and entries say in their schema one record with optional fields, not one for each role. The
  values are the same.
- An error of base64 says that it is not valid, not at which character.
