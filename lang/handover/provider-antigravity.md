# provider-antigravity

## A second start of this program
What for: the original starts itself again as the MCP server of a turn. In iii a second one would join the mesh under the same
name. Needed: a start that does not connect, and the path of the program. Meanwhile: `src/mcp-stub.sh`, 50 lines of `sh` and `awk`.

## Needed of shell
A terminal that nobody can observe (`shell::program::open` with `terminal: { cols, rows }`). Meanwhile: `script` in `src/hidden.iii`.

## Stopping what runs when the worker stops
`stop` runs after the last call. A turn can take minutes, and the original ends it at once with a transient error, so that the
router tries again. Needed: something that runs when the worker is told to stop, before it waits for its calls.

## Waiting for the first of several
A line of the program, an abort, or a time: now it looks each 250 ms. Needed: a wait that ends with the first of them.

## Smaller ones
- The name of this computer, on every system (`/proc/sys/kernel/hostname` is Linux), and the folder that the worker runs in.
- `File.make_folder` that fails when it is there, and takes a mode (0700).
- A place inside of a folder from the environment, such as `.gemini` in HOME. Now all of HOME is open to it.
- `const X = f() ?> ..` cannot hand the error on as its own enum: `Err(e)` is a `Failure` that fits no function that takes the enum.
- Inside of an arm, `=> { tools }` is a block and not a record. It passes the check and gives the value itself. A warning would help.
