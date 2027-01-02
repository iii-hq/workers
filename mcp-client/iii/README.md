# mcp-client, in iii

The `mcp-client` worker written in the iii language, for servers that speak Streamable HTTP and for programs: entries and their checks,
approvals, secrets, client credentials, browser sign-in, tools, resources, prompts, views, managed entries and the page are
those of the Rust worker in the folder above, which stays the one that is released. Settings, approvals and sign-in sessions
are kept in the same form, so a user can change over with what is there.

```bash
./build.sh                        # the page of ../ui, and then the program
iiic test .                       # its own tests
iiic test tests/wires --orders=1  # with stand-ins for an MCP server and a sign-in provider
python3 ../../scripts/beside/calls.py mcp-client  # the same calls to the Rust worker, with MCP servers over HTTP and as programs
```

What differs:

- **Programs run through the `programs` worker** (`src/programs.iii`). Of the environment they see what the entry names and the nine basic
  variables. Without a `cwd` one starts in the folder of the shell worker.
- **`HOME`, `LD_*`, `NODE_OPTIONS` and the like in the `env` of an entry** keep a program from starting: the shell worker refuses
  them (`S210`), and the state of the server says so. The Rust worker starts the program itself and passes them on. `PATH` works.
- **Requests go through the `http-client` worker.** It keeps connections for the next request, checks where an address leads
  when the connection stands and before anything is sent on it, and can be held to some machines with `HTTP_CLIENT_REACHES`.
- `mcpServers` has no default in the settings form. Nothing stored is no server, as before.
- When a call to one of this worker's functions has wrong input, the reason is told in the words of iii.

What is NOT there yet:

- HTTP/2, and compressed answers of a server.
- Host names with letters outside ASCII: write them in their `xn--` form.
- Log lines of the language itself are not searched for secrets. This worker's own lines are.
