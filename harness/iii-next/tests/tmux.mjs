// A stand-in for the worker `tmux`, as its README describes its Claude Code accounts.
import { readFileSync } from 'node:fs';
import { connect } from './stack.mjs';

const LINK = 'https://claude.example/oauth?state=secret-link';
const no = (code, message) => { throw new Error(code ? JSON.stringify({ code, message }) : message); };

export async function tmux(s) {
  const c = await connect('tmux', s.url); await c.register({ name: 'tmux' });
  const claude = { ...JSON.parse(readFileSync(new URL('../../tests/fixtures/accounts/tmux.accounts.list.json', import.meta.url))), logins: [] };
  const w = { calls: [], deaf: false, busy: false, holds: [], panes: [], c, claude };
  /// What waits goes through once nothing holds it.
  w.settle = () => { const p = w.claude.pending_global; if (!p) return; if (w.holds.length || w.panes.length) Object.assign(p, { waiting_for: w.panes, waiting_for_sessions: w.holds }); else { w.claude.global = p.account; w.claude.pending_global = null; } };
  const row = (id) => w.claude.accounts.find((a) => a.id === id) ?? no(null, `There is no Claude Code account "${id}".`);
  const fns = {
    'accounts::list': () => w.claude,
    'usage::read': () => ({ claude: w.claude, codex: null, generated_at_ms: Date.now() }),
    'usage::claude_outside': (d) => (w.outside?.[d.account] ? { account: d.account, since_ms: d.since_ms, as_of_ms: Date.now(), attributed: 1, by_model: w.outside[d.account] } : no(null, 'It can not be measured.')),
    'sessions::list': () => ({ tmux: { available: true, server_running: false, installable: true }, sessions: [], generated_at_ms: Date.now() }),
    'accounts::add': (d) => {
      if (w.claude.accounts.some((a) => a.name === d.name)) no(null, `There is already an account named "${d.name}".`);
      const a = { ...row('client'), id: d.name.toLowerCase().replaceAll(' ', '-'), name: d.name, color: d.color }; w.claude.accounts.push(a); return { account: a };
    },
    'accounts::update': (d) => { const a = row(d.account); for (const k of ['name', 'color', 'shared']) if (d[k] != null) a[k] = d[k]; return { account: a }; },
    'accounts::remove': (d) => {
      if (d.account === w.claude.global) no(null, 'It is the default account: make another account the default first.');
      if (d.only_if_signed_out && row(d.account).signed_in) no('signed_in', 'It holds a sign-in.');
      row(d.account); w.claude.accounts = w.claude.accounts.filter((a) => a.id !== d.account); return {};
    },
    'accounts::global': (d) => {
      if (!row(d.account).signed_in) no('not_signed_in', `${row(d.account).name} is not signed in.`);
      if (w.busy && !w.holds.length && !w.panes.length) w.panes = ['%7'];
      const waits = w.busy || w.holds.length || w.panes.length; w.claude.pending_global = { account: d.account, by: 'person', waiting_for: w.panes, waiting_for_sessions: w.holds, at_ms: Date.now() };
      if (!waits) w.settle();
      return { global: w.claude.global, state: waits ? 'waiting' : 'switched', following: 2, restarted: [], after_turn: [], waiting_for: w.panes, waiting_for_sessions: w.holds };
    },
    'accounts::rules': (d) => { const { _caller_worker_id, ...set } = d; Object.assign(w.claude.rules, set); return { rules: w.claude.rules }; },
    'accounts::dismiss': () => ({}),
    'accounts::login_start': (d) => {
      const a = row(d.account); w.claude.logins = w.claude.logins.filter((l) => l.account !== d.account);
      const l = { login_id: `login-${w.calls.length}`, account: d.account, state: 'waiting_code', url: LINK, browser: d.browser ?? 'none', expires_at_ms: Date.now() + 600000 };
      w.claude.logins.push(l); const { state, ...told } = l; return { ...told, ...(a.email ? { email: a.email } : {}) };
    },
    'accounts::login_code': (d) => {
      const l = w.claude.logins.find((l) => l.login_id === d.login_id) ?? no('gone', 'This sign-in is over: get a new link.');
      const code = d.secret_code ?? d.code;
      if (!code.includes('#')) no('invalid_code', "That isn't a sign-in code.");
      if (!code.startsWith('demo-ok#')) { const error = { code: 'rejected', message: 'Anthropic did not accept the code.' }; Object.assign(l, { state: 'failed', error }); no(error.code, error.message); }
      Object.assign(row(l.account), { signed_in: true, email: 'ana@team.example', plan: 'team' }); Object.assign(l, { state: 'done', landed_on: l.account });
      return { state: 'done', account: row(l.account) };
    },
    'accounts::login_cancel': (d) => { w.claude.logins = w.claude.logins.filter((l) => l.login_id !== d.login_id); return {}; },
    'panes::account': (d) => (d.account === 'global' ? { state: 'following', account: w.claude.global } : { state: 'moved', account: d.account }),
  };
  const schema = { 'accounts::login_code': ['login_id', 'code', 'secret_code'], 'accounts::remove': ['account', 'delete_files', 'only_if_signed_out'], 'panes::account': ['pane', 'account', 'over_project'] };
  for (const [name, f] of Object.entries(fns)) {
    const fields = schema[name] && { request_format: { type: 'object', properties: Object.fromEntries(schema[name].map((k) => [k, {}])) } };
    await c.fn('tmux::' + name, async (d) => { w.calls.push([name, d]); if (w.deaf) no(null, 'tmux is busy.'); return f(d); }, fields);
  }
  w.asked = (name) => w.calls.filter(([n]) => n === name).map(([, d]) => d);
  return w;
}
