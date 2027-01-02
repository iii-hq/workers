# The adapter of "Grok Build (Cursor)"

A small program for Node.js 22.13 or newer that speaks [ACP](https://agentclientprotocol.com) version 1 on its standard input and output and runs the agent of Cursor's `@cursor/sdk`. `build.mjs` makes one file of it, `dist/adapter.mjs`.

The SDK is not part of it and in no `package.json` here: it is loaded from a folder the person had it installed in. `src/sdk.ts` holds the few types the adapter uses, written from [Cursor's documentation](https://docs.grok.com/build/agents-window/sdk/typescript.md).

## What it is given

| What | Where |
|---|---|
| The folder that holds `node_modules/@cursor/sdk` | `III_CURSOR_SDK`, a full path |
| The folder the SDK keeps the chats in, made when missing | `III_CURSOR_STATE`, a full path |
| The key, once, after `initialize` | `authenticate` with `methodId: "api-key"` and `_meta: {"api-key": {"apiKey": "…"}}` |
| Or a sign-in in the browser, in a process that does nothing else | `authenticate` with `methodId: "cursor"`, from a client with `clientCapabilities.elicitation.url` |
| That the chat is on Full | `_meta: {"iii": {"mode": "full"}}` in `session/new` and `session/resume` |
| That a session is only to be asked what it offers | `_meta: {"iii": {"probe": true}}` in `session/new`, in place of the mode |

It never reads a key from anywhere else, and takes the key out of each line it prints. A key that Cursor's agent itself says in pieces, over two updates, it wouldn't notice.

## Signing in

`authenticate` with `methodId: "cursor"` runs Cursor's own sign-in. The page's address goes to the client as `elicitation/create` with `mode: "url"`; a person opens it on any device. Once they said yes there, Cursor makes a key named "iii" and the time, which its dashboard lists, and the answer has it in `_meta["api-key"].apiKey`. The SDK is told to keep nothing, and the client keeps the key. The end of standard input or SIGTERM ends a sign-in that waits.

## What it answers

`session/new`, `session/resume`, `session/set_config_option`, `session/prompt`, `session/cancel` and `session/close`. The session id is Cursor's agent id.

**Models and options.** Cursor's own list for the account, asked once in a process, as ACP's `configOptions`: the model, then each parameter of that model under Cursor's id and name. The effort has the category `thought_level`, fast is `speed` with `off` and `on`, any other is `model_config`. Every parameter goes with every message. Fast starts off. The other options start at Cursor's usual choice for the model, else at the first value. When Cursor lists the combinations it supports, the last choice wins and incompatible options move to the nearest value that works. Ties go to the earlier value in Cursor's list. A chat starts on `auto`, where Cursor picks. It is offered also when the account's list doesn't name it, as Cursor's documentation has it for a model that isn't in the catalogue. Nothing is kept for a resume: the options come back at their start values.

A new chat waits up to 4 s for the list. A later one comes as `config_option_update`. When Cursor can't tell the list, there are no `configOptions` and the chat runs on `auto`. When it refuses the key, `session/new` and `session/resume` answer `-32000`.

**A probe** lists the models and options like any other session, but loads none of Cursor's settings, so no hook and no MCP server of the person starts. It is kept in a temporary folder that goes with the process, and refuses `session/prompt` and `session/resume`.

**Pictures.** Up to 5 in a message, PNG, JPEG, GIF or WebP, up to 15 MB each, as Cursor documents them for [its cloud agents](https://cursor.com/docs/cloud-agent/api/endpoints.md); its page for the library names none. Others are refused before anything is sent.

Grok Build's **Generate image** card shows the saved picture. Only a successful result naming a regular file directly in `~/.cursor/projects/<project>/assets/` qualifies. The adapter checks the real path and the file signature (PNG, JPEG, WebP or GIF), and reads up to 11 MiB. Links, larger files and other results keep their text card.

| Code | When |
|---|---|
| `-32000` | No key yet, or Cursor no longer takes it |
| `-32002` | No session with this id |
| `-32602` | The chat is not on Full, or something in the request can't be taken: a value that isn't offered, a picture of another kind |
| `-32603` | The SDK is missing or has another version, or Cursor ended the turn: its own sentence is the message |

A limit is a `-32603` with `data: {"usage_limit": true, "resets_at_ms": 1798400000000}`. `usage_limit` is true for a spent allowance and false for a temporary rate limit. A model outside the plan is an ordinary failure. The field `resets_at_ms` is there only when its error has a time.

The agent loads the Cursor settings of the person, their team and their organization. It runs their hooks and MCP servers without its sandbox and without asking. The project's own settings stay out. No plugins are loaded, including the person's own. The agent asks questions in text and cannot switch itself into or out of Plan mode. A command it leaves running in the background goes on after a stop, until the process ends.

## Tests

`pnpm test` builds the file and runs it against a stand-in for the SDK (`tests/stand-in`). No account and no network is used.

`pnpm test:real` runs the built file on the real SDK, in the one version the adapter takes. It gets that from npm into a temporary folder that goes afterwards, and then has no network and a made-up key. So it shows that the adapter and the library fit, up to a message that fails cleanly. It shows nothing of a sign-in, the models or a real turn, which need an account.

## Code adapted from T3 Code

MIT License

Copyright (c) 2026 T3 Tools Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
