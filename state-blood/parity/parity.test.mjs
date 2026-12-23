// The Rust worker in the default namespace and the Blood worker in "blood", on one engine, given
// the same calls.
import assert from 'node:assert/strict'
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'
import { isDeepStrictEqual } from 'node:util'
import { client, exactClient, kv, num, ready, sleep, startBlood, startEngine, startRust, tempDir, waitFor } from './lib.mjs'

const NAMESPACES = { rust: 'default', blood: 'blood' }
const START = { rust: startRust, blood: startBlood }

/** What a call gives: its result, or its code and its message. */
const outcome = (calling) => calling.then((result) => ({ result }), ({ code, message }) => ({ code, message }))

/** Runs body with a fresh engine and the named workers, each on its directory and with these settings too. */
async function withWorkers(dirs, body, settings = {}) {
  const engine = await startEngine()
  const sdk = client(engine.url)
  const raw = await exactClient(engine.url)
  const workers = []
  try {
    for (const [kind, dataDir] of Object.entries(dirs)) {
      workers.push(START[kind]({ url: engine.url, dataDir, seed: { ...kv(dataDir), ...settings } }))
      await ready(sdk, NAMESPACES[kind], 20000)
    }
    const one = (kind, fn, payload) => raw.call('state::' + fn, payload, NAMESPACES[kind])
    const both = async (fn, payload) => {
      const [rust, blood] = await Promise.all([one('rust', fn, payload), one('blood', fn, payload)])
      assert.deepStrictEqual(blood, rust, 'state::' + fn + ' ' + JSON.stringify(payload).slice(0, 500))
      return rust
    }
    /** Like one, with the message of an error, and numbers as JS has them. */
    const reply = (kind, fn, payload) => outcome(sdk.call('state::' + fn, payload, NAMESPACES[kind]))
    await body({ one, both, reply, raw, sdk, url: engine.url })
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

const arrival = (id, key, expect, extra) => ({ event: { key, ...extra }, condition_config: { id, expect } })

test('one winner per barrier', () =>
  withWorkers(pair(), async ({ one }) => {
    const names = Array.from({ length: 50 }, (_, i) => 'w' + i)
    for (const kind of ['rust', 'blood']) {
      const replies = await Promise.all(names.map((key, i) => one(kind, 'barrier', arrival('race', key, 50, { i }))))
      const allows = replies.filter(({ result }) => result.decision === 'allow')
      assert.equal(allows.length, 1, kind)
      const all = Object.fromEntries(names.map((key, i) => [key, { i: 'int ' + i, key }]))
      assert.deepEqual(allows[0].result.payload, { results: all }, kind)
    }
  }))

test('one winner per swap', () =>
  withWorkers(pair(), async ({ one }) => {
    const at = { scope: 's', key: 'k' }
    for (const kind of ['rust', 'blood']) {
      const replies = await Promise.all(Array.from({ length: 50 }, (_, i) => one(kind, 'compare-and-set', { ...at, value: i })))
      assert.equal(replies.filter(({ result }) => result.swapped).length, 1, kind)
      const winner = replies.findIndex(({ result }) => result.swapped)
      assert.deepEqual(await one(kind, 'get', at), { result: 'int ' + winner }, kind)
    }
  }))

/** The scope file the workers write, for a state that no call can make. */
function scopeFile(values) {
  const text = Buffer.from(JSON.stringify(values))
  const size = Math.ceil(text.length / 4) * 4
  const out = Buffer.alloc(size + 8)
  assert.ok(text.length > 8)
  text.copy(out)
  out.writeUInt32LE((text.length & 0x3f) + 0x80 + (text.length >> 6) * 256, size)
  out.writeUInt32LE(2 ** 32 - size, size + 4)
  return out
}

test('same replies for a damaged barrier state', async () => {
  const states = [
    'not a barrier', 3, 1.5, true, [], [{}], [{}, true], [{}, true, 1], [1], [{}, 1], {}, { x: 1 }, { arrived: 3 },
    { arrived: null }, { arrived: [] }, { complete: 1 }, { complete: null }, { complete: 'x', arrived: 'y' },
    { arrived: { z: 1 } }, { arrived: { z: 1 }, complete: true }, { complete: true }, null,
  ]
  const dirs = pair()
  for (const dir of Object.values(dirs)) {
    mkdirSync(dir)
    writeFileSync(join(dir, 'state_barrier.bin'), scopeFile(Object.fromEntries(states.map((state, i) => ['b' + i, state]))))
  }
  await withWorkers(dirs, async ({ one, reply }) => {
    for (const [i, state] of states.entries()) {
      // Twice: the first call may rewrite the state.
      for (const key of ['a', 'a']) {
        const [rust, blood] = await Promise.all(
          ['rust', 'blood'].map((kind) => reply(kind, 'barrier', arrival('b' + i, key, 2))),
        )
        assert.deepStrictEqual(blood, rust, JSON.stringify(state))
        if (state === 'not a barrier') assert.match(blood.message, /state is unreadable/)
      }
    }
    assert.deepStrictEqual(await one('blood', 'list_groups', {}), await one('rust', 'list_groups', {}))
  })
  // What was written back, and what was left alone.
  assert.ok(readFileSync(join(dirs.blood, 'state_barrier.bin')).equals(readFileSync(join(dirs.rust, 'state_barrier.bin'))))
})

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

/** One arrival at one of a few barriers, so that they fill up, repeat and finish. */
function barrierCall(r) {
  const event = { key: r.pick(['k1', 'k2', 'k3', 'é', 1, num('1.0'), null, ['k1']]), new_value: r.value() }
  const config = {
    id: 'b' + r.pick([1, 2, 3, 4, 5, 6, 7, 8]),
    expect: r.pick([1, 2, 3, 4, ['k1', 'k2'], ['k3', 'é', 'k1'], ['k1', '1.0']]),
    key_from: r.pick([undefined, null, '/key', '/key', '/new_value', '/new_value/a', '/key/0', '']),
    carry: r.pick([undefined, null, '/new_value', '/new_value/0', '/nope', '']),
  }
  return { event, condition_config: config }
}

/** Writes to distinct keys, sent together. Their order in the scope is not fixed, so only the set is compared. */
async function burst(one, both, scope, r) {
  const writes = Array.from({ length: 8 }, (_, i) => ({ scope, key: 'k' + i, value: r.value() }))
  const sorted = async (kind) => {
    await Promise.all(writes.map((write) => one(kind, 'set', write)))
    return (await one(kind, 'list_keys', { scope })).result.keys.sort()
  }
  assert.deepStrictEqual(await sorted('blood'), await sorted('rust'))
  for (const { key } of writes) await both('get', { scope, key })
}

/** What a random script picks its next call from. */
function randomCalls(r) {
  const scope = 'r' + r.pick([1, 2, 3])
  const at = { scope, key: r.pick(['k1', 'k2', 'k3', 'k4', 'k5']) }
  return [
    () => ['set', { ...at, value: r.value() }],
    () => ['update', { ...at, ops: r.ops() }],
    () => ['update', { ...at, ops: r.ops() }],
    () => ['compare-and-set', { ...at, expected: r.pick([undefined, null, r.value()]), value: r.value() }],
    () => ['delete', at],
    () => ['get', at],
    () => ['list', { scope }],
    () => ['list_keys', { scope }],
    () => ['list_groups', {}],
    () => ['barrier', barrierCall(r)],
    () => ['barrier', barrierCall(r)],
  ]
}

test('same replies for random scripts', () =>
  withWorkers(pair(), async ({ one, both }) => {
    for (let seed = 1; seed <= 20; seed++) {
      const r = random(seed)
      for (let i = 0; i < 200; i++) {
        const [fn, payload] = r.pick([...randomCalls(r), () => ['burst', 'burst-' + seed + '-' + i]])()
        const run = fn === 'burst' ? burst(one, both, payload, r) : both(fn, payload)
        await run.catch((error) => {
          error.message = 'seed ' + seed + ', call ' + i + ': ' + error.message
          throw error
        })
      }
    }
  }))

/** Resolves to the events of a worker, a list that grows. Ids and times are left out. */
async function watch(sdk, kind, filters) {
  const events = []
  const seen = ({ status, input, output, caller }) => events.push({ status, input, output, by: caller.function_id, for: caller.parent.worker_name })
  const observer = sdk.observe('state::on-changed', NAMESPACES[kind], seen, filters)
  await waitFor(() => observer.state === 'active', 5000)
  return events
}

test('same events', () =>
  withWorkers(pair(), async ({ reply, sdk }) => {
    const seen = {}
    for (const kind of ['rust', 'blood']) {
      seen[kind] = { all: await watch(sdk, kind), r2: await watch(sdk, kind, { 'input.scope': { $eq: 'r2' } }) }
      const r = random(21)
      let writes = 0
      for (let i = 0; i < 200; i++) {
        const [fn, payload] = r.pick(randomCalls(r))()
        const { result } = await reply(kind, fn, payload)
        if (['set', 'update', 'delete'].includes(fn) || result?.swapped) writes++
        // The Rust worker starts a task for each event, and two of them can change places.
        if (kind === 'rust') await waitFor(() => seen.rust.all.length === writes, 5000)
      }
      await waitFor(() => seen[kind].all.length >= writes, 5000)
      await sleep(200) // an event too many would show here
      assert.equal(seen[kind].all.length, writes, kind)
    }
    assert.deepStrictEqual(seen.blood, seen.rust)
    const { all, r2 } = seen.blood
    assert.deepStrictEqual(r2, all.filter(({ input }) => input.scope === 'r2'))
    assert.deepEqual(new Set(all.map(({ by }) => by)), new Set(['set', 'update', 'delete', 'compare-and-set'].map((name) => 'state::' + name)))
    assert.deepEqual(new Set(all.map((event) => event.input.event_type)), new Set(['state:created', 'state:updated', 'state:deleted']))
    for (const event of all) {
      assert.deepEqual(Object.keys(event.input).sort(), ['event_type', 'key', 'new_value', 'old_value', 'scope', 'type'])
      assert.deepStrictEqual(event.output, event.input)
      assert.equal(event.for, 'state-blood-tests')
    }
  }))

test('no events when they are off', () =>
  withWorkers(pair(), async ({ reply, sdk }) => {
    const seen = { rust: await watch(sdk, 'rust'), blood: await watch(sdk, 'blood') }
    for (const kind of ['rust', 'blood']) assert.ok((await reply(kind, 'set', { scope: 's', key: 'k', value: 1 })).result)
    await sleep(300)
    assert.deepEqual(seen, { rust: [], blood: [] })
  }, { events_enabled: false }))

test('same size limit', () =>
  withWorkers(pair(), async ({ reply, both }) => {
    const values = [
      'ação 😀', '"\\/\b\f\n\r\t\u0000\u001f\u007f\u2028', { 'é"': [], b: null, a: [true, {}] }, num('18446744073709551615'),
      ...['1.0', '-0.0', '2.50', '1e2', '1e15', '1e16', '1e21', '1e-5', '1e-7', '0.1234567890123456789', '5e-324', '1.7976931348623157e308',
        '18446744073709551616'].map(num),
    ]
    for (const [i, value] of values.entries()) {
      const at = { scope: 's', key: 'k' + i }
      let taken = 0
      // The text grows by one byte each time, so each value meets the limit.
      for (let more = 0; more <= 80; more++) {
        const payload = { ...at, value: [value, 'x'.repeat(more)] }
        const [rust, blood] = await Promise.all([reply('rust', 'set', payload), reply('blood', 'set', payload)])
        assert.deepStrictEqual(blood, rust)
        if (rust.result) taken = more + 1
        else assert.match(rust.message, /VALUE_TOO_LARGE: value exceeds the configured max_value_bytes limit of 80$/)
      }
      assert.ok(taken > 0 && taken <= 80, taken + ' of ' + JSON.stringify(value))
      assert.equal((await both('get', at)).result[1].length, taken - 1)
    }
  }, { max_value_bytes: 80 }))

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
      ['barrier', null],
      ['barrier', { condition_config: { id: 'j' } }],
      ['barrier', { condition_config: { id: 'j', expect: '2' } }],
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

/** The functions that both workers have. */
const FUNCTIONS = [
  'on-changed', 'claim-namespace', 'set', 'barrier', 'get', 'delete', 'update', 'list', 'list_keys', 'list_groups', 'compare-and-set', 'on-config-change',
  'ui-content',
]

test('same registrations', () =>
  withWorkers(pair(), async ({ raw }) => {
    const info = async (name, namespace) => {
      const { result, error } = await raw.call('engine::functions::info', { function_id: 'state::' + name, namespace })
      assert.equal(error, undefined, name)
      // These two say which worker it is.
      const { namespace: _, worker_name, ...rest } = result
      return rest
    }
    for (const name of FUNCTIONS) {
      const rust = await info(name, NAMESPACES.rust)
      assert.ok(rust.request_schema && rust.response_schema, name)
      assert.deepStrictEqual(await info(name, NAMESPACES.blood), rust, name)
    }
  }))

test('same observer of the configuration', () =>
  withWorkers(pair(), async ({ sdk }) => {
    const observer = (namespace) =>
      waitFor(async () => {
        const { observers } = await sdk.call('engine::observers::list', {})
        return observers.find(({ function_id, target, state }) =>
          function_id === 'configuration::on-updated' && target.namespace === namespace && state === 'active')
      }, 5000)
    const [rust, blood] = [await observer(NAMESPACES.rust), await observer(NAMESPACES.blood)]
    for (const one of [rust, blood]) {
      // These say which one it is.
      for (const name of ['id', 'created_at_ms']) delete one[name]
      delete one.worker.worker_id
      delete one.target.namespace
    }
    // Each worker of these tests has a configuration entry of its own.
    assert.deepStrictEqual(JSON.parse(JSON.stringify(blood).replace('"state-blood"', '"state"')), rust)
  }))

/** The fields of each function, in the order of the Rust struct. */
const FIELDS = {
  set: ['scope', 'key', 'value'],
  get: ['scope', 'key'],
  delete: ['scope', 'key'],
  update: ['scope', 'key', 'ops'],
  list: ['scope'],
  list_keys: ['scope'],
  list_groups: [],
  'compare-and-set': ['scope', 'key', 'expected', 'value'],
  barrier: ['event', 'condition_config'],
  'claim-namespace': ['functions_prefix', 'scopes'],
  'on-config-change': [],
  'ui-content': ['path'],
}
const GOOD = { functions_prefix: 'state-blood-tests', scopes: ['private'], scope: 's', key: 'k', value: 1, ops: [], expected: 1, path: 'state/page.js', event: { key: 'a' }, condition_config: { id: 'good', expect: 3 } }

/** Inputs of state::update with one op, right after the value 2 is stored. */
const OPS = [
  1, null, 'set', {}, [], { path: 'a' }, { type: 1 }, { type: 0, path: 'a' }, { type: null }, { type: 'push' }, { type: 'Set' },
  { type: 'set' }, { type: 'set', path: null }, { type: 'set', path: ['a'] }, { type: 'set', path: 'a', x: 1 },
  { type: 'merge' }, { type: 'merge', value: 1, path: 1 }, { type: 'merge', value: 1, path: [1] },
  { type: 'merge', value: {}, path: {} }, { type: 'merge', value: null, path: null }, { type: 'append' },
  { type: 'increment' }, { type: 'increment', path: 1, by: 'x' }, { type: 'decrement', path: 'a' }, { type: 'remove' },
  ...['x', 1.5, num('1.0'), num('9223372036854775808'), num('18446744073709551616'), null, true, [], {}].map((by) => ({
    type: 'increment', path: 'a', by,
  })),
  // serde also reads an op from a list, the type first.
  ['set'], ['set', 'a'], ['set', 'a', 1], ['set', 'a', 1, 2], ['set', 'a', 1, 2, 3], ['remove'], ['remove', 'a'], ['remove', 'a', 1],
  ['merge'], ['merge', null], ['merge', null, { m: 1 }], ['merge', 'a', {}, 1], ['append', 'a'], ['append', null, 1],
  ['increment', 'a'], ['increment', 'a', 1], ['increment', 1, 'x'], [1], ['push'], [null],
]

/** Every character that serde's text escapes in a way of its own. */
const ESCAPED = [
  0, 8, 9, 10, 12, 13, 27, 34, 39, 92, 127, 128, 159, 160, 161, 173, 0x300, 0x36f, 0x370, 0x1680, 0x180e, 0x2000, 0x200a,
  0x2010, 0x2027, 0x2028, 0x202a, 0x202f, 0x2030, 0x205f, 0x2060, 0x206f, 0x20d0, 0x3000, 0x3001, 0xe000, 0xf8ff, 0xfe0f,
  0xfeff, 0xfff9, 0xfffd, 0xffff, 0xe0001, 0xe0100, 0x10ffff,
].map((c) => String.fromCodePoint(c))

/** Rules and events that state::barrier refuses, and some it takes. */
function barrierInputs() {
  const event = { key: 'a' }
  const good = { id: 'j', expect: 2 }
  const rules = [
    1, 'x', true, [], ['j'], ['j', 2], ['j', 2, '/key'], ['j', 2, null, null], ['j', 2, null, null, 1], [1, 2], ['j', 'x'], {},
    { id: 'j' }, { expect: 1 }, { id: 1, expect: 1 }, { ...good, extra: 1 },
    ...[0, -1, num('2.0'), num('-0'), 10001, num('18446744073709551615'), num('18446744073709551616'), '2', null, true, {}, [], [1],
      ['a', 1], ['a', 'a'], ['b', 'a\n"é\u0007', 'a\n"é\u0007'], Array.from({ length: 10001 }, (_, i) => 'k' + i)].map((expect) => ({ id: 'j', expect })),
    ...[1, [], {}, true].flatMap((v) => [{ ...good, key_from: v }, { ...good, carry: v }]),
    { carry: 1, expect: 'x', id: 1, key_from: 1 }, { expect: 'x', id: 1 }, { id: 'quote"d', expect: 0 },
  ]
  const events = [null, 1, 'x', [], {}, { key: null }, { key: '' }, { other: 1 }]
  return [
    ...rules.map((condition_config) => ({ event, condition_config })),
    ...events.map((event) => ({ event, condition_config: good })),
    ...['', 'key', '/', '/key/x', '/nope'].map((key_from) => ({ event, condition_config: { id: 'p', expect: 9, key_from } })),
    // The members are read in the order of their names.
    { event: 1, condition_config: 1 },
    { condition_config: null },
    {},
    { condition_config: { id: 'w', expect: ['é\u0001', 'b', 'a'] }, event: { key: 'b' } },
    { condition_config: { id: 'w', expect: ['é\u0001', 'b', 'a'] }, event: { key: 'b' } },
    { condition_config: { id: 'w', expect: ['é\u0001', 'b', 'a'] }, event: { key: 'zz' } },
  ]
}

function badInputs() {
  const inputs = [null, 1, -1, num('1.0'), num('1e300'), num('1e-7'), true, 'x', 'é 😀' + ESCAPED.join(''), [], ['s'], ['s', 'k'],
    ['s', 'k', 'v'], ['s', 'k', null, 1], ['s', 'k', 1, 2, 3], [1], {}]
  const calls = []
  for (const [name, fields] of Object.entries(FIELDS)) {
    const whole = Object.fromEntries(fields.map((field) => [field, GOOD[field]]))
    calls.push(...inputs.map((input) => [name, input]))
    for (const field of fields) {
      const { [field]: _, ...rest } = whole
      calls.push([name, rest])
    }
    for (const field of ['scope', 'key', 'path'].filter((f) => fields.includes(f))) {
      for (const value of [1, [], {}, null]) calls.push([name, { ...whole, [field]: value }])
    }
  }
  const at = { scope: 's', key: 'k' }
  calls.push(
    ['set', { ...at, value: 1, data: 1 }],
    ['set', { key: 1, value: 1, data: 1 }],
    ['set', { ...at, data: null }],
    ['set', { scope: 1, key: 2 }],
    ['set', { ...at, value: 1, extra: 1 }],
    ['compare-and-set', { ...at, expected: null, value: 1 }],
    ['update', { ...at, ops: {} }],
    ['update', { ...at, ops: null }],
    ['update', { ...at, ops: 'x' }],
    // The members are read in the order of their names, so the first bad one is the one reported.
    ['update', { key: 1, ops: 1 }],
    ['update', { scope: 1, ops: 1 }],
    ['update', { scope: 1, key: 'k', ops: [1] }],
    ['update', { ...at, ops: [{ type: 'remove', path: 'a' }, 1] }],
    ['update', ['s', 'k', [['set', '', 3]]]],
    ...[null, 1, 'x', {}, [1], ['a', null], ['a', '']].map((scopes) => ['claim-namespace', { ...GOOD, scopes }]),
    ...[null, 1, '', 'a b', 'é', 'a::b'].map((functions_prefix) => ['claim-namespace', { ...GOOD, functions_prefix }]),
    ...[null, 1, 'w1'].map((_caller_worker_id) => ['claim-namespace', { ...GOOD, _caller_worker_id }]),
    ...['', 'state/other.js', 'é "\n\u0007'].map((path) => ['ui-content', { path }]),
    ['claim-namespace', ['state-blood-tests', ['private'], null]],
    ['claim-namespace', ['state-blood-tests', ['private'], null, 1]],
  )
  calls.push(...barrierInputs().map((input) => ['barrier', input]))
  for (const op of OPS) calls.push(['set', { ...at, value: 2 }], ['update', { ...at, ops: [op] }])
  return calls
}

test('same error texts', () =>
  withWorkers(pair(), async ({ reply }) => {
    const different = []
    for (const [name, input] of badInputs()) {
      const [rust, blood] = [await reply('rust', name, input), await reply('blood', name, input)]
      if (!isDeepStrictEqual(blood, rust)) different.push({ name, input: JSON.stringify(input), rust, blood })
    }
    assert.deepStrictEqual(different, [])

    for (const [input, message] of [
      [{}, 'serialization error: missing field `scope`'],
      [['s'], 'serialization error: invalid length 1, expected struct StateGetInput with 2 elements'],
      [1, 'serialization error: invalid type: integer `1`, expected struct StateGetInput'],
      [{ scope: 1, key: 'k' }, 'serialization error: invalid type: integer `1`, expected a string'],
    ]) {
      assert.deepStrictEqual(await reply('blood', 'get', input), { code: 'invocation_failed', message: 'invocation_failed: ' + message })
    }

    // Not matched: whether these characters print is in Rust's Unicode tables, which we do not copy.
    for (const c of [0x378, 0x483, 0x5b4, 0x600, 0x64e, 0x94d, 0xe34, 0x1d165]) {
      const input = String.fromCodePoint(c)
      const [rust, blood] = [await reply('rust', 'get', input), await reply('blood', 'get', input)]
      assert.equal(blood.code, rust.code)
      assert.match(rust.message, /\\u\{/)
      assert.ok(blood.message.includes('"' + input + '"'), blood.message)
    }
  }))

const LEDGER = '__state_private_namespaces'

/** Runs body with one client per name, when the engine knows them all. */
async function withTenants(url, names, body) {
  const tenants = Object.fromEntries(names.map((name) => [name, client(url, name)]))
  try {
    await waitFor(async () => {
      const { workers } = await tenants[names[0]].call('engine::workers::list', {}, 'default')
      return names.every((name) => workers.some((worker) => worker.name === name))
    }, 5000)
    await body(tenants)
  } finally {
    for (const tenant of Object.values(tenants)) await tenant.close()
  }
}

/** Calls by two tenants: who, the function and its input. */
function tenantCalls() {
  const claim = (who, scopes, functions_prefix = who) => [who, 'state::claim-namespace', { functions_prefix, scopes }]
  const swap = (who, prefix, scope, more) => [who, prefix + '::state::compare-and-set', { scope, key: 'k', value: { b: 1, a: 'é' }, ...more }]
  const read = (who, prefix, verb, scope) => [who, prefix + '::state::' + verb, { scope, key: 'k' }]
  const open = ['set', 'get', 'delete', 'update', 'list', 'list_keys', 'compare-and-set']
  const inputs = [
    null, 1, 'x', [], ['a1'], ['a1', 'k'], ['a1', 'k', 1], ['a1', 'k', 1, 2], ['a1', 'k', 1, 2, true], {}, { scope: 'a1' }, { scope: 'a1', key: 'k' },
    { scope: 1, key: 1 }, { scope: 'b1', key: 1 }, ...[null, 1, 'x', true, false].map((durable) => ({ scope: 'a1', key: 'k', value: 1, durable })),
    { scope: 'a1', key: 'k', data: 1 }, { scope: 'a1', key: 'k', value: 1, extra: 1 }, { scope: 1, durable: 1 },
  ]
  return [
    read('tenant-a', 'tenant-a', 'get', 'a1'),
    ['tenant-a', 'state::set', { scope: 'a1', key: 'before', value: 1 }],
    claim('tenant-a', []),
    read('tenant-a', 'tenant-a', 'get', 'a1'),
    claim('tenant-a', ['a2', 'a1', 'a2']),
    claim('tenant-a', ['a1']),
    claim('tenant-a', []),
    claim('tenant-a', ['a3 "é"', 'a1']),
    claim('tenant-b', ['b1']),
    claim('tenant-b', ['new', 'a1']),
    ['tenant-b', 'state::set', { scope: 'new', key: 'k', value: 1 }],
    claim('tenant-b', ['x'], 'tenant-a'),
    claim('tenant-b', ['x'], 'nobody'),
    claim('tenant-a', ['x'], 'not::valid'),
    claim('tenant-a', ['x'], ''),
    claim('tenant-a', ['x', '']),
    claim('tenant-a', ['x', LEDGER]),
    claim('tenant-a', ['state_barrier']),
    ...['a1', 'b1', 'a3 "é"', LEDGER, 'state_barrier'].flatMap((scope) =>
      open.map((fn) => ['tenant-a', 'state::' + fn, { scope, key: 'k', ops: [], value: 1 }]),
    ),
    ['tenant-a', 'state::list_groups', {}],
    ['tenant-a', 'state::barrier', arrival('own', 'a', 2)],
    ['tenant-a', 'state::barrier', arrival('own', 'b', 2)],
    ['tenant-a', 'state::list_groups', {}],
    read('tenant-a', 'tenant-a', 'get', 'a1'),
    read('tenant-a', 'tenant-a', 'list', 'a1'),
    swap('tenant-a', 'tenant-a', 'a1'),
    swap('tenant-a', 'tenant-a', 'a1'),
    swap('tenant-a', 'tenant-a', 'a1', { expected: { a: 'é', b: 1 }, value: 2 }),
    swap('tenant-a', 'tenant-a', 'a1', { expected: 2, value: null, durable: true }),
    swap('tenant-a', 'tenant-a', 'a1', { expected: 2, durable: true }),
    swap('tenant-b', 'tenant-b', 'b1'),
    ...['get', 'list'].flatMap((verb) => [
      read('tenant-a', 'tenant-a', verb, 'a1'),
      ...['b1', 'new', 'nope', '', LEDGER, 'state_barrier'].map((scope) => read('tenant-a', 'tenant-a', verb, scope)),
      // The rule is about the scopes, not about who calls.
      read('tenant-b', 'tenant-a', verb, 'a1'),
    ]),
    ...['b1', 'new', LEDGER, 'state_barrier'].map((scope) => swap('tenant-a', 'tenant-a', scope, { durable: true })),
    ...['get', 'list', 'compare-and-set'].flatMap((verb) => inputs.map((input) => ['tenant-a', 'tenant-a::state::' + verb, input])),
    ['tenant-a', 'tenant-a::state::set', { scope: 'a1', key: 'k', value: 1 }],
    ['tenant-a', 'state::list_groups', {}],
  ]
}

test('same private namespaces', async () => {
  const dirs = pair()
  await withWorkers(dirs, async ({ raw, sdk, url }) =>
    withTenants(url, ['tenant-a', 'tenant-b'], async (tenants) => {
      const seen = { rust: await watch(sdk, 'rust'), blood: await watch(sdk, 'blood') }
      const run = async (kind, [who, fn, input]) => {
        const got = await outcome(tenants[who].call(fn, input, NAMESPACES[kind]))
        // The engine's text for a function that is not there names the namespace.
        return got.code === 'function_not_found' ? got.code : got
      }
      const codes = new Set()
      for (const call of tenantCalls()) {
        const [rust, blood] = [await run('rust', call), await run('blood', call)]
        assert.deepStrictEqual(blood, rust, JSON.stringify(call))
        codes.add(rust.message?.match(/handler error: ([A-Z_]+):/)?.[1])
      }
      for (const code of ['FORBIDDEN', 'INVALID_PREFIX', 'INVALID_SCOPE', 'RESERVED_SCOPE', 'SCOPE_CONFLICT']) assert.ok(codes.has(code), code)

      for (const verb of ['get', 'list', 'compare-and-set']) {
        const [rust, blood] = await Promise.all(
          Object.values(NAMESPACES).map(async (namespace) => {
            const { result } = await raw.call('engine::functions::info', { function_id: 'tenant-a::state::' + verb, namespace })
            const { namespace: _, worker_name, ...rest } = result
            return rest
          }),
        )
        assert.ok(rust.metadata.internal, verb)
        assert.deepStrictEqual(blood, rust, verb)
      }

      // The writes to private scopes made no event, and this one does.
      await Promise.all(['rust', 'blood'].map((kind) => sdk.call('state::set', { scope: 'open', key: 'last', value: 1 }, NAMESPACES[kind])))
      for (const kind of ['rust', 'blood']) {
        await waitFor(() => seen[kind].some(({ input }) => input.key === 'last'), 5000)
        assert.deepEqual(seen[kind].map(({ input }) => input.scope + '/' + input.key), ['a1/before', 'new/k', 'open/last'], kind)
      }
    }),
  )
  const file = LEDGER + '.bin'
  assert.ok(readFileSync(join(dirs.blood, file)).equals(readFileSync(join(dirs.rust, file))))
})

test('a claim that an observer makes has no owner', () =>
  withWorkers(pair(), async ({ url, sdk }) =>
    withTenants(url, ['tenant-a'], async ({ 'tenant-a': tenant }) => {
      const seen = {}
      for (const [kind, namespace] of Object.entries(NAMESPACES)) {
        const claim = { function_id: 'state::claim-namespace', namespace }
        const ended = []
        const target = 'tests::ended-' + kind
        sdk.iii.registerFunction(target, async ({ error }) => (ended.push(error.message), null))
        const observers = [
          sdk.iii.observe({ ...claim, on: 'complete', capture: ['input', 'output', 'error'] }, target),
          // Its target gets the input of the set, which is a claim too.
          tenant.iii.observe({ function_id: 'state::set', namespace, deliver: 'input' }, claim),
        ]
        await waitFor(() => observers.every(({ state }) => state === 'active'), 5000)
        await tenant.call('state::set', { scope: 'open', key: 'k', value: 1, functions_prefix: 'tenant-a', scopes: ['x'] }, namespace)
        await waitFor(() => ended.length > 0, 5000)
        seen[kind] = { ended, x: await outcome(tenant.call('state::get', { scope: 'x', key: 'k' }, namespace)) }
      }
      assert.deepStrictEqual(seen.blood, seen.rust)
      assert.deepEqual(seen.blood.ended, ['handler error: UNKNOWN_CALLER: the engine did not identify the caller'])
      assert.deepEqual(seen.blood.x, { result: null })
    }),
  ))

test('one winner per scope', () =>
  withWorkers(pair(), async ({ url }) =>
    withTenants(url, ['tenant-a', 'tenant-b'], async (tenants) => {
      for (const [kind, namespace] of Object.entries(NAMESPACES)) {
        for (let i = 0; i < 10; i++) {
          const replies = await Promise.all(
            Object.entries(tenants).map(([name, tenant]) =>
              outcome(tenant.call('state::claim-namespace', { functions_prefix: name, scopes: ['race' + i] }, namespace)),
            ),
          )
          assert.equal(replies.filter(({ result }) => result?.claimed).length, 1, kind)
          assert.match(replies.find(({ message }) => message).message, /SCOPE_CONFLICT: scope `race\d` is already claimed by namespace/, kind)
        }
      }
    }),
  ))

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
