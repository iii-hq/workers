# Gaps found with acp-client

1. `||` between two `Bool?` passes `check`, and `test` then panics in the compiler (`src/low/read.rs:555`, "Rec(54) is no Bool").
   `type T = { a: Bool? }`, `const x = t.a || u.a`. `&&` between `Bool?` and `Bool` is refused, as it should be. Meanwhile: `== Some(true)`.
2. A caught error cannot be thrown again: `Err(e) => throw e` is refused, as `e` is a Failure. Code that stops a program and then passes the error on needs an enum with one variant, or one arm for each. Something like `finally`, or `throw e`.
3. A function whose output is read by another function has to look every 10 ms (`sleep`). A mailbox, or waiting until a value of a `memory` resource changes, would do. Each conversation with a turn looks 100 times a second, and each idle one 10 times.
4. No decoding of bytes that are not all UTF-8 (`lossy` in `wire.iii` does it by hand).
5. `config` replaces `${NAME}` and puts defaults for wrong values, and this worker must report those and compare the text as it was written. So it reads `configuration::get` with `raw: true` itself.
6. `check` names one error at a time. A new worker of 5,000 lines took 25 rounds.
7. `shell::program`: is the limit of a frame 16 MiB there too, does `stop` reach the whole process group (TERM, then KILL after 3 s, as the original), and may `env` hold HOME and PATH? PATH goes as `III_ACP_PATH` through a small script meanwhile.
8. The address of the engine as this worker knows it: an agent is given `III_URL`, or ws://127.0.0.1:49134. A `--url` of the worker is not visible.
9. Tests cannot mock workers that are not beside this one, so no test runs a whole turn with a made-up agent.
10. `shell::program::run` with `stdin`: how much may go in at once? An attached file goes in pieces of 8 MiB, 11 MB as base64. Not tried with an engine.
11. No way to bring a text to one Unicode form (NFC). Needed for the names of files. Meanwhile: as they are.

Nothing blocks the worker. Faults in the original: none found.
