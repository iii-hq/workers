// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'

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
    call: vi.fn((fn: string) => {
      if (fn === 'engine::functions::list') {
        return Promise.resolve({ functions: [{ function_id: 'compose::add' }] })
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
      // Pending presence reads can be delivered in any order.
      return new Promise<Reply>((resolve) => reads.push(resolve))
    }),
  }
})
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => client }))

import { isChatBlockedByHarness, useHarnessStatus } from './use-harness-status'
import { useWorkerPresence } from './use-worker-presence'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const flush = () => act(async () => {})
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
  client.state.compose = { projects: [] }
  client.state.up = { status: 'ok' }
}

async function outOfOrderReplies(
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

  const handler = workersHandler()
  handler?.({ event: 'worker_connected', worker_id: 'w-1' })
  handler?.({ event: 'worker_metadata_updated', worker_id: 'w-1' })
  await flush()
  expect(client.reads).toHaveLength(2)
  const [older, newer] = client.reads.splice(0)
  // The newer read sees the worker; the older one answers last.
  await act(async () => newer?.(listed(name)))
  await act(async () => older?.(listed()))

  act(() => root.unmount())
  return seen
}

describe('presence re-reads', () => {
  it('useWorkerPresence keeps the newest read when replies arrive out of order', async () => {
    const seen = await outOfOrderReplies(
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

  it('useHarnessStatus keeps the newest read when replies arrive out of order', async () => {
    const seen = await outOfOrderReplies(
      () => useHarnessStatus(true).present,
      'harness',
    )
    expect(seen.at(-1)).toBe(true)
  })

  // Prevents: "it isn't running" is said of a worker nobody could ask about.
  it('says when the first read got no answer, until one does', async () => {
    reset()
    client.call.mockRejectedValueOnce(new Error('timed out'))
    let status: ReturnType<typeof useWorkerPresence> | undefined
    function Probe() {
      status = useWorkerPresence({
        workerName: 'judge',
        watchFnId: 'ade::test-watch',
        enabled: true,
      })
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Probe />))
    await flush()
    expect(status).toEqual({ present: false, loading: false, failed: true })
    workersHandler()?.({ event: 'worker_connected', worker_id: 'w-1' })
    await flush()
    await act(async () => client.reads.shift()?.(listed()))
    expect(status).toEqual({ present: false, loading: false, failed: false })
    act(() => root.unmount())
  })

  // Prevents: a worker nobody asks about any more still counts as unknown.
  it('forgets the failure once it is not asked any more', async () => {
    reset()
    client.call.mockRejectedValueOnce(new Error('timed out'))
    let status: ReturnType<typeof useWorkerPresence> | undefined
    function Probe({ enabled }: { enabled: boolean }) {
      status = useWorkerPresence({
        workerName: 'judge',
        watchFnId: 'ade::test-watch',
        enabled,
      })
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Probe enabled />))
    await flush()
    expect(status?.failed).toBe(true)
    await act(async () => root.render(<Probe enabled={false} />))
    expect(status).toEqual({ present: true, loading: false, failed: false })
    act(() => root.unmount())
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
    await flush()
    expect(client.reads).toHaveLength(2)
    const [recheck, newer] = client.reads.splice(0)
    await act(async () => recheck?.(listed('harness')))
    await act(async () => newer?.(listed()))

    expect(status().present).toBe(false)
    act(() => root.unmount())
  })

  it('clears the failed install and unlocks send when harness joins externally', async () => {
    const { root, status } = await failedInstall()
    await act(async () => client.reads.shift()?.(listed()))
    expect(status().error).toContain('timed out')
    expect(isChatBlockedByHarness(status())).toBe(true)

    workersHandler()?.({ event: 'worker_metadata_updated', worker_id: 'w-1' })
    await flush()
    await act(async () => client.reads.shift()?.(listed('harness')))
    expect(status().error).toBeNull()
    expect(status().action).toBeNull()
    expect(isChatBlockedByHarness(status())).toBe(false)
    act(() => root.unmount())
  })

  it('does not restore a stale failure after a newer read confirmed harness', async () => {
    const { root, status } = await failedInstall()
    workersHandler()?.({ event: 'worker_connected', worker_id: 'w-1' })
    await flush()
    const [recheck, newer] = client.reads.splice(0)
    await act(async () => newer?.(listed('harness')))
    await act(async () => recheck?.(listed()))
    expect(status().present).toBe(true)
    expect(status().error).toBeNull()
    expect(isChatBlockedByHarness(status())).toBe(false)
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
