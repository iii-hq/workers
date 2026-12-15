# R7 platform qualification

## What can be checked offline

From the repository root, run `python3 -I -B -m unittest discover -s .github/scripts/tests -p 'test_r7_*.py'` with system PyYAML available. These checks cover plan selection, workflow structure and guard, control frames, exact receipts, original-file comparisons, transcript rejection and simulated cleanup. They do not boot a guest, mount a filesystem or establish runner isolation. No real acceptance case was executed as part of this preparation.

The reviewed base supplies the provisioner. The event head supplies candidate sources, not provisioning policy. Both checkouts disable credential persistence. Treat candidate builds and test binaries as untrusted; privileged setup is not a role for candidate scripts. Neither PR output nor worker requests choose host paths or the qualification case.

## Image bootstrap

The root controller authenticates a Noble `minbase` with the Ubuntu archive keyring, then installs the fixed scenario package set via APT inside that new root. Package services are suppressed and both APT consistency and `dpkg --audit` must pass before the dependency or candidate units start. `qualify.sh --package-plan live-folder` (or `exact-files`) prints only the planned names and is safe to test offline. A package-phase failure is a provisioning failure: **no worker acceptance is established**. A bootstrap log's last suspected package is not itself a root-cause diagnosis.

## Interpreting a failure after bootstrap

`R7 image stage: package database clean` only establishes package readiness. The base controller prints static start/completion labels per transient unit. A nonzero unit status includes a fixed phase label when known (for example, `checkout-fetch`, `guest-init-build`, `ready-frame-header` or `cleanup-witness`); an unknown status is `unclassified`, never success. Labels identify the operation that did not finish, not a root-cause diagnosis. Unit stdout/stderr and the candidate's transcript, paths, and payloads are not published. A diagnostic phase cannot issue a receipt or satisfy the verifier. Host setup/retirement failures are also labeled separately.

At startup the verifier first sends `start-command`, then reads a bounded `ready-frame-header` and `ready-frame-body`, checks `ready-receipt-identity`, and captures the kernel `ready-cgroup-witness`. A header failure means no valid length was received; it cannot distinguish a failed manager from a lost harness connection or a deadline. A cgroup-witness failure means the receipt matched, not that a running sealed instance was independently confirmed. No candidate logs are read for diagnostics.

## Independent namespace prerequisite control

Before building or importing the candidate, the base compiles `ns-reference.c` as `r7deps` in the offline peer unit. The controller installs the root-owned reference at the then-empty executable paths in the disposable image. It runs it as `r7accept` in `r7-accept.service` with the same root, private mount setup, device policy, identity drop and loaded profiles as the later candidate. The reference creates no VM, FUSE mount, TAP, worker, broker or guest. No capabilities, profile transitions or sysctls are added. The build does not receive the acceptance-only device binds. The reference unit must retire and its binaries and marker must be removed before candidate artifacts can be imported with exclusive creation.

The reference enters via the same isolated Python interpreter, harness path and adapter path; its final exec uses `/proc/self/exe` on x86-64, or the fixed launcher by FD on ARM64, with no-new-privileges set before exec. It compares only its own effective profile with the expected name (or records that AppArmor was inactive). As the non-root test user it attempts the backend's combined namespace operation, denies setgroups, writes the single-entry UID and GID maps for its own IDs, and verifies their contents. It exits without running anything inside the new namespace. Only fixed profile/NNP/phase categories are printed. A passing reference requires the expected terminal status and its exact fixed record written after map readback. Negative namespace/map observations also require a matching record; the controller never prints its raw contents. An unexpected profile or missing marker is never a pass.

When AppArmor is active, `expected` still means the exact profile name with the previously accepted mode or no suffix. `expected-component` means the rendered label contains the whole name in a namespace-qualified or stacked component. `bare-unconfined` means the entire rendered label is the literal `unconfined`; this names an observed spelling, not proof of the underlying policy. Both remain failures even if the maps complete. `different` covers other readable labels and `unreadable` means the attribute could not be read. Only the fixed category leaves the reference, never the raw label. A profile mismatch does not establish why the `setgroups` proc-file operation failed.

The control measures the reference process in the disposable runner, not the historical failing process. It does not reproduce the candidate's embedded launcher selection, resource leaf, private descriptors, install gate, FUSE or workload. A namespace or map failure localizes the first operation not completed; it does not identify an errno, a particular flag or the security module responsible. After safe reference retirement the real qualification still runs, regardless of the reference verdict. Both must pass; failure to retire or remove the reference aborts before the candidate. A positive reference alone is never a sealed worker receipt.

## Trusted evidence and consumer interface

The base builds `peer.c` with the distribution's static musl compiler as `r7deps` **before** the candidate build. The same isolated account prepares the two pinned Python release inputs for the live publisher, without dependency resolution or PEP 517 build isolation. It has no candidate checkout. Python modules are mounted read-only only in the acceptance namespace. The root controller does not run pip or import them. The separately confined `r7build` lists the one expected test; its whole unit must exit and its cgroup disappear before the acceptance runtime/project is created. `r7accept` runs the actual test once. The only candidate artifacts imported by the controller are the adapter, harness and jail launcher, never a candidate verifier or peer.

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

In **one update** to #2229, replace the old qualification workflow with a same-repository `pull_request` caller whose job uses `uses: iii-hq/workers/.github/workflows/_r7-platform-qualification.yml@<full reviewed squash SHA>`. Replace the placeholder with the actual reviewed 40-hex squash commit on `feat/effects`; do not keep the old jobs alongside it. The base must contain the reviewed provisioner. No inputs, forwarded secrets or permission increase; use `contents: read`. Do not use a local `./` reference, a moving branch, a fork, `pull_request_target`, or a `workflow_dispatch` dependent on `main`.

## Acceptance evidence for #2229

1. Using authenticated GitHub Actions metadata in `iii-hq/workers`, record the PR number, event, run ID and **attempt**. Inspect `GET /repos/iii-hq/workers/actions/runs/{run_id}/attempts/{attempt_number}`. Match the run's PR association and event-time base/head repositories, refs and SHAs to the intended revision (`feat/effects` and `feat/fx-seal-lifecycle`). Do not substitute today's branch tips or the synthetic merge commit for either checkout.
2. In that attempt's `referenced_workflows`, verify the repository **and** path `iii-hq/workers/.github/workflows/_r7-platform-qualification.yml` and the resolved `sha` against the reviewed squash SHA. Check that the caller at the tested revision pins that literal SHA. A green check or a similarly named local workflow does not identify its implementation.
3. Inspect **all pages** of `GET /repos/iii-hq/workers/actions/runs/{run_id}/attempts/{attempt_number}/jobs` and the corresponding logs. Tie each job to the pinned reusable call, its checkout revisions and its completed qualification step. Check actual execution and success of the selected test, not the job label alone:

   | Job | Platform | Required Rust test (under `worker_vm::sealed_start::platform_tests::`) |
   | --- | --- | --- |
   | Live notas/* (KVM) | x86_64 | `selected_managed_live_folder` |
   | Live notas/* (jail) | aarch64 | `selected_managed_live_folder` |
   | Exact files (KVM) | x86_64 | `selected_managed_exact_files` |

   Missing binary/test, zero tests, skipped/cancelled jobs, mismatched SHAs or ambiguous provenance are not acceptance. The exact-files harness must land in #2229; another scenario cannot stand in for it. Record run/attempt, job IDs, revisions, selected tests and results together; do not combine green jobs from different attempts.

This workflow's controls apply **only inside its trusted jobs**. They do not confer trust on other workflows, candidate-produced output or unrelated checks on the PR.
