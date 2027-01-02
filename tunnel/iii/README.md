# tunnel, in iii

The `tunnel` worker written in the iii language. **It opens no tunnel yet**: the Rust worker in the folder above stays the
one to use. Functions, answers, the event, errors, defaults, limits, settings and `leases.json` are those of the Rust worker.

```bash
iiic build .
iiic test .
```

What is there: the leases on the disk, the check of each target, the life of a tunnel (starting, ready, reconnecting, failed,
stopped, tries and cooldown), `tunnel::on-changed`, and how the log of cloudflared reads.

What is NOT there yet:

- **Both providers.** `opentunnel` is a Rust library with certificates and TLS for visitors, and `cloudflared` is a program to
  run. `acquire` keeps the lease, and the tunnel goes to `reconnecting` and then `failed`, with an `error` that says so. It
  never has a `public_url`.
- `status` does not look for cloudflared: `prerequisites.cloudflared.found` is always false, with an `error` that says why.
- The lock that lets one process only use `leases.json`. Do not start two of them on one folder.
- The data of `quick-tunnel` does not move by itself. The worker does not start and says which folder to rename.
- `--config`, `--local-config` and `--manifest`. With the first two the worker does not start.

What differs:

- It may only write to `data/tunnel`, or to the folder in `TUNNEL_STATE_DIR` when it is added. `state_path` has to be a file
  right in it, or the worker does not start.
- A change of the configuration takes a restart. `tunnel::on-config-change` is the function that the language makes.
- `expires_at` is kept to the millisecond.
