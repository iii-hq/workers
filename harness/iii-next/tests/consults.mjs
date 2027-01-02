// Side chats of a conversation that another harness runs: they read it, run on a model of their own, and may do what it may.
//   [HARNESS=<another harness>] node tests/consults.mjs <engine> <bin dir of the workers> [test ..]
import { readFileSync } from 'node:fs';
import { run, assert, same, has, there, until, text, calls, sleep } from './stack.mjs';
import { fake, own } from './fake.mjs';

const corpus = (name) => JSON.parse(readFileSync(new URL(`../../tests/side-chat-corpus/${name}.json`, import.meta.url)));
const gpt = { model: 'gpt', provider: 'openai', options: { consult: { agreed: 'openai' } } };
const via = (id, function_id, payload = {}, more = {}) => [id, 'agent_call', { function: function_id, description: 'x', payload, ...more }];
const words = (m) => m.content.map((c) => c.text ?? '').join('');

/// A conversation of the harness `fake` in the folder /w/web, and its side chat. `check` is what the conversation may do.
async function consulting(begin, replies, said = ['Why do webhooks retry?', 'With backoff. Exponential.']) {
  const s = await begin(replies), f = await fake(s, { capabilities: { stop: true, side_chats: true, model: true } });
  const models = [['gpt-6-luna', 'openai'], ['gpt', 'openai'], ['other', 'acme']].map(([id, provider]) => ({ id, provider, context_window: 200000, max_output_tokens: 8000 }));
  await s.t.fn('router::models::get', async ({ id, provider }) => ({ model: models.find((m) => m.id === id && (!provider || m.provider === provider)) ?? null }));
  f.checks = []; f.may = () => ({ decision: 'deny', reason: 'Denied by a rule.' });
  await f.c.fn('fake::permissions::check', async (d) => { f.checks.push(d); return f.may(d); });
  await there(s, 'fake::permissions::check');
  const { session_id: of } = await s.send({ ...own, message: said[0], options: { metadata: { fs_scope: { root: '/w/web' } } } });
  const t = await f.turn(1); await f.say(t, said[1]); await f.done(t); await s.end(of);
  const open = async () => (await s.get('harness::side-chat::open', { session_id: of })).session_id;
  const id = await open();
  /// One more message of the conversation, and its answer.
  const more = async (q, a) => { const n = f.turns.length + 1; await s.send({ ...own, session_id: of, message: q }); const t = await f.turn(n); await f.say(t, a); await f.done(t); await s.end(of); };
  const ask = async (message, d = {}) => s.send({ session_id: id, message, model: undefined, ...d });
  const results = async () => (await s.get('session::messages', { session_id: id, limit: 500 })).messages.map((r) => r.message).filter((r) => r?.role === 'function_result');
  const card = () => until('a card', async () => (await s.get('harness::ask::list', { session_id: id })).entries.find((e) => e.state === 'open'));
  const answer = (c, choice) => s.get('harness::ask::answer', { session_id: id, question_id: c.question_id, answers: [{ header: 'Permission', choice }], by: { channel: 'chat' } });
  const ran = []; const fn = async (name) => { await s.t.fn(name, async ({ _caller_worker_id, fs_scope, ...d }) => { ran.push([name, d]); return { ok: true }; }); await there(s, name); };
  return { s, f, of, id, open, more, ask, results, card, answer, ran, fn };
}
const labels = (c) => c.questions[0].options.map((o) => o.label);

run({
  // It copies nothing and leaves the conversation alone.
  async open(begin) {
    const { s, f, of, id, open } = await consulting(begin, []), before = await s.rows(of);
    const { meta } = await s.get('session::get', { session_id: id });
    has(meta, { title: 'Side chat', harness: 'iii', message_count: 0 }, 'meta'); has(meta.metadata, { side_chat_of: of, side_chat_consults: { harness: 'fake', name: 'Fake' }, fs_scope: { root: '/w/web' } }, 'metadata');
    same((await s.custom(id, 'side_chat_opened')).map((c) => c.data), [{ conversation_id: of, harness: 'fake' }], 'what it opens with'); same(await s.rows(id), [], 'nothing is copied');
    has(await s.no('harness::side-chat::keep', { session_id: id }), { code: 'side_chat_unsupported', harness: 'fake' }, 'it stays with its conversation');
    has(await s.get('harness::side-chat::close', { session_id: id }), { deleted: true }, 'an empty one goes'); same(await s.rows(of), before, 'the conversation');
    // The README promises this. Today's harness leaves them there.
    const last = process.env.HARNESS ? null : await open(); if (last) await s.get('session::delete', { session_id: of }); if (last) await until('it goes with its conversation', async () => !(await s.get('session::get', { session_id: last }))?.meta);
    const g = await fake(s, { capabilities: { stop: true } }, 'plain'), { session_id } = await s.send({ ...own, harness: 'plain', message: 'Hi.' }); await g.turn(1);
    return (await s.no('harness::side-chat::open', { session_id })).code;
  },

  // No other company reads the conversation before the person says yes.
  async agreed(begin) {
    const { s, id, of, ask, more } = await consulting(begin, [text('one'), text('two'), text('three')]), consult = (d = {}) => s.get('harness::side-chat::consult', { session_id: id, ...d });
    has(await consult(), { model: 'gpt-6-luna', provider: 'openai', is_default: true, available: true, needs_yes: true, harness: 'fake', harness_name: 'Fake' }, 'the default');
    has(await s.no('harness::side-chat::consult', { session_id: id, model: 'gone', provider: 'openai' }), { code: 'side_chat_no_model', model: 'gone' }, 'a model that is not there');
    has(await s.no('harness::side-chat::consult', { session_id: of }), { code: 'not_a_consulting_side_chat' }, 'the conversation itself');
    const no = (d) => s.no('harness::send', { session_id: id, message: 'Hi.', ...d });
    has(await no({ model: 'gpt', provider: 'openai' }), { code: 'not_agreed', for: 'consult', model: 'gpt', provider: 'openai' }, 'nobody agreed');
    has(await no({ model: 'gpt', provider: 'openai', options: { consult: { agreed: 'acme' } } }), { code: 'not_agreed' }, 'a yes for another company');
    has(await no({ ...gpt, model: 'gone' }), { code: 'side_chat_no_model' }, 'never another model in its place'); same(await s.rows(id), [], 'nothing was written');
    await ask('Hi.', gpt); await s.end(id); has(await consult(), { model: 'gpt', is_default: false, needs_yes: false }, 'agreed');
    await ask('Again.'); await s.end(id); has(await no({ model: 'other', provider: 'acme' }), { code: 'not_agreed', provider: 'acme' }, 'each company for itself');
    await ask('Another.', { model: 'gpt-6-luna', provider: 'openai' }); await s.end(id);
    same(s.asked.map((d) => d.model), ['gpt', 'gpt', 'gpt-6-luna'], 'the models'); return 'asked first';
  },

  async locked(begin) {
    const { s, id } = await consulting(begin, []);
    for (const options of [{ functions: { allow: ['*'] } }, { metadata: { fs_scope: { root: '/z' } } }, { system_prompt: 'x' }, { agent: 'coder' }]) { const r = await s.t.call('harness::send', { session_id: id, message: 'Hi.', ...gpt, options: { ...gpt.options, ...options } }); assert(r.error?.message.includes('side_chat_locked'), JSON.stringify([options, r.result ?? r.error])); }
    return 'its instructions, functions and folder are no settings';
  },

  // The model gets the conversation once, then what came later, and looks up the rest. What looks like a secret goes to nobody.
  async source(begin) {
    const look = [['1', 'harness::side-chat::source::search', { query: 'exponential backoff', session_id: 's_other' }], ['2', 'harness::side-chat::source::read', { id: '#1' }], via('3', 'harness::side-chat::source::read', { id: '2' }), ['4', 'harness::side-chat::source::read', { id: '#99' }], ['5', 'harness::side-chat::source::search', { query: 'zebra' }]];
    const { s, id, ask, more, results, f } = await consulting(begin, [calls(...look), text('ok'), calls(via('6', 'shell::exec', { command: 'env' })), text('ok')], ['Why? My password is hunter2-PASTED here', 'With backoff. Exponential.']);
    await ask('What was it?', gpt); await s.end(id);
    const { messages, system_prompt, tools } = s.asked[0], told = words(messages.at(-1)), entry = (await s.rows(id)).length;
    assert(system_prompt.startsWith('You are a side chat about a conversation the person has with Fake') && !system_prompt.includes('undefined'), system_prompt);
    for (const t of ['harness::side-chat::source::search', 'harness::side-chat::source::read', 'agent_call']) assert(tools.some((x) => x.name === t), t);
    assert(told.includes('<source_conversation>\n[person] #1\nWhy? My password is [masked] here\n\n[Fake] #2\nWith backoff. Exponential.\n</source_conversation>') && told.includes('Up to #2 ('), told);
    const r = (await results()).map((r) => [r.is_error, words(r)]);
    same(JSON.parse(r[0][1]), { hits: [{ id: '#2', who: 'Fake', text: 'With backoff. Exponential.' }] }, 'search'); same(JSON.parse(r[1][1]), { id: '#1', who: 'person', text: 'Why? My password is [masked] here' }, 'read');
    same([JSON.parse(r[2][1]).id, r[3][0], JSON.parse(r[4][1])], ['#2', true, { hits: [] }], 'the others');
    await more('And now?', 'Capped at a minute.'); let inside; const from = (session) => s.t.call('harness::side-chat::source::search', { query: 'exponential' }, { metadata: { __harness_session: session } });
    await s.t.fn('shell::exec', async () => { inside = [await from(id), await from('s_other')]; return { content: [{ type: 'text', text: 'API_KEY=k3y-IN-RESULT' }] }; }); await there(s, 'shell::exec'); f.may = () => ({ decision: 'allow', reads: true }); await ask('More?');
    await s.end(id); const later = JSON.stringify(s.asked[2].messages.at(-1)); assert(later.includes('[person] #3') && later.includes('Capped at a minute.') && !later.includes('Exponential'), later);
    const all = s.asked.flatMap((d) => d.messages).map(words).join(); for (const x of ['hunter2', 'k3y-IN']) assert(!all.includes(x), x);
    assert((await s.t.call('harness::side-chat::source::search', { session_id: id, query: 'x' })).error && (await from(id)).error, 'only in its own turn');
    if (!process.env.HARNESS) { same(inside[0].result, { hits: [{ id: '#2', who: 'Fake', text: 'With backoff. Exponential.' }] }, 'a function that the turn runs asks too'); assert(inside[1].error, 'of no other conversation'); }
    return told.split('\n').at(-1).split(' (')[0];
  },

  // Every call is put to the conversation's harness in its words: the 450 calls that all harnesses are tested on.
  async translated(begin) {
    const cases = corpus('cases').cases, golden = corpus('calls'), all = cases.map((c, i) => [`k${i}`, c, golden[i]]).filter(([, , g]) => g), step = [];
    for (let i = 0; i < all.length; i += 40) step.push(calls(...all.slice(i, i + 40).map(([id, c]) => via(id, c.function, c.args))));
    const { s, f, id, of, ask, results } = await consulting(begin, [...step, text('done')]);
    for (const name of new Set(cases.map((c) => c.function))) if (!name.startsWith('database') && !name.startsWith('fp')) await s.t.fn(name, async () => { throw new Error('ran'); }); await sleep(500);
    await ask('Go.', gpt); await s.end(id);
    const got = Object.fromEntries((await results()).map((r) => [r.function_call_id, words(r)])), seen = f.checks.map(({ tool, input }) => JSON.stringify([tool, Object.entries(input).sort()]));
    for (const [id, c, g] of all) {
      assert(got[id], `${id} of ${Object.keys(got).length}: ${JSON.stringify(c)}`);
      if (g.refused) { assert(got[id].includes('has no shell'), `${JSON.stringify(c.args)}: ${got[id]}`); continue; }
      // One refusal is enough, so the calls after it need not be judged.
      assert(got[id].includes('Denied by a rule.'), `${c.function} ${JSON.stringify(c.args)}: ${got[id]}`);
      const first = g.calls[0]; assert(seen.includes(JSON.stringify([first.tool, Object.entries(first.input).sort()])), `${c.function} ${JSON.stringify(c.args)}: no ${JSON.stringify(first)}`);
    }
    assert(f.checks.every((d) => d.session_id === of && d.allow.length === 0), 'asked for the conversation'); return `${all.length} calls`;
  },

  // What it may, runs as it was judged. What is asked waits for the person, and a yes stays in the side chat.
  async asks(begin) {
    const exec = (id, command, more = {}) => via(id, 'shell::exec', { command, ...more });
    const c = await consulting(begin, [
      calls(exec('a', 'ls -la'), via('b', 'coder::search', { query: 'KEY', exclude_globs: ['dist/**'] }), via('c', 'web::fetch', { url: 'https://x.org/' }), via('d', 'engine::functions::list')), text('one'),
      calls(exec('e', 'npm test')), calls(exec('f', 'npm test')), text('two'),
      calls(exec('g', 'npm i')), text('three'), calls(exec('h', 'npm i')), text('four'), calls(exec('i', 'git status', { env: { GIT_DIR: 'elsewhere' } })), text('five'), calls(exec('j', 'odd')), text('six')]), { s, f, id, ask, card, answer, ran, fn, results } = c;
    for (const n of ['shell::exec', 'coder::search', 'web::fetch']) await fn(n);
    const allow = { decision: 'allow', reads: true };
    f.may = ({ tool, input, allow: rules }) => (tool === 'Grep' ? { ...allow, leaves_out: ['/w/web/a/.env', '/w/web/k*'] } : input.argv?.[0] === 'ls' ? { ...allow, runs: ['ls', '--color=never', '-la'] } : input.argv?.[0] === 'npm' && !rules.includes('Bash(npm test)') ? { decision: 'ask', reads: false, rule: 'Bash(npm test)', card: { plain: 'Run npm test', kind: 'bash' } } : input.argv?.[0] === 'odd' ? { decision: 'maybe' } : allow);
    await ask('Go.', gpt); await s.end(id);
    same(ran, [['shell::exec', { command: 'ls', args: ['--color=never', '-la'] }], ['coder::search', { query: 'KEY', exclude_globs: ['dist/**', '**/a/.env', '**/k?'] }], ['web::fetch', { url: 'https://x.org/', follow_redirects: false }]], 'what ran'); assert(!(await results())[3].is_error, 'what iii itself is asked needs no leave');
    ran.length = 0; await ask('Test.'); let q = await card(); same(labels(q), ['Allow once', 'Always allow in this side chat', 'Deny'], 'a yes'); assert(q.question_id === `sc_${id}_${q.turn_id}_e` && q.permission.plain === 'Run npm test', JSON.stringify(q));
    await answer(q, 'Always allow in this side chat'); await s.end(id); same(ran.map((r) => r[1]), [{ command: 'npm', args: ['test'] }, { command: 'npm', args: ['test'] }], 'twice with one yes'); same(f.checks.at(-1).allow, ['Bash(npm test)'], 'the yes goes along');
    f.may = () => ({ decision: 'ask', reads: false }); ran.length = 0; await ask('Install.'); q = await card(); same(labels(q), ['Allow once', 'Deny'], 'no rule, no always'); await answer(q, 'Deny'); await s.end(id);
    has((await results()).at(-1), { is_error: true }, 'no'); same((await results()).at(-1).details.error, 'denied_by_person', 'no');
    await ask('Again.'); q = await card(); f.may = () => ({ decision: 'deny', reason: 'Denied by the rule Bash(npm *).' }); await answer(q, 'Allow once'); await s.end(id); assert(words((await results()).at(-1)).includes('Bash(npm *)') && !ran.length, 'a refusal that was written since wins');
    f.may = () => allow; await ask('Status.'); q = await card(); assert(q.permission.details.input.includes('elsewhere'), 'all that it is given'); await answer(q, 'Allow once'); await s.end(id);
    f.may = () => ({ decision: 'maybe' }); await ask('Odd.'); q = await card(); await s.get('harness::stop', { session_id: id }); await s.end(id); await until('its card goes', async () => (await s.get('harness::ask::list', { session_id: id })).entries.every((e) => e.state !== 'open'));
    return ran.length + ' ran';
  },

  // A function that the conversation's harness has no word for is asked about, and "always" is only for what tells and changes nothing.
  async others(begin) {
    const { s, id, ask, card, answer, ran, fn, results } = await consulting(begin, [calls(via('a', 'database::query', { sql: 'x' })), calls(via('b', 'kanban::ticket::list', { project: 'p' })), calls(via('c', 'kanban::ticket::list', { project: 'q' })), calls(via('d', 'harness::spawn', { task: 'x' }), via('e', 'session::append', {}), via('f', 'harness::ask::answer', {})), text('done')]);
    await fn('database::query'); await fn('kanban::ticket::list'); await ask('Go.', gpt);
    let q = await card(); same(labels(q), ['Allow once', 'Deny'], 'what does as it is told'); has(q.permission, { plain: 'Call database::query', kind: 'function' }, 'the card'); await answer(q, 'Allow once');
    await until('the next', async () => ran.length === 1); q = await card(); same(labels(q), ['Allow once', 'Always allow in this side chat', 'Deny'], 'what only tells'); await answer(q, 'Always allow in this side chat'); await s.end(id);
    same(ran.map((r) => r[0]), ['database::query', 'kanban::ticket::list', 'kanban::ticket::list'], 'what ran'); assert((await results()).slice(-3).every((r) => r.is_error), 'it starts no agent, writes in no conversation and answers no card');
    return 'asked';
  },

  // For a voice that can not hold the conversation whole, and what that voice and the person said.
  async talk(begin) {
    const { s, id, of, more, ask } = await consulting(begin, [async () => { await sleep(1200); return text('ok'); }]), digest = (d = {}) => s.get('harness::side-chat::digest', { session_id: id, ...d });
    const first = await digest(); has(first, { harness_name: 'Fake', waits_for_person: false }, 'digest'); assert(first.position.n === 2 && first.text.includes('[person]\nWhy do webhooks retry?\n\n[Fake]\nWith backoff. Exponential.\n</source_conversation>'), first.text);
    const none = await digest({ after: first.position }); same([none.text ?? null, none.position], [null, first.position], 'nothing new'); await more('Cap it.', 'Done.');
    const note = await digest({ after: first.position }); assert(note.position.n === 4 && note.text.includes('[person] Cap it.') && !note.text.includes('Exponential'), note.text);
    const back = await digest({ after: { entry_id: 'e_gone', n: 2 } }); assert(back.text.startsWith('The conversation went back'), back.text); has(await s.no('harness::side-chat::digest', { session_id: of }), { code: 'not_a_consulting_side_chat' }, 'the conversation itself');
    const said = (d) => s.get('harness::side-chat::said', { session_id: id, model: 'live', provider: 'openai', ...d });
    await ask('Hi.', gpt); await until('it runs', () => s.asked.length); same(await said({ id: 'p0', by: 'person', text: 'x' }), { written: false }, 'never into a turn'); await s.end(id);
    same(await said({ id: 'p1', by: 'person', text: 'Aloud.' }), { written: true, entry_id: 'e_said_p1' }, 'said'); await said({ id: 'p1', by: 'person', text: 'Aloud.' }); await said({ id: 'v1', by: 'voice', text: 'I say.' });
    const rows = (await s.get('session::messages', { session_id: id })).messages.slice(-2); same(rows.map((r) => [r.entry_id, r.message.role, r.origin.spoken, r.message.model]), [['e_said_p1', 'user', { by: 'person' }, null], ['e_said_v1', 'assistant', { by: 'voice' }, 'live']], 'once each');
    for (const d of [{ id: 'a b', by: 'voice', text: 'x' }, { id: 'c', by: 'voice', text: ' ' }, { session_id: of, id: 'p9', by: 'person', text: 'x' }]) assert((await s.t.call('harness::side-chat::said', { session_id: id, ...d })).error, JSON.stringify(d));
    return 'said';
  },

  // Words that may not be whole yet: until they are, it reads, and neither acts nor asks.
  async half(begin) {
    const { s, f, id, ran, fn, card } = await consulting(begin, [calls(via('a', 'shell::exec', { command: 'ls' }), via('b', 'shell::exec', { command: 'npm run book' })), text('booked'), calls(via('c', 'shell::exec', { command: 'npm run book' })), text('no')]); await fn('shell::exec');
    f.may = ({ input }) => ({ decision: 'allow', reads: input.argv[0] === 'ls' }); const half = (key, message) => s.send({ session_id: id, message, ...gpt, idempotency_key: key, options: { ...gpt.options, voice: { returnable: true, settles: true } } });
    const key = (name, key) => s.get(`harness::side-chat::${name}`, { session_id: id, key });
    await half('one', 'Book it for 10'); await until('it reads', () => ran.length === 1); await sleep(500); same(ran.length, 1, 'it does not act yet'); same((await s.get('harness::ask::list', { session_id: id })).entries, [], 'and asks nothing');
    same(await key('settle', 'one'), { settled: true }, 'settled'); await s.end(id); same(ran.length, 2, 'then it acts'); same(await key('take-back', 'one'), { taken: false }, 'whole words stay');
    await half('two', 'Cancel it, no'); await until('it waits', () => s.asked.length === 3); await sleep(200); same(await key('take-back', 'two'), { taken: true }, 'taken back'); await s.end(id);
    assert(ran.length === 2 && !JSON.stringify(await s.rows(id)).includes('Cancel it'), 'nothing is left of it'); return 'taken back';
  },
}, 47810);
