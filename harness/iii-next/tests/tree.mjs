// A conversation with its sub-agents, as the ADE handles it: deleting, usage, the order of what waits, and which chats wait. Written from the
// harness README and its architecture notes:
//   node tests/tree.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, there, until, text, calls } from './stack.mjs';

const words = (m) => (m.content ?? []).map((b) => b.text ?? '').join(''), meta = async (s, id) => (await s.get('session::get', { session_id: id }))?.meta, ALLOW = { functions: { allow: ['*'] } };
const spawn = (n, d = {}) => calls([n, 'harness::spawn', { task: 'Look at ' + n, options: ALLOW, ...d }]), usage = (n, more = {}) => ({ usage: { input: n, output: 1, cost_usd: n / 1000, ...more } });
const DEL = 'harness::delete-session-tree', rows = async (s, parent) => (await s.get('harness::session-tree', { root_session_id: parent })).sessions;
const deletions = async (s) => { const all = []; await s.t.fn('test::gone', async (d) => { all.push(d); return {}; }); s.t.raw({ type: 'observe', id: 'gone', source: { function_id: 'harness::on-session-tree-deletion' }, target: { function_id: 'test::gone' } }); return all; };

run({
  async delete(begin) {
    let open; const gate = new Promise((r) => (open = r)), last = (d) => words(d.messages.filter((m) => m.role === 'user').at(-1) ?? {});
    const by = async (d) => { const t = JSON.stringify(d.messages); if (t.includes('stopped and deleted')) return text('Fine, without it.'); if (t.includes('Look at kid')) { if (!t.includes('child_session_id')) return spawn('grand'); return text('I wait.'); } if (t.includes('Look at grand')) { await gate; return text('late'); } return t.includes('child_session_id') ? text('waiting') : spawn('kid', { options: { ...ALLOW, orchestrator: true } }); };
    const s = await begin(Array(12).fill(by)), seen = await deletions(s), { session_id: top } = await s.send({ message: 'Go', options: ALLOW });
    const tree = await until('three of them', async () => { const r = await rows(s, top); return r.length === 3 && r; }); const [, kid, grand] = tree; same(tree.map((r) => r.depth), [0, 1, 2], 'depths'); same([kid.parent_session_id, grand.parent_session_id], [top, kid.session_id], 'parents'); assert(kid.parent_turn_id, 'turn');
    await until('all at work', async () => s.asked.some((d) => last(d).includes('Look at grand')));
    const d = await s.get(DEL, { session_id: kid.session_id }); has(d, { attempt: 1, session_id: kid.session_id, status: 'deleting', deleted_session_ids: [] }, 'accepted'); has(await s.get(DEL, { session_id: kid.session_id }), { operation_id: d.operation_id, attempt: 1 }, 'again');
    const e = await until('the end', () => seen[0]); const x = e.input ?? e; has(x, { operation_id: d.operation_id, status: 'completed', deleted_session_ids: [grand.session_id, kid.session_id] }, 'told'); has(await s.get(DEL + '-status', { operation_id: d.operation_id }), { status: 'completed' }, 'status'); same((await s.get(DEL + '-status', { operation_id: 'nobody' })) ?? null, null, 'nobody');
    for (const r of [kid, grand]) { same(await meta(s, r.session_id), undefined, 'the session'); same((await s.ask('harness::status', { session_id: r.session_id })) === true, true, 'the record'); }
    await until('its parent goes on', async () => (await s.rows(top)).map(words).at(-1) === 'Fine, without it.'); has(await s.end(top), { status: 'completed' }, 'the parent'); assert((await s.no('harness::send', { session_id: kid.session_id, message: 'Hi' })).message.includes('deleted'), 'no message'); open(); same((await rows(s, top)).length, 1, 'the tree'); return 'kid and grand';
  },
  // What goes with a conversation: its side chats, its open questions, its observers.
  async beside(begin) {
    const s = await begin([calls(['q', 'harness::ask', { questions: [{ header: 'Which', question: 'Which?', options: [{ label: 'A' }, { label: 'B' }] }] }]), text('ok'), text('side')]), seen = await deletions(s); const { session_id: id } = await s.send({ message: 'Go', options: ALLOW });
    await until('the card', async () => (await s.get('harness::ask::list', { session_id: id })).entries.length); const r = await s.end(id);
    await s.get('harness::observe', { session_id: id, function_id: 'test::x', label: 'the build', lifecycle: { expires_in_ms: 60000 } }); await there(s, 'harness::observers::waiting'); has((await s.get('harness::observers::waiting')).sessions[0], { session_id: id, observers: 1, labels: ['the build'] }, 'waits');
    const { session_id: side } = await s.get('harness::side-chat::open', { session_id: id }); await s.get(DEL, { session_id: id }); const e = await until('the end', () => seen[0]); has(e.input ?? e, { status: 'completed', deleted_session_ids: [side, id] }, 'both');
    same((await s.get('harness::ask::list', {})).entries, [], 'cards'); same((await s.get('harness::observers::waiting')).sessions, [], 'observers'); return r.status;
  },
  async metrics(begin) {
    let waits = false; const by = async (d) => { const t = JSON.stringify(d.messages); if (d.messages.some((m) => m.role === 'user' && words(m).startsWith('[notification]'))) return { ...text('done'), ...usage(30, { output: undefined }) }; if (d.messages.some((m) => words(m) === 'Look at kid')) { await until('the parent', () => waits); return { ...text('found'), ...usage(20) }; } waits = t.includes('child_session_id'); return waits ? { ...text('waiting'), ...usage(0) } : { content: [...spawn('kid').content, { type: 'function_call', id: 'no', function_id: 'no::such', arguments: {} }], ...usage(10) }; };
    const s = await begin(Array(6).fill(by)), { session_id: top } = await s.send({ message: 'Go', options: ALLOW }); const m = await until('everybody is done', async () => { const m = await s.get('harness::metrics', { session_id: top }); return m.complete && m; });
    has(m.totals, { sessions: 2, turns: 4, function_calls: 2, function_call_errors: 1, input_tokens: 60, output_tokens: 3, cost_usd: 0.06 }, 'totals'); same(m.totals.reasoning_tokens ?? null, null, 'nobody says it'); has(m.totals.by_model[0], { provider: 'p', model: 'm', turns: 4, input_tokens: 60 }, 'by model');
    const [a, b] = m.by_session; has(a, { session_id: top, depth: 0, turns: 3, input_tokens: 40 }, 'the parent'); has(b, { parent_session_id: top, depth: 1, input_tokens: 20 }, 'the child'); assert(a.context?.total > 0, 'context'); assert(m.traces === undefined || m.traces === null || m.traces.by_session.length === 2, 'traces');
    const whole = await s.get('harness::metrics', { root_session_id: b.session_id, omit_context: true }); same([whole.root_session_id, whole.by_session[0].context ?? null], [top, null], 'from the child'); const part = await s.get('harness::metrics', { session_id: b.session_id, subtree: true }); same([part.totals.sessions, part.by_session[0].parent_session_id], [1, top], 'only the child');
    const { session_id: side } = await s.get('harness::side-chat::open', { session_id: top }); const f = await s.get('harness::metrics', { session_id: side, subtree: true }); same([f.totals.turns, f.by_session[0].forked.turns, f.by_session[0].forked.input_tokens], [0, 3, 40], 'a copy'); assert((await s.no('harness::metrics', {})).message.includes('root_session_id'), 'nobody named'); return `${m.totals.input_tokens} tokens`;
  },
  async queue(begin) {
    let open; const gate = new Promise((r) => (open = r)), s = await begin([async () => { await gate; return text('one'); }, ...Array(3).fill(text('next'))]), { session_id: id } = await s.send({ message: 'Go' }); await until('the model', () => s.asked.length); for (const m of ['a', 'b', 'c']) await s.send({ session_id: id, message: m });
    const at = async () => (await s.get('harness::status', { session_id: id, verbose: true })).queued, names = async () => (await at()).map((q) => words(q.message)).join(''); const [a, b, c] = await at();
    has(await s.get('harness::move_queued', { session_id: id, entry_id: c.entry_id, before_entry_id: a.entry_id }), { moved: true }, 'first'); same(await names(), 'cab', 'order'); has(await s.get('harness::move_queued', { session_id: id, entry_id: c.entry_id }), { moved: true }, 'last'); same(await names(), 'abc', 'order'); const t = (await at()).map((q) => q.queued_at); assert(t[0] < t[1] && t[1] < t[2], 'times');
    has(await s.get('harness::move_queued', { session_id: id, entry_id: 'nobody' }), { moved: false }, 'nobody'); has(await s.get('harness::move_queued', { session_id: id, entry_id: b.entry_id, before_entry_id: a.entry_id }), { moved: true }, 'b'); open(); await until('all are said', async () => !(await at()).length); same((await s.rows(id)).filter((m) => m.role === 'user').map(words).join(''), 'Gobac', 'said'); return 'bac';
  },
  async small(begin) {
    const s = await begin([]), set = (question_id, outcome) => s.get('harness::ask::settle', { session_id: 'x', question_id, outcome }); await set('1', 'answered'); await set('2', 'answered'); await set('1', 'dismissed');
    same((await s.get('harness::ask::settlements', { session_id: 'x' })).settlements.map((r) => [r.question_id, r.outcome]), [['2', 'answered'], ['1', 'dismissed']], 'settled'); same((await s.get('harness::ask::settlements', { session_id: 'y' })).settlements, [], 'none'); await s.no('harness::ask::settle', { session_id: 'x', question_id: ' ', outcome: 'answered' });
    for (const [model, allow_prune] of [['claude-opus-5-5-20260901', false], ['openai::small', true]]) same(await s.get('harness::context-policy', { model }), { allow_prune }, model); return 'settled';
  },
}, 47810);
