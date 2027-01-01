# tailscale

Tailscale as an iii worker. It drives the `tailscale` CLI on the Console host and exposes the whole client surface as typed `tailscale::*` functions: connectivity and peers, exit nodes and preferences, publishing local services or the Console to the tailnet with [Serve](https://tailscale.com/kb/1312/serve) or to the internet with [Funnel](https://tailscale.com/kb/1223/funnel), Taildrop file transfer, HTTPS certificates, Taildrive, accounts, tailnet lock, and updates. Through Tailscale's [admin API](https://tailscale.com/api) it also administers the whole tailnet: devices, auth keys and OAuth clients, DNS, users, settings and the access policy. Every result is structured with keys and secrets stripped, every change to the network is approval-gated, and a **Tailscale** page in the Console puts the everyday actions one click away with QR codes for links.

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

A caller that may change the worker's settings can also change the guard. Set `III_TAILSCALE_NODE_GUARD=required` in the worker's environment to hold such a change back until a restart. A missing guard then allows nothing, and `node_guard`, `tailscale_binary`, `allow_funnel` and `default_https_port` stay as they were at start until the worker restarts. The next start uses whatever is stored by then, so a caller that may change the settings must not also be able to restart the worker. `tailscale::configuration` reports the guard in force and whether it is required.

Setting a guard changes nothing the node already serves or shares, so check that no earlier route or Taildrive share holds the certificate folder.

The guard covers what this worker does to its own node. Changes to the tailnet as a whole are outside it, also where they reach this node: `users::*`, `dns::config::set`, `tailnet::settings::set`, `policy::*` and `keys::*`. It does not stop the `tailscale` CLI, the admin console or another worker from changing the node.

## Tailnet admin API

The `devices::*`, `keys::*`, `dns::config::*`, `users::*`, `tailnet::settings::*` and `policy::*` functions call `https://api.tailscale.com/api/v2` instead of the CLI, so they need a credential, never stored in the configuration as a value. The worker takes the first that applies:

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
  policy_required_tests: []           # tests every saved policy must also pass
```

The token is kept in memory until a minute before it expires and renewed once when the API refuses it. `policy::set` and `policy::rollback` take a new token for each call and do not renew it, so that a save cannot move to another tailnet halfway. `base_url` takes only `https://api.tailscale.com`, since the token and the client secret go there; a loopback stand-in (for tests) also needs `III_TAILSCALE_API_LOOPBACK=1` in the worker's environment, which the settings cannot set; requests never follow a redirect and never leave it.

Give the OAuth client only the scopes for what it should do: `devices:core` and `devices:routes` for devices, `auth_keys` for auth keys, `oauth_keys` for OAuth clients, `policy_file` for the access policy, `dns`, `users`, and `feature_settings` for the tailnet settings, or their `:read` forms. Three groups of settings have [scopes of their own](https://tailscale.com/docs/reference/trust-credentials#scopes): `networking_settings` for `https_enabled`, `logs:network` for `network_flow_logging_on` and `policy_file` again for `acls_externally_managed_on` and `acls_external_link`. To set tags, the client must own them in the policy's `tagOwners`.

`authorize`, `expire`, `rename`, `tags::set`, `key-expiry::set` and `ip::set` read the device back after the change and answer `{ device, applied, refreshed, refresh_error }`. A failed change is an error. Once the change has succeeded it stands: when the read back fails, the call still succeeds with `refreshed: null` and `refresh_error` saying why (`<code>: …`), so retry only `devices::get`, never the change. `dns::config::set`, `users::approve`, `suspend`, `restore`, `role::set` and `tailnet::settings::set` do the same with `{ applied, refreshed, refresh_error }`; their reads are `dns::config::get`, `users::get` and `tailnet::settings::get`.

`dns::config::set` replaces the whole DNS configuration, so it takes every field: read it with `dns::config::get`, change what you mean to change, and send it back. The two use an endpoint Tailscale's own client marks as alpha. An answer with a field this worker does not know is an error, since sending it back would erase that field. `tailnet::settings::set` changes only the settings given.

**Whoever may call `keys::create` also chooses who may read the new value.** This worker adds the manager token for the workers in `consumers`, so `secrets` accepts them. Look at `consumers` before you approve a call, and mind that "approve always" and full mode let later calls name any reader. Leave it out to keep the value to this worker; readers cannot be added later, since `secrets` does not share a secret that a worker created for itself. A worker that calls `keys::create` directly does not go through the agents' approval.

**Credentials never pass through a function.** Answers have every key, token and secret withheld (`"[withheld]"`). `keys::create` stores a new auth key or OAuth client secret in `secrets` under the name given in `store_as` and returns `secret://NAME`. An OAuth client's id is its key id. The policy file is the exception: `policy::get` answers it, and `state` keeps it, exactly as stored, since a save would otherwise lose what was withheld. Do not write a credential into it, in a comment either.

Before it creates a key, `keys::create` checks that the name is free, that `secrets` can use its master key and, when `consumers` names other workers, that this worker can read the [manager token](https://github.com/iii-hq/workers/tree/main/secrets#who-may-change-a-secret) that takes; otherwise nothing is created. It never repeats a request that may have applied. When Tailscale got the request but does not answer, answers a 5xx, or answers a success that cannot be read, the error says the key may have been created: look for it by its description with `keys::list` and `all: true`, and delete it with `keys::delete` before trying again. Tailscale gives a create no id of its own, so give each key a unique description, and delete none when more than one could be it. When the answer of `secrets` is lost, the worker reads the secret back and compares it, so a name another writer took does not pass for the new key. If it cannot read it, the error says that the outcome is unknown. Without `all`, a credential from an OAuth client lists only OAuth clients. `keys::delete` leaves the stored secret in `secrets`, and devices that an auth key already added stay on the tailnet until `devices::delete`.

**Access policy.** A wrong policy can cut you off from your own machines, so `policy::set`:

- takes the etag from `policy::get` and refuses when the policy changed since;
- validates the new policy with its own tests plus `api.policy_required_tests`, and saves nothing when one fails, or when Tailscale's answer is not one the worker knows (warnings alone do not stop a save);
- first keeps the version it replaces, and saves nothing until the [`state`](https://github.com/iii-hq/workers/tree/main/state) worker says that version is persisted.

`policy::rollback` restores the kept version by the `rollback_id` that `set` returned, with the same validation, and keeps what it replaces in turn. One version is kept, whatever the tailnet: the one the last save replaced. While a save may not have gone through, the versions kept before it stay as well. It refuses when the policy was changed again since, unless `force=true`, and restores only on the tailnet that kept it, even with `force`: the one named in `api.tailnet`, or with `-` the one whose devices the credential lists (so `-` needs `devices:core:read`). A version kept under another `api.tailnet` counts as another tailnet's, also when both name the same one: set it back to restore that version.

- **The save went through** once `set` answers. `recorded: false` with a `record_error` means only that the new version was not noted beside the kept one: do not save again; `rollback` may then ask for `force=true`.
- **An error that names a `rollback_id`** and says the policy may have been saved means the admin API gave no answer to the save, or a 5xx. Read `policy::get` before anything else. If the policy was saved, that `rollback_id` with `force=true` undoes it. If it was not, what was kept before is still kept, under the `rollback_id` it had.
- **Any other error from the function** means the policy was not changed, and the earlier rollback point stays or is put back. The error says so when `state` did not confirm that.
- **A call that timed out on the caller's side** says nothing: the save goes on in the worker and can still land. A save makes several admin API requests, each up to `api.timeout_ms`, so give the call a longer timeout, and read `policy::get` after one that ran out.

Keeping the version needs `state` 0.24.0 or newer, with storage that outlives the worker; `set` and `rollback` refuse anything else. `state` 0.23 can confirm a write it holds only in memory (`store_method: in_memory`), and nothing in its answer tells the two apart. With the `redis` adapter, whether the version survives a restart of Redis is up to Redis's own persistence settings. One gap is left on the very first use: `state` writes the claim on the scope (below) at its next periodic save, a few seconds later by default. If it is killed before that, the scope is no longer reserved when `state` is back: the public `state::*` functions can read a version kept in between, without the approval `policy::get` needs, until this worker claims the scope anew (when it starts, or at the next `set` or `rollback`). That claim drops the version, so it cannot be rolled back to either.

The kept version lives in a scope the worker claims (`state::claim-namespace`), out of reach of the public `state::*` functions except in the gap above; the first claim drops what was there before. The claim's own accessors (`tailscale::state::*`) do not check their caller, so another worker could still write there; `iii-permissions.yaml` denies them to agents, the harness lets no agent call or observe them, and `fp::pipe` and `code-runner` refuse them too.

Use the required tests so that no policy can take your own access away. An entry without a `src`, or with nothing in `accept` and `deny`, is refused, since it would guard nothing:

```yaml
api:
  policy_required_tests:
    - src: you@example.com
      accept: ["tag:server:22", "tag:server:443"]
```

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
- `serve::add` targets must be a local port, a loopback URL, or an absolute path; the Console target for `share` must be a loopback URL pointing at the Console root.
- A `whois` that names a `capability` needs approval for agents, since it reads what the tailnet policy grants a machine. A worker that calls it directly does not go through these rules.
- Responses never include node keys, private keys, or login secrets, nor capability maps beyond the grants of the one capability `whois` is asked for; `tailscale debug prefs` is read for preferences and its `Config` block is dropped.
- Nobody can observe the `keys::*` functions, and a value they reject as invalid is not repeated in the error, since it may be a key pasted by mistake. For the same reason the worker turns off the payloads the SDK records with every call, for all its functions and whatever `III_DISABLE_TRACE_PAYLOADS` says, and keeps whole messages out of its own log, even with `RUST_LOG=trace`. A span keeps the function's name, how long it took and an error's message. Who calls them may still record what it sent in a trace of its own.
- Nobody can observe the `policy::*` functions: an observer would get the policy without the approval a call needs.
- No admin API function is allowed for agents by default, reads (`devices::list`, `get`, `routes::list`, `keys::list`, `get`, `dns::config::get`, `users::list`, `get`, `tailnet::settings::get`, `policy::get`, `validate`, `preview`) included. An agent's call waits for approval, unless its session runs in full mode or somebody already allowed it. To hold these calls in full mode too, list them under `always_ask` in the `approval-gate` configuration. While that list has an entry, agents cannot write configuration either, and a person's "approve always" for a function still lets its calls through in that session. With an admin credential, the reads see every user's login, hostnames, subnet routes, what each auth key and OAuth client may do, internal domains and security settings across the credential's whole inventory, not just the peers this node sees, and the three of `policy::*` show the people, groups and tags of the access policy. An operator who wants agents to read that inventory grants those reads in `iii-permissions.yaml` explicitly. Changing the policy, a device's tags or routes, the DNS, a user or a tailnet setting can cut devices off, including the one you are on. The admin console is reachable over the internet to undo most of it, by an admin who is not suspended and from a device whose DNS still works; deleting a user cannot be undone.
