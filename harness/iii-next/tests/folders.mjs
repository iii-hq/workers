// The folder of a conversation, with the real workers for files and for approvals.
//   node tests/folders.mjs <engine> <bin dir of the workers> [test ..]
import { mkdirSync, writeFileSync, realpathSync } from 'node:fs';
import { join } from 'node:path';
import { run, assert, until, text, calls } from './stack.mjs';

const through = (id, f, payload = {}) => [id, 'agent_call', { function: f, description: 'x', payload }];
const read = (id, path, more = {}) => through(id, 'coder::read-file', { path, ...more });
const results = (rows) => rows.filter((r) => r.role === 'function_result');
const said = (r) => r.content.map((b) => b.text).join('\n');
const folder = (s, name) => { const d = join(s.dir, name); mkdirSync(d); writeFileSync(join(d, 'a.txt'), 'this is ' + name); return realpathSync(d); };
const options = (root, more = {}, functions = { allow: ['coder::*', 'shell::*', 'harness::*', 'cron::*'] }) => ({ functions, metadata: { fs_scope: { root, ...more } } });
const held = (s, session_id, n = 1) => until('a folder is asked for', async () => { const i = (await s.ask('harness::needs-you::list', { session_id })).items; return i.length === n && i; });
const allow = async (s, i, more = {}) => { const r = await s.t.call('approval::resolve', { session_id: i.session_id, function_call_id: i.ref.function_call_id, decision: 'allow', ...more }); assert(r.result?.resolved, JSON.stringify(r)); };
const grants = async (s, session_id) => (await s.ask('harness::filesystem::grants', { session_id })).roots;
async function both(s, session_id) { await s.ide(); await s.gate(); const r = await s.t.call('approval::set-mode', { session_id, mode: 'full' }); assert(r.result, JSON.stringify(r)); }

run({
  // The person opens a folder for one call, then for the conversation, says no to another, and closes the first again.
  async asks(begin) {
    let w, o, n; const s = await begin([() => calls(read('c0', 'a.txt')), () => calls(read('c1', join(o, 'a.txt'))), () => calls(read('c2', join(o, 'a.txt'), { fs_scope: { root: '/', grants: ['/'], boundary: 'configured_roots' } })), () => calls(read('c3', join(o, 'a.txt'))), () => calls(read('c4', join(n, 'a.txt'))), text('ok'), () => calls(read('c5', join(o, 'a.txt'))), text('ok')]);
    [w, o, n] = ['w', 'o', 'n'].map((x) => folder(s, x)); const session_id = 'folders'; await both(s, session_id);
    await s.send({ session_id, message: 'Go.', options: options(w) });
    const [one] = await held(s, session_id).catch(async (e) => { throw new Error(e.message + JSON.stringify([await s.rows(session_id), await s.ask('harness::hooks::list')])); }); assert(one.summary === `Allow access to ${o}` && one.ref.function_call_id === 'c1', JSON.stringify(one)); await allow(s, one);
    const two = await until('it is asked again', async () => (await held(s, session_id))[0].ref.function_call_id === 'c2' && (await held(s, session_id))[0]);
    assert(!(await grants(s, session_id)).length, 'once is once'); await allow(s, two, { access_duration: 'session' });
    const no = await until('the other folder', async () => { const i = (await s.ask('harness::needs-you::list', { session_id })).items[0]; return i?.ref.function_call_id === 'c4' && i; });
    assert((await grants(s, session_id)).join() === o, 'the folder is open'); await s.t.call('approval::resolve', { session_id, function_call_id: no.ref.function_call_id, decision: 'deny' });
    await until('the end', () => s.over.length === 1); const r = results(await s.rows(session_id)); assert(said(r[0]).includes('this is w') && [1, 2, 3].every((i) => said(r[i]).includes('this is o')) && r[4].is_error && !said(r[4]).includes('this is n'), JSON.stringify(r.map(said)));
    const left = await s.t.call('harness::filesystem::revoke', { session_id, root: o }); assert(!left.result.roots.length, JSON.stringify(left));
    await s.send({ session_id, message: 'Again.' }); const [again] = await held(s, session_id); assert(again.ref.function_call_id === 'c5', 'it is closed again');
    return 'once, for the conversation, no, closed';
  },
  // An agent opens no folder for itself, and a conversation that is held to its folder stays there.
  async holds(begin) {
    let w, o; const s = await begin([() => calls(through('c1', 'harness::filesystem::grant', { session_id: 'hold', root: '/' })), () => calls(through('c2', 'cron::schedules::create', { target: { function_id: 'shell::exec', payload: { command: 'cat', args: [join(o, 'a.txt')] } } })), () => calls(read('c3', join(o, 'a.txt'))), () => calls(through('c4', 'harness::spawn', { task: 'Read.', options: { filesystem_root: o } })), text('ok')]);
    [w, o] = ['w', 'o'].map((x) => folder(s, x)); mkdirSync(join(w, 'in')); await s.ide();
    assert((await s.ask('harness::filesystem::info')).boundary === 'configured_roots', 'nobody asks for more, so the folder is no edge');
    await s.send({ session_id: 'hold', message: 'Go.', options: options(w, { boundary: 'workspace' }) }); await s.end('hold'); const r = results(await s.rows('hold'));
    assert(r[0].details.error === 'policy_denied' && r[1].details.error === 'policy_denied' && said(r[1]).includes('held to its folder') && r[2].is_error && said(r[2]).includes('C220') && r[3].is_error && said(r[3]).includes('outside of the folders'), JSON.stringify(r.map(said)));
    const agent = await s.t.call('harness::filesystem::grant', { session_id: 'hold', root: '/' }, { baggage: 'iii.session.id=hold' }); assert(agent.error && !(await grants(s, 'hold')).length, JSON.stringify(agent));
    const out = await s.t.call('harness::send', { session_id: 'hold', message: 'x', options: { metadata: { fs_scope: { root: o } } } }); assert(out.error?.message.includes('held to'), JSON.stringify(out));
    return said(r[3]);
  },
  // `git worktree add` takes the conversation along.
  async moves(begin) {
    let w; const sh = (id, line) => through(id, 'shell::exec', { command: 'sh', args: ['-c', line] });
    const s = await begin([() => calls(sh('c1', 'git init -q . && git -c user.name=a -c user.email=a@b.c commit -q --allow-empty -m x')), () => calls(sh('c2', 'git worktree add -q ../tree')), () => calls(sh('c3', 'pwd')), text('ok')]);
    w = folder(s, 'w'); await s.ide(); await until('the ide hears of calls', async () => (await s.ask('harness::hooks::list')).hooks.some((h) => h.point === 'post_call' && h.observers.length));
    const { session_id } = await s.send({ message: 'Go.', options: options(w) }); await s.end(session_id); const r = results(await s.rows(session_id)), tree = join(w, '../tree');
    assert(said(r[1]).includes(`works in ${tree} from now on`) && said(r[2]).includes(tree), JSON.stringify(r.map(said)));
    const meta = (await s.ask('session::get', { session_id })).meta.metadata; assert(meta.fs_scope.root === tree && meta.fs_scope.moved_from === w, JSON.stringify(meta));
    return 'moved';
  },
}, 49600);
