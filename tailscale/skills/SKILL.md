---
name: tailscale
description: >-
  Operate this host's Tailscale node and administer the whole tailnet from iii:
  connectivity and peers, exit nodes and preferences, Serve and Funnel,
  Taildrop, certificates, and through the admin API every device and its
  routes, auth keys and OAuth clients, the tailnet's DNS, users and settings.
  Use it for anything a person would otherwise do with the `tailscale` CLI, the
  Tailscale app or the admin console.
---

# tailscale

The tailscale worker drives the installed `tailscale` CLI on the Console host
and exposes its whole surface as typed functions, plus a Console page; its
tailnet functions use Tailscale's admin API and act on every device. Every
function returns structured data with keys, secrets, and capability maps
stripped (`whois` returns the grants of the one capability it is asked for);
every command that changes network reachability or node behaviour is
approval-gated. Requires Tailscale installed on the host; most functions also
need the node signed in and connected.

Publishing has two visibilities. Serve is tailnet-only: reachable by devices
signed into this tailnet, with Tailscale identity headers on every request.
Funnel is public: reachable by anyone with the link, no identity headers,
ports 443/8443/10000 only, and it needs `allow_funnel` in the worker
configuration plus `confirm_public` on the request. Stopping a Funnel route
removes public access and keeps the tailnet route; stopping a Serve route
removes it entirely. The worker never runs `serve reset` or `funnel reset`
unless `serve::reset` is called with `confirm=true`.

## When to Use

- A person asks whether Tailscale is connected, which devices are on the
  tailnet, what this node's Tailscale IP or MagicDNS name is, or why a peer
  is slow (DERP relay vs direct path).
- A person wants a link or QR code to open the Console, or any local port,
  service, or directory, on another device.
- A person wants to route traffic through an exit node, accept or advertise
  subnet routes, change hostname, shields-up, SSH, DNS, or auto-update.
- A person wants to send a file to another device or collect files from the
  Taildrop inbox, get an HTTPS certificate for this node, switch accounts,
  check tailnet lock, or update the client.
- A person wants a device approved, tagged or removed, its routes enabled, or
  an auth key or OAuth client created, listed or revoked.
- A person wants a user approved, suspended or given a role, or the tailnet's
  DNS or settings read or changed.
- A program's traffic must leave from another place, such as a home address,
  while the rest of the host stays as it is.

## Boundaries

- Read functions (`status`, `peers::list`, `netcheck`, `ping`, `whois`,
  `dns::status`, `prefs::get`, `serve::list`, …) are allowed by default.
  Everything else changes the node or the network and is approval-gated; do
  not chain approvals for a person, ask once per action.
- `whois` with a `capability` goes to approval: it reads the tailnet policy.
- No `devices::*`, `keys::*`, `dns::config::*`, `users::*` or
  `tailnet::settings::*` function is allowed by default, reads included, since
  the admin API reads everything the credential sees. A call waits for approval
  unless the session runs in full mode or it was already allowed.
- A device write that answers `refreshed: null` has applied; `refresh_error`
  says why the read back failed. Retry only `devices::get`, never the change.
- Never publish anything publicly (`mode: funnel`) without the person's
  explicit yes in that conversation, and say that anyone with the link can
  open it.
- Funnel needs a one-time tailnet-admin approval; `share`/`serve::add` return
  `stage: authorization_required` with the approval URL until that is done.
- `tailscale up` refuses flags when non-default preferences exist, so
  `connect` runs it bare; change preferences with `prefs::set`, never by
  reconnecting.
- Taildrive commands are rejected by the macOS GUI app (it manages Taildrive
  in its own settings); expect an error there.
- `serve::add` targets must be a local port, a loopback URL, or an absolute
  path; `file::send` paths and `cert` output paths must be absolute.
- The worker does not run `tailscale ssh`, `nc`, or `web`, and it does not
  edit the tailnet policy file.
- Tag, route, DNS, user and settings changes can cut devices off, the person's
  own included.
- Before sending through an egress route, call `egress::status` and stop when
  `up` is false. `routes::set` takes the name of the secret that holds the
  auth key, never the key.
- When editing a route, pass the list you saw as `expected_exit_nodes` and
  on `conflict:` read `routes::list` again and check the choice before retrying.
- Two settings hold an egress route: `locked` keeps its settings as they are
  until the worker restarts, and `confined` (Linux) keeps its node from
  connecting past its exit node. Either can be on without the other.
- An answer starting with `refused:` comes from the operator's `node_guard`
  setting or a locked egress route, and holds for every caller: report it, do
  not look for another way.

## Functions

Node and session:

- `tailscale::status` — connectivity, node identity, health, Funnel allowed, peer counts, exit node in use, active routes.
- `tailscale::configuration` — non-secret worker settings, the node guard in force, and the raw Serve configuration.
- `tailscale::connect` / `tailscale::disconnect` — `tailscale up` / `tailscale down`; connect returns a sign-in URL when the node needs a login.
- `tailscale::login` / `tailscale::logout` — start a sign-in (returns the browser URL) or expire the node key.
- `tailscale::version` — installed client version, optionally the latest upstream release.
- `tailscale::ip` — Tailscale IPs of this node or of a peer.
- `tailscale::netcheck` — UDP, IPv4/IPv6, NAT mapping, port mapping, preferred DERP and relay latencies.
- `tailscale::ping` — ping a peer at the Tailscale layer; each reply says DERP or direct.
- `tailscale::whois` — machine and user behind a Tailscale IP; with `capability`, what the tailnet policy grants that machine on this node under that app capability.
- `tailscale::dns::status` / `tailscale::dns::query` — MagicDNS and split-DNS configuration; resolve a name through the forwarder.

Peers and preferences:

- `tailscale::peers::list` — devices on the tailnet with IPs, OS, online state, tags, exit-node offers, relay, traffic counters.
- `tailscale::exit-node::list` / `tailscale::exit-node::suggest` / `tailscale::exit-node::set` — exit nodes on offer, the best one, and switching or clearing the one in use.
- `tailscale::prefs::get` / `tailscale::prefs::set` — read the node's preferences; change only the fields given (`tailscale set`).

Publishing:

- `tailscale::share` / `tailscale::share::stop` — publish or stop the iii Console on a port and path.
- `tailscale::serve::list` / `tailscale::serve::add` / `tailscale::serve::remove` — list every route; publish any local port, loopback URL, or directory; remove one route.
- `tailscale::serve::reset` — remove every Serve and Funnel route on this node (with a node guard, those on the ports it names); needs `confirm=true`.

Files and certificates:

- `tailscale::file::targets` / `tailscale::file::send` / `tailscale::file::receive` — Taildrop: who accepts files, send files to a device, move inbox files into a directory.
- `tailscale::cert` — fetch a Let's Encrypt certificate and key for one of this node's MagicDNS domains.
- `tailscale::drive::list` / `tailscale::drive::share` / `tailscale::drive::unshare` — Taildrive directory shares.

Administration:

- `tailscale::lock::status` — tailnet lock state and this node's tailnet-lock key.
- `tailscale::accounts::list` / `tailscale::accounts::switch` — accounts signed in on this device; switch the active one.
- `tailscale::update` — update the client, or `dry_run=true` to see what would change.
- `tailscale::bugreport` — a shareable diagnostic identifier for Tailscale support.
- `tailscale::metrics` — client metrics in Prometheus text format.

Tailnet (admin API):

- `tailscale::devices::list` / `tailscale::devices::get` / `tailscale::devices::routes::list` — every device: owner, OS, tags, online, last seen, key expiry, routes and exit node.
- `tailscale::devices::authorize` / `tailscale::devices::delete` / `tailscale::devices::expire` / `tailscale::devices::rename` / `tailscale::devices::tags::set` / `tailscale::devices::ip::set` / `tailscale::devices::key-expiry::set` / `tailscale::devices::routes::set` — approve, remove or expire a device; change its name, tags, IPv4 or key expiry; enable its subnet routes or exit node.
- `tailscale::keys::list` / `tailscale::keys::get` / `tailscale::keys::create` / `tailscale::keys::delete` — list, read, create or revoke auth keys and OAuth clients.
- `tailscale::dns::config::get` / `tailscale::dns::config::set` — the DNS of the whole tailnet; `dns::status` is this node's view.
- `tailscale::users::list` / `tailscale::users::get` — who is in the tailnet.
- `tailscale::users::approve` / `tailscale::users::suspend` / `tailscale::users::restore` / `tailscale::users::delete` / `tailscale::users::role::set` — let a user in, lock them out or back in, remove them for good, change their role.
- `tailscale::tailnet::settings::get` / `tailscale::tailnet::settings::set` — tailnet-wide settings, such as device approval and key duration.

Egress routes:

- `tailscale::egress::routes::list` / `tailscale::egress::routes::set` / `tailscale::egress::routes::remove` — the routes out through a chosen exit node, each with a proxy on loopback; create, change or remove one. Its node signs in with `auth_key` (`secret://NAME`), or with a one-time key the worker makes when `tag` is given.
- `tailscale::egress::status` / `tailscale::egress::verify` — whether a route is up and its proxy; which public address its traffic leaves from.
- `tailscale::egress::exit-nodes::list` — which exit nodes a route's own node sees, to choose what goes into its `exit_nodes`.
- `tailscale::egress::use` — send a route through another of its exit nodes for a while.
- `tailscale::egress::on-changed` — an egress route went up or down or changed exit node.

## Observing events

Observe `tailscale::egress::on-changed` when something must react as an egress
route goes down or comes back: pause a job that sends through it, or tell a
person. It saves polling `egress::status`, also after `egress::use`: a switch
usually returns with the route still down, and the event says when it is up.
To watch backups while the route stays up, compare `exit_nodes` across
events and treat `online: null` as unknown.
Before a single request, `egress::status` is enough.

Register the target function, then observe the event for the route you use:

```typescript
iii.observe(
  {
    function_id: 'tailscale::egress::on-changed',
    filters: { 'output.route': { $eq: 'home' } },
    capture: ['output'],
  },
  'jobs::on-route-changed',
)
```

Once the observer is active, read `egress::status` once because earlier
changes are not replayed. Compare the answer with any event that arrived
during the read and skip an `event_id` you have already handled.

The event carries the route's whole state (`get function info` has its shape)
and follows a change at the worker's next check, usually within
`egress.check_seconds`. The route's proxy refuses connections while the route
is down. What can still leave directly, on a route that is not `confined` in the
settings: name lookups, when the exit node offers no DNS, and what is sent
before the route's daemon reports a change.
