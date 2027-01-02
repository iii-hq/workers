// The accounts that conversations run on. Each scenario is written from the harness README, and passes on today's harness too:
//   HARNESS=<today's harness> node tests/accounts.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, has, there, until, text, connect, sleep } from './stack.mjs';
import { tmux } from './tmux.mjs';

const claude = { model: 'claude-opus-4-8', provider: 'claude-code' };
const ran_on = (d) => d.provider_options?.['claude-code']?.account;
const limited = { error: { code: 'rate_limited', kind: 'rate_limited', retryable: true, message: 'Claude usage limit reached', error_details: { usage_limit: true, window: 'five_hour', resets_at_ms: 4102444800000 } } };
const project = (more) => ({ name: 'Acme', color: 'teal', folders: ['/acme'], ...more });
const acme = { metadata: { fs_scope: { root: '/acme/web' } } };
const pinned = (account_id) => ({ mode: 'pinned', account_id });

run({
  // Which account a turn runs on: the conversation's, else its project's, else the global one.
  async order(begin) {
    const s = await begin([text('1'), text('2'), text('3'), text('4')]), w = await tmux(s);
    const a = await s.send({ ...claude, message: 'One.', options: { provider_options: { 'claude-code': { account: 'nobody', speed: 'fast' } } } });
    has(await s.end(a.session_id), { status: 'completed', account: { id: 'default', source: 'global' } }, 'global');
    same(s.asked[0].provider_options['claude-code'], { account: 'default', speed: 'fast' }, 'a client names no account');
    const { project: p } = await s.get('harness::projects::create', project({ account: pinned('personal') }));
    const b = await s.send({ ...claude, message: 'Two.', options: acme });
    has(await s.end(b.session_id), { account: { id: 'personal', source: 'project' } }, 'project');
    same((await s.get('session::get', b)).meta.metadata.project_id, p.id, 'the folder puts it into the project');
    await s.get('session::patch-meta', { session_id: b.session_id, set: { claude_account: 'global' } });
    await s.send({ ...claude, session_id: b.session_id, message: 'Three.' });
    has(await s.end(b.session_id), { account: { id: 'default', source: 'global' } }, 'global in a pinned project');
    await s.send({ ...claude, model: 'm', provider: 'p', session_id: b.session_id, message: 'Four.' });
    assert(!(await s.end(b.session_id)).account && !ran_on(s.asked[3]), 'another provider has no account');
    assert(w.asked('accounts::list').length >= 3, 'tmux is asked');
    return s.asked.map(ran_on).join();
  },
  async gone(begin) {
    const s = await begin([text('no')]); await tmux(s);
    const { session_id } = await s.send({ ...claude, message: 'Go.', session: { metadata: { claude_account: 'sold' } } }), end = await s.end(session_id);
    has(end, { status: 'failed' }, 'end'); has(end.failure, { code: 'harness.unknown_account', retryable: false }, 'failure'); same(end.failure.details.account, 'sold', 'details');
    const [error] = await s.custom(session_id, 'error'); has(error.data, { code: 'harness.unknown_account', retryable: false }, 'the entry');
    assert(!s.asked.length, 'the model was asked'); return error.data.message;
  },
  async deaf(begin) {
    const s = await begin([text('now')]), w = await tmux(s); w.deaf = true;
    const { session_id } = await s.send({ ...claude, message: 'Go.' }), end = await s.end(session_id);
    has(end.failure, { code: 'harness.accounts_unavailable', retryable: true }, 'failure'); assert(!s.asked.length, 'the model was asked');
    w.deaf = false; const { turn_id } = await s.get('harness::retry', { session_id });
    const again = await s.end(session_id); has(again, { status: 'completed', turn_id, account: { id: 'default', source: 'global' } }, 'retried');
    return 'it can be tried again';
  },
  async alone(begin) {
    const s = await begin([text('yes')]);
    const { session_id } = await s.send({ ...claude, message: 'Go.', session: { metadata: { claude_account: 'personal' } } });
    const end = await s.end(session_id); assert(end.status === 'completed' && !end.account && !ran_on(s.asked[0]), JSON.stringify(end)); return 'without tmux the provider keeps its own sign-in';
  },
  // The limit of an account ends the turn at once, and the same message goes on with another account.
  async limit(begin) {
    const s = await begin([limited, text('done')]); await tmux(s);
    const sent = await s.send({ ...claude, message: 'Go.' }), { session_id } = sent, end = await s.end(session_id);
    const details = { account: 'default', resets_at_ms: 4102444800000, usage_limit: true, window: 'five_hour' };
    has(end.failure, { code: 'llm.usage_limit', retryable: false }, 'failure'); has(end.failure.details, details, 'details');
    const [error] = await s.custom(session_id, 'error'); has(error.data.details, details, 'the entry');
    same(s.asked.length, 1, 'asked'); assert(!(await s.custom(session_id, 'recovery')).length, 'it was tried again');
    await s.get('session::patch-meta', { session_id, set: { claude_account: 'personal' } });
    const { turn_id } = await s.get('harness::retry', { session_id }); assert(turn_id !== sent.turn_id, 'a new turn');
    has(await s.end(session_id), { status: 'completed', account: { id: 'personal', source: 'session' }, result: 'done' }, 'retried');
    same((await s.rows(session_id)).filter((r) => r.role === 'user').length, 1, 'messages of the user');
    same((await s.no('harness::retry', { session_id })).code, 'nothing_to_retry', 'a good turn'); return s.asked.map(ran_on).join();
  },
  async busy(begin) {
    let open; const gate = new Promise((r) => (open = r)), s = await begin([async () => { await gate; return text('ok'); }]);
    same((await s.no('harness::retry', { session_id: 'nobody' })).code, 'nothing_to_retry', 'no turn');
    const { session_id } = await s.send({ message: 'Go.' }); await until('the model', () => s.asked.length);
    const r = await s.no('harness::retry', { session_id }); open(); same(r.code, 'busy', 'a running turn'); return r.message;
  },
  async list(begin) {
    const s = await begin([]), w = await tmux(s); await there(s, 'tmux::accounts::list');
    const all = await s.get('harness::accounts::list', { harness: 'claude-code' }), [f] = all.harnesses;
    same(all.contract, 1, 'contract');
    has(f, { id: 'claude-code', name: 'Claude Code', owner: 'tmux', state: 'ready', multi: true, runs: ['iii', 'tmux'], sign_in: ['paste_code'], default: 'default', runs_as_root: false }, 'family');
    same(f.accounts.map((a) => [a.id, a.state, a.builtin]), [['default', 'ok', true], ['personal', 'at_limit', false], ['client', 'signed_out', false]], 'accounts');
    has(f.accounts[0], { name: 'Studio', color: 'blue', email: 'ana@studio.example', organization: 'Acme Studio', plan: 'max', tier: 'max_20x' }, 'account');
    same(f.accounts[0].usage.windows.map((x) => [x.kind, x.model ?? null, x.used_percent]), [['five_hour', null, 38], ['week', null, 61.5], ['week', 'Opus', 12]], 'usage');
    has(f.can, { add: true, set_default: true, update: true, remove: true, rules: true, usage: true, pin: ['conversation', 'project', 'window'] }, 'can');
    same((await s.get('harness::accounts::list', { harness: 'claude-code' })).harnesses[0].revision, f.revision, 'the same revision');
    w.claude.accounts[1].name = 'Home'; assert((await s.get('harness::accounts::list', { harness: 'claude-code' })).harnesses[0].revision !== f.revision, 'another revision');
    const u = await s.get('harness::accounts::usage::read', { harness: 'claude-code', account: 'personal', refresh: true });
    same(u.harnesses[0].accounts.map((a) => [a.id, a.usage.windows[0].used_percent]), [['personal', 100]], 'usage::read'); has(w.asked('usage::read').at(-1), { refresh: true }, 'asked');
    same((await s.no('harness::accounts::list', { harness: 'nope' })).code, 'unknown_harness', 'nope');
    return f.accounts.map((a) => a.id).join();
  },
  async without(begin) {
    const s = await begin([]), { harnesses: [f] } = await s.get('harness::accounts::list', { harness: 'claude-code' });
    has(f, { id: 'claude-code', state: 'install', sign_in: [], accounts: [] }, 'family'); same((await s.no('harness::accounts::sign_in::start', { harness: 'claude-code', client_ref: 'x' })).code, 'owner_unavailable', 'sign in');
    return f.detail;
  },
  // A person signs in to a subscription from any device: open the link, paste the code.
  async sign_in(begin) {
    const s = await begin([text('hi')]), w = await tmux(s); await there(s, 'tmux::accounts::list', 'tmux::accounts::login_code');
    const ask = { harness: 'claude-code', client_ref: 'phone', make_default: true }, start = await s.get('harness::accounts::sign_in::start', ask);
    has(start, { harness: 'claude-code', new: true, shape: 'paste_code', state: 'waiting', url: 'https://claude.example/oauth?state=secret-link' }, 'start');
    const again = await s.get('harness::accounts::sign_in::start', ask); same([again.login_id, w.asked('accounts::add').length], [start.login_id, 1], 'asked twice');
    const at = { harness: 'claude-code', login_id: start.login_id }, f = (await s.get('harness::accounts::list', { harness: 'claude-code' })).harnesses[0];
    same(f.sign_ins.map((x) => [x.login_id, x.state]), [[start.login_id, 'waiting']], 'the list shows it'); assert(!JSON.stringify(f).includes('secret-link'), 'and not its link');
    has(await s.no('harness::accounts::sign_in::input', { ...at, secret_value: 'nonsense' }), { code: 'invalid_code', retry: 'input' }, 'a wrong code');
    const waits = s.get('harness::accounts::sign_in::status', { ...at, version: (await s.get('harness::accounts::sign_in::status', at)).version, wait_ms: 15000 });
    const done = await s.get('harness::accounts::sign_in::input', { ...at, secret_value: 'demo-ok#state' });
    has(done, { state: 'done', account: start.account }, 'done'); has(done.result, { account: start.account, created: true, default: true, email: 'ana@team.example', plan: 'team' }, 'result');
    assert(['checking', 'done'].includes((await waits).state), 'who waits hears of it'); same(w.claude.global, start.account, 'the default'); assert(w.asked('accounts::login_code').at(-1).secret_code === 'demo-ok#state', 'the code goes masked');
    const { session_id } = await s.send({ ...claude, message: 'Hello.' }); has(await s.end(session_id), { account: { id: start.account, source: 'global' } }, 'the next turn'); return start.account;
  },
  async refused(begin) {
    const s = await begin([]), w = await tmux(s); await there(s, 'tmux::accounts::list', 'tmux::accounts::login_code');
    same((await s.no('harness::accounts::sign_in::start', { harness: 'claude-code' })).code, 'invalid_input', 'a new account needs a client_ref');
    const start = await s.get('harness::accounts::sign_in::start', { harness: 'claude-code', account: 'client' }); has(start, { account: 'client', new: false }, 'start');
    const at = { harness: 'claude-code', login_id: start.login_id };
    has(await s.no('harness::accounts::sign_in::input', { ...at, secret_value: 'bad#state' }), { code: 'rejected', retry: 'new_link' }, 'rejected');
    const over = await s.get('harness::accounts::sign_in::status', at); has(over, { state: 'failed' }, 'over'); has(over.problem, { code: 'rejected', retry: 'new_link' }, 'problem');
    assert(w.claude.accounts.some((a) => a.id === 'client'), 'an account that was there stays');
    same((await s.no('harness::accounts::sign_in::status', { harness: 'claude-code', login_id: 'nobody' })).code, 'gone', 'unknown'); return over.problem.message;
  },
  async cancel(begin) {
    const s = await begin([]), w = await tmux(s); await there(s, 'tmux::accounts::list', 'tmux::accounts::remove');
    const start = await s.get('harness::accounts::sign_in::start', { harness: 'claude-code', client_ref: 'a', name: 'Team' }); same(start.account, 'team', 'named');
    same(await s.get('harness::accounts::sign_in::cancel', { harness: 'claude-code', login_id: start.login_id }), { state: 'cancelled' }, 'cancel');
    await until('the account made for it goes', () => !w.claude.accounts.some((a) => a.id === 'team'), 20000);
    has(w.asked('accounts::remove').at(-1), { account: 'team', only_if_signed_out: true }, 'and only when it holds no sign-in');
    const mine = await s.get('harness::accounts::sign_in::start', { harness: 'claude-code', account: 'client' }); await s.get('harness::accounts::sign_in::cancel', { harness: 'claude-code', login_id: mine.login_id });
    await sleep(5000); assert(w.claude.accounts.some((a) => a.id === 'client'), 'one that was there stays'); return 'cancelled';
  },
  async change(begin) {
    const s = await begin([]), w = await tmux(s), h = { harness: 'claude-code' }; await there(s, 'tmux::accounts::global', 'tmux::accounts::rules', 'tmux::accounts::dismiss', 'tmux::accounts::remove');
    has(await s.get('harness::accounts::set_default', { ...h, account: 'personal' }), { state: 'switched', default: 'personal', following: 2 }, 'switched');
    same((await s.get('harness::accounts::set_default', { ...h, account: 'personal' })).state, 'unchanged', 'again');
    same((await s.no('harness::accounts::set_default', { ...h, account: 'client' })).code, 'not_signed_in', 'signed out'); same((await s.no('harness::accounts::set_default', { ...h, account: 'nope' })).code, 'unknown_account', 'nope');
    w.busy = true; has(await s.get('harness::accounts::set_default', { ...h, account: 'default' }), { state: 'waiting', default: 'personal', waiting_for: ['%7'] }, 'waits');
    same((await s.get('harness::accounts::list', h)).harnesses[0].switch.pending.account, 'default', 'pending');
    has(await s.get('harness::accounts::update', { ...h, account: 'client', name: 'Customer', color: 'pink' }), { id: 'client', name: 'Customer', color: 'pink', state: 'signed_out' }, 'update');
    await s.get('harness::accounts::rules', { ...h, mode: 'auto' }); same(w.claude.rules.mode, 'auto', 'rules'); same(await s.get('harness::accounts::dismiss', { ...h, suggestion: 'x' }), {}, 'dismiss');
    same(await s.get('harness::accounts::remove', { ...h, account: 'client' }), { removed: true }, 'remove'); same(await s.get('harness::accounts::remove', { ...h, account: 'client' }), { removed: false }, 'gone');
    const r = await s.no('harness::accounts::remove', { ...h, account: 'personal' }); same(r.code, 'failed', 'the default one stays'); return r.message;
  },
  async pins(begin) {
    const s = await begin([text('a')]); await tmux(s); const h = { harness: 'claude-code' }; await there(s, 'tmux::panes::account', 'tmux::sessions::list');
    const { project: p } = await s.get('harness::projects::create', project()), { session_id } = await s.send({ message: 'Go.', options: acme }); await s.end(session_id);
    has((await s.get('harness::accounts::pin', { ...h, target: { project: p.id }, account: 'personal' })).effective, { account: 'personal', source: 'project' }, 'project');
    const c = { ...h, target: { conversation: session_id } };
    has((await s.get('harness::accounts::pin', { ...c, account: null })).effective, { account: 'personal', source: 'project' }, 'inherits');
    has((await s.get('harness::accounts::pin', { ...c, account: 'client' })).effective, { account: 'client', source: 'conversation' }, 'its own');
    same((await s.get('session::get', { session_id })).meta.metadata.claude_account, 'client', 'kept'); has((await s.get('harness::accounts::pin', { ...c, account: 'global' })), { account: 'global' }, 'global');
    same((await s.get('harness::accounts::pins', h)).pins.map((x) => [x.target.kind, x.target.name, x.account]), [['project', 'Acme', 'personal']], 'pins');
    same(await s.get('harness::accounts::resolve', { ...h, folder: '/acme/web/src' }), { account: 'personal', project_id: p.id, source: 'project' }, 'resolve'); same((await s.get('harness::accounts::resolve', { ...h, folder: '/acmes' })).account, 'global', 'elsewhere');
    same((await s.no('harness::accounts::pin', { ...h, target: { project: 'prj_no' }, account: 'personal' })).code, 'unknown_target', 'no project'); same((await s.no('harness::accounts::pin', { ...c, account: 'nope' })).code, 'unknown_account', 'no account');
    await s.get('harness::accounts::pin', { ...h, target: { project: p.id }, account: null }); same((await s.get('harness::projects::list', { version: 2 })).projects[0].account, { mode: 'global' }, 'unpinned'); return 'kept where they belong';
  },
  // Who observes hears that something changed, and reads the list again.
  async told(begin) {
    const s = await begin([]), w = await tmux(s), h = { harness: 'claude-code' }, heard = []; await there(s, 'tmux::accounts::list', 'tmux::accounts::login_cancel');
    await s.t.fn('test::told', async (d) => { heard.push(d.output); return {}; }); s.t.raw({ type: 'observe', id: 'told', source: { function_id: 'harness::accounts::on-changed' }, target: { function_id: 'test::told' } }); await sleep(500);
    const start = await s.get('harness::accounts::sign_in::start', { ...h, account: 'client' }); await s.get('harness::accounts::sign_in::cancel', { ...h, login_id: start.login_id });
    const e = await until('the end of it', () => heard.find((x) => x.change === 'sign_in' && x.state === 'cancelled')); has(e, { harness: 'claude-code', account: 'client', login_id: start.login_id }, 'event');
    assert(!JSON.stringify(heard).includes('secret-link'), 'the link stays out'); return e.state;
  },
  // Any other family is held by the worker that describes it, and asked through the same functions.
  async family(begin) {
    const s = await begin([]), c = await connect('provider-openai-codex', s.url), heard = [], P = 'provider::openai-codex::accounts'; await c.register({ name: 'provider-openai-codex' });
    const row = (id, builtin) => ({ id, name: id, color: 'blue', builtin, state: 'ok', usage: null, used_by: { conversations: 0, windows: 0 } });
    const f = { id: 'codex', name: 'Codex', multi: true, sign_in: ['device_code'], runs: ['openai-codex'], can: { add: true, set_default: true, update: true, remove: true, sign_out: false, rules: false, usage: true, pin: ['conversation', 'project'] } };
    const login = { login_id: 'l1', harness: 'codex', account: 'studio', new: false, shape: 'device_code', state: 'waiting', version: 1, expires_at_ms: Date.now() + 60000, url: 'https://codex.example/device', user_code: 'ABCD-EFGH' };
    const fn = (name, answer) => c.fn(`${P}::${name}`, async (d) => { heard.push([name, d]); return answer; });
    await fn('describe', { contract: 1, owner: true, can_own: true, families: [f] });
    await fn('list', { contract: 1, harnesses: [{ ...f, owner: 'provider-openai-codex', state: 'ready', default: 'studio', revision: 7, accounts: [row('default', true), row('studio', false)], sign_ins: [] }] });
    await fn('usage::read', { harnesses: [{ id: 'codex', accounts: [{ id: 'studio', usage: null }] }] }); await fn('sign_in::start', login); await fn('sign_in::status', { ...login, version: 2 });
    await fn('set_default', { state: 'switched', default: 'default', following: 0, restarted: [], after_turn: [], waiting_for: [], waiting_for_sessions: [] });
    await there(s, `${P}::describe`, `${P}::set_default`); const h = { harness: 'codex' };
    const list = await until('the family', async () => (await s.get('harness::accounts::list', {})).harnesses.find((x) => x.id === 'codex' && x.state === 'ready')); has(list, { default: 'studio', owner: 'provider-openai-codex', multi: true }, 'family');
    has(await s.get('harness::accounts::sign_in::start', { ...h, account: 'studio' }), { user_code: 'ABCD-EFGH', url: 'https://codex.example/device' }, 'start'); same((await s.get('harness::accounts::sign_in::status', { ...h, login_id: 'l1' })).version, 2, 'status');
    same((await s.get('harness::accounts::set_default', { ...h, account: 'default' })).state, 'switched', 'default'); has(heard.find(([n]) => n === 'set_default')[1], { account: 'default' }, 'asked');
    same((await s.no('harness::accounts::rules', { ...h, mode: 'auto' })).code, 'not_supported', 'no rules');
    const { project: p } = await s.get('harness::projects::create', project()); has((await s.get('harness::accounts::pin', { ...h, target: { project: p.id }, account: 'default' })).effective, { account: 'default', source: 'project' }, 'pin');
    same((await s.get('harness::projects::list', { version: 2 })).projects[0].accounts, { codex: pinned('default') }, 'kept in the project'); c.close();
    await until('the family is gone with its worker', async () => !(await s.get('harness::accounts::list', {})).harnesses.some((x) => x.id === 'codex' && x.state === 'ready')); return 'codex';
  },
}, 47510);
