# sandbox-libkrun

The libkrun sandbox adapter: it runs sandboxes and worker VMs as libkrun
microVMs on the engine's host. The engine's `sandbox::*` router forwards each
sandbox call to it as `sandbox-libkrun::<operation>`, and Compose boots
`package://` and `path://` VM workers through its `sandbox-libkrun::worker::*`
functions. You rarely call it directly: callers use `sandbox::*`, and Compose
installs this adapter when a project needs it.

## Install

Compose adds it on its own when a project needs sandboxes or VM workers. To
add it by hand on iii 0.26 or later, use the `iii-sandbox` alias, which pins
the adapter to the sandbox contract major the engine supports:

```bash
iii call compose::add worker=iii-sandbox
```

Older Compose has no such alias, so pin the range yourself (0.2.x implements
sandbox contract 1). On iii 0.25 and earlier the command is `iii trigger`
(iii 0.26 accepts it as an alias of `iii call`):

```bash
iii trigger compose::add worker=sandbox-libkrun@^0.2
```

Calling `sandbox::*` through the router needs iii 0.26 or later; the
`sandbox-libkrun::*` ids work on iii 0.24 and later.

## Quickstart

Run code in a fresh VM through the router, which forwards to this adapter:

```bash
iii call sandbox::run --timeout-ms 300000 \
  --json '{"image":"python","code":"print(6*7)","lang":"python"}'
```

The reply carries `stdout` (`42`), `stderr` and `exit_code`; the VM stops
when the call returns. The first call pulls the image, so it is slower. `sandbox-libkrun::run` takes the same payload directly.

## What it serves

| Functions | Purpose |
|---|---|
| `create`, `exec`, `stop`, `list`, `catalog::list`, `run` | Sandbox lifecycle and one-call runs |
| `fs::ls`, `fs::stat`, `fs::mkdir`, `fs::rm`, `fs::chmod`, `fs::mv`, `fs::grep`, `fs::sed`, `fs::write`, `fs::read` | Files inside a live sandbox |
| `network::set`, `network::events` | The policy of a sandbox's network, and what its guest tried to reach (contract 1.5) |
| `adapter::info` | Adapter name and version, wire contract version, optional `features`, and the `boundaries` this host can make |
| `worker::build`, `worker::prepare`, `worker::start`, `worker::status`, `worker::logs`, `worker::stop`, `worker::destroy` | Compose's worker VMs, with host folders as `mounts` (contract 1.6; see below) |
| `worker::start-sealed`, `worker::seal-events` | A sealed start of a worker and the refusals of its run (`worker.seal`; see below) |

Every id is prefixed with `sandbox-libkrun::`.

### Contract 1.8 and sealed workers

`adapter::info` reports wire contract 1.8. The overlay mode advertises
`worker.seal` only when a sealed backend works on this host (the sealed VM's
prerequisites and, on a host that restricts user namespaces, the signed door;
else the jail's); the legacy mode never does. Without it,
`adapter::info.seal_unavailable` lists why, one line per failed check,
prefixed `vm:`, `jail:` or `cgroup:` (the legacy mode: `worker.seal needs
the overlay rootfs mode`). With it, when a sealed start selects the jail
because the sealed VM does not run here, `adapter::info.seal_vm_unavailable`
gives the VM's first failed check, as its `vm:` line would give it without
the prefix (e.g. `missing KVM device`, or the signed door's reason for role
`vmm`); absent when a sealed start selects the VM. Compose shows it as
`vm_unavailable` in `compose::status`, and warns with it when the host runs
VMs. On macOS on Apple Silicon the one sealed backend is the VM on
Hypervisor.framework, with no jail and no cgroup: without it,
`seal_unavailable` gives `vm: <check>` (the VM's first failed check) and
`jail: needs Linux`; a build for an Intel Mac gives `vm: needs Apple Silicon`
(see [A sealed VM on macOS](#a-sealed-vm-on-macos)). The feature comes with two routes:

| Route | What it does |
|-------|--------------|
| `worker::start-sealed` | Boots the key's next instance in a VM, else a jail, never unsealed. Answers with the run and its boundary only after the boot owner bound the policy and the refusal journal to the run, before any worker code runs. S305 when no boundary takes the seal; S502 while the key's VM is preparing or running. |
| `worker::seal-events` | The run's refusals after the cursor `after`, with `next` and `dropped`. Same tokens as `worker::status`. |

- **Guest env.** Of the caller's `III_*` names, only `III_TOKEN`,
  `III_NAMESPACE`, `III_CONFIG_NAME` and `III_COMPOSE_DIR` reach the guest;
  never `III_FX` or `III_INTERFACE`. The engine URL goes through the gateway
  `100.96.0.1`.
- **Lease.** Every run that `worker::start-sealed` starts is leased, with
  the project token too: when no `worker::logs` follows it for the lease
  grace, it stops.
- **Final page.** After a stop, the adapter keeps reading the run's control
  stream to EOF; it ends its own side after the confirmed reap. When the boot
  owner obeyed the stop within its grace, and the stream ended between
  pages, that history is the run's final page. A run whose VMM or jail
  launcher ends by itself with a code (see **Exit code**: the workload's,
  0 too, or the init's own) gets an end record from its boot owner: the
  boot owner sends the refusals its journal holds that it did not send yet,
  then the record (the code and the journal's end), then exits with that
  code. With a record of the boot owner's own exit code, at the end of the
  pages read, the history is the final page too. It answers `worker::seal-events` until the next start of
  the key, or 120 s, and holds no key or write claim: those end with the
  run, as before. A read after the run's end and before its reap waits for
  the reap, up to 30 s. After a lost control stream, a cut or bad page, an
  exit code without its record, a signal, a journal that lost a record or
  any other end, and after the 120 s, the answer is S300; after the next
  start, S503. The page holds the refusals the boundary journaled before
  the end: a connection attempt that the network stack did not handle yet
  when the VMM or the workload ended (at a stop or at the run's own end),
  in the guest or in the boot owner, is not in it.
- **Exit code.** For a run that ends by itself, `worker::status` and
  `worker::stop` give the exit code that its VMM or jail launcher passes to
  the boot owner: the workload's (128 + a signal that ended it), or the
  init's own (1 in the VM, 111 in the jail). Any other end (a stop, a kill
  by the boot owner, a cleanup failure) gives 1, or the boot owner's
  signal. An exit 0 whose end record the boot owner cannot send (its
  journal lost a record, or its manager is gone) gives 1.
- **Output.** The workload's stdout and stderr, merged in the order written,
  go to the run's console log as `stdout` records (`worker::logs`), so the
  last lines before an early exit are there. In a VM they come through an
  output-only console port (`iii.output`), in a jail through the launcher's
  stdout; the boot owner copies them to its stdout and waits at most 2 s
  after the reap for the last bytes (when it waits longer, it says so on its
  stderr). In a VM, PID 1 waits 200 ms after the workload ends, to give the
  VMM time to take the queued bytes before the VM ends. This is best-effort:
  on a slow host the last bytes of a VM can be lost, so a missing last line
  does not prove that the workload did not write it. The boot owner's own lines
  stay on its stderr. The text is never parsed: no receipt, refusal or end
  record comes from it, and the readers are those of `worker::logs` (the
  project token or the run's own scoped token). The seal already lets the
  workload write to the engine's log (`engine::log::*`). The pump splits a
  line over 64 KiB into records, and the log rotates at 10 MiB, so a
  workload that writes much moves older lines, the boot owner's too, out of
  the log.
- **Writable paths.** The same in a VM and in a jail: `/workspace` (`HOME`
  unless the image sets it), `/var/tmp` (when the image has it as a real
  folder that others can reach and write, as 1777), `/tmp` (`TMPDIR`), `/dev/shm` and
  the writable grants. The rest of the root, `/run`, `/dev` and `/sys` are
  read-only before the release. A new file or folder there (for example a
  relative store path resolved against `III_COMPOSE_DIR`, a host path) is
  `EROFS` ("Read-only file system") in both boundaries, and so are an
  unlink or rename of an exact file and a new file beside it (its parent is
  part of the root). A write open of an image file without truncation
  (append, read-write) is `EACCES` in a VM (uid 65534 does not own it) and
  `EROFS` in a jail. Grant the folder to keep data on the host, or use
  `/workspace` or `/tmp` for data of one run.
- **Names.** A host name that resolves to a loopback address (`127.0.0.0/8`)
  is refused at setup. A host name with no address, such as
  `metadata.google.internal` outside Google Cloud, stays closed and does not
  stop the start.
- **A killed adapter.** A run's write claim
  (`~/.iii/sandbox/workers/.sealed-write-claims-v1/<vm_id>`) normally ends
  with the run. When the adapter dies first (`kill -9`), the claim and the
  staging folder `.sealed-stage-<generation>` stay, and only a sealed start
  releases them (until then an ordinary start or a build of that key is
  refused). A sealed start on that state folder releases both when the end
  is proved: the adapter, the folder proxy and the boot owner recorded in the
  staging folder (pid and start time, in the same pid namespace) are gone,
  and the boot owner's witnesses show no cgroup leaf and, on the jail, no
  stage left; or this machine (`/etc/machine-id`) booted again since. On
  the jail, a launcher killed before it unmounted its stages (a kill of
  Compose's whole unit kills it with the adapter), or a start cut after the
  boot owner started its stage helpers (a kill of the adapter alone), leaves
  no unmount receipt; there the run's leaf, retired by the boot owner after
  it, is the proof: every process of the jail ran in that leaf, the boot
  owner retires it only after it killed every stage helper, and, as an
  extra check, no mount point of the adapter's own mount namespace may be in
  the staging folder. A boot owner killed before it retired the leaf (a
  kill of the whole unit at once, or of the adapter and the boot owner, or a
  stop timeout) proves nothing. The adapter never kills a boot owner when it
  lets go of it (its own exit included): the boot owner sees its lifeline
  end, stops the run and retires the leaf. Compose's SIGKILL after its stop
  timeout (`stop_timeout`, 10 s by default) can still come first. When the
  end is not proved, the start of that key is S501 "state key already has a
  write generation", with why and what to do: restart the adapter that
  holds it, start again when a process of the run has ended, or, when the
  end cannot be proved (a claim of an earlier release, an adapter in another
  pid namespace, as after a container restart, or another machine that
  shares the folder), delete that claim file and the staging folder once no
  process of the run is left.
- **A killed build.** A build records its writes in
  `~/.iii/sandbox/workers/.active-build-writer-<generation>`. Its
  adapter (machine, boot, pid namespace, pid and start time) is recorded
  beside it, in `.active-build-owner-<generation>`, before the record
  appears. Both are written whole, then linked at their names (where
  there are no unnamed files, as on macOS, or `/proc` is missing, they are
  made, then written). The process the build spawns (its build VM or jail) is
  recorded in `.active-build-child-<generation>`: an empty record before the
  spawn, its identity after it, removed at its reap. The records normally
  end with the build. When the adapter dies during the build (`kill -9` of
  the adapter or of Compose, as in a worker's first sealed build), they
  stay, and a sealed start of that key is refused until they are released.
  A sealed start on that state folder releases them when the adapter and
  the build process are gone (the image writer is a thread of the adapter),
  or the machine booted again since. A record of a live adapter or build
  process is never released. Else the start is S501 "state key already has
  a write generation", with the record and what to do: start again when the
  build in that adapter process, or that build process, has ended, or
  restart that adapter; or, when the end cannot be proved, delete the
  writer's record once no build of the worker runs (a later sealed start
  removes the records beside it). The end cannot be proved for a record
  with no adapter recorded (one of an earlier release), an adapter in another
  pid namespace or on another machine, or a
  build process whose identity was not recorded (its adapter was killed
  around the spawn). A sealed start with writes next to a record of another
  key with no proved footprint is refused with "unproved writer footprint",
  the record and the same remedy.

The network layer restricts destinations and records refusals only for a
sealed run; it does not change ordinary worker starts or ephemeral
Allow/Observe traffic.

The sealed path takes host folders and exact host files, mixed, with no
fixed count, in a VM or, on Linux, a jail. With `worker.seal`,
`adapter::info.seal_limits` says so: `{"files":null,"folders":null,"mixed":true,"writable_folders":true}`
(`null` = no fixed cap). Each grant is read-only or read-write; read-write
needs project authority (a scoped caller gets S505, `ScopeRefused`). A run
the host cannot serve (too few descriptors) is a typed refusal before any
process starts.

- **Folders.** A folder is any existing directory inside the project root
  (`III_SANDBOX_PROJECT_ROOT`, else the one host root; see
  [Worker VMs](#worker-vms)), the whole tree. One folder proxy per run
  (`__folder-proxy`) serves every folder over one private stream and keeps
  nothing in memory: each operation opens the real path again beneath the
  pinned root, with no symlinks, mount crossings or magic links. Symlinks,
  special files, inner mounts and any `.iii` entry are hidden. Every object
  shows the worker as its owner (uid and gid 65534 in a VM, 0 in a jail),
  never the host's owner, so the owner mode bits apply; a chown to another
  id is EPERM, and the host owner never changes. A read-only folder shows
  the host modes, and every write in it is EROFS. The worker
  cannot create links, device files, FIFOs or `.iii` names. A new file
  never gets set-user-ID or set-group-ID bits; a new folder keeps only the
  set-group-ID bit it inherits from a set-group-ID parent. Objects show the
  host's set-ID bits. A chmod of a file that sets set-user-ID, or
  set-group-ID with group execute, is EPERM; clearing works. A chmod of a
  folder that adds a set-ID bit is EPERM. In the jail the guest filter also
  refuses every chmod whose mode has a set-ID bit: `chmod 02644` on a file
  works in the VM and is EPERM in the jail, and a folder chmod that keeps a
  bit is EPERM there too. A writable folder
  grant lets the worker change the mode and times of every object in it,
  its root included, within these set-ID rules; owner changes are refused.
  A file with more than one hard link reads, but an open for write or an
  attribute change of it is EPERM. Writes are
  write-through: a `write()` returns after the host file has the bytes, and
  `fsync` reaches the host's `fsync`. Data the worker has not written back
  (for example dirty pages of a shared mapping) when a run stops is lost.
  A file the worker unlinks or renames over stays usable through the
  descriptors it holds, when it has no other link.
- **A database in a writable folder.** Do not grant a folder read-write when
  a host program opens an SQLite database in it. The worker can write a
  journal beside the database that names any file of the host user, and SQLite
  on the host (before 3.54) deletes that file at its next read of the
  database, also after the worker ended. Nothing in the folder grant stops
  this, and there is no host lock. Grant the database and its `-journal` as
  exact files: there the adapter refuses such a journal.
- **Folder admission.** A writable folder must not be, or hold, another
  folder or an exact file of the run (a read-only folder may hold others),
  and must not hold iii state outside a `.iii` folder. Some file systems are
  refused; see Known limits.
- **Packages.** A sealed worker from the registry (a Compose package,
  `<project>/.iii/workers/<c>`) takes folders and exact files like any other
  source. No grant may be, hold by another name, or show `.iii/workers` or a
  package folder in it: each grant reserves them by identity.
- **Between live runs and builds.** The first one wins. A run is refused when
  a writable exact file of it is in a live run's writable folder, or a
  writable folder of it holds a live run's writable exact file, or is in, at
  or above a live build's writable directory or another VM's recorded build
  directory. A build is refused when it writes in, at or above a live run's
  writable folder, and so is a `worker::start` whose `build_dir` is in, at
  or above one. A run's own build may write in its own writable folders.
  Records of earlier sessions (another project token, or another project
  that shares `~/.iii`) count too: they reserve their directory against the
  run's exact files. Only a record that cannot be read is S216. A recorded
  directory that no longer exists refuses a run only when a writable grant of
  the run is at or above its path (S505; the message names the VM and the
  directory as `<host root>/...` or `~/...`), and never refuses the VM that
  recorded it.
  The error is S501
  "a writable grant overlaps a live sealed run's writable grant"; it names
  no path of the other run. The host log has the VM id of the live run or
  build. Only a containment proved by identity chains
  refuses: a footprint that cannot be proved is no overlap, and no folder
  run adds a proof (audit or file system list) to a build. Writable folders
  of two runs may overlap, and a read-only exact file may be in another
  run's writable folder. Compose build state under `.iii` is never visible
  to a writable folder grant and does not count as an overlap: a path in a
  folder through a `.iii` name (any case, also with trailing dots or
  spaces) is no overlap. A writable exact file, or a build next to a live
  exact-file seal, takes the proof: it is also refused on the device of a
  live writable folder through another mount (a bind view), as the Rev 3.4
  host rule does. The ledger holds each live writable folder by the
  identity chain from `/` to it: writable folder grants need Linux 5.8 or
  newer (statx `STATX_MNT_ID`); on macOS the mount is its file system id.
  A writable folder whose chain cannot be read is refused with S501.
- **Exact files.** One host-side mediator serves them, with the same
  semantics on both boundaries. In the jail, the guest filter answers EPERM
  first to every system call not on its list, among them `fallocate` and
  the vector positional calls (`preadv`, `pwritev`, `preadv2`, `pwritev2`).
  A read-write file allows positional reads and writes, `truncate` and
  `ftruncate`: no mode or time change, or shared writable `mmap`. A read-only
  file refuses each change: EROFS in a VM; in a jail a `truncate` by path gives
  EACCES. An open with `O_TRUNC`,
  `O_APPEND`, `O_SYNC`, `O_DSYNC` or `O_DIRECT` is refused; `O_NOFOLLOW` and
  `O_NONBLOCK` have no effect on a regular file and are accepted. The
  `fallocate` system call is refused (EOPNOTSUPP in the VM, EPERM
  in the jail). After EOPNOTSUPP, glibc's `posix_fallocate` falls back to
  positional writes, which the grant allows, so in the VM it can succeed and
  grow the file. `fsync` and `fdatasync` sync the host file and return its
  error. One mediator serves all exact files of a worker, one request at a
  time: during a sync, its other exact-file calls wait.
- **An SQLite database as an exact file.** To write, a worker needs two
  read-write files that exist before the start: the database and its
  `<database>-journal`, with such paths on the host and in the worker. It must
  set `journal_mode=PERSIST` or `TRUNCATE` on each connection: the default
  (`DELETE`) and `WAL` fail, because they delete or make files. After a crash,
  the first connection must set `locking_mode=EXCLUSIVE` before its first
  read, or the recovery fails. A host program that uses the database between
  two starts deletes the journal. Make an empty one only if it is missing:
  after a crash, the journal that is there has the only copy of the old rows.
  With `journal_mode=MEMORY` or `OFF` no journal is needed, and a crash can
  corrupt the database.
- **What the start checks.** It is refused (S501), and the error names the
  file, when a database has a transaction that did not end and the worker
  cannot roll it back: its journal is not granted read-write with it, or the
  transaction was of more than one database. Open the database with SQLite on
  the host first; after a transaction of more than one database, with SQLite
  3.54 or later, because an older version deletes any file that a journal
  names. A database and a journal that belong together on one side only (the
  host, or the worker) are refused too: SQLite finds a journal only by the
  path of its database, so a rollback would miss it. A read-write `-journal`,
  `-wal` or `-shm` file without its read-write database is refused too,
  because SQLite on the host writes from it into the database. This check
  knows a database by SQLite's header, so such a file of an encrypted database
  is accepted alone.
- **What a worker can write in a journal.** A journal can name a
  super-journal, and SQLite on the host deletes the file of that name when it
  plays the journal: any file of the host user. So in a read-write exact file
  with a name that ends in `-journal`, a write or a truncate fails (EIO) when
  the file would then hold a record of such a name, at any place, also one
  that is not complete, or when a full disk or a kill of the adapter could cut
  the write so that such a record is there. SQLite in the worker needs one only
  for a transaction over two attached databases, which fails here. Limits:
  - A row that itself holds a record can be written, but then each change of
    its page fails (EIO). A row that holds only the first 8 bytes of a journal
    is a normal row, unless a small number stands just before them.
  - A power cut, or a kill of a host program, can leave a part of one write
    beside old bytes. The adapter does not search the whole file for such a
    mix.
  - Do not set a `journal_size_limit` that is not a multiple of 512 in a host
    program that uses the database.
  - SQLite 3.54 and later on the host delete only a file that has the name
    pattern of a super-journal. Use such a version when you can.
- **The host lock of a database.** File locks do not cross between the guest
  and the host. So the adapter holds SQLite's own lock on the host file for
  the life of the grant. Read-write: every other SQLite program gets "database
  is locked", for reads too. **Read-only: a worker that only reads also stops
  the host.** The other programs can read, but each commit gets "database is
  locked" until the worker ends, except in a WAL database. Without this lock,
  the worker reads wrong rows with no error while a host program writes. A
  database in use refuses the start (S501): for a read-write grant, any open
  transaction or WAL connection; for a read-only one, a commit or a live
  read-write grant. A file is a database when it starts with SQLite's header,
  or when its `-journal` is granted read-write with it. So an encrypted
  database, which has no such header, is locked only with its journal, and
  never by a read-only grant. No other file is locked. A program that ignores
  file locks is not stopped.
- **A writable exact file keeps its name during the start.** The adapter opens
  the file early in the start and never opens it again by name. When the host
  deletes the file, or replaces it by a rename, before the locks are taken,
  the start is refused (S501) and the error names the file. A host SQLite does
  this to the `-journal` at each commit. After the locks, a rename or a delete
  is not seen: the worker keeps the file that it has.
- **Reads of a live database.** With a read-only grant they can still be
  wrong, with no error, when the database is not locked (it is encrypted) or
  is in WAL mode: it then opens only with `immutable=1`, and the worker can
  read a part of a checkpoint, and no row that is still in the `-wal` file.

The current sealed network supports unicast IPv4 peers. At setup the host's
resolver pins one address per declared name:

| The host's resolver says | The start | The name in the run |
|---|---|---|
| a unicast IPv4 address | goes on | pinned to the first IPv4 address |
| no such name, or no address, and a name server of the host says so too | goes on; one warning in the worker's console log names the host | closed: NXDOMAIN at once, for the life of the run |
| a temporary or other failure, or no answer in 10 s for all the names | refused (S300); the error names the host and the reason | - |
| a loopback address, an address that is not unicast, or only IPv6 | refused (S300); the error names the host and the reason | - |

The next start looks up every name again. Limits of the lookup:

- The name server must say it for the name in each search domain of the host
  too. A failure there refuses the start.
- A `.local` name (mDNS) is not in DNS: no name server is asked for it.
- A resolver can report a missing name of one label (`db`) as a temporary
  failure, as systemd-resolved does. Such a name refuses the start.
- On macOS only the global DNS servers are asked the second time. When the
  server of a scoped resolver (a VPN) is down and a global one does not know
  the name, the name is closed.

Guest DNS is answered locally. An unknown name gets NXDOMAIN; a DNS lookup alone
is not a refused TCP or UDP connection. The bounded refusal journal belongs to
one network instance and is not persistent engine breach state.

## Configuration

The adapter reads its configuration entry once at startup with
`configuration::get` (`III_CONFIG_NAME`, else `sandbox-libkrun`). A change
applies when the adapter restarts. A config that does not parse, or a failed
read, stops the adapter with exit code 2 instead of falling back to defaults.

```yaml
auto_install: true              # pull a missing image on first create
image_allowlist: [python, node] # bootable images; empty denies every create
default_idle_timeout_secs: 300  # idle sandboxes are reaped after this
max_concurrent_sandboxes: 32
max_concurrent_exec_per_sandbox: 4  # 0 means 1, not unlimited
max_exec_timeout_ms: 300000     # ceiling on any exec's timeout_ms
default_cpus: 1
default_memory_mb: 512
per_image_caps:                 # optional per-image ceilings
  python: { max_cpus: 4, max_memory_mb: 2048 }
custom_images:                  # extra images: name -> OCI ref
  my-app: ghcr.io/acme/my-app:1.2.3   # must also be in image_allowlist
```

A `custom_images` key may not reuse a preset name (`python`, `node`), and the
old wrapped shape (`sandbox: {...}`) is rejected.

An image pull gives each registry connection 15 s to connect (DNS, TCP and
TLS) and each request 30 s of silence: from its send to the response head,
then between two body chunks. A blob that keeps sending bytes has no time
limit. The pull makes 3 attempts in all, 1 s and 3 s apart; a retry uses new
connections. Each attempt first asks for its pull token, and a token server
that does not answer then fails the attempt. When the client asks for a
token again later in the attempt (it expired, or the registry gives none),
it sends the `/v2/` probe and then the token request, each with its own 30 s
read limit, and on a timeout the request goes on without a token. When the
last attempt times out, the error says `registry <host> did not answer:
connect timeout after 15s` (or `read timeout after 30s`). When a TCP connect
is slow, the client also tries the host's other address family after 300 ms
(Happy Eyeballs, RFC 6555). A connection
that opens and then stalls stays on its family: the next attempt resolves
the host again and can use the same one.

VM tuning stays in four environment variables the adapter passes to each
worker VM (sandboxes ignore them):

| Variable | Effect |
|---|---|
| `III_VM_HYPERTHREADING=1` | Enable SMT (hyperthreading) in the guest |
| `III_VM_NESTED_VIRT=1` | Enable nested virtualization |
| `III_VM_VIRTIOFS_SHM_SIZE_MIB=<n>` | virtiofs shared-memory window; `0` skips it |
| `III_VM_NOFILE_LIMIT=<n>` | Guest open-file limit; `0` leaves it to the guest init |

## Host prerequisites

- **macOS, Apple Silicon only.** The guest kernel is linked into the adapter
  (msb_krun `static-krunfw`, built with `embed-libkrunfw`), so every VM,
  sealed or not, boots that kernel and the adapter loads no dylib of its own.
  The released binary is ad-hoc signed with the hardened runtime
  (`codesign --options runtime`) and one entitlement,
  `com.apple.security.hypervisor` (`entitlements.plist`); with no
  `disable-library-validation`, macOS ignores `DYLD_INSERT_LIBRARIES` and the
  other `DYLD_*` variables for it. A dev build that is not signed so (an
  unsigned or linker-signed one) signs itself in place the same way on its
  first VM start. A macOS build without `embed-libkrunfw` boots no VM. `vm`
  needs Hypervisor.framework: `sysctl kern.hv_support` is 1.
- **Linux, glibc.** The Compose user needs read/write access to `/dev/kvm`
  for VMs. A jail needs no KVM (see [Boundaries](#boundaries)).
- Any other host gets a clear `UnsupportedPlatform` error from Compose when a
  project needs the adapter.
- **Sealed workers (Linux) need a delegated cgroup v2 parent** with the
  `cpu`, `memory` and `pids` controllers enabled: the parent of the
  adapter's own cgroup, writable by the adapter's user. Each sealed run gets
  a leaf there with its CPU, memory and pids limits. The adapter never
  enables a controller or moves itself. Without it, `adapter::info` does not
  advertise `worker.seal` and says why in `seal_unavailable`. From a login
  shell under systemd (the user manager delegates `cpu memory pids`; check
  `cat /sys/fs/cgroup/user.slice/user-$(id -u).slice/user@$(id -u).service/cgroup.subtree_control`):

  ```sh
  systemd-run --user --scope -p Delegate=yes -- sh -c '
    cg=/sys/fs/cgroup$(sed -n "s/^0:://p" /proc/self/cgroup)
    mkdir "$cg/adapter" && echo 0 > "$cg/adapter/cgroup.procs"
    echo "+cpu +memory +pids" > "$cg/cgroup.subtree_control"
    exec iii compose --up'
  ```

  The scope is delegated to the user; the shell moves itself into the leaf
  `adapter` (a cgroup with controllers enabled for its children holds no
  process), enables the three controllers on the scope, and starts Compose
  there. A system service does the same with `Delegate=cpu memory pids`.
- **Sealed workers (macOS)** need no cgroup and no root step. Their grants
  must be on a local APFS volume (see [A sealed VM on macOS](#a-sealed-vm-on-macos)).

## Boundaries

A sandbox runs in a boundary. `adapter::info` lists the boundaries that this
host can make now, the default first; `sandbox::create` takes an optional
`boundary`, and its reply and `sandbox::list` name the one each sandbox got.
A boundary the host cannot make is S305 (`BoundaryUnavailable`).

| Boundary | Host | What it is |
|---|---|---|
| `vm` | Linux with read-write `/dev/kvm`, macOS on Apple Silicon when `kern.hv_support` is 1 | A libkrun microVM with its own kernel (the default when the host offers it) |
| `jail` | Linux | A process tree in new user, mount, network, PID, IPC and UTS namespaces on the host kernel |

A jail serves `exec`, `fs::read`, `fs::write`, `network::set`,
`network::events` and `stop` as a VM does, through the same guest dispatcher
(`iii-init`, PID 1 of the jail) and the same network stack: the jail's only
interface is a TAP device that the adapter's smoltcp stack reads, so the
network policy and its events are the VM's. Its root is an overlay on the
image's rootfs cache; `/tmp`, `/run` and `/dev/shm` are fresh tmpfs of
`memory_mb` each. A sealed run in a jail writes only where a sealed VM does
(see **Writable paths**). One uid is mapped (root in the jail, the adapter's user on
the host), and PID 1 drops every capability and sets `no_new_privs` before the
first command. `worker::*` runs in VMs, except a sealed start in a jail (see
"Contract 1.8 and sealed workers") and `worker::build` on a Linux host with no
KVM (see "Builds in a jail").

On Ubuntu 24.04 and later, AppArmor stops unprivileged user namespaces, so a
jail, and a sealed worker in either boundary, need the signed door installed
once as root:

```bash
sudo <adapter folder>/iii-door install
```

This copies `iii-door` to `/usr/local/libexec/iii/iii-door`, owned by root,
writes its trust file and loads one AppArmor profile, `iii-door`, that allows
user namespaces for that file only. It also removes the v1 root step
(`iii-jail` and `iii-sealed-vmm` in that folder, and their profiles). The
door runs only a payload that a trusted key signed for its role: role `jail`
runs `iii-jail` (modes `__managed-v1`, `run`, `build` and `probe`), role `vmm`
runs this adapter. The adapter starts every jail mode as `iii-door v1 jail
<payload> <signature> -- <mode> …`, with a sealed memfd of the launcher
embedded in this build; it never runs a launcher by path on such a host, and
refuses `III_JAIL_LAUNCHER` there. An adapter upgrade signed with the same
key needs no new root step.

The adapter writes `iii-door` and `iii-jail` beside itself the first time it
checks for a jail. On such a host, a start that the door cannot run stops
before it runs anything: `adapter::info` offers no `jail` and gives the door's
reason (for example `root step needed: sudo <adapter folder>/iii-door
install`), a sealed start answers S300 with "this host restricts unprivileged
user namespaces: " and the same reason on both boundaries, and a jail never
reports it as a failed VM boot. Compose records it in the worker's
`last_error` under `FX_SEAL_START_REFUSED`, with the S300 payload, and never
retries the worker unsealed. `sudo <adapter folder>/iii-door uninstall`
removes the door, its trust file and its profile. `iii-jail` has no install
step since v2. Ubuntu 22.04, Debian and most other distributions need no root
step.

The door can refuse only at exec, for a state the adapter's own check did not
see (for example `traced`). The boot owner reads the door's token from the
door's own stderr pipe, never from the workload's log, and answers the same
S300 with the door's reason. When the check fails in the adapter itself (it
cannot make its memfds or spawn the check, the check times out or ends on a
signal, or the adapter's file was replaced), the S300 text is "boot failed:
the adapter could not use the signed door: " and a reason that ends with
"restart the adapter": the root step does not help there. A reason line, with its `vm: `
or `jail: ` prefix, is at most 200 characters; a long adapter folder becomes
`<adapter folder>`, so no command is cut. The S300 message is "boot failed: ",
the text before the reason, and the whole reason; Compose does not cut it.

Where `kernel.apparmor_restrict_unprivileged_unconfined` is 0, any local
program can take the `iii-door` label with `aa-exec`. The adapter logs this
once, as a warning (`signed door host note`) at the first `adapter::info`;
`adapter::info` has no field for it.

### Jail limits

A jail is a weaker boundary than a VM. These limits apply to 0.5.4:

- **No memory or CPU limit.** There is no cgroup: `memory_mb` caps the size
  of `/tmp`, `/run` and `/dev/shm` only, not the memory of the processes, and
  `cpus` is not enforced. A jail build has these limits (see "Builds in a
  jail").
- **Shared host kernel.** A kernel bug that an unprivileged user namespace
  can reach reaches the host.
- **Nested user namespaces.** On a host with no root step, a command in a
  jail can make a new user namespace, which opens more of the kernel to it.
  Under the door (the process label is `iii-door`, or the host restricts
  user namespaces), `iii-jail run` adds a second seccomp filter that refuses
  them: `unshare` and `clone` with a `CLONE_NEW*` flag give EPERM, `setns`
  gives EPERM, `clone3` gives ENOSYS, and any syscall of another architecture
  (for example `int 0x80` on x86-64) kills the process. A jail build's filter and a sealed jail's filter refuse
  new namespaces on every host.
- **One small filter.** On a host with no root step, the plain jail
  (`iii-jail run`) has one small seccomp filter: an ioctl that injects
  terminal input (TIOCSTI) or controls the console (TIOCLINUX) gives EPERM on
  the native, 32-bit and x32 ABIs; every other syscall is allowed. Its PID 1
  starts a new session, so the adapter's terminal is never the jail's
  controlling tty.
- **Any local user can run the door.** The profile grants user namespaces to
  the door, not to the adapter's user, and the door runs only signed payloads
  in their allowed modes. A user who starts the door can attach to it before
  its exec (ptrace, or a seccomp user-notification supervisor) and so get
  user namespaces: no unprivileged door can close this, and Ubuntu's own
  `userns` profiles share it. The payload is not dumpable from its first
  statement. `iii-jail` makes it dumpable for one short step only, around
  `unshare` and the writes of its own `uid_map`, `setgroups` and `gid_map`
  (the kernel refuses those files to a task that is not dumpable); with Yama
  `ptrace_scope` 1, as on Ubuntu, only an ancestor can attach in that step,
  which is the same case. The door gives no protection against other
  programs of the same user (they can read a process's `/proc` entries, and
  two of them can share a user namespace with `setns`); it protects against
  the workload.
- **The adapter writes to its own folder.** It writes `iii-door` and
  `iii-jail` beside its binary, and the root step runs `iii-door` from there.
  If the adapter cannot write there, `adapter::info` offers no `jail` on a
  host that needs no door (through the door the adapter runs its memfd).
- **The first check can block.** The first `adapter::info` or `sandbox::create`
  that checks for a jail runs `iii-jail probe` (through the door when the host
  needs it), which can take up to 10 s. A probe that works is kept until the
  adapter stops (through the door: for 60 s, so a removed door or a changed
  trust file shows); a probe that fails is run again after 10 s.
- **Small differences from a VM.** A process can see that it runs as uid 0
  in a namespace, and a `ping` socket is refused (EACCES) where a VM allows
  it.

### A sealed VM on a host that restricts user namespaces

On such a host the boot owner runs the VMM through the signed door, role
`vmm`: it gives the door the daemon's sealed memfd of this adapter and its
signature, and the door runs it in place (same PID), only as `__sealed-vmm`
with an empty environment, and only when a key that the door trusts signed it
for role `vmm` (or root pinned this build). `__sealed-vmm` makes its own
namespaces under the door's label. It is not dumpable from the first statement
of `main`, except for a short window around `unshare` and the writes of its id
maps (the kernel refuses those files to a task that is not dumpable). No copy
of the adapter is installed. The door runs a payload of at most 256 MiB; a
debug build with its debug info is about 460 MiB, so the dev profile in
`Cargo.toml` strips the adapter's debug info. An adapter over the limit gets
S300 with its size, the limit and the remedy (in a dev build `strip
--strip-debug` or `--release`; in a release, reinstall the adapter). When the door cannot run the VMM but a jail can
start, a sealed start selects the jail, as on a host with no KVM:
`adapter::info` offers `worker.seal`, has no `vm:` line in
`seal_unavailable`, and gives the door's reason in `seal_vm_unavailable`
(see [Contract 1.8 and sealed workers](#contract-18-and-sealed-workers)).
Limits that stay: a process of the same
user that starts the door itself can trace the VMM before that first statement
and in that window, or control it with a seccomp user-notification supervisor
that it installed before the exec. See `src/cli/sealed_vm/PLATFORM.md`.

The door refuses an adapter that runs under a seccomp filter (S300 `the
adapter runs under a seccomp filter (systemd SystemCallFilter= or a
container): the door refuses`): under a filter, the results of its checks
are not reliable. In a systemd unit that runs Compose or the adapter on such
a host, leave out the directives that install a filter. In systemd 255
(Ubuntu 24.04) these are `SystemCallFilter=`, `SystemCallArchitectures=`,
`SystemCallLog=`, `RestrictAddressFamilies=`, `RestrictNamespaces=`,
`RestrictRealtime=`, `RestrictSUIDSGID=` (`DynamicUser=` sets it),
`LockPersonality=`, `PrivateDevices=`, `ProtectClock=`, `ProtectHostname=`,
`ProtectKernelLogs=`, `ProtectKernelModules=`, `ProtectKernelTunables=` (a
filter on x86_64) and `MemoryDenyWriteExecute=` (a filter on a kernel older
than 6.3). For the effect of `ProtectKernelModules=` without a filter, use
`CapabilityBoundingSet=~CAP_SYS_MODULE` and
`InaccessiblePaths=-/usr/lib/modules`. A container runtime's default seccomp
profile (Docker, Podman) is also a filter.

### A sealed VM on macOS

On a Mac with Apple Silicon a sealed start runs in a VM on
Hypervisor.framework; there is no jail. The guest is the Linux one: the same
kernel, `iii-init`, read-only root, uid 65534, gate, grants, output port and
network stream to the boot owner, whose policy, journal and DNS are the
Linux code. `adapter::info` offers `worker.seal` with `boundaries: ["vm"]`
and the same `seal_limits` as on Linux (writable folders and writable exact
files included) when `kern.hv_support` is 1, the adapter's signature has the
hypervisor entitlement, and the build has its embedded init and kernel; else
`seal_unavailable` gives `vm: <check>` (the first failed check) and
`jail: needs Linux`. A state folder or Seatbelt profile that fails shows at
the start, not in `adapter::info`. A dev build that signs itself at its first
VM start offers `worker.seal` after the adapter restarts: a running process
keeps the signature it started with.

The host side differs:

- **The VMM.** The boot owner starts `__sealed-vmm` with `posix_spawn`
  (`POSIX_SPAWN_CLOEXEC_DEFAULT`, the kept descriptors only, an empty
  environment), and compares the child's code-signing hash with its own
  before it sends any grant; a mismatch kills it. In `main` the VMM sets
  `PT_DENY_ATTACH` first, moves stderr to `/dev/null`, refuses root and
  set-ID, watches its parent (kqueue), sets `RLIMIT_CORE 0` and
  `RLIMIT_NOFILE` (2048 plus the workspace snapshot's files), checks its descriptors and threads, opens every input
  from held descriptors, builds the VM, and then enters a Seatbelt profile
  that denies everything (`vmm.sb`: deny default, and deny `process-info*`
  and `process-info-codesignature`, which deny default leaves open). No file
  path, no network, no fork or exec, no view of other processes.
- **Resources.** The guest RAM and vCPUs are the caps. The memory cap is
  not a hard limit: a watchdog in the boot owner samples the VMM's memory
  footprint every 0.5 s and ends the run (`MemoryOver`, with the reason in
  the run log) after it passes `resources.memory` plus 256 MiB for the VMM;
  there is no swap limit. A `resources.cpus` that is not a whole number is
  rounded up to whole vCPUs, with a warning (macOS has no CPU quota).
- **Files.** Each grant must be on a local APFS volume, case-sensitive or not:
  any other type is S305 "a sealed grant needs a local APFS volume" (a folder
  grant names the type). `.iii` is hidden by name and by identity, so `.III` on a
  case-insensitive volume is hidden too, and a create or rename to a name that
  folds to `.iii` is EACCES. A grant that macOS protects (TCC) and the app that
  runs Compose cannot read is S305 after at most 2 s (the adapter never waits
  for a privacy prompt longer): "the grant is in a folder that macOS protects
  (TCC): give Full Disk Access to <app>, or move the folder" (an exact file
  names "the app that starts iii").
  An ACL entry that lets another user write a grant, a folder above a
  writable grant or an exact file, or a state folder is refused.
- **Reclaim.** The machine is its `IOPlatformUUID`, the boot
  `kern.bootsessionuuid`, a process its pid and start time. With no cgroup,
  the drain proof is that the VMM, the boot owner and the folder proxy
  recorded for the run are gone (the VMM cannot fork).
- **The kernel.** Every VM on macOS, sealed or not, uses the kernel linked
  into the adapter: `III_LIBKRUNFW_PATH`, `~/.iii/lib` and the system and
  Homebrew folders are not read.
- **The workspace.** The guest's workspace is a snapshot that the adapter
  reads when the VM starts: one open descriptor per non-empty file, released
  when the VM ends.

What holds less strongly than on Linux is in [Known limits](#known-limits).
See `src/cli/sealed_vm/PLATFORM.md`.

## Worker VMs

Compose runs VM workers through `sandbox-libkrun::worker::*`. Because those
requests name host directories (`host_path`) and carry the guest's
environment, two guards apply:

- **Token.** Compose generates a per-project token and passes it to the
  adapter as `III_SANDBOX_WORKER_TOKEN`. Every `worker::*` request carries it
  in `auth`; a mismatch gets S505.
- **Host roots.** `host_path` is accepted only under the project's Compose
  directory and the Compose package cache. Anything else gets S501 naming the
  two roots. A source whose canonical `host_path` is at or under Compose's
  state is S501 too, for every token and every source kind: a part named
  `.iii` in any case, or a folder that is a host root's `.iii`, its
  `compose/` or a namespace folder in that, by device and inode. The one
  exception is a package directory Compose writes,
  `<host root>/.iii/workers/<container>` with a container name that is not
  hidden, also through a `.iii` that is a symlink, wherever it points (its
  `.iii` is matched by identity). Nothing above it passes
  (`.iii/workers`, `.iii`, `.iii/compose`), and nothing below it. Nor does a
  folder of the default package cache, `~/.iii/compose/packages`: Compose
  copies a package into `.iii/workers/<container>` and sends that.
- **Project root.** `III_SANDBOX_PROJECT_ROOT` names the one host root that
  sealed mounts (folders and exact files) may be under: Compose sets it to
  its Compose directory. It must be the same folder, by device and inode, as
  one of `III_SANDBOX_HOST_ROOTS`; else every sealed start gets S501
  `III_SANDBOX_PROJECT_ROOT is not a host root`. The source of a sealed start
  may be in any host root. With it set, a host root that does not exist, or
  that has a `.iii` part (the package cache in `~/.iii`), is skipped; a host
  root under the project root (a VM worker's folder) is part of the project
  root, and its own `.iii` state stays reserved; the other roots must not
  nest, and any other failure to open a root is S501. When it
  is not set, a sealed start with mounts needs exactly one host root (S501
  `sealed mount is not a child of the trusted project root` otherwise).

Compose also sets `III_DISABLE_TRACE_PAYLOADS=1` on the adapter, and every
`worker::*` function is registered `observable: false`, so at the engine's default
log level the token and guest env reach neither its trace store nor an observer.
At `debug` that holds only on an engine that keeps the payload out of its debug
log: an older one logs each request with its `auth`, which reaches the trace store
and any observer of `observability::on-log`.

The project token stays out of the guest, except in the cases under Known limits.
It lives in Compose's state (`.iii`), which the copy into `/workspace` and source
sync skip in any case, and the source share answers ENOENT for that name at any depth
and in any case, including to guest root mounting the share again after the copy.
No source and no mount has its root there (see Host roots and `mounts`). Under
another name, the state is refused or hidden by identity: a `.iii` that is a
symlink to `<project>/real`, or a `compose/` that is a symlink out of `.iii`. A
source or mount whose folder holds such a state folder is S501 or S001. The
source share and every read-only mount also hide, by device and inode, each host
root's `.iii` (resolved), its `compose/` and each namespace folder in it, as the
VM boots (`__vm-boot --compose-state`): in lookups and both listings, and an
open of one by inode number is ENOENT. A plain listing looks up each folder it
shows, so a mount point is matched too (a bind mount of `.iii` at
`<project>/alias`), where the listed inode is that of the folder under it. Their
other folders are served as before.

`iii sandbox run` presents a token scoped to its VM instead of the project token
(HMAC-SHA256 keyed by the project token over `iii-sandbox/worker-scope/v1\0`
followed by the VM's `state_key`, in lowercase hex), which gets S505 on any other VM,
on a build directory another VM recorded, and with a writable mount (see Builds). A VM started with a scoped token also has a lease: when its last
log follower is gone and no client reattaches within 45 s, the adapter stops it
(SIGTERM, then SIGKILL after 10 s). VMs started with the project token have no
lease, because Compose supervises them itself.

### Builds

From 0.4.0 (sandbox contract 1.3) the adapter builds a VM's image and boots it,
so a run never installs anything. It advertises `worker.build` in
`adapter::info` only in the overlay rootfs mode; the legacy mode
(`III_ROOTFS_MODE=legacy`, or a build without an embedded iii-init) cannot boot
a build and keeps quiet about it. From 0.5.0 (sandbox contract 1.4) it also
advertises `worker.binary` and `worker.prune` in the overlay mode only.

- **`worker::build`** boots a build VM on the cached base image (pulling it when
  missing) with a fresh upper, copies the worker's code into `/workspace` (a
  bundle's whole package; a `path://` worker's code without the dependency dirs
  and `.iii`, where Compose keeps its package copies and builds), and runs
  `scripts.setup` and
  `scripts.install` there with the request's `env` only. When the script exits
  0, iii-init writes the merged root, without `/proc`, `/sys`, `/dev`, `/run`,
  `/tmp`, `/opt/iii` and `/mnt/host-src`, and the host turns it into
  `<output_dir>/image.erofs` and `image.id`. Both are written and flushed as
  temporary files; then the previous `image.id` is removed, the image renamed
  into place and the new `image.id` last, with the directory flushed between
  the steps. A crash, a failed flush or a failed rename between the two
  renames leaves an image without an id, which a start refuses with S508 until
  the next build (0.4.x renamed the new image beside the previous id, which a
  start accepted). On a filesystem that cannot flush a directory (a warning
  says so) this holds only if it persists directory updates in order: else a
  crash can leave the previous id beside the new image. This assumes one
  writer per `output_dir` at a time (see
  Known limits). The build streams its output into `logs` and writes a
  one-byte binary frame there at least every 5 s; when the channel closes or a
  write fails, it stops the build VM, deletes the temporary image, keeps the
  previous pair and frees the key. One build per `state_key` runs at a time
  (S509), and a failed step answers S507 with the output's last lines.
  `worker::destroy` of a VM whose build runs answers S509 too: cancel the build
  (close its `logs`) first.
- **`worker::start` with `build`** checks that `build_dir/image.id` names
  `build_id` (S508 otherwise, or when it is missing) and boots `image.erofs` as
  the overlay's lower, without setup or install. A `path://` worker's code
  still syncs in live; a bundle's is in the image.
- **A scoped token's build directory.** From 0.5.0 a VM's build directory is
  the last `output_dir` or `build_dir` its scoped token presented, recorded in
  `~/.iii/sandbox/workers/<vm_id>/build-dir` with a MAC of the project token.
  On a directory another VM of the same project token recorded, a scoped token
  gets S505 before anything is written there and before `image.id` is read,
  and before anything is created there but a second spelling of a recorded
  directory that did not exist yet, which the build creates, empty, and then
  refuses: the token Compose hands one container can neither replace nor boot
  an image in a directory another container's VM recorded. The message names
  that VM's record and the way out: destroy that VM, or delete that file.
  Another directory moves the VM there and releases the one it leaves, as the
  VM's own `worker::destroy` does. Two paths are one directory when they are
  equal or, both existing, share device and inode (a bind mount, another case
  on a case-insensitive volume). A record another project token wrote counts
  for nothing. Claims hold an flock on `~/.iii/sandbox/workers` itself, so two
  adapter processes never give one directory to two VMs where the filesystem
  can lock a directory; elsewhere (NFS) a warning says so, and claims are
  serialized within one adapter process only. The check reads no directory
  name; the project token is not checked. A build creates its `output_dir`
  under the claim, one component at a time through no symlink: a link put in
  its path since the check is S501, and nothing is created outside the roots.
- **Data disk.** A VM that boots builds keeps its writes on
  `~/.iii/sandbox/workers/<vm_id>/upper.ext4`, beside the guest's share
  `root/`: they outlive restarts and rebuilds, and only `worker::destroy` with `prune`
  removes them. The overlay is mounted without `index`, `metacopy`,
  `redirect_dir` and `xino`, which lets a rebuild swap the lower under it.
- **Earlier disks.** The first start of a build writes the seal
  `<vm_id>/build-mode`. Without it, a 0.3 overlay disk (`root/upper.ext4`)
  moves to `upper.ext4.pre-build`, and a legacy rootfs clone (`root/`) to
  `root.pre-build/` with a fresh `root/`; the VM's log names the kept path.
  `worker::destroy` with `prune` removes them with the rest.
- **`worker::destroy` and `prune`.** From 0.5.0 (sandbox contract 1.4) a
  destroy without `prune` removes the VM's runtime state (its `root/` share,
  console log, instance and state-key records, build scratch) and its build-dir
  record, which frees its build directory. It keeps the data disk and the
  pre-build copies, and keeps or writes the seal; a VM with no data goes whole,
  seal included. Every such destroy first moves the disk of a start without
  `build` (`root/upper.ext4`, a 0.26 disk among them) or a legacy rootfs clone
  (`root/`) to the next free pre-build name, so it never deletes what a guest
  wrote, but for a legacy `root/` with neither `bin` nor `usr` (see Known
  limits). A later start with `build` of the same `state_key` boots on the kept
  data disk; a start without `build` begins with a new disk, and what the
  previous one held stays under the pre-build names. The reply lists in `kept`
  the absolute paths it kept; `destroyed` is false when the directory held data
  only. The legacy mode does not advertise `worker.prune` but keeps the data the
  same way: a caller that wants it gone sends `prune: true`, which removes
  everything, as 0.4.x did. The data stays in `~/.iii/sandbox/workers/<vm_id>/`,
  which the log of the destroy names.
- **Binary packages.** From 0.5.0 (sandbox contract 1.4) a `Binary` source names
  the directory where Compose put a binary package's Linux build and its
  `executable`, relative to it: a relative path of plain components naming an
  executable regular file in the package, through no symlink, under no `.iii`
  (in any case, which the build's copy leaves out) and not `init.krun` at the
  package root, the guest init's name, which the build's copy leaves out too;
  S501 otherwise.
  `worker::build` needs a `base_image` for it (S001 without one), copies the
  package whole into `/workspace`, and runs its `scripts.install` when the
  package ships an `iii.worker.yaml`. That manifest passes the bundle gates but
  one: its name is the package's and it declares no `scripts.setup`, and it
  needs no `scripts.start`. The build fails (S507) when the executable is no
  longer an executable regular file in `/workspace` once the scripts ran, so
  the previous image stays. `III_BUNDLE_WORKERS_DISABLED=1` refuses bundle
  sources only: a binary package, which Compose otherwise runs as a host
  process, still builds and starts. A start of the build runs the executable
  from `/workspace`, with no argument and the usual env (`III_URL`,
  `III_WORKER_NAME`). A binary package boots only a build: `worker::prepare`, and
  `worker::start` without `build`, are S501.
- **`mounts`.** From 0.5.3 (sandbox contract 1.6) `worker::build` and
  `worker::start` take `mounts`, host folders the guest sees at `guest_path`
  (Compose sends `<project>/worker-clients` read-only at `/worker-clients`).
  The adapter advertises `worker.mounts` in the overlay mode only; the legacy
  mode refuses a request with mounts (S001). The build VM and every boot of
  the VM mount each folder, after the VM's own shares. S001 for a list that
  breaks the contract's rules (`validate_mounts`), and for a `guest_path` at,
  under or above `/mnt/host-src` or `/opt/iii`, the folders the adapter mounts
  itself, or with a `;`. The guest paths reach the guest on the kernel command
  line: S001 for one with a character other than printable ASCII, or a `"`,
  and for a list that would take more than 11 KiB of it. Each `host_path` is
  made canonical, its symlinks resolved, before the host roots are checked,
  and the VM gets the canonical path: S501 when it is outside the roots,
  missing, not a directory, or has a `:` or bytes that are not UTF-8. S001,
  for every token, when that path is at or under Compose's state, which holds
  the project token: a part named `.iii` in any case, or a folder that is a
  host root's `.iii`, its `compose/` or a namespace folder in that, by device
  and inode (a bind mount of one, or a `.iii` that is a symlink), and when it
  holds such a state folder that no `.iii` name leads to there. A file in it gets S001 too, not S501. So no folder of `.iii`
  is mounted, Compose's package copies and builds among them, nor any folder
  of a root under a `.iii` (the package cache, `~/.iii/compose/packages`).
  The adapter's own state is `~/.iii` (the image cache, the firmware and the
  VM folders, with their console logs and state keys), each symlink directly
  in it (a `cache` or `lib` moved elsewhere), and the VM folders' `base`.
  Every mount at or under it, by device and inode (so under another name
  too), is S001, checked first; and a read-only one that holds it where no
  `.iii` name hides it (`~/.iii` a symlink to a folder of another name). A
  source `host_path` or an `output_dir`, made or not, is S501 at or under
  the VM folders' `base`, `~/.iii/cache`, `~/.iii/lib` or a file the adapter
  loads, by place and by device and inode: a scoped token, so a running
  worker, may name one. Compose's folders in `~/.iii` stay under Compose's
  rules for these two (a package directory `~/.iii/workers/<c>` of a project
  at `$HOME` passes). A
  read-only `$HOME` passes, as its share hides `.iii`, but only when no
  symlink of `~/.iii` leads to a folder in `$HOME` outside a `.iii`. A
  writable mount must not hold `.iii` or the adapter's state: S001 when it
  holds Compose's state (a host root's `.iii`, made or not, so a host root
  itself; its `compose/` and the folders in that), the adapter's state, or a
  file the adapter loads (`III_INIT_PATH`, its own binary, and on Linux
  `III_LIBKRUNFW_PATH` and the libkrunfw it found), or lies in a folder of
  those files.
  Each of these paths is resolved one part at a time, as the kernel does: a
  writable mount that holds any link or folder the resolution passes, below
  its own root, is refused too, as the guest could replace it, and so is one
  that holds where the path would end when it is not made yet. More than 40
  links, or an error other than a missing part, refuse every mount of the
  request. A place is also matched when the mount is another name of one of
  its parents (a bind mount of `$HOME`). The error names the place as
  `~/<path>` or by its path in the mount, and says what to do: a folder that
  does not hold it, and, where a `.iii` name hides it, a read-only mount. The VM
  opens it with no symlink in any part, so a symlink put in its place since,
  or in place of a parent, fails the boot with an error that names it. Only
  the project token makes a writable mount: a request with a scoped token and
  a writable mount is S505, so no VM can write into a build directory another
  VM records, before or after its start (Compose's `worker-clients` mount is
  read-only). A `read_only` folder gets the backend of the source share: the
  host answers every change with EROFS, also after a guest remounts it, and
  hides `.iii` at any depth, and Compose's state under any name (see Worker
  VMs). A writable folder gets the same backend, writable, without hiding
  either: unlike msb_krun's own share, it answers
  mknod, extended attributes, fallocate and copy_file_range with ENOSYS.
  Neither serves the guest init's virtual `init.krun`: a real file of that
  name in a mounted folder is a plain file. The image a build writes holds nothing of a
  mounted folder, as of `/mnt/host-src`: the export does not cross into a
  share. Since 0.5.3 the source share answers a change with EROFS too, where
  it answered ENOSYS.
  npm finds a folder of its lock only by the shortest path. So from 0.5.4 a
  guest that installs gives each `package-lock.json` and `npm-shrinkwrap.json`
  of its `/workspace` the shortest path to a `read_only` folder, after
  `scripts.setup` and before `scripts.install`, with the image's node. The file
  on the host does not change. A path in the lock that reads another folder on
  the host stays, also when it has the name of the mounted folder in the guest.
  A lock that does not parse, one over 16 MiB, a symlink and a lock in
  `node_modules` stay as they are. So does the lock of an unsealed bundle that
  starts with no build: its `/workspace` is the package on the host. A sealed
  start has a copy of the bundle, and its lock changes there. When a lock names
  a mounted folder by its path on the host and does not change (it is over
  16 MiB, does not parse or cannot be written, or the image has no node), the
  build log or the log of the worker has one line with the file and the reason,
  and the install goes on.
- **`base_image`.** From 0.5.0 `worker::build` takes a `base_image` that
  overrides the manifest's `runtime.base_image` for any source; a local
  worker's manifest may then leave it out, as it may for a start that boots a
  build. A `base_image` that is not a plausible OCI reference is S001.
- **What a `path://` copy leaves out.** One list, the source watcher's ignore
  list plus `.iii`: a run neither copies nor syncs those names, so what the
  build put there is never overwritten by the host's.
  - Dependency, cache, build-output, VCS and editor dirs match at any depth:
    among them `node_modules`, `.venv`, `venv`, `vendor`, `target`, `dist`,
    `__pycache__`, `.tox`, `.gradle`, `.git`, `.build` and `.workers`.
    Compose keeps its package copies and builds under `.iii`
    (`.iii/workers/<c>`, `.iii/build/<c>`), which the copy leaves out as well.
  - `build`, `out`, `obj`, `coverage` and `deps`, which projects also use for
    source below the root, match only as a directory at the worker's root:
    `src/pkg/build/` is code and syncs, and so does a root `build` script.
  - A build leaves the same names out of its copy, except `vendor/`, where Go
    keeps vendored source. A `worker::start` without `build`, which still
    installs in the guest, copies as a build does.
- **What a boot removes from `/workspace`.** Each copy records what it
  extracted in a manifest outside `/workspace`, on the data disk
  (`/var/lib/iii/workspace.manifest`; a build's copy writes
  `/var/lib/iii/build.manifest` into its image). Before its copy, a boot
  removes only the entries of those manifests that the host no longer has, or
  has as another kind, deepest first. What the build installed and what the
  worker wrote in `/workspace` are in no manifest, so they stay across
  restarts and rebuilds, whatever their name or depth.
  - A boot never cleans a name its copy leaves out: a run leaves the
    `vendor/` the build copied whole until the next build, even where the
    host deleted files from it.
  - Nothing is removed through a symlink. An entry whose parent in the guest
    is not a chain of real directories inside `/workspace` (the worker, the
    install or the sync put a link there) is skipped.
  - A directory goes only once empty. When the host turned a directory into a
    file and the guest's directory still holds such files, that directory
    moves aside to the first free `<name>.iii-kept.<n>` (`.iii-kept.1`,
    `.iii-kept.2`, ...).
  - A name with a newline or a backslash is never cleaned: `tar -v` prints
    it escaped (GNU) or over several lines (busybox), and the cleanup trusts
    a line only when it is one plain name.
  - Without a manifest (a disk an older adapter wrote) nothing tells what
    the host deleted before: it stays in `/workspace` until the worker is
    destroyed, and the boot logs it. From that boot on, the copies record
    their manifest.
  - A file the host deletes while the VM runs stays in the guest until the
    next boot when it is a root `build`, `out`, `obj`, `coverage` or `deps`
    file.

#### Builds in a jail

On a Linux host where the adapter cannot boot a build VM (no usable
`/dev/kvm`, or no embedded iii-init) and the jail works, `worker::build` runs
the build in a jail. It also needs a delegated cgroup v2 parent with
`cgroup.kill` that the adapter can write, and an adapter that does not run as
root; otherwise the build takes the VM path when the host has KVM, and fails
with S305 (`BoundaryUnavailable`) when the host has neither, naming the
reason. The adapter proves the cgroup before each build: it makes and removes
an empty leaf `iii-build-probe-<uuid>`. A host with KVM and an embedded
iii-init always builds in a VM.

- The adapter copies the worker's code to a private folder in the build
  scratch, with the same names left out as the VM copy (`.iii` in any case,
  Compose's state by identity, the dependency folders). The copy follows no
  link and drops set-ID bits and special files. Each read-only mount gets the
  same copy.
- `iii-jail build` mounts an overlay root on the cached base image, binds the
  copy at `/workspace` and each mount copy read-only at its guest path, and
  runs `scripts.setup` and `scripts.install` with the request's `env`. The
  script has no capabilities, `no_new_privs`, its own session, and a seccomp
  filter: `setns`, `bpf`, `perf_event_open`, `userfaultfd`, the keyring calls
  and new namespaces are EPERM; `clone3` and `io_uring` are ENOSYS. The
  network is the build VM's (the adapter's smoltcp stack on the jail's TAP
  device).
- When the script exits 0, the jail writes the merged root, and the host
  makes the same `image.erofs` and `image.id` as a VM build. A sealed jail
  start runs that image: it accepts image files owned by root or by the
  adapter's own user.
- The build runs in the cgroup `iii-build-<uuid>` under the adapter's
  delegated cgroup: `memory.max` is the VM's `memory_mb` with no swap,
  `cpu.max` is its `cpus`, and `pids.max` is 4096. The build stops when the
  scratch disk has less free space than 2 GiB or 5 % (whichever is larger, at
  most 25 % of the filesystem), or less than 5 % free inodes.
- A writable mount in a jail build is S305 (`BoundaryUnavailable`). The build
  log names the boundary: `iii: build jail on <ref>` or `iii: build VM on
  <ref>`.
- 32-bit binaries cannot run in a jail build. Its seccomp filter also
  refuses the TIOCSTI and TIOCLINUX ioctls (EPERM).

## Known limits

The guards assume bus clients are trusted. A client that registers the
adapter's function ids or its worker name first, while the adapter is down,
receives the `auth` token and the guest `env` that Compose sends. The router
has the same limit for `sandbox::*` forwards.

Two races of a build are accepted:

- `worker::start` checks `image.id`, not the image: a rebuild that renames a new
  `image.erofs` between that check and the VM opening the file boots the newer
  image under the older id.
- The adapter notices a reader of `logs` that left only at its next write, up
  to 5 s later. A reader that leaves less than 5 s before a build ends can
  find the new pair installed: the build still renames it and replies with
  its build id. A caller that gave up (its `build.json` still names the older
  build) then gets S508 on its next start, and builds again.

Sealed folder grants:

- Folders on vfat, msdos, exFAT, cifs/smb/smb2, ntfs/ntfs3 or any FUSE file
  system are refused, read-only too, with an error that names the file
  system type (S305; its `fix_note` says to move the grant to another file
  system). On these, names have aliases (case, 8.3 short names, upcase
  tables) or the server controls names, inode numbers and link counts, so
  the hidden-name, reserved-identity and hard-link rules cannot hold.
- Two grants on different devices count as disjoint. File systems that show
  one object under two devices (NFS mounted twice with `nosharecache`, 9p,
  stacked file systems such as ecryptfs or aufs) can therefore hide an
  overlap; overlayfs, which does the same, is refused.
- The adapter's write ledger holds at most 128 live sealed runs with a
  writable grant (and 128 build writers), and its state directory at most
  4096 entries (one per VM, and up to three per build; those of a killed build
  count until a sealed start removes them, which at the limit needs a destroyed
  VM first). One project token can reach either limit; the
  sealed starts of other tokens on the same adapter are then refused until
  those runs end or those VMs are destroyed.
- The overlap check walks up from each pinned folder with `..`. A subfolder
  that is also bind-mounted elsewhere, and granted at both paths (once inside
  a writable folder and once at the bind path), is not seen as an overlap.
  Both paths are granted, so nothing outside the grants is reachable.
- Between live runs and builds, a folder run is compared by proved
  containment only: a bind mount of part of a live writable folder, granted
  as another folder, is not seen as an overlap.
- The recorded chains are from admission. After the host renames an
  ancestor of a live writable folder, the check can miss a build above the
  root, or refuse one at the old place.
- When a host process moves an object out of a granted folder, each request
  already past its check still completes one action (at most 1 MiB) on it;
  the next operation on it is ESTALE. The worker itself cannot move an
  object out: its renames stay inside one folder.
- The folder proxy has no parent-death signal: it stops when the manager's
  control channel closes. A proxy thread blocked in a host call that never returns (for example on a hung
  network file system) keeps the proxy and its folder descriptors until that
  call returns.

Sealed exact files:

- `fcntl(F_SETFL, O_APPEND)` on an open file succeeds; a write then goes to
  the end that the guest last saw, over what a host process appended since.
- `pwritev2(RWF_DSYNC)` succeeds in the VM but does not sync the host file:
  use `fsync` or `fdatasync`.

Sealed workers on macOS (the guest is the Linux one; the VMM's confinement
on the host is weaker):

- No syscall filter: Seatbelt narrows operations, not system calls.
- The VMM's file view and network are Seatbelt rules, not a private mount
  tree and an empty network namespace. The profile allows no path and no
  network operation; the VMM can make a socket but cannot connect, bind or
  send with it.
- No view of host processes or host IPC is a Seatbelt rule too; the VMM
  still gets exit events of other processes (it watches its parent so).
- No syscall filter means that after an escape from the guest into the VMM,
  the macOS kernel is reachable through every system call that the profile
  does not deny.
- `PT_DENY_ATTACH` and the hardened runtime stop a debugger of the same
  user; root, or a debugger that developer tools allow, can still attach.
- The VMM is this adapter's code by its code-signing hash, checked after the
  exec and before any grant: a swap of the adapter file is caught, not
  prevented.
- Close-on-exec is not atomic on macOS. Every sealed spawn closes all other
  descriptors, and the adapter makes sealed descriptors under one lock; a
  process that the adapter starts outside that lock can get one for a short
  time.
- Memory: not a hard limit: a watchdog in the boot owner samples the VMM's
  memory footprint every 0.5 s and ends the run (`MemoryOver`) after it
  passes `resources.memory` plus 256 MiB; there is no swap limit. macOS can
  compress or swap guest pages.
- CPU: no quota; the vCPU count bounds the guest, device threads are not
  capped, and a `resources.cpus` that is not a whole number is rounded up,
  with a warning.
- Tasks: the VMM cannot fork, but its threads are not capped.
- Grants: local APFS only. Folders under Desktop, Documents, Downloads,
  iCloud Drive or a cloud storage folder need Full Disk Access for the app
  that starts iii. The privacy check is by path and admission is by
  descriptor: a process of the same user that mounts a volume over a part of
  the path between the two can still meet a privacy prompt later. Every
  `EPERM` of that check reads as TCC (a Seatbelt denial reads the same). On
  a case-insensitive volume a name that the guest did not list can find an object (`A` finds `a`). Every folder on the
  path to a grant must be searchable (macOS has no `O_PATH`); one that is not
  is a typed refusal. The folder proxy's Seatbelt rules name the grant roots
  by path: when the host renames a granted root during a run, its operations
  fail with ESTALE.
- Exact files are not placed on `/dev/shm` (no tmpfs); Compose does not use
  that placement.
- No `O_PATH`: through the folder proxy, an object with neither read nor
  execute (a file) or neither search nor read (a folder) for the host user
  is EACCES for lookup, getattr and setattr, and a listing skips it. A guest
  that sets such a mode on its own object cannot change it back or remove it.
- Set-group-ID: macOS clears it on a write and does not pass a parent's
  set-group-ID to a new folder (the BSD rule; Linux keeps both). The proxy
  keeps the host's rule.
- Exact files: a VMM that runs can claim its own orderly end of the exact
  files (the boot owner's END frame), as on Linux a VMM that ends without a
  break-off gets the drain witness.
- The undo of a failed create or mkdir, and the detach of a removed folder,
  have a race with a host process that renames in that folder at that
  instant; the guest cannot cause it.
- The workspace snapshot holds one descriptor per non-empty file (at most
  64K) until the VM ends, and its folders list no `.` and `..` entries.

A mount whose `guest_path` the image holds as a file, or below one, is not
mounted: iii-init logs the error and the VM boots without it.

A destroy without `prune` takes `root/` for a legacy rootfs clone when it has
a `bin` or a `usr`, and for an overlay trampoline otherwise (a legacy start
checks only `bin`, and clones again without it). A legacy guest that deleted
both leaves a `root/` that counts as runtime state: such a destroy removes it,
with whatever the guest kept there.

A scoped token takes any build directory that no VM of the same project token
has recorded now:

- the directory of a destroyed VM whose build directory stayed, until a VM
  records it again;
- the new path after Compose moved a container's directory, until that
  container's next build or start records it;
- every build directory of another Compose namespace: a container's build
  directory sits beside the compose file in every namespace, and each namespace
  has its own project token, whose records count for nothing to the other;
- on a filesystem that cannot flush a directory, a directory whose record a
  power failure lost (elsewhere the record is flushed).

The container that owns such a directory then gets S505 there until the other
VM is destroyed or its record deleted. Compose builds or starts each container
as it comes up, which records its directory.

A new state directory brings a new `state.json` and a new project token: the
old VMs' records stop counting, and nothing gets S505. A VM whose `state_key`
changes while its project token survives leaves its record behind: the same
`state.json` reached through another spelling of `III_COMPOSE_STATE_DIR`, or
state moved or copied together with its token to another
`III_COMPOSE_STATE_DIR`, while the compose file, and so the container's build
directory, stays where it is. The new VM then gets S505 on its own build
directory, and the message names the way out: destroy the old VM, or delete its
`build-dir`. Moving or copying the whole project changes the build directory
too, and nothing gets S505.

Publishing an image assumes one writer per `output_dir` at a time. One VM
builds once at a time (S509), but nothing serializes two VMs that share a
directory: two Compose namespaces building one container at once can leave one
build's image beside the other's id, so a start boots the wrong image or gets
S508.

A VM build copies the worker's code from a share of the real folder, and its tar
must leave names out: the base image needs a tar with `--exclude` (the tar of
Ubuntu's busybox-static has none). A jail build and a sealed run of a local
worker copy from the host's private copy, which already left those names out,
so any tar works there.

The boot cleanup of `/workspace` trusts a manifest line only when it is one
plain name, but busybox tar (alpine images) prints names raw. A name that holds
a newline followed by `./` (`a<newline>./b`) prints as two lines that each look
like a valid entry, and the first (`./a`) can remove a file of that name that
the worker wrote in `/workspace` and the host does not have. GNU tar escapes such
names, so it never happens with it.

`.iii` is hidden by name, and the state of each host root by identity, so
`III_COMPOSE_STATE_DIR` pointing at another folder inside a worker's directory
puts the token in that guest, and so does a mount of that folder or of one above
it: the adapter does not know that folder. The identities are taken when the VM
boots and the checks run when the request comes, so a `.iii` turned into a
symlink later is hidden from the next boot on, and source sync, which filters by
name, sends what changes under the new name. A writable mount, which only the
project token makes, hides neither, so one that holds a host root's `.iii` or
Compose's state is refused; a state bind-mounted below it, or the `.iii` of
another project below it, is not found (see Known limits). Only
folders are matched: a hard link to `state.json` elsewhere in a share is a plain
file there. The name hides the whole directory, so a VM also misses anything else
a project keeps there: `.iii/project.ini`, and Compose's package copies and
builds (`.iii/workers/<c>`, `.iii/build/<c>`), which no guest needs.

`data/` is not hidden. A managed engine keeps its trace store there, so a VM whose
directory contains it can read the traced payloads, and the token too when an older
engine logs at `debug`.

A VM that ran on an adapter before 0.3.1 with `.iii` in its directory keeps the
bytes of the token on its disk: the boot deletes the copy but does not scrub the
blocks. Compose keeps the token across `compose::update` and `compose::restart`,
so stop Compose and run `iii compose --up` after the upgrade, which replaces it.

The adapter makes `~/.iii/sandbox` and `~/.iii/sandbox/workers` 0700 whatever
the umask, and sets one it owns that is group-writable back to 0700, with a
warning. If one of them is writable by others, is a link, is not a folder, or
another user owns it, the adapter refuses it (S300, `adapter state folder
refused`); the text names the folder as `~/...`, never the expanded path, and
the host log has the path. A folder above
them is refused (S300) only when a user other than the adapter's user or root
owns it, or when others can write it without the sticky bit. A link on that
path in a sticky folder that the group or others can write (such as `/tmp`)
is followed only when the adapter's user, root or that folder's owner owns
it, as the kernel's `protected_symlinks` (which covers only folders that
others can write). Group write on those
folders is allowed, so members of the group that owns `~/.iii` or a folder above
it can replace the adapter's state folder. On hosts with shared groups, keep them
0755. A link that someone placed in `~/.iii/sandbox/workers`, or in a VM's folder
there, while it was group-writable stays after the adapter makes the folder
0700, but the adapter never follows it. A start, a destroy, `worker::prepare`,
a build and a sealed start first prove the VM folder by its descriptor: the
folder itself and each entry the adapter keeps in it (`root`, the data disk,
`state.json`, `state_key`, `build-mode`, `build-dir`, the logs) must be a
folder or a regular file of the adapter's user with one link, else S300
(`VM <vm_id>: ... check and remove it`). The adapter then sets the VM folder
to 0700 and the data disk to 0600, makes a small control file that the group
or others can read or write again at 0600, and rotates such a log to
`console.log.1` at 0600 (no line is lost; a descriptor opened before keeps
the old file, which gets no new lines). A `root` that others can write, or
that a group with other members can write, is moved aside once to
`root.replaced` (a destroy removes it); a `root` that only your own private
group can write is kept and set to 0755. A destroy removes or keeps a link,
never its target. On a host where your primary group has other members, a
file descriptor that a member opened on a worker's data disk before this
version can still read and change it, and so can run code in that guest.
Destroy the worker to end this.

The image cache `~/.iii/cache` and the firmware folder `~/.iii/lib` take the
rule of `~/.iii/sandbox`: 0700 under any umask, a group-writable one of the
adapter's user set to 0700 with a warning, and one of another user or
writable by others refused. `$HOME`, `~/.iii` and the folders above them, on
the path as written and on each link target, take the rule of the folders
above the state folder. On these paths, `$HOME`, `~/.iii`, the folder that
holds the resolved `~/.iii` and each folder that holds a link on its way
must not be writable by a group that other users share: the group must be
the adapter user's private group (its gid and name are the user's uid and
name, it is the user's primary group, and no other account has it, as a
member or as its primary group; on macOS no group is private), or the folder
must be sticky and root's or the adapter user's (such as `/tmp` as the home of a user with no passwd home). Else the
cache or the firmware is refused with the remedy `chmod g-w` on that folder
(the host log names it). A `~/.iii` that resolves to `/` is refused. A
cached rootfs or `.digest` that another user owns, or that the group or
others can write, is a miss, and the image is pulled again; a cached rootfs
of another user is refused, never pulled over. Every
entry in `~/.iii/lib` must be the adapter's user's with no group or other
write. A link there may point to a file of root or of the adapter's user that
the group and others cannot write, and every folder on the way to it takes
the same folder rule. That rule allows group write, so members of the group
of such a folder can change which file the link reaches; on hosts with shared
groups, keep those folders 0755. On Linux the VM process loads libkrunfw only
by the full path of that checked copy, or of the copy that
`III_LIBKRUNFW_PATH` (an absolute path) or a system library folder holds.
Those last two are not checked: whoever can write them chooses code that the
VM process runs. On macOS no VM loads libkrunfw: the kernel is linked into
the adapter, and `III_LIBKRUNFW_PATH`, `~/.iii/lib` and the system and
Homebrew folders are not read.

A writable exact file of a sealed start, and every folder above it, is refused
(S501) only when another user than the adapter's or root owns one, when one is
writable by others, or when the file is a link, a special file, or a file with
more than one hard link. A sticky bit excepts a folder above the file. While a
sealed write run is live, a `worker::build` output folder and the folders above
it take the same rule (S505); the output folder itself is never a shared sticky
folder. Folder grants have no owner or mode rule. Group write is allowed, so the
0664 files and 0775 folders of a umask 002 host work. On a host where other
users share the file's group, those users can change or replace a granted file
or folder while a run uses it; the run sees ESTALE or the new content, never a
path outside the grant.

Sealed starts trust the adapter's base-image cache (`~/.iii/cache`), which
your own user can write; do not give other programs write access to `~/.iii`.

A mount is matched against Compose's state and the adapter's state by path
and by the identity of the folders above that state, not by a walk of its
tree. So a writable mount is not refused for such a state bind-mounted at a
folder below it, nor for a nested `.iii` of another project below it (only
each host root's own `.iii` is checked): mount a subfolder that holds no
`.iii`. The adapter's state bind-mounted below a read-only mount is neither
refused nor hidden. A folder below the top of the adapter's state that is a
bind mount of another folder (`~/.iii/cache` bind-mounted from
`/data/cache`) is not found under that other name either.

The mount checks run when a build or a start is requested, and a running VM
is not checked again: a change on the host after that (a folder moved into
a read-only share) can change what its guest sees.

A source, a build folder and the image writer are named by path, and the
checks run before they are used: a worker with write access to a folder
above another worker's source can change what that worker builds and what
its build reads. A source that holds the adapter's state under another name
(a link of your own from `~/.iii` into a project) is not refused, and a
`worker::start` `build_dir` is not checked against that state: it is only
read, and no build can write an image there.

A jail is a weaker boundary than a VM: see [Jail limits](#jail-limits).

## Errors

Errors carry an S-code with a `docs_url`. The full list is at
[iii.dev/docs/creating-workers/sandboxes](https://iii.dev/docs/creating-workers/sandboxes).
