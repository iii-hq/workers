# The bridge between two engines. `there` is a call at the other one.
def before(m):
    m.other = Mesh(m.kind); m.ps += m.other.ps; m.other.native("state"); m.other.wait_for("state", "state::get", {"scope": "a", "key": "b"})
    config(m, m.other.url)
def config(m, url, **more):
    v = {"url": url, "expose": [{"local_function": "state::set", "remote_function": "near::set"}, {"local_function": "no::one"}], "forward": [{"local_function": "far::set", "remote_function": "state::set"}, {"local_function": "far::get", "remote_function": "state::get", "timeout_ms": 5000}, {"local_function": "far::none", "remote_function": "no::one"}]} | more
    m.call("configuration::register" if not hasattr(m, "began") else "configuration::set", {"id": "bridge", "value": v} if hasattr(m, "began") else {"id": "bridge", "name": "Bridge", "description": "", "schema": {"type": "object"}, "initial_value": v}); m.began = True
def there(f, data): return lambda m, _: m.other.call(f, data)
def about(prefix, other=False):
    """What an engine knows of the functions of the bridge."""
    def step(m, _):
        all = (m.other if other else m).call("engine::functions::list", {"prefix": prefix})
        return [{k: f.get(k) for k in ("function_id", "description", "request_format")} for f in sorted(all.get("functions", []), key=lambda f: f["function_id"])]
    return step
def moves(m, _):
    """Another engine takes the place of the first one."""
    third = Mesh(m.kind); m.ps += third.ps; third.native("state"); third.wait_for("state", "state::get", {"scope": "a", "key": "b"}); shutil.rmtree(m.other.d); m.other = third; config(m, third.url); time.sleep(4)
def again(m, _):
    """The other engine ends and begins again at its address."""
    o = m.other; engine = o.ps[0]; engine.terminate(); engine.wait(5); time.sleep(1); n = len(o.ps); o.start("engine", engine.args); m.ps += o.ps[n:]; o.wait_for("state", "state::get", {"scope": "a", "key": "b"}); time.sleep(3)
set_ = lambda key, value: {"scope": "a", "key": key, "value": value}
get = lambda key: {"scope": "a", "key": key}
invoke = lambda f, data=None, **more: ["bridge.invoke", {"function_id": f, "data": data, **more}]
C = {
    "both": ["state"], "iii": ["iii:http-client"], "ready": ["bridge.invoke", {"function_id": "state::get", "data": get("b")}], "before": before, "vary": ["stacktrace"],
    "cases": {
        "what there is": [{"sleep": 2500}, about("bridge."), about("far::"), about("near::", True), about("no::", True)],
        "invoke": [invoke("state::set", set_("x", {"é": [1, None, 2.5]})), there("state::get", get("x")), invoke("state::get", get("x")), invoke("no::one"), invoke("state::set", {"scope": "a"}), ["bridge.invoke", {}], ["bridge.invoke", {"function_id": "state::get"}], invoke("state::set", set_("big", "a" * 100000)), lambda m, _: len(json.dumps(m.call(*invoke("state::get", get("big")))))],
        "invoke and go on": [["bridge.invoke_async", {"function_id": "state::set", "data": set_("later", 1)}], {"sleep": 400}, there("state::get", get("later")), ["bridge.invoke_async", {"function_id": "no::one"}], ["bridge.invoke_async", {}]],
        "forward": [["far::set", set_("f", 7)], there("state::get", get("f")), ["far::get", get("f")], ["far::get", "text"], ["far::get", None], ["far::none", {}]],
        "expose": [there("near::set", set_("n", 9)), ["state::get", get("n")], there("near::set", {"scope": 1}), there("near::set", []), there("no::one", 1)],
        "other settings": [lambda m, _: config(m, m.other.url, expose=[{"local_function": "state::get"}], forward=[{"local_function": "far::set", "remote_function": "state::get"}, {"local_function": "far::more", "remote_function": "state::get"}]), {"sleep": 1500}, ["far::set", get("f")], ["far::more", get("f")], ["far::get", get("f")], there("near::set", set_("n", 10))],
        "the other engine comes back": [lambda m, _: config(m, m.other.url), {"sleep": 1000}, again, invoke("state::set", set_("x", 2)), ["far::get", get("x")], there("near::set", set_("n", 11)), ["state::get", get("n")]],
        "another engine": [moves, ["far::set", set_("m", 1)], there("state::get", get("m")), there("near::set", set_("n", 12)), ["state::get", get("n")]],
    },
}
