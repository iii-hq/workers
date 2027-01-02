# tailscale, in iii

The `tailscale` worker written in iii: 49 functions of this node and of the tailnet's admin API, and the page of the ADE.

## What differs

- The `tailscale` command runs in the `shell` worker, in calls that nobody can observe, with its limits: an answer that is longer
  than it keeps is an error. It has not run with a real `tailscale` yet.
- `tailscale::serve::add` refuses a target such as `http://127.0.0.1:80@example.com/`. The Rust worker looks at what stands before
  the first `:` and lets it through, and it leads to `example.com`.
- In the schema of the settings, the defaults of the fields in `api` stand in their descriptions. An empty `api` means the same.
- The Rust worker also reads settings that are stored as `{ "tailscale": { .. } }`. This one does not.
- The settings are read by the runtime of iii, so there is no `tailscale::on-config-change`. Wrong settings do not take the place
  of the last good ones, as before, and the worker does not start with wrong ones.
- The admin API is asked through the proxy of the environment if there is one. `TAILSCALE_API_HOSTS` names another host for it.
- The QR code always writes its text as bytes. The one of the Rust worker is sometimes smaller. Both lead to the same address.
- An empty `paths` of `tailscale::file::send` is refused by the function, and the schema does not say `minItems`.
- `tests/beside.py` compares both on stand-ins for the admin API and for the command: `scripts/beside/calls.py tailscale`.

## What is not there

- `--manifest`.
