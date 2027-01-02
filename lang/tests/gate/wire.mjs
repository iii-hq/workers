// The plain protocol of the engine, as a worker of Compose (III_TOKEN, III_FX) or as a program that nobody added.
import { randomUUID } from 'node:crypto';
const token = process.env.III_TOKEN, fx = process.env.III_FX ? JSON.parse(process.env.III_FX) : undefined;
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** What any worker can write of a function: that a compiler looked at it. */
const claim = { tool: 'iiic 0.1.0', method: 'compiled', language: 'iii', gaps: [] };
/** `as`: the name it registers under; none for a connection that says nothing of itself. */
export async function connect(as) {
  const ws = new WebSocket(process.env.III_URL, token ? { headers: { authorization: `Bearer ${token}` } } : {});
  const c = { waits: new Map(), serve: {}, frames: [], running: 0 };
  c.raw = (m) => { if (ws.readyState === 1) ws.send(typeof m === 'string' ? m : JSON.stringify(m)); };
  c.close = () => ws.close();
  ws.onclose = () => { c.closed = true; for (const w of c.waits.values()) w({ error: { code: 'CLOSED', message: 'the engine closed the connection' } }); c.waits.clear(); };
  ws.onmessage = async (e) => {
    const m = JSON.parse(typeof e.data === 'string' ? e.data : await e.data.text());
    if (m.type === 'invocationresult') { c.waits.get(m.invocation_id)?.(m); c.waits.delete(m.invocation_id); }
    else if (m.type === 'observeradded') c.raw({ type: 'observerack', function_id: m.function_id, namespace: m.namespace, id: m.observer.id, revision: m.revision });
    else if (m.type === 'invokefunction' && c.serve[m.function_id]) {
      const said = { type: 'invocationresult', invocation_id: m.invocation_id, function_id: m.function_id };
      c.running++; try { said.result = (await c.serve[m.function_id](m.data)) ?? null; } catch (e) { said.error = { code: 'FAILED', message: String(e?.stack ?? e) }; }
      if (m.invocation_id) c.raw(said); c.running--;
    } else if (m.type !== 'invokefunction') c.frames.push(m);
  };
  await new Promise((r) => { ws.onopen = r; ws.onerror = r; }); await sleep(100);
  c.call = (function_id, data, more = {}, within = 4000) => new Promise((r) => {
    if (c.closed) return r({ error: { code: 'CLOSED', message: 'the engine closed the connection' } });
    const invocation_id = randomUUID(), late = setTimeout(() => { if (c.waits.delete(invocation_id)) r({ error: { code: 'NO_ANSWER', message: `nothing in ${within} ms` } }); }, within);
    c.waits.set(invocation_id, (m) => { clearTimeout(late); r(m); }); c.raw({ type: 'invokefunction', invocation_id, function_id, data, ...more });
  });
  c.offer = async (id) => { c.raw({ type: 'registerfunction', id, description: id, publication_id: randomUUID(), effects: { list: [], earned_by: claim } }); await sleep(50); };
  c.name = async (name) => { c.raw({ type: 'invokefunction', function_id: 'engine::workers::register', action: { type: 'void' }, data: { runtime: 'node', version: '0.28.2', name, pid: process.pid, features: ['observe.v1', 'fx.publication.v1', 'fx.context.v1'], ...(fx && { fx }) } }); await sleep(200); };
  c.observe = (function_id, target) => c.raw({ type: 'observe', id: randomUUID(), source: { function_id, capture: ['input', 'output', 'caller'] }, target: { function_id: target } });
  // As each worker does that is told to stop: no new calls, and those that it has come to their end.
  const stop = async () => { for (const id of Object.keys(c.serve)) c.raw({ type: 'unregisterfunction', id }); const late = Date.now() + 5000; do await sleep(50); while (c.running && Date.now() < late); process.exit(0); };
  c.serves = async (all) => { if (!Object.keys(c.serve).length) process.once('SIGTERM', stop); Object.assign(c.serve, all); for (const id of Object.keys(all)) await c.offer(id); };
  if (as) await c.name(as);
  return c;
}
