"""Another engine with a `state` worker of its own, which this one writes through the bridge, and which calls back."""
import json, os, socket, subprocess, time
import __main__ as g
def gate(m):
    with socket.socket() as s: s.bind((m.host, 0)); port = s.getsockname()[1]
    url, far = f"ws://{m.host}:{port}", m.root + "/far"; os.makedirs(far)
    open(far + "/e.yaml", "w").write(json.dumps({"workers": [{"name": "iii-worker-manager", "config": {"host": m.host, "port": port}}, {"name": "configuration", "config": {"adapter": {"name": "fs", "config": {"directory": far + "/conf"}}}}]}))
    m.run([g.iii, "--no-update-check", "--config", far + "/e.yaml"]); m.outside.append(port)
    for _ in range(100):
        try: socket.create_connection((m.host, port)).close(); break
        except OSError: time.sleep(.1)
    os.makedirs(far + "/data"); m.run(["sh", "-c", 'cd "$0" && exec "$@"', far + "/data", g.built("state")], III_URL=url)
    def there(f, **payload):
        r = subprocess.run([g.iii, "trigger", "--engine", url, f, "--json", json.dumps(payload)], capture_output=True, text=True, env=g.env)
        try: return json.loads(r.stdout)
        except ValueError: return r.stdout + r.stderr
    m.stand_in("near", {"near::it": 5}); seen = {}
    m.set("bridge", env={"BRIDGE_HOSTS": url}, config={"url": url, "expose": [{"local_function": "near::it", "remote_function": "over::it"}], "forward": [{"local_function": "far::set", "remote_function": "state::set"}]})
    def after(done, unknown):
        """What was acknowledged here is there."""
        keys = set(there("state::list_keys", scope="gate")["keys"]); lost = [n for n in done if f"k{n}" not in keys]; return lost and f"lost {lost[:5]} of {len(lost)}"
    m.ask("far::set", {"scope": "gate", "key": "k$n", "value": "$n"}, lambda r: "error" not in str(r), after)
    m.ask("bridge.invoke", {"function_id": "state::set", "data": {"scope": "gate", "key": "k$n", "value": "$n"}}, lambda r: "error" not in str(r), after)
    def ready():
        a, b = m.call("far::set", scope="gate", key="first", value=1), there("over::it"); return b == 5 and "rror" not in str(a) or (a, b)
    m.ready = ready
    def then():
        """The other engine still calls a function of this one."""
        for _ in range(30):
            if (r := there("over::it")) == 5: return
            time.sleep(.2)
        return r
    m.then = then
