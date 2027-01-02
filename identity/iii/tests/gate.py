import collections
def gate(m):
    m.before = lambda: m.call("identity::team::setup", name="owner", url="wss://team.example")
    def after(done, unknown):
        """Each invite that was given is on the team, once."""
        names = collections.Counter(x["name"] for x in m.call("identity::team::get", {})["invites"]); odd = {n: names[f"n{n}"] for n in done if names[f"n{n}"] != 1}
        return odd and f"{len(odd)} are not there once: {list(odd.items())[:5]}"
    m.ask("identity::member::invite", {"name": "n$n"}, lambda r: r["name"].startswith("n") and "invite" in r, after)
    m.ask("identity::servers::list", {}, lambda r: r["servers"] == [])
