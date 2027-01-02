# storage: what iii lacks

## 5. A place that follows its setting

The folder of the local buckets and the address of their server are settings that change while the worker runs. A resource is
decided when it starts. Meanwhile: at the next start, and until then a changed `data_dir` makes local buckets unavailable.

## 6. Options of the command line

`--config`, `--manifest`, `--relay-max-sessions`, `--relay-memory-mib`. Meanwhile: the last two are environment variables.

## 8. Hard links in tests

`File.link` always fails on the files of a test, so the move of a local object by a link is not tested.

## 9. Faults of the compiler

- After `Some(Text(t))`, the `v` of a later `Some(v)` on a `Json?` is no usable Json: `v.int()` is refused with
  "(Json) has no `int(..)`". Smallest: `j.get("n") ?> { Some(Text(t)) => t.int(), Some(v) => v.int(), None => None }`.
  Meanwhile: a function of its own that matches the Json.
- `throw NoEvent::Malformed { why: "x" }` in the arm of a match is refused with "expected a pattern, found `{`", though the
  checker itself proposes `NoEvent::Malformed`. Meanwhile: another name.

## 10. Smaller wishes

- A time limit for a call that is told to end: what was started goes on to its own limit.
- The credential sources of AWS that run a program (`credential_process`) need running other programs.
- SQLite and SSH tunnels are not needed here. See `database.md`.
