// Many writers of one SQLite file at a time: each hears what became of its own write, and what it hears is what the file has.
//   node writers.mjs <engine> <db>
import { registerWorker } from '../../../tests/e2e/workers/harness/node_modules/iii-sdk/dist/index.mjs';
const iii = registerWorker(process.argv[2]), db = process.argv[3];
const ask = (f, p) => iii.call({ function_id: 'database::' + f, payload: { db, ...p } });
const put = (sql, params = []) => ask('execute', { sql, params }).then(r => ({ ok: r }), e => ({ no: String(e.message ?? e) }));
const rows = async sql => (await ask('query', { sql })).rows;
const same = (what, a, b) => { const ok = JSON.stringify(a) === JSON.stringify(b); console.log(ok ? 'PASS' : 'FAIL', what, ok ? '' : JSON.stringify([a, b])); if (!ok) process.exitCode = 1; };
for (const t of ['wc', 'wp', 'w']) await put(`DROP TABLE IF EXISTS ${t}`);
await put('CREATE TABLE w (id INTEGER PRIMARY KEY, n INT CHECK (n >= 0), j JSON)');
let all = await Promise.all([...Array(200)].map((_, i) => put('INSERT INTO w (id, n, j) VALUES (?, ?, ?)', [i % 150, i % 10 === 9 ? -1 : i, '{"a":1}'])));
const good = all.filter(a => a.ok);
same('each that worked is there', (await rows('SELECT count(*) AS c FROM w'))[0].c, good.length);
same('one of two with a key, and none that a CHECK refuses', good.length, 135);
same('each id is its own', all.every((a, i) => !a.ok || (a.ok.last_insert_id ?? '0') === String(i % 150)), true);
same('a refusal says why', all.filter(a => a.no).every(a => /UNIQUE|CHECK/.test(a.no)), true);
all = await Promise.all([...Array(60)].map((_, i) => i % 20 === 7 ? put('INSERT OR ROLLBACK INTO w (id, n) VALUES (1, 1)') : put('UPDATE w SET n = n + 1000 WHERE id = ?', [i])));
same('one that ends the transaction takes nothing from the others', [all.filter(a => a.no).length, (await rows('SELECT count(*) AS c FROM w WHERE n >= 1000'))[0].c], [3, all.filter(a => a.ok?.affected_rows === 1).length]);
all = await Promise.all([...Array(40)].map((_, i) => put('UPDATE w SET j = ? WHERE id = ? RETURNING id, j', [`{"b":${i}}`, i])));
same('rows that come back are of their own write', all.every((a, i) => !a.ok.returned_rows.length || a.ok.returned_rows[0].id === i && a.ok.returned_rows[0].j.b === i), true);
await put('CREATE TABLE wp (id INTEGER PRIMARY KEY)'); await put('CREATE TABLE wc (p INT REFERENCES wp(id) DEFERRABLE INITIALLY DEFERRED)');
all = await Promise.all([...Array(40)].map((_, i) => put('INSERT INTO wc VALUES (?)', [i === 5 ? 99 : null])));
const fk = (await rows('PRAGMA foreign_keys'))[0].foreign_keys;
same(`a promise that one breaks at the end is its own (foreign_keys ${fk})`, [all.filter(a => a.no).length, (await rows('SELECT count(*) AS c FROM wc'))[0].c], fk ? [1, 39] : [0, 40]);
for (const t of ['wc', 'wp', 'w']) await put(`DROP TABLE ${t}`);
process.exit();
