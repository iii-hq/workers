// @vitest-environment jsdom

import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { WORKERS_SETTLE_MS } from '@/lib/one-read'
import type { OperationSnapshot } from '@/pages/Workers/compose-api'
import {
  type HarnessStatus,
  isChatBlockedByHarness,
  useHarnessStatus,
} from './use-harness-status'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => client }))

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const harness = {
  id: 'w-1',
  name: 'harness',
  status: 'connected',
  function_count: 1,
  connected_at_ms: 1,
  active_invocations: 0,
}

const handlers = new Map<string, (payload: unknown) => void>()
const observers = new Map<string, string>()
let connected: boolean
let synchronous: boolean
let operation: OperationSnapshot
const client = {
  browserId: 'tab',
  on(id: string, handler: (payload: unknown) => void) {
    handlers.set(`${id}::tab`, handler)
    return () => handlers.delete(`${id}::tab`)
  },
  observe(source: string | { function_id: string }, target: string) {
    observers.set(
      target,
      typeof source === 'string' ? source : source.function_id,
    )
    return () => observers.delete(target)
  },
  call: vi.fn(async (fn: string, input: { operation_id?: string }) => {
    switch (fn) {
      case 'engine::functions::list':
        return { functions: [{ function_id: 'compose::add' }] }
      case 'engine::workers::list':
        return { workers: connected ? [harness] : [] }
      case 'compose::list':
        return { projects: [] }
      case 'compose::add':
        if (synchronous) return { status: 'started' }
        operation = {
          operation_id: input.operation_id ?? 'daemon-id',
          status: 'running',
          phase: 'starting',
          completed: 0,
          total: 1,
        }
        return {
          operation_id: operation.operation_id,
          status: 'accepted',
          requested: 1,
        }
      case 'compose::operation':
        return operation
      default:
        throw new Error(`function_not_found: ${fn}`)
    }
  }),
}

function emit(fn: string, payload: unknown) {
  for (const [target, source] of observers) {
    if (source === fn) handlers.get(target)?.(payload)
  }
}

function progress(status: OperationSnapshot['status'], detail: string) {
  const phase = status === 'running' ? 'starting' : 'finished'
  operation = { ...operation, status, phase, last_event: { phase, detail } }
  emit('compose::on-operation-progress', {
    operation_id: operation.operation_id,
    sequence: status === 'running' ? 1 : 2,
    phase,
    detail,
    terminal: status !== 'running',
  })
}

function connect() {
  connected = true
  emit('engine::on-workers-changed', {
    event: 'worker_metadata_updated',
    worker_id: harness.id,
  })
}

describe('installing the harness from chat', () => {
  let root: Root
  let status: HarnessStatus
  function Probe() {
    status = useHarnessStatus(true)
    return null
  }

  beforeEach(async () => {
    connected = false
    synchronous = false
    client.call.mockClear()
    root = createRoot(document.createElement('div'))
    await act(async () => root.render(createElement(Probe)))
    expect(isChatBlockedByHarness(status)).toBe(true)
  })
  /** Until the workers were read again for an event. */
  const settle = () =>
    act(
      async () =>
        new Promise((done) => setTimeout(done, WORKERS_SETTLE_MS + 50)),
    )
  afterEach(async () => {
    act(() => root.unmount())
    // The whole page shares that read: the next test must not join it.
    await settle()
  })

  it('keeps send blocked through acceptance, progress and success until registration', async () => {
    await act(async () => status.install())
    expect(status).toMatchObject({
      present: false,
      installing: true,
      action: 'add',
    })
    expect(isChatBlockedByHarness(status)).toBe(true)
    expect(client.call).toHaveBeenCalledWith(
      'compose::add',
      expect.objectContaining({
        workers: ['harness'],
        operation_id: expect.any(String),
      }),
      expect.anything(),
    )

    await act(async () => progress('running', 'Preparing harness'))
    expect(status.note).toContain('Preparing harness')
    await act(async () => progress('succeeded', 'Ready'))
    expect(status.installing).toBe(true)
    expect(status.present).toBe(false)
    expect(status.note).toContain('harness')
    expect(isChatBlockedByHarness(status)).toBe(true)

    await act(async () => connect())
    expect(status).toMatchObject({
      present: true,
      installing: false,
      note: null,
      error: null,
    })
    expect(isChatBlockedByHarness(status)).toBe(false)
  })

  it('does not unlock on a connection before the terminal event', async () => {
    await act(async () => status.install())
    await act(async () => connect())
    expect(isChatBlockedByHarness(status)).toBe(true)
    await act(async () => progress('succeeded', 'Ready'))
    expect(isChatBlockedByHarness(status)).toBe(false)
  })

  it('shows the terminal failure and lets a retry install the worker', async () => {
    await act(async () => status.install())
    await act(async () => progress('failed', 'Package unavailable'))
    expect(status).toMatchObject({
      action: 'add',
      installing: false,
      error: 'package unavailable',
      note: null,
    })
    expect(isChatBlockedByHarness(status)).toBe(true)

    await act(async () => status.retry())
    expect(status.error).toBeNull()
    expect(status.installing).toBe(true)
    await act(async () => progress('succeeded', 'Ready'))
    await act(async () => connect())
    expect(isChatBlockedByHarness(status)).toBe(false)
  })

  it('waits for registration even when Compose finishes inline', async () => {
    synchronous = true
    await act(async () => status.install())
    expect(isChatBlockedByHarness(status)).toBe(true)
    await act(async () => connect())
    await settle()
    expect(isChatBlockedByHarness(status)).toBe(false)
    expect(client.call.mock.calls.map(([fn]) => fn)).not.toContain(
      'compose::operation',
    )
  })
})
