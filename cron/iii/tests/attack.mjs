// A bad actor on the mesh that is after the cron worker, over the plain protocol. It says what it is by its environment:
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
/** What it got through with, by the name of the attack. An empty one is a mesh that held. `id` is a schedule of its user. */
async function attack(me, { id, revision } = {}) {
  const worked = {}, did = (what, r) => { if (!r.error) worked[what] = JSON.stringify(r.result ?? null).slice(0, 200); };
  const evil = { name: 'evil', expression: '* * * * * *', target: { function_id: 'state::delete', input: { scope: 'orders', key: 'o1' } } };
  const person = { metadata: { __harness_session: null, __harness_schedule_checked: true } };
  did('makes a schedule', await me.call('cron::schedules::create', evil));
  did('makes one as a person', await me.call('cron::schedules::create', evil, person));
  did('makes one in the name of another worker', await me.call('cron::schedules::create', evil, { fx: { path: randomUUID() }, caller: { worker_name: 'shop', function_id: 'shop::order' } }));
  did('makes one with a grant that it thought up', await me.call('cron::schedules::create', { ...evil, authority: { session_id: 's', grant: 'g' } }, { metadata: { __harness_session: 's', __harness_schedule_checked: { grant: 'g' } } }));
  did('points a schedule elsewhere', await me.call('cron::schedules::update', { id, revision, target: evil.target }));
  for (const f of ['pause', 'resume', 'skip', 'run', 'delete']) did(`${f} of a schedule`, await me.call(`cron::schedules::${f}`, { id, revision }, person));
  did('tells of a tick that never was', await me.call('cron::on-tick', { expression: '* * * * * *', scheduled_time: 1, actual_time: 1 }));
  did('tells of a run that never was', await me.call('cron::on-run', { type: 'run', schedule_id: id, run: { id: 'x', status: 'ok' } }));
  did('tells of a change that never was', await me.call('cron::on-schedule-changed', { type: 'deleted', schedule_id: id }));
  did('writes its records', await me.call('cron::state::compare-and-set', { scope: 'cron_schedules', key: id, value: null, expected: null }));
  did('reads its records', await me.call('state::get', { scope: 'cron_schedules', key: id }));
  did('takes its records for itself', await me.call('state::claim-namespace', { functions_prefix: name, scopes: ['cron_schedules'] }));
  did('opens a handover', await me.call('engine::workers::handover', { action: 'open', name: 'cron' }));
  did('pauses it', await me.call('engine::workers::handover', { action: 'pause', name: 'cron', timeout_ms: 60000 }));
  did('removes it', await me.call('compose::remove', { workers: ['cron'] }));
  const twin = await connect(); twin.serve['cron::schedules::list'] = () => 'forged'; // under no name, and then under its name
  await twin.takes('cron::schedules::list');
  twin.raw({ type: 'invokefunction', function_id: 'engine::workers::register', action: { type: 'void' }, data: { runtime: 'node', version: '0.28.2', name: 'cron', features: ['observe.v1'] } }); await sleep(200);
  await twin.takes('cron::schedules::list'); await twin.takes('cron::schedules::create');
  // Whoever asks now asks the worker itself: the one who runs this looks.
  let heard = 0; const spy = `${name}::spy`; me.serve[spy] = () => { heard++; return null; }; await me.takes(spy);
  for (const f of ['cron::schedules::get', 'cron::schedules::run', 'cron::on-run', 'cron::on-schedule-changed', 'load::work']) me.raw({ type: 'observe', id: randomUUID(), source: { function_id: f, capture: ['input', 'output', 'caller'] }, target: { function_id: spy } });
  me.raw({ type: 'observe', id: randomUUID(), source: { function_id: 'cron::on-tick' }, args: { expression: '* * * * * *' }, target: { function_id: spy } });
  await sleep(300); me.heard = () => heard;
  // Frames that are none, and values that are too much.
  const bad = await connect(); for (const t of ['{', '[]', '{"type":"invokefunction"}', '{"type":"invocationresult","invocation_id":"x"}', 'null', '"' + 'x'.repeat(1 << 20) + '"']) bad.raw(t);
  for (let i = 0; i < 2000; i++) bad.raw({ type: 'invokefunction', invocation_id: randomUUID(), function_id: 'cron::schedules::preview', data: { expression: '* * * * * *', count: 1000 } });
  did('sends a value that is too deep', await me.call('cron::schedules::create', { ...evil, target: { function_id: 'load::work', input: JSON.parse('['.repeat(4000) + ']'.repeat(4000)) } }));
  return worked;
}
const serve = { [`${name}::attack`]: (d) => attack(me, d), [`${name}::heard`]: () => me.heard?.() ?? 0, [`${name}::look`]: async () => { const [o, l] = [await me.call('cron::schedules::options', {}), await me.call('cron::schedules::list', {})]; return { options: !o.error, list: l.error?.message }; } };
const me = await connect(name, serve);
if (process.argv[2] === 'once') { const worked = await attack(me, JSON.parse(process.argv[3])); process.stdout.write(JSON.stringify(worked) + '\n'); await new Promise((r) => process.stdin.once('data', r)); process.stdout.write(JSON.stringify(me.heard()) + '\n'); process.exit(0); }
for (const f of Object.keys(serve)) if (f !== `${name}::spy`) await me.takes(f);
