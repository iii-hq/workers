// A harness that is no real one: it does what a scenario says.
import { until, there, connect } from './stack.mjs';

/// What a send to it says.
export const own = { model: undefined, harness: 'fake' };
/// A worker that runs the harness `fake`. `turns` is what it was asked to run, and `on` how it answers.
export async function fake(s, more = {}, id = 'fake') {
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
