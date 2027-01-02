# mcp-client, in iii

The `mcp-client` worker written in the iii language, for servers that speak Streamable HTTP and for programs: entries and their checks,
approvals, secrets, client credentials, browser sign-in, tools, resources, prompts, views, managed entries and the page are
those of the Rust worker in the folder above, which stays the one that is released. Settings, approvals and sign-in sessions
are kept in the same form, so a user can change over with what is there.

```bash
./build.sh                        # the page of ../ui, and then the program
iiic test .                       # its own tests
iiic test tests/wires --orders=1  # with an MCP server and a sign-in provider that are none
```

What differs:

- **Programs run in the `shell` worker** (`src/programs.iii`), in calls that nobody can observe. `/bin/sh` takes every variable
  away that the entry does not name and that is not one of the nine basic ones, and then becomes the program. Without a `cwd`
  it starts in the folder of the shell worker. Whether a folder is missing is told in the words of the shell worker.
- **`PATH`, `HOME`, `LD_*`, `NODE_OPTIONS` and the like in the `env` of an entry** keep a program from starting: the shell worker refuses
  them (`S210`), and the state of the server says so. The Rust worker starts the program itself and passes them on.
- **Two connections.** The functions of the servers (`mcp::<server>::<tool>`), and those of this worker that nobody may
  observe or that look at who calls, are registered by `src/mesh.iii` over a connection of its own. They belong to a worker
  `mcp-client-link`, and are not in `interface.json`.
- One connection for each HTTP request. None is used twice.
- An address is checked when the connection stands and before anything is sent on it, and not before connecting.
- `III_MCP_CLIENT_HOSTS` can name the machines that this worker may reach. Without it: every one.
- `mcpServers` has no default in the settings form. Nothing stored is no server, as before.
- When a call to one of this worker's functions has wrong input, the reason is told in the words of iii.

What is NOT there yet:

- HTTP/2, and compressed answers of a server.
- Host names with letters outside ASCII: write them in their `xn--` form.
- Log lines of the language itself are not searched for secrets. This worker's own lines are.
