// What goes on around a compaction, where no scenario looks.
//   node tests/compact.mjs <engine> <bin dir of the workers> [test ..]
import { run, assert, until, text, calls, sleep } from './stack.mjs';

const MANY = 'The plan has many parts. ';
const billed = (s, input) => ({ ...text(s), usage: { input, output: 10 } });
/// A model that answers turns with `turn(n, request)` and writes summaries with `summary(n, request)`.
const model = (turn, summary = () => text('SUMMARY')) => {
  const n = { turn: 0, summary: 0 };
  return new Proxy([], { get: () => (d) => (d.request_id ? turn(n.turn++, d) : summary(n.summary++, d)) });
};
const ready = async (s, autocompact) => {
  s.told = []; await s.t.fn('test::told', async (d) => { s.told.push(d); return {}; });
  s.t.raw({ type: 'observe', id: 'told', source: { function_id: 'harness::on-compaction' }, target: { function_id: 'test::told' } });
  if (autocompact) { const r = await s.t.call('harness::chat-settings::set', { patch: { autocompact } }); assert(r.result, JSON.stringify(r.error)); }
  s.all = async (session_id) => (await s.t.call('session::messages', { session_id, include_custom: true, limit: 200 })).result.messages;
  s.customs = async (session_id, kind) => (await s.all(session_id)).filter((r) => r.custom?.custom_type === kind).map((r) => r.custom.data);
  s.turn = async (message, d = {}) => { const r = await s.send({ message, ...d }); const end = await s.end(r.session_id); assert(end.status === 'completed', JSON.stringify(end)); return end; };
  return s;
};
const on = { mode: 'tokens', tokens: 20000 };

run({
  async command(begin) {
    const s = await ready(await begin(model((n) => text('answer ' + n + ' ' + MANY.repeat(3000)))));
    const { session_id } = await s.turn('First.'); for (const m of ['Second.', 'Third.', 'Fourth.']) await s.turn(m, { session_id });
    const d = { session_id, message: '/compact keep the ticket ids', idempotency_key: 'k' }, sent = await s.send(d);
    assert(sent.compaction?.compaction_id, 'a command starts a compaction: ' + JSON.stringify(sent));
    const [record] = await until('the record', async () => { const r = await s.customs(session_id, 'compaction'); return r.length && r; });
    assert(record.summary === 'SUMMARY' && record.trigger === 'command' && record.context_after < record.context_before, JSON.stringify(record));
    assert(JSON.stringify(s.asked.find((a) => !a.request_id)).includes('keep the ticket ids'), 'the summariser hears what to keep');
    assert((await s.customs(session_id, 'command'))[0].text === '/compact keep the ticket ids', 'the command stays visible');
    assert((await s.send(d)).deduplicated, 'the same key compacts once');
    await until('both events', () => s.told.length === 2); assert(s.told.map((t) => t.input?.phase ?? t.phase).join() === 'started,completed', JSON.stringify(s.told));
    const before = s.asked.length; await s.turn('Fifth.', { session_id });
    const next = s.asked[before]; assert(next.system_prompt.includes('SUMMARY') && !JSON.stringify(next.messages).includes('First.'), 'the next turn goes on from the summary');
    assert((await s.customs(session_id, 'compaction')).length === 1, 'one record');
    return `${record.context_before} to ${record.context_after} tokens`;
  },
  async small(begin) {
    const s = await ready(await begin(model(() => text('hi')))), { session_id } = await s.turn('First.');
    const one = (await s.t.call('harness::compact', { session_id, force: true })).result;
    assert(one.status === 'empty' && one.message.startsWith('nothing to compact yet'), JSON.stringify(one));
    const none = await s.t.call('harness::compact', { session_id: 's_none' });
    assert(none.error, 'without a turn and a model there is nothing to go by');
    return one.message;
  },
  async stop(begin) {
    let open; const gate = new Promise((r) => (open = r));
    const s = await ready(await begin(model((n) => billed('answer ' + n, n === 2 ? 50000 : 10), async () => { await gate; return text('SUMMARY'); })), on);
    const { session_id } = await s.turn('First. ' + MANY.repeat(900));
    await s.turn('Second.', { session_id }); await s.send({ session_id, message: 'Third.' }); await until('the summary is asked for', () => s.asked.some((a) => !a.request_id));
    assert((await s.ask('harness::status', { session_id })).status === 'running', 'the turn waits for it');
    assert((await s.send({ session_id, message: 'Fourth.' })).queued, 'a message waits meanwhile');
    const t = Date.now(); assert((await s.ask('harness::stop', { session_id })).stopping, 'it can be stopped');
    await until('the fourth answer', async () => (await s.rows(session_id)).some((r) => r.content?.[0]?.text === 'answer 3')).catch(async (e) => { throw new Error(e.message + JSON.stringify([await s.ask('harness::status', { session_id, verbose: true }), (await s.all(session_id)).slice(-5)]).slice(0, 3500)); }); const took = Date.now() - t; open();
    const end = await s.end(session_id); assert(end.status === 'completed' && end.result === 'answer 3', JSON.stringify(end));
    const notes = (await s.customs(session_id, 'notice')).map((n) => n.reason); assert(notes.join() === 'compacting,cancelled', notes.join());
    assert(!(await s.customs(session_id, 'compaction')).length, 'no record of a stopped compaction');
    return `${took} ms from the stop to the next answer`;
  },
  async crash(begin) {
    let open; const gate = new Promise((r) => (open = r));
    const s = await ready(await begin(model((n) => billed('answer ' + n, n === 2 ? 50000 : 10), async (n) => { if (n === 0) await gate; return text('SUMMARY'); })), on);
    const { session_id } = await s.turn('First. ' + MANY.repeat(900));
    await s.turn('Second.', { session_id }); await s.send({ session_id, message: 'Third.' }); await until('the summary is asked for', () => s.asked.some((a) => !a.request_id));
    s.old.kill('SIGKILL'); open(); await sleep(500); s.harness(2);
    const end = await s.end(session_id); assert(end.status === 'completed' && end.result === 'answer 2', JSON.stringify(end));
    const notes = (await s.customs(session_id, 'notice')).map((n) => n.reason), records = await s.customs(session_id, 'compaction');
    assert(notes.filter((n) => n === 'compacting').length === 1 && records.length === 1, JSON.stringify([notes, records]));
    await sleep(200); assert(s.over.length === 3, `the ends were told ${s.over.length} times`);
    return notes.join() + ', ' + records[0].summary;
  },
  async failure(begin) {
    const use = [10, 10, 50000, 50500, 53000];
    const s = await ready(await begin(model((n) => billed('answer ' + n, use[n]), (n) => { if (n === 0) throw new Error('The summary broke.'); return text('SUMMARY'); })), on);
    const { session_id } = await s.turn('First. ' + MANY.repeat(900)); await s.turn('Second.', { session_id }); await s.turn('Third.', { session_id });
    const tried = () => s.asked.filter((a) => !a.request_id).length, one = tried();
    const notes = await s.customs(session_id, 'notice'); assert(notes.at(-1).reason === 'failed' && notes.at(-1).message.startsWith('Auto-compact failed: '), JSON.stringify(notes));
    await s.turn('Fourth.', { session_id }); assert(tried() === one, 'it waits until there is more to gain');
    await s.turn('Fifth.', { session_id }); assert((await s.customs(session_id, 'compaction')).length === 1, 'then it tries again');
    const log = await s.ask('harness::autocompact::log', {}); assert(log.length === 1 && log[0].session_id === session_id && log[0].trigger === 'auto', JSON.stringify(log));
    const models = await s.ask('harness::autocompact::models', {}); assert(models.length === 1 && models[0].model === 'm' && models[0].usable > 100000, JSON.stringify(models));
    return notes.at(-1).message;
  },
  async inside(begin) {
    const s = await ready(await begin(model((n) => (n < 8 ? calls(['c' + n, 'test::read', { n }]) : text('done')))), on);
    await s.t.fn('test::read', async (d) => text(`part ${d.n}: ` + MANY.repeat(1500)));
    const end = await s.turn('Read all eight parts.', { options: { functions: { allow: ['test::read', 'harness::todo'], expose: 'native' } } });
    const records = await s.customs(end.session_id, 'compaction'), results = (await s.rows(end.session_id)).filter((r) => r.role === 'function_result');
    assert(records[0]?.trigger === 'inline' && records.every((r) => r.threshold_tokens === 20000), JSON.stringify(records));
    assert(results.length === 8 && results.every((r) => !r.is_error), 'each part is read once');
    for (const a of s.asked.filter((a) => a.request_id)) for (const m of a.messages) if (m.role === 'function_result') assert(JSON.stringify(a.messages).includes(`"id":"${m.function_call_id}"`), 'a result without its call was sent');
    return `${records.length} compactions in ${s.asked.filter((a) => a.request_id).length} steps`;
  },
  async settings(begin) {
    const s = await ready(await begin([])), set = (patch) => s.t.call('harness::chat-settings::set', { patch });
    const bad = await set({ autocompact: { mode: 'tokens', tokens: 5 } }); assert(JSON.stringify(bad.error).includes('bad_tokens'), JSON.stringify(bad));
    await set({ autocompact: { ...on, instructions: 'the ids' }, default_model: { model: 'p::m' } });
    const off = (await set({ autocompact: { mode: 'off' }, descriptions: { agent_writes: false } })).result.settings, got = await s.ask('harness::chat-settings::get', {});
    assert(JSON.stringify(off) === JSON.stringify(got), JSON.stringify([off, got]));
    assert(got.autocompact.mode === 'off' && got.autocompact.tokens === 20000 && !got.descriptions.agent_writes && got.default_model.model === 'p::m' && got.titles === 'harness', JSON.stringify(got));
    const cleared = (await set({ default_model: null })).result.settings; assert(cleared.default_model === null, 'an unset model is null: ' + JSON.stringify(cleared));
    return JSON.stringify(got.autocompact);
  },
}, 49510);
