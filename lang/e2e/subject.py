"""A scripted model: provider `scripted`, model `subject`. It plays each test of harness-e2e as a model that knows what to do, so that
what is measured is iii and not a model. No live model, no key.

  III_URL=.. III_NAMESPACE=.. python subject.py <log folder>

Every request is kept in <log folder>/requests.jsonl. Tokens are bytes/4 of what the harness really sent, and what the request shares
with the one before in the same session counts as read from the cache."""
import asyncio, json, os, sys, time
from iii import InitOptions, register_worker
import plays

LOG = sys.argv[1]; os.makedirs(LOG, exist_ok=True)
P, M = "scripted", "subject"
last, steps = {}, {}
out = open(f"{LOG}/requests.jsonl", "a", buffering=1)

def billed(b): # a block as a provider counts it: no names of fields, no copy of a result for the harness alone
    return b.get("text") or json.dumps(b.get("arguments") or b, ensure_ascii=False)

def usage(session, req, content):
    said = "".join(m["role"] + "".join(map(billed, m["content"] if isinstance(m["content"], list) else [{"text": m["content"]}])) for m in req.get("messages") or [])
    sent = (req.get("system_prompt") or "") + json.dumps(req.get("tools"), separators=(",", ":"), ensure_ascii=False) + said
    old = last.get(session, ""); last[session] = sent
    n = len(os.path.commonprefix([old, sent])) // 4
    return {"input": len(sent) // 4 - n, "output": len(json.dumps(content)) // 4 + 1, "cache_read": n, "cache_write": 0}

async def stream(req):
    w, sid = req["writer_ref"], req.get("session_id") or ""
    steps[sid] = steps.get(sid, 0) + 1
    req2 = {k: v for k, v in req.items() if k != "writer_ref"}
    t = time.time()
    try:
        content, stop = plays.play(req2, steps[sid])
    except Exception as e:
        content, stop = [{"type": "text", "text": f"the script failed: {e!r}"}], "end"
    u = usage(sid, req2, content)
    out.write(json.dumps({"at": t, "session": sid, "step": steps[sid], "usage": u, "answer": content, "request": req2}) + "\n")
    def msg(c, **more): return {"role": "assistant", "content": c, "stop_reason": stop, "model": req["model"], "provider": P, "timestamp": int(time.time() * 1000), **more}
    async def send(x): await w.send(x)
    await send({"type": "start", "partial": msg([])})
    for b in content:
        if b["type"] == "text":
            await send({"type": "text_start", "partial": msg([])})
            for i in range(0, len(b["text"]), 400): await send({"type": "text_delta", "delta": b["text"][i:i + 400]})
            await send({"type": "text_end", "partial": msg([b])})
    await send({"type": "done", "message": msg(content, usage=u)})
    await w.close()
    return {"ok": True}

async def main():
    iii = register_worker(os.environ["III_URL"], InitOptions(worker_name="scripted-subject", namespace=os.environ.get("III_NAMESPACE"), otel={"enabled": False}))
    iii.register_function(f"provider::{P}::stream", stream, description="A scripted model for tests.")
    async def abort(req): return {"aborted": True}
    iii.register_function(f"provider::{P}::abort", abort, description="Ends nothing: a script is over at once.")
    declaration = {"id": P, "display_name": "Scripted", "models": [{"id": M, "provider": P, "context_window": 150000, "max_output_tokens": 32000,
        "supports_tools": True, "pricing": {"input": 1.0, "output": 5.0, "cache_read": 0.1, "cache_write": 1.25}}]}
    kept = f"{LOG}/token"
    if os.path.exists(kept): declaration["token"] = open(kept).read()
    while True:
        try:
            r = await iii.call_async({"function_id": "router::provider::register", "payload": declaration})
            print(r, flush=True); open(kept, "w").write(r["registration_token"]); break
        except Exception as e:
            print("register:", e, flush=True); await asyncio.sleep(0.5)
    await asyncio.Event().wait()

asyncio.run(main())
