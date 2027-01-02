# tailscale, in iii

The `tailscale` worker written in iii: 49 functions of this node and of the tailnet's admin API, and the page of the ADE.

## What differs

- `tailscale::serve::add` refuses a target such as `http://127.0.0.1:80@example.com/`. The Rust worker looks at what stands before
  the first `:` and lets it through, and it leads to `example.com`.
- A Console address in a short form of an IP, such as `http://0x7f.1:3114`, is refused. The Rust worker reads it as `127.0.0.1`.
- In the schema of the settings, the defaults of the fields in `api` stand in their descriptions. An empty `api` means the same.
- The Rust worker also reads settings that are stored as `{ "tailscale": { .. } }`. This one does not.
- The settings are read by the runtime of iii, so there is no `tailscale::on-config-change`. Wrong settings do not take the place
  of the last good ones, as before, and the worker does not start with wrong ones.
- The machine of the admin API is named in `TAILSCALE_API_HOSTS`. A proxy of the environment must be in it too, or in
  `TAILSCALE_API_PLAIN_HOSTS` when it speaks without TLS. The stand-in on this machine takes `III_TAILSCALE_API_LOOPBACK=1`, its
  port in `TAILSCALE_API_PLAIN_HOSTS`, and an address with a number, as before.
- The QR code always writes its text as bytes. The one of the Rust worker is sometimes smaller. Both lead to the same address.
- An empty `paths` of `tailscale::file::send` is refused by the function, and the schema does not say `minItems`.

## What is not there

- Running the `tailscale` command. Until iii can run another program, each function that needs it fails with `could not start
  Tailscale CLI: ..`, and `tailscale::status` answers `installed: false` with that text in `error`. All that is done with the
  command and with its answers is written. The `tailscale::devices::*` functions do not need it.
- `--config <file>`, which seeds the settings, and `--manifest`.
