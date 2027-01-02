# With `sqlite` in RUST_BIN, and a PostgreSQL for the tests in PG_URL, at an address that is not the loopback: a seal closes that.
import json, os
def gate(m):
    pg = os.environ.get("PG_URL"); dbs = ["primary"] + (["pg"] if pg else [])
    m.set("database", config={"databases": {"primary": {"url": "sqlite:./data/gate.db"}, **({"pg": {"url": pg, "tls": {"mode": "disable"}}} if pg else {})}}, env={"DATABASE_HOSTS": pg.split("@")[1].split("/")[0]} if pg else {})
    ask = lambda f, db, sql, **more: m.call("database::" + f, db=db, sql=sql, **more)
    def before():
        for db in dbs:
            for sql in ("DROP TABLE IF EXISTS gate_kept", "DROP TABLE IF EXISTS gate_n", "CREATE TABLE gate_kept (id INT PRIMARY KEY, name TEXT)", "INSERT INTO gate_kept VALUES (1, 'é')", "CREATE TABLE gate_n (n INT)"):
                r = ask("execute", db, sql); assert "error" not in str(r).lower(), (db, sql, r)
    def after(db):
        def wrong(done, unknown):
            got = [int(r["n"]) for r in ask("query", db, "SELECT n FROM gate_n")["rows"]]; lost, twice = set(done) - set(got), len(got) - len(set(got))
            return (lost or twice) and f"{db}: lost {sorted(lost)[:5]} of {len(lost)}, {twice} are there twice"
        return wrong
    m.before = before
    m.ready = lambda: (lambda r: True if isinstance(r, dict) and r.get("row_count") == 1 else r)(ask("query", "primary", "SELECT 1 AS a"))
    for db in dbs:
        mark = "$1" if db == "pg" else "?"
        m.ask("database::query", {"db": db, "sql": f"SELECT name FROM gate_kept WHERE id = {mark}", "params": [1]}, lambda r: r["rows"] == [{"name": "é"}])
        m.ask("database::execute", {"db": db, "sql": "INSERT INTO gate_n VALUES ($n)"}, lambda r: r["affected_rows"] == 1, after(db))
