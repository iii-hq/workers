// Files that changed since the agent read them, with the real worker for files. Written from the harness README:
//   HARNESS=<today's harness> node tests/reread.mjs <engine> <bin dir of the workers> [scenario ..]
import { mkdirSync, readFileSync, realpathSync, unlinkSync, utimesSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run, assert, same, has, until, text, calls } from './stack.mjs';

const WARNS = 'changed since you last read it; read it again before editing it.';
const made = (path) => calls(['r' + Math.random(), 'agent_call', { function: 'coder::read-file', payload: { path } }]);
const edit = (path, from, to) => calls(['e' + Math.random(), 'agent_call', { function: 'coder::update-file', payload: { files: [{ path, ops: [{ op: 'replace', pattern: from, replacement: to }] }] } }]);
/// What the model was told at its n-th request, and not before.
const told = (s, n) => s.asked[n].messages.map((m) => JSON.stringify(m)).filter((m) => m.includes(WARNS)).length;
const warned = (s) => s.asked.map((_, n) => told(s, n));

/// A folder with files that were last written an hour ago.
async function files(s) {
  await s.ide(); const root = join(realpathSync(s.dir), 'work'); mkdirSync(root); const at = {};
  const write = (name, ago, body = 'one\n') => { const f = at[name] = join(root, name); writeFileSync(f, body); const t = Math.floor(Date.now() / 1000) - ago; utimesSync(f, t, t); return f; };
  write('a.ts', 3600); write('b.ts', 3600);
  const options = { functions: { allow: ['coder::*'] }, metadata: { fs_scope: { root } } };
  const say = async (message, session_id) => { const r = await s.send({ message, session_id, options }); const end = await s.end(r.session_id); same(end.status, 'completed', JSON.stringify(end)); return r.session_id; };
  const notices = async (id) => (await s.custom(id, 'notice')).map((c) => c.data).filter((d) => d.reason === 'file-changed');
  const stale = async (id) => Object.fromEntries((await s.get('harness::context-items', { session_id: id })).files.filter((f) => f.stale).map((f) => [f.rel_path, f.changed_by ?? null]));
  return { root, at, write, say, notices, stale };
}

run({
  // An editor saves one of two files: the next turn tells it once, to the page and to the model.
  async edited(begin) {
    const s = await begin([made('a.ts'), made('b.ts'), text('ok'), text('two'), text('three'), made('a.ts'), text('four')]), f = await files(s);
    const id = await f.say('Read.'); same(await f.notices(id), [], 'nothing changed'); same(await f.stale(id), {}, 'nor here');
    f.write('a.ts', 60, 'two\n'); await f.say('Two.', id);
    const all = await f.notices(id); same(all.length, 1, 'one notice');
    has(all[0], { message: 'a.ts changed since it was read', tone: 'info', path: f.at['a.ts'], rel_path: 'a.ts', changed_by: undefined }, 'notice'); assert(all[0].mtime_ms % 1000 === 0 && all[0].read_at_ms > all[0].mtime_ms, JSON.stringify(all[0]));
    assert(JSON.stringify(s.asked[3].messages).includes('a.ts ' + WARNS), 'the model hears it'); same(await f.stale(id), { 'a.ts': null }, 'it is marked');
    await f.say('Three.', id); same(warned(s), [0, 0, 0, 1, 1], 'told once'); same((await f.notices(id)).length, 1, 'and noticed once');
    await f.say('Four.', id); same(await f.stale(id), {}, 'until it is read again'); return all[0].message;
  },
  // What the conversation wrote itself is no news, and neither is a file that is gone.
  async own(begin) {
    const s = await begin([made('a.ts'), made('b.ts'), edit('a.ts', 'one', 'mine'), text('ok'), text('two')]), f = await files(s);
    const id = await f.say('Edit.'); same(readFileSync(f.at['a.ts'], 'utf8'), 'mine\n', 'it wrote'); unlinkSync(f.at['b.ts']); await f.say('Two.', id);
    same([await f.notices(id), warned(s), await f.stale(id)], [[], [0, 0, 0, 0, 0], {}], 'silent'); return 'silent';
  },
  // Another conversation wrote it: that one is named.
  async other(begin) {
    const s = await begin([made('a.ts'), text('ok'), edit('a.ts', 'one', 'theirs'), text('ok'), text('two')]), f = await files(s);
    const id = await f.say('Read.'), other = await f.say('Edit.'); await s.get('session::patch-meta', { session_id: other, title: 'Webhook retries' });
    await f.say('Two.', id); const [n] = await f.notices(id), by = { session_id: other, title: 'Webhook retries' };
    same(n?.changed_by, by, 'who'); same(await f.stale(id), { 'a.ts': by }, 'in the list'); return n.changed_by.title;
  },
  // An edit looks at its file first, and the model hears of it with the next step.
  async before_edit(begin) {
    const box = {}, s = await begin([made('a.ts'), () => { box.f.write('a.ts', 30, 'one more\n'); return edit('a.ts', 'one', 'mine'); }, text('ok'), text('two')]), f = box.f = await files(s);
    const id = await f.say('Go.'); same([(await f.notices(id)).length, warned(s)], [1, [0, 0, 1]], 'in the same turn');
    await f.say('Two.', id); same((await f.notices(id)).length, 1, 'and the edit itself is its own'); return 'heard at the next step';
  },
}, 47700);
