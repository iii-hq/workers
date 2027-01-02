// Raw-protocol client for a local iii engine. Review scratch code.
import { randomUUID } from 'node:crypto';
export const URL_ = process.env.III_URL || 'ws://127.0.0.1:49301';
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export async function connect(label, url = URL_) {
  const ws = new WebSocket(url);
  const c = { label, ws, pending: new Map(), fns: new Map(), frames: [], hello: null, log: [], raw: (m) => ws.send(JSON.stringify(m)) };
  const opened = new Promise((res, rej) => { ws.onopen = res; ws.onerror = (e) => rej(new Error(label + ' ws error ' + (e.message || ''))); });
  let gotHello; const hello = new Promise((r) => (gotHello = r));
  ws.onclose = (e) => { c.closed = { code: e.code, reason: e.reason }; for (const p of c.pending.values()) p({ error: { code: 'CLOSED', message: 'socket closed ' + e.code + ' ' + e.reason } }); };
  ws.onmessage = async (ev) => {
    let m; try { m = JSON.parse(typeof ev.data === 'string' ? ev.data : Buffer.from(ev.data).toString()); } catch { return; }
    c.frames.push(m);
    if (m.type === 'workerregistered') { c.hello = m; gotHello(m); return; }
    if (m.type === 'invocationresult' && c.pending.has(m.invocation_id)) { const p = c.pending.get(m.invocation_id); c.pending.delete(m.invocation_id); p(m); return; }
    if (m.type === 'observeradded') { ws.send(JSON.stringify({ type: 'observerack', function_id: m.function_id, namespace: m.namespace, id: m.observer.id, revision: m.revision })); return; }
    if (m.type === 'invokefunction') {
      const h = c.fns.get(m.function_id);
      let out = { type: 'invocationresult', invocation_id: m.invocation_id, function_id: m.function_id };
      try { const r = h ? await h(m.data, m, c) : (() => { throw Object.assign(new Error('no handler'), { code: 'function_not_found' }); })(); if (r !== undefined) out.result = r; }
      catch (e) { out.error = { code: e.code || 'invocation_failed', message: String(e.message || e) }; }
      if (m.invocation_id) ws.send(JSON.stringify(out));
      return;
    }
  };
  await opened; await Promise.race([hello, sleep(3000)]);
  // frame: extra top-level fields for the invokefunction frame (e.g. the fx reference of a delivery)
  c.call = (function_id, data = {}, frame = {}, timeout = 8000) => new Promise((res) => {
    const invocation_id = randomUUID();
    c.pending.set(invocation_id, res);
    ws.send(JSON.stringify({ type: 'invokefunction', invocation_id, function_id, data, ...frame }));
    setTimeout(() => { if (c.pending.delete(invocation_id)) res({ error: { code: 'CLIENT_TIMEOUT', message: 'no answer in ' + timeout + ' ms' } }); }, timeout);
  });
  c.void = (function_id, data = {}, frame = {}) => ws.send(JSON.stringify({ type: 'invokefunction', function_id, data, action: { type: 'void' }, ...frame }));
  c.register = async (data) => { c.void('engine::workers::register', { runtime: 'node', version: '0.28.2', features: ['observe.v1', 'fx.publication.v1', 'fx.context.v1'], ...data }); await sleep(300); };
  c.fn = async (id, handler, extra = {}) => { c.fns.set(id, handler); ws.send(JSON.stringify({ type: 'registerfunction', id, description: id, publication_id: randomUUID(), ...extra })); await sleep(200); };
  c.close = () => ws.close();
  c.rejected = () => c.frames.filter((f) => f.type === 'registrationrejected');
  return c;
}
export const show = (title, v) => console.log(title + ': ' + (JSON.stringify(v, null, 0) ?? 'undefined').slice(0, 1400));
export const brief = (r) => (r.error ? { error: r.error.code, message: (r.error.message || '').slice(0, 300) } : { result: r.result });
