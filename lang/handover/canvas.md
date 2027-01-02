# canvas: what the language lacks

1. **Images** (blocks the picture of a place). For `canvas::notes::read`: open a PNG, JPEG, WebP or GIF with a limit for its memory
   (400 MB), its size, cut a rectangle, make it smaller (bilinear), set pixels or draw a ring, and write a PNG.
   Smallest: `b.image(most: 400000000)?.crop(x, y, w, h).fit(1280, 1280).ring(x, y, radius, thick, colour).png()`.
   Meanwhile `cut_around` in `canvas/iii/src/pictures.iii` refuses with a clear text.
2. **The compiler stops** in `iiic test` at a function that only throws its parameter; `check` finds nothing:
   ```iii
   enum E { A "a" { why: String } says "${why}" }
   fn refuse(r: E): Int throws E { throw r }
   fn words(r: E): String = refuse(r) ?> { Ok(u) => "", Err(e) => e.message }
   test "x" { expect words(A { why: "b" }) == "b" }
   ```
   `panicked at src/low/read.rs:513: ; is missing in fn0`. What for: the text of an error value, which has no `.message` by itself.
   Meanwhile it is read from the value's JSON.
3. **Exchange of two files in one step** (`renameat2` with `RENAME_EXCHANGE`, `renamex_np`): `f.exchange(other)`, so that what a
   person saved between the read and the write is never lost. Meanwhile: read right before the write.
4. **A folder held open**, so that no link on the way to a file is followed, whatever happens to the names: `folder.open_at(path)` or
   a `read` and a `write` that refuse links. Meanwhile the real path is looked at before and after.
5. **Waiting with a limit**: `promise.join(within: 20000)` gives None when it isn't done, and the work goes on. For
   `canvas::look`, which answers with the pictures that are done in 20 s. Meanwhile: a memory that is looked at each 40 ms. And
   waiting for an event of the own worker, for `canvas::notes::wait` (now looked at each 200 ms).
6. **More than one at a time**: `turn("browser", places: 2)`. Meanwhile `free_turn` on one name and then `turn` on another.
8. **HTTP client** with the system's proxy and certificates, for the fonts of Google. Meanwhile HTTP/1.0 over `tls(..)`.
9. **HTML**: a reader of a page's tags, and all its named entities. Meanwhile regular expressions.
10. File times in nanoseconds.
11. Spread of a record type in another: `type Row = { ..Head, boards: Int }`. Meanwhile the fields are written again in `ListRow`,
    `NoteRead` and the answer of `rounds::get`.
12. `export` as the name of a parameter is taken, and can only be read through `{ .., export }` of a record.
13. A non-empty `Map<String, _>` says that it has `""` (see kanban.md).
