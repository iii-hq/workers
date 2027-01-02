// What a conversation gathered (`harness::context-items`): its links, pull requests, files, attachments, sub-agents and side chats.
//   [HARNESS=<today's harness>] node tests/context_items.mjs <engine> <bin dir of the workers> [test ..]
import { run, assert, same, has, until, there } from './stack.mjs';

const ROOT = '/work/api', p = (x) => `${ROOT}/${x}`;
const txt = (text) => [{ type: 'text', text }];
const say = (role, content, at = 1) => ({ role, timestamp: at, content: typeof content === 'string' ? txt(content) : content, ...(role === 'assistant' ? { model: 'm', provider: 'p', stop_reason: 'end' } : {}) });
const asks = (id, f, payload, at = 1) => say('assistant', [{ type: 'function_call', id, function_id: 'agent_call', arguments: { function: f, payload } }], at);
const itself = (id, f, payload, at = 1) => say('assistant', [{ type: 'function_call', id, function_id: f, arguments: payload }], at);
const came = (id, f, details, at = 2, more = {}) => ({ role: 'function_result', function_call_id: id, function_id: f, content: txt('x'), details, is_error: false, timestamp: at, ...more });

/// A conversation with these entries: `[entry_id, message]`.
async function holding(s, session_id, entries, metadata = { fs_scope: { root: ROOT } }, more = {}) {
  await s.get('session::ensure', { session_id, title: 'T', metadata, ...more }); await add(s, session_id, entries);
}
const add = async (s, session_id, entries) => { for (const [entry_id, message] of entries) await s.get('session::append', { session_id, entry_id, message }); };
const items = (s, session_id = 'c') => s.get('harness::context-items', { session_id });
const of = (list, ...keys) => list.map((x) => keys.map((k) => x[k]));

run({
  async links(begin) {
    const s = await begin([]);
    await holding(s, 'c', [
      ['e1', say('user', 'see https://docs.example.com/console. And "https://github.com/o/R/pull/7/files", https://github.com/o/r/pull/8 ftp://x')],
      ['e2', say('assistant', [{ type: 'thinking', text: 'https://no.example.com' }, { type: 'text', text: 'Read [the guide](https://Docs.example.com/guide), (https://api.example.com/users/%s) or https://docs.example.com/console' }, { type: 'function_call', id: 'x', function_id: 'agent_call', arguments: { function: 'a::b', payload: { url: 'https://args.example.com' } } }])],
      ['e3', came('x', 'a::b', null, 2, { content: txt('https://github.com/O/r/pull/7 https://result.example.com https://github.com/o/r/issues/3') })],
      ['e4', came('y', 'github::pr::create', { url: 'https://github.com/o/r/pull/9' })],
    ], { context_dismissed_prs: ['O/R#8', 3] });
    const r = await items(s); has(r, { session_id: 'c', message_count: 4, subagents: [], side_chats: [], files: [], images: [], attachments: [], truncated: {} }, 'the rest'); assert(r.generated_at_ms > 1e12, 'when');
    same(of(r.links, 'url', 'host', 'title', 'entry_id', 'count', 'source'), [['https://Docs.example.com/guide', 'docs.example.com', 'the guide', 'e2', 1, 'text'], ['https://api.example.com/users/%s', 'api.example.com', undefined, 'e2', 1, 'text'], ['https://docs.example.com/console', 'docs.example.com', undefined, 'e2', 2, 'text']], 'links');
    same(of(r.pull_requests, 'repo', 'number', 'url', 'entry_id', 'source'), [['o/r', 9, 'https://github.com/o/r/pull/9', 'e4', 'created'], ['o/r', 7, 'https://github.com/o/r/pull/7', 'e3', 'mentioned']], 'pull requests');
    await holding(s, 'many', [['m', say('user', [...txt([...Array(205).keys()].map((i) => `https://x${i}.example.com`).join(' ')), ...[...Array(105).keys()].map((i) => ({ type: 'file', attachment_id: 'a' + i, name: `f${i}.txt`, mime: 'text/plain', size: 1 }))])]]);
    const m = await items(s, 'many'); same([m.links.length, m.attachments.length, m.truncated], [200, 100, { links: true, attachments: true }], 'the most');
    assert(JSON.stringify(await s.no('harness::context-items', { session_id: 'nobody' })).includes('nobody does not exist'), 'no such conversation'); return 'three links, two pull requests';
  },
  async fetched(begin) {
    const s = await begin([]), ok = { ok: true, status: 200, body: 'x' }, page = { ...ok, transformed: 'markdown', body: 'Skip\n#tag\n\n### Real one ##\n# Later' };
    await holding(s, 'c', [
      ['e1', say('user', 'See https://a.example.com/p')],
      ['a1', asks('1', 'web::fetch', { url: 'https://a.example.com/p', format: 'markdown' })], ['r1', came('1', 'web::fetch', page, 3)],
      ['a2', itself('2', 'web::fetch', { url: 'https://b.example.com/old' })], ['r2', came('2', 'web::fetch', { ...ok, final_url: 'https://b.example.com/new' }, 4)],
      ['a3', asks('3', 'web::fetch', { url: 'https://c.example.com/' })], ['r3', came('3', 'web::fetch', { ...ok, status: 404 }, 5)],
      ['a4', asks('4', 'web::fetch', { url: 'https://d.example.com/' })], ['r4', came('4', 'web::fetch', { ok: false, error: 'timeout' }, 6)],
      ['a5', asks('5', 'web::fetch', { url: 'https://e.example.com/' })], ['r5', came('5', 'web::fetch', ok, 7, { is_error: true })],
      ['a6', itself('6', 'agent::fetch', { title: 'Fetch https://f.example.com/t', input: { prompt: 'x' } })], ['r6', came('6', 'agent::fetch', null, 8)], ['e9', say('assistant', 'As https://b.example.com/new says', 9)],
    ]);
    same(of((await items(s)).links, 'url', 'title', 'entry_id', 'count', 'source'), [['https://b.example.com/new', undefined, 'e9', 2, 'fetched'], ['https://f.example.com/t', undefined, 'r6', 1, 'fetched'], ['https://a.example.com/p', 'Real one', 'r1', 2, 'fetched']], 'pages'); return 'three pages';
  },
  async attached(begin) {
    const s = await begin([]);
    await holding(s, 'c', [
      ['u', say('user', [...txt('look'), { type: 'image', mime: 'image/png', data: 'AAAA' }, { type: 'file', attachment_id: 'a2', name: 'notes.md', mime: 'text/markdown', size: 10 }])],
      ['r', came('1', 'browser::screenshot', null, 2, { content: [...txt('done'), { type: 'image', mime: 'image/jpeg', data: 'AAAA' }] })],
      ['a', say('assistant', [['2', 'agent_call', { function: 'shell::fs::write', payload: { path: '/tmp/report.md', content: 'hello' } }], ['3', 'shell::fs::write', { files: [{ path: p('src/a.rs'), content: 'x' }, { path: '/tmp/out.json', content: '{}' }] }], ['4', 'shell::fs::write', { path: '/tmp/failed.txt', content: 'no' }], ['5', 'sandbox::fs::write', { path: '/tmp/boxed.txt', content: 'no' }]].map(([id, function_id, a]) => ({ type: 'function_call', id, function_id, arguments: a })))],
      ['r2', came('2', 'shell::fs::write', null)], ['r3', came('3', 'shell::fs::write', null, 3)], ['r4', came('4', 'shell::fs::write', null, 4, { is_error: true })], ['r5', came('5', 'sandbox::fs::write', null, 5)],
    ]);
    const r = await items(s);
    same(of(r.images, 'entry_id', 'block_index', 'mime', 'direction'), [['r', 1, 'image/jpeg', 'received'], ['u', 1, 'image/png', 'sent']], 'images');
    same(of(r.attachments, 'name', 'mime', 'size', 'direction', 'entry_id', 'path', 'attachment_id'), [['out.json', 'application/json', 2, 'received', 'r3', '/tmp/out.json', undefined], ['report.md', 'text/markdown', 5, 'received', 'r2', '/tmp/report.md', undefined], ['notes.md', 'text/markdown', 10, 'sent', 'u', undefined, 'a2']], 'attachments');
    same(of(r.files, 'path', 'rel_path', 'actions'), [[p('src/a.rs'), 'src/a.rs', ['edited']], ['/tmp/out.json', undefined, ['edited']], ['/tmp/report.md', undefined, ['edited']]], 'and files'); return 'two images, three attachments';
  },
  async files(begin) {
    const s = await begin([]), one = (path, more) => ({ results: [{ path, success: true, ...more }] }), diffs = [];
    await s.t.fn('coder::change-diff', async (d) => { diffs.push(d); const id = d.change_id; if (id === 'gone') throw new Error('not held'); return { path: 'x', is_binary: false, old_contents: id === 'new' ? '' : 'a\nb\nc\n', new_contents: id === 'new' ? 'x\ny\n' : 'a\nB\nc\nd\n' }; });
    await there(s, 'coder::change-diff');
    await holding(s, 'c', [
      ['a1', asks('1', 'coder::read-file', { paths: [p('a.ts'), { path: p('b.ts') }, { path: p('probe'), stat: true }, p('missing')] })],
      ['r1', came('1', 'coder::read-file', { results: [{ path: p('a.ts'), success: true, content: 'x' }, { path: p('b.ts'), success: true, content: 'x' }, { path: p('probe'), success: true, lines_returned: 0 }, { path: p('missing'), success: false }] }, 10)],
      ['a2', asks('2', 'coder::update-file', { files: [{ path: './a.ts', ops: [] }] })], ['r2', came('2', 'coder::update-file', one(p('a.ts'), { change_id: 'edit' }), 20)],
      ['a3', asks('3', 'coder::create-file', { files: [{ path: 'n.md', content: 'x' }] })], ['r3', came('3', 'coder::create-file', one(p('n.md'), { change_id: 'new' }), 30)],
      ['a4', asks('4', 'coder::delete-file', { paths: [p('d.md')] })], ['r4', came('4', 'coder::delete-file', one(p('d.md'), { removed: true }), 40)],
      ['a5', asks('5', 'coder::move', { files: [{ from: p('o.ts'), to: p('m.ts') }] })], ['r5', came('5', 'coder::move', { results: [{ from: p('o.ts'), to: p('m.ts'), success: true, moved: true }] }, 50)],
      ['a6', asks('6', 'coder::read-file', { path: 'lib//x/../b.ts' })], ['r6', came('6', 'coder::read-file', { result_capped: { original_bytes: 9, max_bytes: 1 } }, 60)],
      ['a7', asks('7', 'coder::read-file', { path: '../out' })], ['r7', came('7', 'coder::read-file', { result_capped: {} }, 70)],
      ['a8', asks('8', 'coder::update-file', { files: [{ path: p('lost.ts') }] })], ['r8', came('8', 'coder::update-file', one(p('lost.ts'), { change_id: 'gone' }), 80)],
    ]);
    const want = [
      { path: p('lost.ts'), actions: ['edited'], entry_id: 'r8', last_at_ms: 80 }, { path: '/work/out', actions: ['read'], entry_id: 'r7', read_at_ms: 70 },
      { path: p('lib/b.ts'), rel_path: 'lib/b.ts', actions: ['read'], read_at_ms: 60 }, { path: p('m.ts'), from: p('o.ts'), actions: ['moved'] }, { path: p('d.md'), actions: ['deleted'] },
      { path: p('n.md'), actions: ['created'], added: 2, removed: 0 }, { path: p('a.ts'), rel_path: 'a.ts', actions: ['read', 'edited'], own: true, by: [], count: 2, entry_id: 'r2', last_at_ms: 20, read_at_ms: 10, added: 2, removed: 1 }, { path: p('b.ts'), actions: ['read'], count: 1 },
    ];
    const r = await items(s); same(r.files.map((f) => f.path), want.map((f) => f.path), 'which, the newest first'); want.forEach((w, i) => has(r.files[i], w, w.path));
    assert(!('added' in r.files[0]) && !('rel_path' in r.files[1]) && !('added' in r.files[7]), JSON.stringify(r.files)); same(diffs.length, 3, 'asked'); await items(s); assert(diffs.length <= 4, 'known from then on');
    return 'eight files';
  },
  // The log of the shell says what commands changed, and who did.
  async turns(begin) {
    const s = await begin([]), logs = [];
    await s.t.fn('shell::turns::list', async (d) => { logs.push(d); return { session_id: 'c', turns: [{ turn_id: 't_2', started_at: 90, ended_at: 95, files: [{ path: p('a.ts'), kind: 'modified', agent: { session_id: 'sub', name: 'Lint' } }, { path: p('dist/i.js'), kind: 'created' }] }] }; });
    await there(s, 'shell::turns::list');
    await holding(s, 'c', [['a1', asks('1', 'coder::read-file', { path: p('a.ts') })], ['r1', came('1', 'coder::read-file', { results: [{ path: p('a.ts'), success: true, content: 'x' }] }, 10)]]);
    const r = await items(s); assert(logs[0].session_id === 'c', JSON.stringify(logs));
    has(r.files[0], { path: p('dist/i.js'), actions: ['created'], own: true, count: 1, last_at_ms: 95, entry_id: 'e_t_2_0_assistant' }, 'only the log'); has(r.files[1], { path: p('a.ts'), actions: ['read', 'edited'], by: [{ session_id: 'sub', name: 'Lint' }], count: 1, last_at_ms: 10, entry_id: 'r1' }, 'both');
    return 'what a command wrote';
  },
  // What the tools of an agent behind ACP did: by their locations, their input or what they said.
  async agents(begin) {
    const s = await begin([]), did = (id, kind, a, text = '', more = {}) => [[`a${id}`, itself(id, `agent::${kind}`, a, id * 10)], [`r${id}`, came(id, `agent::${kind}`, null, id * 10 + 1, { content: txt(text || ' '), ...more })]];
    await holding(s, 'c', [
      ...did('1', 'read', { title: 'a', locations: [], input: { filePath: p('a.ts') } }), ...did('2', 'edit', { locations: [{ path: p('a.ts'), line: 3 }], input: { path: 'elsewhere.ts' } }, 'Edited /elsewhere.ts'),
      ...did('3', 'edit', { title: 'Apply' }, `Done.\nEdited ${p('b.ts')}\nEdited nothing`), ...did('4', 'delete', { input: { TargetFile: 'c.ts' } }), ...did('5', 'move', { locations: [{ path: p('d.ts') }, { path: p('e.ts') }] }),
      ...did('6', 'edit', { locations: [{ path: p('f.ts') }] }, 'no', { is_error: true }), ...did('7', 'search', { input: { path: p('src') } }),
    ]);
    same(of((await items(s)).files, 'rel_path', 'actions', 'from'), [['e.ts', ['moved'], p('d.ts')], ['c.ts', ['deleted'], undefined], ['b.ts', ['edited'], undefined], ['a.ts', ['read', 'edited'], undefined]], 'files'); return 'four files';
  },
  async tree(begin) {
    const s = await begin([]), child = (id, parent, more = {}) => ({ parent_session_id: parent, fs_scope: { root: ROOT }, ...more });
    await holding(s, 'c', [['a', asks('sp', 'harness::spawn', { task: 'x' })], ['r', came('sp', 'harness::spawn', { session_id: 'one' })]]);
    await holding(s, 'one', [['o1', asks('1', 'coder::read-file', { path: p('a.ts') }, 50)], ['o2', came('1', 'coder::read-file', { results: [{ path: p('a.ts'), success: true, content: 'x' }] }, 51)], ['o3', asks('2', 'web::fetch', { url: 'https://kid.example.com/' }, 52)], ['o4', came('2', 'web::fetch', { ok: true, status: 200, body: 'x' }, 53)], ['o5', say('assistant', 'https://its-own.example.com')]], child('one', 'c', { subagent_display: { name: 'Explore' }, parent_turn_id: 't', function_call_id: 'sp' }));
    await holding(s, 'two', [], child('two', 'c', { subagent_display: { name: 'X' }, title_by: 'agent' }), { title: 'Auth review' }); await holding(s, 'below', [], child('below', 'one'));
    await s.get('session::set-status', { session_id: 'one', status: 'working' }); await s.get('session::set-status', { session_id: 'two', status: 'error', reason: 'x' });
    const r = await items(s), [one, two] = ['one', 'two'].map((id) => r.subagents.find((a) => a.session_id === id)); same(r.subagents.length, 2, 'only its own');
    has(one, { status: 'running', display: 'Explore', descendants: 1 }, 'one'); assert(!('ended_at_ms' in one) && one.started_at_ms > 1e12, 'still'); has(two, { status: 'failed', title: 'Auth review', descendants: 0 }, 'two'); assert(two.ended_at_ms >= two.started_at_ms, 'over');
    has(r.links[0], { url: 'https://kid.example.com/', source: 'fetched', session_id: 'one', entry_id: 'o4' }, 'its page'); same(r.links.length, 1, 'and not what it says'); has(r.files[0], { path: p('a.ts'), own: false, by: [{ session_id: 'one', name: 'Explore' }], count: 1 }, 'its file');
    same([r.files[0].entry_id, r.subagents.map((a) => a.session_id)], ['e_t_sp', ['two', 'one']], 'where it was started, and the newest first'); return 'two sub-agents';
  },
  async side(begin) {
    const s = await begin([{ content: txt('ok'), usage: { input: 1, output: 1 } }]), { session_id } = await s.send({ message: 'Hi.' }); await s.end(session_id);
    const { session_id: id } = await s.get('harness::side-chat::open', { session_id }); const last = (await s.get('session::messages', { session_id })).messages.at(-1).entry_id;
    const r = await items(s, session_id); same(r.side_chats.length, 1, 'one'); has(r.side_chats[0], { session_id: id, message_count: 0, from_entry_id: last, status: 'done', running: false }, 'the side chat'); same(r.subagents, [], 'no sub-agent'); assert(r.side_chats[0].updated_at_ms >= r.side_chats[0].created_at_ms, 'when'); return r.side_chats[0].title;
  },
  // A later call reads on, and sees a reply that was still written, a call that was filled in later, and another branch.
  async later(begin) {
    const s = await begin([]), put = (entry_id, message) => s.get('session::update-message', { session_id: 'c', entry_id, content: message.content });
    await holding(s, 'c', [['e1', say('user', 'https://one.example.com')], ['e2', itself('f', 'agent::other', { title: 'webfetch' })], ['e3', say('assistant', 'Half https://ha')]]);
    same((await items(s)).links.map((l) => l.host), ['ha', 'one.example.com'], 'at first'); await add(s, 'c', []);
    await put('e3', say('assistant', 'Whole https://half.example.com')); await put('e2', itself('f', 'agent::fetch', { input: { url: 'https://page.example.com/' } })); await add(s, 'c', [['e4', came('f', 'agent::fetch', null, 9)]]);
    same((await items(s)).links.map((l) => [l.host, l.count]), [['page.example.com', 1], ['half.example.com', 1], ['one.example.com', 1]], 'later');
    await s.get('session::set-active-leaf', { session_id: 'c', entry_id: 'e1' }); await add(s, 'c', [['e5', say('assistant', 'https://five.example.com')]]); same((await items(s)).links.map((l) => l.host), ['five.example.com', 'one.example.com'], 'another branch'); return 'read on';
  },
  async checks(begin) {
    const s = await begin([]), ran = [], run_ = (o) => ({ __typename: 'CheckRun', status: 'COMPLETED', conclusion: 'SUCCESS', ...o });
    const prs = { 1: { title: 'One', state: 'OPEN', isDraft: true, statusCheckRollup: [] }, 2: { state: 'OPEN', isDraft: false, statusCheckRollup: [run_({}), run_({ status: 'IN_PROGRESS', conclusion: '' })] }, 3: { state: 'MERGED', statusCheckRollup: [run_({}), run_({ conclusion: 'SKIPPED' })] }, 4: { state: 'CLOSED', statusCheckRollup: [run_({}), { __typename: 'StatusContext', state: 'ERROR' }] } };
    await s.t.fn('github::exec', async (d) => { ran.push(d); const n = JSON.stringify(d).match(/pull\/(\d)|"(\d)"/), x = prs[n?.[1] ?? n?.[2]]; return x ? { stdout: JSON.stringify(x), stderr: '', exit_code: 0, success: true } : { stdout: '', stderr: 'no', exit_code: 1, success: false }; }); await there(s, 'github::exec');
    await holding(s, 'c', [['e', say('user', [1, 2, 3, 4, 5].map((n) => `https://github.com/o/r/pull/${n}`).join(' '))]]);
    const r = await until('the states', async () => { const r = await items(s); return r.pull_requests.filter((x) => x.state).length === 4 && r; });
    same(of(r.pull_requests.sort((a, b) => a.number - b.number), 'number', 'title', 'state', 'checks'), [[1, 'One', 'draft', undefined], [2, undefined, 'open', 'pending'], [3, undefined, 'merged', 'passing'], [4, undefined, 'closed', 'failing'], [5, undefined, undefined, undefined]], 'states');
    const n = ran.length; await items(s); same(ran.length, n, 'known for two minutes'); return 'four states';
  },
}, 47510);
