// What a conversation may touch, and what runs side by side.
//   node tests/limits.mjs <engine> <bin dir of the workers> [test ..]
import { run, assert, until, text, calls, connect, sleep } from './stack.mjs';

const by = { tool: 'iiic', method: 'compiled', language: 'iii', gaps: [] }, request = { type: 'object', properties: { n: { type: 'integer' } } };
async function shop(s, slow = 300) {
  const c = await connect('shop', s.url), ran = []; await c.register({ name: 'shop' });
  const fn = (name, kind, what, laws) => c.fn('shop::' + name, async () => { const r = { name, from: Date.now() }; ran.push(r); await sleep(slow); r.to = Date.now(); return { [name]: true }; }, { request_format: request, effects: { list: [{ kind, name: 'shop:' + what }], laws, earned_by: by } });
  await fn('orders', 'read', 'Order'); await fn('stock', 'read', 'Stock'); await fn('wipe', 'delete', 'Order'); await fn('archive', 'write', 'Order');
  return ran;
}
const limits = [{ name: 'limits', grade: 'self-declared', effects: { read: 'all', write: ['shop:Order'], connects: 'all', io: true } }];
const allowed = { functions: { allow: ['shop::*'], allowed_effects: limits } };
const through = (id, f, payload = {}) => [id, 'agent_call', { function: f, description: 'x', payload }];
const results = (rows) => rows.filter((r) => r.role === 'function_result');
const said = (r) => r.content.map((b) => b.text).join('\n');

run({
  async refused(begin) {
    const s = await begin([calls(through('c1', 'shop::orders'), through('c2', 'shop::wipe')), text('ok')]), ran = await shop(s, 10);
    const { session_id } = await s.send({ message: 'Go.', options: allowed }); const end = await s.end(session_id);
    assert(end.status === 'completed', JSON.stringify(end));
    const [fine, refused] = results(await s.rows(session_id));
    assert(!fine.is_error && refused.is_error, 'only the delete is refused');
    assert(!ran.some((r) => r.name === 'wipe'), 'the refused call did not run');
    for (const part of ['FX_DENIED', 'nothing ran', 'delete shop:Order', 'shop::archive']) assert(said(refused).includes(part), `"${part}" is not in: ${said(refused)}`);
    assert(s.asked[0].tools.map((x) => x.name).join() === 'agent_call,harness::todo', JSON.stringify(s.asked[0].tools.map((x) => x.name)));
    return said(refused).split('\n').at(-1);
  },
  async together(begin) {
    const s = await begin([calls(through('c1', 'shop::orders'), through('c2', 'shop::stock'), through('c3', 'shop::archive'), through('c4', 'shop::orders')), text('ok')]), ran = await shop(s);
    const { session_id } = await s.send({ message: 'Go.', options: allowed }); await s.end(session_id);
    const [a, b, w, c] = ran;
    assert(ran.map((r) => r.name).sort().join() === 'archive,orders,orders,stock', JSON.stringify(ran));
    assert(b.from < a.to && a.from < b.to, 'two that only look run side by side');
    assert(w.name === 'archive' && w.from >= Math.max(a.to, b.to) - 5 && c.from >= w.to - 5, 'a change runs alone: ' + JSON.stringify(ran));
    assert(results(await s.rows(session_id)).map((r) => r.function_call_id).join() === 'c1,c2,c3,c4', 'the results keep their order');
    return `${ran.length} calls in ${c.to - a.from} ms`;
  },
  async again(begin) {
    const s = await begin([calls(through('c1', 'shop::orders')), calls(through('c2', 'shop::archive')), text('ok')]), ran = await shop(s, 1500);
    const { session_id } = await s.send({ message: 'Go.', options: allowed });
    await until('it looks', () => ran.length === 1); s.old.kill('SIGKILL'); await sleep(200); const second = s.harness(2);
    await until('it changes', () => ran.some((r) => r.name === 'archive'), 30000); second.kill('SIGKILL'); await sleep(200); s.harness(3);
    const end = await s.end(session_id), [look, change] = results(await s.rows(session_id));
    assert(end.status === 'completed', JSON.stringify(end));
    assert(ran.filter((r) => r.name === 'orders').length === 2 && !look.is_error, 'what only looks runs again');
    assert(ran.filter((r) => r.name === 'archive').length === 1 && change.details.error === 'interrupted', 'what changes something does not');
    return ran.map((r) => r.name).join(' ');
  },
  async misfit(begin) {
    const s = await begin([calls(through('c1', 'shop::strict', { n: 'many' })), text('ok')]);
    await s.t.fn('shop::strict', async () => { throw new Error('no'); }, { request_format: request });
    const { session_id } = await s.send({ message: 'Go.', options: { functions: { allow: ['shop::*'] } } }); await s.end(session_id);
    const [r] = results(await s.rows(session_id)); assert(said(r).includes('`n`: "many" is no integer'), said(r));
    return 'the reason is there';
  },
}, 49430);
