// What an agent of another harness may do with the command line of iii. Written from the harness README, with the answers of today's harness:
//   HARNESS=<today's harness> node tests/shell_lines.mjs <engine> <bin dir of the workers> [scenario ..]
import { readFileSync } from 'node:fs';
import { run, assert, same, has, text } from './stack.mjs';

const kept = JSON.parse(readFileSync(new URL('./shell_lines.json', import.meta.url), 'utf8'));
const limits = { functions: { allow: ['home::look', 'fp::*'], ask: ['*'], deny: ['home::import'] } };
const held = async (s, options) => {
  await s.t.fn('home::look', async () => ({}));
  const { session_id } = await s.send({ message: 'Hi.', options }); await s.end(session_id);
  return { session_id, check: (command) => s.get('harness::limits::check', { session_id, command }) };
};

run({
  // Each line with the whole answer that it gets.
  async lines(begin) {
    const s = await begin([text('ok')]), { check } = await held(s, limits), bad = []; let n = 0;
    for (const { answer, commands } of kept) for (const c of commands) { n++; try { same(await check(c), answer, c); } catch (e) { bad.push(e.message); } }
    assert(!bad.length, `${bad.length} of ${n}\n${bad.join('\n')}`);
    return `${n} commands`;
  },
  // What the person always allows holds for that function in that namespace, and for nothing that it makes others do.
  async always(begin) {
    const s = await begin([text('ok')]), { session_id, check } = await held(s, limits);
    const always = (function_id, more) => s.get('harness::limits::always', { session_id, function_id, ...more });
    const no = async (d) => (await s.no('harness::limits::always', { session_id, ...d })).code;
    same((await check('iii call a::b')).choice.rule, { text: 'a::b', plain: 'every call of a::b in this conversation' }, 'the choice');
    same((await check('iii call a::b -n two')).choice.rule.text, 'a::b on two', 'in a namespace');
    same(await always('a::b'), { limited: true, always: ['a::b'] }, 'kept');
    same((await check('iii call a::b')).decision, 'allow', 'once it is allowed'); same((await check('iii call a::b -n two')).decision, 'ask', 'the other one');
    same((await check('iii call a::b && ls')).decision, 'deny', 'not in a longer line');
    same((await always('home::look')).always, ['a::b'], 'one that is allowed anyway');
    for (const function_id of ['home::import', 'harness::spawn', 'harness::ask::answer']) same(await no({ function_id }), 'asked_every_time', function_id);
    return 'a::b';
  },
  async no_limits(begin) {
    const s = await begin([text('ok')]), { session_id } = await held(s, { functions: { allow: ['*'] } });
    for (const id of [session_id, 'nobody']) for (const [f, d] of [['check', { command: 'ls' }], ['always', { function_id: 'a::b' }]]) has(await s.no('harness::limits::' + f, { session_id: id, ...d }), { code: 'not_limited', session_id: id }, f);
    return 'not_limited';
  },
}, 47650);
