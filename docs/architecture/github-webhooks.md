# Event-driven pull request monitoring

## Boundaries

GitHub monitoring uses three independently reusable worker surfaces:

1. `tunnel` owns `cloudflared` processes and expiring consumer leases. It
   exposes only operator-configured local targets, not arbitrary caller URLs.
2. `http` owns HTTP ingress. Its optional webhook listener serves only routes
   explicitly registered with `public_webhook: true`. The ordinary listener,
   Console, and engine WebSocket must never be used as the public origin.
3. `github` owns repository hooks, signature verification, PR correlation,
   persistent watches, notification delivery, and cleanup.

Worker calls and observer deliveries are routed through the engine. No worker
calls another worker directly. The tunnel's HTTP forwarding is transport, not
an alternative worker RPC surface.

Webhooks are disabled by default, and `github::pr::watch` works without them
(next section). Persistent PR monitoring currently requires Unix; on other
platforms it fails closed.
The tunnel and HTTP listener must share a network namespace because the tunnel
only accepts explicitly configured loopback origins. Merely starting
or collecting the interfaces of these workers must not open a tunnel or create
repository hooks. Existing one-shot GitHub functions remain available.

## Watching without webhooks

An engine on a private network has no public address, and most people have no
admin rights on the repositories they contribute to. So with
`webhooks.enabled: false` the worker looks at GitHub itself, through `gh`:

- **One path.** A look (`src/webhooks/poll/read.rs`) compares the pull request
  with the stored state and writes the deliveries a webhook would have sent.
  They go through the same normalization, notification policies and outbox. The
  watch's progress and its notifications are committed in one transaction.
- **When.** The ten-second maintenance tick asks whether a look is due: a whole
  one after two minutes, one at the state and the checks after 30 seconds while
  any run (`poll/clock.rs`). Both stretch as the login's hourly GraphQL points
  go. After a refusal the next look waits 2, 4, 8, then 15 minutes.
- **For whom.** Only watches with an observer. One request holds up to 20 pull
  requests. When GitHub gives up on a request, it is asked again in halves, so
  that one heavy pull request does not stop the others.
- **What is news.** Comments and reviews by their time and, within one second,
  their id; checks by their identity and state. The first look is the baseline.
- **Issues** (`github::issue::watch`, `issues.rs`, `poll/issue.rs`) are always
  looked at, also with webhooks: the hooks bring pull requests only, and more
  events would change every hook already installed. Watches, digests, held news
  and ends are shared; an issue watch holds no hook and no tunnel lease.
- **Storage** opens with the first `github::pr::watch`, or at startup when a
  previous process left watches behind. A plain start opens nothing, and no
  route, hook or tunnel lease is ever made.

`webhooks.enabled` is read at startup and decides for all watches of the
process; `via` in every answer names the one in use. Watches carry over when it
changes. Without webhooks a watch can last 90 days, with them 30, as long as a
tunnel lease: one that would go on for longer when webhooks are turned on ends 30
days after that start, and its `expires_at` says so. Hooks and tunnel leases from before webhooks were turned off are only
cleaned up while webhooks are on, so end those watches first.

## Guided setup and readiness

`tunnel` is an optional, on-demand prerequisite of GitHub webhook
monitoring, not a fixed dependency of the `github` worker. The Console asks for
operator confirmation before installing it. New `tunnel` installs use the
in-process OpenTunnel provider, which needs no binary. With
`provider: cloudflared` the `cloudflared` executable is owned by the operator:
setup checks whether it is available and links to Cloudflare's official
installation instructions, but never downloads it.

`github::setup::webhooks-status` is the shared checklist for the Console's
**GitHub → Webhooks** page and for agents. It reports three checks as
`ok`, `missing`, `blocked`, or `unknown`, with a remediation when one is known:
`tunnel` (the worker is installed); then `tunnel_provider` when the tunnel worker
uses OpenTunnel, is missing (`blocked`) or does not answer (`unknown`), or
`cloudflared` (the binary was found) when it uses cloudflared; and
`http_listener`. A transient failure, an older worker, or
an unavailable Compose status is `unknown`, never proof that a dependency is
absent. `github::pr::watch` therefore rejects only definite `missing` and
`blocked` checks. Enabling webhooks is stricter: every prerequisite must be
verified as `ok`.

Listener readiness is based on resolved configuration and the listener the
`http` process actually bound, not merely on a saved configuration value. The
internal `http::webhook-listener::status` returns the applied host and actual
port plus the last reload error, allowing bind failures and stale listeners to
remain visible. `github::setup::enable-http-listener` preserves an existing
operator-configured listener unless a port is explicitly supplied, refuses the
ephemeral port `0`, writes the configuration while preserving raw placeholders,
and waits briefly for `http` to apply it.

After every check is `ok`, `github::setup::enable-webhooks` can change
`webhooks.enabled`. The worker takes up webhooks only at startup, so the
returned `restart_required` flag remains set until the `github` worker is
restarted with the requested setting active. Disabling follows the same
restart model.

## Observer lifecycle

A consumer chooses a unique watch ID, observes `github::pr::on-event` with args
`{ watch_id }` for that ID, and then calls `github::pr::watch`. It reads the
returned snapshot to cover events that happened during setup. The watcher takes
a one-time PR, checks and commit-status baseline; it does not repeatedly query
the PR while idle. Correlation and recovery queries that a webhook event starts
are allowed and must not be described as periodic monitoring.

The github worker persists each observer of `github::pr::on-event` as a
subscriber with its args. Each notification for it is one durable outbox job,
delivered as a call of `github::pr::on-event` that the function's deliver hook
hands to that observer's target; the target's result acks the job, and an error
retries it. A watch stays alive while an observer that names it is there. One
that names no watch, such as an automation, counts only for a watch that never
had one that does (`listeners.rs`).

An observer that delivers once is gone until its agent observes again. While a
watch has no such observer, its events are held with it (`held.rs`): those that
arrive, and those the leaving observer had not been told. What it was told goes
along, so the next observer gets the rest once, as one digest.

Conflicts, a needed rebase and "all checks passed" have no delivery of their
own. They are read from the stored state after each change (`standing.rs`),
whichever way the change came in, and told once per commit.

A watch ends in one place (`ends.rs`), which records why. Besides the end of
the pull request, its expiry and `unwatch`, a watch that is looked at gives up
after eight failed looks, and any watch after ten digests in a row that held
nothing but comments and reviews. For an issue only the digests count in which
every comment is by a bot. The end and its last event are committed together, so
a restart neither repeats nor loses it.

A new watch of what is done already ends with its first look. The answer says so,
so its last event is taken out of the outbox again for the observers the watch is
for, in the same commit. With webhooks that look comes before the hook and the
lease are taken.

`watch` with the id of an ended watch (`again.rs`) looks at the pull request
first, unless it is known to be merged. Is it done by the `stop_on` of the call,
nothing starts. Otherwise the watch goes on from its last look. Either way what
was held or still waited for its observers is taken out of the outbox and named
in the answer, except what was about an older commit, such as its failed checks.
That happens only once the call has succeeded, so that one that fails costs no
news. Without webhooks the watch stays ended until the look has succeeded.

The provider manages one hook per installation/repository, shared by all
interested watches. It must not adopt or remove hooks belonging to other tools. The one exception
is a hook that targets this worker's own `/webhooks/github/` route on its
current public URL without being tracked: only this installation serves that
route and such a hook can never be delivered, so it is a leftover of this worker
(lost state, interrupted cleanup) and is deleted when the repository hook is
created or updated.
The hook's event selection covers only required event categories. A hook receives
repository-wide events; PR filtering belongs in the provider.

`pull_request` with action `closed` and `merged: true` ends a merge-only watch.
Closing without merge does not. Cancellation and an explicit expiry also end a
watch. The terminal notification must be persisted before releasing external
resources. Failure to remove a hook remains observable as pending cleanup.

The final watch releases the repository hook; the final tunnel consumer releases
the process. These are separate reference counts: GitHub cleanup must not break
another worker's public endpoint.

### Recover a blocked hook cleanup

If `github::pr::watch-status` reports `cleanup_pending`, check
`health.cleanup_blocked_http_status`. HTTP 401, a permission denial (403), or
HTTP 404 pauses automatic cleanup of that repository hook across restarts.
GitHub can return 404 for a hook the caller cannot see. The worker keeps the
binding and its outstanding tunnel leases. Rate limits and transient failures
still use the bounded retry policy.

1. Restore repository access and Webhooks write permission. Call
   `github::pr::recover` with `{"repo":"owner/repo"}` to retry ownership
   verification and deletion. Check the watch status again.
2. If a repository administrator has independently verified that the exact
   `health.cleanup_hook_id` was already removed, an operator can instead call
   `github::pr::unwatch` with `{"watch_id":"example","confirm_hook_removed":42}`.
   Replace 42 with the verified ID. Never use a 404 alone as evidence.
   This confirmation requires a blocked cleanup, a matching stored ID and
   no live watches on that repository. It clears the local binding and retries
   lease release for that repository only, without calling GitHub.
3. If tunnel release fails after confirmation, the binding is already gone.
   Retry `github::pr::unwatch` with only `{"watch_id":"example"}` or wait for
   maintenance. Do not repeat the confirmation. If the binding still exists
   but has no known hook ID, restore access and use recovery to reconcile it.

## Security and reliability invariants

- Verify HMAC-SHA256 over the original bytes from the HTTP request-body channel,
  not a JSON reserialization. Compare signatures in constant time.
- Treat paths, event names, headers, repository IDs, and JSON as untrusted until
  validated. Enforce byte limits and bounded execution time.
- Do not place credentials or HMAC secrets in public URLs, logs, notifications,
  status responses, or checked-in examples.
- Confirm durable acceptance before returning HTTP 2xx, within GitHub's ten
  second delivery deadline. Persisted work must survive worker restart.
- Deduplication and processing must not create a crash window in which an event
  is marked processed but its notification has not been persisted.
- Delivery is at-least-once; consumers must be idempotent. Neither GitHub order
  nor retry order implies entity-version order.
- Track the current head SHA. An old check result cannot make a new commit pass.
  A single successful check does not mean every required check passed.
- Keep failed notification attempts visible and retryable; a best-effort
  activity feed is not a substitute for a durable notification outbox.
- Configure a durable queue transport. This repository's Redis pub/sub adapter
  does not provide the durability/retry guarantee required here.
- Require explicit authorization for publishing a listener and creating hooks.
  Read access to a public repository does not grant webhook administration.
- Keep receiver, queue, and lifecycle callback functions out of the agent-facing
  callable surface; agents use watch/unwatch/status instead.

## Tunnel URL rotation and outages

A recreated Quick Tunnel may receive a new URL. Consumers observe
`tunnel::on-changed` before acquiring a lease and read its status once
afterward. A generation identifies a process incarnation; stale events must not
overwrite the current endpoint. URL updates preserve the existing hook secret.

GitHub does **not** automatically retry failed webhook deliveries. Startup,
reconnection, and manual recovery therefore request available failed-delivery
redeliveries and reconcile active PR snapshots. This cannot guarantee that every
historical event is recovered after an arbitrarily long outage or a silent
failure. With webhooks enabled no periodic PR polling conceals this limitation.

Quick Tunnels are temporary and have no SLA. Production monitoring with stronger
availability requirements should use a stable hostname and an appropriate
recovery/audit policy.

## Storage migration and retention

Watches, repository hooks, inbox/outbox jobs, subscribers, publication claims,
delivery IDs and entity fingerprints use keyed SQLite tables. Mutations commit
only touched rows with `synchronous=FULL`. Copy-on-write snapshots share queued
payloads; accepting a delivery does not serialize the entire pending inbox.
Storage work runs outside the SDK's current-thread executor.

The first enabled start migrates the legacy `state` document atomically,
preserving installation identity, secrets, leases and pending work. Before
upgrading an existing installation, take a consistent SQLite backup, protect it
like the original database, and rehearse the migration on a copy. Allow disk space
for both the old document and the new tables during the transaction. **Downgrade
is not automatic:** old binaries are deliberately blocked from writing to a
migrated database. Restoring an older backup also requires reconciling GitHub
hooks and tunnel leases; do not run old and new installations concurrently.

Before rolling back to a worker that supports only SQLite storage version 1,
resolve every paused cleanup with the current worker using the steps above.
While any repository has paused cleanup, the database uses version 2 so older
workers refuse to open it. Resolving the last pause restores version 1 in the
same transaction. Never change `user_version` by hand to bypass this guard.

Retention runs on the first mutation and then at most once per minute:

- Completed delivery IDs: up to seven days and the newest 100,000 entries;
  pending inbox jobs pin their delivery IDs until processing completes.
- Entity fingerprints: up to seven days and the newest 4,096 per watch.
- Events, and what observers were told: up to seven days and the newest 10,000 of
  each. An event stays longer while a waiting job names it, or while a watch holds
  it (at most 1,000 per watch, as long as the watch is kept) and it is not about a
  check. Each event has the whole state with it, about 30 KB with 100 checks, and a
  push brings one for every step of each check. When a held one goes, the state of
  the checks is still in the watch's snapshot.
- Cleaned-up terminal snapshots: up to seven days and the newest 1,000 eligible
  watches, with at least five minutes before capacity eviction. Pending outbox
  jobs, cleanup or tunnel leases prevent eviction.

Jobs are never removed by retention. These are periodic retention bounds, not
instantaneous hard caps: bursts and pinned work can exceed them. After snapshot
retention, `watch-status` returns not found. Redelivery beyond the deduplication
window may produce another notification, so consumers must remain idempotent.

Pending payloads are still cached in memory once; `max_pending` limits job count,
not total bytes. Size this setting together with `max_body_bytes` and available
memory. Copy-on-write index updates scale with key count rather than total queued
payload bytes. An HTTP timeout can occur while an already-started transaction
finishes: a retry is safe through delivery deduplication, but no exactly-once
guarantee is implied.

## Integration acceptance checklist

- Two watches in a repository share one managed hook.
- Comments, reviews, checks, statuses, and PR transitions route only to matching
  watches; ordinary issue comments are excluded.
- Forks and CI events with empty PR arrays can be correlated without attributing
  the result to an unrelated PR or old commit.
- Duplicate deliveries and replayed setup/recovery actions are idempotent.
- A tampered body fails signature verification, including byte-sensitive UTF-8
  and JSON-whitespace cases.
- Private routes cannot be reached through the public listener, including
  alternate methods and encoded-path variants.
- Durable state and accepted events survive restart.
- URL rotation preserves authentication and initiates recovery.
- Merging one watched PR leaves all other watches and tunnel consumers active.
- Failed deletion remains pending, with no false cleanup-success response.
- Tests use local fakes by default: no GitHub mutation or real Cloudflare tunnel.

## References

- https://try.cloudflare.com/
- https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/do-more-with-tunnels/trycloudflare/
- https://docs.github.com/en/webhooks/using-webhooks/best-practices-for-using-webhooks
- https://docs.github.com/en/webhooks/using-webhooks/handling-failed-webhook-deliveries
- https://docs.github.com/en/rest/repos/webhooks
