// A conversation or the default account that changes at once, and who used an account's week. Written from the harness README:
//   HARNESS=<today's harness> node tests/switches.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, there, until, text } from './stack.mjs';
import { tmux } from './tmux.mjs';
import { fake } from './fake.mjs';

const claude = { model: 'claude-opus-4-8', provider: 'claude-code' }, h = { harness: 'claude-code' };
const no = (error) => { throw new Error(JSON.stringify(error)); };
const chats = { id: 'bg1', session_id: 'cc-1', cwd: '/w/acme', state: 'working' }, terminal = { id: 'pid-42', cwd: '/w/notes', state: 'working' };
const named = { ...chats, conversation: 's_1', answering: true, sub_agents: 1, commands: 2 };
const other = { id: 'bg2', session_id: 'cc-2', cwd: '/w/studio', state: 'working' };

/// A harness whose agent is Claude Code, and `w.holds`: the sessions that a change of the default account waits for.
async function chat(s, w) {
  const f = await fake(s, { capabilities: { accounts: true, stop: true } }); Object.assign(f, { switched: [], stops: [], lists: 0, late: 0 });
  await fake(s, { name: 'Old', capabilities: { accounts: true } }, 'old');
  const fn = (id, by) => f.c.fn(id, async ({ _caller_worker_id, ...d }) => by(d));
  await fn('fake::accounts::switch-now', (d) => { f.switched.push(d); return f.says ? f.says() : { state: 'moved', account: 'personal', stopped: { answer: true, sub_agents: 1, commands: 2 } }; });
  await fn('fake::accounts::stop-holders', (d) => { f.stops.push(d); w.holds = w.holds.filter((r) => !(r.id === 'bg1' && d.conversations.includes('s_1'))); f.then?.(); w.settle(); return { conversations: d.conversations.map((session_id) => ({ session_id, stopped: { answer: true, sub_agents: 0, commands: 0 } })) }; });
  await fn('fake::sessions::list', async () => {
    f.lists++; await new Promise((r) => setTimeout(r, f.late));
    return { sessions: [{ session_id: 's_1', cwd: '/w/acme', background_id: 'bg1', claude_session_id: 'cc-1', running: true, turn_id: 't_1', sub_agents: 1, commands: 2 }, { session_id: 's_2', cwd: '/w/studio', background_id: 'bg2', claude_session_id: 'cc-2', running: true, sub_agents: 0, commands: 0 }] };
  });
  await there(s, 'fake::sessions::list', 'fake::accounts::stop-holders', 'fake::accounts::switch-now');
  await until('the family', async () => (await family(s)).runs.length === 4); return f;
}
const family = async (s) => (await s.get('harness::accounts::list', h)).harnesses[0];
const set = (s, account, now = true) => s.get('harness::accounts::set_default', { ...h, account, now });

run({
  // One conversation moves at once: the harness that runs it stops its work.
  async moved(begin) {
    const s = await begin([text('hi')]), w = await tmux(s), f = await chat(s, w); same((await family(s)).runs, ['iii', 'fake', 'old', 'tmux'], 'who runs on them');
    const now = (conversation) => ({ ...h, conversation }), { session_id } = await s.send({ message: 'Go.' }); await s.end(session_id);
    has(await s.get('harness::accounts::switch_now', now(session_id)), { state: 'unchanged', account: 'default' }, 'of iii'); assert(!f.switched.length, 'it was asked');
    const of = (await s.get('session::create', { harness: 'fake' })).meta.session_id;
    same(await s.get('harness::accounts::switch_now', now(of)), { state: 'moved', account: 'personal', stopped: { answer: true, sub_agents: 1, commands: 2 } }, 'moved');
    same(f.switched, [{ session_id: of, account: { id: 'default', source: 'global' } }], 'asked');
    for (const [code, as] of [['unknown_target', 'unknown_account'], ['busy', 'busy'], ['not_signed_in', 'not_signed_in']]) { f.says = () => no({ code, message: 'No.' }); same((await s.no('harness::accounts::switch_now', now(of))).code, as, code); }
    await s.get('session::set-harness', { session_id: of, harness: 'old' }); same((await s.no('harness::accounts::switch_now', now(of))).code, 'not_supported', 'an old worker');
    same((await s.no('harness::accounts::switch_now', now('s_gone'))).code, 'unknown_target', 'no conversation'); same((await s.no('harness::accounts::switch_now', now(' '))).code, 'invalid_input', 'none named');
    same((await s.no('harness::accounts::switch_now', { harness: 'codex', conversation: of })).code, 'not_supported', 'another family'); return 'moved';
  },
  // The default account changes at once only when nothing but the Chat's own work holds it.
  async now(begin) {
    const s = await begin([]), w = await tmux(s), f = await chat(s, w); await family(s); same(f.lists, 0, 'nothing waits, nobody is asked');
    same((await s.no('harness::accounts::set_default', { ...h, account: 'client', now: true })).code, 'not_signed_in', 'refused');
    w.holds = [terminal]; has(await set(s, 'personal'), { state: 'waiting', waiting_for_sessions: [terminal] }, 'a terminal');
    w.holds = [chats, terminal]; has(await set(s, 'personal'), { state: 'waiting', waiting_for_sessions: [named, terminal] }, 'both');
    same((await family(s)).switch.pending.waiting_for_sessions, [named, terminal], 'in the list');
    f.late = 4000; same((await family(s)).switch.pending.waiting_for_sessions, [chats, terminal], 'who lists late names nothing'); f.late = 0;
    w.holds = [chats]; w.panes = ['%7']; has(await set(s, 'personal'), { state: 'waiting', waiting_for: ['%7'] }, 'a window'); w.panes = [];
    same(f.stops, [], 'nothing stopped'); const asked = w.asked('accounts::global').length;
    has(await set(s, 'personal'), { state: 'switched', default: 'personal' }, 'switched'); same(f.stops, [{ account: 'personal', conversations: ['s_1'] }], 'stopped'); same(w.asked('accounts::global').length, asked + 1, 'asked once');
    w.holds = []; has(await set(s, 'default'), { state: 'switched' }, 'nothing holds it'); same(f.stops.length, 1, 'stops'); return 'switched';
  },
  // Work that began after the stop is not stopped, and a newer choice stays.
  async newer(begin) {
    const s = await begin([]), w = await tmux(s), f = await chat(s, w);
    w.holds = [chats]; f.then = () => { w.holds.push(other); };
    has(await set(s, 'personal'), { state: 'waiting', waiting_for_sessions: [{ ...other, conversation: 's_2', answering: false, sub_agents: 0, commands: 0 }] }, 'new work'); same([f.stops.length, w.asked('accounts::global').length], [1, 1], 'once');
    for (const pending of [{ account: 'client', by: 'person', waiting_for: [], waiting_for_sessions: [terminal], at_ms: 1 }, null]) {
      w.holds = [chats]; w.claude.pending_global = null; f.then = () => { w.claude.pending_global = pending; w.holds = [terminal]; };
      const e = await s.no('harness::accounts::set_default', { ...h, account: 'personal', now: true }); same([e.code, e.default, e.pending], ['replaced', 'default', pending?.account], 'replaced'); same([w.claude.pending_global, w.claude.global], [pending, 'default'], 'left as chosen');
    }
    return 'the newer choice stays';
  },
  // Whose work used how much of an account's week.
  async split(begin) {
    const spent = (model, input) => ({ ...text('ok'), provider: 'claude-code', model: 'claude-code/' + model, usage: { input, output: 0, cache_read: 0, cache_write: 0 } });
    const s = await begin([spent('claude-opus-4-8', 2000000), spent('claude-opus-4-8-20260101', 1000000), { ...spent('m', 9000000), provider: 'p', model: 'm' }]);
    const split = () => s.get('harness::metrics::account-split'); same(await split(), [], 'without tmux');
    const w = await tmux(s), reset = Date.now() + 86400000; await there(s, 'tmux::usage::read', 'tmux::accounts::list'); w.claude.accounts[0].usage.week.resets_at_ms = reset; w.outside = { default: [{ model: 'claude-haiku-4-5', input: 5000000, output: 0, cache_read: 0, cache_write: 0, messages: 3 }] };
    const { project: p } = await s.get('harness::projects::create', { name: 'Acme', color: 'teal', folders: ['/acme'] });
    for (const d of [{ ...claude, options: { metadata: { fs_scope: { root: '/acme' } } } }, claude, { provider: 'p' }]) { const { session_id } = await s.send({ message: 'Go.', ...d }); await s.end(session_id); }
    const parts = async () => { const all = await split(); return [all.map((a) => [a.account, a.week_percent, a.outside_measured]), all[0].segments.map(({ percent, ...x }) => [x, Math.round(percent * 1000) / 1000]), all]; };
    const acme = { kind: 'project', project_id: p.id, name: 'Acme', color: 'teal' };
    await until('both are counted', async () => (await parts())[1].length === 3); let [all, of, raw] = await parts();
    same(all, [['default', 61.5, true], ['personal', 80, false], ['client', 0, false]], 'the accounts'); same(of, [[acme, 30.75], [{ kind: 'no_project' }, 15.375], [{ kind: 'outside' }, 15.375]], 'the week');
    same([raw[0].resets_at_ms, w.asked('usage::claude_outside')[0].since_ms], [reset, reset - 7 * 86400000], 'its start'); return 'ok';
  },
  // A long prompt has a price of its own, and a reset week is empty.
  async week(begin) {
    const spent = (input) => ({ ...text('ok'), provider: 'claude-code', model: 'claude-code/claude-haiku-5-5', usage: { input, output: 0, cache_read: 0, cache_write: 0 } }), reset = Date.now() + 86400000;
    const s = await begin([spent(100000), spent(100001)]), w = await tmux(s); await there(s, 'tmux::usage::read', 'tmux::accounts::list'); const week = w.claude.accounts[0].usage.week = { used_percent: 60, resets_at_ms: reset, reset_since_read: false };
    const { project: p } = await s.get('harness::projects::create', { name: 'Acme', color: 'teal', folders: ['/acme'] });
    for (const d of [{}, { options: { metadata: { fs_scope: { root: '/acme' } } } }]) { const { session_id } = await s.send({ message: 'Go.', ...claude, model: 'claude-haiku-5-5', ...d }); await s.end(session_id); }
    const first = async () => (await s.get('harness::metrics::account-split'))[0]; await until('both are counted', async () => (await first()).segments.length === 2);
    same((await first()).segments.map((x) => [x.kind, Math.round(x.percent * 100) / 100]), [['project', 50], ['no_project', 10]], 'a long prompt costs more'); same((await first()).outside_measured, false, 'outside');
    await s.get('harness::projects::delete', { id: p.id }); same((await first()).segments.map((x) => [x.kind, Math.round(x.percent)]), [['no_project', 60]], 'a deleted project');
    Object.assign(week, { used_percent: 0, resets_at_ms: null, reset_since_read: true }); const gone = await first(); has(gone, { week_percent: 0, segments: [] }, 'reset'); assert(!gone.resets_at_ms, 'the reset');
    w.deaf = true; same((await s.no('harness::metrics::account-split')).code, 'tmux_unavailable', 'deaf'); return 'counted';
  },
}, 47310);
