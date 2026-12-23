// What the worker does with a file that is damaged, that it cannot read, or that it cannot save.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, symlinkSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { after, before, test } from 'node:test'
import { client, ready, startBlood, startEngine, tempDir, waitFor } from './lib.mjs'

let engine, c
const call = (fn, payload) => c.call('state::' + fn, payload, 'blood')

before(async () => {
  engine = await startEngine()
  c = client(engine.url)
})
after(async () => {
  await c?.close()
  await engine?.stop()
})

const LEDGER = '__state_private_namespaces.bin'
const DAMAGED = Buffer.from('this was a scope \xff\x00', 'latin1')
const CAUSE = 'expected a JSON value, found Token.Other at byte 0'
const AS_ROOT = process.getuid() === 0 && 'root can read and write everything'

/** A data folder with these files. */
function folder(files = {}) {
  const dataDir = join(tempDir(), 'data')
  mkdirSync(dataDir)
  for (const [name, content] of Object.entries(files)) writeFileSync(join(dataDir, name), content)
  return dataDir
}

/** All tests share one engine, which keeps the configuration entry of each folder. */
const start = (dataDir, saveMs) => startBlood({ url: engine.url, dataDir, saveMs, configName: basename(dirname(dataDir)).toLowerCase() })

/** Runs body against a worker on this folder and shows the worker's log when it fails. */
async function withWorker(dataDir, body, saveMs) {
  const worker = start(dataDir, saveMs)
  try {
    await ready(c, 'blood')
    await body(worker)
  } catch (error) {
    error.message += '\n--- worker log\n' + worker.logs
    throw error
  } finally {
    await worker.stop()
  }
}

/** A worker must not start on this folder, and must say why. */
async function refuses(dataDir, why) {
  const worker = start(dataDir)
  try {
    await waitFor(() => worker.proc.exitCode !== null, 5000)
  } finally {
    await worker.stop()
  }
  assert.equal(worker.proc.exitCode, 1, worker.logs)
  await logged(worker, why)
}

/** Waits for this in the log: a reply can come before the line that was written first. */
const logged = (worker, what) => waitFor(() => what.test(worker.logs), 2000).catch(() => assert.match(worker.logs, what))

const lines = (worker, about) => worker.logs.split('\n').filter((line) => line.includes(about))

test('a damaged file outlives a write to its scope', async () => {
  const dataDir = folder({ 's.bin': DAMAGED, 's.bin.unreadable': 'an earlier one' })
  await withWorker(dataDir, async (worker) => {
    const file = join(dataDir, 's.bin')
    await logged(worker, /damaged.*\n/)
    assert.deepEqual(lines(worker, 'damaged'), [
      `state-blood: renamed the damaged file ${file} to ${file}.unreadable.2: ${CAUSE}`,
    ])
    assert.deepEqual(await call('list_keys', { scope: 's' }), { keys: [] })
    await call('set', { scope: 's', key: 'k', value: 1 })
  })
  await withWorker(dataDir, async (worker) => {
    assert.equal(await call('get', { scope: 's', key: 'k' }), 1)
    assert.deepEqual(lines(worker, 'damaged'), [])
  })
  assert.deepEqual(readdirSync(dataDir).sort(), ['s.bin', 's.bin.unreadable', 's.bin.unreadable.2'])
  assert.ok(readFileSync(join(dataDir, 's.bin.unreadable.2')).equals(DAMAGED))
  assert.equal(readFileSync(join(dataDir, 's.bin.unreadable'), 'utf8'), 'an earlier one')
})

test('a deep update survives a restart with the rest of its scope', async () => {
  const dataDir = folder()
  const deep = '['.repeat(110) + ']'.repeat(110)
  const keys = ['a', 'b', 'c', 'deep']
  await withWorker(dataDir, async () => {
    for (const key of keys.slice(0, 3)) await call('set', { scope: 's', key, value: { key } })
    // Its reply is too deep for the engine, so nobody gets one.
    const ops = [{ type: 'append', path: Array(32).fill('p'), value: JSON.parse(deep) }]
    call('update', { scope: 's', key: 'deep', ops }).catch(() => {})
    await waitFor(async () => (await call('list_keys', { scope: 's' })).keys.length === 4, 5000)
  })
  const stored = '{"p":'.repeat(32)
  const holdsDeep = () => {
    const text = readFileSync(join(dataDir, 's.bin'), 'latin1')
    return text.includes(stored) && text.includes(deep)
  }
  assert.ok(holdsDeep())
  await withWorker(dataDir, async (worker) => {
    assert.deepEqual(await call('list_keys', { scope: 's' }), { keys })
    for (const key of keys.slice(0, 3)) assert.deepEqual(await call('get', { scope: 's', key }), { key })
    assert.deepEqual(lines(worker, 's.bin'), [])
    await call('set', { scope: 's', key: 'a', value: { key: 'a' } })
  })
  assert.ok(holdsDeep())
  assert.deepEqual(readdirSync(dataDir), ['s.bin'])
})

test('does not start when it cannot read a file', { skip: AS_ROOT }, async () => {
  const locked = folder({ 'bad.bin': DAMAGED, 's.bin': 'kept' })
  chmodSync(join(locked, 's.bin'), 0)
  await refuses(locked, /cannot read .*\/data\/s\.bin: Permission denied/)
  chmodSync(join(locked, 's.bin'), 0o600)
  assert.equal(readFileSync(join(locked, 's.bin'), 'utf8'), 'kept')
  // The start that failed renamed nothing.
  assert.deepEqual(readdirSync(locked).sort(), ['bad.bin', 's.bin'])

  const lost = folder()
  symlinkSync('/nowhere/s.bin', join(lost, 's.bin'))
  await refuses(lost, /cannot read .*\/data\/s\.bin: No such file or directory/)
})

test('does not start when it cannot rename a damaged file', { skip: AS_ROOT }, async () => {
  const dataDir = folder({ 's.bin': DAMAGED })
  chmodSync(dataDir, 0o500)
  try {
    await refuses(dataDir, /cannot rename the damaged file .*\/data\/s\.bin \(expected a JSON value.*\): Permission denied/)
  } finally {
    chmodSync(dataDir, 0o700)
  }
  assert.deepEqual(readdirSync(dataDir), ['s.bin'])
})

test('renames nothing when it cannot know what is private', async () => {
  const dataDir = folder({ 'bad.bin': DAMAGED, [LEDGER]: DAMAGED })
  await refuses(dataDir, /cannot read the private namespaces in .*; the cause: expected a JSON value/)
  assert.deepEqual(readdirSync(dataDir).sort(), [LEDGER, 'bad.bin'])
  for (const file of readdirSync(dataDir)) assert.ok(readFileSync(join(dataDir, file)).equals(DAMAGED))
})

test('skips what is not the file of a scope', async () => {
  const dataDir = folder({ '%ZZ.bin': 'not ours', 'elsewhere': '' })
  await withWorker(dataDir, () => call('set', { scope: 'real', key: 'k', value: 1 }))
  execFileSync('mkfifo', [join(dataDir, 'pipe.bin')])
  mkdirSync(join(dataDir, 'folder.bin'))
  symlinkSync('pipe.bin', join(dataDir, 'to-pipe.bin'))
  symlinkSync('real.bin', join(dataDir, 'to-real.bin'))
  const before = readdirSync(dataDir).sort()
  await withWorker(dataDir, async (worker) => {
    assert.deepEqual(await call('list_groups', {}), { groups: ['real', 'to-real'] })
    await waitFor(() => lines(worker, 'skipped').length === 4, 2000)
    assert.deepEqual(lines(worker, 'skipped').sort(), [
      ['%ZZ', 'its name is not the name of a scope'],
      ['folder', 'it is a directory'],
      ['pipe', 'it is not a regular file'],
      ['to-pipe', 'it is not a regular file'],
    ].map(([name, why]) => `state-blood: skipped ${join(dataDir, name)}.bin: ${why}`))
  })
  assert.deepEqual(readdirSync(dataDir).sort(), before)
})

test('the last save names what is lost', async () => {
  const dataDir = folder()
  const worker = start(dataDir, 60_000)
  try {
    await ready(c, 'blood')
    await call('set', { scope: 'x'.repeat(300), key: 'k', value: 1 })
    worker.proc.kill('SIGTERM')
    const { code } = await worker.exited
    assert.equal(code, 1, worker.logs)
    await logged(worker, /left with/)
    assert.deepEqual(lines(worker, 'left with'), [
      `state-blood: left with 1 scope(s) not saved to ${dataDir}: "${'x'.repeat(80)}…" (File name too long)`,
    ])
  } finally {
    await worker.stop()
  }
})

test('says which scopes it could not save, and why', async () => {
  const dataDir = folder()
  // Such a name is too long for a file.
  const long = (letter) => letter.repeat(300)
  const shown = (letter) => '"' + letter.repeat(80) + '…" (File name too long)'
  const said = (worker, what) => waitFor(() => lines(worker, 'could not save ' + what).length > 0, 5000)
  await withWorker(dataDir, async (worker) => {
    await call('set', { scope: long('a'), key: 'k', value: 1 })
    await call('set', { scope: 'good', key: 'k', value: 1 })
    await said(worker, `1 scope(s) to ${dataDir}: ${shown('a')}; next try within 200 ms`)
    assert.ok(existsSync(join(dataDir, 'good.bin')))
    for (const letter of 'bcdef') await call('set', { scope: long(letter), key: 'k', value: 1 })
    await said(worker, `6 scope(s) to ${dataDir}: ${['a', 'b', 'c'].map(shown).join(', ')} and 3 more; next try within 200 ms`)
  })
  assert.deepEqual(readdirSync(dataDir), ['good.bin'])
})
