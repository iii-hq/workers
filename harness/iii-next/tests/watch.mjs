// Observers and sub-agents when the harness that began them is gone.
//   node tests/watch.mjs <engine> <bin dir of the workers> [test ..]
import { run, assert, until, text, calls, sleep } from './stack.mjs';

const allowed = (...allow) => ({ functions: { allow, expose: 'native' } });
const kill = async (s) => { s.old.kill('SIGKILL'); await sleep(200); s.harness(2); await until('the next harness', () => s.ask('harness::status', { session_id: 'none' })); };
const heard = async (s, id) => (await s.rows(id)).filter((m) => m.role === 'user').map((m) => m.content[0].text).filter((t) => t.startsWith('[notification]'));
const parked = (s, session_id) => until('the wait', async () => { const x = await s.ask('harness::status', { session_id }); return x?.status === 'completed' && x.observing && x; });
const over = (s, session_id) => until('the last end', async () => s.over.find((o) => (o.output ?? o).session_id === session_id && (o.output ?? o).terminal), 20000);

run({
  /// A value that changes after another process took over still wakes the conversation, once.
  async value(begin) {
    const s = await begin([calls(['c1', 'harness::observe', { function_id: 'state::on-changed', filters: { 'input.key': { $eq: 'k' } } }]), text('waiting'), text('woken')]);
    const { session_id } = await s.send({ message: 'Wait for k.', options: allowed('harness::observe', 'state::on-changed') });
    await parked(s, session_id); await kill(s);
    await s.ask('state::set', { scope: 'test', key: 'k', value: 42 });
    await over(s, session_id);
    const all = await heard(s, session_id);
    assert(all.length === 1 && all[0].includes('42'), JSON.stringify(all));
    return all[0].slice(0, 60);
  },
  /// A timer that rings while nobody is there rings when the next one comes.
  async timer(begin) {
    const s = await begin([calls(['c1', 'harness::observe', { function_id: 'harness::on-timer', args: { in_ms: 600 } }]), text('waiting'), text('woken')]);
    const { session_id } = await s.send({ message: 'Wait.', options: allowed('harness::observe') });
    await parked(s, session_id); s.old.kill('SIGKILL'); await sleep(900); s.harness(2);
    await over(s, session_id);
    const all = await heard(s, session_id);
    assert(all.length === 1 && all[0].includes('scheduled_at'), JSON.stringify(all));
    return 'rang once';
  },
  /// The child works on in the next process, and its parent hears the end.
  async child(begin) {
    const reply = async (d) => { const last = d.messages.at(-1).content[0].text ?? ''; if (last.startsWith('[notification]')) return text('thanks'); if (last === 'Dig.') { await sleep(1200); return text('found it'); } return d.messages.some((m) => m.role === 'function_result') ? text('waiting') : calls(['c1', 'harness::spawn', { task: 'Dig.', display: { name: 'Digger' } }]); };
    const s = await begin(Array(9).fill(reply));
    const { session_id } = await s.send({ message: 'Send a digger.', options: allowed('harness::spawn') });
    await parked(s, session_id); await kill(s);
    await over(s, session_id);
    const all = await heard(s, session_id);
    assert(all.length === 1 && all[0].includes('child Digger finished') && all[0].includes('found it'), JSON.stringify(all));
    const tree = await s.ask('harness::session-tree', { root_session_id: session_id });
    assert(tree.complete && tree.sessions.length === 2 && tree.sessions[1].depth === 1, JSON.stringify(tree));
    return 'the parent heard it once';
  },
  /// A call target gets each event, and a value of its own around it.
  async target(begin) {
    const s = await begin([calls(['c1', 'harness::observe', { function_id: 'state::on-changed', filters: { 'input.key': { $eq: 'k' } }, target: { function_id: 'test::got', payload: { why: 'k' }, event_into: '/a/event' } }]), text('done')]), got = [];
    await s.t.fn('test::got', async (d) => { got.push(d); return {}; });
    const { session_id } = await s.send({ message: 'Watch k.', options: allowed('harness::observe', 'state::on-changed', 'test::got') });
    await over(s, session_id);
    await s.ask('state::set', { scope: 'test', key: 'k', value: 1 }); await s.ask('state::set', { scope: 'test', key: 'k', value: 2 });
    await until('both events', () => got.length === 2);
    assert(got.every((g) => g.why === 'k' && g.a.event.key === 'k') && got.map((g) => g.a.event.new_value).sort().join() === '1,2', JSON.stringify(got));
    const list = await s.ask('harness::observers::list', { session_id });
    assert(list.observers.length === 1 && (await s.ask('harness::unobserve', { session_id, id: list.observers[0].observer_id })).removed, JSON.stringify(list));
    return 'two events, then none';
  },
}, 47100);
