# tailscale

Tailscale as an iii worker. It drives the `tailscale` CLI on the Console host and exposes the whole client surface as typed `tailscale::*` functions: connectivity and peers, exit nodes and preferences, publishing local services or the Console to the tailnet with [Serve](https://tailscale.com/kb/1312/serve) or to the internet with [Funnel](https://tailscale.com/kb/1223/funnel), Taildrop file transfer, HTTPS certificates, Taildrive, accounts, tailnet lock, and updates. Through Tailscale's [admin API](https://tailscale.com/api) it also administers the whole tailnet: devices, auth keys and OAuth clients, DNS, users and settings. Every result is structured with keys and secrets stripped, every change to the network is approval-gated, and a **Tailscale** page in the Console puts the everyday actions one click away with QR codes for links.

## Install

```bash
iii call compose::add worker=tailscale
```

`iii call compose::add` declares the worker in `worker-compose.yaml` and starts it as part of the Compose project. The host needs [Tailscale](https://tailscale.com/download) installed; most functions also need the node signed in (`tailscale::login` returns the sign-in URL, `tailscale::connect` brings it up). Publishing needs MagicDNS and HTTPS certificates enabled for the tailnet; Funnel additionally needs a one-time tailnet-admin approval.

## Quickstart

Open **Tailscale** from the Console navigation or press `⌘K` and run `Open Tailscale`. The page shows the connection, the devices on your tailnet, network diagnostics, preferences, Taildrop, and publishing; its `⌘K` rows refresh, create a link, copy it, open it, and stop the route.

From a function call, ask the node what it sees:

```bash
iii call tailscale::status
iii call tailscale::peers::list online_only=true
iii call tailscale::ping target=phone count=3
```

```json
{
  "target": "phone",
  "direct": true,
  "replies": [
    { "via": "derp", "latency_ms": 41.2, "line": "pong from phone (100.64.0.2) via DERP(nyc) in 41.2ms" },
    { "via": "direct", "latency_ms": 3.4, "line": "pong from phone (100.64.0.2) via 192.0.2.7:41641 in 3.4ms" }
  ],
  "raw": "…"
}
```

Publish the Console to your own devices, then send a file to your phone:

```bash
iii call tailscale::share mode=serve https_port=443 path=/
iii call tailscale::file::send --json '{"paths":["/Users/me/report.pdf"],"target":"phone"}'
```

`tailscale::share` returns the HTTPS link and its QR code. The Console answers a host name only when its origin is listed: add the link's origin (`https://<node>.ts.net`, with `:<port>` unless it is 443) to the Console's `allowed_origins` (its `console` configuration entry); it applies without a restart. Also, `mode=funnel` publishes to the internet and needs `allow_funnel: true` in the configuration plus `confirm_public: true` on the request. `tailscale::serve::add` publishes any local port, loopback URL, or directory the same way. Stopping a Funnel route (`share::stop` / `serve::remove` with `mode=funnel`) removes public access and keeps the tailnet route; `mode=serve` removes the route. The worker never resets routes it did not create unless `serve::reset` is called with `confirm=true`.

The full catalogue lives in [`skills/SKILL.md`](https://github.com/iii-hq/workers/blob/main/tailscale/skills/SKILL.md) and in `iii call engine::workers::info name=tailscale`.

## Check what a caller may do

A tailnet policy can [grant an app capability](https://tailscale.com/kb/1537/grants-app-capabilities) to a machine or a person. A service on this node can ask for those grants and decide from them, instead of from anything the caller sends:

```bash
iii call tailscale::whois ip=100.64.0.9 capability=example.com/cap/app
```

```json
{
  "node_name": "laptop.example.ts.net",
  "user_login": "person@example.com",
  "capability_grants": [{ "role": "reader" }]
}
```

(Other fields left out.) `capability_grants` holds the values granted on this node under exactly that name, as the policy writes them. Treat an error, `[]` and a missing or `null` field (a worker from before `capability` ignores it) as not granted; a grant without values is also `[]`.

Take `ip` from the connection, never from a header or a message. Behind a TCP [Serve](https://tailscale.com/kb/1312/serve) route the peer is a loopback `ip:port`: Tailscale 1.106.2 and later resolve it while the connection is open; older versions may answer with an error.

## Configuration

Settings live in the `configuration` worker under the id `tailscale`; edit them in the Console's global Settings modal and the worker reloads without a restart. An optional `--config <file>` YAML seed is used only when the entry is first created. `III_CONFIG_NAME` gives the entry another id; `tailscale::configuration-id` returns the id in use.

```yaml
tailscale_binary: tailscale          # CLI name or absolute path
console_url: ""                      # loopback Console root that tailscale::share publishes; empty asks this project's ADE
default_https_port: 443              # port used when a publish request omits one
allow_funnel: false                  # operator lock for public Funnel routes
command_timeout_ms: 20000            # per CLI invocation
node_guard: null                     # what the worker may change on this node; null guards nothing
```

### Guard the node the worker runs on

The worker drives the node of the machine it runs on. If other services depend on that node, such as routes you published with `tailscale serve` or a server you reach over its tailnet, set `node_guard`. It lists what the worker may change on that node, and every other change to it is refused:

```yaml
node_guard:
  ports: [8443]                      # serve ports it may publish on, change or remove
  allow: [reset]                     # node-wide changes it may make
```

| `allow` entry | What it permits |
| --- | --- |
| `reset` | `serve::reset`, which then removes only the routes on the named `ports`, and fails if this node still serves on one of them (Tailscale Services, which have their own address, are not counted) |
| `funnel` | publishing with `mode=funnel`; `allow_funnel` and `confirm_public` still apply |
| `exit-node` | setting the exit node in use, or offering this node as one |
| `prefs` | any change through `prefs::set`; exit-node and shields-up changes, and turning on automatic updates, need their own entry too |
| `shields` | turning shields-up on or off |
| `login`, `logout`, `down`, `account-switch` | `login` and `connect`; `logout`; `disconnect`; `accounts::switch` |
| `update` | updating the client, or turning on automatic updates |
| `this-device` | `devices::*` changes to this node's own device |
| `cert` | fetching a certificate and its key, written to `data/tailscale/certs` under the project folder only |
| `file-send`, `file-receive`, `drive` | those functions, with files in `data/tailscale/files` under the project folder only |
| `bugreport` | sending diagnostics to Tailscale |

The guard holds for every caller, the Console page included, while approval rules only hold agents. A refused call answers `refused: …` and leaves the node as it is. A guard the worker cannot read, such as one with an unknown action, a port in quotes or a list instead of the map, allows nothing: it is stored, and the worker refuses every change to this node until it is corrected. With a guard set, `serve::add` publishes a directory only from `data/tailscale/files`. Certificates and keys go to a folder of their own beside it, so the worker cannot publish, send or share a key it wrote there. Keep links that lead elsewhere out of `data/tailscale/files`: the guard checks the path it is given, not every link beneath it, and Tailscale (1.100, for one) follows links in a folder it publishes or shares.

A caller that may change the worker's settings can also change the guard. Set `III_TAILSCALE_NODE_GUARD=required` in the worker's environment to hold such a change back until a restart. A missing guard then allows nothing, and `node_guard`, `tailscale_binary`, `allow_funnel`, `default_https_port`, `egress.tailscaled_binary` and `egress.state_dir` stay as they were at start until the worker restarts, and a change that would open, move or remove a [confined](#egress-routes) egress route, or change `check_url` or `check_seconds` beside one, leaves all of `egress` as it is; `egress::routes::set` and `egress::routes::remove` refuse such a change. The next start uses whatever is stored by then, so a caller that may change the settings must not also be able to restart the worker. `tailscale::configuration` reports the guard in force and whether it is required.

Setting a guard changes nothing the node already serves or shares, so check that no earlier route or Taildrive share holds the certificate folder.

The guard covers what this worker does to its own node. Changes to the tailnet as a whole are outside it, also where they reach this node: `users::*`, `dns::config::set`, `tailnet::settings::set` and `keys::*`. It does not stop the `tailscale` CLI, the admin console or another worker from changing the node.

## Tailnet admin API

The `devices::*`, `keys::*`, `dns::config::*`, `users::*` and `tailnet::settings::*` functions call `https://api.tailscale.com/api/v2` instead of the CLI, so they need a credential, never stored in the configuration as a value. The worker takes the first that applies:

1. `auth::get_token` with `{ "provider": "tailscale" }` (`api.auth_provider`), when a worker serves it (the worker checks `engine::functions::list` first, so an engine without one logs nothing). It answers `{ "access_token": "...", "expires_at": <unix seconds> }`, or `{ "api_key": "..." }`. This keeps the OAuth client in the vault and gives the worker only short-lived tokens.
2. An [OAuth client](https://tailscale.com/kb/1215/oauth-clients): `api.oauth_client_id` with `api.oauth_client_secret: secret://NAME` (or `env://NAME`), resolved through the [`secrets`](../secrets) worker, which must list `tailscale` among the secret's consumers. The worker exchanges it for an access token at `/api/v2/oauth/token`.
3. Only when no OAuth client is configured, an [API access token](https://tailscale.com/kb/1101/api): `api.api_key: secret://NAME`. These expire after 1 to 90 days, so an OAuth client is the better choice. A configured OAuth client whose secret cannot be resolved is an error, not a reason to use the API key.

```yaml
api:
  base_url: https://api.tailscale.com
  tailnet: "-"                        # the credential's tailnet
  auth_provider: tailscale            # empty skips auth::get_token
  oauth_client_id: ""
  oauth_client_secret: ""             # secret://TS_OAUTH_CLIENT_SECRET
  oauth_scopes: ""                    # empty takes everything the client was granted
  api_key: ""                         # secret://TS_API_KEY
  timeout_ms: 20000
```

The token is kept in memory until a minute before it expires and renewed once when the API refuses it. `base_url` takes only `https://api.tailscale.com`, since the token and the client secret go there; a loopback stand-in (for tests) also needs `III_TAILSCALE_API_LOOPBACK=1` in the worker's environment, which the settings cannot set; requests never follow a redirect and never leave it.

Give the OAuth client only the scopes for what it should do: `devices:core` and `devices:routes` for devices, `auth_keys` for auth keys, `oauth_keys` for OAuth clients, `dns`, `users`, and `feature_settings` for the tailnet settings, or their `:read` forms. Three groups of settings have [scopes of their own](https://tailscale.com/docs/reference/trust-credentials#scopes): `networking_settings` for `https_enabled`, `logs:network` for `network_flow_logging_on` and `policy_file` for `acls_externally_managed_on` and `acls_external_link`. To set tags, the client must own them in the policy's `tagOwners`.

`authorize`, `expire`, `rename`, `tags::set`, `key-expiry::set` and `ip::set` read the device back after the change and answer `{ device, applied, refreshed, refresh_error }`. A failed change is an error. Once the change has succeeded it stands: when the read back fails, the call still succeeds with `refreshed: null` and `refresh_error` saying why (`<code>: …`), so retry only `devices::get`, never the change. `dns::config::set`, `users::approve`, `suspend`, `restore`, `role::set` and `tailnet::settings::set` do the same with `{ applied, refreshed, refresh_error }`; their reads are `dns::config::get`, `users::get` and `tailnet::settings::get`.

`dns::config::set` replaces the whole DNS configuration, so it takes every field: read it with `dns::config::get`, change what you mean to change, and send it back. The two use an endpoint Tailscale's own client marks as alpha. An answer with a field this worker does not know is an error, since sending it back would erase that field. `tailnet::settings::set` changes only the settings given.

**Whoever may call `keys::create` also chooses who may read the new value.** This worker adds the manager token for the workers in `consumers`, so `secrets` accepts them. Look at `consumers` before you approve a call, and mind that "approve always" and full mode let later calls name any reader. Leave it out to keep the value to this worker; readers cannot be added later, since `secrets` does not share a secret that a worker created for itself. A worker that calls `keys::create` directly does not go through the agents' approval.

**Credentials never pass through a function.** Answers have every key, token and secret withheld (`"[withheld]"`). `keys::create` stores a new auth key or OAuth client secret in `secrets` under the name given in `store_as` and returns `secret://NAME`. An OAuth client's id is its key id.

Before it creates a key, `keys::create` checks that the name is free, that `secrets` can use its master key and, when `consumers` names other workers, that this worker can read the [manager token](https://github.com/iii-hq/workers/tree/main/secrets#who-may-change-a-secret) that takes; otherwise nothing is created. It never repeats a request that may have applied. When Tailscale got the request but does not answer, answers a 5xx, or answers a success that cannot be read, the error says the key may have been created: look for it by its description with `keys::list` and `all: true`, and delete it with `keys::delete` before trying again. Tailscale gives a create no id of its own, so give each key a unique description, and delete none when more than one could be it. When the answer of `secrets` is lost, the worker reads the secret back and compares it, so a name another writer took does not pass for the new key. If it cannot read it, the error says that the outcome is unknown. Without `all`, a credential from an OAuth client lists only OAuth clients. `keys::delete` leaves the stored secret in `secrets`, and devices that an auth key already added stay on the tailnet until `devices::delete`.

## Egress routes

An egress route sends the traffic of the programs you point at it out through a chosen exit node. The host's own Tailscale and every other program stay as they are. Each route runs a userspace `tailscaled` of its own: its own node on the tailnet, no TUN device, no root. It needs a Unix host with `tailscaled` installed, in any version but 1.100, which can send a route's traffic out directly: a route stays down on it.

Store an [auth key](https://tailscale.com/kb/1085/auth-keys) for the route's node in the [`secrets`](../secrets) worker with `tailscale` among its consumers. The tailnet policy must let that node use exit nodes (a grant to `autogroup:internet`). Then create the route and send traffic through it:

```bash
iii call tailscale::egress::routes::set --json '{"route":"home","exit_nodes":["home-router"],"auth_key":"secret://HOME_EGRESS_KEY"}'
iii call tailscale::egress::status route=home               # wait until `up` is true
curl --proxy socks5h://127.0.0.1:PORT https://example.com   # the `proxy` from that answer
```

Or let the worker make the key. Its [admin API](#tailnet-admin-api) credential needs the `auth_keys` scope, and an OAuth client must carry exactly the tag the route's node gets, or a tag that owns it in the policy's `tagOwners`. Name that tag instead of `auth_key`:

```bash
iii call tailscale::egress::routes::set --json '{"route":"home","exit_nodes":["home-router"],"tag":"tag:egress"}'
```

Whenever the route's node has to sign in, the worker makes a key for it: for one device, preauthorized, with that tag alone, valid for ten minutes. The node reads it from a file only the worker's user can read, which is removed right after; it is stored nowhere else. If Tailscale makes a key with other tags or of another kind (reusable, ephemeral or not preauthorized), or refuses the sign-in, the route stays down, `reason` says why and the worker deletes the key. A sign-in that takes too long may still go through, so its key is left to expire. The worker makes the route's next key about ten minutes later, or at once when the route's settings, `egress.state_dir` or `egress.tailscaled_binary` change or the worker restarts.

`status` returns the route's `proxy`: its port is 1055 for the first route, and another one when another route has that. The proxy forwards only while the route is up: its node is running, and its exit node is online and in use. Otherwise it refuses connections, and it cuts open ones when the route goes down. On a route that is not confined, two things can still leave directly from this machine: name lookups, when the exit node offers no DNS, and what is sent in the brief moment between the route's node stopping, its exit node withdrawing its offer, or someone else changing its exit node, and the daemon reporting it. After such a moment, a route with an HTTP port starts its daemon again, since its HTTP proxy may have kept a direct connection. The worker holds the port from the moment the route is defined. When `up` is false, `reason` says why.

**A confined route's node cannot connect past its exit node.** Otherwise `tailscaled` connects straight from this machine whenever none of its peers has a route for the address: while the exit node is expired, unapproved or removed, and while the node is signed out. The worker refuses connections as soon as the daemon reports that, which can be too late for the first ones. With `confined: true` the Linux kernel ([Landlock](https://docs.kernel.org/userspace-api/landlock.html)) lets the daemon open TCP connections to one port of this machine only, where the worker leads it to Tailscale's control server and to the relays that server names, on port 443. Those are Tailscale's own and any that the tailnet's policy adds (`derpMap`), so who may change that policy may have the daemon connect to another place there. What a program sends through the route never goes that way. The daemon also cannot read this machine's list of name servers, and before each request the worker makes sure that it still cannot and that no name server listens on port 53 of this machine, so it looks no names up from here. A firewall that sends that port elsewhere is noticed at the start and at each `check_seconds`. Rare gaps remain for names alone: such a change in the instant between that look and the daemon's own lookup, a list that can be read for a moment between two requests, and a firewall that sends port 53 to a name server that takes longer than 200 ms. The look reads the kernel's table of UDP sockets, so it takes longer the more of them the worker's network has: roughly 2 ms with 500, 13 ms with 2,000, and with 15,000 or more a confined route may not come up at all. Nobody can ask it for port 53, where it would answer for the tailnet's own names. The route's callers may ask for TCP connections only (`ports` narrows them to the ports you name), and the route has no HTTP proxy. UDP stays open for the daemon itself, since that is how it reaches its exit nodes.

If you pass the `exit_nodes` you saw in `routes::list` as `expected_exit_nodes`, `routes::set` returns `conflict:` and saves nothing if the list changed, even in order alone, or the route was removed. This covers changes made through this worker; a `configuration::set` from elsewhere in the same instant is not seen.

`confined`, `ports` and `locked` are set in the worker's settings, not by `routes::set`. A route with a setting that does not exist stays down and `reason` names it, unless that setting is off (0, `false` or empty), so a misspelled `confined` or `locked` never goes unnoticed.

Confinement does not choose the exit node: that is the one the route's settings name. `egress::verify` still fetches `check_url` once without the route, from the worker itself.

A confined route needs Linux 6.7 or newer with Landlock switched on, no name server on port 53 of the machine's own loopback address (`127.0.0.1` or `::1`), and no `HTTPS_PROXY` or similar in the worker's environment. Otherwise it stays down and `reason` says what is missing. `status` reports `confined: true` while the route's daemon runs that way. The daemon can no longer ask a router to open a port over UPnP, which it does over TCP, so more of its traffic may go through Tailscale's relays behind such a router.

A confined route's node sends Tailscale no logs (`--no-logs-no-support`). On a tailnet that requires them, with [network flow logs](https://tailscale.com/kb/1219/network-flow-logs) on, the route stays down and `reason` says so. Once they are off it comes back by itself.

Set `III_TAILSCALE_CONFINE_ROUTES=443` in the worker's environment to confine every egress route to these ports (several with commas), whatever its settings say. The stored settings stay as they are. Set `III_TAILSCALE_NODE_GUARD=required` with it: otherwise whoever may change the settings can still name another `tailscale_binary` or `egress.tailscaled_binary`, which the worker then runs.

**An exit node can drop a new connection without an answer.** Tailscale's userspace network stack does so when the connection repeats one, from the same port to the same destination, that the destination closed first less than a minute ago ([tailscale#22083](https://github.com/tailscale/tailscale/issues/22083)). The route's node picks its ports at random, so it happens by chance. If a connection through the SOCKS5 port is not open after a second, the worker asks the node for a second one and uses whichever opens first. What the program sends goes over that one alone. The destination may see the other open and close without a byte. A destination that cannot be reached is reported as soon as without the second. The HTTP port does not do this.

A route is a setting, so it can also be written in the configuration:

```yaml
egress:
  tailscaled_binary: tailscaled       # name or absolute path
  state_dir: ""                       # each route's node state; empty: data/tailscale-egress in the project folder; for one worker only; a daemon's socket goes here, so keep the path under about 70 characters
  check_seconds: 5                    # how often each route's node is read
  check_url: https://api.ipify.org    # a page that answers with the caller's public address
  routes:
    home:
      exit_nodes: [home-router]       # in order: host name, MagicDNS name or Tailscale IP
      on_down: fail-closed            # or fail-over: use the next exit node that is online
      switch_back_minutes: 10         # fail-over: how long an earlier one must be back first, or one that failed its probes is passed over
      socks5_port: 1055               # on loopback; every route needs its own
      http_port: 0                    # an HTTP proxy as well; 0: none
      wireguard_port: 0               # the node's UDP port, on every interface; 0: the system picks
      probe_seconds: 0                # fetch check_url through the route this often; 0: off
      probe_failures: 2               # failed probes in a row before the exit node counts as down
      auth_key: secret://HOME_EGRESS_KEY  # used when the node has to sign in
      tag: ""                         # instead of auth_key: make a one-time key with this tag
      hostname: ""                    # empty: iii-egress-<route>
      confined: false                 # Linux: the node cannot connect past its exit node, whatever state it is in
      ports: []                       # destination ports callers may ask for, over TCP only; empty: any
      expect_addresses: []            # addresses egress::verify must see
      locked: false                   # true: keep the route as it is until the worker restarts
```

`egress::verify` fetches `check_url` through the route and reports the public address the page saw. That address must be one of `expect_addresses` or, when the list is empty, a public endpoint the tailnet shows for the exit node. `verify` also fetches the page without the route: when both answers are the same address, the exit node cannot be told apart from this machine, and `ok` is false. If the page cannot be fetched without the route, `direct_note` says why, and only an address in `expect_addresses` still passes.

Lock a route when a site must never see another address, and on Linux confine it as well: `locked` keeps its settings, `confined` keeps its node from connecting past the exit node. While the worker runs with `locked: true`, the route keeps every setting it has, and `routes::set`, `routes::remove` and `egress::use` refuse it. `tailscale_binary` and everything else under `egress` stay as well, except the other routes. If the route has a `tag`, `api` stays too: another credential would sign its node in to another tailnet, where the exit node's name can belong to another machine. A change of any of these in the stored settings, the lock included, counts from the next start. If the stored settings do not fit beside a locked route, such as another route on its port or one that names its own node like the locked route's exit node, the worker keeps all the settings it has and logs why. A locked route with `on_down: fail-over` still moves between its own exit nodes. The lock holds the exit node's name or address, not the device: whatever the tailnet gives that name or address to is what the route uses. Name the exit nodes by Tailscale IP or full MagicDNS name: a plain host name stops naming a machine once a second one has it. It also holds the references to the auth key and to the credential in `api`, not what is behind them. A lock stored while the worker runs counts once the worker has read it, and the route takes on its settings at its next check.

`egress::exit-nodes::list` returns the exit nodes the route's own node sees, which can differ from this machine's when the route is on another tailnet. `egress::use` sends a route through another of its exit nodes for a while.

Under **Egress routes**, the Tailscale page shows this server's exit node and when it was read. Reload to check it again. Each route shows which exit node it uses or why it is down, and updates when the worker reports a change. Open a route to see its proxy and, unless it is locked, choose its first exit node. The others stay in the list after it, with any `${VAR}` in `exit_nodes` written out. Another page can open it there with `host.panels.open({ pageId: 'tailscale', context: { section: 'egress-routes', route: 'home' } })`, which opens and focuses that route.

The daemons stop with the worker. After SIGTERM they get three seconds and are then killed, and the worker exits within about six. On Linux a daemon also dies with a worker that was killed outright, unless its binary is set-user-ID, set-group-ID or has file capabilities. Otherwise a daemon left behind keeps running until its route next starts, which stops it first.

Each daemon writes a log, `tailscaled.log` in the route's state folder. Past 10 MB the worker moves it to `tailscaled.log.old`, over the last one.

Removing a route stops its node and keeps its state folder. The node stays in the tailnet until you remove it there.

### Observing events

`tailscale::egress::on-changed` carries the route's state whenever it changes, including when the route goes down, switches exit nodes or reports a different reason. A backup changing its `online` status also triggers an event, and `exit_nodes` gives each configured `name` in order with `online` set to `null` when the route's node cannot tell. It takes no observer arguments. Filter on `input.route`, `input.up` or `input.cause`. Observe first, then read `tailscale::egress::status` once because earlier changes are not replayed. A change during that read can reach you both ways. Compare the states and skip any `event_id` you have already handled.

## Run from source with compose

Workers in this repository run locally through [`iii compose`](https://github.com/iii-hq/workers/blob/main/harness/DEVELOPMENT.md). Add a container after the ADE worker:

```yaml
containers:
  tailscale:
    worker: path://../tailscale
    start_after:
      - ade
    environment:
      RUST_LOG: info
    scripts:
      run: cargo run --locked --bin tailscale
```

The first build runs `pnpm install && pnpm build` inside `ui/` (Node 22 on PATH); set `SKIP_UI_BUILD=1` to reuse an existing `ui/dist`. `III_TAILSCALE_UI_WATCH=1` hot-reloads the page from `ui/dist` into open Console tabs while `pnpm --dir ui watch` runs.

## Security

- Read-only functions (status, peers, netcheck, ping, whois, DNS, preferences, route list, Taildrop targets, lock status, accounts, metrics) are allowed for agents by default. Connect, login, logout, publishing, route removal, preference changes, exit node, Taildrop, Taildrive, certificates, account switch, and update need approval.
- Serve routes are reachable only by devices your tailnet policy admits and carry `Tailscale-User-Login` / `Tailscale-User-Name` headers. Funnel routes are public and carry no identity headers; both locks (`allow_funnel` and `confirm_public`) are required and the page confirms before publishing.
- `egress::status`, `verify`, `exit-nodes::list` and `routes::list` are allowed for agents by default; `use`, `routes::set` and `routes::remove` need approval. `routes::set` with a `tag` also has the worker make auth keys with that tag. An egress proxy listens on loopback without a password, so any program on the machine can use it. So does the proxy of the route's own `tailscaled` behind it, on a port of its own, where a confined route's limits on ports and UDP do not hold.
- `serve::add` targets must be a local port, a loopback URL, or an absolute path; the Console target for `share` must be a loopback URL pointing at the Console root.
- A `whois` that names a `capability` needs approval for agents, since it reads what the tailnet policy grants a machine. A worker that calls it directly does not go through these rules.
- Responses never include node keys, private keys, or login secrets, nor capability maps beyond the grants of the one capability `whois` is asked for; `tailscale debug prefs` is read for preferences and its `Config` block is dropped.
- Nobody can observe the `keys::*` functions and `egress::routes::set`, and a value they reject as invalid is not repeated in the error, since it may be a key pasted by mistake. For the same reason the worker turns off the payloads the SDK records with every call, for all its functions and whatever `III_DISABLE_TRACE_PAYLOADS` says, and keeps whole messages out of its own log, even with `RUST_LOG=trace`. A span keeps the function's name, how long it took and an error's message. Who calls them may still record what it sent in a trace of its own.
- No admin API function is allowed for agents by default, reads (`devices::list`, `get`, `routes::list`, `keys::list`, `get`, `dns::config::get`, `users::list`, `get`, `tailnet::settings::get`) included. An agent's call waits for approval, unless its session runs in full mode or somebody already allowed it. To hold these calls in full mode too, list them under `always_ask` in the `approval-gate` configuration. While that list has an entry, agents cannot write configuration either, and a person's "approve always" for a function still lets its calls through in that session. With an admin credential, the reads see every user's login, hostnames, subnet routes, what each auth key and OAuth client may do, internal domains and security settings across the credential's whole inventory, not just the peers this node sees. An operator who wants agents to read that inventory grants those reads in `iii-permissions.yaml` explicitly. Changing a device's tags or routes, the DNS, a user or a tailnet setting can cut devices off, including the one you are on. The admin console is reachable over the internet to undo most of it, by an admin who is not suspended and from a device whose DNS still works; deleting a user cannot be undone.
