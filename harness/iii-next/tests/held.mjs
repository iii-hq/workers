// What a conversation of another harness is held to, and what its agent is told beside the message. Written from the harness README:
//   HARNESS=<today's harness> node tests/held.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, until } from './stack.mjs';
import { fake, own } from './fake.mjs';

const limits = (more) => ({ functions: { allow: ['home::*'], ask: ['*'], deny: ['approval::*'], ...more } }), chats = { functions: { allow: ['*'] } };
const words = (t) => t.message.content[0].text;
const can = (more) => ({ capabilities: { model: true, stop: true, ...more } });
/// Its worker comes back with another word on whether it holds its agent to the limits.
const holds = async (s, f, limits) => {
  f.row.capabilities.limits = limits; await f.c.fn('fake::harness::describe', async () => f.row);
  await until('it says so', async () => { const h = (await s.get('harness::harnesses::list')).harnesses.find((h) => h.id === 'fake'); return h && h.capabilities.limits === limits && h.limits_detail === f.row.limits_detail; });
};
/// Ends the turn that runs, and waits for the next one.
const go_on = async (f, n) => { await f.done(f.turns[n - 1]); return f.turn(n + 1); };

run({
  async instructions(begin) {
    const s = await begin([]), f = await fake(s, can({ instructions: true })), plain = await fake(s, can({}), 'plain');
    const { session_id } = await s.send({ ...own, message: 'One.', options: { system_prompt: ' You are Home. ' } }); same((await f.turn(1)).instructions, 'You are Home.', 'first');
    await s.send({ session_id, model: undefined, message: 'Two.' }); same((await go_on(f, 1)).instructions, 'You are Home.', 'they stay');
    await s.send({ session_id, model: undefined, message: 'Three.', options: { system_prompt: 'Be brief.' } }); same((await go_on(f, 2)).instructions, 'Be brief.', 'others replace them'); await f.done(f.turns[2]);
    const long = { system_prompt: 'x'.repeat(32769) }; has(await s.no('harness::send', { harness: 'fake', message: 'Go.', options: long }), { code: 'instructions_too_long', harness: 'fake', max_bytes: 32768 }, 'too long');
    await s.send({ model: undefined, harness: 'plain', message: 'Go.', options: long }); assert(!('instructions' in (await plain.turn(1))), 'who takes none gets none'); return 'Be brief.';
  },
  // A policy that asks the person reaches only a harness that holds its agent to it, or a person who knows that it does not.
  async unheld(begin) {
    const s = await begin([]), f = await fake(s, can({ steer: true })); const no = async (options, d = {}) => s.no('harness::send', { harness: 'fake', message: 'Go.', options, ...d });
    const e = await no(limits()); has(e, { code: 'limits_not_held', harness: 'fake' }, 'refused'); assert(e.message.startsWith("Fake can't hold") && e.message.endsWith(' iii can.') && e.to_send_all_the_same, JSON.stringify(e));
    same((await no({ functions: { allow: ['*'], ask_each: ['shell::exec'] } })).code, 'limits_not_held', 'ask_each'); same((await s.get('session::list', {})).sessions.length, 0, 'nothing is written'); assert(!f.turns.length, 'it was asked');
    const plain = await s.send({ ...own, message: 'Go.', options: { functions: { allow: ['*'], deny: ['shell::*'] } } }); const p = await f.turn(1); assert(!('limited' in p) && !('person' in p), JSON.stringify(p)); await f.done(p); await s.end(plain.session_id);
    const { session_id } = await s.send({ ...own, message: 'Go.', idempotency_key: 'k1', options: limits({ unheld: true }) }); has(await f.turn(2), { limited: true, unheld: true, person: true }, 'the person knows');
    await until('it runs', async () => (await s.ask('harness::status', { session_id })).status === 'running'); await s.send({ session_id, model: undefined, message: 'Steer.', idempotency_key: 'k2', options: chats }); has(f.asked('steer')[0], { person: true }, 'steered'); await s.send({ session_id, model: undefined, message: '!ls', options: chats }); assert(!('person' in f.asked('steer')[1]), 'nobody says that a person wrote it'); await f.done(f.turns[1]); await s.end(session_id);
    await s.send({ session_id, model: undefined, message: 'Again.', options: chats }); has(await f.turn(3), { limited: true, unheld: true }, 'it stays known'); await f.done(f.turns[2]); await s.end(session_id);
    same((await no(limits(), { session_id })).code, 'limits_not_held', 'who sets them again does not know');
    f.row.limits_detail = 'Your rule "iii call" lets it.'; await holds(s, f, false); assert((await no(limits(), { session_id })).message.includes('Your rule "iii call" lets it.'), 'why'); return e.message;
  },
  async limited(begin) {
    const s = await begin([]), f = await fake(s, can({ limits: true })), { session_id } = await s.send({ ...own, message: 'One.', idempotency_key: 'k1', options: limits({ rev: 2 }) }), t = await f.turn(1);
    has(t, { limited: true, person: true }, 'limited'); assert(!('unheld' in t) && !JSON.stringify(t).includes('approval::*'), 'the lists are not told');
    await s.send({ session_id, model: undefined, message: 'Two.', options: chats }); has(await go_on(f, 1), { limited: true }, 'they stay'); has(await s.get('harness::limits::get', { session_id }), { limited: true }, 'kept');
    await f.done(f.turns[1]); await s.end(session_id); f.row.capabilities.switch_from = true; await fake(s, can({ switch_to: true }), 'other');
    has(await s.no('harness::switch', { session_id, harness: 'other' }), { code: 'switch_refused', reason: 'not_switchable' }, 'it can not move'); return 'limited';
  },
  // A worker that stops holding them gets nothing more, and what waited is not lost.
  async stops(begin) {
    const s = await begin([]), f = await fake(s, can({ limits: true, retry: true })), { session_id } = await s.send({ ...own, message: 'One.', options: limits() }); await f.turn(1);
    await s.send({ session_id, model: undefined, message: 'Two.', options: chats }); await holds(s, f, false); same((await s.no('harness::send', { session_id, message: 'Three.', options: chats })).code, 'limits_not_held', 'refused');
    await f.done(f.turns[0]); const end = await until('it failed', async () => { const x = await s.ask('harness::status', { session_id, verbose: true }); return x?.status === 'failed' && x; }); has(end.failure, { code: 'limits_not_held', retryable: true }, 'what waited'); same(f.turns.length, 1, 'turns');
    same((await s.no('harness::retry', { session_id })).code, 'limits_not_held', 'retry'); await s.send({ session_id, model: undefined, message: 'Four.', options: limits({ unheld: true }) });
    const t = await f.turn(2); same([words(t), t.unheld], ['Two.', true], 'it goes first'); same(words(await go_on(f, 2)), 'Four.', 'and then this one'); return 'nothing is lost';
  },
  // What was said aloud in the conversation itself goes with the next message, once.
  async aloud(begin) {
    const s = await begin([]), f = await fake(s, can({ said: true, compact: true })), g = await fake(s, can({ compact: true }), 'plain');
    for (const [w, id] of [[f, 'fake'], [g, 'plain']]) {
      const { session_id } = await s.send({ model: undefined, harness: id, message: 'One.' }); await w.done(await w.turn(1)); await s.end(session_id);
      const say = (n, by, text, more) => s.get('harness::side-chat::said', { session_id, id: n, by, text, own: true, ...more }); await say('a', 'person', 'Is it done?'); await say('b', 'voice', 'Nearly.'); await say('c', 'voice', 'It told me so.', { answers: 'e_x' });
      const send = async (message, n) => { await s.send({ session_id, model: undefined, message }); const t = await w.turn(n); await w.done(t); await s.end(session_id); return t; };
      const command = await send('/compact', 2); assert(!JSON.stringify(command).includes('Nearly.'), 'a command carries none'); const t = await send('Two.', 3), again = await send('Three.', 4);
      const told = id === 'fake' ? t.said : words(t); assert(told.includes('Is it done?') && told.includes('Nearly.') && !told.includes('told me so'), told); if (id === 'fake') same(words(t), 'Two.', 'the message'); else assert(told.endsWith('Two.'), told);
      assert(!JSON.stringify(again).includes('Nearly.'), 'once');
    }
    return 'once';
  },
  async card(begin) {
    const s = await begin([]), f = await fake(s, can({ switch_from: true })), g = await fake(s, can({ switch_to: true }), 'other'), { session_id } = await s.send({ ...own, message: 'One.' }), t = await f.turn(1);
    await f.c.call('harness::ask::open', { session_id, turn_id: t.turn_id, question_id: 'q', request: { questions: [{ header: 'Go', question: 'Go on?', options: [{ label: 'Yes' }, { label: 'No' }] }] } }); await f.done(t); await s.end(session_id);
    has(await s.no('harness::switch', { session_id, harness: 'other' }), { code: 'switch_refused', reason: 'open_card' }, 'a card waits'); assert(!g.turns.length, ''); return 'open_card';
  },
}, 47410);
