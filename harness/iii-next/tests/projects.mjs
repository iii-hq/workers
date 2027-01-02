// Projects, the titles of conversations, and the provider's token counts.
//   node tests/projects.mjs <engine> <bin dir of the workers> [test ..]
import { join } from 'node:path';
import { run, assert, until, text, calls, sleep } from './stack.mjs';

const must = async (t, id, d) => { const r = await t.call(id, d); assert(!r.error, `${id}: ${JSON.stringify(r.error)}`); return r.result; };
const refused = async (t, id, d) => { const r = await t.call(id, d); assert(r.error, `${id} was not refused`); return JSON.parse(r.error.message.slice(r.error.message.indexOf('{'))).code; };
const meta = async (s, session_id) => (await must(s.t, 'session::get', { session_id })).meta;
const in_folder = (root) => ({ metadata: { fs_scope: { root } } });

run({
  // A conversation joins the project of its folder, moves with what is below it, and stays when the project goes.
  async members(begin) {
    const s = await begin(Array(9).fill(text('ok'))), { t } = s, told = [];
    await t.fn('test::told', async (d) => { told.push((d.input ?? d).change); return {}; });
    t.raw({ type: 'observe', id: 'told', source: { function_id: 'harness::projects::on-changed' }, target: { function_id: 'test::told' } });
    const before = await s.send({ message: 'Before.', options: in_folder('/w/acme/old') }); await s.end(before.session_id);
    const out = await s.send({ message: 'Out.', session: { metadata: { project_id: 'none', fs_scope: { root: '/w/acme' } } }, options: in_folder('/w/acme') }); await s.end(out.session_id);
    await must(t, 'session::patch-meta', { session_id: before.session_id, set: { fs_scope: { root: '/w/acme/old' } } });
    const a = await must(t, 'harness::projects::create', { name: 'Acme', color: 'teal', folders: ['/w/acme/'], bring_existing: true });
    assert(a.moved === 1 && a.project.folders[0] === '/w/acme', JSON.stringify(a));
    const b = await must(t, 'harness::projects::create', { name: 'Docs', color: 'rose', folders: ['/w/acme/docs', '~/notes'] });
    assert(b.project.folders[1] === join(s.dir, 'notes'), b.project.folders[1]);
    const mine = await s.send({ message: 'Hello.', options: in_folder('/w/acme/docs/x') }); await s.end(mine.session_id);
    const of = async (x) => (await meta(s, x.session_id)).metadata?.project_id;
    assert(await of(before) === a.project.id && await of(out) === 'none' && await of(mine) === b.project.id, 'who is where');

    await must(t, 'session::ensure', { session_id: 'child', metadata: { parent_session_id: mine.session_id } });
    await must(t, 'session::ensure', { session_id: 'aside', metadata: { side_chat_of: 'child' } });
    const moved = await must(t, 'harness::projects::assign', { session_ids: [mine.session_id], project: a.project.id });
    assert(moved.updated === 3 && await of({ session_id: 'aside' }) === a.project.id, JSON.stringify(moved));
    const gone = await must(t, 'harness::projects::delete', { id: a.project.id });
    assert(gone.released === 4 && await of(mine) === undefined, JSON.stringify(gone));

    assert(await refused(t, 'harness::projects::create', { name: 'docs', color: 'teal', folders: ['/x'] }) === 'name_taken', 'name');
    assert(await refused(t, 'harness::projects::update', { id: b.project.id, autocompact: { mode: 'tokens', tokens: 1 } }) === 'bad_tokens', 'tokens');
    assert(await refused(t, 'harness::projects::delete', { id: 'prj_none' }) === 'not_found', 'id');
    const kept = await must(t, 'harness::projects::list', { version: 2 });
    assert(kept.version === 2 && kept.revision === 3 && kept.projects.length === 1, JSON.stringify(kept));
    await until('all is told', () => told.length === 3); assert(told.join(' ') === 'created created deleted', told.join(' '));
    return 'a folder decides, and a person decides over it';
  },
  // A setting of a project is for its conversations and their sub-agents, and a conversation's own one goes before it.
  async levels(begin) {
    const s = await begin(Array(4).fill(text('ok'))), { t } = s;
    await must(t, 'harness::projects::create', { name: 'Acme', color: 'teal', folders: ['/w/acme'], autocompact: { mode: 'tokens', tokens: 50000 } });
    const rule = async (x) => (await s.end(x.session_id)).context.autocompact;
    const a = await s.send({ message: 'One.', options: in_folder('/w/acme') }), first = await rule(a);
    assert(first.setting_tokens === 50000 && first.rule.scope === 'project' && first.rule.project_name === 'Acme', JSON.stringify(first));
    await must(t, 'session::patch-meta', { session_id: a.session_id, set: { autocompact: { mode: 'off' } } });
    await s.send({ session_id: a.session_id, message: 'Two.' }); const own = await until('the second turn', async () => { const x = await s.end(a.session_id); return x.turn_count === 2 && x.context.autocompact; });
    assert(own.setting_tokens == null && own.rule.scope === 'session', JSON.stringify(own));
    const other = await rule(await s.send({ message: 'Three.', options: in_folder('/elsewhere') }));
    assert(other.rule.scope === 'global' && other.setting_tokens == null, JSON.stringify(other));
    return 'conversation, project, all';
  },
  // An answer without a title is asked for once more. Later turns ask no more, until sub-agents have worked.
  async titles(begin) {
    const s = await begin(Array(5).fill(text('Done.'))), { t } = s, wanted = [];
    const answers = ['no', '{"title": "Fix the login", "description": "One."}', '{"title": "Other", "description": "Two."}'];
    await t.fn('router::complete', async (d) => ({ message: { role: 'assistant', content: [{ type: 'text', text: answers[wanted.push(d) - 1] }], stop_reason: 'end' } }));
    const { session_id } = await s.send({ message: 'The login fails.' }); await s.end(session_id);
    const m = await until('the title', async () => { const m = await meta(s, session_id); return m.title && m; });
    assert(m.title === 'Fix the login' && m.description === 'One.' && m.metadata.title_by === 'harness' && wanted.length === 2, JSON.stringify(m));
    const again = async (n) => { await s.send({ session_id, message: 'More.' }); await until('turn ' + n, async () => (await s.end(session_id)).turn_count === n); await sleep(300); };
    await again(2); assert(wanted.length === 2, 'a second turn asked for a title');
    await must(t, 'session::ensure', { session_id: 'child', metadata: { parent_session_id: session_id } });
    await again(3); const n = await meta(s, session_id);
    assert(wanted.length === 3 && n.title === 'Fix the login' && n.description === 'Two.' && n.metadata.description_history[0].text === 'One.', JSON.stringify(n));
    await again(4); assert(wanted.length === 3, 'the description was written again');
    const named = await s.send({ message: 'Mine.', session: { title: 'Mine' } }); await s.end(named.session_id); await sleep(200);
    assert(wanted.length === 3, 'a title that a person gave was asked for');
    return m.title;
  },
  // The estimates stay without a counter. With one, the next step has the exact numbers, and nothing is counted twice.
  async counts(begin) {
    const use = (s) => ({ ...text(s), usage: { input: 30000, output: 5 } });
    const s = await begin([use('a'), use('b'), use('c'), use('d')]), { t } = s, counted = [];
    const turn = async (n, session_id) => { const x = await s.send({ session_id, message: 'Say.' }); const e = await until('turn ' + n, async () => { const e = await s.end(x.session_id); return e.turn_count === n && e; }); await sleep(200); return [x.session_id, e.context]; };
    const [id, first] = await turn(1); assert(first.total < 30000 && first.estimator !== 'counter', JSON.stringify(first));
    await t.fn('router::count_tokens', async (d) => { counted.push(d); return { tokens: 10 + (d.system_prompt?.length ?? 0), estimator: 'counter' }; });
    await turn(2, id);
    const [, c] = await turn(3, id);
    const of = c.categories, sum = of.system_prompt + of.summary + of.tools + Object.values(of.messages).reduce((a, b) => a + b);
    assert(c.total === 30000 && sum === 30000 && c.estimator === 'counter' && of.system_prompt === s.asked[2].system_prompt.length, JSON.stringify(c));
    await turn(4, id); assert(counted.length === 2, `${counted.length} counts`);
    return `${of.system_prompt} of ${c.total} are the prompt`;
  },
}, 49510);
