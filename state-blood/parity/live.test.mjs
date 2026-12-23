import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, readdirSync, readlinkSync, renameSync, rmdirSync, statSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { after, before, test } from 'node:test'
import {
  BOTH, childEnv, client, exactClient, freePort, kv, ready, sleep, startBlood, startEngine, startFakeEngine, startRelay, startRust, tempDir, waitFor,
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
async function withFakeEngine(body) {
  const fake = await startFakeEngine()
  const worker = startBlood({ url: fake.url, dataDir: join(tempDir(), 'data'), saveMs: 60000 })
  try {
    await body(fake, await fake.link(0))
  } catch (error) {
    error.message += '\n--- worker log\n' + worker.logs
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
    const types = [...ids.map(() => 'registerfunction'), ...Array(3).fill('invocationresult'), 'invokefunction']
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
        return { headers, data: { ...data, pid: 0 } }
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
