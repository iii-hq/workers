# Private Linux folder-host execution

`__folder-host` is a dedicated service-manager entry, not an advertised `worker.seal` capability. Ordinary adapter startup does not scan for FDs, start a publisher, or look for a service. A deployment that cannot prove the configured host profile fails before worker code; there is no fallback to an arbitrary directory or to the logical store.

## Private launch and trust

Only the trusted unprivileged supervisor may launch this interface. Directly exec the trusted adapter binary with the sole argument `__folder-host`. Connect two fresh unnamed `AF_UNIX/SOCK_STREAM` pairs to its stdin (admin) and stdout (delivery). Keep stderr separate. Close unrelated descriptors. The child checks that each distinct pair was created by its immediate parent with matching non-root credentials. This is **private distribution**, not authentication by socket type or by UID; `SO_PEERCRED` on a pair identifies its creator, not a later descriptor recipient. Do not forward these sockets or the manager token to workers.

Structured messages are `FHR1`, four-byte big-endian length (1–4096), then UTF-8 JSON. Rights occupy a separate single tagged byte; receive with `MSG_CMSG_CLOEXEC`. Three first messages are deliberately distinct:

* **Real manager:** `{"mode":"private-mounted-manager-v1"}`. Supply the manager's independent trusted environment (`HOME`, `III_SANDBOX_WORKER_TOKEN`, exactly one `III_SANDBOX_HOST_ROOTS`); no field in this message chooses identity, privilege, executable, root, generation, backend or peer. The real `WorkerVms` starts another copy of this adapter in the mounted issuer role below. Only on verified deployment does it return `{"managed_folder":"…"}`. Submit one normal authenticated `WorkerStartSealedRequest` with exactly that direct directory as its one read-only mount. The manager reserves the actual instance, independently opens the project and directory without symlinks, and enrolls that exact `SealRun`. This private entry refuses at backend qualification; it does not serve a general control API or start an unqualified VM/jail. A successful deployment message is not a worker start receipt.
* **Mounted issuer:** `{"mode":"mounted-publisher-v1"}` followed by `P` with one **project** FD from its launching manager. An ordinary directory is not a provisioned project. Only the store can create the new publisher and bind its kernel session, placement, persistence and lifetime to the read authority. No guest folder or existing operator child is supplied as a mountpoint. The issuer returns `{name,project,folder,generation}` on delivery. It remains alive while deployed; closing admin also cancels an idle deployment. On one `E` followed by `{run,generation}` it enrolls that exact run and independently expected generation. The issuer creates a fresh control pair and returns `{activation:{issuer_pid,control_cookie},run,placement}`, followed by `C` carrying the control endpoint. The manager checks the expected PID from its own spawn, the cookie on private delivery and the full run/placement. Nothing is installed on first use by a worker.
* **Logical activation smoke:** a `SealRun` followed by `S` and one scratch directory. This preserves the original `{issuer_pid,control_cookie}` plus `C` response and provisions anonymous regular-file identities only. It cannot issue a mounted deployment receipt, supply an adapter challenge, or enroll a real directory. Do not substitute it for the mounted issuer.

## Read lease and teardown

Both ends derive directory identities using `PinId::from_pin` (including `STATX_MNT_ID_UNIQUE`) on independently held directory FDs. The adapter generates a fresh `ReadAttempt` with the reserved run and these pins. On authenticated control the issuer must authorize against its deployed session, not against a request-supplied path or self-reported helper inode. It returns a matching `ReadOffer`, then `V` with exactly one distinct filtered read socket. The manager checks the echoed challenge, lease, generation and socket origin. `A`/`K` finish the handshake. There are no publish or admin commands on the read endpoint. Neither directory FD enters a sealed boot handoff.

The manager retains the pins, reservation, control, and owned issuer through this one run. Control EOF revokes admission; extra bytes and missing acknowledgements are errors. Admin loss or protocol error interrupts the issuer. Normal release closes the view and control, then checks the exact child's drain/exit before releasing the reservation. EOF alone is not a drain receipt. Setup frames and teardown have deadlines. A hung issuer is not considered drained; its private process group is terminated and its child reaped. Never treat a matching pin tuple, mount type, nonce, environment flag, or successful in-memory read as mount qualification.

## Reproducible unprivileged checks

With a locally built adapter binary, as an ordinary non-root user:

```sh
python3 src/folder_host/service/mounted_refusal.py "$(pwd)/target/debug/sandbox-libkrun"
python3 src/folder_host/service/activation_smoke.py "$(pwd)/target/debug/sandbox-libkrun"
```

The first runs the **real manager and issuer** on connected sockets with a disposable ordinary project. It requires deployment refusal before enrollment and verifies the original note is unchanged. The second exercises the separate logical activation path and requires manager loss to cancel incomplete admission. Neither test mounts anything, launches a worker, or establishes positive host/backend qualification. See [the service/store contract](MOUNTED.md) for the boundary between provider evidence and adapter correlation.
