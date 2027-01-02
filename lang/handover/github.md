# Gaps met by `github`

4. **`observe(.., to: f)` where `f` reads a stream** ("can not be called from outside"), though `source ~> f` may. Meanwhile
   `hand_in` in `src/hooks.iii` takes the input as `Json` and calls `webhooks::receive`.
   **And a fault: a function that answers without reading the stream it was given makes the process spin** (100 % of a core, seen
   in `iiic test`, which never ends):
   ```iii
   export fn take(read: Bool, body: Stream<String>): Int { if !read { return 0 }; let n = 0; for x in body { n += x.len() }; return n }
   fn write_body(to: Sink<String>) { to.send("{}"); to.close() }
   test "unread" { const c: Channel<String> = channel()
     spawn write_body(c.writer)
     const n: Json = call("w::take", { read: false, body: c.reader }) }
   ```
   It matters for every webhook that refuses a request before its body.
5. **Pictures**: `image_resize::resize` takes a stream of the engine, and iii has no `pipe()` of bytes to hand over (`http.md` 5).
   `smaller` in `src/media.iii` stands for it; the whole picture is answered.
6. **A crash of the compiler** in `test`, which `check` does not see. `` `;` is missing in fn222 `` (`low/read.rs:513`):
   ```iii
   enum Bad { Big { why: String } says "${why}" }
   fn fail_as(f: Bad) throws Bad { throw f }
   ```
   The parameter is a pointer in C, `(*v0)`, and `gen.rs:1380` makes the name `(*v0)e` of it. Meanwhile: `let same = f`, then `throw same`.
7. Setting the time of a file (`touch`), to know which cached one was read last. Meanwhile: in memory.
8. Proxies of the environment (`HTTPS_PROXY`, `NO_PROXY`) for `tls(..)`.

## Needed of shell

- **How much output to keep, for one call** (`max_output_bytes`). The reads of pull requests take up to 24 MiB.
- Output as base64: bytes that are no UTF-8 arrive changed.

## Needed of database

- **`query` and `transaction` that nobody can observe**, for stores that hold secrets, and a `synchronous` of `FULL` for a
  connection. Meanwhile the keys of the webhooks are in files (`key_file` in `src/hookstore.iii`).
