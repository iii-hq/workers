def gate(m):
    m.before = lambda: m.call("session::ensure", session_id="gate", title="é")
    def after(done, unknown):
        """Each message that was taken is in the conversation, once."""
        got, more = [], {}
        while more is not None:
            r = m.call("session::messages", session_id="gate", limit=500, **more)
            got += [int(x["entry_id"][1:]) for x in r["messages"]]; more = {"cursor": r["next_cursor"]} if r.get("next_cursor") else None
        lost = set(done) - set(got); return (lost or len(got) > len(set(got))) and f"lost {sorted(lost)[:5]} of {len(lost)}, {len(got) - len(set(got))} twice"
    m.ask("session::append", {"session_id": "gate", "entry_id": "e$n", "message": {"role": "user", "content": [{"type": "text", "text": "é"}], "timestamp": 1}}, lambda r: r["entry_id"].startswith("e"), after)
    m.ask("session::get", {"session_id": "gate"}, lambda r: "é" in str(r))
