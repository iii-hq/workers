import collections, time
def gate(m):
    m.stand_in("reader", {}, {"queue::on-message": {"topic": "gate"}})
    def after(done, unknown):
        """Each message that was taken reached the one that reads. Delivery is at least once, and the Rust worker sends what it
        was delivering when it stopped again: no more than the 10 that a subscription has at a time."""
        for _ in range(60):
            got = collections.Counter(d["n"] for d in m.call("reader::heard", {}))
            lost = set(done) - got.keys()
            if not lost: break
            time.sleep(.5)
        twice = [n for n, times in got.items() if times > 1 and n in done]
        return (lost or len(twice) > 10) and f"lost {sorted(lost)[:5]} of {len(lost)}, twice {twice[:5]} of {len(twice)}"
    m.ask("queue::publish", {"topic": "gate", "data": {"n": "$n"}}, lambda r: "error" not in str(r), after)
