import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { IIIClient } from 'iii-sdk'
import { CONFIG_ID, type Settings, watchConfig } from '../src/configuration.ts'

type Request = { function_id: string; namespace?: string; payload: Record<string, any> }

class MockIII {
  readonly calls: Request[] = []
  readonly functions = new Map<string, () => Promise<unknown>>()
  readonly observed: Array<{ source: any; target: string }> = []
  stored: unknown = { agy_bin: '/opt/agy' }
  ensureFailures = 0
  getFailures = 0

  registerFunction(id: string, handler: () => Promise<unknown>) {
    this.functions.set(id, handler)
    return {}
  }

  observe(source: unknown, target: string) {
    this.observed.push({ source, target })
    return {}
  }

  async call(request: Request) {
    this.calls.push(request)
    if (request.function_id === 'configuration::ensure') {
      if (this.ensureFailures-- > 0) throw new Error('TIMEOUT: invocation timed out after 5000ms')
      return { action: 'seeded' }
    }
    if (request.function_id === 'configuration::get') {
      if (this.getFailures-- > 0) throw new Error('TIMEOUT: invocation timed out after 5000ms')
      return { value: this.stored }
    }
    throw new Error(`unexpected call ${request.function_id}`)
  }

  client(): IIIClient {
    return this as unknown as IIIClient
  }
}

test('watchConfig creates the entry, applies the stored value and reloads on every save', async () => {
  const iii = new MockIII()
  const applied: Settings[] = []
  await watchConfig(iii.client(), (value) => applied.push(value))

  const ensure = iii.calls[0]
  assert.equal(ensure.function_id, 'configuration::ensure')
  assert.equal(ensure.namespace, 'default')
  assert.equal(ensure.payload.id, CONFIG_ID)
  assert.equal(ensure.payload.name, 'Antigravity')
  assert.deepEqual(ensure.payload.metadata, { ui_form: 'provider-antigravity' })
  assert.deepEqual(ensure.payload.initial_value, { agy_bin: '' })
  assert.equal(ensure.payload.schema.additionalProperties, false)
  assert.equal(ensure.payload.schema.properties.agy_bin.type, 'string')
  assert.equal(ensure.payload.schema.properties.agy_bin.pattern, '^$|^/')
  const get = iii.calls[1]
  assert.deepEqual(
    [get.function_id, get.namespace, get.payload],
    ['configuration::get', 'default', { id: CONFIG_ID, raw: false }],
  )
  assert.deepEqual(applied, [{ agy_bin: '/opt/agy' }])

  assert.deepEqual(iii.observed, [
    {
      source: {
        function_id: 'configuration::on-updated',
        filters: { 'input.id': { $eq: CONFIG_ID }, 'input.event_type': { $eq: 'configuration:updated' } },
        capture: ['output'],
      },
      target: 'provider-antigravity::on-config-change',
    },
  ])
  iii.stored = { agy_bin: '' }
  assert.equal(await iii.functions.get('provider-antigravity::on-config-change')?.(), null)
  assert.deepEqual(applied.at(-1), { agy_bin: '' })
})

test('watchConfig runs on the defaults while configuration does not answer, and retries with backoff', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const iii = new MockIII()
  iii.ensureFailures = 2
  iii.getFailures = 1
  const applied: Settings[] = []
  await watchConfig(iii.client(), (value) => applied.push(value))
  assert.deepEqual(applied, [])
  assert.equal(iii.functions.size, 0)

  const settle = () => new Promise((resolve) => setImmediate(resolve))
  // ensure fails at 1 s, ensure answers but get fails at 3 s, both answer at 7 s.
  for (const [delay, calls] of [
    [1_000, 2],
    [2_000, 4],
    [4_000, 6],
  ]) {
    const before = iii.calls.length
    t.mock.timers.tick(delay - 1)
    await settle()
    assert.equal(iii.calls.length, before, `no retry before ${delay} ms`)
    t.mock.timers.tick(1)
    await settle()
    assert.equal(iii.calls.length, calls)
  }
  assert.deepEqual(
    iii.calls.map((call) => call.function_id),
    ['ensure', 'ensure', 'ensure', 'get', 'ensure', 'get'].map((name) => `configuration::${name}`),
  )
  assert.deepEqual(applied, [{ agy_bin: '/opt/agy' }])
  assert.ok(iii.functions.has('provider-antigravity::on-config-change'))
  assert.equal(iii.observed.length, 1)
})
