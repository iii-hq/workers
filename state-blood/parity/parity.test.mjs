// The Rust worker in the default namespace and the Blood worker in "blood", on one engine, given
// the same calls.
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'
import { client, exactClient, num, ready, startBlood, startEngine, startRust, tempDir } from './lib.mjs'

const NAMESPACES = { rust: 'default', blood: 'blood' }
const START = { rust: startRust, blood: startBlood }

/** Runs body with a fresh engine and the named workers, each on its directory. */
async function withWorkers(dirs, body) {
  const engine = await startEngine()
  const sdk = client(engine.url)
  const raw = await exactClient(engine.url)
  const workers = []
  try {
    for (const [kind, dataDir] of Object.entries(dirs)) {
      workers.push(START[kind]({ url: engine.url, dataDir }))
      await ready(sdk, NAMESPACES[kind], 20000)
    }
    const one = (kind, fn, payload) => raw.call('state::' + fn, payload, NAMESPACES[kind])
    const both = async (fn, payload) => {
      const [rust, blood] = await Promise.all([one('rust', fn, payload), one('blood', fn, payload)])
      assert.deepStrictEqual(blood, rust, 'state::' + fn + ' ' + JSON.stringify(payload).slice(0, 500))
      return rust
    }
    await body({ one, both })
  } catch (error) {
    error.message += workers.map((w) => '\n--- worker log\n' + w.logs.slice(-2000)).join('')
    throw error
  } finally {
    for (const worker of workers) await worker.stop()
    raw.close()
    await sdk.close()
    await engine.stop()
  }
}
const pair = () => ({ rust: join(tempDir(), 'data'), blood: join(tempDir(), 'data') })

const nested = (depth) => (depth === 1 ? {} : { n: nested(depth - 1) })
const keys = (n) => Object.fromEntries(Array.from({ length: n }, (_, i) => ['k' + i, i]))
const segments = (n) => Array.from({ length: n }, (_, i) => 'p' + i)

/** Every operation at the root, at a field and nested, and one call per error code. */
const UPDATES = [
  [undefined, { type: 'set', path: 'a', value: 1 }],
  [undefined, { type: 'set', path: '' }],
  [undefined, { type: 'increment', path: '', by: 2 }, { type: 'decrement', path: '', by: 5 }],
  [undefined, { type: 'decrement', path: '', by: num('-9223372036854775808') }],
  [undefined, { type: 'append', path: '', value: 'x' }, { type: 'append', value: 'y' }],
  [undefined, { type: 'append', value: { b: 1, a: 2 } }],
  [undefined, { type: 'append', path: ['a', 'b'], value: 'x' }],
  [undefined, { type: 'merge', path: ['a', 'b'], value: { y: 1, x: 2 } }],
  [undefined],
  [{ z: 1, b: { d: 1, c: 2 } }, { type: 'merge', value: { a: null, z: [1] } }, { type: 'remove', path: 'b' }],
  [{ a: 'text' }, { type: 'merge', path: ['a', 'b'], value: { c: 1 } }],
  [5, { type: 'merge', path: 'a', value: { c: 1 } }],
  [5, { type: 'merge', value: { c: 1 } }],
  [{ a: num('1.5'), b: num('1.0'), c: num('1e3') }, ...['a', 'b', 'c'].map((path) => ({ type: 'increment', path, by: 1 }))],
  [{ a: num('0.1') }, { type: 'increment', path: 'a', by: 3 }, { type: 'decrement', path: 'a', by: 7 }],
  [num('9223372036854775807'), { type: 'increment', path: '', by: 1 }],
  [num('18446744073709551615'), { type: 'increment', path: '', by: 1 }],
  [num('-9223372036854775808'), { type: 'decrement', path: '', by: 1 }],
  [num('9223372036854775808'), { type: 'decrement', path: '', by: num('9223372036854775807') }],
  [{ a: [], s: 'é' }, { type: 'append', path: 'a', value: [1] }, { type: 'append', path: 's', value: '😀' }],
  [{ 'a.b': 1, a: { b: 2 } }, { type: 'increment', path: 'a.b', by: 1 }],
  [{}, { type: 'merge', path: segments(33), value: {} }],
  [{}, { type: 'merge', path: ['x'.repeat(257)], value: {} }],
  [{}, { type: 'merge', path: ['é'.repeat(129)], value: {} }],
  [{}, { type: 'merge', path: ['a', ''], value: {} }],
  [{}, { type: 'merge', path: '__proto__', value: {} }],
  [{}, { type: 'merge', value: nested(17) }],
  [{}, { type: 'merge', value: nested(16) }],
  [{}, { type: 'merge', value: keys(1025) }],
  [{}, { type: 'merge', value: keys(1024) }],
  [{}, { type: 'merge', value: JSON.parse('{"__proto__":1}') }],
  [{}, { type: 'merge', value: [1] }],
  [[1], { type: 'set', path: 'a', value: 1 }],
  ['s', { type: 'append', path: 'a', value: 1 }],
  [{ a: 'x' }, { type: 'append', path: 'a', value: 1 }],
  [{ a: true }, { type: 'append', path: 'a', value: 1 }],
  [null, { type: 'increment', path: 'a', by: 1 }],
  [{ a: 'x' }, { type: 'increment', path: 'a', by: 1 }],
  [null, { type: 'decrement', path: 'a', by: 1 }],
  [{ a: [] }, { type: 'decrement', path: 'a', by: 1 }],
  [false, { type: 'remove', path: 'a' }],
  [{}, ...['set', 'append', 'increment', 'decrement', 'remove'].map((type) => ({ type, path: 'constructor', value: 1, by: 1 }))],
]
const RUST_CODES = readFileSync(new URL('../../state/src/update_ops.rs', import.meta.url), 'utf8')
  .match(/const ERR_\w+: &str = "[^"]+"/g)
  .map((line) => line.split('"')[1])

test('same replies for a fixed script', () =>
  withWorkers(pair(), async ({ both }) => {
    assert.equal(RUST_CODES.length, 16)
    const seen = new Set()
    for (const [i, [old, ...ops]] of UPDATES.entries()) {
      const at = { scope: 'updates', key: 'k' + i }
      if (old !== undefined) await both('set', { ...at, value: old })
      const { result } = await both('update', { ...at, ops })
      for (const error of result.errors ?? []) seen.add(error.code)
      await both('get', at)
    }
    assert.deepEqual(RUST_CODES.filter((code) => !seen.has(code)), [])

    const at = { scope: 's', key: 'k' }
    const steps = [
      ['get', at],
      ['delete', at],
      ['list', { scope: 's' }],
      ['list_keys', { scope: 's' }],
      ['set', { ...at, value: { b: 1, a: { d: [1, null], c: 'ação "x" \u0001\n/\\ 😀' } } }],
      ['set', { ...at, data: num('1.0'), ignored: true }],
      ['compare-and-set', { ...at, expected: 1, value: 2 }],
      ['compare-and-set', { ...at, expected: num('1.00'), value: { a: 1, b: num('-0.0') } }],
      ['compare-and-set', { ...at, expected: { b: num('0.0'), a: 1 }, value: null }],
      ['compare-and-set', { ...at, value: 3 }],
      ['compare-and-set', { ...at, value: 4 }],
      ['compare-and-set', { ...at, expected: null, value: 4 }],
      ['compare-and-set', { scope: 's', key: 'new', expected: 1, value: 4 }],
      ['compare-and-set', { scope: 'none', key: 'new', expected: 1, value: 4 }],
      ['set', { scope: 's', key: '', value: num('18446744073709551615') }],
      ['set', { scope: 's', key: 'ß/..', value: num('-9223372036854775808') }],
      ['set', { scope: 's', key: 'wide', value: num('18446744073709551616') }],
      ['set', { scope: 's', key: 'tiny', value: num('5e-324') }],
      ['set', { scope: 's', key: 'long', value: num('0.1234567890123456789') }],
      ['list', { scope: 's' }],
      ['list_keys', { scope: 's' }],
      ['delete', at],
      ['set', { ...at, value: 'last' }],
      ['list_keys', { scope: 's' }],
      ['set', { scope: '', key: 'k', value: 1 }],
      ['delete', { scope: '', key: 'k' }],
      ['list_groups', {}],
    ]
    for (const [fn, payload] of steps) await both(fn, payload)
  }))

test('same replies for deep values', () =>
  withWorkers(pair(), async ({ both }) => {
    for (const depth of [20, 60, 100, 110, 120, 124]) {
      await both('set', { scope: 'deep', key: 'k' + depth, value: nested(depth) })
      await both('get', { scope: 'deep', key: 'k' + depth })
    }
  }))

/** mulberry32: the same seed gives the same script. */
function random(seed) {
  const next = () => {
    seed = (seed + 0x6d2b79f5) | 0
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
  const pick = (list) => list[Math.floor(next() * list.length)]
  const field = () => pick(['a', 'b', 'c', 'a.b', '', 'é'])
  const value = (depth = 0) => {
    const kind = Math.floor(next() * (depth > 2 ? 5 : 7))
    if (kind === 0) return null
    if (kind === 1) return next() < 0.5
    if (kind === 2) return Math.floor(next() * 7) - 3
    if (kind === 3) return num(pick(['1.0', '2.5', '-0.0', '1e2', '0.1', '9223372036854775807', '18446744073709551615', '-9223372036854775808']))
    if (kind === 4) return pick(['', 'x', 'é', '"\\'])
    const many = Array.from({ length: Math.floor(next() * 4) }, () => value(depth + 1))
    return kind === 5 ? many : Object.fromEntries(many.map((v) => [field(), v]))
  }
  const path = () => pick([undefined, null, '', field(), [], [field()], [field(), field()], ['a', 'b', 'c']])
  const by = () => pick([0, 1, -1, 5, num('9223372036854775807'), num('-9223372036854775808')])
  const op = () => {
    const type = pick(['set', 'merge', 'increment', 'decrement', 'append', 'remove'])
    if (type === 'merge') return { type, path: path(), value: next() < 0.9 ? { [field()]: value(1), [field()]: value(1) } : value() }
    if (type === 'append') return { type, path: path(), value: value() }
    if (type === 'set') return { type, path: field(), value: value() }
    return { type, path: field(), by: by() }
  }
  return { pick, value, ops: () => Array.from({ length: 1 + Math.floor(next() * 4) }, op) }
}

test('same replies for random scripts', () =>
  withWorkers(pair(), async ({ both }) => {
    for (let seed = 1; seed <= 20; seed++) {
      const r = random(seed)
      for (let i = 0; i < 200; i++) {
        const scope = 'r' + r.pick([1, 2, 3])
        const at = { scope, key: r.pick(['k1', 'k2', 'k3', 'k4', 'k5']) }
        const [fn, payload] = r.pick([
          () => ['set', { ...at, value: r.value() }],
          () => ['update', { ...at, ops: r.ops() }],
          () => ['update', { ...at, ops: r.ops() }],
          () => ['compare-and-set', { ...at, expected: r.pick([undefined, null, r.value()]), value: r.value() }],
          () => ['delete', at],
          () => ['get', at],
          () => ['list', { scope }],
          () => ['list_keys', { scope }],
          () => ['list_groups', {}],
        ])()
        await both(fn, payload).catch((error) => {
          error.message = 'seed ' + seed + ', call ' + i + ': ' + error.message
          throw error
        })
      }
    }
  }))

test('both refuse bad input', () =>
  withWorkers(pair(), async ({ both }) => {
    const at = { scope: 's', key: 'k' }
    const bad = [
      ['set', { key: 'k', value: 1 }],
      ['set', { scope: 's', key: 1, value: 1 }],
      ['set', at],
      ['set', { ...at, value: 1, data: 1 }],
      ['set', null],
      ['get', { scope: 's' }],
      ['delete', { scope: null, key: 'k' }],
      ['list', {}],
      ['list_keys', { scope: 5 }],
      ['list_groups', null],
      ['compare-and-set', { ...at, expected: 1 }],
      ['update', at],
      ['update', { ...at, ops: {} }],
      ...[
        { path: 'a' },
        { type: 'push', path: 'a' },
        { type: 'set', value: 1 },
        { type: 'set', path: ['a'], value: 1 },
        { type: 'increment', path: 'a', by: 1.5 },
        { type: 'increment', path: 'a', by: num('1.0') },
        { type: 'increment', path: 'a', by: num('9223372036854775808') },
        { type: 'decrement', path: 'a' },
        { type: 'append', path: 'a' },
        { type: 'merge', path: [1], value: {} },
        { type: 'merge', path: 5, value: {} },
        { type: 'remove' },
      ].map((op) => ['update', { ...at, ops: [op] }]),
    ]
    for (const [fn, payload] of bad) {
      assert.deepEqual(await both(fn, payload), { error: 'invocation_failed' }, fn + ' ' + JSON.stringify(payload))
    }
    assert.deepEqual(await both('list_groups', {}), { result: { groups: [] } })
  }))

/** Writes with one worker, stops it, and reads the same directory with the other. */
async function swap(writer, reader) {
  const dir = join(tempDir(), 'data')
  const names = ['plain', '../a/b', 'ação 50%', 'big']
  let before
  const look = async (kind, one) => {
    const out = [await one(kind, 'list_groups', {})]
    for (const scope of names) out.push(await one(kind, 'list_keys', { scope }), await one(kind, 'list', { scope }))
    return out
  }
  await withWorkers({ [writer]: dir }, async ({ one }) => {
    for (const scope of names) {
      for (const key of ['z', 'a', 'm']) {
        const value = { key, b: num('1.0'), a: [num('18446744073709551615'), num('1e-7'), num('1e21'), null, 'é\u0001"'] }
        await one(writer, 'set', { scope, key, value: scope === 'big' ? key.repeat(100000) : value })
      }
      await one(writer, 'delete', { scope, key: 'a' })
    }
    before = await look(writer, one)
    assert.deepEqual(before[0], { result: { groups: [...names].sort() } })
    assert.deepEqual(before[1], { result: { keys: ['z', 'm'] } })
  })
  await withWorkers({ [reader]: dir }, async ({ one }) => assert.deepStrictEqual(await look(reader, one), before))
}
test('Blood reads what Rust wrote', () => swap('rust', 'blood'))
test('Rust reads what Blood wrote', () => swap('blood', 'rust'))

test('same file bytes', async () => {
  const dirs = pair()
  await withWorkers(dirs, async ({ both }) => {
    const values = [
      1, -5, true, null, '', 'ação 😀 \u007f\u2028', '"\\/\b\f\n\r\t\u0000\u001f', [], {}, [[1], { b: 1, a: 2 }],
      num('18446744073709551615'), num('-9223372036854775808'), 'x'.repeat(70000),
    ]
    for (const [i, value] of values.entries()) {
      // One scope each, so that the files have many different lengths, and one with them all.
      await both('set', { scope: 'v' + i, key: 'k', value })
      await both('set', { scope: 'all', key: 'k' + (99 - i), value })
    }
    for (let n = 0; n < 12; n++) await both('set', { scope: 'n' + n, key: 'k', value: 'x'.repeat(n) })
    await both('set', { scope: '../a b/ção_-.~', key: 'k', value: 1 })
    await both('set', { scope: 'gone', key: 'k', value: 1 })
    await both('delete', { scope: 'gone', key: 'k' })
  })
  const files = readdirSync(dirs.rust).sort()
  assert.equal(files.length, 27)
  assert.deepEqual(readdirSync(dirs.blood).sort(), files)
  for (const file of files) {
    assert.ok(readFileSync(join(dirs.blood, file)).equals(readFileSync(join(dirs.rust, file))), file)
  }
})
