import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import {
  chmodSync, closeSync, constants, existsSync, mkdirSync, openSync, readdirSync, readFileSync, readlinkSync, renameSync, rmdirSync, rmSync, statSync,
  symlinkSync, writeFileSync, writeSync,
} from 'node:fs'
import { once } from 'node:events'
import { createConnection } from 'node:net'
import { tmpdir, userInfo } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { after, before, test } from 'node:test'
import {
  BOTH, childEnv, client, exactClient, freePort, kv, num, ready, sleep, startBlood, startEngine, startFakeEngine, startRelay, startRust, tempDir, waitFor,
} from './lib.mjs'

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

/** The configuration entry of a test, by its folder. All tests share one engine, which keeps the entries. */
const entryOf = (dataDir) => basename(dirname(dataDir)).toLowerCase()

const configuration = (fn, payload) => c.call('configuration::' + fn, payload)

/** Runs body against a fresh worker and shows the worker's log when it fails. */
async function withWorker({ dataDir = join(tempDir(), 'data'), ...options }, body) {
  const worker = startBlood({ url: engine.url, dataDir, configName: entryOf(dataDir), ...options })
  try {
    await ready(c, 'blood')
    await body(worker)
  } catch (error) {
    error.message += '\n--- worker log\n' + worker.logs
    // It may wait for a disk that the test holds.
    worker.proc.kill('SIGKILL')
    throw error
  } finally {
    await worker.stop()
  }
}

test('serves set and get', () =>
  withWorker({}, async () => {
    assert.deepEqual(await call('set', { scope: 's', key: 'k', value: { b: 1, a: 'ação' } }), {
      old_value: null,
      new_value: { b: 1, a: 'ação' },
    })
    assert.deepEqual(await call('get', { scope: 's', key: 'k' }), { b: 1, a: 'ação' })
    await assert.rejects(call('get', { scope: 's' }), { code: 'invocation_failed' })
  }))

test('keeps one connection while idle', () =>
  withWorker({}, async (worker) => {
    await sleep(1000)
    assert.equal(worker.logs.match(/connected to/g).length, 1)
    assert.doesNotMatch(worker.logs, /lost the connection/)
  }))

test('flushes on SIGTERM', async () => {
  const dataDir = join(tempDir(), 'data')
  await withWorker({ dataDir, saveMs: 60000 }, async (worker) => {
    await call('set', { scope: 's', key: 'k', value: 42 })
    assert.equal(existsSync(join(dataDir, 's.bin')), false)
    const from = Date.now()
    assert.deepEqual(await worker.stop('SIGTERM'), { code: 0, signal: null })
    assert.ok(Date.now() - from < 2000)
  })
  await withWorker({ dataDir }, async () => assert.equal(await call('get', { scope: 's', key: 'k' }), 42))
})

test('survives an engine restart', () =>
  withWorker({ saveMs: 60000 }, async (worker) => {
    await call('set', { scope: 's', key: 'k', value: 'kept' })
    await engine.restart()
    await waitFor(async () => (await call('get', { scope: 's', key: 'k' })) === 'kept', 10000)
    assert.equal(worker.proc.exitCode, null)
  }))

test('takes over after a cut connection', async () => {
  const relay = await startRelay(engine.url)
  try {
    await withWorker({ url: relay.url, saveMs: 60000 }, async (worker) => {
      await call('set', { scope: 's', key: 'k', value: 'kept' })
      for (let round = 0; round < 3; round++) {
        relay.cut()
        await waitFor(async () => (await call('get', { scope: 's', key: 'k' })) === 'kept', 10000)
      }
      assert.equal(worker.proc.exitCode, null)
    })
  } finally {
    relay.close()
  }
})

test('delivers a reply that was cut off', async () => {
  const MIB = 1024 * 1024
  const relay = await startRelay(engine.url)
  try {
    await withWorker({ url: relay.url, saveMs: 60000 }, async (worker) => {
      const value = 'x'.repeat(20 * MIB)
      relay.cutAfter(5 * MIB)
      // The engine ends the calls of a worker that leaves, so this caller never sees the reply.
      await assert.rejects(call('set', { scope: 's', key: 'k', value }), { code: 'invocation_stopped' })
      const before = relay.sent()
      await ready(c, 'blood')
      assert.ok(relay.sent() - before > 20 * MIB, 'the reply did not come again')
      assert.ok((await call('get', { scope: 's', key: 'k' })) === value)
      assert.deepEqual(await call('list_keys', { scope: 's' }), { keys: ['k'] })
      assert.equal(worker.logs.match(/connected to/g).length, 2)
      assert.match(worker.logs, /lost the connection: cannot send: /)
      assert.equal(worker.proc.exitCode, null)
    })
  } finally {
    relay.close()
  }
})

/** Runs body against a worker whose engine is the test. */
async function withFakeEngine(body, { answers, ...options } = {}) {
  const fake = await startFakeEngine({ answers })
  const worker = startBlood({ url: fake.url, dataDir: join(tempDir(), 'data'), saveMs: 60000, ...options })
  try {
    await body(fake, await fake.link(0), worker)
  } catch (error) {
    error.message += '\n--- worker log\n' + worker.logs
    // It may wait for a disk that the test holds.
    worker.proc.kill('SIGKILL')
    throw error
  } finally {
    await worker.stop()
    fake.close()
  }
}

test('sends what did not go out between its functions and its announcement', () =>
  withFakeEngine(async (fake, first) => {
    const value = 'x'.repeat(20 * 1024 * 1024)
    const data = { scope: 's', key: 'k' }
    first.send({ type: 'invokefunction', invocation_id: 'i0', function_id: 'state::set', data: { ...data, value } })
    await waitFor(() => first.replies().length === 1, 10000)
    // The worker gets three calls at once, and the engine reads no more. So the first reply stops halfway.
    first.ws.pause()
    first.ws._socket.cork()
    for (const id of ['i1', 'i2']) first.send({ type: 'invokefunction', invocation_id: id, function_id: 'state::get', data })
    first.send({ type: 'invokefunction', invocation_id: 'i3', function_id: 'state::list_keys', data })
    first.ws._socket.uncork()
    await sleep(500)
    // The second attempt stops halfway too.
    fake.failNext()
    first.ws.terminate()
    const { messages, replies } = await fake.link(1)
    assert.deepEqual(messages[0], { type: 'reattach', previous_worker_id: 'w0', reattach_token: 't0' })
    // The same functions as on the first connection, whatever their number.
    const offers = (sent) => sent.filter(({ type }) => type === 'registerfunction').map(({ id }) => id)
    const ids = offers(first.messages)
    assert.ok(ids.length > 0)
    const types = [...ids.map(() => 'registerfunction'), ...Array(3).fill('invocationresult'), 'invokefunction', ...Array(3).fill('observe')]
    assert.deepEqual(messages.slice(1).map(({ type }) => type), types)
    assert.deepEqual(offers(messages), ids)
    assert.deepEqual(replies().map((reply) => reply.invocation_id), ['i1', 'i2', 'i3'])
    assert.ok(replies()[0].result === value && replies()[1].result === value)
    assert.deepEqual(replies()[2].result, { keys: ['k'] })
  }))

test('answers in arrival order', () =>
  withFakeEngine(async (_, link) => {
    const data = { scope: 's', key: 'k' }
    for (let i = 0; i < 200; i++) {
      link.send({ type: 'invokefunction', invocation_id: 'i' + i, function_id: 'state::set', data: { ...data, value: i } })
    }
    link.send({ type: 'invokefunction', invocation_id: 'i200', function_id: 'state::get', data })
    await waitFor(() => link.replies().length === 201, 10000)
    assert.deepEqual(link.replies().map((reply) => reply.invocation_id), Array.from({ length: 201 }, (_, i) => 'i' + i))
    assert.equal(link.replies()[200].result, 199)
  }))

test('says that a reply too long to send matched no observer', () =>
  withFakeEngine(async (_, link) => {
    const data = { scope: 's', key: 'k', value: 'x'.repeat(33 * 1024 * 1024) }
    for (const [id, name] of [['i0', 'compare-and-set'], ['i1', 'set']]) {
      link.send({ type: 'invokefunction', invocation_id: id, function_id: 'state::' + name, data })
    }
    await waitFor(() => link.replies().length === 2, 10000)
    const { error, matched } = link.replies()[1]
    assert.equal(error.code, 'payload_too_large')
    assert.deepEqual(matched, [])
  }))

test('its functions can be observed', async () => {
  const relay = await startRelay(engine.url)
  const events = []
  const set = (value) => call('set', { scope: 's', key: 'k', value })
  let observer
  try {
    await withWorker({ url: relay.url }, async (worker) => {
      observer = c.observe('state::set', 'blood', (event) => events.push(event.input.value))
      await waitFor(() => observer.state === 'active', 5000)
      for (let i = 0; i < 10; i++) await set(i)
      await waitFor(() => events.length >= 10, 5000)
      relay.cut()
      await waitFor(() => worker.logs.match(/connected to/g).length === 2 && observer.state === 'active', 10000)
      await set(10)
      await waitFor(() => events.length >= 11, 5000)
      await sleep(200) // an event too many would show here
      assert.deepEqual(events, Array.from({ length: 11 }, (_, i) => i))
    })
  } finally {
    await observer?.dispose()
    relay.close()
  }
})

/** What an engine says about the observers of a function: one more or one less, and all when it takes the function. */
const observing = (type, name, more) => ({ type, function_id: 'state::' + name, namespace: 'blood', revision: 7, ...more })
const taken = (name, ...ids) => ({ type: 'functionregistered', id: 'state::' + name, namespace: 'blood', revision: 7, observers: ids.map((id) => ({ id })) })

test('calls on-changed before it replies, and only when somebody observes it', () =>
  withFakeEngine(async (_, link) => {
    const from = link.messages.length
    const set = (id) => link.send({
      type: 'invokefunction', invocation_id: id, function_id: 'state::set', data: { scope: 's', key: 'k', value: id },
      caller: { worker_id: 'w', worker_name: 'app' },
    })
    link.send(observing('observeradded', 'set', { observer: { id: 'other' } }))
    set('i0')
    link.send(taken('on-changed', 'o1'))
    set('i1')
    link.send(observing('observerremoved', 'on-changed', { id: 'o1' }))
    set('i2')
    link.send(observing('observeradded', 'on-changed', { observer: { id: 'o2' } }))
    set('i3')
    link.send(taken('on-changed'))
    set('i4')
    await waitFor(() => link.replies().length === 5, 5000)
    const sent = link.messages.slice(from)
    assert.deepEqual(sent.map(({ type, invocation_id, id }) => [type, invocation_id ?? id].join(' ')), [
      'observerack other', 'invocationresult i0', 'observerack o1', 'invokefunction ', 'invocationresult i1', 'invocationresult i2',
      'observerack o2', 'invokefunction ', 'invocationresult i3', 'invocationresult i4',
    ])
    assert.deepEqual(sent[3], {
      type: 'invokefunction', function_id: 'state::on-changed', namespace: 'blood', action: { type: 'void' },
      caller: { function_id: 'state::set', invocation_id: 'i1', parent: { worker_id: 'w', worker_name: 'app' } },
      data: { type: 'state', event_type: 'state:updated', scope: 's', key: 'k', old_value: 'i0', new_value: 'i1' },
    })
  }))

test('keeps the events that did not go out until on-changed has its observers again', () =>
  withFakeEngine(async (fake, first) => {
    const set = (key, value) => first.send({ type: 'invokefunction', invocation_id: key, function_id: 'state::set', data: { scope: 's', key, value } })
    first.send(observing('observeradded', 'on-changed', { observer: { id: 'o1' } }))
    await waitFor(() => first.messages.some(({ type }) => type === 'observerack'), 5000)
    // The engine reads no more, so the first event stops halfway.
    first.ws.pause()
    first.ws._socket.cork()
    set('large', 'x'.repeat(20 * 1024 * 1024))
    set('small', 1)
    first.ws._socket.uncork()
    await sleep(1000)
    first.ws.terminate()
    const { messages, send, replies } = await fake.link(1)
    // First, so that no write comes before the engine said who watches.
    assert.equal(messages.find(({ type }) => type === 'registerfunction').id, 'state::on-changed')
    const events = () =>
      messages.filter(({ type, function_id }) => type === 'invokefunction' && function_id === 'state::on-changed').map(({ data }) => data.key)
    assert.deepEqual(replies().map((reply) => reply.invocation_id), ['large', 'small'])
    send(taken('set', 'o3'))
    send({ type: 'invokefunction', invocation_id: 'i3', function_id: 'state::set', data: { scope: 's', key: 'unwatched', value: 1 } })
    await waitFor(() => replies().length === 3, 5000)
    assert.deepEqual(events(), [])
    send(taken('on-changed', 'o1', 'o2'))
    await waitFor(() => events().length === 2, 10000)
    assert.deepEqual(events(), ['large', 'small'])
    assert.deepEqual(messages.slice(-4, -2).map(({ id }) => id), ['o1', 'o2'])
  }))

test('an event outlives its connection, as with the Rust worker', async () => {
  const MIB = 1024 * 1024
  for (const [start, namespace] of [[startRust, 'default'], [startBlood, 'blood']]) {
    const relay = await startRelay(engine.url)
    const worker = start({ url: relay.url, dataDir: join(tempDir(), 'data'), configName: 'cut-' + namespace })
    const set = (key, value) => c.call('state::set', { scope: 's', key, value }, namespace)
    const keys = []
    let observer
    try {
      await ready(c, namespace)
      observer = c.observe('state::on-changed', namespace, ({ input }) => keys.push(input.key))
      await waitFor(() => observer.state === 'active', 5000)
      relay.cutAfter(MIB)
      await assert.rejects(set('cut', 'x'.repeat(5 * MIB)), { code: 'invocation_stopped' })
      await ready(c, namespace)
      await waitFor(() => keys.length === 1, 5000)
      await set('next', 1)
      await waitFor(() => keys.length >= 2, 5000)
      await sleep(200) // an event too many would show here
      assert.deepEqual(keys, ['cut', 'next'])
    } catch (error) {
      error.message += '\n--- worker log\n' + worker.logs
      throw error
    } finally {
      await observer?.dispose()
      await worker.stop()
      relay.close()
    }
  }
})

test('waits between reconnections', async () => {
  const relay = await startRelay(engine.url)
  try {
    await withWorker({ url: relay.url }, async (worker) => {
      const cutting = setInterval(relay.cut, 20)
      await sleep(1000)
      clearInterval(cutting)
      assert.ok(worker.logs.match(/connected to|cannot connect/g).length <= 2)
      await ready(c, 'blood')
    })
  } finally {
    relay.close()
  }
})

test('waits up to 10 s for the engine to take the connection', async () => {
  const relay = await startRelay(engine.url, 6000)
  const worker = startBlood({ url: relay.url, dataDir: join(tempDir(), 'data'), configName: 'slow' })
  try {
    await waitFor(() => /connected to|cannot connect/.test(worker.logs), 12000)
    assert.doesNotMatch(worker.logs, /cannot connect/)
  } finally {
    await worker.stop()
    relay.close()
  }
})

test('answers after a large value', () =>
  withWorker({}, async () => {
    const big = 'x'.repeat(5 * 1024 * 1024)
    for (const key of ['a', 'b', 'c', 'd']) await call('set', { scope: 'big', key, value: big })
    assert.equal(await call('get', { scope: 'big', key: 'a' }), big)
    assert.ok((await call('list', { scope: 'big' })).join() === [big, big, big, big].join())
    assert.deepEqual(await call('list_keys', { scope: 'big' }), { keys: ['a', 'b', 'c', 'd'] })
  }))

test('replies up to 64 MiB', () =>
  withWorker({ saveMs: 60000 }, async () => {
    const text = (mib) => 'ação '.repeat((mib * 1024 * 1024) / 7)
    const tooLarge = { code: 'payload_too_large', message: /Serialized JSON envelope is \d+ bytes; limit is 67108864 bytes\. / }
    const reply = await call('set', { scope: 's', key: 'k', value: text(20) })
    assert.ok(reply.old_value === null && reply.new_value === text(20))
    for (let i = 0; i < 14; i++) await call('set', { scope: 'big', key: 'k' + i, value: text(5) })
    await assert.rejects(call('list', { scope: 'big' }), tooLarge)
    assert.equal((await call('list_keys', { scope: 'big' })).keys.length, 14)
    // The write stays, as with the Rust worker.
    await call('compare-and-set', { scope: 's', key: 'huge', value: text(40) })
    await assert.rejects(call('set', { scope: 's', key: 'huge', value: text(41) }), tooLarge)
    assert.ok((await call('get', { scope: 's', key: 'huge' })) === text(41))
  }))

test('answers while it saves many scopes', async () => {
  const dataDir = join(tempDir(), 'data')
  const saved = () => (existsSync(dataDir) ? readdirSync(dataDir).filter((file) => file.endsWith('.bin')) : [])
  await withWorker({ dataDir, saveMs: 1000 }, async () => {
    // A busy disk can slow one round down; waiting for the disk at each file slows down all of them.
    const rounds = []
    for (let total = 300; total <= 900; total += 300) {
      for (let i = total - 300; i < total; i++) await call('set', { scope: 's' + i, key: 'k', value: i })
      let worst = 0
      while (saved().length < total) {
        const from = performance.now()
        await call('get', { scope: 's1', key: 'k' })
        worst = Math.max(worst, performance.now() - from)
      }
      rounds.push(Math.round(worst))
    }
    assert.ok(Math.min(...rounds) < 1000, 'the slowest get of each round took ' + rounds + ' ms')
    // Another user must be able to read the files, as with the Rust worker.
    assert.equal(statSync(join(dataDir, 's1.bin')).mode & 0o777, 0o666 & ~process.umask())
    assert.deepEqual(readdirSync(dataDir).filter((file) => !file.endsWith('.bin')), [])
  })
})

test('goes on saving when no call comes', async () => {
  const dataDir = join(tempDir(), 'data')
  await withWorker({ dataDir }, async () => {
    for (let i = 0; i < 100; i++) await call('set', { scope: 's' + i, key: 'k', value: i })
    await waitFor(() => readdirSync(dataDir).filter((file) => file.endsWith('.bin')).length === 100, 3000)
  })
})

test('goes on saving when the engine does not answer', async () => {
  const dataDir = join(tempDir(), 'data')
  const relay = await startRelay(engine.url)
  try {
    await withWorker({ url: relay.url, dataDir, saveMs: 3000 }, async () => {
      for (let i = 0; i < 40; i++) await call('set', { scope: 's' + i, key: 'k', value: i })
      relay.silence()
      // One attempt to connect takes 10 s and can come before the save, but not between two scopes.
      await waitFor(() => readdirSync(dataDir).filter((file) => file.endsWith('.bin')).length === 40, 15000)
      relay.close()
    })
  } finally {
    relay.close()
  }
})

test('connects again while the disk fails', async () => {
  const dataDir = join(tempDir(), 'data')
  const relay = await startRelay(engine.url)
  try {
    // The scopes take longer to fail than the time between two saves.
    await withWorker({ url: relay.url, dataDir, saveMs: 100 }, async (worker) => {
      rmdirSync(dataDir)
      writeFileSync(dataDir, 'not a directory')
      for (let i = 0; i < 300; i++) await call('set', { scope: 's' + i, key: 'k', value: i })
      await waitFor(() => /could not save 300 scope/.test(worker.logs), 5000)
      relay.cut()
      await waitFor(async () => (await call('get', { scope: 's7', key: 'k' })) === 7, 8000)
    })
  } finally {
    relay.close()
  }
})

/** The file of a scope with this JSON, longer than 8 bytes, as src/rkyv.blood describes it. */
function scopeFile(json) {
  const text = Buffer.from(json)
  const start = text.length + (-text.length & 3)
  const file = Buffer.alloc(start + 8)
  text.copy(file)
  file.writeUInt32LE((text.length & 0x3f) + 0x80 + (text.length >>> 6) * 256, start)
  file.writeInt32LE(-start, start + 4)
  return file
}

test('answers while it saves a large scope', async (t) => {
  const record = (id) => ({ active: true, id, name: 'ana', note: 'x'.repeat(50) })
  const shapes = [
    ['30 values of 1 MB', 30, () => 'y'.repeat(1_000_000)],
    ['300,000 records of 110 bytes', 300_000, record],
  ]
  for (const [shape, count, value] of shapes) {
    const dataDir = join(tempDir(), 'data')
    const path = join(dataDir, 'large.bin')
    mkdirSync(dataDir)
    writeFileSync(path, scopeFile(JSON.stringify(Object.fromEntries(Array.from({ length: count }, (_, i) => ['k' + i, value(i)])))))
    const rounds = []
    const saves = []
    let last = 0
    await withWorker({ dataDir }, async () => {
      await call('set', { scope: 'small', key: 'k', value: 1 })
      for (let round = 0; round < 3; round++) {
        const start = Date.now()
        const writes = []
        let worst = 0
        let saved = 0
        let seen = statSync(path).mtimeMs
        while (Date.now() < start + 10_000) {
          if (Date.now() >= start + 500 * writes.length) writes.push(call('set', { scope: 'large', key: 'last', value: ++last }))
          const from = performance.now()
          await call('get', { scope: 'small', key: 'k' })
          worst = Math.max(worst, performance.now() - from)
          const { mtimeMs } = statSync(path)
          if (mtimeMs !== seen) saved++
          seen = mtimeMs
        }
        await Promise.all(writes)
        rounds.push(Math.round(worst))
        saves.push(saved)
      }
    })
    const result = `${shape}: the slowest get of each round took ${rounds} ms, with ${saves} saves`
    t.diagnostic(result)
    assert.ok(rounds.toSorted((a, b) => a - b)[1] < 60 && Math.max(...saves) > 0, result)
    await withWorker({ dataDir }, async () => {
      assert.equal(await call('get', { scope: 'large', key: 'last' }), last)
      assert.equal((await call('list_keys', { scope: 'large' })).keys.length, count + 1)
      assert.deepEqual(await call('get', { scope: 'large', key: 'k7' }), value(7))
    })
  }
})

test('saves what changed during a save that a stop finds running', async () => {
  const dataDir = join(tempDir(), 'data')
  await withWorker({ dataDir }, async (worker) => {
    for (let i = 0; i < 30; i++) await call('set', { scope: 's', key: 'k' + i, value: 'x'.repeat(1_000_000) })
    while (!existsSync(join(dataDir, 's.bin.tmp'))) await call('set', { scope: 's', key: 'last', value: 1 })
    await call('set', { scope: 's', key: 'last', value: 2 })
    assert.deepEqual(await worker.stop('SIGTERM'), { code: 0, signal: null })
  })
  assert.deepEqual(readdirSync(dataDir), ['s.bin'])
  await withWorker({ dataDir }, async () => assert.equal(await call('get', { scope: 's', key: 'last' }), 2))
})

test('exits with 1 when the last save fails', async () => {
  const dataDir = join(tempDir(), 'data')
  await withWorker({ dataDir, saveMs: 60000 }, async (worker) => {
    rmdirSync(dataDir)
    writeFileSync(dataDir, 'not a directory')
    await call('set', { scope: 's', key: 'k', value: 1 })
    assert.deepEqual(await worker.stop('SIGTERM'), { code: 1, signal: null })
    assert.match(worker.logs, /left with 1 scope/)
  })
})

test('finishes the last save when the signal repeats', async () => {
  const dataDir = join(tempDir(), 'data')
  await withWorker({ dataDir, saveMs: 60000 }, async (worker) => {
    const value = 'x'.repeat(1024 * 1024)
    for (let i = 0; i < 40; i++) await call('set', { scope: 's' + i, key: 'k', value })
    worker.proc.kill('SIGINT')
    while (!existsSync(join(dataDir, 's0.bin'))) await sleep(1)
    assert.deepEqual(await worker.stop('SIGINT'), { code: 0, signal: null })
    assert.equal(readdirSync(dataDir).length, 40)
  })
})

test('keeps running when nobody reads the log', async () => {
  const relay = await startRelay(engine.url)
  try {
    await withWorker({ url: relay.url, saveMs: 60000 }, async (worker) => {
      await call('set', { scope: 's', key: 'k', value: 'kept' })
      worker.proc.stderr.destroy()
      relay.cut()
      await waitFor(async () => (await call('get', { scope: 's', key: 'k' })) === 'kept', 10000)
      assert.deepEqual(await worker.stop('SIGTERM'), { code: 0, signal: null })
    })
  } finally {
    relay.close()
  }
})

test('exits when the name is taken', () =>
  withWorker({}, async () => {
    const second = startBlood({ url: engine.url, dataDir: join(tempDir(), 'data'), configName: 'second' })
    assert.equal((await second.exited).code, 1)
    assert.match(second.logs, /WORKER_NAMESPACE_CONFLICT/)
    assert.equal(second.logs.match(/connected to/g).length, 1)
    await ready(c, 'blood')
  }))

test('keeps serving when the disk fails', async () => {
  const dataDir = join(tempDir(), 'data')
  await withWorker({ dataDir }, async (worker) => {
    await call('set', { scope: 's', key: 'k', value: 1 })
    await waitFor(() => existsSync(join(dataDir, 's.bin')), 3000)
    renameSync(dataDir, dataDir + '.away')
    writeFileSync(dataDir, 'not a directory')
    await call('set', { scope: 's', key: 'k', value: 2 })
    await waitFor(() => /could not save/.test(worker.logs), 3000)
    assert.equal(await call('get', { scope: 's', key: 'k' }), 2)
    renameSync(dataDir, dataDir + '.file')
    await waitFor(() => existsSync(join(dataDir, 's.bin')), 3000)
  })
})

const LEDGER = '__state_private_namespaces'

/** A data folder in which these private namespaces are stored, or this text in the place of their file. */
function storedClaims(records) {
  const dataDir = join(tempDir(), 'data')
  mkdirSync(dataDir)
  writeFileSync(join(dataDir, LEDGER + '.bin'), typeof records === 'string' ? records : scopeFile(JSON.stringify(records)))
  return dataDir
}

test('restores claims before serving', async () => {
  const dataDir = join(tempDir(), 'data')
  const tenant = client(engine.url, 'tenant-a')
  const own = (verb, payload) => tenant.call('tenant-a::state::' + verb, { scope: 'ledger', key: 'k', ...payload }, 'blood')
  try {
    await withWorker({ dataDir }, async (worker) => {
      const claim = (...scopes) => tenant.call('state::claim-namespace', { functions_prefix: 'tenant-a', scopes }, 'blood')
      assert.equal((await claim('ledger')).claimed, true)
      assert.deepEqual(await own('compare-and-set', { value: 7 }), { durable: false, swapped: true })
      // The log says what each claim closes, also a later one that closes public data.
      await call('set', { scope: 'a public one', key: 'k', value: 1 })
      assert.equal((await claim('ledger')).claimed, false)
      assert.equal((await claim('a public one')).claimed, true)
      const lines = () => worker.logs.match(/tenant-a has the private scopes .*/g)
      await waitFor(() => lines()?.length >= 2, 5000)
      assert.deepEqual(lines(), ['tenant-a has the private scopes "ledger"', 'tenant-a has the private scopes "a public one", "ledger"'])
    })
    await withWorker({ dataDir }, async () => {
      // The public functions answer, so these do too.
      assert.equal(await own('get'), 7)
      assert.deepEqual(await own('list'), [7])
      assert.deepEqual(await own('compare-and-set', { expected: 7, value: 8 }), { durable: false, swapped: true })
      await assert.rejects(call('get', { scope: 'ledger', key: 'k' }), /RESERVED_SCOPE/)
      assert.deepEqual(await call('list_groups', {}), { groups: [] })
    })
  } finally {
    await tenant.close()
  }
})

test('skips a damaged claim', async () => {
  const records = {
    bad: { functions_prefix: 1 },
    half: { functions_prefix: 'half', scopes: ['read', 1] },
    good: { functions_prefix: 'good', scopes: ['ledger'] },
    late: { functions_prefix: 'late', scopes: ['own', 'ledger'] },
    list: ['list', ['listed']],
    none: { functions_prefix: 'none', scopes: [] },
  }
  // The functions that each worker offers before the first one that everybody may call.
  const offers = []
  for (const start of [startRust, startBlood]) {
    const fake = await startFakeEngine()
    const worker = start({ url: fake.url, dataDir: storedClaims(records) })
    try {
      const link = await fake.link(0)
      const ids = () => link.messages.filter(({ type }) => type === 'registerfunction').map(({ id }) => id)
      await waitFor(() => ids().includes('state::set'), 5000)
      offers.push(ids().slice(0, ids().indexOf('state::set')))
    } finally {
      await worker.stop()
      fake.close()
    }
  }
  assert.deepEqual(offers[1], offers[0])
  await withWorker({ dataDir: storedClaims(records) }, async (worker) => {
    assert.match(worker.logs, /skipped the private namespace in bad, which is damaged: .*; it keeps no scope closed/)
    assert.match(worker.logs, /skipped the private namespace in half, which is damaged: .*; these scopes stay closed: "read"; only half can claim them again/)
    assert.match(worker.logs, /skipped the private namespace of late: scope `ledger` is already claimed by namespace `good`; these scopes stay closed: "own"; only late can claim them again, without "ledger"/)
    assert.equal(await c.call('good::state::get', { scope: 'ledger', key: 'k' }, 'blood'), null)
    // The Rust worker opens the other scopes of a claim that it skips.
    for (const scope of ['ledger', 'own', 'read', 'listed']) await assert.rejects(call('get', { scope, key: 'k' }), /RESERVED_SCOPE/)
  })
})

test('does not start when it cannot know what is private', async () => {
  const damaged = storedClaims('this was a file with claims')
  const directory = join(tempDir(), 'data')
  mkdirSync(join(directory, LEDGER + '.bin'), { recursive: true })
  for (const dataDir of [damaged, directory]) {
    const worker = startBlood({ url: engine.url, dataDir, configName: entryOf(dataDir) })
    try {
      await waitFor(() => worker.proc.exitCode === 1, 5000)
    } finally {
      await worker.stop()
    }
    assert.match(
      worker.logs,
      /cannot read the private namespaces in .*__state_private_namespaces\.bin; restore it from a backup: without it, all private scopes are public/,
    )
  }
  assert.equal(readFileSync(join(damaged, LEDGER + '.bin'), 'utf8'), 'this was a file with claims')
})

/** An engine with the workers w1 and w2, named one and two. While held is true it does not say so. */
function workersList() {
  const list = {
    held: false,
    result: { workers: [{ id: 'w1', name: 'one' }, { id: 'w2', name: 'two' }] },
    answers: { 'engine::workers::list': () => (list.held ? undefined : list.result) },
  }
  return list
}

/** Sends a call of the worker w1, or of another one. */
const invoke = (link, invocation_id, function_id, data, worker_id = 'w1') =>
  link.send({ type: 'invokefunction', invocation_id, function_id, data, caller: { worker_id } })

const claimOf = (functions_prefix, ...scopes) => ({ functions_prefix, scopes })
const swapOf = (value, more) => ({ scope: 'ledger', key: 'k', value, ...more })

/** The reply to a call: its result, or the message of its error. */
const replyTo = (link, id, ms = 5000) =>
  waitFor(() => {
    const reply = link.replies().find(({ invocation_id }) => invocation_id === id)
    return reply && { reply: reply.error?.message ?? reply.result }
  }, ms).then(({ reply }) => reply)

test('a claim waits for the engine and nobody waits for the claim', () => {
  const list = workersList()
  return withFakeEngine(async (fake, link) => {
    list.held = true
    const asked = () => link.messages.filter(({ function_id, invocation_id }) => function_id === 'engine::workers::list' && invocation_id)
    const before = asked().length
    const say = (n) => link.send({ type: 'invocationresult', invocation_id: asked()[before + n].invocation_id, function_id: 'engine::workers::list', result: list.result })
    invoke(link, 'c1', 'state::claim-namespace', claimOf('one', 'ledger', 'first'), 'w1')
    invoke(link, 'c2', 'state::claim-namespace', claimOf('two', 'ledger'), 'w2')
    invoke(link, 'c3', 'state::claim-namespace', claimOf('one', 'late'), 'w1')
    // Nobody has the scope yet.
    invoke(link, 's1', 'state::set', swapOf(1))
    assert.deepEqual(await replyTo(link, 's1'), { old_value: null, new_value: 1 })
    assert.deepEqual(link.replies().map(({ invocation_id }) => invocation_id), ['s1'])
    assert.equal(asked().length, before + 3)

    // The first answer decides, not the first claim.
    say(1)
    assert.equal((await replyTo(link, 'c2')).claimed, true)
    say(0)
    assert.equal(await replyTo(link, 'c1'), 'handler error: SCOPE_CONFLICT: scope `ledger` is already claimed by namespace `two`')
    const sent = link.messages.map(({ type, id, invocation_id }) => (type === 'registerfunction' ? id : invocation_id))
    const accessors = ['two::state::get', 'two::state::list', 'two::state::compare-and-set']
    assert.deepEqual(sent.slice(sent.indexOf('two::state::get')), [...accessors, 'c2', 'c1'])
    invoke(link, 's2', 'state::get', swapOf())
    assert.match(await replyTo(link, 's2'), /RESERVED_SCOPE/)
    invoke(link, 's3', 'state::get', { scope: 'first', key: 'k' })
    assert.equal(await replyTo(link, 's3'), null)

    assert.equal(await replyTo(link, 'c3', 8000), 'handler error: CALLER_LOOKUP_ERROR: invocation timed out')
    say(2)
    invoke(link, 's4', 'state::get', { scope: 'late', key: 'k' })
    assert.equal(await replyTo(link, 's4'), null)
    assert.equal(link.replies().length, 7)
  }, { answers: list.answers })
})

test('a claim and its functions outlive the connection', () => {
  const list = workersList()
  return withFakeEngine(async (fake, first) => {
    invoke(first, 'c1', 'state::claim-namespace', claimOf('one', 'ledger'))
    assert.equal((await replyTo(first, 'c1')).claimed, true)
    list.held = true
    const calls = fake.calls.length
    invoke(first, 'c2', 'state::claim-namespace', claimOf('one', 'more'))
    await waitFor(() => fake.calls.length > calls, 5000)
    first.ws.terminate()
    const link = await fake.link(1)
    const ids = ({ messages }) => messages.filter(({ type }) => type === 'registerfunction').map(({ id }) => id)
    assert.ok(ids(first).includes('one::state::get'))
    assert.deepEqual(ids(link), ids(first))
    invoke(link, 's1', 'one::state::get', swapOf())
    assert.equal(await replyTo(link, 's1'), null)
    // The answer went to the connection that is gone.
    assert.match(await replyTo(link, 'c2', 8000), /CALLER_LOOKUP_ERROR: invocation timed out/)
  }, { answers: list.answers })
})

test('durable waits for the disk', async () => {
  const dataDir = join(tempDir(), 'data')
  const list = workersList()
  const path = (scope) => join(dataDir, scope + '.bin')
  // The writer cannot save this scope until somebody reads what it writes.
  const hold = (scope) => assert.equal(spawnSync('mkfifo', [path(scope) + '.tmp']).status, 0)
  const letGo = (scope) => assert.equal(spawnSync('cat', [path(scope) + '.tmp'], { timeout: 5000 }).status, 0)
  const swap = (link, id, value, more) => invoke(link, id, 'one::state::compare-and-set', swapOf(value, { durable: true, ...more }))
  const options = { dataDir, answers: list.answers }
  await withFakeEngine(async (fake, first) => {
    invoke(first, 'c1', 'state::claim-namespace', claimOf('one', 'ledger', 'other'))
    await replyTo(first, 'c1')
    hold('ledger')
    hold('other')
    swap(first, 'd1', 1)
    invoke(first, 's1', 'one::state::get', swapOf())
    assert.equal(await replyTo(first, 's1'), 1)
    await sleep(500)
    const replied = () => first.replies().map(({ invocation_id }) => invocation_id)
    assert.deepEqual(replied(), ['c1', 's1'])
    // This one missed the save that runs, so it needs the next one.
    swap(first, 'd2', 2, { scope: 'other' })
    invoke(first, 's2', 'one::state::get', swapOf(0, { scope: 'other' }))
    assert.equal(await replyTo(first, 's2'), 2)
    letGo('ledger')
    assert.deepEqual(await replyTo(first, 'd1'), { durable: true, swapped: true })
    await sleep(500)
    assert.deepEqual(replied(), ['c1', 's1', 's2', 'd1'])
    letGo('other')
    assert.deepEqual(await replyTo(first, 'd2'), { durable: true, swapped: true })

    // The reply outlives its connection.
    hold('ledger')
    swap(first, 'd3', 3, { expected: 1 })
    invoke(first, 's3', 'one::state::get', swapOf())
    assert.equal(await replyTo(first, 's3'), 3)
    first.ws.terminate()
    await sleep(300)
    letGo('ledger')
    const link = await fake.link(1)
    assert.deepEqual(await replyTo(link, 'd3'), { durable: true, swapped: true })
  }, options)
})

test('loses nothing that is durable', async () => {
  const dataDir = join(tempDir(), 'data')
  const tenant = client(engine.url, 'tenant-a')
  const swap = (value, expected) =>
    tenant.call('tenant-a::state::compare-and-set', { scope: 'ledger', key: 'k', value, expected, durable: true }, 'blood')
  try {
    await withWorker({ dataDir, saveMs: 60000 }, async (worker) => {
      await tenant.call('state::claim-namespace', { functions_prefix: 'tenant-a', scopes: ['ledger'] }, 'blood')
      assert.deepEqual(await swap(1), { durable: true, swapped: true })
      assert.ok(existsSync(join(dataDir, 'ledger.bin')))
      await worker.stop('SIGKILL')
    })
    await withWorker({ dataDir, saveMs: 60000 }, async (worker) => {
      assert.deepEqual(await swap(2, 5), { current: 1, durable: true, swapped: false })
      chmodSync(dataDir, 0o500)
      await assert.rejects(swap(2, 1), {
        code: 'invocation_failed',
        message: 'invocation_failed: handler error: FLUSH_ERROR: private state could not be persisted',
      })
      chmodSync(dataDir, 0o700)
      // The write is there, and only the disk does not have it. So the call that repeats it waits too.
      assert.deepEqual(await swap(2, 1), { current: 2, durable: true, swapped: false })
      await worker.stop('SIGKILL')
    })
    await withWorker({ dataDir }, async () => assert.equal((await swap(3, 1)).current, 2))
  } finally {
    await tenant.close()
  }
})

test('durable does not wait with in_memory', () => {
  const list = workersList()
  const seed = { adapter: { name: 'kv', config: { store_method: 'in_memory' } } }
  return withFakeEngine(async (_, link) => {
    invoke(link, 'c1', 'state::claim-namespace', claimOf('one', 'ledger'))
    await replyTo(link, 'c1')
    invoke(link, 'd1', 'one::state::compare-and-set', swapOf(1, { durable: true }))
    assert.deepEqual(await replyTo(link, 'd1'), { durable: true, swapped: true })
  }, { answers: list.answers, seed })
})

test('registers the same configuration entry', async () => {
  const workers = [startRust, startBlood].map((start) => start({ url: engine.url, dataDir: join(tempDir(), 'data') }))
  const raw = await exactClient(engine.url)
  try {
    await Promise.all([ready(c), ready(c, 'blood')])
    const [rust, blood] = await Promise.all(['state', 'state-blood'].map((id) => raw.call('configuration::schema', { id })))
    assert.ok(rust.result.schema.properties.adapter)
    assert.deepEqual(blood.result, { ...rust.result, id: 'state-blood' })
  } finally {
    raw.close()
    await Promise.all(workers.map((worker) => worker.stop()))
  }
})

test('keeps a stored configuration', async () => {
  const dataDir = join(tempDir(), 'data')
  const id = entryOf(dataDir)
  const value = { ...kv(dataDir), events_enabled: false }
  await withWorker({ dataDir }, async () => {
    assert.deepEqual((await configuration('get', { id })).value, kv(dataDir))
    await configuration('set', { id, value })
    await call('set', { scope: 's', key: 'k', value: 1 })
  })
  await withWorker({ dataDir, seed: { ...kv(dataDir + '-other'), events_enabled: true } }, async () => {
    assert.deepEqual((await configuration('get', { id })).value, value)
    assert.equal(await call('get', { scope: 's', key: 'k' }), 1)
  })
})

test('migrates triggers_enabled', async () => {
  const dataDir = join(tempDir(), 'data')
  const id = entryOf(dataDir)
  const initial_value = { ...kv(dataDir), triggers_enabled: false }
  await configuration('register', { id, name: 'State', description: 'Before the rename.', schema: {}, initial_value })
  await withWorker({ dataDir }, async () => {
    assert.deepEqual((await configuration('get', { id, raw: true })).value, { ...kv(dataDir), events_enabled: false })
  })
})

/** The observer that a worker has on its configuration entry, while it is active. */
const follower = async (id) => {
  const { observers } = await c.call('engine::observers::list', {})
  return observers.find(({ function_id, filters, state }) =>
    function_id === 'configuration::on-updated' && state === 'active' && JSON.stringify(filters).includes(JSON.stringify(id)))
}

/** Stores these settings and waits until the worker has them. */
async function change(worker, id, value) {
  const reloads = () => worker.logs.split('state configuration reloaded').length
  await waitFor(() => follower(id), 5000)
  const before = reloads()
  await configuration('set', { id, value })
  await waitFor(() => reloads() > before, 5000)
}

/** The size limit of the worker in this namespace: it refuses 100 characters. */
const limit = (namespace = 'blood') =>
  c.call('state::set', { scope: 'limit', key: 'k', value: 'x'.repeat(100) }, namespace)
    .then(() => 'none', ({ message }) => Number(message.match(/VALUE_TOO_LARGE: .* limit of (\d+)$/)[1]))

test('applies max_value_bytes live', async () => {
  const dataDir = join(tempDir(), 'data')
  await withWorker({ dataDir }, async (worker) => {
    assert.equal(await limit(), 'none')
    await change(worker, entryOf(dataDir), { ...kv(dataDir), max_value_bytes: 10 })
    assert.equal(await limit(), 10)
    await change(worker, entryOf(dataDir), kv(dataDir))
    assert.equal(await limit(), 'none')
  })
})

test('applies events_enabled live', async () => {
  const dataDir = join(tempDir(), 'data')
  const set = (key) => call('set', { scope: 's', key, value: 1 })
  const keys = []
  await withWorker({ dataDir }, async (worker) => {
    const observer = c.observe('state::on-changed', 'blood', ({ input }) => keys.push(input.key))
    try {
      await waitFor(() => observer.state === 'active', 5000)
      await change(worker, entryOf(dataDir), { ...kv(dataDir), events_enabled: false })
      await set('off')
      await change(worker, entryOf(dataDir), { ...kv(dataDir), events_enabled: true })
      await set('on')
      await waitFor(() => keys.includes('on'), 5000)
      assert.deepEqual(keys, ['on'])
    } finally {
      await observer.dispose()
    }
  })
})

test('applies save_interval_ms live', async () => {
  const dataDir = join(tempDir(), 'data')
  const set = (scope) => call('set', { scope, key: 'k', value: 1 })
  const saved = (scope) => existsSync(join(dataDir, scope + '.bin'))
  await withWorker({ dataDir, saveMs: 3600000 }, async (worker) => {
    await set('a')
    await sleep(500)
    assert.equal(saved('a'), false)
    await waitFor(() => follower(entryOf(dataDir)), 5000)
    const from = Date.now()
    await change(worker, entryOf(dataDir), { ...kv(dataDir, 3600000), save_interval_ms: 100 })
    await waitFor(() => saved('a'), 2000)
    assert.ok(Date.now() - from < 2000)
    // And again after that.
    await set('b')
    await waitFor(() => saved('b'), 2000)
    // Without it, the time that the worker started with counts again.
    await change(worker, entryOf(dataDir), kv(dataDir, 3600000))
    await set('c')
    await sleep(1000)
    assert.equal(saved('c'), false)
  })
})

test('keeps the adapter until the restart', async () => {
  const dataDir = join(tempDir(), 'data')
  const other = dataDir + '-other'
  await withWorker({ dataDir }, async (worker) => {
    await change(worker, entryOf(dataDir), { ...kv(other), max_value_bytes: 10 })
    assert.match(worker.logs, /`adapter` changed; restart-tier — applies at the next worker start/)
    await call('set', { scope: 's', key: 'k', value: 1 })
    await waitFor(() => existsSync(join(dataDir, 's.bin')), 3000)
    assert.equal(existsSync(other), false)
    // The rest of the change does not wait.
    assert.equal(await limit(), 10)
  })
  await withWorker({ dataDir }, async () => {
    assert.equal(existsSync(other), true)
    assert.equal(await call('get', { scope: 's', key: 'k' }), null)
  })
})

test('keeps the last good configuration', async () => {
  const dataDir = join(tempDir(), 'data')
  const id = entryOf(dataDir)
  await withWorker({ dataDir }, async (worker) => {
    await change(worker, id, { ...kv(dataDir), max_value_bytes: 10 })
    const file = join(engine.configuration, id + '.yaml')
    const text = readFileSync(file, 'utf8')
    assert.match(text, /max_value_bytes: 10/)
    // With a rename: the engine can read a file that is written in place while it is still empty, and then the
    // entry is gone for both workers.
    writeFileSync(file + '.tmp', text.replace('max_value_bytes: 10', 'max_value_bytes: wrong'))
    renameSync(file + '.tmp', file)
    assert.deepEqual(await call('on-config-change', {}), { ok: true })
    assert.equal(await limit(), 10)
    // The engine did not take that file. With another schema it takes the value, and the worker gets it.
    await configuration('register', { id, name: 'State', description: 'Takes anything.', schema: {} })
    await configuration('set', { id, value: { ...kv(dataDir), max_value_bytes: 'wrong' } })
    const why = /config-change: fetch failed; keeping previous configuration: invalid state configuration: max_value_bytes must be/
    await waitFor(() => why.test(worker.logs), 5000)
    assert.equal(await limit(), 10)
  })
})

test('follows the configuration after a reconnection', async () => {
  for (const [start, namespace] of [[startRust, 'default'], [startBlood, 'blood']]) {
    const relay = await startRelay(engine.url)
    const dataDir = join(tempDir(), 'data')
    const id = entryOf(dataDir)
    const worker = start({ url: relay.url, dataDir, configName: id })
    const settings = (max_value_bytes) => ({ ...kv(dataDir), max_value_bytes })
    try {
      await ready(c, namespace)
      await change(worker, id, settings(10))
      const before = await follower(id)
      relay.cut()
      await waitFor(async () => !(await follower(id)), 5000)
      await configuration('set', { id, value: settings(20) })
      await ready(c, namespace)
      assert.equal((await waitFor(() => follower(id), 5000)).id, before.id)
      // Nobody tells the worker what it missed, also not the Rust worker.
      await sleep(500)
      assert.equal(await limit(namespace), 10)
      await change(worker, id, settings(30))
      assert.equal(await limit(namespace), 30)
      // That engine kept the observer for the worker. A new one knows it only from the worker.
      await engine.restart()
      await ready(c, namespace)
      // It also forgot the schema, which each worker registers only when it starts.
      await configuration('register', { id, name: 'State', description: 'Takes anything.', schema: {} })
      await waitFor(() => follower(id), 5000)
      await configuration('set', { id, value: settings(40) })
      await waitFor(async () => (await limit(namespace)) === 40, 5000)
    } catch (error) {
      error.message += '\n--- worker log\n' + worker.logs
      throw error
    } finally {
      await worker.stop()
      relay.close()
    }
  }
})

/** What the worker asked the engine to know its settings, the start included. */
const reads = (link) => link.messages.filter(({ function_id, data }) => function_id === 'configuration::get' && !data.raw)

test('reloads like the Rust worker', async () => {
  const fail = (code) => () => {
    throw { code, message: 'no' }
  }
  const value = (value) => () => ({ id: 'x', value })
  // What the engine answers, how often the worker asks, and the size limit after that. Before it is 5.
  const cases = [
    [value({ max_value_bytes: 50 }), 1, 50],
    [value({ max_value_bytes: 0 }), 1, 'none'],
    [value({}), 1, 'none'],
    [value(null), 1, 'none'],
    [() => ({ id: 'x' }), 1, 'none'],
    [fail('NOT_FOUND'), 1, 'none'],
    [value({ adapter: { name: 'redis' }, max_value_bytes: 50 }), 1, 50],
    [value({ max_value_bytes: 'x' }), 1, 5],
    [value({ triggers_enabled: false }), 1, 5],
    [value(1), 1, 5],
    [fail('function_not_found'), 1, 5],
    [fail('SCHEMA_INVALID'), 3, 5],
  ]
  const run = async (start) => {
    let answer
    const fake = await startFakeEngine({ answers: { 'configuration::get': () => answer() } })
    answer = value({ max_value_bytes: 5 })
    const worker = start({ url: fake.url, configName: 'x', seed: {}, env: { III_COMPOSE_DIR: tempDir(), III_NAMESPACE: 'blood' } })
    try {
      const link = await fake.link(0)
      let last = 0
      const ask = async (function_id, data) => {
        const invocation_id = '00000000-0000-4000-8000-' + String(++last).padStart(12, '0')
        link.send({
          type: 'invokefunction', invocation_id, function_id, data, observe_depth: 1, traceparent: '00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01',
          caller: { worker_id: 'w', worker_name: 'configuration', function_id: 'configuration::on-updated' },
        })
        return replyTo(link, invocation_id)
      }
      const seen = []
      for (const [next] of cases) {
        answer = value({ max_value_bytes: 5 })
        await ask('state::on-config-change', {})
        answer = next
        const before = reads(link).length
        const reply = await ask('state::on-config-change', { id: 'other' })
        const sent = reads(link).slice(before).map(({ invocation_id, ...message }) => message)
        const set = await ask('state::set', { scope: 's', key: 'k', value: 'x'.repeat(100) })
        seen.push({ reply, sent, limit: set.new_value ? 'none' : Number(set.match(/limit of (\d+)$/)[1]) })
      }
      const said = ['keeping previous configuration', 'no `?x`? configuration value stored', '`adapter` changed; restart-tier', 'state configuration reloaded']
      return { seen, lines: said.map((text) => [text, worker.logs.match(new RegExp(text, 'g'))?.length]) }
    } catch (error) {
      error.message += '\n--- worker log\n' + worker.logs
      throw error
    } finally {
      await worker.stop('SIGKILL')
      fake.close()
    }
  }
  const [rust, blood] = await Promise.all([startRust, startBlood].map(run))
  assert.deepEqual(rust.seen.map(({ sent, limit }) => [sent.length, limit]), cases.map(([, asks, limit]) => [asks, limit]))
  assert.deepEqual(rust.lines.map(([, count]) => count), [5, 3, 2, 19])
  assert.deepEqual(blood, rust)
})

test('a reload waits for the engine and nobody waits for the reload', () => {
  let held = false
  const answers = { 'configuration::get': ({ id }) => (held ? undefined : { id, value: {} }) }
  return withFakeEngine(async (fake, first) => {
    held = true
    const say = (link, n, max_value_bytes) =>
      link.send({ type: 'invocationresult', invocation_id: reads(link)[n].invocation_id, function_id: 'configuration::get', result: { id: 'x', value: { max_value_bytes } } })
    const set = (link, id) => {
      invoke(link, id, 'state::set', { scope: 's', key: 'k', value: 'x'.repeat(100) })
      return replyTo(link, id)
    }
    const replied = (link) => link.replies().map(({ invocation_id }) => invocation_id)
    for (const id of ['r1', 'r2']) invoke(first, id, 'state::on-config-change', {})
    invoke(first, 'bad', 'state::on-config-change', null)
    assert.equal((await set(first, 's1')).old_value, null)
    assert.deepEqual(replied(first), ['bad', 's1'])
    // One at the start and one for r1. r2 needs one that starts after r1 has ended.
    assert.equal(reads(first).length, 2)
    say(first, 1, 10)
    assert.deepEqual(await replyTo(first, 'r1'), { ok: true })
    assert.match(await set(first, 's2'), /limit of 10$/)
    assert.equal(reads(first).length, 3)
    assert.deepEqual(replied(first), ['bad', 's1', 'r1', 's2'])
    say(first, 2, 5)
    assert.deepEqual(await replyTo(first, 'r2'), { ok: true })
    assert.match(await set(first, 's3'), /limit of 5$/)

    // The answer to this one goes to a connection that is gone. After 10 s the worker asks again.
    invoke(first, 'r3', 'state::on-config-change', {})
    await waitFor(() => reads(first).length === 4, 5000)
    first.ws.terminate()
    const link = await fake.link(1)
    assert.match(await set(link, 's4'), /limit of 5$/)
    await waitFor(() => reads(link).length === 1, 12000)
    say(link, 0, 7)
    assert.deepEqual(await replyTo(link, 'r3'), { ok: true })
    assert.match(await set(link, 's5'), /limit of 7$/)
  }, { answers })
})

/** The observers by which the worker in this namespace offers its page, by path. They wait for a console: the engine also
 * lists those of workers that left. */
const offers = async (namespace) => {
  const { observers } = await c.call('engine::observers::list', {})
  return observers
    .filter(({ function_id, target, state }) => function_id === 'ade::ui::asset' && target.namespace === namespace && state === 'pending')
    .sort((a, b) => (a.args.path < b.args.path ? -1 : 1))
}
const asset = (namespace, path = 'state/page.js') => c.call('state::ui-content', { path }, namespace)

/** Runs body for each worker, at the same time, and shows the worker's log when it fails. */
const forBoth = async (body) => {
  const runs = await Promise.allSettled([[startRust, 'default'], [startBlood, 'blood']].map(async ([start, namespace]) => {
    const workers = []
    const run = (options) => {
      workers.push(start({ url: engine.url, dataDir: join(tempDir(), 'data'), configName: 'page-' + namespace, ...options }))
      return workers.at(-1)
    }
    try {
      await body(run, namespace)
    } catch (error) {
      error.message += '\n--- worker log\n' + workers.at(-1)?.logs
      throw error
    } finally {
      for (const worker of workers) await worker.stop()
    }
  }))
  // Not before both have stopped.
  for (const { reason } of runs) if (reason) throw reason
}

test('serves the console page', async () => {
  const seen = {}
  await forBoth(async (run, namespace) => {
    run()
    await ready(c, namespace)
    const files = [await asset(namespace), await asset(namespace, 'state/styles.css')]
    const errors = []
    for (const input of [{ path: 'state/other.js' }, { path: 'page.js' }, { path: 1 }, {}, null, []]) {
      errors.push(await c.call('state::ui-content', input, namespace).then(() => 'none', ({ code, message }) => ({ code, message })))
    }
    const observers = await waitFor(async () => {
      const all = await offers(namespace)
      // The rest says which one it is.
      return all.length === 2 && all.map(({ id, created_at_ms, worker, ...rest }) => ({ ...rest, worker: worker.worker_name }))
    }, 5000)
    seen[namespace] = { files, errors, observers: JSON.parse(JSON.stringify(observers).replace(/\bblood\b/g, 'default')) }
  })
  // The Rust worker has the built files in its binary.
  const { files, errors, observers } = seen.default
  assert.deepEqual(files.map((file) => file.content_type), ['text/javascript; charset=utf-8', 'text/css; charset=utf-8'])
  for (const { content } of files) assert.ok(content.length > 1024)
  assert.match(errors[0].message, /UNKNOWN_UI_ASSET/)
  assert.ok(errors.every(({ code }) => code === 'invocation_failed'))
  assert.deepEqual(observers.map(({ args }) => args), [{ kind: 'script', path: 'state/page.js' }, { kind: 'style', path: 'state/styles.css' }])
  assert.deepEqual(seen.blood, seen.default)
})

test('reloads the page while developing', () =>
  forBoth(async (run, namespace) => {
    const dir = tempDir()
    const file = join(dir, 'page.js')
    const worker = run({ env: { III_STATE_UI_WATCH: dir } })
    const ids = async () => {
      const all = await offers(namespace)
      return all.length === 2 && Object.fromEntries(all.map(({ id, args }) => [args.kind, id]))
    }
    /** Writes the file and waits until the worker serves it, with a new observer. The other file keeps its own. */
    const change = async (content) => {
      const before = await ids()
      const from = Date.now()
      writeFileSync(file, content)
      await waitFor(async () => (await asset(namespace)).content === content, 3000)
      const now = await waitFor(async () => {
        const now = await ids()
        return now && now.script !== before.script && now
      }, 3000)
      assert.ok(Date.now() - from < 3000)
      assert.equal(now.style, before.style)
    }
    await ready(c, namespace)
    const built = await asset(namespace)
    const first = await waitFor(ids, 5000)
    await sleep(1300)
    // No file is no change.
    assert.deepEqual([await asset(namespace), await ids()], [built, first])
    await change('export const v = "é"')
    const second = await ids()
    // A build that is not done: the text ends inside a character.
    writeFileSync(file, Buffer.from('export const v = "é"').subarray(0, -2))
    await sleep(1300)
    rmSync(file)
    await sleep(1300)
    assert.deepEqual([(await asset(namespace)).content, await ids()], ['export const v = "é"', second])
    await change('')
    assert.match(worker.logs, /ui watch enabled — hot reload on rebuild/)
    assert.equal(worker.logs.match(/ui asset observed afresh \(hot reload\)/g).length, 2)
    await worker.stop()

    // Without the variable nobody looks at the folder that "1" names.
    for (const [env, watched] of [[{}, false], [{ III_STATE_UI_WATCH: '1' }, true]]) {
      const worker = run({ env })
      await ready(c, namespace)
      const dist = join(readlinkSync('/proc/' + worker.proc.pid + '/cwd'), 'ui/dist')
      mkdirSync(dist, { recursive: true })
      writeFileSync(join(dist, 'page.js'), 'changed')
      await sleep(2000)
      assert.equal((await asset(namespace)).content === 'changed', watched)
      assert.equal(/ui watch enabled/.test(worker.logs), watched)
      await worker.stop()
    }
  }))

test('the page comes back after a reconnection', async () => {
  const relay = await startRelay(engine.url)
  const namespaces = ['default', 'blood']
  const workers = [startRust, startBlood].map((start, i) => start({ url: relay.url, dataDir: join(tempDir(), 'data'), configName: 'back-' + i }))
  const all = (fn) => Promise.all(namespaces.map((namespace) => fn(namespace)))
  const ids = async () => {
    const found = (await all(offers)).flat()
    return found.length === 4 && found.map(({ id }) => id)
  }
  try {
    await all((namespace) => ready(c, namespace))
    const before = [await waitFor(ids, 5000), await all((namespace) => asset(namespace))]
    const back = async () => {
      await all((namespace) => ready(c, namespace))
      assert.deepEqual([await waitFor(ids, 5000), await all((namespace) => asset(namespace))], before)
    }
    relay.cut()
    await waitFor(async () => !(await ids()), 5000)
    await back()
    // That engine kept the observers for the workers. A new one knows them only from the workers.
    await engine.restart()
    await back()
  } catch (error) {
    error.message += workers.map(({ logs }) => '\n--- worker log\n' + logs).join('')
    throw error
  } finally {
    for (const worker of workers) await worker.stop()
    relay.close()
  }
})

test('replaces the observers of the page like the Rust worker', async () => {
  const run = async (start) => {
    const dir = tempDir()
    const fake = await startFakeEngine()
    const worker = start({ url: fake.url, dataDir: join(tempDir(), 'data'), env: { III_NAMESPACE: 'blood', III_STATE_UI_WATCH: dir } })
    const asked = (link, type = 'observe') => link.messages.filter((message) => message.type === type)
    // Each id by the order in which it came first.
    const ids = []
    const seen = []
    const note = (link, from) => seen.push(link.messages.slice(from).filter(({ type }) => type.endsWith('observe')).map(({ type, id, source }) => {
      if (!ids.includes(id)) ids.push(id)
      return [type, ids.indexOf(id), source?.args?.path ?? source?.function_id ?? ''].join(' ')
    }))
    const take = (link, id) => link.send({ type: 'observeresult', id, state: 'pending' })
    const fail = (link, id, code, message) => link.send({ type: 'observerstatechanged', id, state: 'error', reason: { code, message }, fires: 0 })
    /** Changes a file, waits until its old observer is gone, and returns the id of the new one. */
    const change = async (link, name, text) => {
      const from = link.messages.length
      const old = asked(link, 'unobserve').length
      writeFileSync(join(dir, name), text)
      const gone = await waitFor(() => asked(link, 'unobserve')[old], 3000)
      const { id } = asked(link).at(-1)
      take(link, id)
      link.send({ type: 'observerstatechanged', id: gone.id, state: 'disposed', reason: { code: 'UNOBSERVED', message: 'disposed' }, fires: 0 })
      note(link, from)
      return id
    }
    try {
      const first = await fake.link(0)
      asked(first).forEach(({ id }) => take(first, id))
      note(first, 0)
      fail(first, await change(first, 'page.js', 'one'), 'UI_ASSET_FETCH_FAILED', 'no "content"')
      await change(first, 'page.js', 'two')
      const style = await change(first, 'styles.css', 'a {}')
      fail(first, style, 'UI_ASSET_SUPERSEDED', 'later')
      await sleep(300)
      first.ws.terminate()

      const second = await fake.link(1)
      await waitFor(() => asked(second).length === 3, 5000)
      note(second, 0)
      // An observer that the engine refuses is not sent again.
      for (const { id } of asked(second)) {
        if (id !== style) take(second, id)
        else second.send({ type: 'observeresult', id, state: 'error', error: { code: 'FORBIDDEN', message: 'not you' } })
      }
      await sleep(300)
      second.ws.terminate()

      const third = await fake.link(2)
      await waitFor(() => asked(third).length >= 2, 5000)
      await sleep(300)
      note(third, 0)
      const said = ['observing console ui asset', 'ui asset observed afresh', 'console ui asset', 'console ui asset rejected.*UI_ASSET_FETCH_FAILED.*no .*content', 'FORBIDDEN.*not you', 'SUPERSEDED']
      return { seen, lines: said.map((text) => [text, worker.logs.match(new RegExp(text, 'g'))?.length ?? 0]) }
    } catch (error) {
      error.message += '\n--- worker log\n' + worker.logs
      throw error
    } finally {
      await worker.stop('SIGKILL')
      fake.close()
    }
  }
  const [rust, blood] = await Promise.all([startRust, startBlood].map(run))
  assert.deepEqual(rust.seen, [
    ['observe 0 state/styles.css', 'observe 1 state/page.js', 'observe 2 configuration::on-updated'],
    ['observe 3 state/page.js', 'unobserve 1 '],
    ['observe 4 state/page.js', 'unobserve 3 '],
    ['observe 5 state/styles.css', 'unobserve 0 '],
    ['observe 2 configuration::on-updated', 'observe 4 state/page.js', 'observe 5 state/styles.css'],
    ['observe 2 configuration::on-updated', 'observe 4 state/page.js'],
  ])
  assert.deepEqual(rust.lines.map(([, count]) => count), [2, 3, 4, 1, 1, 0])
  assert.deepEqual(blood, rust)
})

test('nobody waits for the folder of the page', async () => {
  const dir = tempDir()
  const file = join(dir, 'page.js')
  await withWorker({ env: { III_STATE_UI_WATCH: dir } }, async (worker) => {
    try {
      // To read this file is to wait until somebody writes.
      assert.equal(spawnSync('mkfifo', [file]).status, 0)
      await sleep(1500)
      const from = Date.now()
      for (let i = 0; i < 100; i++) await call('set', { scope: 's', key: 'k', value: i })
      assert.ok(Date.now() - from < 1000, Date.now() - from + ' ms')
      // This fails when nobody reads.
      const pipe = openSync(file, constants.O_WRONLY | constants.O_NONBLOCK)
      writeSync(pipe, 'late')
      closeSync(pipe)
      rmSync(file)
      await waitFor(async () => (await asset('blood')).content === 'late', 3000)
    } catch (error) {
      // It may wait for the file.
      worker.proc.kill('SIGKILL')
      throw error
    }
  })
})

test('refuses the redis adapter', async () => {
  const seed = { adapter: { name: 'redis', config: { redis_url: 'redis://127.0.0.1:1' } } }
  const worker = startBlood({ url: engine.url, configName: 'redis', seed })
  assert.deepEqual(await worker.exited, { code: 1, signal: null })
  assert.match(worker.logs, /the redis adapter is not available in this build; use kv/)
})

test('refuses to run beside iii-state', async () => {
  const builtin = client(engine.url, 'iii-state')
  try {
    await builtin.call('engine::workers::list', {})
    const worker = startBlood({ url: engine.url, dataDir: join(tempDir(), 'data'), configName: 'beside' })
    assert.deepEqual(await worker.exited, { code: 1, signal: null })
    assert.match(worker.logs, /cannot start the state worker: the built-in iii-state worker is active/)
  } finally {
    await builtin.close()
  }
})

test('uses the connection variables', async () => {
  const given = { III_NAMESPACE: 'blood', III_WORKER_NAME: 'nm', III_TOKEN: ' secret ', III_ISOLATION: 'docker' }
  const blank = { III_NAMESPACE: ' ', III_WORKER_NAME: '', III_TOKEN: ' ', III_ISOLATION: '' }
  for (const env of [given, blank, {}]) {
    const III_COMPOSE_DIR = tempDir()
    const [rust, blood] = await Promise.all(BOTH.map(async (run) => {
      const fake = await startFakeEngine()
      const worker = run([], { ...env, III_COMPOSE_DIR, III_URL: fake.url })
      try {
        const { headers, messages } = await fake.link(0)
        const { data } = messages.find(({ function_id }) => function_id === 'engine::workers::register')
        assert.equal(data.pid, worker.proc.pid)
        for (const name of ['host', 'sec-websocket-key']) delete headers[name]
        const observers = messages.filter(({ type }) => type === 'observe').map(({ id, ...observer }) => observer)
        return { headers, data: { ...data, pid: 0 }, observers }
      } finally {
        await worker.stop('SIGKILL')
        fake.close()
      }
    }))
    assert.equal(rust.data.name, env.III_WORKER_NAME || 'state')
    // The SDK of the Rust worker is older than this header, which the engine compares with the announcement.
    if (env === given) rust.headers['x-iii-worker-namespace'] = 'Ymxvb2Q'
    assert.deepEqual(blood.headers, rust.headers)
    // The Rust worker runs a function itself when one of its own calls it, and names its framework.
    const { telemetry, ...data } = rust.data
    const features = data.features.filter((feature) => feature !== 'local-dispatch.v1')
    assert.deepEqual(blood.data, { ...data, runtime: 'blood', features })
    assert.deepEqual(rust.observers.map(({ target }) => target.namespace), Array(3).fill(env.III_NAMESPACE?.trim() || undefined))
    assert.deepEqual(blood.observers, rust.observers)
  }
})

test('prints the manifest', async () => {
  const [rust, blood] = BOTH.map((run) => run(['--manifest']))
  for (const worker of [rust, blood]) assert.deepEqual(await worker.exited, { code: 0, signal: null })
  assert.equal(blood.logs, rust.logs)
})

test('refuses options that it does not have', async () => {
  for (const args of [
    ['--data-dir', 'x'], ['--save-interval-ms', '1'], ['--namespace', 'x'], ['--config'], ['--version'], ['x'],
    ['--url', 'ws://127.0.0.1:1', '--url', 'ws://127.0.0.1:1'],
  ]) {
    for (const run of BOTH) {
      const worker = run(args)
      setTimeout(worker.stop, 5000, 'SIGKILL').unref()
      assert.deepEqual(await worker.exited, { code: 2, signal: null }, args.join(' '))
    }
  }
})

/** What a worker says to an engine that the test plays, until it serves or exits. */
async function boot(start, { engine: how, ...options }) {
  const fake = await startFakeEngine(how)
  const worker = start({ url: fake.url, configName: 'x', ...options })
  try {
    const exit = await Promise.race([fake.link(0).then(() => 'serves'), worker.exited])
    return { exit, calls: fake.calls, logs: worker.logs }
  } finally {
    await worker.stop('SIGKILL')
    fake.close()
  }
}

test('starts like the Rust worker', async () => {
  const fail = (code) => () => {
    throw { code, message: 'no' }
  }
  const old = { 'configuration::ensure': undefined, 'configuration::register': () => ({}) }
  const get = 'configuration::get'
  const list = 'engine::workers::list'
  const active = (worker) => ({ [list]: () => ({ workers: [{ id: 'w', name: 'state' }, worker] }) })
  // What the engine does, whether the worker serves, and what it calls. get! is raw, and register+ gives a value.
  const cases = [
    [{}, true, 'ensure get! get list'],
    [{ stored: { events_enabled: false } }, true, 'ensure get! get list'],
    [{ stored: { triggers_enabled: false } }, true, 'ensure get! set get list'],
    [{ stored: { triggers_enabled: 1, events_enabled: false } }, true, 'ensure get! set get list'],
    [{ answers: { [get]: fail('NOT_FOUND') } }, true, 'ensure get! get list'],
    [{ answers: { [get]: () => ({}) } }, true, 'ensure get! get list'],
    [{ stored: { events_enabled: 1 } }, false, 'ensure get! get'],
    [{ answers: { [get]: fail('function_not_found') } }, false, 'ensure get!'],
    [{ answers: { [get]: fail('BUSY') } }, false, 'ensure get! get! get!'],
    [{ answers: { 'configuration::ensure': fail('BUSY') } }, false, 'ensure ensure ensure'],
    [{ stored: { triggers_enabled: false }, answers: { 'configuration::set': fail('NOT_FOUND') } }, false, 'ensure get! set'],
    [{ answers: old }, true, 'ensure get! register+ get! get list'],
    [{ answers: { ...old, [get]: fail('NOT_FOUND') } }, true, 'ensure get! register+ get! get list'],
    [{ stored: { events_enabled: false }, answers: old }, true, 'ensure get! register get! get list'],
    [{ answers: { ...old, [get]: () => ({}) } }, false, 'ensure get!'],
    [{ answers: active({ id: 'iii-state', name: null }) }, false, 'ensure get! get list'],
    [{ answers: active({ id: 'x', name: 'iii-state' }) }, false, 'ensure get! get list'],
    [{ answers: active({ id: 'x', name: 'iii-state-2' }) }, true, 'ensure get! get list'],
    [{ answers: { [list]: fail('BUSY') } }, false, 'ensure get! get list'],
    [{ answers: { [list]: () => 1 } }, true, 'ensure get! get list'],
  ]
  const short = ({ function_id, data }) =>
    function_id.split('::').at(-1) + (data.raw ? '!' : '') + (function_id.endsWith('register') && data.initial_value ? '+' : '')
  await Promise.all(cases.map(async ([engine, serves, says]) => {
    const dir = tempDir()
    const options = { engine, seed: { save_interval_ms: 200 }, env: { III_COMPOSE_DIR: dir } }
    const [rust, blood] = [await boot(startRust, options), await boot(startBlood, options)]
    const about = says + '\n' + rust.logs + '\n---\n' + blood.logs
    assert.deepEqual(rust.exit, serves ? 'serves' : { code: 1, signal: null }, about)
    assert.equal(rust.calls.map(short).join(' '), says, about)
    assert.deepEqual(blood.exit, rust.exit, about)
    assert.deepEqual(blood.calls, rust.calls)
    assert.deepEqual(readdirSync(dir), serves ? ['data'] : [], about)
  }))
})

test('goes on without a --config that it cannot read', async () => {
  const dir = tempDir()
  for (const [name, text] of [['none'], ['broken', 'a: [1'], ['unknown', 'other: 1']]) {
    const config = join(dir, name)
    if (text) writeFileSync(config, text)
    for (const run of BOTH) {
      const fake = await startFakeEngine()
      const worker = run(['--url', fake.url, '--config', config], { III_COMPOSE_DIR: dir })
      try {
        await fake.link(0)
        assert.deepEqual(fake.calls[0].data.initial_value, { events_enabled: true })
        assert.match(worker.logs, /failed to load --config seed; continuing without seed/)
      } finally {
        await worker.stop('SIGKILL')
        fake.close()
      }
    }
  }
})

test('keeps nothing on the disk with in_memory', async () => {
  const dataDir = join(tempDir(), 'data')
  mkdirSync(dataDir)
  writeFileSync(join(dataDir, 's.bin'), scopeFile('{"before":1}'))
  const seed = kv(dataDir)
  seed.adapter.config.store_method = 'in_memory'
  await withWorker({ dataDir, seed }, async (worker) => {
    assert.match(worker.logs, /DO NOT USE IN_MEMORY STORE_METHOD IN PRODUCTION/)
    assert.deepEqual(await call('list_groups', {}), { groups: [] })
    await call('set', { scope: 't', key: 'k', value: 1 })
    await sleep(500)
    assert.equal(await call('get', { scope: 't', key: 'k' }), 1)
    assert.deepEqual(await worker.stop('SIGTERM'), { code: 0, signal: null })
  })
  assert.deepEqual(readdirSync(dataDir), ['s.bin'])
})

test('takes an unknown store_method for in_memory', async () => {
  const dir = tempDir()
  const stored = { adapter: { name: 'kv', config: { store_method: 'other' } } }
  for (const start of [startRust, startBlood]) {
    const { exit, logs } = await boot(start, { engine: { stored }, seed: {}, env: { III_COMPOSE_DIR: dir } })
    assert.equal(exit, 'serves', logs)
    assert.match(logs, /unknown store_method/i)
  }
  assert.deepEqual(readdirSync(dir), [])
})

test('a signal ends a start that waits for the engine', async () => {
  for (const start of [startRust, startBlood]) {
    const fake = await startFakeEngine({ answers: { 'configuration::ensure': () => undefined } })
    const worker = start({ url: fake.url, dataDir: join(tempDir(), 'data') })
    try {
      await waitFor(() => fake.calls.length > 0, 5000)
      const from = Date.now()
      assert.deepEqual(await worker.stop('SIGTERM'), { code: null, signal: 'SIGTERM' })
      assert.ok(Date.now() - from < 1000)
    } finally {
      await worker.stop('SIGKILL')
      fake.close()
    }
  }
})

/** Every value that the public functions show, with its numbers as in exact(). */
async function everything(raw) {
  const read = async (fn, payload) => {
    const { result, error } = await raw.call('state::' + fn, payload, 'default')
    assert.equal(error, undefined, fn)
    return result
  }
  const all = {}
  for (const scope of (await read('list_groups', {})).groups.sort()) {
    all[scope] = {}
    for (const key of (await read('list_keys', { scope })).keys.sort()) all[scope][key] = await read('get', { scope, key })
  }
  return all
}

test('swaps with the Rust worker', async () => {
  const dataDir = join(tempDir(), 'data')
  const own = await startEngine()
  const tenant = client(own.url, 'tenant-a')
  const raw = await exactClient(own.url)
  const workers = []
  // One folder, one configuration entry and no namespace. The save interval is long: only the stop saves.
  const start = (run) => {
    workers.push(run({ url: own.url, dataDir, saveMs: 60000, configName: 'state', namespace: '' }))
    return workers.at(-1)
  }
  const call = (functionId, payload) => tenant.call(functionId, payload, 'default')
  const state = (fn, payload) => call('state::' + fn, payload)
  const mine = (verb, scope, more) => call('tenant-a::state::' + verb, { scope, key: 'k', ...more })
  const claim = (...scopes) => call('state::claim-namespace', { functions_prefix: 'tenant-a', scopes })
  const arrive = (id, key) => state('barrier', { event: { key }, condition_config: { id, expect: 2 } })
  const closed = async (scope) => {
    const tries = [
      ['get'], ['set', { value: 0 }], ['delete'], ['list'], ['list_keys'], ['update', { ops: [{ type: 'set', path: '', value: 0 }] }],
      ['compare-and-set', { value: 0 }],
    ]
    for (const [fn, more] of tries) {
      await assert.rejects(state(fn, { scope, key: 'k', ...more }), /RESERVED_SCOPE/, fn)
    }
  }
  const events = []
  // Waits for the event too: each worker must send it before it stops.
  const set = async (scope, key, value) => {
    await state('set', { scope, key, value })
    await waitFor(() => events.some((event) => event.scope === scope && event.key === key), 5000)
  }
  const calls = []
  const swaps = []
  let probing = true
  let probe
  /** Stops a worker, starts the other one when a call has found nobody, and waits until it serves. */
  const swap = async (worker, run) => {
    const stopped = Date.now()
    assert.deepEqual(await worker.stop('SIGTERM'), { code: 0, signal: null })
    const gone = Date.now()
    await waitFor(() => calls.some(({ from, error }) => from > gone && error), 5000)
    const started = Date.now()
    const next = start(run)
    const serving = await waitFor(() => calls.find(({ from, error }) => from > started && !error), 10000)
    swaps.push({ stopped, serving: serving.to })
    await ready(tenant, 'default')
    return next
  }
  try {
    let worker = start(startRust)
    await ready(tenant, 'default')
    const observer = tenant.observe('state::on-changed', 'default', ({ input }) => events.push(input))
    await waitFor(() => observer.state === 'active', 5000)

    await set('s', 'steady', 'always')
    probe = (async () => {
      while (probing) {
        const from = Date.now()
        const reply = await state('get', { scope: 's', key: 'steady' }).then((value) => ({ value }), (error) => ({ error }))
        calls.push({ from, to: Date.now(), ...reply })
        await sleep(10)
      }
    })()
    await set('s', 'deep', { b: 1, a: 'ação 😀', list: [1, null, true, {}, []] })
    await set('s', 'large', num('18446744073709551615'))
    await set('s', 'float', num('1.0'))
    await set('s', 'null', null)
    await set('a/b é .', 'k/..', 'odd names')
    await state('update', { scope: 'n', key: 'count', ops: [{ type: 'increment', path: '', by: 2 }] })
    await set('gone', 'k', 1)
    await state('delete', { scope: 'gone', key: 'k' })
    assert.equal((await claim('ledger')).claimed, true)
    assert.equal((await mine('compare-and-set', 'ledger', { value: 7 })).swapped, true)
    assert.notEqual((await arrive('join', 'a')).decision, 'allow')
    const fromRust = await everything(raw)
    // A scope that lost its last key is listed, without a file, until a restart. So for both workers.
    assert.deepStrictEqual(fromRust.gone, {})
    delete fromRust.gone
    assert.deepEqual(Object.keys(fromRust), ['a/b é .', 'n', 's'])

    worker = await swap(worker, startBlood)
    assert.deepStrictEqual(await everything(raw), fromRust)
    await closed('ledger')
    assert.equal(await mine('get', 'ledger'), 7)
    assert.deepEqual(await mine('list', 'ledger'), [7])
    assert.equal((await mine('compare-and-set', 'ledger', { expected: 7, value: 8 })).swapped, true)
    assert.equal((await claim('ledger')).claimed, false)
    const joined = await arrive('join', 'b')
    assert.equal(joined.decision, 'allow')
    assert.deepEqual(joined.payload, { results: { a: { key: 'a' }, b: { key: 'b' } } })
    const repeated = await arrive('join', 'b')

    await set('s', 'from blood', { z: 'ü', a: num('2.50') })
    await state('update', { scope: 'n', key: 'count', ops: [{ type: 'increment', path: '', by: 3 }] })
    await state('delete', { scope: 's', key: 'null' })
    await set('new/scope é', 'k', num('-9223372036854775808'))
    assert.equal((await claim('vault')).claimed, true)
    assert.equal((await mine('compare-and-set', 'vault', { value: 'blood' })).swapped, true)
    assert.notEqual((await arrive('join again', 'a')).decision, 'allow')
    await set('gone too', 'k', 1)
    await state('delete', { scope: 'gone too', key: 'k' })
    const fromBlood = await everything(raw)
    assert.deepStrictEqual(fromBlood['gone too'], {})
    delete fromBlood['gone too']
    assert.equal(fromBlood.n.count, 'int 5')

    await swap(worker, startRust)
    assert.deepStrictEqual(await everything(raw), fromBlood)
    for (const [scope, value] of [['ledger', 8], ['vault', 'blood']]) {
      await closed(scope)
      assert.equal(await mine('get', scope), value)
    }
    assert.deepStrictEqual(await arrive('join', 'b'), repeated)
    const again = await arrive('join again', 'b')
    assert.equal(again.decision, 'allow')
    assert.deepEqual(again.payload, { results: { a: { key: 'a' }, b: { key: 'b' } } })
    await set('s', 'from rust again', 1)

    probing = false
    await probe
    for (const { from, to, value, error } of calls) {
      if (!error) assert.equal(value, 'always')
      else assert.ok(swaps.some(({ stopped, serving }) => to >= stopped && from <= serving), 'failed outside a swap: ' + error.message)
    }
  } catch (error) {
    error.message += workers.map((worker) => '\n--- worker log\n' + worker.logs.slice(-2000)).join('')
    throw error
  } finally {
    probing = false
    await probe
    for (const worker of workers) await worker.stop()
    raw.close()
    await tenant.close()
    await own.stop()
  }
})

// These two run no worker: one with a wrong address would go to the port of a real engine.
test('gives no test the address of a real engine', () => {
  for (const variables of [{}, { III_URL: '' }, { III_URL: undefined }, { III_URL: 'undefined' }]) {
    assert.equal(childEnv(variables).III_URL, 'ws://127.0.0.1:1', JSON.stringify(variables))
  }
  assert.equal(childEnv({ III_URL: 'ws://127.0.0.1:2' }).III_URL, 'ws://127.0.0.1:2')
})

test('never picks the port of a real engine', async () => {
  const offered = [49134, 49134, 50000]
  assert.equal(await freePort(async () => offered.shift()), 50000)
})

test('runs the workers outside the checkout', async () => {
  const fake = await startFakeEngine({ answers: { 'configuration::ensure': () => undefined } })
  const workers = [startRust, startBlood].map((start) => start({ url: fake.url, dataDir: join(tempDir(), 'data') }))
  try {
    for (const { proc } of workers) {
      await waitFor(() => readlinkSync('/proc/' + proc.pid + '/cwd').startsWith(join(tmpdir(), 'state-blood-')), 5000)
    }
  } finally {
    for (const worker of workers) await worker.stop('SIGKILL')
    fake.close()
  }
})

test('does not connect a client without an address', () => {
  const before = process.env.III_URL
  // What the SDK reads without an address, before it takes the port of a real engine.
  process.env.III_URL = 'ws://127.0.0.1:1'
  try {
    for (const url of ['', undefined]) assert.throws(() => void client(url).close(), /needs an address/)
  } finally {
    if (before === undefined) delete process.env.III_URL
    else process.env.III_URL = before
  }
})

test('stops an engine that does not open its port', async () => {
  const command = join(tempDir(), 'iii')
  writeFileSync(command, '#!/bin/sh\necho "no port from pid $$"\nexec sleep 10\n', { mode: 0o755 })
  const error = await startEngine({ command, ms: 500 }).then(assert.fail, (error) => error)
  const [, pid] = /engine did not start:\nno port from pid (\d+)/.exec(error.message)
  assert.throws(() => process.kill(Number(pid), 0), { code: 'ESRCH' })
})

test('takes a relative III_BIN', () => {
  const name = process.env.III_BIN ?? 'iii'
  const found = name.includes('/') ? resolve(name) : process.env.PATH.split(':').map((dir) => join(dir, name)).find(existsSync)
  const dir = tempDir()
  symlinkSync(found, join(dir, 'iii'))
  // lib.mjs reads III_BIN when it loads, so this needs a process of its own.
  const lib = JSON.stringify(new URL('./lib.mjs', import.meta.url).href)
  const script = 'const { startEngine } = await import(' + lib + '); await (await startEngine()).stop()'
  const env = { ...process.env, III_BIN: './iii' }
  const run = spawnSync(process.execPath, ['--input-type=module', '-e', script], { cwd: dir, env, encoding: 'utf8', timeout: 30000 })
  assert.equal(run.status, 0, run.stderr)
})

test('shows up in iii ps', async () => {
  assert.notEqual(childEnv().HOME, userInfo().homedir)
  const run = async (start, home, body) => {
    const dataDir = join(tempDir(), 'data')
    const worker = start({ url: engine.url, dataDir, namespace: 'ps', configName: entryOf(dataDir), env: { HOME: home, III_NAMESPACE: 'ps' } })
    try {
      await ready(c, 'ps')
      // The Rust worker listens for signals a moment after it serves.
      await sleep(200)
      await body(worker)
      assert.deepEqual(await worker.stop('SIGTERM'), { code: 0, signal: null })
    } catch (error) {
      error.message += '\n--- worker log\n' + worker.logs
      throw error
    } finally {
      await worker.stop('SIGKILL')
    }
  }
  const seen = []
  for (const [start, sdk] of [[startRust, 'rust'], [startBlood, 'blood']]) {
    const home = tempDir()
    const dir = join(home, '.iii', 'run')
    let path
    const from = Date.now()
    await run(start, home, (worker) => {
      path = join(dir, 'worker-' + worker.proc.pid + '-1.json')
      const { started_at, ...marker } = JSON.parse(readFileSync(path, 'utf8'))
      assert.deepEqual(marker, { pid: worker.proc.pid, url: engine.url, name: 'state', sdk })
      assert.ok(Number.isInteger(started_at) && started_at >= from && started_at <= Date.now(), String(started_at))
      assert.deepEqual(readdirSync(dir), [basename(path)])
      seen.push([Object.keys({ started_at, ...marker }).sort(), ...[join(home, '.iii'), dir, path].map((p) => statSync(p).mode)])
    })
    assert.equal(existsSync(path), false, sdk)
  }
  assert.deepEqual(seen[1], seen[0])

  // A HOME where nothing can be written: here a file, which stops also root.
  const home = join(tempDir(), 'home')
  writeFileSync(home, '')
  await run(startBlood, home, async (worker) => {
    await c.call('state::set', { scope: 's', key: 'k', value: 1 }, 'ps')
    assert.equal(await c.call('state::get', { scope: 's', key: 'k' }, 'ps'), 1)
    assert.doesNotMatch(worker.logs, /marker|\.iii/)
  })
})

/** Stops the worker with SIGTERM. It must save all and leave in time. A worker that waits for its socket needs about
 * 8 s when nothing answers, and 60 s in a message. A busy disk can hold any worker for some seconds. */
async function stopsInTime(worker, ms = 5000) {
  const timer = setTimeout(() => worker.proc.kill('SIGKILL'), ms)
  const end = await worker.stop('SIGTERM')
  clearTimeout(timer)
  assert.deepEqual(end, { code: 0, signal: null })
}

/** Resolves when the process has done nothing for 300 ms: it waits for a socket, a disk or a call. */
async function idle({ proc }) {
  // User and system time, after the name, which can have spaces.
  const cpu = () => readFileSync('/proc/' + proc.pid + '/stat', 'utf8').split(') ')[1].split(' ').slice(11, 13).join()
  for (let before; before !== (before = cpu()); ) await sleep(300)
}

test('stops in time while the engine reads nothing', () => {
  const dataDir = join(tempDir(), 'data')
  return withFakeEngine(async (_, link, worker) => {
    invoke(link, 'i0', 'state::set', { scope: 's', key: 'small', value: 1 })
    await replyTo(link, 'i0')
    // The reply has the value, so it stops halfway.
    link.ws.pause()
    invoke(link, 'i1', 'state::set', { scope: 's', key: 'large', value: 'x'.repeat(40 * 1024 * 1024) })
    await sleep(500)
    await idle(worker)
    assert.deepEqual(readdirSync(dataDir), [])
    await stopsInTime(worker, 30000)
    const saved = readFileSync(join(dataDir, 's.bin'), 'latin1')
    assert.ok(saved.includes('"small":1') && saved.length > 40 * 1024 * 1024)
  }, { dataDir })
})

test('ends the save that runs when it stops while the engine reads nothing', () => {
  const dataDir = join(tempDir(), 'data')
  const held = join(dataDir, 'held.bin.tmp')
  return withFakeEngine(async (_, link, worker) => {
    // The writer waits here until somebody reads what it writes.
    assert.equal(spawnSync('mkfifo', [held]).status, 0)
    invoke(link, 'i0', 'state::set', { scope: 'held', key: 'k', value: 1 })
    await replyTo(link, 'i0')
    await sleep(500)
    link.ws.pause()
    invoke(link, 'i1', 'state::set', { scope: 's', key: 'large', value: 'x'.repeat(40 * 1024 * 1024) })
    await sleep(1000)
    const stopped = stopsInTime(worker, 30000)
    await sleep(1500)
    assert.equal(worker.proc.exitCode, null)
    assert.match(spawnSync('cat', [held], { encoding: 'latin1', timeout: 1000 }).stdout, /"k":1/)
    await stopped
    assert.deepEqual(readdirSync(dataDir).sort(), ['held.bin', 's.bin'])
    assert.ok(statSync(join(dataDir, 's.bin')).size > 40 * 1024 * 1024)
  }, { dataDir, saveMs: 200 })
})

test('stops in time while the engine does not answer the upgrade', async () => {
  const dataDir = join(tempDir(), 'data')
  const relay = await startRelay(engine.url)
  try {
    await withWorker({ url: relay.url, dataDir, saveMs: 60000 }, async (worker) => {
      await call('set', { scope: 's', key: 'k', value: 42 })
      relay.silence()
      await waitFor(() => /lost the connection/.test(worker.logs), 5000)
      // An attempt starts after 2 s at most, and takes 10 s.
      await sleep(2500)
      assert.doesNotMatch(worker.logs, /cannot connect/)
      await stopsInTime(worker)
      assert.match(readFileSync(join(dataDir, 's.bin'), 'latin1'), /"k":42/)
    })
  } finally {
    relay.close()
  }
})

/** Listens on the port and takes no connection: the kernel drops the SYN of each new one. The process
 * blocks right after listen, so it never accepts, and a few connections fill its queue. */
async function deafAddress(port) {
  const code = `require('net').createServer().listen({ port: ${port}, host: '127.0.0.1', backlog: 1 }, () => {
    require('fs').writeSync(1, 'listening')
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0)
  })`
  const proc = spawn(process.execPath, ['-e', code], { stdio: ['ignore', 'pipe', 'inherit'] })
  const queue = []
  const close = () => (queue.forEach((socket) => socket.destroy()), proc.kill('SIGKILL'))
  try {
    await once(proc.stdout, 'data', { signal: AbortSignal.timeout(5000) })
    for (let taken = true; taken && queue.length < 16; ) {
      const socket = createConnection(port, '127.0.0.1').on('error', () => {})
      queue.push(socket)
      taken = await once(socket, 'connect', { signal: AbortSignal.timeout(300) }).then(() => true, () => false)
    }
    // The one that waits would count as an attempt of the worker.
    queue.pop().destroy()
  } catch (error) {
    close()
    throw error
  }
  return { close }
}

/** How many connections to this port wait for the answer to their SYN. */
const unanswered = (port) => {
  const remote = ':' + port.toString(16).toUpperCase().padStart(4, '0')
  return readFileSync('/proc/net/tcp', 'utf8').split('\n').map((line) => line.trim().split(/\s+/))
    .filter(([, , to, state]) => to?.endsWith(remote) && state === '02').length
}

test('stops in time while the address of the engine does not answer', () => {
  const dataDir = join(tempDir(), 'data')
  return withFakeEngine(async (fake, link, worker) => {
    invoke(link, 'i0', 'state::set', { scope: 's', key: 'k', value: 42 })
    await replyTo(link, 'i0')
    const port = Number(new URL(fake.url).port)
    fake.close()
    const deaf = await deafAddress(port)
    try {
      await waitFor(() => unanswered(port) === 1, 8000)
      assert.deepEqual(readdirSync(dataDir), [])
      await stopsInTime(worker)
      assert.match(readFileSync(join(dataDir, 's.bin'), 'latin1'), /"k":42/)
    } finally {
      deaf.close()
    }
  }, { dataDir })
})

test('connects again while a save hangs', async () => {
  const dataDir = join(tempDir(), 'data')
  const relay = await startRelay(engine.url)
  const saved = () => readdirSync(dataDir).filter((file) => file.endsWith('.bin')).length
  const again = (ms) => waitFor(async () => (await call('get', { scope: 'a', key: 'k' })) === 1, ms)
  try {
    await withWorker({ url: relay.url, dataDir, saveMs: 3000 }, async (worker) => {
      // The writer waits at the first scope until somebody reads what it writes.
      assert.equal(spawnSync('mkfifo', [join(dataDir, 'a.bin.tmp')]).status, 0)
      await call('set', { scope: 'a', key: 'k', value: 1 })
      for (let i = 0; i < 40; i++) await call('set', { scope: 's' + i, key: 'k', value: i })
      await sleep(3500)
      assert.equal(saved(), 0)
      const from = Date.now()
      relay.cut()
      await again(15000)
      // A save that only takes its time comes first.
      assert.ok(Date.now() - from > 5000)
      relay.cut()
      await again(5000)
      assert.equal(worker.logs.match(/the save has not ended/g).length, 1)

      // This attempt takes 10 s. The disk works again meanwhile, and the next attempt does not come before the scopes.
      relay.silence()
      await sleep(3000)
      assert.match(spawnSync('cat', [join(dataDir, 'a.bin.tmp')], { encoding: 'latin1', timeout: 5000 }).stdout, /"k":1/)
      await waitFor(() => saved() === 41, 12000)
    })
  } finally {
    relay.close()
  }
})

test('answers an error too long to send', () =>
  withFakeEngine(async (_, link) => {
    // The error repeats the text, and there each quotation mark takes four bytes.
    invoke(link, 'i0', 'state::update', { scope: 's', key: 'k', ops: '"'.repeat(20_000_000) })
    await waitFor(() => link.replies().length === 1, 10000)
    const { invocation_id, error, matched } = link.replies()[0]
    assert.deepEqual([invocation_id, error.code, matched], ['i0', 'payload_too_large', []])
  }))

test('says why the live settings stop', () =>
  withFakeEngine(async (_, link, worker) => {
    const { id } = link.messages.find(({ type, source }) => type === 'observe' && source.function_id === 'configuration::on-updated')
    link.send({ type: 'observeresult', id, state: 'pending', warnings: ['no such path'] })
    link.send({ type: 'observeresult', id, state: 'error', error: { code: 'FORBIDDEN', message: 'not you' } })
    await waitFor(() => /cannot observe configuration::on-updated: FORBIDDEN: not you/.test(worker.logs), 5000)
    assert.match(worker.logs, /the engine warns about observing configuration::on-updated: no such path/)
  }))

test('goes on saving while many calls wait', async () => {
  const dataDir = join(tempDir(), 'data')
  mkdirSync(dataDir)
  const keys = Object.fromEntries(Array.from({ length: 300_000 }, (_, i) => ['k' + i, i]))
  writeFileSync(join(dataDir, 'large.bin'), scopeFile(JSON.stringify(keys)))
  await withFakeEngine(async (_, link) => {
    // The worker reads all of these at once, and each list takes long.
    link.ws._socket.cork()
    invoke(link, 'i0', 'state::set', { scope: 's', key: 'k', value: 1 })
    for (let i = 1; i <= 25; i++) invoke(link, 'i' + i, 'state::list_keys', { scope: 'large' })
    link.ws._socket.uncork()
    await waitFor(() => existsSync(join(dataDir, 's.bin')), 10000)
    const before = link.replies().length
    await replyTo(link, 'i25', 20000)
    assert.ok(before < 20, before + ' replies came before the save')
  }, { dataDir, saveMs: 100 })
})

test('every caller gets an answer when the connection ends in a group of replies', async () => {
  // After a normal end, one more write seems to work, and what it holds is gone. A reply can go out again, an event
  // cannot.
  for (const [end, observed] of [['terminate', false], ['reset', false], ['reset', true]]) {
    await withFakeEngine(async (fake, first, worker) => {
      invoke(first, 'before', 'state::set', { scope: 's', key: 'k', value: 'x'.repeat(2000) })
      if (observed) first.send(observing('observeradded', 'on-changed', { observer: { id: 'o1' } }))
      await replyTo(first, 'before')
      // Small calls with small replies, and each tenth one leaves a mark. The engine reads no more, so one of the
      // writes stops halfway.
      first.ws.pause()
      first.ws._socket.cork()
      const total = 10_000
      for (let i = 0; i < total; i++) {
        if (i % 10) invoke(first, 'i' + i, 'state::get', { scope: 's', key: 'k' })
        else invoke(first, 'i' + i, 'state::set', { scope: 'marks', key: 'm' + i, value: i })
      }
      first.ws._socket.uncork()
      await sleep(500)
      await idle(worker)
      // The worker stands still while the engine reads all that did go out. So nothing is lost on the way.
      worker.proc.kill('SIGSTOP')
      first.ws.resume()
      for (let seen = -1; seen !== (seen = first.messages.length); ) await sleep(500)
      if (end === 'reset') first.ws._socket.resetAndDestroy()
      else first.ws.terminate()
      worker.proc.kill('SIGCONT')
      const second = await fake.link(1)
      if (observed) second.send(taken('on-changed', 'o1'))
      invoke(second, 'marks', 'state::list_keys', { scope: 'marks' })
      const { keys } = await replyTo(second, 'marks')
      const last = Math.max(...keys.map((key) => Number(key.slice(1))))
      const answered = [first, second].map((link) => new Set(link.replies().map(({ invocation_id }) => invocation_id)))
      assert.ok(answered[1].size > 1 && last < total - 10, 'the connection did not end in the middle')
      const missing = Array.from({ length: last + 1 }, (_, i) => 'i' + i).filter((id) => !answered.some((ids) => ids.has(id)))
      assert.deepEqual(missing, [], end)
      const events = [first, second].flatMap(({ messages }) => messages.filter(({ type, function_id }) => type === 'invokefunction' && function_id === 'state::on-changed'))
      assert.deepEqual(events.map(({ data }) => data.key).sort(), observed ? keys.sort() : [])
    })
  }
})

test('a reply does not wait for a timer', () =>
  withFakeEngine(async (_, link) => {
    const times = []
    for (let i = 0; i < 9; i++) {
      // The worker reads both at once, and the ping has no reply that would take the first one along.
      link.ws._socket.cork()
      invoke(link, 'i' + i, 'state::get', { scope: 's', key: 'k' })
      link.ws.pong()
      const from = performance.now()
      link.ws._socket.uncork()
      while (link.replies().length === i) await sleep(1)
      times.push(performance.now() - from)
    }
    const median = times.sort((a, b) => a - b)[4]
    assert.ok(median < 100, median + ' ms')
  }))

test('answers after the reconnection what came with the end of a connection', () =>
  withFakeEngine(async (fake, first) => {
    const ids = Array.from({ length: 5 }, (_, i) => 'i' + i)
    first.ws._socket.cork()
    for (const id of ids) invoke(first, id, 'state::get', { scope: 's', key: 'k' })
    first.ws.close()
    first.ws._socket.uncork()
    const second = await fake.link(1)
    assert.deepEqual([first, second].map((link) => link.replies().map(({ invocation_id }) => invocation_id)), [[], ids])
    // As all that did not go out: before the worker says what it is.
    const types = second.messages.map(({ type }) => type)
    assert.ok(types.lastIndexOf('invocationresult') < types.indexOf('invokefunction'), types.join())
  }))

test('events and other messages keep their place among the replies', () =>
  withFakeEngine(async (_, link) => {
    const from = link.messages.length
    const set = (id) => invoke(link, id, 'state::set', { scope: 's', key: 'k', value: id })
    // The worker reads all of it at once.
    link.ws._socket.cork()
    set('i0')
    set('i1')
    link.send({ type: 'ping' })
    set('i2')
    link.send(observing('observeradded', 'on-changed', { observer: { id: 'o1' } }))
    set('i3')
    set('i4')
    link.ws._socket.uncork()
    await replyTo(link, 'i4')
    assert.deepEqual(link.messages.slice(from).map(({ type, invocation_id, data }) => [type, invocation_id ?? data?.new_value ?? ''].join(' ').trim()), [
      'invocationresult i0', 'invocationresult i1', 'pong', 'invocationresult i2', 'observerack', 'invokefunction i3', 'invocationresult i3',
      'invokefunction i4', 'invocationresult i4',
    ])
  }))
