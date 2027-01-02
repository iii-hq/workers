// A real engine with the real queue, state, session-manager, context-manager and effects, and a model that says what the test wants.
import { spawn } from 'node:child_process';
import { mkdtempSync, writeFileSync, openSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createServer } from 'node:net';
import { connect, sleep } from '../../iii-design/limits/lib.mjs';
export { connect, sleep };

/// The harness under test. HARNESS names another one: a scenario is written against today's first.
const HARNESS = process.env.HARNESS;
const here = (path) => new URL(path, import.meta.url).pathname;
export const assert = (ok, what) => { if (!ok) throw new Error(what); };
const shown = (v) => JSON.stringify(v, (_, x) => (x && typeof x === 'object' && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort(([a], [b]) => (a < b ? -1 : 1))) : x));
export const same = (a, b, what) => assert(shown(a) === shown(b), `${what}: ${shown(a)}, not ${shown(b)}`);
export const has = (a, b, what) => { for (const [k, v] of Object.entries(b)) same(a?.[k], v, `${what}.${k}`); };
/// The engine lists what was registered a moment later.
export const there = (s, ...ids) => until(ids.join(), async () => (await s.t.call('engine::functions::info', { function_ids: ids })).result?.functions.every((f) => !f.error));
export const until = async (what, f, ms = 15000) => { for (const t = Date.now(); Date.now() - t < ms; await sleep(30)) { const v = await f(); if (v) return v; } throw new Error('never: ' + what); };
export const text = (s) => ({ content: [{ type: 'text', text: s }] });
export const calls = (...all) => ({ content: all.map(([id, function_id, args = {}]) => ({ type: 'function_call', id, function_id, arguments: args })) });

/// `replies[n]` is what the model says to its n-th request: a reply, or a function that gives one. A reply that `fails` ends with an error of that
/// kind, and one that `hangs` stays open until that promise is over.
export async function stack(_, replies) {
  const port = await new Promise((done) => { const x = createServer().listen(0, '127.0.0.1', () => { const { port } = x.address(); x.close(() => done(port)); }); });
  const [engine, bins] = process.argv.slice(2);
  const dir = mkdtempSync(join(tmpdir(), 'harness-')), url = `ws://127.0.0.1:${port}`, procs = [];
  const start = (name, bin, args = ['--url', url]) => {
    const log = openSync(join(dir, name + '.log'), 'w');
    const p = spawn(bin, args, { cwd: dir, env: { PATH: process.env.PATH, HOME: dir, III_URL: url, III_TELEMETRY_ENABLED: 'false' }, stdio: ['ignore', log, log] });
    procs.push(p); return p;
  };
  const s = { dir, url, asked: [], over: [], stop: () => { for (const p of procs.reverse()) p.kill('SIGKILL'); } };
  try {
    writeFileSync(join(dir, 'engine.yaml'), `workers:\n  - name: iii-worker-manager\n    config: { host: 127.0.0.1, port: ${port} }\n  - name: configuration\n    config: { adapter: { name: fs, config: { directory: ${dir}/configuration } } }\n`);
    start('engine', engine, ['--config', 'engine.yaml']);
    const t = s.t = await until('the engine', () => connect('test', url).catch(() => null));
    await t.register({ name: 'test' });
    for (const w of ['queue', 'state', 'session-manager', 'context-manager', 'cron']) start(w, join(bins, w));
    start('effects', here('../../../effects/build/effects'));
    await t.fn('router::models::get', async () => ({ model: { id: 'm', provider: 'p', context_window: 200000, max_output_tokens: 8000, capabilities: ['tools', 'streaming'] } }));
    await t.fn('router::abort', async () => ({ aborted: false }));
    // A model that says no: the same on the stream and in the answer, as the router does.
    const refuse = async (d, error) => {
      const message = { role: 'assistant', content: [], model: 'm', provider: 'p', timestamp: Date.now(), stop_reason: 'error', error_kind: error.kind, error_message: error.message, error_details: error.error_details };
      const w = d.writer_ref, ws = new WebSocket(`${url}/ws/channels/${w.channel_id}?key=${w.access_key}&dir=write`);
      await new Promise((r) => (ws.onopen = r)); ws.send(JSON.stringify({ type: 'error', error: message })); await sleep(30); ws.close();
      return { ok: false, provider: 'p', model: 'm', error };
    };
    await t.fn('router::chat', async (d) => {
      const say = replies[s.asked.push(d) - 1], said = typeof say === 'function' ? await say(d) : say;
      if (said.error) return refuse(d, said.error);
      const stop_reason = said.content.some((b) => b.type === 'function_call') ? 'function_call' : 'end';
      const message = { role: 'assistant', model: 'm', provider: 'p', timestamp: Date.now(), stop_reason, ...said };
      const w = d.writer_ref, ws = new WebSocket(`${url}/ws/channels/${w.channel_id}?key=${w.access_key}&dir=write`);
      await new Promise((r) => (ws.onopen = r)); for (const f of said.frames ?? []) { ws.send(JSON.stringify(f)); await sleep(200); } if (said.hangs) { ws.send(JSON.stringify({ type: 'text_end', partial: message })); await said.hangs; }
      if (said.fails) { ws.send(JSON.stringify({ type: 'error', error: { ...message, stop_reason: 'error', error_kind: said.fails, error_message: 'cut' } })); await sleep(30); ws.close(); return { ok: false, error: { code: said.fails, message: 'cut' } }; }
      ws.send(JSON.stringify({ type: 'done', message })); await sleep(30); ws.close();
      return { ok: true };
    });
    await t.fn('test::over', async (d) => { s.over.push(d); return {}; });
    s.harness = (n) => start('harness-' + n, HARNESS || here('../build/harness'));
    s.ask = async (id, d) => { const r = await t.call(id, d); return r.error ? null : r.result ?? true; };
    /// The real approval gate. Its hooks are there once this is done.
    s.gate = async () => { const p = start('approval-gate', join(bins, 'approval-gate')); await until('the gate', async () => (await s.ask('harness::hooks::list'))?.hooks.filter((h) => h.observers.some((o) => o.target.startsWith('approval::'))).length === 2); return p; };
    /// The real worker for shells and files.
    s.ide = async () => { const p = start('ide', join(bins, 'ide')); await until('the ide', async () => (await t.call('engine::functions::info', { function_ids: ['coder::read-file', 'shell::exec'] })).result?.functions.every((f) => !f.error)); return p; };
    s.old = s.harness(1);
    await until('the harness', () => s.ask('harness::status', { session_id: 'none' }));
    const needs = ['cron::schedules::list', 'context::assemble', 'session::append', 'state::compare-and-set', 'effects::plan'];
    await until('the other workers', async () => (await t.call('engine::functions::info', { function_ids: needs })).result?.functions.every((f) => !f.error));
    t.raw({ type: 'observe', id: 'over', source: { function_id: 'harness::on-turn-completed' }, target: { function_id: 'test::over' } });
    s.send = async (d) => { const r = await t.call('harness::send', { model: 'm', ...d }); assert(r.result, JSON.stringify(r.error)); return r.result; };
    s.end = (session_id) => until('the end of the turn', async () => { const x = await s.ask('harness::status', { session_id, verbose: true }); return x && !['running', 'awaiting_functions'].includes(x.status) && x; }, 50000);
    s.rows = async (session_id) => (await t.call('session::messages', { session_id })).result.messages.map((r) => r.message).filter(Boolean);
    /// What a function answers, and how it refuses: the refusal is one JSON object in the message.
    s.get = async (id, d = {}, ms = 30000) => { const r = await t.call(id, d, {}, ms); assert(!r.error, `${id}: ${JSON.stringify(r.error)}`); return r.result; };
    s.no = async (id, d = {}, ms = 30000) => {
      const r = await t.call(id, d, {}, ms); assert(r.error, `${id} should refuse: ${JSON.stringify(r.result)}`);
      const at = r.error.message.indexOf('{'); try { return JSON.parse(r.error.message.slice(at)); } catch { return { code: r.error.code, message: r.error.message }; }
    };
    s.custom = async (session_id, kind) => (await s.get('session::messages', { session_id, include_custom: true })).messages.map((r) => r.custom).filter((c) => c && (!kind || c.custom_type === kind));
    return s;
  } catch (e) { s.stop(); throw Object.assign(e, { message: `${e.message} (logs: ${dir})` }); }
}
/// Runs tests side by side, each with a stack of its own.
export async function run(tests, port) {
  const only = process.argv.slice(4), chosen = Object.entries(tests).filter(([name]) => !only.length || only.includes(name));
  const ok = await Promise.all(chosen.map(async ([name, t], i) => {
    const box = {};
    try { console.log(`ok    ${name}: ${await t((replies) => stack(port + i, replies).then((s) => (box.s = s)))}`); return true; }
    catch (e) { console.log(`FAIL  ${name}: ${e.message}\n      logs: ${box.s?.dir}`); return false; }
    finally { box.s?.stop(); }
  }));
  process.exit(ok.every(Boolean) ? 0 : 1);
}
