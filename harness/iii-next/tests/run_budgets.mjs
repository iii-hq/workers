// The budget that many conversations share, for the workflow worker. Written from the harness README ("Run budget ledgers"):
//   [HARNESS=<today's harness>] node tests/run_budgets.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, until, text, calls, connect, sleep } from './stack.mjs';

const used = (input, output = 10, cost_usd) => ({ usage: { input, output, ...(cost_usd === undefined ? {} : { cost_usd }) } }), says = (s, ...u) => ({ ...text(s), ...used(...u) });
const spoken = (d) => d.messages.filter((m) => m.role === 'user').map((m) => JSON.stringify(m.content)).join();
const priced = (s) => s.t.fn('router::models::get', async () => ({ model: { id: 'm', provider: 'p', context_window: 200000, max_output_tokens: 8000, capabilities: ['tools'], pricing: { input: 1, output: 10 } } }));
/// The workflow worker, and what it does with a ledger.
async function workflow(s) {
  const c = await connect('workflow', s.url); await c.register({ name: 'workflow' });
  const ask = async (id, d) => { const r = await c.call(id, d, {}, 15000); if (r.error) throw Object.assign(new Error(r.error.message), r.error); return r.result; };
  const no = async (id, d) => ask(id, d).then((r) => { throw new Error(`${id} should refuse: ${JSON.stringify(r)}`); }, (e) => e.message);
  const join = (message, budget_ledger, d = {}) => ask('harness::send', { model: 'm', message, options: { functions: { allow: ['*'] }, ...(budget_ledger ? { budget_ledger } : {}) }, ...d });
  return { ask, no, join, get: (id) => ask('harness::budget::get', { id }), raise: (d) => ask('harness::budget::raise', d), drop: (id) => ask('harness::budget::delete', { id }), not_join: (b, d = {}) => no('harness::send', { model: 'm', message: 'x', options: { budget_ledger: b }, ...d }) };
}
/// A reply that waits until it is let go.
const gate = () => { let open; const hangs = new Promise((r) => (open = r)); return { hangs, open }; };
const code = (r) => r.failure?.code;

run({
  // Two conversations on one ledger, and everything that is wrong with a send.
  async shared(begin) {
    const s = await begin([says('one', 1000), says('two', 2000), says('three', 500), text('four')]), w = await workflow(s), run_ = { id: 'wf:r1', max_total_tokens: 200000 };
    same(await w.get('wf:r1'), null, 'not there yet');
    const who = await s.no('harness::send', { model: 'm', message: 'x', options: { budget_ledger: run_ } }); assert(who.message.includes('harness/invalid_request: options.budget_ledger is reserved for the workflow worker (caller: test)'), who.message);
    for (const [b, why] of [[{ id: '', max_total_tokens: 1 }, '1 to 128'], [{ id: 'x'.repeat(129), max_total_tokens: 1 }, '1 to 128'], [{ id: 'wf:r1' }, 'max_total_tokens'], [{ id: 'wf:r1', max_total_tokens: 5, max_parallel: 2 }, 'max_parallel is accepted only on an objective ledger'], [{ id: 'wf:r1', max_cost_usd: -1 }, 'max_cost_usd must be a finite non-negative number'], [{ id: 'wf:r1', max_cost_usd: 1 }, 'no pricing']]) { const m = await w.not_join(b); assert(m.includes(why), `${JSON.stringify(b).slice(0, 60)}: ${m}`); }
    same(await w.get('wf:r1'), null, 'none of them made it');
    const a = (await w.join('A', run_)).session_id; has(await s.end(a), { status: 'completed', result: 'one' }, 'a'); const b = (await w.join('B', run_)).session_id; await s.end(b);
    same(await w.get('wf:r1'), { id: 'wf:r1', tokens: { total: 200000, used: 3020, reserved: 0, remaining: 196980 }, cost_usd: { total: null, used: 0, reserved: 0, remaining: null }, stranded: { tokens: 0, cost_usd: 0 } }, 'what both used');
    const other = await w.not_join({ id: 'wf:r1', max_total_tokens: 5 }); assert(other.includes('invalid_request'), other);
    await w.join('again', undefined, { session_id: a }); await s.end(a); same((await w.get('wf:r1')).tokens.used, 3530, 'it stays on it');
    const moved = await w.not_join({ id: 'wf:r2', max_total_tokens: 5 }, { session_id: a }); assert(moved.includes('invalid_request'), moved);
    for (const f of ['raise', 'delete']) { const r = await s.no(`harness::budget::${f}`, { id: 'wf:r1', ...(f === 'raise' ? { max_total_tokens: 300000 } : {}) }); assert(/workflow worker/.test(r.message), r.message); }
    same(await w.drop('wf:r1'), { deleted: true }, 'deleted'); same([await w.drop('wf:r1'), await w.get('wf:r1')], [{ deleted: false }, null], 'gone');
    await w.join('once more', undefined, { session_id: a }); same(code(await s.end(a)), 'harness.budget_unavailable', 'no ledger, no reply'); return [other, moved].join(' | ');
  },
  // It waits for the room that others only hold, and is refused when that room is used.
  async room(begin) {
    const first = gate(), s = await begin([{ ...says('one', 1000), hangs: first.hangs }, says('two', 9000), text('three')]), w = await workflow(s), b = { id: 'wf:r', max_total_tokens: 20000 };
    const a = (await w.join('A', b)).session_id; await until('a asks', () => s.asked.length === 1); const held = (await w.get('wf:r')).tokens; assert(held.reserved > 8000 && held.used === 0, JSON.stringify(held));
    const c = (await w.join('C', b)).session_id; await sleep(700); same(s.asked.length, 1, 'c waits'); same((await s.get('harness::status', { session_id: c })).status, 'running', 'c runs'); first.open(); same((await s.end(a)).result, 'one', 'a'); same((await s.end(c)).result, 'two', 'c');
    const d = (await w.join('D', b)).session_id, r = await s.end(d); has(r, { status: 'failed' }, 'd'); same(code(r), 'harness.budget_exceeded', 'why'); same(s.asked.length, 2, 'nobody is asked'); assert(/^generation requires up to \d+ tokens, but only 9980 remain in the shared 20000-token budget$/.test(r.result_error), r.result_error); return r.result_error;
  },
  async stopped(begin) {
    const first = gate(), s = await begin([{ ...says('one', 1000), hangs: first.hangs }]), w = await workflow(s), b = { id: 'wf:r', max_total_tokens: 20000 };
    await w.join('A', b); await until('a asks', () => s.asked.length === 1); const c = (await w.join('C', b)).session_id; await sleep(400); await s.get('harness::stop', { session_id: c }); same((await s.end(c)).status, 'cancelled', 'a stop ends the wait'); first.open(); return 'cancelled';
  },
  // At most so many at once, until more are allowed.
  async parallel(begin) {
    const gates = [gate(), gate(), gate()], s = await begin(gates.map((g, i) => ({ ...says('r' + i, 100), hangs: g.hangs }))), w = await workflow(s), b = { id: 'wfo:audit', max_parallel: 1 };
    const ids = []; for (const m of ['A', 'B', 'C']) { ids.push((await w.join(m, b)).session_id); await sleep(150); } await sleep(500); same(s.asked.length, 1, 'one at a time'); const g = await w.get('wfo:audit'); has(g, { max_parallel: 1, open: 1 }, 'the report'); same([g.tokens.total, g.tokens.remaining], [null, null], 'no cap');
    has(await w.raise({ id: 'wfo:audit', max_parallel: 2 }), { max_parallel: 2, open: 1 }, 'raised'); await until('a second', () => s.asked.length === 2); await sleep(400); same(s.asked.length, 2, 'two at a time'); gates[0].open(); await until('the third', () => s.asked.length === 3); gates[1].open(); gates[2].open(); for (const id of ids) same((await s.end(id)).status, 'completed', 'done');
    has((await w.get('wfo:audit')).tokens, { used: 330, reserved: 0 }, 'all counted'); return '1, then 2';
  },
  async raised(begin) {
    const s = await begin([says('one', 100), says('two', 100), text('three')]), w = await workflow(s), b = { id: 'wf:r', max_total_tokens: 20000 }; await priced(s);
    same(await w.raise({ id: 'wf:r', max_total_tokens: 1 }), null, 'nothing there'); const a = (await w.join('A', b)).session_id; await s.end(a);
    const no = {}; for (const [d, why] of [[{}, 'a raise needs max_total_tokens, max_cost_usd or max_parallel'], [{ max_total_tokens: 100 }, 'max_total_tokens'], [{ max_cost_usd: 5 }, 'max_cost_usd'], [{ max_parallel: 2 }, 'max_parallel']]) { const m = await w.no('harness::budget::raise', { id: 'wf:r', ...d }); assert(m.includes('harness/invalid_request') && m.includes(why), m); no[why] = m; }
    has((await w.raise({ id: 'wf:r', max_total_tokens: 30000 })).tokens, { total: 30000, used: 110 }, 'raised'); await s.end((await w.join('B', b)).session_id); same((await w.get('wf:r')).tokens.used, 220, 'the old limits still join'); assert((await w.not_join({ id: 'wf:r', max_total_tokens: 40000 })).includes('invalid_request'), 'more do not'); return Object.values(no).join(' | ');
  },
  async money(begin) {
    const s = await begin([says('one', 100, 10, 0.25), text('two')]), w = await workflow(s); await priced(s); await s.end((await w.join('A', { id: 'wf:m', max_cost_usd: 0.4 })).session_id);
    same((await w.get('wf:m')).cost_usd, { total: 0.4, used: 0.25, reserved: 0, remaining: 0.15 }, 'dollars'); const all = (await s.end((await w.join('B', { id: 'wf:m', max_cost_usd: 0.4 })).session_id)); return all.status;
  },
  // The harness starts again in the middle of a reply: a run keeps what was held, an objective pays it.
  async restart(begin) {
    const never = gate(), s = await begin([{ ...says('x', 1), hangs: never.hangs }, { ...says('x', 1), hangs: never.hangs }]), w = await workflow(s); await w.join('A', { id: 'wf:r', max_total_tokens: 100000 }); await w.join('B', { id: 'wfo:o', max_total_tokens: 100000, max_parallel: 1 }); await until('both ask', () => s.asked.length === 2);
    const held = (await w.get('wfo:o')).tokens.reserved; assert(held > 8000, 'held ' + held); s.old.kill('SIGKILL'); await sleep(300); s.harness(2);
    const o = await until('it is back', async () => { const o = await w.get('wfo:o').catch(() => null); return o && o.stranded.tokens > 0 && o; }); has(o.stranded, { tokens: held }, 'paid in full'); assert(o.tokens.used === held, JSON.stringify(o)); const r = await w.get('wf:r'); has(r.stranded, { tokens: 0 }, 'a run pays nothing'); assert(r.tokens.used === 0 && r.tokens.reserved >= held, JSON.stringify(r)); return held;
  },
  // A sub-agent is on the ledger of who started it, and a side chat is not.
  async below(begin) {
    const by = (d) => { const t = spoken(d); return t.includes('Look at it') && !t.includes('Go') ? says('found', 200) : t.includes('Aside') ? says('aside', 5000) : JSON.stringify(d.messages).includes('child_session_id') ? says('ok', 30) : { ...calls(['k', 'harness::spawn', { task: 'Look at it', options: { functions: { allow: [] } } }]), ...used(1) }; };
    const s = await begin(Array(9).fill(by)), w = await workflow(s), id = (await w.join('Go', { id: 'wf:r', max_total_tokens: 200000 })).session_id; await until('the report came', async () => s.asked.length >= 4 && (await s.end(id)) && (await w.get('wf:r')).tokens.reserved === 0); await sleep(300); const n = (await w.get('wf:r')).tokens.used; assert(n >= 210 + 11 + 40, 'the sub-agent counts: ' + n);
    const side = (await s.get('harness::side-chat::open', { session_id: id })).session_id; await s.send({ session_id: side, message: 'Aside' }); await s.end(side); same((await w.get('wf:r')).tokens.used, n, 'a side chat does not'); return n;
  },
}, 47980);
