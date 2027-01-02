import base64
def gate(m):
    m.set("storage", config={"buckets": {"disk": {"provider": "local", "bucket": "disk"}}}); body = base64.b64encode("é".encode() * 2000).decode()
    def after(done, unknown):
        got, more = set(), {}
        while more is not None:
            r = m.call("storage::listObjects", bucket="disk", prefix="n/", limit=1000, **more)
            got |= {int(o["key"][2:]) for o in r["objects"]}; more = {"cursor": r["next_cursor"]} if r.get("next_cursor") else None
        lost = set(done) - got; return lost and f"lost {sorted(lost)[:5]} of {len(lost)}"
    m.before = lambda: m.call("storage::putObject", bucket="disk", key="a é/ü%.txt", body_base64=body, metadata={"a": "1"})
    m.ask("storage::getObject", {"bucket": "disk", "key": "a é/ü%.txt"}, lambda r: r["body_base64"] == body)
    m.ask("storage::putObject", {"bucket": "disk", "key": "n/$n", "body_base64": body}, lambda r: "error" not in str(r), after)
