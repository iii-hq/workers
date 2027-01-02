// Replaces the harness in the middle of a turn, on a real engine with the real queue, state, session-manager and context-manager.
//   node tests/swap.mjs <engine> <bin dir of the workers> [moment ..]
import { spawn } from 'node:child_process';
import { mkdtempSync, writeFileSync, createWriteStream } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { connect, sleep } from '../../iii-design/limits/lib.mjs';

const [engine, bins, ...asked] = process.argv.slice(2);
const harness = new URL('../build/harness', import.meta.url).pathname;
const moments = asked.length ? asked : ['model', 'call', 'stop', 'kill'];
const assert = (ok, what) => { if (!ok) throw new Error(what); };
const until = async (what, f, ms = 15000) => { for (const t = Date.now(); Date.now() - t < ms; await sleep(30)) { const v = await f(); if (v) return v; } throw new Error('never: ' + what); };

async function run(moment, port) {
  const dir = mkdtempSync(join(tmpdir(), 'swap-')), url = `ws://127.0.0.1:${port}`, procs = [];
  const start = (name, bin, args, env = {}) => {
    const p = spawn(bin, args, { cwd: dir, env: { PATH: process.env.PATH, HOME: dir, III_URL: url, III_TELEMETRY_ENABLED: 'false', ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
    const log = createWriteStream(join(dir, name + '.log')); p.stdout.pipe(log); p.stderr.pipe(log); procs.push(p); return p;
  };
  try {
    writeFileSync(join(dir, 'engine.yaml'), `workers:\n  - name: iii-worker-manager\n    config: { host: 127.0.0.1, port: ${port} }\n  - name: configuration\n    config: { adapter: { name: fs, config: { directory: ${dir}/configuration } } }\n`);
    start('engine', engine, ['--config', 'engine.yaml']);
    const t = await until('the engine', () => connect('test', url).catch(() => null));
    await t.register({ name: 'test' });
    for (const w of ['queue', 'state', 'session-manager', 'context-manager']) start(w, join(bins, w), ['--url', url]);

    // The model wants one call, and then says "done". It and the function answer when the test lets them.
    const gate = {}, open = {}; for (const g of ['model', 'call']) gate[g] = new Promise((r) => (open[g] = r));
    const seen = { model: [], call: 0, over: [] };
    await t.fn('router::chat', async (d) => {
      seen.model.push(d);
      const first = seen.model.length === 1;
      if (first) await gate.model;
      const content = first ? [{ type: 'function_call', id: 'c1', function_id: 'test::slow', arguments: {} }] : [{ type: 'text', text: 'done' }];
      const message = { role: 'assistant', content, stop_reason: first ? 'function_call' : 'end', model: 'm', provider: 'p', timestamp: Date.now() };
      const w = d.writer_ref, ws = new WebSocket(`${url}/ws/channels/${w.channel_id}?key=${w.access_key}&dir=write`);
      await new Promise((r) => (ws.onopen = r)); ws.send(JSON.stringify({ type: 'done', message })); await sleep(50); ws.close();
      return { ok: true };
    });
    await t.fn('router::models::get', async () => ({ model: { id: 'm', provider: 'p', context_window: 200000, max_output_tokens: 8000, capabilities: ['tools', 'streaming'] } }));
    await t.fn('router::abort', async () => ({ aborted: false }));
    await t.fn('test::slow', async () => { seen.call++; await gate.call; return { content: [{ type: 'text', text: 'slept' }] }; });
    await t.fn('test::over', async (d) => { seen.over.push(d); return {}; });

    const old = start('harness-1', harness, ['--url', url]);
    const answers = async (id, d) => { const r = await t.call(id, d); return r.error ? null : r.result ?? true; };
    await until('the harness', () => answers('harness::status', { session_id: 'none' }));
    await until('the context-manager', async () => (await t.call('engine::functions::info', { function_ids: ['context::assemble', 'session::append', 'state::compare-and-set'] })).result?.functions.every((f) => !f.error));
    t.raw({ type: 'observe', id: 'over', function_id: 'harness::on-turn-completed', to: 'test::over', observer: { id: 'over', function_id: 'harness::on-turn-completed', to: 'test::over' } });
    const sent = await t.call('harness::send', { message: 'Go.', model: 'm', options: { functions: { allow: ['test::slow'], expose: 'native' } } });
    assert(sent.result, JSON.stringify(sent.error)); const { session_id } = sent.result;

    await until('the model is asked', () => seen.model.length === 1);
    if (moment !== 'model') { open.model(); await until('the call runs', () => seen.call === 1); }
    // The new one starts beside the old one and takes the name; the old one goes on with what it runs.
    const o = await t.call('engine::workers::handover', { action: 'open', name: 'harness' }); assert(o.result, JSON.stringify(o.error));
    const fresh = start('harness-2', harness, ['--url', url]);
    const moved = t.call('engine::workers::handover', { action: 'complete', handover_id: o.result.handover_id, drain_timeout_ms: 20000 }, {}, 30000);
    await until('the new harness has the name', async () => (await t.call('engine::workers::list', {})).result && /listening|functions/.test('functions') && (await answers('harness::status', { session_id })));
    await sleep(700);
    if (moment === 'stop') await t.call('harness::stop', { session_id });
    if (moment === 'kill') old.kill('SIGKILL');
    if (moment !== 'kill' && moment !== 'stop') {
      const more = await t.call('harness::send', { session_id, message: 'And this.' });
      assert(more.result?.queued, 'a message in the middle of the turn waits: ' + JSON.stringify(more));
    }
    if (moment === 'stop') await until('the stopped turn is over', async () => (await answers('harness::status', { session_id }))?.status === 'cancelled');
    if (moment === 'kill') { await sleep(300); }
    open.model(); open.call();
    const m = await moved; assert(m.result || moment === 'kill', 'handover: ' + JSON.stringify(m.error));
    if (moment !== 'kill') old.kill('SIGTERM');

    const end = await until('the turn is over', async () => { const s = await answers('harness::status', { session_id, verbose: true }); return s && !['running', 'awaiting_functions'].includes(s.status) && s; }, 50000);
    const rows = (await t.call('session::messages', { session_id })).result.messages.map((r) => r.message).filter(Boolean);
    const results = rows.filter((r) => r.role === 'function_result'), roles = rows.map((r) => r.role).join(' ');
    assert(seen.call === 1, `the function ran ${seen.call} times`);
    assert(results.length === 1, `${results.length} results: ${roles}`);
    if (moment === 'stop') assert(end.status === 'cancelled' && results[0].is_error, JSON.stringify(end));
    else {
      assert(end.status === 'completed' && end.result === 'done', JSON.stringify(end));
      assert(!!results[0].is_error === (moment === 'kill'), JSON.stringify(results[0]));
      assert(moment === 'kill' || rows.filter((r) => r.role === 'user').length === 2, roles);
      assert(seen.model.length === 2, `the model was asked ${seen.model.length} times`);
    }
    assert(fresh.exitCode === null, 'the new harness ended');
    console.log(`ok    ${moment}: ${roles}`);
    return true;
  } catch (e) { console.log(`FAIL  ${moment}: ${e.message}\n      logs: ${dir}`); return false; }
  finally { for (const p of procs.reverse()) p.kill('SIGKILL'); }
}
const ok = await Promise.all(moments.map((m, i) => run(m, 49410 + i)));
process.exit(ok.every(Boolean) ? 0 : 1);
