# programs

Programs to talk with, for other workers: a coding agent, an MCP server, a browser. They run in the `ide` worker, and here what they
write becomes one stream of lines that says at last how the program ended.

- `open`: starts a program and streams `opened`, a `line` for each line, and `ended` with its exit status and the end of its error
  output. `silence` comes while nothing else does. With `pieces` it streams the bytes as they come, for a terminal
- `run`: runs a program to its end and gives what it wrote
- `write`: puts a text into its input, or closes that
- `stop`: ends it and all that it started

Whoever calls `open` gives the name for `write` and `stop`, so it can stop a program that is still about to start. Who knows the name
can use it: take one that nobody can guess. The program ends when nobody reads its stream any more.

    for said in programs::open({ name, program: "codex", args: ["app-server"] })? {
      said ?> {
        Opened { pid } => programs::write({ name, text: "{\"method\":\"initialize\"}\n" })
        Line { text } => heard(text)
        Ended { how, errors } => log.info("it ended: ${how}", { errors })
        _ => {}
      }
    }

A program sees all variables that the `ide` worker gives. `keep_env` names the only ones that it is to see beside those in `env`, and `path` is its `PATH`. With
either of them too a program that is not there is `PROGRAM_NOT_FOUND`, before anything is streamed. `longest_line` leaves out a line that is longer, and tells it as `too_long`.
