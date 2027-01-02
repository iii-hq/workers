// `database::readPacked` gives what `database::query` gives, for a PostgreSQL and for any other database.
//   node packed.mjs <engine> <db>       after `pnpm install` in ../../../tests/e2e/workers/harness
import { registerWorker } from '../../../tests/e2e/workers/harness/node_modules/iii-sdk/dist/index.mjs';
const iii = registerWorker(process.argv[2]), db = process.argv[3];
const ask = (f, p) => iii.call({ function_id: 'database::' + f, payload: { db, ...p } });
const same = (what, a, b) => { const ok = JSON.stringify(a) === JSON.stringify(b); console.log(ok ? 'PASS' : 'FAIL', what, ok ? '' : JSON.stringify([a, b]).slice(0, 900)); if (!ok) process.exitCode = 1; };
const read = { int: b => ({ 1: () => b.readInt8(), 2: () => b.readInt16BE(), 4: () => b.readInt32BE(), 8: () => String(b.readBigInt64BE()) })[b.length](),
  float: b => b.length === 4 ? Number(b.readFloatBE().toString()) : b.readDoubleBE(), bool: b => b[0] === 1, text: b => b.toString(), bytes: b => b.toString('base64'), json: b => JSON.parse(b) };
async function packed(sql, more = {}) {
  const a = await ask('readPacked', { sql, ...more });
  let all = Buffer.from(a.packed ?? '', 'base64');
  if (a.stream) { const pieces = []; for await (const p of a.stream) pieces.push(p); all = Buffer.concat(pieces) }
  const rows = []; let at = 0;
  while (all[at] === 68) {
    const end = at + 1 + all.readUInt32BE(at + 1), row = {};
    at += 7;
    for (const c of a.columns) { const n = all.readInt32BE(at); at += 4; row[c.name] = n < 0 ? null : read[c.form](all.subarray(at, at += n)); }
    if (at !== end) throw new Error('a row does not end where it says');
    rows.push(row);
  }
  return { rows, whole: all[at] === 90, streamed: !!a.stream, columns: a.columns };
}
const says = p => p.then(() => 'nothing', e => JSON.parse(String(e.message).match(/\{.*\}/s)?.[0] ?? '{}').code ?? String(e.message));
const text = r => JSON.stringify(Object.entries(r).sort());
const both = async (what, sql, more) => { const a = await packed(sql, more), b = await ask('query', { sql, ...more }); same(what, [a.whole, a.rows.length, a.rows.find((r, i) => text(r) !== text(b.rows[i]))], [true, b.rows.length, undefined]); return a; };
const pg = (await ask('health', {})).driver.toLowerCase().startsWith('postgres');
await both('values and NULL', "SELECT 1 AS a, NULL AS b, 'x' AS c, 1.5 AS d");
await both('no rows', 'SELECT 1 AS a WHERE 1 = 0');
await both('with a parameter', pg ? 'SELECT $1::int AS a' : 'SELECT ? AS a', { params: [7] });
same('a write is refused', await says(packed('DELETE FROM nowhere')), await says(ask('query', { sql: 'DELETE FROM nowhere' })));
same('a wrong statement is refused', await says(packed('SELECT nothing_here')), 'DRIVER_ERROR');
if (pg) {
  await both('the types', `SELECT 1::int2 a, 2::int4 b, 9007199254740993::int8 c, 1.5::float4 d, 0.1::float8 e, true f, 'x'::varchar g, 'y'::char(3) h, '\\x00ff'::bytea i, 12.30::numeric j,
    now()::timestamptz(0) - now()::timestamptz(0) k, '2026-01-02'::date l, '{"a": [1, null]}'::jsonb m, '{1,NULL}'::int[] n, '${'0'.repeat(8)}-0000-0000-0000-000000000001'::uuid o, 'é😀' p`);
  const many = "SELECT i AS a, 'text ' || i AS b, CASE WHEN i % 7 = 0 THEN NULL ELSE i * 0.5::float8 END AS c FROM generate_series(1, 50000) i";
  same('many rows are streamed', (await both('many rows', many)).streamed, true);
  await both('many rows with a column that has to be read', many.replace('AS a', 'AS a, i::numeric AS z'));
  const broken = await packed('SELECT i, 1 / (40000 - i) AS a FROM generate_series(1, 50000) i');
  same('a query that fails on the way says so', [broken.streamed, broken.whole, broken.rows.length > 0 && broken.rows.length < 50000], [true, false, true]);
  same('a time limit counts', await says(packed('SELECT pg_sleep(5)', { timeout_ms: 300 })), 'QUERY_TIMEOUT');
  // Who stops reading does not keep the connection, and nobody gets what was left on it.
  for (let i = 0; i < 12; i++) { const a = await ask('readPacked', { sql: many.replace('50000', '3000000') }); for await (const _ of a.stream) break; }
  await new Promise(r => setTimeout(r, 1000));
  same('those who leave do not keep their connections', (await ask('query', { sql: "SELECT count(*)::int AS n FROM pg_stat_activity WHERE state <> 'idle' AND query LIKE '%3000000%' AND pid <> pg_backend_pid()" })).rows[0].n, 0);
  await both('and the next one has its own rows', 'SELECT 42 AS a');
  await packed('SELECT pg_advisory_lock(77)');
  same('a lock is free with the answer', (await ask('query', { sql: "SELECT count(*)::int AS n FROM pg_locks WHERE locktype = 'advisory'" })).rows[0].n, 0);
}
process.exit();
