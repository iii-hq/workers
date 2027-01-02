// Conversations that another harness runs. Each scenario is written from the harness README and tech-specs/2026-12-chat-harnesses, and passes
// on today's harness too:
//   HARNESS=<today's harness> node tests/elsewhere.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, there, until, text, connect, sleep } from './stack.mjs';
import { tmux } from './tmux.mjs';

const own = { model: undefined, harness: 'fake' };
/// A worker that runs the harness `fake`. `turns` is what it was asked to run, and `on` how it answers.
async function fake(s, more = {}, id = 'fake') {
  const c = await connect(id, s.url), f = { c, turns: [], calls: [], on: {} }; await c.register({ name: id });
  f.row = { id, name: 'Fake', description: 'A stand-in', worker: id, state: 'ready', capabilities: { model: true, effort: true, stop: true }, ...more };
  const fn = (name, by) => c.fn(`${id}::harness::${name}`, async (d) => { f.calls.push([name, d]); return (f.on[name] ?? by)(d); });
  await fn('describe', () => f.row); await fn('turn', (d) => { f.turns.push(d); return { accepted: true }; }); await fn('cancel', () => ({ cancelling: true }));
  await fn('steer', () => ({ accepted: true })); await fn('release', () => ({ status: 'released' }));
  await fn('models', () => ({ providers: [{ id: 'fake', display_name: 'Fake' }], models: [{ id: 'f1', provider: 'fake', display_name: 'F1' }, { id: 'lost' }, { provider: 'fake' }] }));
  await fn('commands', () => ({ commands: [{ name: 'review', description: 'Review', input_hint: 'path' }, { description: 'no name' }] }));
  f.asked = (name) => f.calls.filter(([n]) => n === name).map(([, d]) => d);
  f.turn = (n) => until(`turn ${n}`, () => f.turns[n - 1]);
  f.report = async (t, d) => (await c.call('harness::turn::report', { session_id: t.session_id, turn_id: t.turn_id, ...d })).result;
  f.say = async (t, words) => { await c.call('session::append', { session_id: t.session_id, message: { role: 'assistant', content: [{ type: 'text', text: words }], stop_reason: 'end', model: 'f1', provider: 'fake', agent: id, timestamp: Date.now() }, origin: { turn_id: t.turn_id } }); };
  f.done = (t, d) => f.report(t, { kind: 'completed', ...d });
  await there(s, ...['describe', 'turn', 'cancel', 'steer'].map((n) => `${id}::harness::${n}`));
  return f;
}
const events = async (s, id) => { const all = []; await s.t.fn('test::ev', async (d) => { all.push(d.output); return {}; }); s.t.raw({ type: 'observe', id, source: { function_id: id }, target: { function_id: 'test::ev' } }); await sleep(300); return all; };
const users = async (s, id) => (await s.rows(id)).filter((r) => r.role === 'user').map((r) => r.content[0].text).join();

run({
  // The harness keeps the turn, and the worker runs the agent and says what it says.
  async turn(begin) {
    const s = await begin([]), f = await fake(s), started = await events(s, 'harness::on-turn-started');
    const d = { ...own, message: 'Hello.', model: 'f1', provider: 'fake', idempotency_key: 'k', options: { thinking_level: 'high', metadata: { fs_scope: { root: '/work' } } } };
    const sent = await s.send(d), { session_id, turn_id } = sent, t = await f.turn(1);
    has(t, { session_id, turn_id, harness: 'fake', model: 'f1', provider: 'fake', thinking_level: 'high', cwd: '/work' }, 'the turn'); same(t.message.content[0].text, 'Hello.', 'the message'); assert(t.user_entry_id && !t.retry, 'its entry');
    has((await s.get('session::get', { session_id })).meta, { harness: 'fake', status: 'working' }, 'the conversation'); has(await s.ask('harness::status', { session_id }), { status: 'running', turn_id }, 'status');
    same([(await s.send(d)).turn_id, f.turns.length], [turn_id, 1], 'sent twice');
    same(await f.report(t, { kind: 'progress', context: { used: 1000, size: 5000 } }), { ok: true }, 'progress'); await f.say(t, 'Hi.'); same(await f.done(t), { ok: true }, 'done');
    const end = await s.end(session_id); has(end, { status: 'completed', turn_id }, 'the end'); has(end.context, { total: 1000, usable: 5000, free: 4000 }, 'context');
    same((await s.get('session::get', { session_id })).meta.status, 'done', 'the conversation after'); same((await s.rows(session_id)).map((r) => r.role).join(), 'user,assistant', 'rows');
    has(await until('the event', () => s.over[0]), { session_id: undefined }, 'event'); has(s.over[0].output, { session_id, turn_id, status: 'completed', terminal: true }, 'completed'); has(started[0], { session_id, turn_id, entry_id: t.user_entry_id }, 'started');
    same((await f.done(t)).stale, true, 'twice'); assert(!s.asked.length, 'iii asked its model');
    // The next message goes there too, and the folder stays.
    await s.send({ message: 'Again.', model: undefined, session_id }); has(await f.turn(2), { cwd: '/work' }, 'the next one'); return 'hi';
  },
  async queue(begin) {
    const s = await begin([]), f = await fake(s), { session_id } = await s.send({ ...own, message: 'One.', model: 'f1', provider: 'fake' }), t = await f.turn(1);
    const two = await s.send({ ...own, session_id, message: 'Two.', model: 'f2', provider: 'fake' }); has(two, { queued: true }, 'queued'); await s.send({ ...own, session_id, message: 'Three.' });
    same((await s.ask('harness::status', { session_id, verbose: true })).queued.length, 2, 'waiting'); same(await users(s, session_id), 'One.', 'not there yet'); await sleep(200); same(f.turns.length, 1, 'one turn');
    await f.done(t); const t2 = await f.turn(2); has(t2, { model: 'f2' }, 'its own model'); same(t2.message.content[0].text, 'Two.', 'in its order'); has((await until('the end', () => s.over[0])).output, { terminal: false }, 'goes on');
    await f.done(t2); const t3 = await f.turn(3); same(t3.message.content[0].text, 'Three.', 'one each'); await f.done(t3); await s.end(session_id); has((await until('all', () => s.over[2])).output, { terminal: true }, 'over'); return users(s, session_id);
  },
  async steer(begin) {
    const s = await begin([]), f = await fake(s, { capabilities: { stop: true, steer: true } }), one = await s.send({ ...own, message: 'One.' }), { session_id, turn_id } = one, t = await f.turn(1);
    has(await s.send({ session_id, model: undefined, message: 'Two.' }), { merged: true, turn_id }, 'merged'); has(f.asked('steer')[0], { session_id, turn_id, harness: 'fake' }, 'steer'); assert(f.asked('steer')[0].user_entry_id, 'its entry'); same(await users(s, session_id), 'One.,Two.', 'written');
    f.on.steer = () => ({ accepted: false, reason: 'busy' }); has(await s.send({ session_id, model: undefined, message: 'Three.' }), { queued: true }, 'not taken');
    f.on.steer = undefined; has(await s.send({ session_id, model: undefined, message: 'Four.' }), { queued: true }, 'behind what waits'); same(f.asked('steer').length, 2, 'asked');
    await f.done(t); await f.done(await f.turn(2)); await f.done(await f.turn(3)); await s.end(session_id); return users(s, session_id);
  },
  async stop(begin) {
    const s = await begin([]), f = await fake(s), { session_id, turn_id } = await s.send({ ...own, message: 'One.' }), t = await f.turn(1); await s.send({ ...own, session_id, message: 'Two.' });
    has(await s.get('harness::stop', { session_id }), { stopping: true }, 'stop'); await until('cancel', () => f.asked('cancel').length); has(f.asked('cancel')[0], { session_id, turn_id }, 'cancel'); has(await s.ask('harness::status', { session_id }), { status: 'running' }, 'until it ends');
    await f.done(t, { status: 'cancelled' }); await f.done(await f.turn(2)); await s.end(session_id); has((await until('the end', () => s.over[0])).output, { status: 'cancelled' }, 'event');
    same((await s.custom(session_id, 'notice')).map((c) => c.data), [{ message: 'stopped by user.', reason: 'stopped' }], 'notice'); return users(s, session_id);
  },
  // A worker that does not say that it stopped does not hold the conversation.
  async deaf(begin) {
    const s = await begin([]), f = await fake(s), { session_id } = await s.send({ ...own, message: 'One.' }), t = await f.turn(1), at = Date.now();
    await s.get('harness::stop', { session_id }); has(await s.end(session_id), { status: 'cancelled' }, 'end'); const took = Date.now() - at; assert(took > 13000 && took < 25000, `after ${took} ms`);
    has(await f.done(t), { ok: false, stale: true }, 'too late'); return 'ended';
  },
  async gone(begin) {
    const s = await begin([]), f = await fake(s), { session_id } = await s.send({ ...own, message: 'One.' }); await f.turn(1); const at = Date.now(); f.c.close();
    const end = await until('the end', async () => { const x = await s.ask('harness::status', { session_id }); return x.status !== 'running' && x; }, 50000); has(end, { status: 'failed' }, 'end'); assert(Date.now() - at > 25000, 'too soon');
    const [e] = await s.custom(session_id, 'error'); assert(JSON.stringify(e).includes('Fake stopped: the fake worker is not running.'), JSON.stringify(e)); return 'failed';
  },
  async refused(begin) {
    const s = await begin([text('hi')]), f = await fake(s); const no = (d) => s.no('harness::send', { message: 'x', ...d });
    has(await no({ harness: 'nobody' }), { code: 'unsupported_harness', harness: 'nobody' }, 'nobody');
    const c = await connect('mute', s.url); await c.register({ name: 'mute' }); await c.fn('mute::harness::describe', async () => ({ id: 'mute', name: 'Mute', state: 'ready', capabilities: {} })); await there(s, 'mute::harness::describe');
    has(await no({ harness: 'mute' }), { code: 'harness_unavailable', harness: 'mute' }, 'mute');
    const mine = await s.send({ message: 'x' }); await s.end(mine.session_id); has(await no({ harness: 'fake', session_id: mine.session_id }), { code: 'harness_mismatch', harness: 'iii', requested: 'fake' }, 'mismatch');
    const { session_id } = await s.send({ ...own, message: 'One.' }); has(await no({ session_id, harness: 'iii', model: 'm' }), { code: 'harness_mismatch', harness: 'fake', requested: 'iii' }, 'the other way');
    has(await no({ session_id, message: '/compact' }), { code: 'unsupported_by_harness', what: 'compact' }, 'compact');
    await f.done(await f.turn(1), { status: 'failed', failure: { code: 'x', retryable: true } }); await s.end(session_id); has(await s.no('harness::retry', { session_id }), { code: 'unsupported_by_harness', what: 'retry' }, 'retry');
    has(await s.no('harness::turn::report', { session_id: mine.session_id, turn_id: mine.turn_id, kind: 'completed' }), { code: 'not_foreign_session' }, 'report for iii'); return 'each in its words';
  },
  async fails(begin) {
    const s = await begin([]), f = await fake(s, { capabilities: { stop: true, retry: true } }); f.on.turn = () => { throw new Error('no room'); };
    const a = await s.send({ ...own, message: 'One.' }); has(await s.end(a.session_id), { status: 'failed' }, 'not taken'); same((await s.custom(a.session_id, 'error')).length, 1, 'the entry');
    f.on.turn = undefined; const r = await s.get('harness::retry', { session_id: a.session_id }), t = await f.turn(1); same(t.turn_id, r.turn_id, 'retried'); same([t.message.content[0].text, t.retry ?? null], ['One.', null], 'with the words that it never got');
    await f.done(t, { status: 'failed', reason: 'limit', result_error: 'The limit.', failure: { code: 'llm.usage_limit', retryable: false, details: { usage_limit: true, window: 'week' } } });
    const end = await s.end(a.session_id); has(end.failure, { code: 'llm.usage_limit', retryable: false, details: { usage_limit: true, window: 'week' } }, 'failure');
    await s.get('harness::retry', { session_id: a.session_id }); const t2 = await f.turn(2); same([t2.retry, t2.message ?? null], [true, null], 'it has the words already');
    await f.done(t2); await s.end(a.session_id); same((await s.no('harness::retry', { session_id: a.session_id })).code, 'nothing_to_retry', 'a good turn'); return users(s, a.session_id);
  },
  // What the agent never heard goes first when the conversation goes on.
  async undelivered(begin) {
    const s = await begin([]), f = await fake(s, { capabilities: { stop: true, retry: true } }), { session_id } = await s.send({ ...own, message: 'One.' }), t = await f.turn(1); await s.send({ ...own, session_id, message: 'Two.' });
    await f.done(t, { status: 'failed', undelivered: true, failure: { code: 'harness.accounts_unavailable', retryable: true } }); await until('the end', () => s.over[0]); has(s.over[0].output, { status: 'failed' }, 'held'); await sleep(300); same(f.turns.length, 1, 'the queue waits');
    has(await s.send({ ...own, session_id, message: 'Three.' }), { queued: true }, 'behind it'); const t2 = await f.turn(2); same(t2.message.content[0].text, 'One.', 'first');
    await f.done(t2); await f.done(await f.turn(3)); await f.done(await f.turn(4)); await s.end(session_id); same(f.turns.map((t) => t.message.content[0].text).join(), 'One.,One.,Two.,Three.', 'the order'); return users(s, session_id);
  },
  async list(begin) {
    const s = await begin([]), f = await fake(s, { mark: 'claude-code', icon_svg: 'nonsense', account_family: 'codex', capabilities: { stop: true, model: true, odd: true } }), soon = await fake(s, { state: 'strange', name: 'Later' }, 'later');
    const all = await until('both', async () => { const l = await s.get('harness::harnesses::list', {}); return l.harnesses.length === 3 && l; }); same([all.default, all.harnesses.map((h) => [h.id, h.state])], ['iii', [['iii', 'ready'], ['fake', 'ready'], ['later', 'soon']]], 'the list');
    has(all.harnesses[1], { name: 'Fake', worker: 'fake', mark: 'claude-code', icon_svg: undefined, account_family: 'codex' }, 'the row'); has(all.harnesses[1].capabilities, { stop: true, model: true }, 'can'); has(all.harnesses[0].capabilities, { retry: true, accounts: true, steer: true, switch_from: false }, 'iii');
    const m = await s.get('harness::harnesses::models', { harness: 'fake' }); same([m.harness, m.providers.map((p) => p.id), m.models.map((x) => x.id)], ['fake', ['fake'], ['f1']], 'models');
    same(await s.get('harness::harnesses::commands', { harness: 'fake' }), { harness: 'fake', commands: [{ name: 'review', description: 'Review', input_hint: 'path' }] }, 'commands'); same((await s.get('harness::harnesses::commands', {})).commands, [], 'of iii'); same((await s.no('harness::harnesses::models', { harness: 'x' })).code, 'unknown_harness', 'unknown');
    f.c.close(); soon.c.close(); await until('gone', async () => (await s.get('harness::harnesses::list', {})).harnesses.length === 1); return 'both';
  },
  async account(begin) {
    const s = await begin([]), w = await tmux(s), f = await fake(s, { capabilities: { stop: true, accounts: true } }); await there(s, 'tmux::accounts::list');
    const a = await s.send({ ...own, message: 'One.', session: { metadata: { claude_account: 'personal' } } }), t = await f.turn(1); same(t.account, { id: 'personal', source: 'session' }, 'account'); same((await s.ask('harness::status', { session_id: a.session_id, verbose: true })).account, { id: 'personal', source: 'session' }, 'status'); await f.done(t);
    const b = await s.send({ ...own, message: 'One.', session: { metadata: { claude_account: 'sold' } } }); has((await s.end(b.session_id)).failure, { code: 'harness.unknown_account' }, 'gone'); same(f.turns.length, 1, 'the worker never heard of it');
    w.deaf = true; const c = await s.send({ ...own, message: 'One.' }); has((await s.end(c.session_id)).failure, { code: 'harness.accounts_unavailable', retryable: true }, 'deaf'); return 'personal';
  },
  // The record is enough to go on: another process of the harness takes the report.
  async swap(begin) {
    const s = await begin([]), f = await fake(s), { session_id } = await s.send({ ...own, message: 'One.' }), t = await f.turn(1); await s.send({ ...own, session_id, message: 'Two.' }); s.old.kill('SIGKILL'); await sleep(300); s.harness(2);
    await until('the new one', async () => (await f.done(t))?.ok); const t2 = await f.turn(2); same(t2.message.content[0].text, 'Two.', 'goes on'); await f.done(t2); has(await s.end(session_id), { status: 'completed' }, 'end'); return 'went on';
  },
  async move(begin) {
    const s = await begin([]), can = { capabilities: { stop: true, switch_from: true, switch_to: true } }, f = await fake(s, can), g = await fake(s, can, 'other'), h = await fake(s, {}, 'fixed');
    const { session_id } = await s.send({ ...own, message: 'One.' }), t = await f.turn(1), no = async (to) => (await s.no('harness::switch', { session_id, harness: to }));
    has(await no('other'), { reason: 'turn_running' }, 'running'); await f.say(t, 'Hi.'); await f.done(t); await s.end(session_id);
    has(await no('fake'), { reason: 'same_harness' }, 'same'); has(await no('fixed'), { code: 'target_cannot_switch' }, 'fixed'); has(await no('nobody'), { code: 'target_unavailable' }, 'nobody'); f.on.release = () => ({ status: 'busy', reason: 'turn' }); has(await no('other'), { reason: 'agent_busy' }, 'busy'); f.on.release = undefined;
    same(await s.get('harness::switch', { session_id, harness: 'other' }), { session_id, from: 'fake', to: 'other' }, 'moved'); same((await s.custom(session_id, 'harness_switch')).map((c) => [c.data.from, c.data.to]), [['fake', 'other']], 'entry');
    await s.send({ session_id, model: undefined, message: 'Two.' }); const t2 = await g.turn(1); const r = await s.get('harness::handoff::render', { session_id, before_entry_id: t2.user_entry_id }); assert(r.text.includes('One.') && r.text.includes('Hi.') && !r.text.includes('Two.'), r.text); same(r.omitted ?? null, null, 'all of it'); h.c.close(); return r.text.replaceAll('\n', ' ').slice(0, 200);
  },
  async named(begin) {
    const s = await begin([]), f = await fake(s), { session_id } = await s.send({ ...own, message: 'One.' }); await f.turn(1); const name = (d) => s.get('harness::agent-named', { session_id, ...d });
    same(await name({ title: 'Fix the build', description: 'It fixes it.' }), { title: true, description: true }, 'named'); has((await s.get('session::get', { session_id })).meta, { title: 'Fix the build', description: 'It fixes it.' }, 'kept');
    same((await name({ title: 'Fix all' })).title, true, 'its own name changes'); await s.get('session::patch-meta', { session_id, title: 'Mine' }); same((await name({ title: 'Theirs' })).title, false, 'a person named it'); return 'Mine';
  },
}, 47610);
