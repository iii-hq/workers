# pdf in iii

The functions, settings, texts and page of `../`. What each function does is in `../README.md`.

## It needs `pdf-read`

Reading a PDF is the work of the Rust library `pdf-inspector`. It stays in Rust, in a worker of its own called `pdf-read`, which
**does not exist yet**. Until it does, every function checks its input and then fails with `.. failed: the worker pdf-read did not
answer`. All calls to it go through `reader` in `src/engine.iii`. Its functions are in `/home/user/gaps/pdf.md`.

## What differs

- This worker opens the file, and checks it against `fs_scope` with links and `..` resolved. `pdf-read` gets bytes, never a path.
- A path that is not absolute starts at the folder that the worker runs in (`PWD`).
- A file that is changed for another one after the check is refused. The original would read the other one.
- A box that has not four numbers is refused with a text of its own.
- `config.yaml` of `--config`, `--url` and `--manifest` are not there.

`sh build.sh` builds it, with the page of `../ui`.
