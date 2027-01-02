# tunnel, in iii

The `tunnel` worker written in the iii language. **Of the two providers only `cloudflared`
is there**: the Rust worker in the folder above stays the one that is released. Functions, answers, the event, errors, defaults, limits, settings and `leases.json` are those of the Rust worker.

```bash
iiic build .
iiic test .
python3 tests/beside.py   # the same questions to the Rust worker and this one, with a fake cloudflared; see the file
```

What is there: the leases on the disk, the check of each target, the life of a tunnel (starting, ready, reconnecting, failed,
stopped, tries and cooldown), `tunnel::on-changed`, and how the log of cloudflared reads.

What is NOT there yet:

- **`opentunnel`, the default of a new installation.** It is a Rust library with certificates and TLS for visitors. With it,
  `acquire` keeps the lease, and the tunnel goes to `reconnecting` and then `failed`, with an `error` that says so. It never has
  a `public_url`. Set `provider: cloudflared`.
- The data of `quick-tunnel` does not move by itself. The worker does not start and says which folder to rename.
- `--local-config` and `--manifest`. With the first the worker does not start.

What differs:

- cloudflared is run by the `programs` worker, with `PATH` and `HOME` only. Why one could not start is told less exactly
  than in Rust. It has not run with a real cloudflared yet.
- It may only write to `data/tunnel`, or to the folder in `TUNNEL_STATE_DIR` when it is added. `state_path` has to be a file
  right in it, or the worker does not start.
- A change of the configuration takes a restart. `tunnel::on-config-change` is the function that the language makes.
- `expires_at` is kept to the millisecond.
