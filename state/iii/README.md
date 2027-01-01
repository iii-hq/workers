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
| `tests/contained.py` | Held by the system, it works as ever, and bad actors on the mesh and on the disk get nowhere. |
