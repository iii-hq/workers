// Side chats: a conversation beside another one, that knows it and writes nothing into it. Each scenario is written from the harness README, and
// passes on today's harness too:
//   HARNESS=<today's harness> node tests/side_chats.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, there, until, text, calls, connect, sleep } from './stack.mjs';
import { tmux } from './tmux.mjs';

const SC = 'harness::side-chat::', meta = async (s, id) => (await s.get('session::get', { session_id: id }))?.meta;
const main = async (s, d = {}) => { const { session_id } = await s.send({ message: 'Why X?', options: { thinking_level: 'high', functions: { allow: ['x::y'] }, metadata: { fs_scope: { root: '/w' } } }, ...d }); await s.end(session_id); return session_id; };
const words = (m) => (m.content ?? []).map((b) => b.text ?? '').join('');

run({
  async open(begin) {
    const s = await begin([text('Because.'), text('No.'), text('Still.')]), m = await main(s, { session: { title: 'Main', metadata: { foo: 1, parent_turn_id: 't', title_manual: true } } }), last = (await s.get('session::messages', { session_id: m })).messages.at(-1).entry_id;
    const { session_id: id, meta: x } = await s.get(SC + 'open', { session_id: m, quote: { message_id: last, text: 'Because' } });
    has(x, { title: 'Side chat', forked_from: m, harness: 'iii' }, 'the record'); has(x.metadata, { side_chat_of: m, foo: 1, side_chat_lock: { model: 'm', thinking_level: 'high' }, side_chat_fork_point: { entry_id: last, message_count: 2 }, side_chat_quotes: [{ message_id: last, text: 'Because' }], parent_turn_id: undefined, title_manual: undefined }, 'metadata');
    same(x.metadata.side_chat_from, (await s.get('session::messages', { session_id: id })).messages.at(-1).entry_id, 'from');
    await s.send({ session_id: id, message: `  And   not Y? ${'long '.repeat(20)}`, model: undefined }); await s.end(id); const [a, b] = s.asked;
    // The cache of the provider holds: the same prompt, and the same beginning.
    same([b.system_prompt === a.system_prompt, b.model, b.thinking_level, b.tools.length], [true, 'm', 'high', a.tools.length], 'the request'); same(b.messages.slice(0, 2).map(words), ['Why X?', 'Because.'], 'the beginning');
    assert(b.messages.slice(3).some((x) => words(x).includes(id)), 'it hears where it is'); same((await meta(s, id)).title, `And not Y? ${'long '.repeat(9)}long…`.slice(0, 60).trim().replace(/…?$/, '…'), 'its title'); same((await s.rows(m)).length, 2, 'the conversation stays');
    await s.send({ session_id: m, message: 'Go on.' }); await s.end(m); assert(!JSON.stringify(s.asked[2].messages).includes('not Y'), 'it never hears of it'); return (await meta(s, id)).title;
  },
  async refused(begin) {
    const s = await begin([text('Because.'), text('Yes.')]), m = await main(s), { session_id: id } = await s.get(SC + 'open', { session_id: m });
    same((await s.no(SC + 'open', { session_id: 'nobody' })).code, 'not_found', 'nobody'); same((await s.no(SC + 'open', { session_id: id })).code, 'nested_side_chat', 'nested'); for (const f of ['close', 'keep', 'summarize']) same([(await s.no(SC + f, { session_id: m })).code, (await s.no(SC + f, { session_id: 'nobody' })).code], ['not_side_chat', 'not_found'], f);
    const blank = await s.get('session::create', { title: 'Blank' }); same((await s.no(SC + 'open', { session_id: blank.session_id })).code, 'nothing_to_fork', 'blank');
    const no = (d) => s.no('harness::send', { session_id: id, message: 'x', ...d }); has(await no({ model: 'other' }), { code: 'side_chat_locked', field: 'model', sent: 'other', locked: 'm' }, 'model');
    for (const [field, options] of [['thinking_level', { thinking_level: 'low' }], ['functions', { functions: { allow: [] } }], ['fs_scope', { metadata: { fs_scope: { root: '/z' } } }]]) has(await no({ options }), { code: 'side_chat_locked', field }, field);
    await s.send({ session_id: id, message: 'Sure?', model: 'm', options: { thinking_level: 'high' } }); has(await s.end(id), { status: 'completed' }, 'the same is fine'); return 'locked';
  },
  async point(begin) {
    const s = await begin([text('One.'), text('Two.'), text('Side.')]), m = await main(s), at = (await s.get('session::messages', { session_id: m })).messages.at(-1).entry_id; await s.send({ session_id: m, message: 'More?' }); await s.end(m);
    const { session_id: id } = await s.get(SC + 'open', { session_id: m, entry_id: at }); await s.send({ session_id: id, message: 'Hm?', model: undefined }); await s.end(id); same(s.asked[2].messages.slice(0, 3).map(words), ['Why X?', 'One.', 'Hm?'], 'up to the entry'); return 'One.';
  },
  async close(begin) {
    const s = await begin([text('Because.'), text('Yes.')]), m = await main(s), { session_id: a } = await s.get(SC + 'open', { session_id: m }), { session_id: b } = await s.get(SC + 'open', { session_id: m });
    has(await s.get(SC + 'close', { session_id: a }), { deleted: true }, 'an empty one'); await until('it goes', async () => !(await meta(s, a))); await s.send({ session_id: b, message: 'Hm?', model: undefined }); await s.end(b); has(await s.get(SC + 'close', { session_id: b }), { deleted: false }, 'one with words'); assert(await meta(s, b), 'stays'); return 'only empty ones go';
  },
  async keep(begin) {
    const s = await begin([text('Because.'), text('Yes.'), text('Now.')]), { project } = await s.get('harness::projects::create', { name: 'Acme', color: 'teal', folders: ['/w'] }), m = await main(s), { session_id: id } = await s.get(SC + 'open', { session_id: m }); await s.send({ session_id: id, message: 'Hm?', model: undefined }); await s.end(id);
    const { meta: x } = await s.get(SC + 'keep', { session_id: id }); has(x.metadata, { side_chat_of: undefined, side_chat_from: undefined, side_chat_lock: undefined, side_chat_fork_point: undefined, project_id: project.id }, 'an ordinary one');
    await s.send({ session_id: id, message: 'Go.', model: 'm2' }); await s.end(id); same(s.asked[2].model, 'm2', 'not locked'); return 'kept';
  },
  async summarize(begin) {
    const s = await begin([text('Because.'), text('Side says.'), text('We found X. [2]\nAnd Y. [1]')]), m = await main(s), { session_id: id } = await s.get(SC + 'open', { session_id: m });
    same(await s.get(SC + 'summarize', { session_id: id, items: true }), { items: [] }, 'nothing was said'); await s.send({ session_id: id, message: 'And Y?', model: undefined }); await s.end(id); const rows = (await s.get('session::messages', { session_id: id })).messages.slice(-2).map((r) => r.entry_id);
    const r = await s.get(SC + 'summarize', { session_id: id, items: true }); same([r.summary, r.items], ['We found X.\nAnd Y.', [{ text: 'We found X.', entry_id: rows[1] }, { text: 'And Y.', entry_id: rows[0] }]], 'the summary');
    const x = (await meta(s, id)).metadata; same(x.side_chat_summaries, [r.entry_id], 'kept'); same(x.side_chat_summary_items[r.entry_id], { summary: r.summary, items: r.items }, 'with its items'); assert(JSON.stringify(s.asked[2].messages).includes('[2] you: Side says.'), 'numbered'); return r.summary;
  },
  async busy(begin) {
    let open; const gate = new Promise((r) => (open = r)), s = await begin([text('Because.'), async () => { await gate; return text('ok'); }, { error: { code: 'permanent', kind: 'permanent', retryable: false, message: 'no' } }]), m = await main(s), { session_id: id } = await s.get(SC + 'open', { session_id: m });
    await s.send({ session_id: id, message: 'Hm?', model: undefined }); await until('the model', () => s.asked.length === 2); same((await s.no(SC + 'summarize', { session_id: id })).code, 'side_chat_busy', 'busy'); open(); await s.end(id);
    same((await s.no(SC + 'summarize', { session_id: id, items: true })).code, 'side_chat_summary_failed', 'failed'); return 'busy';
  },
  // It runs on the account of the conversation at the fork, whatever is chosen later.
  async account(begin) {
    const s = await begin([text('Because.'), text('Yes.')]); await tmux(s); await there(s, 'tmux::accounts::list'); const c = { model: 'claude-opus-4-8', provider: 'claude-code' }, m = await main(s, { ...c, session: { metadata: { claude_account: 'personal' } } }), { session_id: id, meta: x } = await s.get(SC + 'open', { session_id: m });
    has(x.metadata.side_chat_lock, { account: 'personal', model: c.model, provider: c.provider }, 'lock'); await s.get('session::patch-meta', { session_id: id, set: { claude_account: 'default' } }); await s.send({ session_id: id, message: 'Hm?', model: undefined }); has((await s.end(id)).account, { id: 'personal' }, 'account'); same(s.asked[1].provider_options['claude-code'].account, 'personal', 'asked'); return 'personal';
  },
}, 47710);
