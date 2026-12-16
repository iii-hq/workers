# Private Linux manager execution

`__folder-host` is a dedicated service-manager entry, not an advertised `worker.seal` capability. Ordinary adapter startup does not scan for FDs or look for a service.

## Private launch and trust

Only the trusted unprivileged supervisor may launch this interface. Directly exec the trusted adapter binary with the sole argument `__folder-host`. Connect two fresh unnamed `AF_UNIX/SOCK_STREAM` pairs to its stdin (admin) and stdout (delivery). Keep stderr separate. Close unrelated descriptors. The child checks that each distinct pair was created by its immediate parent with matching non-root credentials. This is **private distribution**, not authentication by socket type or by UID; `SO_PEERCRED` on a pair identifies its creator, not a later descriptor recipient. Do not forward these sockets or the manager token to workers.

Supply the manager's trusted environment: `HOME`, `III_SANDBOX_WORKER_TOKEN` and `III_SANDBOX_HOST_ROOTS`. No field of a message chooses identity, privilege, executable, generation, backend or peer.

Structured messages are `FHR1`, a four-byte big-endian length, then UTF-8 JSON. Every frame is at most 4096 bytes, except the start request: its bound is derived from its own mounts (4096 bytes for everything else, plus one row per mount: fixed keys and two `PATH_MAX` paths, each byte at most a 6-byte JSON escape). Rights occupy a separate single tagged byte; receive with `MSG_CMSG_CLOEXEC`. The first message selects one mode:

* **Exact manager:** `{"mode":"private-exact-manager-v1"}`, then `P` with one directory FD that must be the identity (device, inode and mount) of the one `III_SANDBOX_HOST_ROOTS` project. The reply is `{"exact_project":true}`. The start request may then grant exact files of that project only (a mediated jail or the VM).
* **Grants manager (F12 v2):** `{"mode":"private-grants-manager-v2","exact_root":"/…"|null}`. With `exact_root`, `P` follows with one directory FD that must be the identity of `exact_root`: the exact files' project, apart from the source root. The reply is `{"exact_project":bool}`. The start request may then grant host folders (plain host paths, read-only or writable, under `III_SANDBOX_HOST_ROOTS`) and exact files.

Then, in either mode, one normal authenticated `WorkerStartSealedRequest`. The manager reserves the actual instance, admits each grant, runs the actual backend selection and boot command, and replies with the start receipt. After it, the supervisor has 60 seconds to deliver the complete authenticated stop (`FHR1` + `{auth,vm_id,instance,grace_ms}`) for that instance; the manager replies with the stopped status. This is not a general control API.

A tracked startup failure may produce one best-effort `start-failed` FHR1 frame instead of a ready receipt, after the usual cancellation and cleanup attempt. Its integer code is a diagnostic hint, never a cleanup or startup acknowledgement. Nothing reads stderr or accepts a guest-provided reason.

## Host folders

A folder grant is any existing host directory at or under a host root. The manager opens it from `/` one part at a time with `openat2` (`RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS`), so the check and the pin are one walk. It refuses `/`, a path with a `.iii` part (any case), a symlink part or a `..` part, and a directory that is or is inside a reserved object: the adapter's state (which holds every run's scratch), `~/.iii`, Compose's state folders, and the exact files' project. A writable folder must also not hold a reserved object outside a `.iii` folder: the worker could rename the object's parent away and fill its path. A writable folder must not be equal to or hold another folder of the run or the exact files' project (every exact file is a direct child of it); read-only folders may overlap, and the guest sees each grant with its own mode. A folder on vfat, msdos or exFAT is refused: those filesystems keep no stable identities. One `__folder-proxy` per run serves every folder; the manager keeps only its control end. Its stop revokes the proxy and waits up to 5 seconds for exit 0; any other end is "not drained" and the run's state is retained.
