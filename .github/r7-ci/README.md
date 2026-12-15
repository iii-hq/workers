# R7 platform qualification

## What can be checked offline

From the repository root, run `python3 -I -B -m unittest discover -s .github/scripts/tests -p 'test_r7_*.py'` with system PyYAML available. These checks cover plan selection, the two-job workflow structure and guard, the controller order, the root-step unit, the expected root-step effects, control verdicts, control frames, exact receipts, original-file comparisons, transcript rejection and simulated cleanup. They do not boot a guest, mount a filesystem or establish runner isolation. No real acceptance case was executed as part of this preparation.

The reviewed base supplies the provisioner. The event head supplies candidate sources, not provisioning policy. Each job fetches its commits anonymously with `git fetch --depth=1` and checks them with `rev-parse`: no `actions/checkout`, no post step, no token in git config. Treat candidate builds and test binaries as untrusted; the only candidate code that runs as root is the product root step (below). Neither PR output nor worker requests choose host paths or the qualification case.

## Image bootstrap

The root controller authenticates a Noble `minbase` with the Ubuntu archive keyring, then installs the fixed scenario package set via APT inside that new root. Package services are suppressed and both APT consistency and `dpkg --audit` must pass before the dependency or candidate units start. `qualify.sh --package-plan live-folder` (or `exact-files`) prints only the planned names and is safe to test offline. A package-phase failure is a provisioning failure: **no worker acceptance is established**. A bootstrap log's last suspected package is not itself a root-cause diagnosis.

## Interpreting a failure after bootstrap

`R7 image stage: package database clean` only establishes package readiness. The base controller prints static start/completion labels per transient unit. A nonzero unit status includes a fixed phase label when known (for example, `checkout-fetch`, `guest-init-build`, `ready-frame-header` or `cleanup-witness`); an unknown status is `unclassified`, never success. Labels identify the operation that did not finish, not a root-cause diagnosis. Unit stdout/stderr and the candidate's transcript, paths, and payloads are not published. A diagnostic phase cannot issue a receipt or satisfy the verifier. Host setup/retirement failures are also labeled separately.

At startup the verifier first sends `start-command`, then reads a bounded `ready-frame-header` and `ready-frame-body`, checks `ready-receipt-identity`, and captures the kernel `ready-cgroup-witness`. A header failure means no valid length was received; it cannot distinguish a failed manager from a lost harness connection or a deadline. A cgroup-witness failure means the receipt matched, not that a running sealed instance was independently confirmed. No candidate logs are read for diagnostics.

## Topology: exclusivity per VM

```
caller (pull_request; pin = reviewed squash SHA; no secrets, no with:)
└─ _r7-platform-qualification.yml                      permissions: {}
   reference  x3, fresh VM: guard → fetch base → tighten → image → build BASE launcher
              → import → S0 → controls before → baseline → BASE root step → new-unit scan
              → effects → NC9 → controls after → survivor scan → new-unit scan → S2 → end
   candidate  x3, fresh VM, needs: reference: guard → fetch base+head → tighten → image
              → peer/deps → build HEAD → import → S0 → controls before → baseline → HEAD root step
              → new-unit scan → effects → NC9 → controls after → ONE acceptance run → survivor scan
              → new-unit scan → S2 → end
   GitHub deletes each VM after its job (last cleanup)
```

Each run has its own disposable VM. No job holds a write token, reads an artifact, a cache or another job's output; only the reference result crosses, through `needs` with the default `success()`. A failed, cancelled or skipped reference leg skips every candidate leg. There is no `uses:` step (so no post step), no `if:` and no `continue-on-error`. The controller is one `run:` step, the last one, as root with `set -euo pipefail`. Every check stops the job at once; the `EXIT` trap prints only a fixed phase label. The grant is never unloaded or uninstalled: an unload is not proof of retirement and can widen the authority of a survivor. The only policy the controller loads or removes is NC9's own namespace, which confines nothing. The grant lives until GitHub deletes the VM.

## The product root step and its effects (`grant.sh`)

1. **Tighten.** Require AppArmor on and `kernel.apparmor_restrict_unprivileged_userns = 1`, write `1` to `kernel.apparmor_restrict_unprivileged_unconfined` and read it back. A missing file stops the job. This closes change_profile/onexec for unconfined tasks, so exec of the attached path is the only way to a grant; exec attachment does not change, so a pass here implies a pass on stock settings.
2. **S0.** After the import: every loaded profile in every policy namespace, nested namespaces and child profiles included (label, mode, `raw_sha256`), and every namespace, `/proc/sys/kernel/apparmor_*`, `/proc/sys/user/*`, `/sys/module/apparmor/parameters/*`, and type, owner, mode, link count, and the sha256 of a file or the target of a symbolic link, of everything under `/usr/local/libexec` and `/etc/apparmor.d`. Names and targets are shell-quoted, so each entry is one line.
3. **Controls before** (below).
4. **Root step.** Before it, the controller stops the host timers and records a baseline: every cgroup, and the transient units and runtime drop-ins under `/run/systemd`. Then `<adapter folder>/iii-jail install` (`/opt/r7-qualification/adapter/iii-jail`, the imported launcher of the job's build) runs as UID 0 in `r7-root-step.service`, `env -i`, 60 s, with the whole cgroup killed at the end. The candidate job runs the head's own command here (owner decision Q2).
   - **Bounded by the unit.** File system writes: only `/usr/local/libexec`, `/etc/apparmor.d` and the AppArmor policy interface (`ProtectSystem=strict`, `ProtectKernelTunables=`, `ProtectControlGroups=`; home folders, `/dev/shm` and `/dev/mqueue` hidden; private `/tmp`). Privilege: `CapabilityBoundingSet=CAP_MAC_ADMIN`, `NoNewPrivileges`, no set-ID files. It cannot create a socket of any address family (an empty `RestrictAddressFamilies=` allow-list, the transient form of `none`; private network; `socketpair()` connects only its own processes, and io_uring is blocked with `@aio`), and the PID 1, D-Bus, udev and container sockets are inaccessible, so it cannot start, stop or change a unit or reach a daemon. No signal (`kill`, `tkill`, `tgkill`, `rt_sigqueueinfo`, `rt_tgsigqueueinfo`, `pidfd_send_signal` return `EPERM`; UID 0 could otherwise signal PID 1 without `CAP_KILL`). No cgroup move, namespace, mount, module, ptrace, raw I/O, clock, hostname or kernel log access; private devices and IPC.
   - **Not bounded by the unit.** With `CAP_MAC_ADMIN` it can load, replace or remove any AppArmor policy in any namespace, and it can change anything in the two folders. It can read files that UID 0 can read without `CAP_DAC_OVERRIDE`, outside the hidden folders; it has no socket to send them. It sees other UID 0 processes (systemd 255 has no `PrivatePIDs=`) and can write their `/proc` files that need no capability, such as a higher `oom_score_adj`; that can make the job fail, not pass. The checks find every lasting change (step 5, step 7); they do not see a change that the step makes and undoes before it ends, such as a profile loaded and removed again, which can apply to other host processes that exec in those 60 s.
   - **Not yet run live.** These settings, and `ProtectKernelTunables=` with the nested writable `/sys/kernel/security/apparmor`, were checked offline only; the first run with a policy load is the next #2229 qualification. If systemd or the load refuses any of them, the root step fails and the job fails; no setting is dropped on its own. `PrivateUsers=` is not used: it is not compatible, because a policy load needs `CAP_MAC_ADMIN` in the initial user namespace.
   - **After it.** No task may be in a cgroup that was not in the baseline, of any UID, and no transient unit or runtime drop-in may be new. A failed scan names what it found, at most 40 lines (`R7 new since the baseline: …`): per task its cgroup path, PID, real/effective UID and `comm`; per entry its kind and unit name; shell-quoted, so a name cannot start a log line. It never reads a command line or an environment.
5. **Effects.** S1 must equal S0 plus exactly the reviewed constants of `grant.sh`. Reference (base): profile `iii-jail (unconfined)`, `/etc/apparmor.d/iii-jail`, `/usr/local/libexec/iii/iii-jail`. Candidate (head): the same plus `iii-sealed-vmm (unconfined)`, `/etc/apparmor.d/iii-sealed-vmm` and `/usr/local/libexec/iii/iii-sealed-vmm`. Each profile's `raw_sha256` equals the controller's own compile-only output (`apparmor_parser -S`) of the reviewed text, because the 7.0 kernel shows `<unknown>` as a path attachment. Each profile file equals that text. Each installed file is root:root 0755, one link, with the sha256 of the adapter-folder launcher. No `local/*` file, no other profile, namespace, file, link target, sysctl or parameter changes. On a mismatch only fixed counts per section are printed. NC9 (stage `effects-control`) then proves on this kernel that the check sees a profile in a new child namespace.
6. **Controls after**, then (candidate) **one acceptance run** with the two installed files bound read-only at their own paths, then a host-wide scan that must find no task of `r7accept`, `r7build` or `r7deps` (on a failure each task is named: PID, thread, the four UIDs, `comm` and cgroup, as `R7 survivor: …`), and the baseline scan of step 4 again.
7. **S2.** After the last unit, the inventory of step 2 again; it must equal S1, so no control and no acceptance step changed a profile, a namespace, a knob or a file in the two folders.

## Controls

Only trusted bytes run in a control. `F` is `ns-reference.c`, built statically as `r7deps` in the offline peer unit before any candidate step. Each control runs F once as `r7accept` in `r7-control.service`, with the acceptance unit's image root, devices and private network, and with no-new-privileges set before the exec under test. F first requires its identity: `r7accept`, only its own group, no-new-privileges, the `r7-control.service` cgroup and empty inheritable, permitted, effective and ambient capability sets (status 51 otherwise). The unit has an empty `CapabilityBoundingSet=`: in a `User=` unit with seccomp settings, systemd keeps `CAP_SYS_ADMIN` and `CAP_SETPCAP` inheritable unless the bounding set lacks them (the acceptance run clears them with `setpriv --inh-caps=-all`). A new user namespace starts with a full bounding set, so the namespace steps are the same. F reads its own AppArmor label, then tries the backend's namespace set (`jail`: user, mount, network, PID, IPC, UTS; `vmm`: user, mount, network, IPC, UTS, cgroup), denies setgroups and maps only its own IDs. It never runs anything inside the namespaces. Its status is a fixed label category plus the first step not done; a result counts only with the matching `R7N1` record written from inside F.

| # | When | F at | Expected |
|---|---|---|---|
| NC1 | before | neutral `/infra/ns-reference` | label `unconfined`, userns refused |
| NC2, NC2v | before | bound at `/usr/local/libexec/iii/iii-jail`, `…/iii-sealed-vmm` | label `unconfined`, userns refused |
| NC7a (reference) | before | the base launcher's `probe --dir` from `/infra/iii-jail` | non-zero, first stderr line starts `iii-jail: unshare(…): ` or `iii-jail: write /proc/self/setgroups: ` |
| PC3 | after | bound at the jail path | label `iii-jail`, all maps written |
| PC3v (candidate) | after | bound at the VMM helper path, `vmm` set | label `iii-sealed-vmm`, all maps written |
| NC2w (reference) | after | bound at the VMM helper path | label `unconfined`, userns refused (the base grants no second path) |
| NC4 | after | neutral | as NC1: the root step relaxed nothing beyond its paths |
| NC5 | after | neutral, writes `exec iii-jail` to its `attr/exec`, then execs itself | the change or its exec is refused, or userns is refused under any label |
| NC6 | after | a trusted `sleep` as `r7accept` | the survivor scan finds it, then nothing once its unit is gone |
| NC7b, NC7c (reference) | after | the base probe from `/infra/iii-jail`; from the installed path | as NC7a; exit 0 |
| NC8 (reference, x86) | after | bound at `/infra/adapter`, `vmm` set | label `unconfined`, userns refused: trusted evidence that the adapter path has no grant |
| NC9 (both roles, stage `effects-control`) | after S1 | the controller makes namespace `r7-nc9` and loads `:r7-nc9:r7-nc9-dummy` (no attachment), runs the step 5 check, removes the namespace and takes the inventory again | the check fails with exactly `namespace=1 profile=1 value=0 tree=0`, and the inventory after the removal equals S1; else the job fails |

Candidate output, a candidate probe, a start code or a profile name from the candidate is never a control.

## Trusted evidence and consumer interface

The base builds `peer.c` with the distribution's static musl compiler as `r7deps` **before** the candidate build. The same isolated account prepares the two pinned Python release inputs for the live publisher, without dependency resolution or PEP 517 build isolation. It has no candidate checkout. Python modules are mounted read-only only in the acceptance namespace. The root controller does not run pip or import them. The separately confined `r7build` lists the one expected test; its whole unit must exit and its cgroup disappear before the acceptance runtime/project is created. `r7accept` runs the actual test once. The only candidate artifacts imported by the controller are the adapter and harness (into the image) and the adapter and launcher (into the host adapter folder `/opt/r7-qualification/adapter/`, root, 0555), never a candidate verifier or peer. Each import prints its sha256 (audit only).

The base-owned, unprivileged verifier drives an ephemeral allow-listener and checks that the deny-listener received nothing. It sends a fresh challenge after a ready receipt with the expected boundary, seal, state-key-derived VM ID and nonzero instance. On live lanes it opens the actual new FUSE placement, publishes January, waits for the trusted peer to read it, then publishes February on the same connection. It rechecks the note contents and closes its publisher FDs before stop. On the exact lane it retains the original A/B descriptors: after initial reads it replaces B by name and requires a positional write and read-back of more than 2 MiB to affect only the original B. The replacement, RO file and known sibling must stay unchanged. It checks an active, unique kernel cgroup at ready and before stop, retains its identity and pidfds, and requires that leaf and the captured processes to be gone after the exact-instance stop receipt. The peer connection must close. Libtest output and a zero exit are additional checks, never the source of the verdict. This is functional evidence against the reviewed implementation, not cryptographic attestation of arbitrary host code.

`R7_EVIDENCE_FD` is a host-test-only, preconnected Unix socket, never a worker credential. Records are a big-endian u32 length followed by a JSON object (at most 4096 bytes of **test metadata**). The verifier sends `prepare` (`v=1`, `scenario`, `state_key`, `seal_id`, `allow_port`, `deny_port`, disposable canary `label`). The harness uses the real admission/manager, replies `placement` (live only: `name` is the direct publisher basename), waits for `start`, then forwards the actual `started` receipt (`boundary`, `run`). Use the trusted peer as `sealed-peer`, with `ALLOW_PORT`, `DENY_PORT` and either `LIVE_NOTES=<label>` or `EXACT_FILES=1`. The exact profile maps physical `a` RO and `b` RW to `/data/a` and `/data/b`; `sibling` is not granted. The harness waits for `stop` (`vm_id`, `instance`), stops that instance through the manager, drains its session and forwards `stopped` (`vm_id`, `instance`, `state`, `exit_code`, `signal`). The verifier sends `verified` only after its own observations pass. The harness must neither generate the verdict nor receive the file challenges on this control lane. No ready/stop receipt is synthesized from test output, absence of a test, a PID or a timeout.

On the exact lane, `R7_EXACT_PROJECT_ROOT` and `R7_EXACT_PROJECT_FD` originate in the base supervisor before starting candidate code; its independent held directory descriptor must be adopted by the real host-side manager as a provisioning input, never reopened from a worker-supplied label or sent to the VMM. A consumer missing this contract must fail. Neither introducing this prerequisite nor unit-testing the verifier certifies #2229.

### Private negative startup report (optional)

Only after `start` and instead of `started`, the host harness may send exactly `{"stage":"start-failed","code":1}` on the existing `R7_EVIDENCE_FD`. `code` is a JSON integer from 1 to 24, not a process exit status. No text, paths, errno, logs, payloads or additional fields. The connection already belongs to one attempt; this message must not be routed to a worker or a public API. Older consumers need not send it. A missing or invalid frame fails as before.

This message **always fails the run**. The base translates a recognized code to exit status `89 + code` and the fixed `reported-*` label in `diagnostics.sh`. These are hints from the candidate, not independent observations. `reported-unclassified` (24) is for a known refusal without a more specific category; invalid codes do not select a label. Neither a report nor its absence certifies launch, permissions, cleanup, or even that the reported operation ran. The harness must still perform its usual cancellation and cleanup; it must not rely on the verifier keeping it alive after a terminal message. Successful runs still require the full ready/peer/effects/stop/cleanup sequence and an exact successful test.

| Codes | Categories, in order |
|---|---|
| 1–6 | manager request, authorization, source admission, file grant, folder enrollment, boundary selection |
| 7–12 | generation reservation, build admission, staging, private handoff, process spawn, backend install |
| 13–18 | release, manager transport, receipt mismatch, boot assets, cgroup placement, namespace setup |
| 19–24 | private mounts, network setup, VMM setup, guest install, lifeline loss, unclassified |

## Required consumer change after merge

In **one push** to #2229, change only the pin in `.github/workflows/r7-live-folder.yml`: `uses: iii-hq/workers/.github/workflows/_r7-platform-qualification.yml@<full reviewed squash SHA>`, the actual 40-hex squash commit on `feat/effects`. The caller passes no `with:` and no `secrets:`, and grants no more than `contents: read` (this workflow drops it to none). Do not use a local `./` reference, a moving branch, a fork, `pull_request_target`, or a `workflow_dispatch` dependent on `main`. Do not rerun unchanged code.

## Acceptance evidence for #2229

1. Using authenticated GitHub Actions metadata in `iii-hq/workers`, record the PR number, event, run ID and **attempt**. Inspect `GET /repos/iii-hq/workers/actions/runs/{run_id}/attempts/{attempt_number}`. Match the run's PR association and event-time base/head repositories, refs and SHAs to the intended revision (`feat/effects` and `feat/fx-seal-lifecycle`). Do not substitute today's branch tips or the synthetic merge commit for either fetch.
2. In that attempt's `referenced_workflows`, verify the repository **and** path `iii-hq/workers/.github/workflows/_r7-platform-qualification.yml` and the resolved `sha` against the reviewed squash SHA. Check that the caller at the tested revision pins that literal SHA and passes no `secrets:` or `with:`. A green check or a similarly named local workflow does not identify its implementation.
3. Inspect **all pages** of `GET /repos/iii-hq/workers/actions/runs/{run_id}/attempts/{attempt_number}/jobs` and the logs. The evidence is the **six jobs of one attempt**: three `Reference:` and three `Candidate:` legs, all successful. In each candidate log, check the root step effects line, every control line with `passed=true`, the actual execution and success of the selected test, `R7 survivors after the last unit: 0`, `R7 after the last unit: tasks in new cgroups=0; new transient units=0` and `R7 effects after the last unit: unchanged`:

   | Job | Platform | Required Rust test (under `worker_vm::sealed_start::platform_tests::`) |
   | --- | --- | --- |
   | Live notas/* (KVM) | x86_64 | `selected_managed_live_folder` |
   | Live notas/* (jail) | aarch64 | `selected_managed_live_folder` |
   | Exact files (KVM) | x86_64 | `selected_managed_exact_files` |

   Missing binary/test, zero tests, skipped/cancelled jobs, mismatched SHAs or ambiguous provenance are not acceptance. The exact-files harness must land in #2229; another scenario cannot stand in for it. Record run/attempt, job IDs, revisions, selected tests and results together; do not combine green jobs from different attempts.

This workflow's controls apply **only inside its trusted jobs**. They do not confer trust on other workflows, candidate-produced output or unrelated checks on the PR.
