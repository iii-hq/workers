def gate(m): m.ask("judge-semif::models::list", {}, lambda r: r.get("status") == "error" and r["error"]["code"] == "provider_unavailable" or "models" in r) # it cannot judge yet
