# The chat tools on a running engine

`run-tests.sh` starts an engine with the released `harness`, `session-manager`,
`approval-gate` and `http`, this checkout's `mcp-server` and a made-up model,
and uses the four chat tools the way an MCP client does. No account, no key and
no cost: the model is `fake-model.mjs` on loopback.

It checks that

- a project and its chats are listed, page by page,
- `iii_chat_wait` answers `still_working` when its time is up, and at once when
  the turn ends or a call is held for the person,
- a held call is named without its arguments,
- a long message is read in parts,
- the waits leave no observer behind.

```bash
mcp-server/tests/e2e/run-tests.sh              # builds mcp-server first
mcp-server/tests/e2e/run-tests.sh --no-build   # uses target/debug/mcp-server
```

It needs `iii`, Node 22 and the network, for the released workers. The engine,
the model and `/mcp` listen on 127.0.0.1 at `E2E_PORT` (24710) and the two ports
after it. All it writes is in `run/`: the logs stay, `--keep` leaves it running.
