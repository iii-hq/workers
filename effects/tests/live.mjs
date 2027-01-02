// Asks the worker on a real engine: node tests/live.mjs <engine>
import { spawn } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import assert from 'node:assert/strict';
import { connect, sleep } from '../../harness/iii-design/limits/lib.mjs';

const dir = mkdtempSync(join(tmpdir(), 'effects-')), port = 49480, url = `ws://127.0.0.1:${port}`, procs = [];
const start = (bin, args) => procs.push(spawn(bin, args, { cwd: dir, env: { ...process.env, III_URL: url, III_TELEMETRY_ENABLED: 'false' }, stdio: 'ignore' }));
const until = async (f) => { for (let i = 0; i < 200; i++, await sleep(50)) { const v = await f(); if (v) return v; } throw new Error('never'); };
let code = 1;
try {
  writeFileSync(join(dir, 'engine.yaml'), `workers:\n  - name: iii-worker-manager\n    config: { host: 127.0.0.1, port: ${port} }\n`);
  start(process.argv[2], ['--config', 'engine.yaml']);
  const shop = await until(() => connect('shop', url).catch(() => null)); await shop.register({ name: 'shop' });
  start(new URL('../build/effects', import.meta.url).pathname, ['--url', url]);
  const earned_by = { tool: 'iiic', method: 'compiled', language: 'iii', gaps: [] };
  const request = { type: 'object', properties: {} };
  const fn = (c, id, list, laws) => c.fn(id, async () => ({ ok: true }), { request_format: request, effects: { list, laws, earned_by } });
  await fn(shop, 'shop::orders', [{ kind: 'read', name: 'shop:Order' }]);
  await fn(shop, 'shop::stock', [{ kind: 'read', name: 'shop:Stock' }]);
  await fn(shop, 'shop::wipe', [{ kind: 'delete', name: 'shop:Order' }]);
  await fn(shop, 'shop::archive', [{ kind: 'write', name: 'shop:Order' }], ['idempotent']);
  await shop.fn('shop::odd', async () => ({}), { request_format: request });
  const bill = await connect('billing', url); await bill.register({ name: 'billing' });
  await fn(bill, 'billing::month', [{ kind: 'call', function: 'shop::orders' }]);
  bill.raw({ type: 'observe', id: 'o1', source: { function_id: 'shop::wipe' }, target: { function_id: 'billing::month' } });
  const ask = async (id, d) => { const r = await bill.call(id, d); assert(!r.error, JSON.stringify(r.error)); return r.result; };
  await until(async () => !(await bill.call('effects::plan', { calls: [] })).error);

  const who = await ask('effects::dependents', { function_id: 'shop::wipe' });
  const named = (how) => who.dependents.filter((d) => d.how === how).map((d) => d.function_id).sort();
  assert.deepEqual(named('reads'), ['billing::month', 'shop::orders']); // through another function too
  assert.deepEqual(named('changes'), ['shop::archive']);
  assert.deepEqual(named('observes'), ['billing::month']);
  assert.deepEqual(who.unknown.map((u) => u.function_id).filter((id) => /^(shop|billing)::/.test(id)), ['shop::odd']);
  assert.deepEqual((await ask('effects::dependents', { function_id: 'shop::stock' })).dependents, []);

  const limits = [{ name: 'limits', grade: 'self-declared', effects: { read: 'all', write: ['shop:Order'], connects: 'all', io: true } }];
  const other = await ask('effects::instead', { function_id: 'shop::wipe', allowed_effects: limits });
  assert.equal(other.allowed, false);
  assert.deepEqual(other.missing.map((m) => [m.kind, m.name]), [['delete', 'shop:Order']]);
  assert.equal(other.instead[0].function_id, 'shop::archive');
  assert(!other.instead.some((o) => ['shop::stock', 'shop::odd', 'shop::wipe'].includes(o.function_id)));

  const p = await ask('effects::plan', { calls: ['orders', 'stock', 'wipe', 'orders', 'odd', 'archive'].map((n) => ({ function_id: 'shop::' + n })), allowed_effects: limits });
  assert.deepEqual(p.groups, [[0, 1], [2], [3], [4], [5]]);
  assert.deepEqual(p.calls.map((c) => c.repeatable), [true, true, false, true, false, true]);
  assert.deepEqual(p.calls.map((c) => c.allowed), [true, true, false, true, false, true]);
  assert.equal(p.calls[2].refused.code, 'FX_DENIED');
  const t = performance.now(); for (let i = 0; i < 200; i++) await ask('effects::plan', { calls: [{ function_id: 'shop::orders' }, { function_id: 'shop::stock' }] });
  console.log('all answers fit; one plan of 2 calls takes', ((performance.now() - t) / 200).toFixed(2), 'ms');
  code = 0;
} catch (e) { console.error(e); } finally { for (const p of procs.reverse()) p.kill('SIGKILL'); process.exit(code); }
