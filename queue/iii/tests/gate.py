import collections, time
def gate(m):
    m.stand_in("reader", {}, {"queue::on-message": {"topic": "gate"}})
    def after(done, unknown):
        """Each message that was taken reached the one that reads, and no message reached it twice."""
        for _ in range(60):
            got = collections.Counter(d["n"] for d in m.call("reader::heard", {}))
            lost = set(done) - got.keys()
            if not lost: break
            time.sleep(.5)
        twice = [n for n, times in got.items() if times > 1 and n in done]
        return (lost or twice) and f"lost {sorted(lost)[:5]} of {len(lost)}, twice {twice[:5]} of {len(twice)}"
    m.ask("queue::publish", {"topic": "gate", "data": {"n": "$n"}}, lambda r: "error" not in str(r), after)
