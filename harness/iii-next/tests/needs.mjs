// Cards of other harnesses, and the list of what waits on a person.
//   node tests/needs.mjs <engine> <bin dir of the workers> [test ..]
import { run, assert, until, text, calls, sleep, connect, there } from './stack.mjs';

const option = (label) => ({ label });
const permission = (level = 'normal', marks = []) => ({ v: 2, kind: 'shell', plain: 'Run ls', choices: [{ id: 'allow_once', label: 'Allow once' }, { id: 'deny', label: 'Deny' }], risk: { level, marks } });
const asks = (more = {}) => ({ questions: [{ header: 'Permission', question: 'Run ls?', options: [option('Allow once'), option('Deny')], free_text: false }], ...more });
const needs = (s, d = {}) => s.ask('harness::needs-you::list', d);
const list = async (s, session_id) => { const r = await s.t.call('harness::ask::list', { session_id }); assert(r.result, JSON.stringify(r.error)); return r.result.entries; };
const answer = (s, c, choice, more = {}) => s.t.call('harness::ask::answer', { session_id: c.session_id, question_id: c.question_id, answers: [{ header: 'Permission', choice }], by: { channel: 'chat', user: 'phone' }, ...more });
const observe = async (s, id, source, target) => { s.t.raw({ type: 'observe', id, source: { function_id: source, args: {} }, target: { function_id: target } }); await sleep(300); };

/// A conversation whose turn another harness runs, and the worker of that harness.
async function foreign(begin, takes = async () => ({ delivered: true })) {
  const s = await begin([]), got = [], told = [], turns = [];
  const w = await connect('w', s.url); await w.register({ name: 'provider-fake' });
  await w.fn('fake::harness::describe', async () => ({ id: 'fake', name: 'Fake', description: 'A stand-in', worker: 'provider-fake', state: 'ready', capabilities: { model: true, stop: true } }));
  await w.fn('fake::harness::answer', async (d) => { got.push(d); return takes(d, w); }); await w.fn('fake::harness::cancel', async () => ({ cancelling: true })); await w.fn('fake::harness::turn', async (d) => { turns.push(d); return { accepted: true }; });
  await there(s, 'fake::harness::describe', 'fake::harness::turn', 'fake::harness::answer'); await s.t.fn('test::told', async (d) => { told.push(d.input); return {}; });
  await observe(s, 'needs', 'harness::on-needs-you', 'test::told'); await observe(s, 'relay', 'harness::on-ask-relay', 'test::told');
  const { session_id, turn_id } = await s.send({ message: 'Go.', model: undefined, harness: 'fake' }); await until('the worker has the turn', () => turns.length);
  const open = (question_id, request, more = {}) => w.call('harness::ask::open', { session_id, turn_id, question_id, request, ...more });
  const relay = (question_id, state, more = {}) => w.call('harness::ask::relay', { session_id, question_id, state, ...more });
  return { s, w, got, told, session_id, turn_id, open, relay };
}

run({
  async answer(begin) {
    const { s, got, told, session_id, turn_id, open, relay } = await foreign(begin, async (d, w) => { await w.call('harness::ask::relay', { session_id: d.session_id, question_id: d.question_id, state: 'applying' }); return { delivered: true }; });
    const shown = await open('q1', asks({ permission: permission() })); assert(shown.result?.status === 'awaiting_answer', JSON.stringify(shown));
    assert((await open('q1', asks({ permission: permission() }))).result, 'the same open again is the same card');
    const taken = await open('q1', asks()); assert(taken.error?.message.includes('"ask.question_id_taken"'), JSON.stringify(taken));
    const [item] = (await needs(s, { session_id })).items;
    assert(item.kind === 'permission' && item.summary === 'Run ls' && item.risk === 'normal' && item.harness === 'fake' && item.id === `ny_q_${session_id.length}_${session_id}.q1`, JSON.stringify(item));
    const r = await s.t.call(item.quick.allow.function_id, { ...item.quick.allow.payload, by: { channel: 'notification' } });
    assert(r.result?.state === 'answered' && r.result.outcome === 'answered' && r.result.relay.state === 'applying', JSON.stringify(r));
    assert(got.length === 1 && got[0].turn_id === turn_id && got[0].answers[0].choice === 'Allow once' && got[0].by.channel === 'notification' && got[0].dismissed === false, JSON.stringify(got));
    assert(!(await needs(s)).items.length && (await s.ask('harness::status', { session_id })).queued.length === 0, 'it waits no more, and no message came of it');
    const closed = await open('q1', asks({ permission: permission() })); assert(closed.error?.message.includes('"ask.question_closed"'), JSON.stringify(closed));
    const other = await s.t.call('harness::ask::relay', { session_id, question_id: 'q1', state: 'applied' }); assert(other.error?.message.includes('"ask.relay_not_owner"'), JSON.stringify(other));
    const failed = await relay('q1', 'failed', { attach: 'fake attach 1' }); assert(failed.result?.relay.choice === 'Allow once' && failed.result.relay.attach === 'fake attach 1', JSON.stringify(failed));
    assert((await needs(s)).items[0].summary === "Fake didn't take your answer", 'the person hears that it did not arrive');
    assert((await relay('q1', 'failed', { attach: 'a\nb' })).error, 'one line only'); await relay('q1', 'applied');
    const end = await until('the list is empty', async () => { const n = await needs(s); return !n.items.length && n; });
    await until('all is told', () => told.filter((t) => t.op).length === 5 && told.filter((t) => t.relay).length === 3);
    assert(told.every((t) => !t.op || t.revision <= end.revision), JSON.stringify(told));
    return told.map((t) => t.op ?? t.relay.state).join(' ');
  },
  // A worker that does not take it, one that never answers again after a crash, a question without choices, and cards that are taken back.
  async others(begin) {
    let take = false; const { s, got, session_id, turn_id, open, w } = await foreign(begin, async () => { if (take === 'slow') await sleep(4000); return { delivered: !!take }; });
    await open('q1', asks({ permission: permission('normal', ['network']) })); assert((await needs(s)).items[0].risk === 'high' && !(await needs(s)).items[0].quick, 'a risk is no quick answer');
    const [c] = await list(s, session_id), lost = await answer(s, c, 'Deny'); assert(lost.result?.outcome === 'not_delivered', JSON.stringify(lost));
    take = true; await open('free', { questions: [{ header: 'Name', question: 'Which name?', options: [] }] });
    const free = await s.t.call('harness::ask::answer', { session_id, question_id: 'free', answers: [{ header: 'Name', other: 'Ada' }], by: { channel: 'chat' } }); assert(free.result?.answer_text === 'Name: Ada', JSON.stringify(free));
    await open('left', { questions: [{ header: 'Name', question: 'Which name?' }] });
    const left = await s.t.call('harness::ask::answer', { session_id, question_id: 'left', dismissed: true, by: { channel: 'chat' } }); assert(left.result?.state === 'dismissed' && got.at(-1).dismissed && !got.at(-1).answers.length, JSON.stringify([left, got.at(-1)]));
    await open('back', asks({ trust: { v: 2, display: '~/x' } })); assert((await needs(s)).items[0].summary === 'Trust ~/x', 'a folder to trust');
    const back = await w.call('harness::ask::withdraw', { session_id, question_id: 'back', reason: 'answered_in_terminal', detail: 'allowed' }); assert(back.result?.withdraw.detail === 'allowed', JSON.stringify(back));
    assert((await open('two', asks({ trust: {}, terminal: {} }))).error && (await open('big', asks({ trust: { x: 'x'.repeat(17000) } }))).error && (await open('turn', asks(), { turn_id: 'no' })).error, 'what is no card');
    const agent = await w.call('harness::ask::open', { session_id, turn_id, question_id: 'agent', request: asks() }, { baggage: 'iii.session.id=' + session_id }); assert(agent.error, 'an agent opens none');
    take = 'slow'; await open('crash', asks()); const n = got.length; answer(s, { session_id, question_id: 'crash' }, 'Deny').catch(() => 0); await until('it is on its way', () => got.length > n);
    s.old.kill('SIGKILL'); await sleep(200); s.harness(2); take = true;
    const after = await until('it arrives', async () => ((await s.ask('harness::ask::list', { session_id }))?.entries ?? []).find((a) => a.question_id === 'crash' && a.state === 'answered'), 50000);
    assert(after.outcome === 'answered' && got.length === n + 2, JSON.stringify([after, got.length - n]));
    // The turn ends for the worker, so its card is taken back.
    await open('last', asks()); await s.ask('harness::stop', { session_id });
    const last = await until('the card is taken back', async () => (await list(s, session_id)).find((a) => a.question_id === 'last' && a.state === 'withdrawn'), 25000); assert(last.withdraw.reason === 'turn_stopped' && !(await needs(s)).items.length, JSON.stringify(last));
    return 'arrived after a crash, taken back at the end';
  },
  // What the approval gate holds is in the list as long as it holds it, and no longer than the gate is there.
  async gate(begin) {
    const held = (id) => calls([id, 'agent_call', { function: 'test::a', payload: {} }]);
    const s = await begin([held('c1'), text('one'), calls(['q', 'agent_call', { function: 'harness::ask', payload: { questions: [{ header: 'Colour', question: 'Which colour? For the door.', options: [option('Red'), option('Blue')] }] } }]), held('c2')]), ran = [];
    await s.t.fn('test::a', async () => { ran.push(1); return text('a ran'); }); const gate = await s.gate();
    const functions = { allow: ['test::*', 'harness::ask'] }, one = await s.send({ message: 'Go.', options: { functions } });
    const first = await until('the call is held', async () => { const n = await needs(s); return n.items.length === 1 && n; }), [item] = first.items;
    assert(item.kind === 'approval' && item.summary === 'Call test::a' && item.risk === 'high' && !item.quick && item.ref.function_call_id === 'c1', JSON.stringify(item));
    const yes = await s.t.call('approval::resolve', { session_id: one.session_id, function_call_id: 'c1', decision: 'allow', namespace: 'default' }); assert(yes.result?.resolved, JSON.stringify(yes));
    await s.end(one.session_id); assert(ran.length === 1, 'it ran'); await until('nothing waits', async () => !(await needs(s)).items.length);
    const two = await s.send({ message: 'Go.', options: { functions } }); await s.end(two.session_id); await s.send({ message: 'Go.', options: { functions } });
    const both = await until('a question and a call wait', async () => { const n = await needs(s); return n.items.length === 2 && n; });
    const q = (await needs(s, { root_session_id: two.session_id })).items; assert(q.length === 1 && q[0].kind === 'question' && q[0].summary === 'Which colour?', JSON.stringify(q));
    gate.kill('SIGKILL'); s.old.kill('SIGKILL'); await sleep(200); s.harness(2);
    const after = await until('the next harness', async () => { const n = await needs(s); return n?.items.length === 1 && n; }); assert(after.items[0].kind === 'question' && after.revision > both.revision, JSON.stringify(after));
    return both.items.map((i) => i.summary).join(', ');
  },
}, 49650);
