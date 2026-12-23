import assert from 'node:assert/strict'
import { existsSync, mkdirSync, readdirSync, renameSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { client, ready, sleep, startBlood, startEngine, startFakeEngine, startRelay, tempDir, waitFor } from './lib.mjs'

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

/** Runs body against a fresh worker and shows the worker's log when it fails. */
async function withWorker(options, body) {
  const worker = startBlood({ url: engine.url, dataDir: join(tempDir(), 'data'), ...options })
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
    const types = [...Array(8).fill('registerfunction'), ...Array(3).fill('invocationresult'), 'invokefunction']
    assert.deepEqual(messages.slice(1).map(({ type }) => type), types)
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
  const worker = startBlood({ url: relay.url, dataDir: join(tempDir(), 'data') })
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
    const second = startBlood({ url: engine.url, dataDir: join(tempDir(), 'data') })
    assert.equal((await second.exited).code, 1)
    assert.match(second.logs, /WORKER_NAMESPACE_CONFLICT/)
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
