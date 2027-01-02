# state, in iii

The `state` worker written in the iii language: the same functions, settings, files and events as the Rust worker in the
folder above, which stays the one that is released. It does not connect to a Redis, and does not start when its settings
ask for one.

```bash
sh build.sh                 # needs `iiic`, and builds the pages of ../ui and ../native-ui when they are missing
iiic test .                 # its own tests
```

What holds the two to each other, with both workers built:

| Test | What it shows |
|---|---|
| `tests/rust` `cargo test --test e2e_state` | The tests of the Rust worker, unchanged, over the mesh of `III_ENGINE_WS_URL`. `the_readme_lists_every_function_the_worker_registers` asks the Rust library and not this worker, so it fails here, and `--test functions` stands for it. |
| `tests/rust` `cargo test --test functions` | Both workers serve the same functions, with the same texts and arguments. |
| `tests/rust` `cargo run --release --example speed rust=<program> iii=<program>` | What each one does in a second, and what it takes of the machine. |
| `tests/archive.py` | Its files are those of older versions, byte for byte. |
| `tests/live.py` | One takes the place of the other on the same files while eight callers write, and no answer is refused, lost or doubled. |
| `tests/killed.py` | What it answered is there after it was killed, again and again. |
| `tests/contained.py` | Held by the system, it works as ever, and bad actors on the mesh and on the disk get nowhere. |

## What a kill leaves

A change is in `state.log`, in the folder of the files, before the worker answers. The Rust worker only keeps it in memory until the next
save, 5 seconds later or less, and a kill loses it. When the scopes are saved, the log goes, and a worker that ends in good order saves
first. A private `compare-and-set` with `durable: true` also waits for the disk itself, so a power cut does not take it either.

The files of the scopes are the same for both, and the Rust worker does not read the log. So after a kill, start this worker once and stop
it before the Rust one takes its place, or the changes of the last seconds are not there. When the Rust worker came first and wrote, this
one leaves the old lines out when it is back, and does not put them over what is newer.

When the log can not be written, as on a full disk, a write is refused with `FLUSH_ERROR` and changes nothing.
