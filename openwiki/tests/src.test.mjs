import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';

// Build a throwaway clone under OPENWIKI_DATA before importing src.mjs (store.mjs
// reads OPENWIKI_DATA at module load to compute repoDir).
const root = await fs.mkdtemp(path.join(os.tmpdir(), 'ow-src-'));
process.env.OPENWIKI_DATA = root;
const wikiId = 'w-test';
const repo = path.join(root, 'repos', wikiId);
await fs.mkdir(path.join(repo, 'src'), { recursive: true });
await fs.writeFile(path.join(repo, 'README.md'), '# Demo\nhello world\n');
await fs.writeFile(path.join(repo, 'src', 'a.ts'), 'export const x = 1;\nexport const y = 2;\nconsole.log(x);\n');

const src = await import('../src/lib/src.mjs');
const store = await import('../src/lib/store.mjs');
const stateCalls = [];
store.setWorker({
  call: async ({ function_id }) => {
    stateCalls.push(function_id);
    return function_id === 'state::list' ? [] : null;
  },
});

test('srcList lists files with metadata', async () => {
  const { files } = await src.srcList(wikiId);
  const paths = files.map((f) => f.path);
  assert.ok(paths.includes('README.md'));
  assert.ok(paths.includes('src/a.ts'));
});

test('srcList honors the subdir filter', async () => {
  const { files } = await src.srcList(wikiId, 'src');
  assert.ok(files.length >= 1);
  assert.ok(files.every((f) => f.path.startsWith('src/')));
});

test('srcRead returns an inclusive line window', async () => {
  const r = await src.srcRead(wikiId, 'src/a.ts', 2, 3);
  assert.equal(r.from, 2);
  assert.equal(r.to, 3);
  assert.match(r.content, /y = 2/);
  assert.ok(r.total_lines >= 3);
});

test('srcRead rejects path traversal', async () => {
  await assert.rejects(() => src.srcRead(wikiId, '../../etc/passwd'), /escapes/);
});

test('srcGrep finds matches with line numbers', async () => {
  const { matches } = await src.srcGrep(wikiId, 'export const');
  assert.ok(matches.length >= 2);
  assert.ok(matches.every((m) => m.line > 0 && m.path && typeof m.text === 'string'));
});

test('invalidateInventory forces a re-walk so new files appear', async () => {
  await src.srcList(wikiId); // populate cache
  await fs.writeFile(path.join(repo, 'NEW.md'), 'new file');
  let { files } = await src.srcList(wikiId);
  assert.equal(
    files.some((f) => f.path === 'NEW.md'),
    false,
  ); // still cached

  src.invalidateInventory(wikiId);
  ({ files } = await src.srcList(wikiId));
  assert.equal(
    files.some((f) => f.path === 'NEW.md'),
    true,
  ); // fresh walk
});

test('an id that is not one folder name is refused, and the other folders keep their files', async () => {
  const other = path.join(root, 'other');
  await fs.mkdir(other);
  await fs.writeFile(path.join(other, 'note.md'), 'a line\n');
  const separators = ['../other', 'x/../../other', `${wikiId}/src`, `${wikiId}/`, '..\\other'];
  const dots = ['.', '..'];
  const absolute = ['/', other];
  const notOneName = ['', `${wikiId}\n`, `${wikiId}\0`, 'a'.repeat(65), 'a'.repeat(5000), undefined, null, 7, [wikiId]];
  for (const id of [...separators, ...dots, ...absolute, ...notOneName]) {
    const refused = { code: 'openwiki/bad_request', message: /not a wiki id/ };
    const label = JSON.stringify(id)?.slice(0, 80);
    assert.throws(() => store.repoDir(id), refused, `repoDir ${label}`);
    await assert.rejects(() => src.srcRead(id, 'note.md'), refused, `read ${label}`);
    await assert.rejects(() => src.srcList(id), refused, `list ${label}`);
    await assert.rejects(() => src.srcGrep(id, 'a line'), refused, `grep ${label}`);
    await assert.rejects(() => src.srcGrep(id, '['), refused, `grep with a pattern that is no regex ${label}`);
    stateCalls.length = 0;
    await assert.rejects(() => store.deleteWiki(id), refused, `delete ${label}`);
    assert.deepEqual(stateCalls, [], `delete ${label} reads or removes nothing in state`);
  }
  assert.equal(await fs.readFile(path.join(other, 'note.md'), 'utf8'), 'a line\n');
  assert.ok((await fs.stat(repo)).isDirectory());
});

test('an ordinary id names its own clone, and deleteWiki removes that clone alone', async () => {
  for (const id of [crypto.randomUUID(), 'w_1', 'W2', 'a'.repeat(64)]) {
    const own = path.join(root, 'repos', id);
    assert.equal(store.repoDir(id), own);
    await fs.mkdir(own);
    await fs.writeFile(path.join(own, 'README.md'), 'own line\n');
    assert.equal((await src.srcRead(id, 'README.md')).content, 'own line\n');
    assert.equal((await src.srcList(id)).files.length, 1);
    assert.equal((await src.srcGrep(id, 'own line')).matches.length, 1);
    await store.deleteWiki(id);
    await assert.rejects(() => fs.stat(own), { code: 'ENOENT' });
    assert.ok((await fs.stat(repo)).isDirectory());
  }
});
