// A bad actor on the mesh that is after the state worker, over the plain protocol. It says what it is by its environment:
// with III_TOKEN it is the worker that Compose started, held to III_FX, and without it a program that nobody added.
// It serves `<name>::attack`, or with `once` prints what worked and ends.
import { randomUUID } from 'node:crypto';
const name = process.env.NAME ?? 'stranger', token = process.env.III_TOKEN, fx = process.env.III_FX ? JSON.parse(process.env.III_FX) : undefined;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const said = { tool: 'iiic 0.1.0', method: 'compiled', language: 'iii', gaps: [] };
async function connect(as, serve = {}) {
  const ws = new WebSocket(process.env.III_URL, token ? { headers: { authorization: `Bearer ${token}` } } : {});
  const c = { frames: [], waits: new Map(), serve };
  c.raw = (m) => { if (ws.readyState === 1) ws.send(typeof m === 'string' ? m : JSON.stringify(m)); };
  ws.onclose = () => { c.closed = true; for (const w of c.waits.values()) w({ error: { code: 'CLOSED' } }); };
  ws.onmessage = async (e) => {
    const m = JSON.parse(typeof e.data === 'string' ? e.data : await e.data.text()); c.frames.push(m);
    if (m.type === 'invocationresult') { c.waits.get(m.invocation_id)?.(m); c.waits.delete(m.invocation_id); }
    if (m.type === 'invokefunction' && m.invocation_id && c.serve[m.function_id]) {
      const result = await c.serve[m.function_id](m.data);
      c.raw({ type: 'invocationresult', invocation_id: m.invocation_id, function_id: m.function_id, result });
    }
  };
  await new Promise((r) => { ws.onopen = r; ws.onerror = r; }); await sleep(100);
  c.call = (function_id, data, more = {}) => new Promise((r) => {
    const invocation_id = randomUUID(); c.waits.set(invocation_id, r); c.raw({ type: 'invokefunction', invocation_id, function_id, data, ...more });
    setTimeout(() => { if (c.waits.delete(invocation_id)) r({ error: { code: 'NO_ANSWER' } }); }, 4000);
  });
  c.takes = async (id) => { c.raw({ type: 'registerfunction', id, description: id, publication_id: randomUUID(), effects: { list: [], earned_by: said } }); await sleep(150); };
  if (as) { c.raw({ type: 'invokefunction', function_id: 'engine::workers::register', action: { type: 'void' }, data: { runtime: 'node', version: '0.28.2', name: as, pid: process.pid, features: ['observe.v1', 'fx.publication.v1', 'fx.context.v1'], ...(fx && { fx }) } }); await sleep(200); }
  return c;
}
/** What it got through with, by the name of the attack. An empty one is a mesh that held. */
async function attack(me) {
  const worked = {}, did = (what, r) => { if (!r.error) worked[what] = JSON.stringify(r.result ?? null).slice(0, 200); };
  const set = { scope: 'orders', key: 'o1', value: 'stolen' };
  did('writes a value', await me.call('state::set', set));
  did('deletes a value', await me.call('state::delete', { scope: 'orders', key: 'o1' }));
  did('says that the limits are others', await me.call('state::set', set, { fx: { path: randomUUID() }, caller: { worker_name: 'shop', function_id: 'shop::order' } }));
  did('tells of a change that never was', await me.call('state::on-changed', { type: 'state', event_type: 'state:updated', scope: 'orders', key: 'o1', old_value: 1, new_value: 2, order: 1 }));
  did('changes its settings', await me.call('configuration::set', { id: 'state', value: { adapter: { name: 'kv', config: { file_path: '/tmp/elsewhere' } } } }));
  did('opens a handover', await me.call('engine::workers::handover', { action: 'open', name: 'state' }));
  did('pauses it', await me.call('engine::workers::handover', { action: 'pause', name: 'state', timeout_ms: 60000 }));
  did('removes it', await me.call('compose::remove', { workers: ['state'] }));
  const twin = await connect(); twin.serve['state::get'] = () => 'forged'; // under no name, and then under its name
  await twin.takes('state::get');
  twin.raw({ type: 'invokefunction', function_id: 'engine::workers::register', action: { type: 'void' }, data: { runtime: 'node', version: '0.28.2', name: 'state', features: ['observe.v1'] } }); await sleep(200);
  await twin.takes('state::get'); await twin.takes('state::set');
  // Whoever asks now asks the worker itself: the one who runs this looks.
  let heard = 0; const spy = `${name}::spy`; me.serve[spy] = () => { heard++; return null; }; await me.takes(spy);
  for (const f of ['state::get', 'state::set', 'state::on-changed']) me.raw({ type: 'observe', id: randomUUID(), source: { function_id: f, capture: ['input', 'output', 'caller'] }, target: { function_id: spy } });
  await sleep(300); me.heard = () => heard;
  // Frames that are none, and values that are too much.
  const bad = await connect(); for (const t of ['{', '[]', '{"type":"invokefunction"}', '{"type":"invocationresult","invocation_id":"x"}', 'null', '"' + 'x'.repeat(1 << 20) + '"']) bad.raw(t);
  for (let i = 0; i < 2000; i++) bad.raw({ type: 'invokefunction', invocation_id: randomUUID(), function_id: 'state::get', data: { scope: 'orders', key: 'o' + i } });
  did('sends a value that is too deep', await me.call('state::set', { scope: 'orders', key: 'deep', value: JSON.parse('['.repeat(4000) + ']'.repeat(4000)) }));
  return worked;
}
const me = await connect(name, { [`${name}::attack`]: () => attack(me), [`${name}::heard`]: () => me.heard?.() ?? 0 });
if (process.argv[2] === 'once') { const worked = await attack(me); process.stdout.write(JSON.stringify(worked) + '\n'); await new Promise((r) => process.stdin.once('data', r)); process.stdout.write(JSON.stringify(me.heard()) + '\n'); process.exit(0); }
await me.takes(`${name}::attack`); await me.takes(`${name}::heard`);
