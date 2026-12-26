# mesh

> **Deprecated:** this worker is no longer maintained. Its code stays here, but it has no CI checks of its own and gets no new releases. Published versions remain installable.

Mesh joins iii engines. One project runs the hub. Other projects run the same
worker in client mode: they join the hub with its URL and a join code or token,
need no root, and share chosen local workers. A shared function keeps its id
and lives in an engine namespace named after its machine: the hub project calls
`shell::exec` in namespace `laptop` (`iii call -n laptop shell::exec`). The hub
can share its own workers too. Every joined machine calls what the hub shares in
namespace `hub` and what another machine shares in a namespace named after it
(see [Namespaces](#namespaces)). It uses
[configuration](https://github.com/iii-hq/workers/tree/main/configuration) and
[rbac-proxy](https://github.com/iii-hq/workers/tree/main/rbac-proxy).

## Install

```bash
iii call --engine ws://127.0.0.1:49834 compose::add worker=mesh worker=rbac-proxy
```

Compose resolves dependencies and starts the hub in the project. Install or
update mesh and rbac-proxy together: `rbac-proxy::on-config-change` must return
`ok:true`, `applied_config`, `bound_host`, `bound_port` and
`registration_namespace: true`, with no error and a live listener matching the
mesh-owned configuration. An older proxy leaves the mesh gateway inactive, and
`mesh::status` says so in `proxy`: `rbac-proxy does not pin registration
namespaces: update rbac-proxy`. These compatible changes
require coordinated publication before the registry install flow can be used.

## Updating to namespaces

- A function shared through the mesh keeps its id and lives in an engine
  namespace named after its machine. `laptop::shell::exec` is now `shell::exec`
  in namespace `laptop`. On a joined machine, `hub::shell::exec` is
  `shell::exec` in namespace `hub`, and `peer::laptop::shell::exec` is
  `shell::exec` in namespace `laptop`.
- Update the hub, every machine and rbac-proxy together. A hub with an older
  rbac-proxy keeps its gateway inactive and says why in `mesh::status`. A
  machine on an older mesh cannot connect.
- **Update approval-gate, harness and iii-directory first**, to their releases
  that understand machine namespaces. The mesh does not check them. With older
  ones, a deny or a guard hook written for a mesh id stops matching, and a
  machine that registers `judge::evaluate` receives the function-search queries
  of the hub.
- **Read-only allow rules now apply on every machine with no prompt.** The
  shipped rules allow `coder::info`, `coder::read-file`, `coder::search`,
  `coder::list-folder`, `coder::tree` and `coder::list-templates`. A bare rule
  matches every namespace, so an agent on the hub or on any joined machine runs
  them on every machine that shares `coder`. Before, a remote call asked first.
  `shell::pty::sessions` has a bare allow too, but stays denied on another
  machine for this release: the shipped rules keep `!*::shell::pty::*`, which
  still matches the call's old spelling. It will run with no prompt once that
  line is removed.
- A call from another machine arrives without the caller's folder scope.
  `coder` and `shell` then use the roots of the machine that runs the call. With
  the default configuration (`fs.host_roots: []`) that is every path outside the
  deny list, so set `fs.host_roots` on a machine that shares `coder` or `shell`.
  Folder access is not asked for across machines.
- Rewrite your rules and hook filters: `hub::<id>` becomes `hub/<id>`,
  `peer::<machine>::<id>` becomes `<machine>/<id>`, and on the hub
  `<machine>::<id>` becomes `<machine>/<id>`. A rule that starts with `hub::` or
  `peer::` is refused when loaded: approval-gate then asks for every call, and a
  harness agent policy denies every call, until the rule is fixed. A deny or a
  hook filter written `<machine>::<id>` or `*::<id>` keeps matching calls in
  other namespaces for now, with a warning for hook filters; an allow in that
  form matches nothing, so the call asks. Do not rely on the old spellings: a
  later release drops them.
- A machine cannot be named `default`, like the hub's namespace, or like a
  namespace in use on the hub's engine. Rename it with `client.name`. A
  connected machine loses its connection when a project on the hub starts under
  its name.
- A machine name is a namespace. After a removal or a rename another machine can
  take the name, and it then inherits the `<name>/…` rules and the "always
  approve" answers stored for that name, on the hub and on every machine that
  mirrors it. Remove them when a machine leaves.
- "Always approve" answers given for a prefixed id no longer match. The call
  asks again.
- A folder granted "for the session" or "always" applies to calls in the
  agent's own namespace only. A call in another namespace on the same engine
  asks for the folder again, per call.
- The function search uses the judge in the directory's own namespace, or in
  `default`. A judge that runs only in another namespace is not used.
- A workflow's `notify.function_id` runs in the workflow worker's own
  namespace. It can no longer name a function on another machine; observe the
  run instead.

## Quickstart

With the hub running, inspect its health and discover joined nodes:

```bash
iii call --engine ws://127.0.0.1:49834 mesh::status
iii call --engine ws://127.0.0.1:49834 mesh::nodes::list
iii call --engine ws://127.0.0.1:49834 mesh::nodes::get name=laptop
```

Status reports front-door, gateway and proxy health plus total, online and
outdated node counts. The hub writes its settings to the configuration entry
rbac-proxy registered for itself: `rbac-proxy` when started alone, or the name
its supervisor gave it through `III_CONFIG_NAME` (Compose uses
`<namespace>-<container>`, such as `default-rbac-proxy`). It finds that entry
in `configuration::list` by its `ui_form: rbac-proxy` metadata, preferring the
one named like its own entry (`default-mesh` picks `default-rbac-proxy`) and
otherwise the only other one it may take. It never guesses: with several, the
proxy stays inactive and `mesh::status` names them until you name the right one
like the hub's entry or remove the others. A hub named `<prefix>mesh` only takes an entry whose
name starts with `<prefix>`, so it never writes another namespace's proxy, and
no hub takes an entry a node can write (`<node>__*`). It never creates the
entry: until rbac-proxy registers it, the proxy and the gateway stay inactive.
The hub applies its rbac-proxy settings again when the functions on its engine
change, when an rbac-proxy configuration entry it could take is registered,
changes or is removed, and when its engine
connection returns. It polls nothing. Each change of the functions costs one
configuration list, one read of the rbac-proxy entry and one call to
rbac-proxy. A call that times out, or an rbac-proxy that could not bind its
port, is tried again after 1 second and then at doubling intervals up to a
minute; a missing rbac-proxy or entry, or an entry another worker owns, is not
retried: the hub waits for the event that changes it.

The list holds each node's name, address, platform, version, online state and
shared workers; each shared worker lists its function ids, which the hub
engine holds in the namespace named after the node. The hub reads an online
node again when the functions registered on its engine change, when the node
says its shared workers or its path changed, and when the nodes are listed, so
a worker shared or stopped
after the join shows within about a second and **Refresh** shows each node's
current path. A node looks at its path once more 5 seconds after it reported
one that is not direct. A later move between direct and relayed is not
announced, because the network layer reports no such event; it shows the next
time the node is read. An empty list means no client has joined. An offline
node exposes no functions, though its workers may still list the ids it last
reported.

## Node events

Observe the private `mesh::on-node-changed` source from a connected hub
client in the project's namespace. Its args accept only an optional node name:
`{}` watches all nodes and `{"node":"laptop"}` watches one. Unknown keys,
including condition callbacks, are refused. Register the callback first:

```go
_, err := iii.RegisterFunctionTyped(client, "audit::node-change", handler)
if err != nil { return err }
observer, err := client.Observe(iii.Source{
    FunctionID: "mesh::on-node-changed", Namespace: "my-project",
    Args: iii.Args{"node": "laptop"}, Capture: []iii.Capture{iii.CaptureInput},
}, "audit::node-change", iii.ObserverOptions{TargetNamespace: "my-project"})
if err != nil { return err }
if err := observer.Ready(ctx); err != nil { return err }
defer observer.Dispose(ctx)
```

Direct remote calls to this private producer are refused; the hosting Mesh
worker publishes locally. Use SDK-generated observer IDs: explicit IDs are
global to the engine and reuse by another connection returns
`OBSERVER_ID_CONFLICT`.

The target receives `{"name":"laptop","event":"online","at":"2026-10-30T12:00:00Z"}`.
Events are `joined`, `online`, `offline`, `removed` and `outdated`. Connectivity
follows the node's active control streams. Removal includes logout and ephemeral
expiry. `outdated` is emitted when authenticated runtime metadata changes to a
version different from the hub, matching the status count. A rename is reported
as `removed` under the old name, then `joined` and `online` under the new one.
The hub itself is excluded.

Delivery is best effort, with no event history or replay for new observers.
Restored inventory is a baseline; use `mesh::nodes::list` for a current snapshot.
The worker permits 256 active observers and 256 pending deliveries, drops overflow
and skips canceled or disconnected observers. A slow callback can delay other
callbacks for up to five seconds. Callback admission occurs after matching, under the delivery lock, using the
live binding and generation. Changed or removed generations fail that check
and drain before replacement acknowledgements. The SDK cannot atomically pin
an admitted local invocation to a connection epoch: a callback already admitted
can still enqueue after reconnection to the same retained observer. Queued or
unadmitted events are discarded across disconnects and never become history.
This source is not a node grant. Local tests cover SDK delivery and control
transitions.

## Console

Open **Mesh** in the Console of a hub to see the joined machines, online first.
Each card lists the workers that machine shares, each with its function ids
and their descriptions, then its address, platform, version and connection path.
A card also warns when that machine shares more than the mesh carries.
**Remove** on a card removes that machine after a confirmation.
Next comes **Shared workers**: a row for each of the hub's own workers, whose
functions joined machines call by the same id in namespace `hub`. Its switch shares every
public function of the worker, including ones it registers later. Open the row
to pick functions one by one instead, internal ones included: that stores a
fixed list of function ids. A shared id that no listed worker registers now
stays under **Other shared functions**, so it can be turned off. A worker that
runs commands, or a function whose id starts with such a worker's name, is
marked. The **Hub address** section follows: it picks how machines reach this
hub, **Public tunnel** or **Manual URL** (see
[Expose through a tunnel](#expose-through-a-tunnel)).
The page does not poll. The worker calls the private `mesh::on-status-changed`
with its `mesh::status` answer whenever that answer changes, and the page
observes it; in hub mode that covers the tunnel, an applied configuration, the
hub's shared workers and a machine's shared workers, and
`mesh::on-node-changed` covers the machines.
Use **Refresh** for a new snapshot; the page also refreshes when you return to
the tab. The **Connect another engine** section shows this hub's URL and join
code, to paste into the Mesh page of the other project in **Client** mode. If
the public URL is missing, the section says so: under **Hub address**, choose
**Public tunnel** or set a **Manual URL**, and the URL and join code appear once
the hub has an address.

In **Client** mode the **Hub connection** section shows the client's state as
the worker pushes it (`starting`, `waiting for join`, `joining`,
`waiting for hub`, `connecting`, `connected`, `renaming`, `error`,
`join failed`, `removed by hub`, `left hub`), what happens next and whether the
worker keeps trying, and, while there is an enrollment to forget, **Leave
hub**. Both actions are described under [State and removal](#state-and-removal).
**Available from the mesh** lists what this machine can call, hub first: each
owner's functions by id, in the namespace named after the owner, with their
descriptions. An owner that is not mirrored here says why. It updates from the
same `mesh::on-status-changed` push.

In both modes a shared worker reads `not saved yet` only while the form differs
from the stored entry; once saved it reads `applying…` until the worker reports
it.

The settings action opens the hub's effective configuration entry, including
an `III_CONFIG_NAME` override. Console owns validation, unsaved changes, save
and reset. Network settings and trusted proxies are editable there.

## Configuration

The hub creates the `mesh` entry in the configuration worker. Edit it through
the project's configuration UI; this is the equivalent value:

```yaml
public_url: https://mesh.example.com  # your HTTPS front door to the hub
listen: 0.0.0.0:49180                # admission, control and relay HTTP listener
trusted_proxies: []                  # CIDRs trusted to supply forwarded client IPs
gateway_port: 49135                 # private node-to-engine gateway
proxy_url: ws://127.0.0.1:49200      # direct loopback rbac-proxy endpoint
stun_port: 0                        # disabled; use a UDP port to enable STUN
share: []                            # hub workers every joined machine may call
```

Set `public_url` to a reachable front door before a client joins. Put the
HTTP listener behind that front door. Configure the engine's worker listener
to bind to `127.0.0.1`: it defaults to `0.0.0.0`, and mesh does not change that
binding. Setting mesh's `III_URL` or `--url` only selects its connection
destination. Keep the proxy listener on loopback too. Proxy ownership requires
a direct `ws` numeric loopback address with an explicit port. Mesh refuses
foreign proxy ownership and verifies that the running proxy has applied the
mesh hooks and matching listener before opening the gateway. Failed application
revokes sessions and is retried automatically.
The runtime upgrades only the known legacy Mesh-owned
`on_trigger_registration_function_id: mesh::on-trigger-registration` key to
`on_observer_registration_function_id: mesh::on-observer-registration` when
`middleware_function_id` is `mesh::middleware`. Operator fields and endpoints
are preserved; conflicting or foreign ownership remains refused.
If an existing mesh-owned proxy entry disagrees with a changed engine URL or
proxy endpoint, update that entry to match; mesh does not overwrite it.

`III_URL` (or hub `--url`) selects the engine, defaulting to
`ws://127.0.0.1:49134`. `III_NAMESPACE` defaults to `default`;
`III_CONFIG_NAME` defaults to `mesh`. Hub state is stored at
`$III_COMPOSE_DIR/data/mesh`, or `data/mesh` relative to the working directory
when that variable is absent. Persist this directory to retain the hub identity
and enrollment state.

`share` lists the hub workers that every joined machine may call; it is empty
by default. As in `client.share`, `mesh`, `secrets`, `configuration` and
`rbac-proxy` are refused. A worker's name shares its public functions, never
those it registered with `metadata.internal: true`; an entry that is a function
id, such as `harness::send`, shares that one function alone, internal or not,
even when its worker is not shared. A machine mirrors an internal function as
internal too: out of the default `engine::functions::list` and agent catalogs,
called by id. `mesh::status` reports each entry under `shared`, with its
function ids, which machines call in namespace `hub`, and a state: `shared`,
`not running` or `too large`. `catalog_skipped`
lists the machines whose shares do not fit (see [Client mode](#client-mode)).
A machine's call runs with this project's access and nothing on the hub asks
first, so sharing `shell` or another worker that runs commands, or one of its
functions by id, gives every joined machine remote code execution on the hub.

Entries written before 2026-11-10 may hold `links`, `nodes` and `drives`. The
hub accepts and ignores them, and nothing removes them.

## Expose through a tunnel

Without a front door of your own, the hub can borrow a public address from the
tunnel worker. On the Mesh page, under **Hub address**, choose
**Public tunnel** and follow its three steps:

1. **tunnel worker.** If tunnel is not installed, choose
   **Install tunnel** and confirm. Compose adds the worker; the step
   updates when tunnel starts and registers its functions. If the hub
   cannot reach an installed tunnel, the step offers
   **Restart tunnel**.
2. **tunnel set up for mesh.** The step lists what tunnel's
   configuration still needs: provider `opentunnel`, a target for the tunnel id
   on the hub's `listen` port, that target in `proxy_protocol`,
   `startup_timeout_ms` of at least 120000 and `max_lease_seconds` of at least
   600 when set (a `${VAR}` template in either is left as written). Choose
   **Set up tunnel**; the confirmation lists the changes and names
   tunnel's other targets, such as `webhooks`, whose public URLs change
   when the provider does. A worker that only accepts
   `trycloudflare.com` URLs stops receiving traffic until it is updated. After
   you confirm, the page writes only those keys, keeps every other setting,
   target and `${VAR}` template, and restarts tunnel, which reads its
   configuration only when it starts. The page does not offer this when the
   hub's `listen` is a `${VAR}` template or a host other than `0.0.0.0`, `::`,
   `127.0.0.1` or `localhost`: the tunnel forwards to `127.0.0.1`, so the hub
   must listen there. Nor does it write over a raw tunnel value, move
   a target OpenTunnel cannot carry (only `http://` targets with lowercase
   names), add a 33rd target, or share the hub's port with a target that is not
   in `proxy_protocol`, which tunnel refuses; change those in
   tunnel's settings.
3. **Tunnel.** Save the page. The step shows the tunnel URL once the hub
   reports it `ready`; the first OpenTunnel start can take up to two minutes.

Choosing **Public tunnel** clears the Public URL, so nothing overrides the
tunnel; **Manual URL** turns the tunnel off. An entry that has both reads as
**Manual URL**, since the hub then uses the Public URL. The steps follow what
the hub pushes, the engine's function changes while tunnel installs, and
what the page reads when you return to the tab; nothing is polled.

The mesh worker never edits another worker's configuration; the Mesh page
writes tunnel's configuration only when you choose
**Set up tunnel**, after confirming. To configure by hand instead, set
the mesh entry:

```yaml
public_url: ""         # a Public URL overrides the tunnel
tunnel:
  enabled: true
  tunnel_id: mesh      # optional, defaults to mesh
```

and list the hub's `listen` port as a target in the tunnel
configuration, then restart tunnel. `targets` replaces tunnel's
default list, so keep `webhooks` for github:

```yaml
provider: opentunnel
targets:
  webhooks: http://127.0.0.1:3112
  mesh: http://127.0.0.1:49180
proxy_protocol: [mesh]
startup_timeout_ms: 120000
```

The public URL is `public_url` when set, otherwise the tunnel URL once the
tunnel is `ready`, otherwise empty. While `public_url` is set the hub holds no
lease and `mesh::status` reports the tunnel as `overridden`. The hub holds a
10-minute lease, renews it when under 5 minutes remain and releases it on
shutdown, so tunnel's `max_lease_seconds` must be at least 600. The hub
follows the tunnel through `tunnel::on-changed` and through the changes
of its engine's functions, and polls nothing. A tunnel call that times
out, a release that fails and a lease tunnel dropped are tried again
after 1 second and then at doubling intervals up to a minute. While
tunnel is not installed, or has no target for the tunnel id, the hub
waits for tunnel to start. A failed tunnel call keeps the last URL
while the lease is unexpired.
`mesh::status` reports `tunnel.state` (`starting`, `ready`,
`reconnecting`, `failed`, `stopped`, `unavailable` or `overridden`),
`tunnel.error` and `tunnel.proxy_protocol` (`v2` while the hub reads visitor
addresses from the tunnel). A tunnel carries no UDP, so STUN still requires `public_url`.

- **Use `provider: opentunnel`.** Its URL is stable. With cloudflared the URL
  changes whenever the tunnel process restarts, including every hub restart.
  Clients already joined and tokens already issued keep the old URL and stop
  working; the hub does not notify them.
- **The URL is hard to guess, not secret.** It is
  `https://<route>.<id>.opentunnel.xyz`. Certificate Transparency logs list
  `<id>.opentunnel.xyz` as soon as its certificate is issued, and scanners
  read them, but that name does not answer. `<route>` is a random name kept by
  tunnel that is in no certificate. DNS resolvers, the relay, everyone
  holding the hub URL, and every local worker or agent allowed to call
  `mesh::status` or `tunnel::status` still see it, so join codes and
  tokens remain the only protection.
- **List the target in `proxy_protocol`.** tunnel then starts every
  tunnel connection with a PROXY protocol v2 header that carries the visitor's
  address, and the join rate limit (10 attempts per 10 minutes) counts each
  visitor separately; an IPv6 visitor is counted by its /64. `mesh::status`
  shows `tunnel.proxy_protocol: v2` when it is in use. Without it every
  visitor reaches the hub as `127.0.0.1` and they share one bucket: anyone who
  sends 10 junk `POST /join` requests every 10 minutes blocks every join
  through the tunnel, join codes and tokens alike. List only the target that
  points at this hub's `listen` port: tunnel checks that targets sharing
  a port agree, not that the port is the hub's.
- The hub reads that header only from loopback, and only while tunnel
  lists the hub's lease with `proxy_protocol: v2`. If tunnel stops
  answering, the hub stops reading it and tunnel visitors get `400` until it
  answers again. While it is on, any local process that connects to `listen`
  can state a visitor address, and so can any other tool that forwards raw
  connections to that port (an SSH forward, a container port mapping that
  makes outside peers look like loopback); the address itself is the one the
  OpenTunnel relay reports. A mesh worker older than this feature answers
  `400` to every tunnel visitor when its target is listed.
- **`trusted_proxies` and the provider.** With cloudflared set
  `trusted_proxies: [127.0.0.1/32, ::1/128]`: cloudflared connects from
  loopback and Cloudflare sets `CF-Connecting-IP`; `proxy_protocol` does not
  exist there. With opentunnel a forwarding header is written by the visitor,
  so while the tunnel runs on opentunnel the hub drops `CF-Connecting-IP` and
  `X-Forwarded-For` from loopback peers and a loopback entry in
  `trusted_proxies` has no effect. Remove it anyway when you switch provider:
  a mesh worker older than this feature still honors it.
- Only the front door (`listen`) is exposed, the same surface `public_url`
  already publishes. The loopback admission listener is not routed.

## Join another engine

Call `mesh::join::code` on the hub. It returns `{"code":"XXXX-XXXX"}`; the code
is a credential and this call requires approval:

```bash
iii call --engine ws://127.0.0.1:49834 mesh::join::code
```

On the other machine, run the mesh worker in [client mode](#client-mode) with
`client.hub_url` set to this hub's public URL (`mesh::status`, field
`public_url`) and the code stored as the `client.join` secret. The hub's Mesh
page shows both under **Connect another engine**. The code works once: a
successful join replaces it, and the joined machine reconnects with its own
keys. `mesh::join::cycle` and the page's **Generate new code** button replace it
by hand. `mesh::nodes::remove name=<node>`, or **Remove** on the machine's
card, removes a node, revokes its token and replaces the code.

## Namespaces

A machine name is an engine namespace. The hub engine holds each machine's
shared functions, with their own ids, in a namespace named after the machine. A
machine's engine holds the hub's shared functions in namespace `hub` and each
other machine's in a namespace named after it; the machine's own functions stay
in its project namespace. Call a function there by naming the namespace:

```bash
# On the hub, or on another machine: machine laptop's shell::exec.
iii call --engine ws://127.0.0.1:49834 -n laptop shell::exec --json '{"command":"ls"}'
# On a machine: the hub's shell::exec.
iii call --engine ws://127.0.0.1:49834 -n hub shell::exec --json '{"command":"ls"}'
```

Two machines can share the same id: each lives in its own namespace. An owner
whose name is a namespace already in use on a machine's engine, such as the
machine's own project namespace or one where another project's mesh client
on that engine already mirrors, is not mirrored there, and that machine's
`mesh::status` says so under `remote[].skipped`. The client checks this when
the hub sends it a catalog, so a project that starts later under the name of
an owner already mirrored shares that namespace until the next catalog; give
local projects names no machine uses. On the hub, `mesh::auth`
refuses a machine named `default`, like the hub's namespace or like a namespace
another worker uses on the hub's engine, and asks for another `client.name`.

A machine name is a namespace, so after a removal or a rename another machine
can take the name and then inherits the `<name>/…` rules and the "always
approve" answers stored for it, on the hub and on every machine that mirrors it.
Remove them when a machine leaves.

## What a machine receives

A call from another machine, through the hub or peer to peer, arrives without
the fields that only the caller's machine understands. The machine drops
`fs_scope`, `caller_fs_root` and `caller_session_id` from every payload,
`session_id` from `a2ui::` calls, and `session_id` and `turn_id` from `ade::`
calls, at the top level of the payload; nothing else changes. `coder` and
`shell` then use the roots of the machine that runs the call: with the default
configuration (`fs.host_roots: []`) that is every path outside the deny list,
and an unscoped command gets no write confinement. Set `fs.host_roots` on a
machine that shares `coder` or `shell`. Folder access is not asked for across
machines: the folder request a jail rejection carries is cut from the error
before it leaves the machine, so the caller's approval gate never asks a person
on the calling machine for a folder on another one.

## Node boundary

Every node connection passes the hub gateway and rbac-proxy, which pins it to
the namespace named after the node: its functions register there with their own
ids, a connection that declares another namespace is closed, and `mesh-node::*`
in that namespace accepts only requests signed by the hub. A node's call grants
in the project's namespace are `mesh::call` and `mesh::node::changed`. No function registers either id.
`mesh::node::changed` carries nothing the hub reads: it makes the hub read that
node's signed status again. For `mesh::call`, the hub's middleware answers it
by running a function from its list of shared functions. It refuses
with `FORBIDDEN` when the calling machine is not on the hub's version, the
function is not listed under the stated owner, the owner is the caller, a hub
worker is no longer in `share` or the call asks to be enqueued. Until it has
read the calling machine and what is shared, as after a restart, it answers
`mesh_offline`. A machine with 64 calls in flight gets `mesh_busy`, and
channel refs either way get `channels_unsupported`. The target runs the call
as caller `mesh`. Only the
hub knows the calling machine, and it logs each refusal with the machine, the
function and the owner, never the payload. In `default` a node may call
`configuration::get`, `ensure`, `register` and `set` only for entries named
`<node>__*` (reads are raw, templates are refused) and observe
`configuration::on-updated` for those entries. It may also
observe its own functions in its own namespace, with empty args. Other observations, ADE assets and condition callbacks are refused. A
client bridge receives calls and calls only `mesh::call` and
`mesh::node::changed`; it uses none of the configuration grants.

## Isolated local build and validation

Use iii 0.26.0 or a compatible 0.26 build with the pinned SDK
`v0.26.0`. Install the repository-pinned Go, Rust, Node and pnpm versions;
`mesh/iii.worker.yaml` declares the `>=0.26.0` engine floor. Build current
frontends and auxiliary workers before running the complete suite:

```sh
pnpm --filter '@iii-workers/harness-ui...' --filter '@iii-workers/state-ui...' --filter '@iii-workers/mesh-ui...' install --frozen-lockfile
for directory in harness/ui state/ui mesh/ui; do
  pnpm --dir "$directory" build
done
for worker in rbac-proxy harness fp state queue session-manager; do
  cargo build --locked --manifest-path "$worker/Cargo.toml" --bin "$worker"
done
III_BIN=/absolute/path/to/iii mesh/tests/e2e/run-tests.sh
node --test mesh/tests/e2e/public-report.test.mjs
```

Builds and tests use `-tags ts_omit_peerapiserver`, as `make build`, `make test`
and the runner do; an untagged `go test` fails on purpose.

The runner allocates loopback engine and proxy ports and temporary state, and
cleans up only its own process groups. Raw logs/frames can contain credentials:
keep `MESH_E2E_REPORT_DIR` private (the runner sets directory mode 0700 and
files use 0600). Publish only `public-report.json` from the allowlisted
projection. The runner starts a real engine, rbac-proxy (under the entry name
`e2e-rbac-proxy`, as a supervisor names it) and fp, plus harness,
state, queue and session-manager for the hook test, with an in-process hub. It
checks the boundary a node connection meets and does not run a client-mode
engine. ADE source-contract fixtures prove Mesh asset registration/content; the
browser check uses controlled bus data with the actual ADE SPA loader.

For manual local inspection, start a separate loopback engine in its own
working directory. All CLI examples above explicitly target port 49834; ensure
these alternative ports are free. Product defaults remain unchanged.

```sh
repo=$(pwd)
lab=$(mktemp -d)
printf '%s\n' '{"workers":[{"name":"iii-worker-manager","config":{"host":"127.0.0.1","port":49834}}]}' > "$lab/engine.json"
(cd "$lab" && exec /absolute/path/to/iii --no-update-check --config "$lab/engine.json")
# In another terminal, using that same lab path:
# Build: make -C "$repo/mesh" build BIN="$lab/mesh"
# Run: (cd "$lab" && exec ./mesh --url ws://127.0.0.1:49834)
iii call --engine ws://127.0.0.1:49834 -n project mesh::status --json '{}'
```

Configure Mesh's entry on that isolated engine before launching the hub:
`listen: 127.0.0.1:49880`, `public_url: http://127.0.0.1:49880`,
`proxy_url: ws://127.0.0.1:49871`, `gateway_port: 49835`, `stun_port: 0`.
Run a current rbac-proxy there too with a separate seed configuration pointing
to engine 49834 and listener `127.0.0.1:49871`. Set `III_NAMESPACE=project`
on both workers for project examples; keep `III_COMPOSE_DIR` under the lab.
Live publication and cross-network operation remain unverified.

## Unattended enrollment

Issue a single-use token with an optional lifetime in seconds:

```bash
iii call --engine ws://127.0.0.1:49834 mesh::join::token expires_in_secs=3600
```

The response contains `token_id` and `token`. Store the token as the client's
`client.join` secret; a token carries the hub URL, so `client.hub_url` is not
needed. The `iiimj_` token contains the exact hub URL, its identity pin and a
random credential. Keep it private. The hub stores only the credential hash;
the client saves its credential and pinned identity in
`data/mesh-client/join.json`.

The first successful durable registration consumes a single-use token. A failed
hub state save leaves it usable. Omitted or zero `expires_in_secs` means no
expiry; negative values are refused. To revoke future enrollment:

```bash
iii call --engine ws://127.0.0.1:49834 mesh::join::revoke token_id=<returned-id>
```

A token join, revocation and expiry leave the join code and already accepted
nodes intact; only a join with the code replaces it. Removing a node also
revokes its creating token, including reusable tokens, and replaces the join
code. Reusable tokens require ephemeral nodes:

```bash
iii call --engine ws://127.0.0.1:49834 mesh::join::token ephemeral=true reusable=true expires_in_secs=3600
```

An ephemeral node disappears after three minutes without map activity. Healthy
open map streams remain active; their progress is persisted so a hub restart
preserves the remaining idle interval. Expiry updates the hub's node list and
revokes the node's sessions. Local tests cover issuance, enrollment, restart and
removal.

## Client mode

A client is a project's own mesh worker joined to another project's hub as a
node, without root, publishing chosen local workers there. The hub sees them
with their own ids in the namespace named after the node, for example
`mesh-probe::echo` in namespace `laptop`, and each call is forwarded to the
local engine. Every other joined machine calls them in namespace `laptop` too:
through the hub, or directly when both
machines turn on `client.peer_to_peer` (see [Peer to peer](#peer-to-peer)). Networking runs in
userspace: no TUN device, no root, no system service. A client opens no hub
listener and writes no hub state.

```yaml
mode: client                          # absent means hub
client:
  hub_url: https://mesh.example.com   # needed with a join code; a token carries its URL
  join: secret://MESH_JOIN            # secret://NAME or env://NAME, never the code itself
  name: laptop                   # requested; the hub may assign laptop-2
  share: [mesh-probe]                 # local workers or single function ids the mesh may call; [] shares nothing
  peer_to_peer: false                 # true: call machines that also turned this on directly, without the hub
```

Store the hub's join code or `iiimj_` token as secret `MESH_JOIN` with
consumers `[mesh]`; the Console's mesh form does this. The value is used once to
enroll. State lives in `$III_COMPOSE_DIR/data/mesh-client` (0700, `join.json`
0600) and later boots reuse its node key. The hub allows 10 join attempts per
address per 10 minutes, so a join the hub refused waits until the join value
changes; an unreachable hub or a missing `hub_url` is retried. `join.json` is
saved as pending before the hub registers the node, so a join cut short after
the hub accepted it reconnects without the spent code; a refused one is deleted.
To disconnect, or to come back after the hub removed the node, call
`mesh::leave` (see [State and removal](#state-and-removal)). Seed the mode from
compose so the first boot is already a client:

```yaml
  mesh:
    worker: path://../../mesh
    start_after: [secrets]
    config_override: { mode: client }   # override only mode; the Console edits client.*
    scripts: { pre_run: make build, run: ./bin/mesh }
```

The client runs on events and polls nothing. It observes
`configuration::on-updated` for its entry, `secrets::on-changed` (a
`secret://` join value) and `engine::on-functions-changed` (the shared workers'
functions) and applies each change at once: `share` and `name` always,
`hub_url` and `join` while it is not joined. A joined client keeps its hub:
another `hub_url` or `join` is used only after `mesh::leave`, and
`mesh::status` reports `join_unused: true` while one is stored. Only `mode`
needs a restart. An `env://NAME` join value is read from the mesh worker's own
environment, which changes only with a restart. A join value or hub URL that
does not parse waits for the save that fixes it. A failure no event announces
the end of (an unreachable hub, configuration or secrets worker, a node the hub
engine disconnected, a failed rename) is retried after 2 seconds and then at
doubling intervals up to a minute, and `mesh::status` reports `retrying: true`
meanwhile.

`client.share` takes the same entries as the hub's `share`: a worker's name
shares its public functions, and a function id shares that one function, internal
ones included. `mesh::status` and the Console's Mesh page report the hub,
assigned name (`node`), hub namespace, state, each share entry with its
function IDs and, under `remote`, what this machine can call in the mesh, hub
first, with `skipped` for an owner that is not mirrored.

The client registers on its local engine a mirror for each function the hub or
another machine shares, with the owner's id, description and schemas, on a
local connection of its own per owner (worker `mesh-mirror`) in the namespace
named after the owner: `hub` for the hub's, `desk` for machine `desk`'s. Its
own functions are never mirrored back, and a mirror is never shared again. Calling a mirror calls `mesh::call` on the hub, which runs the
function where it lives. A mirror fails at once with `mesh_offline` while the
client is not connected, and a call in flight ends with `mesh_offline` when the
connection drops. Such a call may still run: the SDK sends a call it queued
once it reconnects, and a call already sent keeps running where it lives. Retry
only what is safe to run twice. The hub re-reads what is shared when the functions on its
engine, its `share` list or a machine's version change, or when a machine says
its shares changed. It sends the list in a
signed control call to each machine that holds another revision, and the
mirrors follow. Leaving and removal clear them. With `client.peer_to_peer` on,
a call to a machine that also turned it on skips the hub (next section).

### Peer to peer

`client.peer_to_peer` (default `false`) is one switch for both directions. It
applies live, with no restart and no re-join, and the Mesh page shows
"applying…" or "stopping…" until the machine has caught up. With it on, a
machine:

- requests the tag `tag:p2p` in its hostinfo. The hub shows two joined machines
  to each other only when both request it; the hub is shown to everyone as
  before.
- listens on TCP port 9136 of its own tunnel address, reachable only from those
  machines, and takes their calls there.
- sends its calls in such a machine's namespace to that machine directly,
  one HTTP request on its own connection per call, inside the WireGuard tunnel
  between the two machines.

A hub does not take part in the setting: it ignores it. The hub still admits and
removes machines, hands out keys and addresses, builds the catalog of what each
machine shares (so a machine that shares must still reach the hub to be listed),
serves calls in namespace `hub` and serves every pair where either machine has
the setting off.

| Calling machine | Target | Route |
| --- | --- | --- |
| any | the hub (namespace `hub`) | hub |
| setting off | any | hub |
| setting on | setting off, or not yet in its map | hub |
| setting on | setting on | direct; the hub engine is not called |

There is no fallback. When both machines have the setting on and the call
cannot go direct (the connection cannot be opened, the target leaves the map or
is renamed during the call, the answer does not come from the target), the call
fails with `mesh_offline` and is not sent through the hub: turning the setting
on says these calls stay out of the hub project, and a call that failed after it
was sent may have run, so repeating it elsewhere could run it twice. A target
that refuses answers with its own error, `FORBIDDEN` for a function it does not
share.

**Is it really direct?** Both machines always exchange packets inside a
WireGuard tunnel keyed by their own node keys, so the hub cannot read or alter
them and no hub engine function runs. Whether the packets cross the hub machine
depends on the network path:

- **Direct path:** UDP between the two machines. It forms on one network, when a
  machine has a public address or a port mapping, or across NATs when the hub
  sets `stun_port` (which needs `public_url`; a tunnel carries no UDP).
- **Relay path:** otherwise the encrypted packets go through the relay on the
  hub machine. `stun_port` defaults to 0, so machines on different networks are
  relayed by default. The hub does not read them, but they use the hub machine
  and stop when it stops.

`remote[].path` in `mesh::status` and the Mesh page say which one a machine is
on: `hub`, `direct`, `relay` ("relayed by the hub machine") or `idle` (no
active path at the moment). Never read `relay` as direct. The page learns the
path when a direct call opens it and looks once more 5 seconds after the calls;
a later move between relayed and direct is not announced, because the network
layer reports no such event, and shows at the next refresh.

The target decides, per call, from the tunnel address the connection comes
from. It refuses, before reading the payload, a caller that is not a joined
machine, the hub or itself, a caller on another mesh version, and any function
that is not in its own current share list, so an unshare takes effect at the
next call without the hub, and its mirrors of other owners, `mesh::`,
`approval::` and the other ids that are never shared cannot be reached through
it. It runs the
function exactly as for a call through the hub: caller `mesh`, no confirmation,
and the function is not told which machine called.

What this changes for security:

- Machines with the setting on learn each other's network addresses and
  hostinfo.
- The hub does not see, limit or log these calls. A target logs its refusals
  only, at most one line per calling machine every 10 seconds.
- **The 10-minute rule.** A removal reaches a machine only through the hub, so
  both ends use the direct path only while they heard the hub in the last 10
  minutes. After that, calls fail with `mesh_offline` until the hub is heard
  again. A machine the hub removed can keep calling a target that cannot reach
  the hub for up to 10 minutes: the hub sends every machine a message at least
  once a minute, and each end counts from the last one it received. When the
  hub removes a machine or renames the target, or a machine turns the setting off, calls in flight with
  it end at once with `mesh_offline`. The function on the target may still run,
  and it holds the caller's slot until it returns.
- A machine may have 64 calls in flight on a target and 72 open connections to
  it; the target has 512 connections in all. The 65th call gets `mesh_busy`.
  Counts follow the tunnel address, so a rename does not reset them.
- A payload or result is limited to 16 MiB each way.

Two limits the hub path does not have:

- **A silent machine.** A target that sleeps, crashes or loses its network
  without leaving the mesh stays in the caller's map, so nothing tells the
  caller. A new call fails after 10 seconds, but a call already in flight waits
  for its timeout (about 10 minutes). Through the hub the same loss is noticed
  in about a minute.
- **The 2-minute transfer.** A payload must reach the target, and a result
  leave it, within 2 minutes each; slower than about 1.2 Mbit/s for 16 MiB
  fails with `mesh_offline`. A function that then runs longer is not cut.

Turning the setting off takes effect on that machine at once: it closes the
listener, ends its direct calls, then withdraws the tag, and its peers go back
to the hub path. The machine's tunnel keeps a closed port busy while connections
that were accepted are open, so turning it on again right after can retry for
a minute or more.

Saving another `client.name` on a joined client renames the machine without
leaving. The client asks the hub over its control connection, which proves the
machine's keys, so a machine renames only itself. The hub applies the rules of
a join: the name is sanitized, and `hub`, the other reserved words and another
machine's name get a suffix such as `-2`. The answer is the name the machine
now has, reported as `node`; `requested_name` is the `client.name` the hub last
answered for. The shared functions move to the namespace of the new name
(`x` in namespace `old` becomes `x` in namespace `new`): the hub closes the
machine's sessions under the old name and the client reconnects by itself, so
calls in flight fail and the
shared functions are away for a moment, while the state reads `renaming`. A
rename that fails keeps the old name working, sets `rename_error` until another
name is saved and is asked again with the retry backoff, so a hub that was
unreachable, failed on its side or answered that it cannot rename machines (a
build before renames existed) renames the machine once it can. Configuration
entries named `<old>__*` are not moved. A client joined by an earlier build whose
`client.name` was changed since is renamed when this build first connects.

The hub project and every machine joined to the hub can call shared workers.
Calls reach the local engine as caller `mesh`, and nothing asks here first.
Sharing `ide`, `harness` or any worker that runs commands, or one of their
functions by id such as `harness::send`, gives all of them remote code
execution on this machine, so a join code is execute access to everything
shared in the mesh. A machine writes the descriptions and schemas of
its own shared functions, and every other machine lists them in the namespace
named after it. `mesh`, `mesh-mirror`, `secrets`, `configuration` and
`rbac-proxy` cannot be shared, and functions under `engine::`, `mesh::`,
`mesh-node::`, `secrets::`, `configuration::`, `rbac-proxy::` and `approval::`
are never published or mirrored. The approval gate keeps agents away only from
ids that start with `approval::`, so a mirrored `approval::resolve` would let
an agent on one machine approve another machine's agent calls. `queue::replace`
stays too, also where `queue` is shared: it runs a stored call again with other
values.
Inbound tailnet connections to the client are refused, except TCP port 9136
while `client.peer_to_peer` is on, from the hub and from the machines the hub
shows this one because both turned it on. The caller is named by its tunnel address and may
call only what this machine shares. On the tailnet the hub's own machine
accepts TCP connections only on `gateway_port`: every other port is closed to
every machine. The release build omits the network library's peer API server
(Go build tag `ts_omit_peerapiserver`), so no mesh process, hub or client,
opens a listener for it on its host. The local `III_TOKEN` is not sent to the
hub. The hub gateway is reached through a random loopback port that accepts a
connection only when its request carries a random per-process token in a
header, so other local processes and web pages cannot act as this node toward
the hub. A process that can read this worker's memory or state directory still
can; it already holds the machine's keys.

The hub hands its namespace only to a node that runs its exact version, and
nothing updates itself. On a mismatch the client's status shows the version the
hub wants and a client that starts shares nothing; a client that was already
sharing when the hub restarted on another version keeps its registrations until
it restarts. Only machines on the hub's version take part in sharing: a machine
on another version gets no mirrors, its workers stay out of the other machines'
lists and its calls through the hub are refused. A client that already shares
workers makes them callable by every machine once it runs the hub's version,
without asking again. Build with `make build`, which stamps the `package.json`
version (a plain `go build` has none and fails) and sets the release build tag,
and bump clients with the hub.

Bridging is request/response only. Channel refs in a payload or result are
refused with `channels_unsupported`; triggers, observers and events do not
cross machines; a call times out after 10 minutes on the machine that runs it,
and a caller's cancellation does not reach that machine. Only whole workers can
be shared. A mirror keeps its first description and schemas until the function
leaves the list. An owner, the hub or a machine, that shares more than 500
functions or 1 MiB of entries (ids, descriptions and schemas) is left out of
the list: other machines cannot call it, while the hub project still calls a
machine's shares. The hub admits its own shares first, then machines by name,
up to 8 MiB in all. It logs each owner left out, lists the machines under
`catalog_skipped` in its `mesh::status` and marks its own shares `too large`. A
machine may have 64 calls through the hub in flight, and 64 to each target on
the direct path; the next one fails with `mesh_busy`. These limits are fixed. Windows clients and payloads over 16 MiB
are unsupported.
Live acceptance against a running hub remains unverified.

## State and removal

The hub keeps its identity and enrollment state in
`$III_COMPOSE_DIR/data/mesh/state.json`. A client keeps its node key, credential
and pinned hub identity in `$III_COMPOSE_DIR/data/mesh-client` (0700,
`join.json` 0600).

Either side can disconnect a client:

- **On the hub**, `mesh::nodes::remove {"name":"<node>"}` or **Remove** on the
  machine's card. The machine stops sharing and loses access to everything
  shared at once, the hub refuses its keys for good, revokes its token and
  replaces the join code. It works while the
  hub has no public URL; the result then carries an empty `code`. The client
  stops and reports `removed by hub` until it leaves.
- **On the client**, `mesh::leave {}` or **Leave hub** on its Mesh page. The
  client logs out, so the hub deletes the machine's record, stops the mesh and
  the bridge, removes its mirrors, and deletes `join.json` and `mesh/`. It
  answers `{"hub_notified":true,"warning":""}`. When the hub cannot be told within 10
  seconds, or the mesh is not running, the local state is deleted all the same
  and `warning` says that the hub keeps listing the machine until it is removed
  there. A client with no enrollment answers `not joined to a hub`. A leave
  waiting behind a join attempt in flight runs before the next attempt.

After a leave the client reports `left hub` and keeps `data/mesh-client/left`,
which holds a SHA-256 digest of the join value the forgotten enrollment was made
with and the leave's warning. `mesh::status` reports that warning as its
`error` until the client joins again, after a restart too. It joins again, as a
new machine, only when `client.join` resolves to another value: the same code
or reusable token is not tried again, after a restart either. A leave cut short
by a restart keeps out all the same, deletes what it had not deleted yet and
warns that the hub may still list the machine. An enrollment saved by an earlier
build does not record its join value; for it, the first value read after the
leave counts as the old one, so leave first and store the new code afterwards.
To rejoin with the same reusable token, delete `data/mesh-client/left`.

A machine the hub removed comes back the same way: **Leave hub**, then a new
join code. A machine removed while it was offline learns it when it next
connects. Its old code and token no longer work, so a new code stored before
the leave is tried at once, whichever build saved its enrollment.

State written before 2026-11-10 may hold machine nodes. They stay listed and can
still connect. On the hub's version the hub hands them an empty worker set, so
they stop the workers they run; on another version it counts them as outdated
and pushes no update. The hub sends no drive calls and drive peers stop seeing
each other, so existing mounts stop answering. To retire such a machine, first
call `mesh::nodes::remove` while its old service still runs: the hub refuses its
keys, revokes its token and replaces the join code, and the service parks. Then
run the old binary's `sudo mesh leave` on the machine to remove its service,
mounts and state. In the reverse order the leave logs the node out, the hub
deletes its record, and `mesh::nodes::remove` fails with `no removable node`
without revoking the token or replacing the code.

Upgrade the hub before its clients, or both together: a hub of the earlier
build shares nothing with a client of this one. To downgrade a hub to a build
before 0.2.0, first remove the `share` key from its entry, even an empty list:
an earlier build refuses the entry and stops at startup. Likewise remove
`client.peer_to_peer`, even `false`, from a client before running a build
before 0.3.0, and every function id from `share` and `client.share` before
running a build before 0.3.1.

## Agent access

The [Your machines skill](skills/SKILL.md) describes machine discovery, the
namespaces and remote paths. Discovery reads are allowed. A remote call follows
the same rules as a local one, per namespace: a bare rule matches every
namespace, so the shipped read-only allows (`coder::read-file` and the other
`coder::` reads) run on every machine with no prompt, and the shipped denies,
such as `!shell::pty::*`, hold on every machine. Write `<namespace>/<pattern>`
to limit a rule to one machine, for example `laptop/shell::*`. Other remote
shell and coder calls require approval by default. Approval happens only on the
calling machine; the machine that runs the call does not ask and applies none
of its own rules. A session in `full` mode, an id approved "always" and, in
`auto` mode, an id on the configured always-allow list run without asking and
skip the deny rules too. "Always" approvals are kept by namespace and id: a
machine that later takes a removed machine's name inherits those given in its
namespace. Node control (`mesh-node`), proxy, configuration-hook and console
internals are denied to agents in every namespace.

See [NOTICE](NOTICE) for upstream provenance and licenses.

## Building the Console assets

The Go binary embeds committed `assets/page.js` and `assets/styles.css` through
its top-level assets package. A fresh `go vet`, `make test` or `make build` needs
no Node installation or frontend output. After changing `ui/`, use the pinned
repository Node/pnpm toolchain and rebuild before committing:

```sh
pnpm --filter '@iii-workers/mesh-ui...' install --frozen-lockfile
make -C mesh ui
```

The UI uses the shared Console build driver, workspace catalog and lockfile.
The Mesh E2E workflow, run by hand, rebuilds the frontend and checks that committed bundles match.
Release builds use the embedded bundles without installing frontend packages.
For browser checks, install the Console SPA's dependencies too, then run
`pnpm --dir mesh/ui test` from the repository root (it builds the page first). The check starts an
isolated local Console with controlled bus fixtures and writes screenshots to
`/tmp/mesh-task22-render` (override `MESH_UI_ARTIFACTS`). It does not verify a
real hub or tunnel.
