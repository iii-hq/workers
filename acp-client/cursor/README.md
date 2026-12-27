# The adapter of "Grok Build (Cursor)"

A small program for Node.js 22.13 or newer that speaks [ACP](https://agentclientprotocol.com) version 1 on its standard input and output and runs the agent of Cursor's `@cursor/sdk`. `build.mjs` makes one file of it, `dist/adapter.mjs`.

The SDK is not part of it and in no `package.json` here: it is loaded from a folder the person had it installed in. `src/sdk.ts` holds the few types the adapter uses, written from [Cursor's documentation](https://docs.grok.com/build/agents-window/sdk/typescript.md).

## What it is given

| What | Where |
|---|---|
| The folder that holds `node_modules/@cursor/sdk` | `III_CURSOR_SDK`, a full path |
| The folder the SDK keeps the chats in, made when missing | `III_CURSOR_STATE`, a full path |
| The key, once, after `initialize` | `authenticate` with `methodId: "api-key"` and `_meta: {"api-key": {"apiKey": "…"}}` |
| That the chat is on Full | `_meta: {"iii": {"mode": "full"}}` in `session/new` and `session/resume` |

It never reads a key from anywhere else, and takes the key out of each line it prints. A key that Cursor's agent itself says in pieces, over two updates, it wouldn't notice.

## What it answers

`session/new`, `session/resume`, `session/prompt`, `session/cancel` and `session/close`. The session id is Cursor's agent id.

| Code | When |
|---|---|
| `-32000` | No key yet, or Cursor no longer takes it |
| `-32002` | No session with this id |
| `-32602` | The chat is not on Full, or something in the request can't be taken |
| `-32603` | The SDK is missing or has another version, or Cursor ended the turn: its own sentence is the message |

The agent runs with Cursor's own settings from the project and the person (hooks and MCP servers among them), without its sandbox and without asking. A command it leaves running in the background goes on after a stop, until the process ends.

## Tests

`pnpm test` builds the file and runs it against a stand-in for the SDK (`tests/stand-in`). No account and no network is used.
