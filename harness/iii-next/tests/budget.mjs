// The limits of a conversation: steps, tokens and money. And what harness-e2e reads before it starts.
//   node tests/budget.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, until, text, calls } from './stack.mjs';

const ALLOW = { functions: { allow: ['*'] } }, usage = { usage: { input: 100, output: 10, cost_usd: 0.001 } }, more = () => ({ ...calls(['c' + Math.random(), 'no::such']), ...usage }), failed = (r) => r.failure?.code;
const priced = (s) => s.t.fn('router::models::get', async () => ({ model: { id: 'm', provider: 'p', context_window: 200000, max_output_tokens: 8000, capabilities: ['tools'], pricing: { input: 1, output: 10, cache_write: 2 } } }));

run({
  async steps(begin) {
    const s = await begin(Array(9).fill(more())), { session_id } = await s.send({ message: 'Go', options: { ...ALLOW, max_turns: 3 } }), r = await s.end(session_id);
    has(r, { status: 'completed', stop_reason: 'max_turns', result: 'max_turns (3) reached; ending the turn.', max_turns: 3 }, 'the end'); same(s.asked.length, 3, 'asked'); same((await s.custom(session_id, 'notice')).length, 1, 'a notice'); same((await s.get('harness::status', { session_id })).stop_reason, 'max_turns', 'the lean report'); return r.result;
  },
  async tokens(begin) {
    const s = await begin(Array(9).fill({ ...more(), usage: { input: 20000, output: 10 } })), { session_id } = await s.send({ message: 'Go', options: { ...ALLOW, max_total_tokens: 40000 } }), r = await s.end(session_id);
    has(r, { status: 'failed', max_total_tokens: 40000 }, 'the end'); same(failed(r), 'harness.budget_exceeded', 'why'); same(s.asked.length, 2, 'asked'); for (const [d, why] of [[{ max_total_tokens: 1 }, 'frozen'], [{ max_cost_usd: 1 }, 'frozen']]) assert((await s.no('harness::send', { session_id, message: 'x', options: d })).message.includes(why), why);
    const { session_id: free } = await s.send({ message: 'Go', options: { max_turns: 1 } }); await s.end(free); assert((await s.no('harness::send', { session_id: free, message: 'x', options: { max_total_tokens: 5 } })).message.includes('unmetered'), 'unmetered'); return 'refused at the third';
  },
  async money(begin) {
    const s = await begin([more(), text('done')]); assert((await s.no('harness::send', { message: 'Go', model: 'm', options: { max_cost_usd: 1 } })).message.includes('no pricing'), 'no price'); await priced(s);
    const { session_id } = await s.send({ message: 'Go', options: { ...ALLOW, max_cost_usd: 0.5 } }); has(await s.end(session_id), { status: 'completed', result: 'done', max_cost_usd: 0.5 }, 'enough'); const { session_id: poor } = await s.send({ message: 'Go', options: { max_cost_usd: 0.01 } }); same(failed(await s.end(poor)), 'harness.budget_exceeded', 'too little'); same(s.asked.length, 2, 'nobody is asked'); return 'done';
  },
  // A sub-agent uses the budget of who started it.
  async child(begin) {
    const by = (d) => { const t = JSON.stringify(d.messages); return { ...(t.includes('Look at it') && !t.includes('child_session_id') ? text('found') : t.includes('child_session_id') ? text('waiting') : calls(['k', 'harness::spawn', { task: 'Look at it', options: ALLOW }])), usage: { input: 15000, output: 0 } }; };
    const s = await begin(Array(9).fill(by)), { session_id } = await s.send({ message: 'Go', options: { ...ALLOW, max_total_tokens: 60000 } }); await until('the end', async () => { const r = await s.get('harness::status', { session_id }); return r.failure?.code === 'harness.budget_exceeded' || s.asked.length === 4; }); const kid = (await s.get('harness::session-tree', { root_session_id: session_id })).sessions[1]; assert(kid, 'a child'); return `${s.asked.length} replies`;
  },
  async contracts(begin) {
    const s = await begin([calls(['o', 'harness::observe', { function_id: 'test::x', lifecycle: { expires_at: 5 } }]), text('ok')]), no = (id, d) => s.no(id, d); assert((await no('harness::send', { model: 'm', message: { role: 'assistant', content: [{ type: 'text', text: 'x' }] } })).message.includes('harness/invalid_message_role'), 'role');
    const { session_id } = await s.send({ message: { role: 'custom', custom_type: 'note', content: [{ type: 'text', text: 'Hi' }] }, options: ALLOW }); await s.end(session_id); same((await s.rows(session_id))[0].role, 'custom', 'a custom message stays one');
    const told = JSON.stringify(await s.rows(session_id)); assert(/unknown|expires_at/.test(told) && told.includes('invalid harness::observe'), 'the field: ' + told.slice(-600)); await s.get('harness::observe', { session_id, function_id: 'test::x', lifecycle: { expires_in_ms: 60000 } });
    same(await s.get('harness::teardown', { root_session_id: session_id }), { removed: 1 }, 'teardown'); const info = (await s.get('engine::functions::info', { function_ids: ['harness::send', 'harness::metrics', 'harness::teardown', 'harness::status'] })).functions; const schema = (i) => info[i].request_schema ?? info[i].request_format ?? info[i]; 
    return JSON.stringify(schema(0).properties?.message ?? Object.keys(info[0])).slice(0, 300);
  },
}, 47910);
