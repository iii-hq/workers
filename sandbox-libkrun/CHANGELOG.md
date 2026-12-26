# Changelog

## 0.5.4

Sandbox contract 1.7: boundaries. A sandbox runs in a microVM (`vm`) or, on
Linux, in a jail (`jail`), so `fx::check` runs on a Linux host without KVM.

### Added

- **`boundary` on `sandbox::create`.** `vm` or `jail`; omitted, the first that
  `adapter::info.boundaries` lists. The reply and `sandbox::list` name the
  boundary of each sandbox. A boundary the host cannot make now is S305
  (`BoundaryUnavailable`, type `platform`, not retryable).
- **`adapter::info.boundaries`.** The boundaries this host can make now, the
  default first: `vm` when `/dev/kvm` opens read-write (on macOS: Apple
  Silicon, when `kern.hv_support` is 1), and
  `jail` on Linux when a probe of the launcher can make the namespaces, the
  overlay and the TAP device. A failed probe is tried again after 10 s.
- **The jail.** `iii-jail` (a second binary of `iii-init`, embedded with
  `embed-init` on Linux) makes new user, mount, network, PID, IPC and UTS
  namespaces with one mapped uid, an overlay root on the image's rootfs cache,
  fresh `/tmp`, `/run` and `/dev/shm`, a read-only `/dev`, and a TAP device
  `eth0` whose descriptor goes to the adapter. The launcher closes every
  descriptor it inherited except its two sockets, so nothing the adapter's
  parent left open reaches the jail. `iii-init`'s dispatcher runs as PID 1
  with no capabilities, `no_new_privs`, and not dumpable, so commands cannot
  open its descriptors through `/proc/1/fd`. `__jail-boot` runs the
  adapter's smoltcp stack on the TAP (`iii-network`'s new TAP backend) with
  the VM's policy and events files, and relays the shell socket, so `exec`,
  `fs::*`, `network::*` and `stop` are unchanged.
- **The root step: the signed door.** Ubuntu 24.04 and later restrict
  unprivileged user namespaces. There, `sudo <adapter folder>/iii-door
  install` copies `iii-door` to `/usr/local/libexec/iii/iii-door`, writes its
  trust file and loads one AppArmor profile, `iii-door`, for that file only.
  The door runs only a payload that a key it trusts signed for its role, from
  a sealed memfd: role `jail` runs the `iii-jail` launcher embedded in this
  adapter, role `vmm` runs this adapter as a sealed worker's VMM. A release
  ships `iii-jail.iii-sig` and `sandbox-libkrun.iii-sig` beside the adapter; a
  dev build signs itself with the key that `install --trust-dev-key` trusts.
  No launcher is installed, so an upgrade signed with the same key needs no
  new root step. `install` also removes the copies and profiles of the
  earlier root step (`iii-jail`, `iii-sealed-vmm`); `iii-jail install` now
  exits 1 and names the door. On such a host, a start that the door cannot
  run stops before any exec: `worker::start-sealed` answers S300 with "boot
  failed: this host restricts unprivileged user namespaces: " and the reason
  `adapter::info` gives (for example `root step needed: sudo <adapter
  folder>/iii-door install`), or "the adapter could not use the signed door:
  " and the reason for a fault of the adapter itself. `sudo <adapter
  folder>/iii-door uninstall` removes the door, its trust file and its
  profile.
- **Sealed starts through the engine.** `adapter::info` advertises
  `worker.seal` in the overlay mode only when a sealed backend works on the
  host, and registers `worker::start-sealed` and `worker::seal-events`. The
  guest gets only `III_TOKEN`, `III_NAMESPACE`, `III_CONFIG_NAME` and
  `III_COMPOSE_DIR` of the caller's `III_*` names, and the engine URL
  through the gateway `100.96.0.1`. Every run that the route starts is
  leased. After a stop the adapter reads the run's control stream to EOF;
  once the reap is confirmed, and when the boot owner obeyed the stop within
  its grace or exited 0, that history is the final page. It answers
  `worker::seal-events` until the next start of the key, or 120 s; a read
  before the reap waits for it, up to 30 s. A lost
  control stream, a cut page or any other end has no final page (S300).
  Refusals not yet sent at the stop are not in it. A host name that
  resolves to a loopback address is refused at setup.
- **Live tests.** `integration-jail` (`tests/sandbox_boundary_live.rs`) runs
  the jail experiment's checks on either boundary: refused and forwarded
  flows with their events, file changes that leave the image as it was, the
  guest env and rights, signals between execs, 19 probes of ways around the
  stack, 64 MiB each way, and `npm install` with the network open.

- **Host folders in sealed runs, read-only or writable, the whole tree.** A
  sealed worker takes any number of host directories (inside the project
  root, `III_SANDBOX_PROJECT_ROOT`) and any number of exact files in one start,
  mixed, on the VM and on the jail. `adapter::info.seal_limits` says so, with
  `worker.seal`:
  `{"files":null,"folders":null,"mixed":true,"writable_folders":true}`
  (`null` = no fixed cap). A run the host cannot serve (too few descriptors)
  is a typed refusal before any process starts. A writable grant needs the
  project token (S505 for a scoped one).
- **Grants for sealed packages.** A sealed Compose package source
  (`.iii/workers/<c>`) now takes folders and exact files; before, any grant
  refused it. Every grant reserves the package folder and `.iii/workers` by
  identity, so a bind mount of either is refused or hidden.
- **`adapter::info.seal_unavailable`.** Present exactly when `worker.seal` is
  not advertised: one line per failed check, prefixed `vm:`, `jail:` or
  `cgroup:` (for example `"vm: missing KVM device"`). The legacy mode says
  `"worker.seal needs the overlay rootfs mode"`. Optional and additive on
  the wire.
- **One folder proxy per run** (`__folder-proxy`) serves every folder over
  one private stream. It keeps nothing of the folders in memory: each
  operation opens the real path again from the pinned root, beneath it, with
  no symlinks, mount crossings or magic links, and checks the object's
  identity. In a folder, symlinks, special files, inner mounts and any `.iii`
  entry are hidden; hard links read. Every object shows the worker as its
  owner (uid and gid 65534 in a VM, 0 in a jail), never the host's owner; a
  chown to another id is EPERM. A read-only folder shows the host modes, and
  every write in it is EROFS. The worker cannot create links, device
  files, FIFOs or `.iii` names. A new file never gets set-user-ID or
  set-group-ID bits, and a new folder keeps only a set-group-ID bit it
  inherits from its parent. A chmod of a file that sets set-user-ID, or
  set-group-ID with group execute, is EPERM (clearing works); a chmod of a
  folder that adds one is EPERM. In the jail the guest filter also refuses
  every chmod whose mode has a set-ID bit. An open for write or an attribute
  change of a file with more than one link is EPERM. Writes are write-through and `fsync` reaches the host.
  A file the worker unlinks or renames over stays usable through its open
  descriptors when it has no other link.
  A stop revokes the proxy: it starts no new request (a queued request does
  not run), finishes the operations it started, closes every host descriptor
  and exits; after 5 s the manager kills
  it and reports the run as not drained. The proxy exits 0 when the view
  closed the stream or a revoke drained it, and 3 when it ended the stream
  itself (a malformed frame, a protocol error, or the view's `ABORT`, which
  TreeViewFs sends before it closes on a fault). Only 0 ends a live run in
  order; 3 is a provider loss, though the drain accepts both.
- **Folder admission.** A writable folder that is, or holds, another folder
  or an exact file of the run is refused (a read-only folder may hold
  others), and so is a writable folder that holds iii state outside a `.iii`
  folder. Folders on vfat, msdos, exFAT, cifs/smb/smb2, ntfs/ntfs3 or any
  FUSE file system are refused, with an error that names the file system
  type. A `.iii` name matches in any ASCII case and with trailing dots or
  spaces. A name longer than 255 bytes is `ENAMETOOLONG` and a host name
  that long is hidden.
- **Two grant devices.** The VM gets one virtio-fs device for every exact
  file (`files`) and one for every folder (`folders`); the jail gets one FUSE
  stage of each kind, and PID 1 binds each entry onto its target (`ro` for a
  read-only grant). Each x86 virtio-mmio device adds about 37 bytes to the
  guest kernel command line, which the guest kernel cuts at 2048 bytes
  without an error; the boot owner checks the command line before the VMM
  starts (`GuestCommandLine`, a typed refusal).
- **`worker::build` in a jail.** On a Linux host with no usable KVM where the
  jail works and the adapter's cgroup is delegated, `worker::build` runs in a
  jail (`iii-jail build`) on a private copy of the worker's code and
  read-only mounts. The build has the VM's memory (no swap) and CPU limits,
  `pids.max` 4096, a disk guard and a seccomp deny-list, and it writes the
  same `image.erofs` and `image.id`. A writable mount in such a build is S305.
  The build log line `iii: build jail on <ref>` names the boundary. The jail
  build, and a sealed run of a local worker, copy the code with a plain `tar`
  (the host's private copy already left the excluded names out), so a base
  image with busybox `tar` works.
- **`adapter::info.seal_vm_unavailable`.** When a sealed start selects the
  jail because the sealed VM does not run here (no KVM, `aarch64`, or a
  signed door that runs the jail but not the VMM), `adapter::info` gives the
  VM's first failed check beside `worker.seal`, from the same readiness as
  `seal_unavailable`. Before, that fallback had no reason anywhere. Compose
  shows it as `vm_unavailable` in `compose::status`, and warns with it on a
  host that runs VMs. An optional field of contract 1.8: an older Compose
  ignores it.

- **Sealed workers on macOS (Apple Silicon).** A sealed start on a Mac runs
  in a VM on Hypervisor.framework, the one sealed boundary there (no jail, no
  cgroup, no root step). `adapter::info` offers `worker.seal` with
  `boundaries: ["vm"]` and the same `seal_limits` as on Linux (folders, exact
  files, both together, writable folders) when `kern.hv_support` is 1 and the
  adapter has the hypervisor entitlement; else `seal_unavailable` gives
  `vm: <check>` (the first failed check) and `jail: needs Linux` (a build for
  an Intel Mac: `vm: needs Apple Silicon`). The guest, the grants and the
  network policy are the Linux ones.
- **macOS: the sealed VMM.** It runs under a deny-default Seatbelt profile,
  with `PT_DENY_ATTACH`, a kqueue watch of its parent and an exact descriptor
  check; the adapter checks the cdhash of each sealed child before it sends
  any grant. The daemon's spawns hold one descriptor lock, so no child of the
  adapter inherits a sealed descriptor before its close-on-exec. The guest's
  workspace is a snapshot read when the VM starts.
- **macOS: grants.** Folder grants (read-only and writable) and exact files
  are served by the folder proxy, confined by Seatbelt; `.iii` stays hidden
  under any spelling APFS maps to it. A grant must be on a local APFS volume;
  other file systems are refused with S305 (a folder grant names the type).
  A grant in a folder that macOS privacy (TCC) protects is refused with S305
  that says which app needs Full Disk Access; the adapter waits at most 2 s
  for a privacy prompt, then refuses. An access control list that lets another user write a grant, a
  folder above a writable grant, or an adapter state folder is refused.
- **macOS: resources and reclaim.** A memory watchdog samples the VMM every
  0.5 s and ends a run whose VMM passed `resources.memory` plus 256 MiB, with
  the reason in the run log. `worker::status` and `worker::stop` of that run
  give it as `end_reason` (`FX_SEAL_MEMORY_LIMIT`, with the memory used and
  the limit), which Compose shows in place of the exit code 1. A
  `resources.cpus` that is not a whole number is rounded up to whole vCPUs,
  with a warning (macOS has no CPU quota). A write
  claim is released only when the run's VMM, boot owner and folder proxy are
  gone (by pid and start time; no cgroup on macOS). What holds less strongly
  than on Linux is in the README's Known limits.

### Changed

- **macOS: every VM boots the kernel linked into the adapter.** With
  `embed-libkrunfw`, `build.rs` reads the guest kernel out of the pinned
  `libkrunfw-darwin-aarch64.dylib` (it does not run it; the length, the
  addresses and the image's sha256 are pinned) and the adapter links it
  (msb_krun `static-krunfw`). Sealed and unsealed VMs use it. The adapter no
  longer writes `~/.iii/lib/libkrunfw.5.dylib` and loads no libkrunfw dylib.
  `III_LIBKRUNFW_PATH` has no effect on macOS, and neither has a copy in
  `~/.iii/lib`, `/usr/lib`, `/usr/local/lib` or Homebrew's libkrun folder.
  Linux is unchanged. A macOS build without `embed-libkrunfw` boots no VM.
- **A sealed jail start accepts an image that the adapter owns.** The image's
  files can be owned by root or by the adapter's own uid and gid (a jail build
  makes them as the adapter's user). Any other owner is S305, as before.

- The sandbox folder is removed even when a guest left a folder without write
  permission in it.
- **Hosts with umask 002.** The adapter makes `~/.iii/sandbox` and
  `~/.iii/sandbox/workers` 0700 whatever the umask, and sets one it owns that
  is group-writable back to 0700, with a warning. One of them that others can
  write, that is a link or not a folder, or that is another user's is refused. A folder above
  them is refused only when another user than the adapter's or root owns it,
  or when others can write it without the sticky bit, and a link in a sticky
  folder that the group or others can write is followed only when the
  adapter's user, root or that folder's owner owns it. Both refusals are S300
  `adapter state folder refused: ...`. A writable exact file of a sealed start
  and the folders above it can be group-writable: S501 only for another owner
  or write by others (a sticky folder above excepted). While a sealed write
  run is live, a `worker::build` output takes the same rule (S505). An exact
  file in a provisioned `/dev/shm` placement may be group-readable and
  group-writable (0660, 0664): its 0700 placement keeps the group out. A
  destroy works from descriptors under `~/.iii/sandbox/workers` and removes or
  moves nothing through a link there. Every start opens the VM folder the same
  way, with the same owner and mode rules; a start with `build` also opens its
  `build-mode` seal and its data disk without following a link. Data that a
  destroy or a start keeps is moved aside and never replaces a name (with a
  hard link where the file system has no no-replace rename, as on NFS).
- **Guest file operations.** `fs::grep`, `fs::sed`, `fs::mv` across file
  systems, and `fs::read` open a file without a controlling tty, and without
  blocking on a FIFO. `fs::grep`, `fs::sed` and the copy of `fs::mv` take
  regular files only. `fs::sed` reads at most 32 MiB of a file and makes a
  result of at most 32 MiB (a larger one fails that file's entry, and the file
  is not changed); `fs::grep` skips a line longer than 4 MiB without its line
  ending. The copy of `fs::mv` does not follow a link. It creates its target
  0600 first, and leaves no file when it fails. When it cannot give the target
  the source's owner (not root, or an owner the jail does not map), the target
  keeps PID 1's owner and loses its set-ID bits; `fs::sed` does the same. A
  command's tty is taken with `TIOCGPTPEER` where the kernel has it.
- **No Python for live folders.** The jail's views are served by this binary
  (`__jail-view`) with the VMM's own virtio-fs request decoder over
  `/dev/fuse`, in place of the `pyfuse3`/`trio` scripts. `python3`, `pyfuse3`
  and `trio` are no longer host prerequisites; `fusermount3` still is. The
  read view now answers `statfs`, which the jail launcher checks.
- **The jail view is confined.** After it greets its peer (the folder proxy
  or the file owner) and before the first kernel request, `__jail-view`
  installs a deny-by-default syscall filter (x86-64 and aarch64): IO on its
  devices and its peer's stream or lanes, futex wait and wake, memory that is
  never executable, and exit. Any other call,
  every path-based call included, fails with `EPERM`. Landlock with no rule
  is a second layer: no reading, writing, creating, removing or executing
  by path, no TCP bind or connect. Without Landlock (`ENOSYS`, `EOPNOTSUPP`,
  or `EPERM` from an outer filter) the boot owner says so on stderr and the
  view runs on the filter alone; any other Landlock query error stops the
  start with a line that names it.
- **Exact files on the jail.** A sealed worker on a jail can take exact host
  files, read-only or read-write, through the same mediator as the VM: the
  manager's owner serves each file over the two private lanes, and
  `__jail-view files` runs the VM's client and export on one FUSE stage for
  every file, and PID 1 binds each entry onto its target
  (`nodev,nosuid,noexec`, and `ro` for a read-only file). No host file
  descriptor reaches the jail; the direct bind of a pinned file is gone. The
  export caches nothing (direct IO, zero entry and attribute timeouts). A
  read-write file has the VM's semantics: positional reads and writes,
  `ftruncate` and `fsync` (no `O_TRUNC`, `O_APPEND`, `fallocate`, mode or
  time change, or shared writable `mmap`); a write or a truncate clears
  set-user-ID on the host file, and set-group-ID when it is
  group-executable, and can grow the file. The same
  confinement applies, with a wait on the held lanes in
  place of the issuer socket. A stop revokes the files only after the
  launcher's unmount receipt, and the end of the lanes after the boot
  owner's drain proof is no provider loss.

- **SQLite can write through exact files.** On both boundaries, a worker with
  its database and the `-journal` beside it as read-write exact files can
  write, roll back and recover, with `journal_mode=PERSIST` or `TRUNCATE`
  (README, "An SQLite database as an exact file"):
  - `truncate` and `ftruncate` change the size of a read-write file; before,
    they failed. A read-only file refuses them (EROFS).
  - `fsync` and `fdatasync` sync the host file and return its error; before,
    they succeeded and did nothing.
  - The adapter holds SQLite's lock on the host file for the life of a grant,
    so a host program gets "database is locked" and cannot corrupt it. A
    start whose database is in use is S501 and names the file. Only a file
    that is an SQLite database is locked.
    A read-only grant locks it too: a worker that only reads stops the commits
    of the host while it lives.
  - A read-write exact file that the host deleted or replaced during the
    start, before the locks, refuses it (S501) and is named. SQLite deletes
    its journal at a commit, and the guest would undo that commit.
  - A database whose transaction did not end, and that the worker cannot roll
    back, refuses the start (S501). So does a read-write `-journal`, `-wal`
    or `-shm` file without its read-write database: SQLite on the host writes
    from it into the database. A database and a journal whose names do not
    match on the host and in the worker are refused too.
  - A write or a truncate that would leave the name of a super-journal in a
    granted `-journal` fails (EIO): SQLite on the host would delete the file
    of that name. A writable folder has no such check (README, "A database in a
    writable folder").

### Security

- **macOS: hardened runtime, no library-validation waiver.** The release and
  the dev self-sign sign the adapter ad hoc with `codesign --options runtime`
  and only `com.apple.security.hypervisor`;
  `com.apple.security.cs.disable-library-validation` is gone from
  `entitlements.plist`. So macOS ignores `DYLD_INSERT_LIBRARIES` and the
  other `DYLD_*` variables for the adapter and its VM processes, and loads
  only system code and the adapter's own. A dev build signed otherwise (an
  older adapter's signature with the waiver, or a linker signature) signs
  itself again on its first VM start.
- The plain jail starts a new session, and the plain jail and the jail build
  refuse the TIOCSTI and TIOCLINUX ioctls (EPERM). A command can no longer
  inject input into the adapter's terminal (the bubblewrap CVE-2017-5226
  class).
- **A worker VM's state folder is proven before it is used.** A start, a
  destroy, `worker::prepare`, a build and a sealed start open the VM folder
  by descriptor and check each entry the adapter keeps there (`root`, the
  data disk, the control files, the logs): a link, another owner, more than
  one link or the wrong type is S300 (`VM <vm_id>: ... check and remove it`).
  No step follows a link planted in the folder. The folder is set to 0700
  and the data disk to 0600; a control file the group or others could read
  or write is made again at 0600, and such a log is rotated to
  `console.log.1` at 0600 with no line lost. A `root` that others, or a
  group with other members, can write is moved aside once to
  `root.replaced`; one that only your private group can write is kept and
  set to 0755. Every new `root` gets an explicit mode under any umask.
- **The image cache and `~/.iii/lib` take the state folder's rules.**
  `~/.iii/cache` and `~/.iii/lib` are made 0700 under any umask. One of the
  adapter's user that is group-writable is set to 0700 with a warning; one of
  another user, or that others can write, is refused, and the text names the
  folder, never the host path. `$HOME`, `~/.iii` and the folders above them,
  on the path as written and on each link target, take the rule of the
  folders above the state folder. `$HOME`, `~/.iii`, the folder that holds
  the resolved `~/.iii` and each folder that holds a link on its way must not
  be writable by a group that other users share (a private group, or a
  sticky folder of root or the adapter's user, passes); else they are
  refused with the remedy `chmod g-w` on that folder, and a `~/.iii` that
  resolves to `/` is refused. A cached rootfs or `.digest` that another
  user owns, or that the group or others can write, is a miss, and the image
  is pulled again with strict modes; a cached rootfs of another user is
  refused, never pulled over. Every entry in `~/.iii/lib` must be the
  adapter's user's with no group or other write. A link there may point to a
  file of root or of the adapter's user that the group and others cannot
  write, and every folder on the way to it takes the same folder rule. A copy
  that breaks these rules is never loaded: the embedded copy replaces it, or
  the boot is refused when the build embeds none.
- **libkrunfw is loaded only by its full path.** The VM process gets no
  `LD_LIBRARY_PATH` or `DYLD_LIBRARY_PATH` and never loads libkrunfw by its
  bare name. It loads the copy that `III_LIBKRUNFW_PATH` names (an absolute
  path of the file or its folder; a relative one is refused, an empty one is
  ignored), else the checked copy in `~/.iii/lib`, else one in `/usr/lib` or
  `/usr/local/lib` (and `/opt/homebrew/opt/libkrun/lib` on macOS). With none,
  the boot fails with the reason and no host path.
- **`network::set` fails when the network is not watched.** When the network
  stack of a sandbox could not make its event record (a full disk, no free
  descriptor), `network::set` still answered with the policy, but the stack
  refused nothing and recorded nothing. The stack now enforces the policy
  with or without a record, and holds a lock on the events file while the
  record is whole. Without that lock `network::set` fails with S216 and the
  policy does not change, and `network::events` fails with S216, where it
  could give an incomplete record with `dropped` at 0. That covers a VM or
  jail process that ended, and a count of dropped events that cannot be
  saved or read. When the record ends while `network::set` writes, the error
  says that the new policy can be in force already. The stack tries again each
  second, so a later call works. A policy file that is not there now refuses,
  where it opened the network; so a sandbox on a full disk has no network
  until the stack can make the file. The files are not protected from the
  user who runs the adapter.
- **`network::events` counts the DNS queries it does not record.** In a burst
  the stack dropped queries (of 2,000, 144 were recorded) with `dropped` at 0.
  Each query that is not recorded now counts as dropped, and so does a
  datagram to port 53 that is no DNS query. On a host with no
  `/etc/resolv.conf` no query was answered or recorded; now `observe` works
  as on any host, and in `allow` a lookup fails and is recorded.
- **A dropped event does not move `next` of `network::events`.** `next` is now
  the number of the last kept event, and `dropped` counts every event that was
  not kept, whatever `after` is. Before, `next` counted the dropped events too,
  and `dropped` only those after `after`; an event kept after a dropped one
  would be skipped by the next read. The fields do not change.

### Fixed

- **npm installs a worker from its lock with a mounted folder.** npm finds a
  folder of its lock only by the shortest path, which from `/workspace` is
  `../worker-clients/javascript`. The lock of a worker in `workers/<w>` or
  deeper names it `../../worker-clients/javascript`, so `npm ci` stopped with
  `EUSAGE` and `npm install` with `EMISSINGTARGET`. A guest that installs now
  gives its own copy of each `package-lock.json` and `npm-shrinkwrap.json` the
  shortest path to the read-only `mounts` of the request, after
  `scripts.setup` and before `scripts.install`: a build in a VM or in a jail,
  and a start with no build, sealed or not. Only a path that reads the mounted
  folder on the host changes. The file on the host does not change, and the
  pins of the lock stay. With no node in the image the lock stays as it is.
  One line on stderr tells the file and the reason when a lock that names such
  a folder does not change, and the install goes on.
- **macOS: a deleted project no longer stops other sealed workers.** On a Mac,
  once the build folder of any recorded worker was gone (its project or its
  `.iii` deleted), each sealed start with a writable grant was refused with
  S501 "the build directory ... does not exist and is in a writable folder of
  this run", in every project, until that record was deleted. The check of a
  missing build folder now compares identities on macOS as on Linux: only one
  inside a writable folder of the run, or at or below a writable exact file,
  refuses. Three rules that were on Linux only now hold on macOS too: a build
  into a writable folder of another live sealed run is refused, a writable
  folder that touches the recorded build folder of another VM is refused
  (except under a `.iii`), and so is an exact file in a recorded folder that is
  not proved.
- **A first pull on a slow disk.** The adapter extracted an image on the thread
  that also sends its keepalive, so an extraction of over 60 s made the engine
  drop the adapter, and `sandbox::create` failed with S301 (`adapter
  sandbox-libkrun not connected`). The extraction and the cleanup before it now
  run on a blocking thread, which holds the pull lock of the image until they
  end. The read-only image of a `worker::start` with no build, and the removal
  of the folder of a stopped sandbox, leave the thread of the keepalive too.
- **A sandbox shows its whole RAM.** A `vm` sandbox got the worker VM's
  memory cap: `/proc/meminfo` showed `MemTotal` as 3/4 of `memory_mb` (768
  MiB for 1024), but `sandbox::exec` commands run outside the worker cgroup,
  so that cap held nothing. The sandbox's `__vm-boot` now gets
  `--no-worker-mem-cap`: the guest keeps the kernel's `/proc/meminfo`
  (`memory_mb` less the kernel's own use). Worker VMs keep the cap, and a
  worker or sandbox env can no longer set `III_WORKER_MEM_BYTES`.
- **Sealed starts through Compose.** The engine adds `_caller_worker_id` to
  the input of every call a worker makes, and the strict sealed requests
  refused it, so every `worker::start-sealed` and `worker::seal-events` call
  from Compose failed with S001 (`unknown field`). Every handler now drops
  that one top-level field before it decodes; any other unknown field is
  still S001.
- **Sealed starts through Compose: the host roots.** A sealed start with
  mounts needed exactly one host root, and Compose sends two or more (its
  directory, the package cache and each VM worker's folder), so every such
  start failed with S501 (`sealed mount is not a child of the trusted project
  root`). The package cache (missing, or present under `~/.iii`), or a
  worker folder inside the Compose directory, failed every sealed start too.
  `III_SANDBOX_PROJECT_ROOT` now names the root that takes mounts; it must be
  one of `III_SANDBOX_HOST_ROOTS` by device and inode (else S501
  `III_SANDBOX_PROJECT_ROOT is not a host root`), and the source may be in
  any host root. With it set, a host root that does not exist or has a `.iii`
  part (the package cache) is skipped, and one under the project root is
  part of it. Unset, the one-root rule stays.
- **Build-directory records of earlier sessions.** A sealed start with an
  exact file or a write grant reads every VM's `build-dir` record, and a
  record written under an earlier session's project token failed its MAC
  check, so every such start failed with S216 (`cannot verify build
  directory records`). A record that does not verify now still reserves its
  folder: an exact file or a write grant in that folder is refused, and
  nothing else. Only a record that cannot be read (not a regular file, over
  64 KiB, not JSON) is S216. A recorded folder that no longer exists refuses
  a start only when one of its write grants is at or above that path (S505,
  naming the VM and the folder). A VM's own record is still trusted only
  when it verifies.
- **A declared name with no address does not stop a sealed start.** One name
  that does not exist on this host (`metadata.google.internal` outside Google
  Cloud) refused the whole start. Now that name stays closed for the run, the
  guest gets NXDOMAIN for it at once, and one warning in the worker's console
  log names the host. The aliases of the other names do not change. A failure
  of the resolver, a loopback or non-unicast address, or only IPv6 still
  refuses the start (S300), and the error now names the host and the reason in
  place of `sealed VM installation unconfirmed: SealedNetwork`. The jail has
  the same 10 s limit for the lookups as the VM.
- **A failed sealed start names its first cause.** When a sealed start
  failed and the stop after it failed too, the stop's text (for example
  `sealed-stop/filtered-witness`) replaced the start's error. The error is
  now `<first error>; then: <stop stage>`, with the first error's code.
- **A sealed run keeps its workload's exit code.** The boot owner exited 1
  for every end after the release, so a worker that exited 3 before it
  registered showed exit code 1 in `worker::status`, and Compose said
  "exited with 1". The boot owner now exits with the non-zero code of its
  VMM or jail launcher: the workload's (128 + a signal that ended it), or
  the init's own (111 for a jail PID 1 failure). A stop, a kill by the boot
  owner, a cleanup failure or a failure of the boot owner still gives 1.
  Only exit 0 is an orderly end, as before.
- **The jail and supplementary groups.** The jail launcher refuses a service
  user with supplementary groups, so a jail start by a usual desktop or CI
  user failed with only `sealed-stop/filtered-witness`. A jail start now
  checks the adapter's groups before any pin or spawn, and refuses with S300
  that names the groups and the remedy: run Compose as a dedicated service
  user, or start it with `setpriv --reuid=<user> --regid=<group>
  --clear-groups`.
- **The jail drops the adapter's supplementary groups.** With `uidmap`
  installed and an `/etc/subgid` range for the user, the launcher now drops
  them before its namespaces, as rootless Podman does: the boot owner runs
  `/usr/bin/newgidmap` on its own launcher child with the primary group and
  one subgid id, reads the map back, and the launcher keeps only its primary
  group. The S300 refusal now comes only when the drop cannot work here, and
  names one more remedy: install uidmap and give the user a `/etc/subgid`
  range; the manager's log names why the drop cannot work. A drop that fails
  at launch (a refused request, the helper or its read-back) gives the same
  S300. PID 1 refuses any group but the jail's. `--clear-groups` still
  works.
- **A refused jail start no longer locks its key.** When the launcher
  refused the install, the boot owner never wrote the drain witness, so the
  next start of the same key failed with S502 in the same process, and with
  "already has a write generation" after a restart. The boot owner now
  writes it when no stage helper started, the launcher was reaped and the
  run's cgroup was retired; once a helper started, the key stays held.
- **A killed adapter no longer locks its keys.** After a `kill -9` of the
  adapter while a sealed run with a writable mount ran, the run's write
  claim and staging folder stayed, and every later start of the key got
  S501 "state key already has a write generation" (smoke case 47). The
  staging folder is now named by the claim and made first; it records the
  adapter, then the folder proxy and the boot owner (machine, boot, pid
  namespace, pid and start time) before each gets anything of the run. A
  later sealed start releases the claim and removes the folder when every
  recorded process is gone and the boot owner's witnesses show no cgroup
  leaf and, on the jail, no stage left; or when this machine booted again
  since. Else the claim stays, and the refusal says why and what to do.
  A claim of an earlier release, or of an adapter in another pid namespace,
  stays as before.
- **A killed Compose no longer locks a jail worker's key.** A kill of
  Compose's whole service unit (smoke case 47, phase C) also kills the jail
  launcher before it unmounts its stages, so the boot owner wrote the
  unmount failure in the drain witness, then retired the run's cgroup leaf.
  The next start of the key was refused with S501 "its jail stages were not
  confirmed unmounted" until the operator deleted the claim. A later sealed
  start now also releases that claim when the boot owner wrote a failure at
  the run's end (unmount, launcher wait, stage helper wait or monitor join)
  and then retired the leaf of the same run, and the adapter, the folder
  proxy and the boot owner are gone: every process of the jail's namespaces
  ran in that leaf, the boot owner killed and reaped every stage helper
  before it wrote the failure, and the folder proxy and the adapter hold
  every host descriptor of the grants. A drain witness taken and never
  written, an unknown byte, a leaf not retired, or a process of the run
  still running keeps the claim, as before. So the release needs the boot
  owner to finish its stop (the failure, then the leaf, within 10 s): a
  SIGKILL of the whole unit at once, or a stop timeout before that, still
  keeps the claim, with the refusal's remedy. The adapter's own stop still
  needs the unmount receipt. The `iii-jail` launcher is unchanged: no root
  step to run again.
- **A killed build no longer locks its key.** A `kill -9` of the adapter or
  of Compose during a worker's first sealed build left the build's writer
  record (`~/.iii/sandbox/workers/.active-build-writer-<generation>`): only
  the build's own end removed it, so every later sealed start of the key got
  S501 "state key already has a write generation", which named no file. The
  adapter (machine, boot, pid namespace, pid and start time) is
  now recorded beside it (`.active-build-owner-<generation>`) before it
  appears, and the process the build spawns (its build VM or jail) too
  (`.active-build-child-<generation>`: empty before the spawn, its identity
  after it, removed at its reap). The writer's record keeps its format, so
  an adapter of an earlier release still reads it. Write records (a sealed
  run's write claim too) and the adapter's record are written and synced as
  unnamed files, then linked at their names, so a kill never leaves one
  empty or half written; where the file system has no unnamed files, or
  `/proc` is missing, they are made, then written, as before (one whose write
  fails, as on a full disk, is removed again). A later sealed
  start releases a writer's record, and the records beside it, when the
  adapter and that process are gone, or this machine booted again; the
  image writer is a thread of the adapter. A record of a live adapter or
  build process stays, and the refusal names that process and the record. A
  record whose end cannot be proved stays, and the refusal names the file to
  delete once no build of the worker runs: one with no adapter recorded (of
  an earlier release), an adapter in another pid namespace
  or on another machine, a build process whose identity was not recorded
  (its adapter killed around the spawn). A sealed start with writes next to
  a record of another key with no proved footprint now names that record
  and why it is kept too ("unproved writer footprint: ..."). The record
  limit (128) now counts the records kept, after the release.
- **A killed adapter during a jail start no longer locks the key.** A
  `kill -9` of the adapter alone during a sealed jail start, after the boot
  owner started the stage helpers, left the drain witness taken (255): the
  boot owner stopped the start, killed and reaped the helpers and retired
  the run's leaf, but wrote no witness. The next start of the key was
  refused with S501 "its jail stages were not confirmed unmounted" until
  the operator deleted the claim. A later sealed start now releases that
  claim too when the leaf of the same run is retired and the adapter, the
  folder proxy and the boot owner are gone: the boot owner retires the leaf
  only after the helpers, and every process of the jail's namespaces ran in
  that leaf. For this case and for a failure written at the run's end, the
  claim also stays while a mount point of the adapter's own mount namespace
  is in the run's staging folder (an extra check: the stages are only in
  the jail's namespaces). A
  boot owner killed before it retired the leaf (a kill of the whole unit, or
  of the adapter and the boot owner at once) still keeps the claim, with
  the refusal's remedy. The `iii-jail` launcher is unchanged: no root step
  to run again.
- **A graceful stop of the adapter no longer locks a sealed key when the
  run stops within Compose's stop timeout.** A `compose::restart` of the
  adapter (SIGTERM, no kill) while a sealed worker ran locked its key about
  once in 150 restarts, and a `kill -9` of the Compose process alone (its
  reaper sends SIGTERM to each group) about 4 times in 100: the leaf witness
  stayed allocating, and every later start was S501 "its cgroup leaf was not
  confirmed retired". At its exit the adapter's SDK runtime dropped the
  run's waiter, and the waiter's drop killed the boot owner (`kill_on_drop`)
  while it was still stopping the run, before it retired the leaf. The
  adapter no longer kills a boot owner when it lets go of it: the boot
  owner's lifeline ends with the waiter, and the boot owner stops the run
  and retires the leaf itself (typically about 30 ms). The stop's escalation
  after its grace still kills. Compose's SIGKILL after its stop timeout
  (`stop_timeout`, 10 s by default) still reaches a boot owner that takes
  longer than that, as before.
- **A VM worker with exact files that ends by itself no longer holds its
  key.** The boot owner wrote the exact files' end proof only for the VMM's
  exit 0. A workload that exited with another code (before or after it
  registered), or a VMM that the run's memory limit killed, closed the
  lanes without it: the manager read a provider loss, `worker::stop`
  answered S300, and Compose held the key (`FX_SEAL_STOP_UNCONFIRMED`) and
  failed the whole `up`, whatever `required` said. The boot owner now
  writes the proof once it has reaped the VMM, whatever its status (also
  after its own kill of the VMM), so the stop is confirmed and the key is
  free. An owner failure while the VMM runs, lanes that the VMM's client
  broke off while it ran (the boot owner writes no proof on lanes that are
  shut down), a request that breaks the protocol (another generation, a
  sequence out of order, even when the owner reads it after the proof), a
  boot owner lost before its reap and a failed wait are still a provider
  loss. The final page rule is unchanged: a run that ends by itself keeps
  one only when its boot owner exits 0.
- **Shells, CPython and musl threads run in the managed jail.** Its syscall
  filter refused `getpgrp` on x86_64 (bash exited 1: "initialize_job_control:
  getpgrp failed"), the `FIOCLEX` and `FIONCLEX` ioctls (CPython exited 2: it
  could not open its script), and the `CLONE_DETACHED` flag that musl's
  `pthread_create` passes to `clone` (a static musl worker could not start a
  thread). The filter now allows these three, and nothing more: each is the
  same as a call it already allowed (`getpgid(0)`, `fcntl(F_SETFD)`, and a
  thread `clone`, which ignores the flag). Tests sweep the clone flags, the
  ioctl requests and the syscall numbers against fixed sets, and run bash,
  Python and a musl thread under the real filter.
- **A writable mount must not hold `.iii` or the adapter's state.** Only a
  read-only mount hides `.iii`; a writable one is the plain share, which
  hides nothing. `worker::build` and `worker::start` now refuse (S001) a
  writable mount that holds a host root's `.iii` (made or not, so a host
  root itself), Compose's state, the adapter's own state (`~/.iii`: the
  image cache sealed starts boot on, the firmware and the VM folders; each
  symlink directly in it; the VM folders' `base`), or a file the adapter
  loads (`III_LIBKRUNFW_PATH`, `III_INIT_PATH`, the libkrunfw it found, its
  own binary). Each path is resolved one part at a time, so a mount that
  holds a link or folder on the way, or the place of a path not made yet,
  is refused too; more than 40 links, or an error other than a missing part,
  refuse every mount. A mount that is another name of a parent of such a
  place (a bind mount of `$HOME`) is refused too; a state bind-mounted below
  the mount is not (see Known limits). The error says what to do: mount a
  folder that does not hold it, or, where a `.iii` name hides it, mount it
  read-only.
- **No mount shows the adapter's state.** A mount, read-only too, at or
  under that state by device and inode (under another name too), or that
  holds it where no `.iii` name hides it, is S001: a read-only view of the VM
  folders showed other workers' console logs and state keys.
  The error names that folder as `~/<path>` or by its path in the mount, not
  by its host path. A read-only `$HOME` still passes, its `.iii` hidden, when no symlink
  of `~/.iii` leads to a folder in `$HOME` outside a `.iii`.
- **No source or `output_dir` in the adapter's state.** One, made or not, in
  the VM folders, `~/.iii/cache`, `~/.iii/lib` or a file the adapter loads is
  S501, and an `output_dir` is checked again once it is created: a scoped
  token, so a running worker, could name one and write a build into the
  image cache.
- **A refused `~/.iii` names only its own remedy.** When a refusal of
  `$HOME`, `~/.iii` or `~/.iii/lib` stopped a start (a group that other
  users share can write it, say), the text also said "Rebuild with
  --features embed-libkrunfw or place libkrunfw in ~/.iii/lib/", a fix that
  cannot help, since a release build embeds libkrunfw. That hint now follows
  only a missing libkrunfw. A build without the embed that finds no copy
  names the lookup's reason (a relative `III_LIBKRUNFW_PATH`, a refused
  `~/.iii/lib`) in place of "not embedded".
- **A refusal carries no backtrace.** Every S-code error of the adapter
  (`sandbox::*`, `fs::*`, `worker::*`, a refused request) reached the caller
  with a `stacktrace`: the SDK's backtrace of its own dispatch, not of the
  error, whatever `RUST_BACKTRACE` said. The error body is now only `code`
  (`invocation_failed`) and `message` (`handler error: {...}`), the same
  bytes as before. The backtrace stays on the adapter's span.
- **A sealed jail worker resolves a declared name.** glibc's `getaddrinfo`
  with no address family (Python's `urllib`, for example) sends its A and
  AAAA queries to the guest resolver in one `sendmmsg`. The jail's guest
  filter did not list it, so the call was EPERM and the name failed with
  EAI_AGAIN ("Temporary failure in name resolution"); the VM was not
  affected. The filter now allows `sendmmsg` and `recvmmsg`, batches of the
  `sendmsg` and `recvmsg` it already allowed. The network policy is the
  same: the adapter's stack still decides every flow. The filter is in the
  `iii-jail` launcher that the adapter embeds: no root step to run again.
- **A grant on an unsupported file system names its own remedy.** A folder
  or exact file on vfat/msdos, exFAT, cifs/smb/smb2, ntfs/ntfs3 or FUSE (or
  a writable exact file on overlayfs) is refused with S305, as before, but
  its `fix_note` was the boundary remedy: pick another boundary, open
  `/dev/kvm` or run the root step. None of these helps. The `fix_note` now
  says to put the granted folder or file on a file system with stable names
  and identities (ext4, xfs, btrfs or tmpfs, for example), still under the
  project root (or a host root), and names the refused ones. The code, the
  type and the message are the same. The `iii-jail` launcher is unchanged:
  no root step to run again.
- **A registry that stops answering no longer holds a pull.** The image
  pull's registry client had no connect or read timeout, so a connection that
  was open but sent nothing (an IPv6 TLS connection to Docker Hub in the
  smoke runs) held a `debian:bookworm-slim` pull for 2 to 8 minutes. A
  registry connection now has 15 s to connect (DNS, TCP and TLS) and a
  request 30 s of silence (from its send to the response head, then between
  two body chunks); a blob that keeps sending bytes has no time limit. The
  pull makes 3 attempts in all, a timed-out manifest pre-fetch counting as
  the first; a retry uses new connections. Each attempt fetches its pull
  token first, so a token server that does not answer then fails the
  attempt (oci-client dropped that error and went on without a token). When
  the last attempt times out, the pull fails with
  `registry <host> did not answer: <connect|read> timeout after <limit>`
  (`RegistryTimeout` in the error). Digest checks and the rootfs cache rules
  are unchanged.
- **A sealed workload's own output reaches the run's log.** Its stdout and
  stderr went to `/dev/null`, so a sealed worker that exited at start left
  only `Error: sealed run ended after its release` (and, in a jail, the
  launcher's exit status) in `compose logs` and `last_error`, never its own
  error. Now they go, merged in order, to the console log as `stdout`
  records of `worker::logs`: in a VM through a third, output-only console
  port (`iii.output`, write-only in the guest), in a jail through the
  launcher's stdout. The boot owner starts the copy before the backend and
  fails the start when it cannot; it copies the bytes to its stdout, waits
  at most 2 s after the reap for the last ones, and never parses them. Its
  trusted lines stay on its stderr. In a VM, PID 1 waits 200 ms after the
  workload ends, to give the VMM time to take the queued bytes before the VM
  ends.
  The readers are those of `worker::logs`, and the seal already opens
  `engine::log::*` to the workload, so the seal's reach does not change.
- **A sealed jail writes where a sealed VM writes.** A sealed VM's
  workload (uid 65534) got `EACCES` for a write outside `/workspace`,
  `/tmp` and `/dev/shm` (for example a store path relative to
  `III_COMPOSE_DIR`, a host path), while a jail's workload (uid 0 of its
  namespace) wrote it in the jail's private upper, where the data was lost
  at the end of the run. Both boundaries now bind `/workspace`, and
  `/var/tmp` when others can reach and write it, onto themselves and make the rest of
  the root, `/run`, `/dev` and `/sys` read-only before the release: a new
  file or folder there is `EROFS` ("Read-only file system") in both. The
  writable paths are `/workspace`, `/var/tmp`, `/tmp`, `/dev/shm` and the
  writable grants. A change for the VM too: another folder of the image that
  others can write (or that uid 65534 owns) is read-only now. The parent
  folder of an exact file is part of the root: an unlink or rename of the
  file and a new file beside it are `EROFS` in both (they were `EACCES` in a
  VM, and `EBUSY` or a private write in a jail).
- **A sealed workload that ends by itself keeps its final page.** A
  workload that exited after it registered with a code other than 0 (a
  crash, `exit 3`, SIGKILL, SIGABRT) had no final page: the adapter served
  one only after a stop or a boot owner exit 0, so `worker::seal-events`
  answered S300 and Compose marked the worker `FX_SEAL_LOST` (smoke case
  46). When its VMM or jail launcher ends by itself with a code, the boot
  owner now sends the refusals its journal holds that it did not send yet,
  then an end record on its private control stream (the exit code and the
  journal's end), then exits with that code. The manager keeps the final
  page of a boot owner's own exit, 0 too, only with a record of that same
  code, at the end of the pages read, and a clean EOF. A signal, an
  escalation, a provider loss, a journal that lost a record, a record of
  another code or cursor, or any frame after the record still has no final
  page (S300). The page keeps the 120 s window and holds no key or write
  claim. An exit 0 whose record the boot owner cannot send (its journal
  lost a record, or its manager is gone) becomes exit 1, with no final
  page. The control stream is private to the adapter's own binary: no
  contract or root step change.
- **A sealed worker's connect on a reused source port is not refused.** The
  guest kernel reuses a source port as soon as its own side of a connection
  is closed, while the network stack can still hold that connection's socket
  in TIME-WAIT (10 s). In TIME-WAIT smoltcp dropped the new SYN with no
  reply (no challenge ACK: a SYN without ACK is dropped in a synchronized
  state), so the guest waited for its SYN retry; once the socket was closed,
  until the next cleanup (at most 1 s), the stack answered the SYN with a
  RST, so connect failed with `ECONNREFUSED` on an allowed address, with no
  refusal in the seal journal (soak smoke case 92; a focused test on a jail
  saw 7 of 3 668 connects fail, at 7 connects per second). A guest that
  resets a connection whose server has not answered can reuse the port at
  once, and got the same RST. A SYN now first removes the socket of its own
  address pair when that socket is closed (its proxy stops, a pending dial
  too), or in TIME-WAIT with its proxy ended (so an upload still on its way
  to the server keeps it). TIME-WAIT sockets also counted
  against the limit of 256 connections, so a worker that opened more than
  256 short connections in 10 s got `ECONNREFUSED` for each new one; at the
  limit, such a finished connection now makes room. The seal policy and the
  routes are unchanged.
- **SQLite can read an exact file.** On both boundaries, an open of an exact
  file with `O_NOFOLLOW` or `O_NONBLOCK` failed with `EOPNOTSUPP`. SQLite
  sets `O_NOFOLLOW` on every open, so each call failed with "unable to open
  database file", reads too. Neither flag has an effect on a regular file,
  and both are now accepted. `O_APPEND`, `O_TRUNC`, `O_SYNC`, `O_DSYNC`,
  `O_DIRECT` and every other flag that reaches the mediator stay refused. A
  SQLite write with the default journal, and a read of a database in WAL
  mode, still fail: they need new files beside the database.

## 0.5.3

Sandbox contract 1.6: host folders in worker VMs. `adapter::info` advertises
`worker.mounts` in the overlay rootfs mode only.

### Added

- **`mounts` on `worker::build` and `worker::start`.** Each folder is mounted
  in the build VM, so `scripts.setup` and `scripts.install` can read it, and at
  every boot of the VM. Compose sends `<project>/worker-clients` read-only at
  `/worker-clients`, so `npm install ../../worker-clients/javascript` from
  `/workspace` works in the build and the client loads in the run. The image
  holds nothing of a mounted folder.
- **Checks.** The contract's `validate_mounts` (S001, the message names the
  item), the adapter's own guest folders `/mnt/host-src` and `/opt/iii`, at,
  under or above (S001), a `;` in `guest_path` (S001), a `guest_path` the
  kernel command line cannot carry (not printable ASCII, or a `"`) or a list
  over 11 KiB of it (S001), and the legacy mode (S001). Each `host_path` is
  made canonical before the host-roots check, so a symlink cannot lead out of
  the roots; outside them, missing, not a directory, or with a `:` or bytes
  that are not UTF-8, it is S501. A canonical `host_path` at or under
  Compose's state, which holds the project token, is S001 for every token: a
  part named `.iii` in any case, or a folder with the device and inode of a
  host root's `.iii`, its `compose/` or a namespace folder in that; a file
  there is S001 too. A source (`worker::prepare`,
  `worker::start`, `worker::build`, every kind) at or under Compose's state is
  S501 by the same rule, for every token, except a package directory Compose
  writes, `<host root>/.iii/workers/<container>`, matched through its root's
  `.iii` by identity, so a `.iii` that is a symlink to any folder counts: before,
  a binary source at `.iii` put `compose/<ns>/state.json` in the image. A source
  (S501) or mount (S001) whose folder holds a state folder under a name other
  than `.iii` (a `.iii` that is a symlink to `<project>/real`) is refused too. A
  writable folder needs the
  project token: with a scoped token it is S505 (`ScopeRefused`), so no VM
  writes into a build directory another VM records, before or after its start.
- **No symlink at boot.** The VM opens each folder with no symlink in any
  part (`openat2` with `RESOLVE_NO_SYMLINKS` on Linux, else a walk with
  `O_NOFOLLOW` at each part): a symlink put in place of the folder or a
  parent after the check fails the boot. iii-filesystem's
  `PassthroughFsBuilder` gets `refuse_root_symlinks`, and `virtual_init`,
  off for a worker's folder: a real `init.krun` there is a plain file to
  every operation.
- **Read-only on the host.** A `read_only` folder is served by the source
  share's backend: every change gets EROFS from the host, whatever the guest
  mounts, and `.iii` stays hidden. The source share and each read-only folder
  also hide Compose's state under any name, by device and inode: each host
  root's `.iii` (resolved), its `compose/` and each namespace folder, taken at
  boot from `__vm-boot --compose-state`, in lookups and both listings, and an
  open by inode number is ENOENT. A plain listing looks up each folder it
  shows, so a bind mount of `.iii` is matched too, though the listing gives
  the inode of the folder under the mount. A writable folder gets the same
  backend, writable, in place of msb_krun's own share: mknod, extended
  attributes, fallocate and copy_file_range get ENOSYS there. A worker's folder follows
  its own `read_only`, also when it is the worker's source folder.

### Changed

- The source share (`/mnt/host-src`) answers a change with EROFS, where it
  answered ENOSYS.

## 0.5.2

Sandbox contract 1.5: the network policy of a sandbox, and the record of what
its guest tries to reach. `adapter::info` advertises `network.policy` in both
rootfs modes.

### Added

- **`network::set`.** Sets the policy of a sandbox created with
  `network: true` (S001 for any other): `allow` lets everything through;
  `observe` refuses every connection but `open_ports` of the host, and answers
  each `A` query with an address in 198.18.0.0/15 (any other query gets an
  empty answer), so no query leaves the host and the guest goes on to connect.
  As before, a UDP datagram to port 53 of any address goes to the sandbox's
  resolver. `forwards` send a TCP destination (a name
  the guest resolves, or an IPv4 address, and a port) to a port on the host's
  loopback, in both modes. A new policy applies to connections that start
  after it.
- **`network::events`.** From the first `network::set` on, each DNS query, TCP
  connection and UDP flow of the guest (one UDP event per destination and
  second), with the name it looked up, the address and port, `host` or
  `outside`, and `allowed`, `refused` or `forwarded`. Events are numbered from
  1; `after` reads only newer ones. A sandbox keeps 50,000 events; `dropped`
  counts the ones past that.

## 0.5.0

Sandbox contract 1.4: binary packages in VMs, a build's `base_image`, and a
`worker::destroy` that keeps the VM's data unless asked to `prune`. The S-codes
are those of 0.4.x. 0.4.1 to 0.4.3 were published from `main` with contract
1.3; 0.5.0 includes them (0.4.3's `worker::logs` writer that connects at once).

### Added

- **Binary packages in VMs.** A `Binary` source names the directory where
  Compose put a binary package's Linux build and its `executable`.
  `worker::build` needs a `base_image` for it (S001 without one), copies the
  package into the image and runs its `scripts.install` when it ships a
  manifest; a start of the build runs the executable from `/workspace`. A
  binary package boots only a build (S501 on `worker::prepare`, or a start
  without `build`). Its `executable` is S501 with a `.` component or as
  `init.krun` at the package root, the guest init's name, which the build's
  copy leaves out; the build fails (S507) when its scripts leave the executable
  no executable regular file. `III_BUNDLE_WORKERS_DISABLED=1` refuses bundle
  sources only, not binary packages. `adapter::info` advertises
  `worker.binary` in the overlay mode.
- **A build's `base_image`.** `worker::build` takes a `base_image` that overrides
  the manifest's `runtime.base_image` for every source; a local worker's
  manifest may then leave it out.
- **`worker::destroy` keeps the data.** Without `prune`, a destroy removes the
  VM's runtime state and its build-dir record, which frees its build directory,
  keeps its data disk and the pre-build copies, and keeps or writes the seal; a
  VM with no data goes whole, seal included. It first moves the disk of a start
  without `build`, or a legacy rootfs clone, to the next free pre-build name,
  so it never deletes what a guest wrote (but for a legacy `root/` with neither
  `bin` nor `usr`, see the README's Known limits). A later start with `build` of the
  same `state_key` boots on the kept data disk; a start without `build` begins
  with a new disk, and what the previous one held stays under the pre-build
  names. The reply lists what stayed in `kept`; `destroyed` is false when only
  data was there. `prune: true` removes everything, as 0.4.x did.
  `adapter::info` advertises `worker.prune` in the overlay mode, with
  `worker.build`; the legacy mode keeps the data the same way without
  advertising it, so a caller that wants the data gone sends `prune: true`.

### Fixed

- **A build publishes its image without a stale id.** `worker::build` flushes
  the new image to disk, removes `<output_dir>/image.id`, renames the new
  `image.erofs` into place and renames the new `image.id` last, flushing the
  directory between the steps. A crash, a failed flush or a failed rename
  between the two renames leaves an image without an id, which `worker::start`
  refuses with S508 until the next build. 0.4.x renamed the image beside the
  previous build's id, and a start accepted that pair. A filesystem that cannot
  flush a directory gets a warning, as in 0.4.x, not a failed build; there a
  crash keeps this guarantee only if the filesystem persists directory updates
  in order, and can otherwise leave the previous id beside the new image.
- **A scoped token no longer writes or boots another VM's build directory.**
  A VM's build directory is the last `output_dir` (`worker::build`) or
  `build_dir` (`worker::start`) its scoped token presented, recorded in
  `~/.iii/sandbox/workers/<vm_id>/build-dir` with a MAC of the project token.
  On a directory another VM of the same project token recorded, a scoped token
  gets S505 before anything is written there, and before anything is created
  there but a second spelling of a recorded directory that did not exist yet,
  which the build creates, empty, and then refuses: the token Compose
  hands container A can no longer replace, or boot, the `image.erofs` and
  `image.id` in a directory container B's VM recorded. The message names B's
  record and the way out (destroy that VM, or delete that file). Presenting
  another directory moves the VM there and releases the old one; a second
  spelling of a recorded directory (same device and inode) is still its VM's;
  `worker::destroy` deletes the VM's record; the project token is not checked.
  The check reads no directory name. A build creates its `output_dir` one
  component at a time through no symlink, so a link put in its path since the
  check is S501 and creates nothing outside the host roots.

### Release

Publish this release with the exact version `0.5.0`, never as a patch bump of
0.4.3: the bytes say 0.5.0 and contract 1.4, and a 0.4.x version would reach
Compose installs pinned to `^0.4` (contract 1.3), which send no `prune`, so
their `compose::remove` would keep the data. The caret range is the only guard.

### Upgrading from 0.4.x

Each VM records its build directory on its next scoped build or start. A caller
that wants 0.4.x's `worker::destroy`, which removed the data disk too, sends
`prune: true`; without it the data stays.

### Known limits

- A scoped token takes any directory that no VM of the same project token has
  recorded now: the directory of a destroyed VM whose build directory stayed,
  the new path after a move until its container builds or starts, every build
  directory of another Compose namespace (a container's build directory sits
  beside the compose file in every namespace, and records count only under
  their own token), and, on a filesystem that cannot flush a directory, a
  record a power failure lost.
- A VM whose `state_key` changes while its project token survives leaves its
  record behind: the same `state.json` through another spelling of
  `III_COMPOSE_STATE_DIR`, or state moved or copied with its token to another
  `III_COMPOSE_STATE_DIR`, while the compose file, and so the container's build
  directory, stays where it is. The new VM then gets S505 on its own build
  directory until the old VM is destroyed or its `build-dir` deleted, as the
  message says. Moving or copying the whole project changes the build
  directory too, and nothing gets S505; a new state directory brings a new
  token, and the old records stop counting.
- Where the filesystem cannot lock a directory (NFS), claims are serialized
  within one adapter process only, with a warning.
- Publishing assumes one writer per `output_dir` at a time; two namespaces
  building one container at once are not serialized.
