# Gaps met by `home`

None of these blocks it.

1. Keep the fields a record does not know. Views and items written by a newer worker must come back out unchanged.
   `type View = { id: String, ..rest: Map<String, Json> }`
   Meanwhile: an `extra: Map<String, Json>` in each record and a pair of converters (`*_json`, `*_from`) written by hand, and the
   answers that hold a board are `Json`.
2. A schema for an argument that stays `Json`. `ops` is checked by hand because its errors are sentences that name the operation,
   but the schema should still show its shape: `ops: Json[] as Op[]`.
   Meanwhile: the descriptions say it.
3. (Solved: a text or a record.)
4. The data of an error in `stacktrace`, where the original puts it. Meanwhile: the error's fields.
5. In a test, an answer for a function that is called by a computed id: `with "home::state::get" = ..` says that nobody has it.
   `state::claim-namespace` makes that function when the worker starts.
   Meanwhile: the tests were run on a copy whose `state_asked` is a map. They passed.
6. A match gives the wrong type after `Some(Null)`:
   `op.get("x") ?> { None => a, Some(Null) => b, Some(o) => f(o) }` sees `o` as an Option of Json. `check` is content, the answer
   is wrong. Meanwhile: `Some(j)` and then `j == null`.
7. Wait for the first of several things: a flag, a time, a call. Meanwhile: loops that look every 250 ms.
8. Call a library function that changes its value on a part of a record: `d.views_by_id.update(k, f)`.
   Meanwhile: take it out, change it, put it back.
9. Bind a lambda to a `const`. Meanwhile: small named functions.
10. In a test, `now()` after `sleep(n)` may be a few ms less than `n` later.
