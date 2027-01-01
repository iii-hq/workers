// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

type Reply = { workers: Array<{ name: string }> }
type ComposeList = {
  projects: Array<{
    file?: string
    containers: Array<{ container: string; state: string }>
  }>
}

const client = vi.hoisted(() => {
  const handlers = new Map<string, (payload: unknown) => void>()
  const reads: Array<(reply: Reply) => void> = []
  const state = {
    // What `compose::list` answers: no project by default.
    compose: { projects: [] } as ComposeList,
    // What `compose::up` answers.
    up: { status: 'ok' } as { status: 'ok' | 'failed' },
    // Answer the install preflight immediately, then defer its failure re-check.
    beforeAdd: false,
    // The connection broke: no answer comes, only the call's own limit.
    silent: false,
  }
  return {
    handlers,
    reads,
    state,
    browserId: 'tab',
    on: (id: string, handler: (payload: unknown) => void) => {
      handlers.set(id, handler)
      return () => handlers.delete(id)
    },
    observe: vi.fn(() => vi.fn()),
    call: vi.fn(
      (fn: string, _input?: unknown, limit?: { timeoutMs?: number }) => {
        if (fn === 'engine::functions::list') {
          return Promise.resolve({
            functions: [{ function_id: 'compose::add' }],
          })
        }
        if (fn === 'compose::add') {
          state.beforeAdd = false
          return Promise.reject(new Error('timed out'))
        }
        if (fn === 'compose::list') return Promise.resolve(state.compose)
        if (fn === 'compose::up') return Promise.resolve(state.up)
        if (fn !== 'engine::workers::list') {
          return Promise.reject(new Error(`function_not_found: ${fn}`))
        }
        if (state.beforeAdd) return Promise.resolve({ workers: [] })
        if (state.silent) {
          return new Promise<Reply>((_, fail) =>
            setTimeout(
              () => fail(new Error('TIMEOUT')),
              limit?.timeoutMs ?? 300_000,
            ),
          )
        }
        // Pending presence reads can be delivered in any order.
        return new Promise<Reply>((resolve) => reads.push(resolve))
      },
    ),
  }
})
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => client }))

import { WORKERS_SETTLE_MS } from '@/lib/one-read'
import { isChatBlockedByHarness, useHarnessStatus } from './use-harness-status'
import { useWorkerPresence } from './use-worker-presence'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const flush = () => act(async () => {})
/** Until the reads that wait for the rest of a burst have begun. */
const settle = () =>
  act(
    async () => new Promise((done) => setTimeout(done, WORKERS_SETTLE_MS + 50)),
  )
const listed = (...names: string[]): Reply => ({
  workers: names.map((name) => ({ name })),
})
/** The hook's `engine::on-workers-changed` handler (not its compose one). */
const workersHandler = () =>
  [...client.handlers.entries()].find(([id]) => !id.includes('compose'))?.[1]
const reset = () => {
  client.handlers.clear()
  client.reads.length = 0
  client.call.mockClear()
  client.state.beforeAdd = false
  client.state.silent = false
  client.state.compose = { projects: [] }
  client.state.up = { status: 'ok' }
}

// The whole page shares the read: one that is left without an answer would hold
// up the next test.
afterEach(async () => {
  do {
    for (const reply of client.reads.splice(0)) reply(listed())
    await settle()
  } while (client.reads.length > 0)
})

async function repliesToTwoWorkers(
  usePresent: () => boolean,
  name: string,
): Promise<boolean[]> {
  reset()
  const seen: boolean[] = []
  function Probe() {
    seen.push(usePresent())
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await flush()
  await act(async () => client.reads.shift()?.(listed()))

  // A worker that connects and says its name is one read.
  const handler = workersHandler()
  handler?.({ event: 'worker_connected', worker_id: 'w-1' })
  handler?.({ event: 'worker_metadata_updated', worker_id: 'w-1' })
  await settle()
  expect(client.reads).toHaveLength(1)
  // One that comes while that read is on its way is read after it.
  handler?.({ event: 'worker_connected', worker_id: 'w-2' })
  await settle()
  expect(client.reads).toHaveLength(1)
  await act(async () => client.reads.shift()?.(listed()))
  await act(async () => client.reads.shift()?.(listed(name)))

  act(() => root.unmount())
  return seen
}

describe('presence re-reads', () => {
  it('useWorkerPresence reads once for a burst, and ends with the newest answer', async () => {
    const seen = await repliesToTwoWorkers(
      () =>
        useWorkerPresence({
          workerName: 'shell',
          watchFnId: 'ade::test-watch',
          enabled: true,
        }).present,
      'shell',
    )
    expect(seen.at(-1)).toBe(true)
  })

  it('useHarnessStatus reads once for a burst, and ends with the newest answer', async () => {
    const seen = await repliesToTwoWorkers(
      () => useHarnessStatus(true).present,
      'harness',
    )
    expect(seen.at(-1)).toBe(true)
  })

  async function failedInstall() {
    reset()
    let status: ReturnType<typeof useHarnessStatus>
    function Probe() {
      status = useHarnessStatus(true)
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Probe />))
    await flush()
    await act(async () => client.reads.shift()?.(listed()))

    client.state.beforeAdd = true
    await act(async () => status.install())
    expect(client.reads).toHaveLength(1)
    return { root, status: () => status }
  }

  it('useHarnessStatus lets a re-read issued during the install re-check win', async () => {
    const { root, status } = await failedInstall()
    const handler = workersHandler()
    handler?.({ event: 'worker_disconnected', worker_id: 'w-1' })
    await settle()
    await act(async () => client.reads.shift()?.(listed('harness')))
    await act(async () => client.reads.shift()?.(listed()))

    expect(status().present).toBe(false)
    act(() => root.unmount())
  })

  it('clears the failed install and unlocks send when harness joins externally', async () => {
    const { root, status } = await failedInstall()
    await act(async () => client.reads.shift()?.(listed()))
    expect(status().error).toContain('timed out')
    expect(isChatBlockedByHarness(status())).toBe(true)

    workersHandler()?.({ event: 'worker_metadata_updated', worker_id: 'w-1' })
    await settle()
    await act(async () => client.reads.shift()?.(listed('harness')))
    expect(status().error).toBeNull()
    expect(status().action).toBeNull()
    expect(isChatBlockedByHarness(status())).toBe(false)
    act(() => root.unmount())
  })

  it('clears a failure once a newer read confirms harness', async () => {
    const { root, status } = await failedInstall()
    workersHandler()?.({ event: 'worker_connected', worker_id: 'w-1' })
    await settle()
    await act(async () => client.reads.shift()?.(listed()))
    await act(async () => client.reads.shift()?.(listed('harness')))
    expect(status().present).toBe(true)
    expect(status().error).toBeNull()
    expect(isChatBlockedByHarness(status())).toBe(false)
    act(() => root.unmount())
  })

  it('reads again soon after a read that never got its answer', async () => {
    reset()
    vi.useFakeTimers()
    client.state.silent = true
    let present = false
    function Probe() {
      present = useWorkerPresence({
        workerName: 'shell',
        watchFnId: 'ade::test-watch',
        enabled: true,
      }).present
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Probe />))
    await flush()
    client.state.silent = false
    workersHandler()?.({ event: 'worker_metadata_updated', worker_id: 'w-1' })
    await act(async () => void (await vi.advanceTimersByTimeAsync(11_000)))
    expect(client.reads).toHaveLength(1)
    await act(async () => client.reads.shift()?.(listed('shell')))
    vi.useRealTimers()
    expect(present).toBe(true)
    act(() => root.unmount())
  })

  it('reads once for all that follow the workers', async () => {
    reset()
    const present: Record<string, boolean> = {}
    function Follows({ name }: { name: string }) {
      present[name] = useWorkerPresence({
        workerName: name,
        watchFnId: `ade::${name}-watch`,
        enabled: true,
      }).present
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () =>
      root.render(
        <>
          <Follows name="shell" />
          <Follows name="memory" />
        </>,
      ),
    )
    await flush()
    expect(client.reads).toHaveLength(1)
    await act(async () => client.reads.shift()?.(listed('shell')))
    expect(present).toEqual({ shell: true, memory: false })

    for (const tell of client.handlers.values())
      for (const event of ['worker_connected', 'worker_metadata_updated'])
        tell({ event, worker_id: 'w-1' })
    await settle()
    expect(client.reads).toHaveLength(1)
    await act(async () => client.reads.shift()?.(listed('memory')))
    expect(present).toEqual({ shell: false, memory: true })
    act(() => root.unmount())
  })
})

describe('a declared but stopped harness', () => {
  const declared = (state: string): ComposeList => ({
    projects: [
      {
        file: '/proj/worker-compose.yaml',
        containers: [{ container: 'harness', state }],
      },
    ],
  })

  async function mount() {
    let status: ReturnType<typeof useHarnessStatus> | undefined
    function Probe() {
      status = useHarnessStatus(true)
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Probe />))
    await flush()
    return { root, status: () => status }
  }

  it('reads as stopped, not missing, and starts with compose::up', async () => {
    reset()
    client.state.compose = declared('stopped')
    const { root, status } = await mount()
    await act(async () => client.reads.shift()?.(listed()))

    expect(status()?.present).toBe(false)
    expect(status()?.stopped).toBe(true)
    expect(status()?.installing).toBe(false)

    await act(async () => status()?.start())
    await flush()
    expect(client.call).toHaveBeenCalledWith(
      'compose::up',
      { file: '/proj/worker-compose.yaml', container: 'harness' },
      expect.anything(),
    )
    expect(status()?.present).toBe(true)
    expect(status()?.error).toBeNull()
    act(() => root.unmount())
  })

  it('surfaces a failed start under the start action and retries it', async () => {
    reset()
    client.state.compose = declared('failed')
    client.state.up = { status: 'failed' }
    const { root, status } = await mount()
    await act(async () => client.reads.shift()?.(listed()))

    await act(async () => status()?.start())
    await flush()
    // The failure re-checks presence before it is surfaced.
    await act(async () => client.reads.shift()?.(listed()))
    expect(status()?.error).toBeTruthy()
    expect(status()?.action).toBe('start')
    expect(status()?.present).toBe(false)

    client.call.mockClear()
    client.state.up = { status: 'ok' }
    await act(async () => status()?.retry())
    await flush()
    expect(client.call.mock.calls.map(([fn]) => fn)).toContain('compose::up')
    expect(client.call.mock.calls.map(([fn]) => fn)).not.toContain(
      'compose::add',
    )
    expect(status()?.present).toBe(true)
    act(() => root.unmount())
  })

  it('shows a start in progress while compose brings it up on its own', async () => {
    reset()
    client.state.compose = declared('starting')
    const { root, status } = await mount()
    await act(async () => client.reads.shift()?.(listed()))

    expect(status()?.stopped).toBe(false)
    expect(status()?.installing).toBe(true)
    expect(status()?.action).toBe('start')
    act(() => root.unmount())
  })

  it('is not stopped once the engine lists it or compose does not declare it', async () => {
    reset()
    client.state.compose = declared('stopped')
    const { root, status } = await mount()
    await act(async () => client.reads.shift()?.(listed('harness')))
    expect(status()?.stopped).toBe(false)
    expect(status()?.present).toBe(true)
    act(() => root.unmount())

    reset()
    const second = await mount()
    await act(async () => client.reads.shift()?.(listed()))
    expect(second.status()?.stopped).toBe(false)
    expect(second.status()?.present).toBe(false)
    act(() => second.root.unmount())
  })
})
