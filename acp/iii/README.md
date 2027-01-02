# acp, in iii

The `acp` worker written in the iii language: all eleven methods, sessions and histories in the scope `acp-v0.3` with their
owners, prompt claims and recovery, the agent contract, the order of events, and the options and environment variables are
those of the Rust worker in the folder above, which stays the one that is released. Sessions of the Rust build 0.3 and later
can be loaded.

**It can not be used in an editor yet.** ACP goes over standard input and output, and a program in iii has neither. This build
stops at its start and says so.

```bash
iiic build .
iiic test .           # its own tests
iiic test tests/talk  # whole conversations, with an engine and an agent that are none
```

What differs:

- **Two connections.** All calls, the event function and the observers go over one of its own (`src/mesh.iii`), as it carries
  `x-iii-rbac-tag`. They belong to a worker `acp-link`. The one that the language makes only says that `acp` is there.
- `--engine-url` may only name what `III_URL` names: set `III_URL`.
- When a request does not fit, the reason after `invalid params: ` is told in the words of iii, and so is a parse error.

What is NOT there yet:

- Reading from the editor and writing to it, and ending the program when the editor closes its side: the three functions in
  `src/pipe.iii`.
- `--help` and `--version`, which need standard output too.
- `RUST_LOG`.
- As in the Rust worker: `session/request_permission`, `fs/*` and `terminal/*`.
