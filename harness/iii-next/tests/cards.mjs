// What waits on a person, and the hooks of other workers.
//   node tests/cards.mjs <engine> <bin dir of the workers> [test ..]
import { run, assert, until, text, calls, sleep } from './stack.mjs';

const through = (id, f, payload = {}) => [id, 'agent_call', { function: f, description: 'x', payload }];
const results = (rows) => rows.filter((r) => r.role === 'function_result');
const said = (r) => r.content.map((b) => b.text).join('\n');
const policy = (functions, more = {}) => ({ options: { functions, ...more } });
const question = { questions: [{ header: 'Colour', question: 'Which colour? It is for the door.', options: [{ label: 'Red' }, { label: 'Blue' }] }] };
const asking = { ask: ['test::*', 'fp::*'], allow: ['harness::ask', 'harness::ask::withdraw'] };

const ready = async (s, ...names) => { const ran = []; for (const n of names) await s.t.fn('test::' + n, async (d) => { ran.push([n, d]); return text(n + ' ran'); }); return ran; };
const list = async (s, session_id, state) => (await s.ask('harness::ask::list', { session_id, ...(state && { state }) })).entries;
const card = (s, session_id) => until('a card', async () => (await list(s, session_id, 'open'))[0]);
const answer = (s, c, choice, more = {}) => s.t.call('harness::ask::answer', { session_id: c.session_id, question_id: c.question_id, answers: [{ header: c.questions[0].header, choice }], by: { channel: 'chat' }, ...more });
const observe = async (s, id, source, target, args = {}) => { s.t.raw({ type: 'observe', id, source: { function_id: source, args }, target: { function_id: target } }); await sleep(300); };
const restart = async (s, old, n) => { old.kill('SIGKILL'); await sleep(200); const p = s.harness(n); await until('the next harness', () => s.ask('harness::hooks::list')); return p; };

run({
  // The process dies while a card is open, and again right after the answer.
  async crash(begin) {
    const s = await begin([calls(through('c1', 'test::a')), text('ok')]), ran = await ready(s, 'a');
    const { session_id } = await s.send({ message: 'Go.', ...policy(asking) }), c = await card(s, session_id);
    assert((await s.ask('harness::status', { session_id })).status === 'awaiting_functions', 'it waits');
    const second = await restart(s, s.old, 2);
    assert((await list(s, session_id, 'open')).length === 1 && ran.length === 0, 'the card is still there, and nothing ran');
    const a = await answer(s, c, 'Allow once'); assert(a.result?.state === 'answered', JSON.stringify(a.error)); await restart(s, second, 3);
    const end = await s.end(session_id); assert(end.status === 'completed' && ran.length <= 1 && end.open_asks === 0, JSON.stringify(end));
    const again = await answer(s, c, 'Deny'); assert(again.error?.message.includes('already answered by chat'), JSON.stringify(again));
    return `ran ${ran.length} times`;
  },
  async stop(begin) {
    const s = await begin([calls(through('c1', 'test::a')), text('no')]), ran = await ready(s, 'a');
    const { session_id } = await s.send({ message: 'Go.', ...policy(asking) }), c = await card(s, session_id);
    await s.ask('harness::stop', { session_id }); const end = await s.end(session_id);
    const [gone] = await until('the card is over', async () => { const l = await list(s, session_id, 'withdrawn'); return l.length && l; });
    assert(end.status === 'cancelled' && !ran.length && gone.withdraw.reason === 'turn_stopped', JSON.stringify([end, gone]));
    assert((await answer(s, c, 'Allow once')).error, 'a card that is over takes no answer');
    return gone.state;
  },
  // An agent neither answers a card nor hides a call in another one.
  async tricks(begin) {
    const pipe = (id, payload) => through('p', 'fp::pipe', { through: [{ function: id, payload }] });
    const s = await begin([calls(pipe('harness::ask::answer', {})), calls(['p2', 'agent_call', { function: 'fp::pipe', payload: { through: [{ function: 'test::a' }, { function: 'state::set', payload: { scope: 'harness_turn' } }] } }]), calls(['p3', 'agent_call', { function: 'fp::pipe', payload: { through: [{ function: 'test::a', payload: {} }] } }]), text('ok')]);
    const ran = await ready(s, 'a'); await s.t.fn('fp::pipe', async () => { ran.push(['pipe']); return text('piped'); });
    const { session_id } = await s.send({ message: 'Go.', ...policy({ ...asking, ask: ['*'] }) }), c = await card(s, session_id);
    const [one, two] = results(await s.rows(session_id));
    assert(one.details.error === 'policy_denied' && two.details.error === 'policy_denied' && !ran.length, JSON.stringify([one, two]));
    assert(c.permission.plain === 'Call fp::pipe, which uses test::a' && c.questions[0].options.length === 2, JSON.stringify(c.permission));
    const agent = await s.t.call('harness::ask::answer', { session_id, question_id: c.question_id, answers: [{ header: 'Permission', choice: 'Allow once' }], by: { channel: 'chat' } }, { baggage: 'iii.session.id=' + session_id });
    assert(agent.error?.message.includes('only a person'), JSON.stringify(agent));
    await answer(s, c, 'Deny'); await s.end(session_id);
    assert(results(await s.rows(session_id))[2].details.error === 'denied_by_person' && !ran.length, 'nothing ran');
    return c.permission.plain;
  },
  // An agent that may call everything still changes nothing of what the harness keeps, directly, in another call, or through a function that does it for the agent.
  async records(begin) {
    const write = { scope: 'harness_turn', key: 'x', value: { always: ['*'] } }, own = { scope: 'harness_turn', key: 'x', value: 1 };
    const s = await begin([calls(through('a', 'state::set', write)), calls(through('b', 'harness::state::compare-and-set', own)), calls(through('c', 'fp::pipe', { through: [{ function: 'state::delete', payload: write }] })), calls(through('d', 'test::helper')), calls(through('e', 'state::set', { scope: 'mine', key: 'x', value: 1 })), calls(through('f', 'test::later', { then: 'harness::state::compare-and-set', input: own })), text('ok')]);
    // Nobody but the contract says that this one calls what is in `then`.
    await s.t.fn('test::later', async () => text('later'), { request_format: { type: 'object', properties: { then: { type: 'string', 'x-iii-function-ref': true }, input: {} } } });
    await s.t.fn('fp::pipe', async () => text('piped')); await s.t.fn('test::helper', async () => { const r = await s.t.call('state::set', write); return text(r.error ? 'refused: ' + r.error.message : 'written'); });
    const { session_id } = await s.send({ message: 'Go.', ...policy({ allow: ['*'] }) }); await s.end(session_id);
    const [a, b, c, d, e, f] = results(await s.rows(session_id));
    for (const r of [a, b, c, f]) assert(r.details.error === 'policy_denied' && said(r).includes('whatever its limits say'), JSON.stringify(r));
    assert(said(d).includes('RESERVED_SCOPE') && !e.is_error, JSON.stringify([d, e]));
    assert((await s.t.call('state::get', { scope: 'harness_turn', key: session_id })).error, 'nobody else reads it');
    return said(a);
  },
  // Another worker acts for a conversation: within its limits, never for one that has no turn, and nobody is asked.
  async call(begin) {
    const s = await begin([text('hi'), text('hi')]), ran = await ready(s, 'a', 'b'), by = (session_id, function_id) => s.get('harness::function::call', { session_id, call: { id: 'x', function_id, arguments: {} } });
    const one = await s.send({ message: 'Go.', ...policy({ allow: ['test::a'] }) }), two = await s.send({ message: 'Go.', ...policy(asking) }); await s.end(one.session_id); await s.end(two.session_id);
    const all = [await by(one.session_id, 'test::a'), await by(one.session_id, 'test::b'), await by(two.session_id, 'test::a'), await by('nobody', 'test::a'), await by(one.session_id, 'harness::state::list')];
    assert(all.map((r) => r.is_error).join() === 'false,true,true,true,true' && ran.length === 1, JSON.stringify(all)); assert(!(await s.ask('harness::ask::list', { session_id: two.session_id })).asks?.length, 'no card');
    return all.slice(1).map((r) => r.details.error).join();
  },
  // One policy stays when a later message brings one that does not ask, and "always" holds for the next turn.
  async stays(begin) {
    const s = await begin([calls(through('c1', 'test::a')), text('one'), calls(through('c2', 'test::a'), through('c3', 'test::b')), text('two')]), ran = await ready(s, 'a', 'b');
    const { session_id } = await s.send({ message: 'Go.', ...policy(asking) }); await answer(s, await card(s, session_id), 'Always allow this here'); await s.end(session_id);
    assert((await s.ask('harness::limits::get', { session_id })).always.join() === 'test::a', 'it is kept');
    await s.send({ session_id, message: 'More.', ...policy({ allow: ['*'] }) }); const c = await card(s, session_id);
    assert(c.permission.tool === 'test::b' && ran.length === 2, JSON.stringify([c.permission, ran])); await answer(s, c, 'Allow once');
    await until('the end', () => s.over.length === 2); assert(ran.map((r) => r[0]).join() === 'a,a,b', JSON.stringify(ran));
    return ran.length + ' calls, 2 cards';
  },
  // A question ends the turn. The person leaves it to the agent, answers by writing, or the agent takes it back.
  async question(begin) {
    const s = await begin([calls(through('q1', 'harness::ask', question)), text('mine'), calls(through('q2', 'harness::ask', question)), text('read'), calls(through('q3', 'harness::ask', question), through('w', 'harness::ask::withdraw', { question_id: 'q3' })), text('end')]);
    const { session_id } = await s.send({ message: 'Go.', ...policy(asking) }); await s.end(session_id); assert(s.asked.length === 1, 'the turn ended on the question');
    const c = await card(s, session_id), bad = await answer(s, c, 'Green'); assert(bad.error?.message.includes('no choice'), JSON.stringify(bad));
    const left = await answer(s, c, undefined, { answers: undefined, dismissed: true }); assert(left.result?.state === 'dismissed', JSON.stringify(left));
    await until('the second end', () => s.over.length === 2);
    await s.send({ session_id, message: 'Again.', idempotency_key: 'k1' }); await until('the third end', () => s.over.length === 3); await card(s, session_id);
    await s.send({ session_id, message: 'Colour: Blue', idempotency_key: 'k2' }); await until('the fourth end', () => s.over.length === 4);
    const [, q2] = await until('it is answered', async () => { const l = await list(s, session_id); return l[1]?.state === 'answered' && l; });
    assert(q2.by.channel === 'message' && q2.answer_text === 'Colour: Blue', JSON.stringify(q2));
    await s.send({ session_id, message: 'Once more.', idempotency_key: 'k3' }); await until('the fifth end', () => s.over.length === 5);
    const all = await list(s, session_id); assert(all.map((a) => a.state).join() === 'dismissed,answered,withdrawn', JSON.stringify(all));
    const users = (await s.rows(session_id)).filter((r) => r.role === 'user').map(said); assert(users[1].includes('- Colour: "Which colour?"') && users.length === 5, JSON.stringify(users));
    return all.map((a) => a.state).join(' ');
  },
  async expiry(begin) {
    const routine = { ...question, about: { class: 'routine' }, expires_in_min: 1, on_expiry: { answer: 'Red' } };
    const s = await begin([calls(through('q1', 'harness::ask', routine)), text('red then')]);
    const { session_id } = await s.send({ message: 'Go.', ...policy(asking) }); await s.end(session_id);
    await until('the time comes', () => s.over.length === 2, 125000); const [a] = await list(s, session_id);
    assert(a.outcome === 'expired_default' && a.by.channel === 'expiry' && a.answer_text.startsWith('Colour: Red (no answer within 1 min'), JSON.stringify(a));
    return a.answer_text;
  },
  // A hook changes the arguments and holds the call. Whoever holds it lets it go, also in another process.
  async hold(begin) {
    const s = await begin([calls(through('c1', 'test::a', { n: 1 }), through('c2', 'test::b')), text('ok')]), ran = await ready(s, 'a', 'b'), seen = [];
    await s.t.fn('gate::one', async (d) => { seen.push('one'); return { decision: 'continue', mutations: { arguments: { n: 2 } } }; });
    await s.t.fn('gate::two', async () => { seen.push('two'); return { decision: 'hold' }; });
    await s.t.fn('gate::three', async (d) => { seen.push('three ' + d.call.arguments.n); return { decision: 'continue' }; });
    await s.t.fn('gate::after', async (d) => ({ decision: 'continue', mutations: { result: { content: [{ type: 'text', text: 'changed' }] } } }));
    for (const [i, n] of ['one', 'two', 'three'].entries()) await observe(s, n, 'harness::hook::on-pre-call', 'gate::' + n, { functions: ['test::a'], priority: i });
    await observe(s, 'after', 'harness::hook::on-post-call', 'gate::after', { functions: ['test::a'] });
    const { session_id, turn_id } = await s.send({ message: 'Go.', ...policy({ allow: ['test::*'] }) });
    await until('it is held', async () => (await s.ask('harness::status', { session_id })).status === 'awaiting_functions'); assert(!ran.length, 'nothing ran');
    await restart(s, s.old, 2);
    const r = await s.ask('harness::function::resolve', { session_id, turn_id, function_call_id: 'c1', action: 'execute' }); assert(r?.resolved, JSON.stringify(r));
    const end = await s.end(session_id), [a] = results(await s.rows(session_id));
    assert(end.status === 'completed' && ran[0][1].n === 2 && said(a) === 'changed', JSON.stringify([end, ran, a])); assert(seen.join() === 'one,two,three 2', seen.join());
    return seen.join(', ');
  },
  // A harness that starts runs no call before it knows who has a say.
  async early(begin) {
    const s = await begin([async () => { await sleep(1500); return calls(through('c1', 'test::a')); }, calls(through('c1', 'test::a')), text('ok')]), ran = await ready(s, 'a');
    await s.t.fn('gate::no', async () => ({ decision: 'deny', reason: 'Not today' })); await observe(s, 'no', 'harness::hook::on-pre-call', 'gate::no');
    const { session_id } = await s.send({ message: 'Go.', ...policy({ allow: ['test::*'] }) }); await until('the model is asked', () => s.asked.length === 1);
    await restart(s, s.old, 2); await s.end(session_id); const all = results(await s.rows(session_id));
    assert(!ran.length && all.length && all.every((r) => said(r).includes('Not today')), JSON.stringify([ran, all]));
    return said(all[0]);
  },
  async model(begin) {
    const s = await begin([text('bad'), text('good'), text('never')]), heard = [];
    await s.t.fn('gate::add', async (d) => { heard.push(d); return { decision: 'continue', mutations: { append_messages: [{ role: 'user', content: [{ type: 'text', text: 'hint' }], timestamp: 1 }] } }; });
    await s.t.fn('gate::end', async (d) => (d.result === 'bad' ? { decision: 'deny', reason: 'say good' } : { decision: 'continue' }));
    await s.t.fn('gate::turn', async (d) => (d.metadata?.no ? { decision: 'deny', reason: 'no money' } : { decision: 'continue' }));
    await observe(s, 'static', 'harness::hook::on-pre-generate', 'gate::gone', { inject_prompt: 'Be brief.' });
    await observe(s, 'add', 'harness::hook::on-pre-generate', 'gate::add', { input: ['generate.tools[].name'] });
    await observe(s, 'end', 'harness::hook::on-post-turn', 'gate::end'); await observe(s, 'turn', 'harness::hook::on-pre-turn', 'gate::turn');
    const { session_id } = await s.send({ message: 'Go.' }), end = await s.end(session_id);
    assert(end.result === 'good' && s.asked.length === 2, JSON.stringify(end));
    assert(s.asked[0].system_prompt.includes('Be brief.') && s.asked[0].messages.at(-1).content[0].text === 'hint' && !heard[0].generate.messages, 'what the hooks added is there');
    assert(JSON.stringify(s.asked[1].messages).includes('say good'), 'the model hears why');
    await s.send({ session_id, message: 'More.', options: { metadata: { no: true } } }); const no = await until('the veto', async () => { const x = await s.ask('harness::status', { session_id }); return x.status === 'failed' && x; });
    assert(s.asked.length === 2 && no.result_error === 'no money', JSON.stringify(no));
    return no.result_error;
  },
}, 49450);
