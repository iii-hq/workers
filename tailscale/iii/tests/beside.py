# A stand-in for the admin API of a tailnet, and one for the `tailscale` command, which writes down how it was called.
import http.server, threading, urllib.parse
seen, lock = {}, threading.Lock()
def device(**more): return {"id": "1", "nodeId": "nHub", "name": "hub.example.ts.net", "hostname": "hub", "user": "me@example.com", "os": "linux", "clientVersion": "1.90.0", "addresses": ["100.64.0.1", "fd7a::1"], "authorized": True, "created": "2026-01-01T00:00:00Z", "lastSeen": "2026-02-01T00:00:00Z", "expires": "2026-07-01T00:00:00Z", "keyExpiryDisabled": False, "updateAvailable": True, "isExternal": False, "tags": ["tag:hub"], "advertisedRoutes": ["10.0.0.0/8", "0.0.0.0/0", "::/0"], "enabledRoutes": ["0.0.0.0/0", "::/0"], "connectedToControl": True, **more}
class Fake(http.server.BaseHTTPRequestHandler):
    """/tmp/<the folder of the mesh> does not fit: the address of the API has no path. So each mesh has a port of its own."""
    protocol_version = "HTTP/1.1"
    def log_message(s, *a): pass
    def say(s, status, body=b"", kind="application/json", **h):
        s.send_response(status); s.send_header("content-type", kind)
        for k, v in h.items(): s.send_header(k, v)
        s.send_header("content-length", str(len(body))); s.end_headers(); s.wfile.write(body)
    def do(s):
        body = s.rfile.read(int(s.headers.get("content-length", 0))).decode(); u = urllib.parse.urlsplit(s.path); me = s.server.server_port
        with lock: seen.setdefault(me, []).append([s.command, s.path, s.headers.get("authorization"), s.headers.get("content-type"), json.loads(body) if body[:1] == "{" else sorted(body.split("&"))])
        j = lambda v, status=200: s.say(status, json.dumps(v).encode())
        p = u.path.removeprefix("/api/v2")
        if p == "/oauth/token": return j({"access_token": f"tok-{len(seen[me])}", "expires_in": 3600}) if "good" in body else j({"message": "no tskey-client-abc here"}, 401)
        if p.startswith("/tailnet/"): return j({"devices": [device(), device(id="2", nodeId="nLab", name="lab.example.ts.net", tags=[], connectedToControl=False, lastSeen="2020-01-01T00:00:00Z")]})
        d, _, rest = p.removeprefix("/device/").partition("/")
        if d == "nRenew": return j({"message": "API token invalid"}, 401) if len([x for x in seen[me] if "nRenew" in x[1]]) % 2 else j(device(nodeId=d))
        if d in ("n401", "n403", "n404", "n409", "n429", "n503", "n418"): return j({"message": f"no such thing for {s.headers['authorization'][7:]}, tskey-auth-x"}, int(d[1:]))
        if d == "nText": return s.say(200, b"<h1>hi</h1>", "text/html")
        if d == "nBad": return s.say(200, b"{no", "application/json")
        if d == "nEmpty": return s.say(200)
        if d == "nMoved": return s.say(302, Location="http://localhost:1/x")
        if d == "nSlow": time.sleep(3); return j(device())
        if d == "nHalf" and s.command == "POST": s.send_response(200); s.send_header("content-length", "99"); s.end_headers(); s.wfile.write(b"{"); s.close_connection = True; return
        if rest == "routes": return j({"advertisedRoutes": ["10.0.0.0/8", "0.0.0.0/0", "::/0"], "enabledRoutes": json.loads(body)["routes"] if body else ["10.0.0.0/8"]})
        j({} if s.command == "POST" else device(nodeId=d))
    def safe(s):
        try: s.do()
        except OSError: s.close_connection = True
    do_GET = do_POST = do_DELETE = safe
class Many(http.server.ThreadingHTTPServer): daemon_threads = True; request_queue_size = 64
def service_of(m): f = Many(("127.0.0.1", 0), Fake); threading.Thread(target=f.serve_forever, daemon=True).start(); m.port = f.server_port; m.env["API"] = f"http://127.0.0.1:{f.server_port}"
PEER = {"ID": "nLab", "HostName": "lab", "DNSName": "lab.example.ts.net.", "OS": "linux", "UserID": 7, "TailscaleIPs": ["100.64.0.2"], "Online": True, "Active": True, "ExitNode": False, "ExitNodeOption": True, "RxBytes": 5, "TxBytes": 6, "LastSeen": "2026-02-01T00:00:00Z", "Relay": "fra", "CurAddr": "", "TaildropTarget": 1}
SAID = {
 "status --json": {"Version": "1.90.0", "BackendState": "Running", "AuthURL": "", "TailscaleIPs": ["100.64.0.1"], "Self": {**PEER, "ID": "nHub", "HostName": "hub", "DNSName": "hub.example.ts.net.", "CapMap": {"https": None, "funnel": None}}, "Health": ["a warning"], "MagicDNSSuffix": "example.ts.net", "CurrentTailnet": {"Name": "me@example.com", "MagicDNSSuffix": "example.ts.net", "MagicDNSEnabled": True}, "Peer": {"k1": PEER, "k2": {**PEER, "ID": "nOff", "HostName": "off", "DNSName": "off.example.ts.net.", "Online": False, "ExitNodeOption": False}, "k3": {**PEER, "ID": "nIn", "HostName": "funnel-ingress-node", "DNSName": "", "Online": True}}, "User": {"7": {"ID": 7, "LoginName": "me@example.com", "DisplayName": "Me"}}},
 "debug prefs": {"ControlURL": "https://controlplane.tailscale.com", "RouteAll": True, "ExitNodeID": "", "ExitNodeIP": "", "ExitNodeAllowLANAccess": False, "CorpDNS": True, "RunSSH": False, "WantRunning": True, "ShieldsUp": False, "AdvertiseTags": None, "Hostname": "", "AdvertiseRoutes": ["10.0.0.0/8"], "AutoUpdate": {"Check": True, "Apply": False}, "OperatorUser": "", "Config": {"PrivateNodeKey": "privkey:x"}},
 "version --json": {"majorMinorPatch": "1.90.0", "short": "1.90.0", "long": "1.90.0-t1", "gitCommit": "abc", "cap": 130}, "version --upstream": "1.90.0\n  upstream: 1.92.0\n",
 "serve status --json": {"TCP": {"443": {"HTTPS": True}}, "Web": {"hub.example.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3113"}, "/x": {"Text": "hi"}}}}, "AllowFunnel": {}},
 "netcheck --format json": {"UDP": True, "IPv4": True, "IPv6": False, "MappingVariesByDestIP": False, "PreferredDERP": 4, "RegionLatency": {"4": 12000000, "1": 90000000}, "GlobalV4": "1.2.3.4:5"},
 "dns status --json": {"TailscaleDNS": True, "CurrentTailnet": {"MagicDNSEnabled": True, "MagicDNSSuffix": "example.ts.net", "SelfDNSName": "hub.example.ts.net."}, "Resolvers": [{"Addr": "1.1.1.1"}], "SplitDNSRoutes": {}, "SearchDomains": ["example.ts.net"]},
 "dns query": {"Answers": [{"Name": "lab.example.ts.net.", "Type": "A", "Data": "100.64.0.2"}]}, "whois --json": {"Node": {"ID": 2, "StableID": "nLab", "Name": "lab.example.ts.net.", "Addresses": ["100.64.0.2/32"], "Hostinfo": {"OS": "linux"}, "Tags": ["tag:x"]}, "UserProfile": {"ID": 7, "LoginName": "me@example.com", "DisplayName": "Me"}, "CapMap": {"example.com/cap": [{"a": 1}]}},
 "ping": "pong from lab (100.64.0.2) via DERP(fra) in 41ms\npong from lab (100.64.0.2) via 1.2.3.4:41641 in 3ms\n", "ip": "100.64.0.1\nfd7a::1\n", "switch --list --json": [{"id": "a1", "nickname": "n", "tailnet": "t", "account": "me@example.com", "selected": True}],
 "lock status": "Tailnet Lock is NOT enabled.\n", "metrics print": "# HELP x\nx 1\n", "bugreport": "BUG-1\n", "update": "would update\n", "exit-node suggest": "Suggested exit node: lab.example.ts.net.\n", "file cp --targets": "100.64.0.2\tlab\n100.64.0.3\toff\toffline\n", "drive list": "name    path    as\n-----   -----   -----\ndocs    /srv/docs    me\n"}
CLI = "#!/usr/bin/env python3\nimport json, sys\nSAID = json.loads(" + repr(json.dumps(SAID)) + """)
a = " ".join(sys.argv[1:]); open("HERE/home/cli.log", "a").write(json.dumps(sys.argv[1:]) + "\\n")
if "fail" in a: sys.stderr.write("it went wrong\\n"); sys.exit(3)
k = max((k for k in SAID if a.startswith(k)), key=len, default=None); v = SAID.get(k, "")
sys.stdout.write(v if isinstance(v, str) else json.dumps(v))
"""
def asked(m, said): return seen.pop(m.port, [])
def api(**more): return lambda m, said: m.settings("tailscale", {"tailscale_binary": f"{m.d}/home/tailscale", "allow_funnel": True, "command_timeout_ms": 5000, "api": {"base_url": m.env["API"], "auth_provider": "", "timeout_ms": 2000, **more}})
MANAGER = "the token of the tests, and of nothing else"
def keep(name, value): return ["secrets::set", {"name": name, "value": value, "manager_token": MANAGER, "consumers": ["tailscale"]}]
OAUTH = {"oauth_client_id": "c1", "oauth_client_secret": "secret://TS_GOOD", "oauth_scopes": "devices:core all"}
D = "tailscale::devices::"; N = {"device": "nHub"}; CALLS = {"file": "HERE/home/cli.log"}
C = {
 "both": ["secrets", "ide"], "before": service_of, "ready": ["tailscale::configuration-id", {}], "vary": ["fingerprint", "qr_svg", "created_at", "updated_at"],
 "env": {"III_TAILSCALE_API_LOOPBACK": "1", "TAILSCALE_API_HOSTS": "http://127.0.0.1:*", "III_SECRETS_MANAGER_TOKEN": MANAGER}, "files": {"tailscale": CLI, "a file": "x"},
 "cases": {
  "an OAuth client": [keep("TS_GOOD", "good-secret-1"), keep("TS_BAD", "bad-secret-1"), keep("TS_KEY", "api-key-secret"), api(**OAUTH), [D + "list", {}], [D + "list", {"online_only": True}], [D + "list", {"tag": "tag:hub"}], [D + "get", N], asked],
  "a client that is refused": [api(oauth_client_id="c1", oauth_client_secret="secret://TS_BAD"), [D + "list", {}], asked],
  "a token that is refused": [api(**OAUTH), [D + "get", {"device": "nRenew"}], [D + "get", {"device": "n401"}], asked],
  "an API key": [api(api_key="secret://TS_KEY"), [D + "authorize", N], [D + "expire", N], [D + "rename", {**N, "name": "hub2"}], [D + "tags::set", {**N, "tags": ["tag:a"]}], [D + "key-expiry::set", {**N, "disabled": True}], [D + "ip::set", {**N, "ipv4": "100.64.0.9"}], [D + "routes::list", N], [D + "routes::set", {**N, "routes": ["10.0.0.0/8"]}], [D + "delete", N], asked],
  "answers that are errors": [api(api_key="secret://TS_KEY")] + [[D + "get", {"device": d}] for d in ["n403", "n404", "n409", "n429", "n503", "n418", "nText", "nBad", "nEmpty", "nMoved", "nSlow", "a/b"]] + [[D + "expire", {"device": "nHalf"}]],
  "no credential": [api(), [D + "list", {}], api(api_key="secret://NOT_THERE"), [D + "list", {}], asked],
  "the node": [api()] + [["tailscale::" + f, {}] for f in ["status", "version", "ip", "netcheck", "prefs::get", "dns::status", "metrics", "lock::status", "accounts::list", "bugreport", "peers::list", "exit-node::list", "exit-node::suggest", "file::targets", "drive::list", "serve::list", "connect", "disconnect", "logout", "login"]] + [["tailscale::version", {"check_upstream": True}], ["tailscale::peers::list", {"online_only": True, "include_ingress": True}], ["tailscale::update", {"dry_run": True}], CALLS],
  "the node, asked for more": [api(), ["tailscale::ping", {"target": "lab", "count": 2, "timeout_ms": 900}], ["tailscale::whois", {"ip": "100.64.0.2", "capability": "example.com/cap"}], ["tailscale::dns::query", {"name": "lab.example.ts.net", "record_type": "a"}], ["tailscale::prefs::set", {"input": {"accept_dns": False, "hostname": "h", "advertise_routes": ["10.1.0.0/16"]}}], ["tailscale::prefs::set", {"accept_dns": False, "hostname": "h"}], ["tailscale::exit-node::set", {"exit_node": "lab", "allow_lan_access": True}], ["tailscale::accounts::switch", {"account": "fail"}], ["tailscale::ping", {"target": "-x"}],
    ["tailscale::file::send", {"paths": ["HERE/home/a file"], "target": "lab", "name": "b"}], ["tailscale::file::receive", {"directory": "HERE/home"}], ["tailscale::cert", {"domain": "hub.example.ts.net", "cert_file": "HERE/home/c.pem", "key_file": "HERE/home/k.pem"}], ["tailscale::drive::share", {"name": "docs", "path": "HERE/home"}], CALLS],
  "to serve": [api(), ["tailscale::serve::add", {"target": "3000", "path": "/a"}], ["tailscale::serve::add", {"target": "http://example.com"}], ["tailscale::serve::add", {"target": "3000", "mode": "public", "confirm_public": True}], ["tailscale::serve::add", {"target": "3000", "mode": "funnel"}], ["tailscale::serve::remove", {"mode": "tailnet", "https_port": 443, "path": "/x"}], ["tailscale::serve::reset", {"confirm": True}], ["tailscale::share", {}], CALLS],
  },
 "known": [*[{"original": f"serialization error: unknown variant `{v}`, expected `serve` or `funnel`", "iii": f'`mode`: a value of the type ShareMode is needed, and this is "{v}"'} for v in ("public", "tailnet")],
  {"original": "api_error: the admin API answered 200 with malformed JSON: key must be a string at line 1 column 2", "iii": "api_error: the admin API answered 200 with malformed JSON"},
  {"original": "unavailable: the Tailscale admin API did not answer: error sending request", "iii": "unavailable: the Tailscale admin API did not answer: no whole answer after 2000 ms"}],
}
