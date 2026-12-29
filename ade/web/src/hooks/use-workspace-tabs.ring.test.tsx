// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchWorkspaceLayout,
  setWorkspaceLayout,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'
import {
  type UseWorkspaceTabsReturn,
  useWorkspaceTabs,
} from './use-workspace-tabs'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/workspace-layout', async (original) => ({
  ...(await original<typeof import('@/lib/workspace-layout')>()),
  fetchWorkspaceLayout: vi.fn(),
  setWorkspaceLayout: vi.fn(),
}))

const RING_FN = 'iii::console::workspace_changed'

let api: UseWorkspaceTabsReturn
let root: Root
let host: HTMLDivElement
let server: WorkspaceLayoutValue
let handlers: Map<string, () => void>
let observers: { source: string; target: string }[]

const home = (screens: string[], name?: string): WorkspaceLayoutValue => ({
  tabs: [
    { id: 'tab-home', columns: screens.length, screens, ...(name && { name }) },
  ],
  activeTabId: 'tab-home',
})

const client = () => ({
  browserId: 'browser-1',
  on: (id: string, handler: () => void) => {
    handlers.set(id, handler)
    return () => handlers.delete(id)
  },
  observe: (source: string, target: string) => {
    observers.push({ source, target })
    return () => {}
  },
})

function Probe() {
  api = useWorkspaceTabs()
  return null
}

async function mount() {
  const qc = new QueryClient()
  await act(async () =>
    root.render(
      <QueryClientProvider client={qc}>
        <Probe />
      </QueryClientProvider>,
    ),
  )
}

/** Let promise chains and React Query's timer-scheduled notifications run. */
async function settle(ms = 20) {
  await act(async () => {
    if (vi.isFakeTimers()) await vi.advanceTimersByTimeAsync(ms)
    else await new Promise((done) => setTimeout(done, ms))
  })
}

async function ring() {
  await act(async () => handlers.get(RING_FN)?.())
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  sessionStorage.clear()
  vi.spyOn(document, 'hasFocus').mockReturnValue(true)
  handlers = new Map()
  observers = []
  server = home(['chat'])
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  vi.mocked(getIiiClient).mockResolvedValue(client() as never)
  vi.mocked(fetchWorkspaceLayout).mockImplementation(async () =>
    structuredClone(server),
  )
  vi.mocked(setWorkspaceLayout).mockImplementation(async (value) => {
    server = structuredClone(value)
  })
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('workspace layout ring', () => {
  it('re-reads a ring that lands while a local write waits for its ack', async () => {
    let ack!: () => void
    await mount()
    await settle()
    expect(api.tabs[0].screens).toEqual(['chat'])
    vi.mocked(setWorkspaceLayout).mockClear()
    vi.mocked(setWorkspaceLayout).mockImplementation(async (value) => {
      server = structuredClone(value)
      await new Promise<void>((done) => {
        ack = done
      })
    })

    await act(async () => api.renameTab('tab-home', 'Main'))
    await vi.waitFor(() => expect(setWorkspaceLayout).toHaveBeenCalled())
    // An agent opens traces after our write was stored, before its ack.
    server = { ...home(['chat', 'traces'], 'Main'), windowId: server.windowId }
    await ring()
    await act(async () => ack())
    await settle(50)

    expect(api.tabs[0].screens).toEqual(['chat', 'traces'])
    expect(api.tabs[0].name).toBe('Main')
  })

  it('observes again after the client bootstrap fails', async () => {
    vi.useFakeTimers()
    vi.mocked(getIiiClient).mockRejectedValue(new Error('runtime failed'))
    await mount()
    await settle()
    expect(observers).toHaveLength(0)

    vi.mocked(getIiiClient).mockResolvedValue(client() as never)
    await settle(1_000)
    expect(observers).toEqual([
      expect.objectContaining({ source: 'ade::workspace::on-changed' }),
    ])
  })

  it('never polls: it re-reads only on rings', async () => {
    vi.useFakeTimers()
    await mount()
    await settle()
    const reads = vi.mocked(fetchWorkspaceLayout).mock.calls.length

    await settle(15_000)
    expect(fetchWorkspaceLayout).toHaveBeenCalledTimes(reads)

    // The ADE worker rings each observer once when it is accepted: a catch-up read.
    server = { ...home(['chat', 'traces']), windowId: server.windowId }
    await ring()
    await settle()
    // Once for the ring, once to store that this window took the change over.
    expect(fetchWorkspaceLayout).toHaveBeenCalledTimes(reads + 2)
    expect(api.tabs[0].screens).toEqual(['chat', 'traces'])

    await settle(15_000)
    expect(fetchWorkspaceLayout).toHaveBeenCalledTimes(reads + 2)
  })

  it('stops listening once another window is used, and starts again when this one is', async () => {
    await mount()
    await settle()
    expect(handlers.has(RING_FN)).toBe(true)

    server = { ...home(['chat', 'traces']), windowId: 'browser-2' }
    await ring()
    await settle()
    expect(api.tabs[0].screens).toEqual(['chat'])
    expect(handlers.has(RING_FN)).toBe(false)

    await act(async () => {
      window.dispatchEvent(new Event('pointerdown'))
    })
    await settle()
    expect(server.windowId).not.toBe('browser-2')
    expect(handlers.has(RING_FN)).toBe(true)
  })

  it('applies a change once in a window that was not the one used last', async () => {
    await mount()
    await settle()
    server = { ...home(['workers']), windowId: 'browser-2' }
    await ring()
    await settle()

    await act(async () => api.addColumn('tab-home', 'right'))
    await settle()
    expect(api.tabs[0].screens).toEqual(['chat', null])
    expect(server.windowId).not.toBe('browser-2')
    expect(server).toMatchObject({
      tabs: [{ id: 'tab-home', screens: ['chat', null] }],
    })
  })

  it('draws its own layout at once after a reload, before the engine answers', async () => {
    await mount()
    await settle()
    await act(async () => api.renameTab('tab-home', 'Mine'))
    await settle()
    vi.mocked(fetchWorkspaceLayout).mockReturnValue(new Promise(() => {}))
    await act(async () => root.unmount())
    window.dispatchEvent(new Event('pagehide'))
    root = createRoot(host)
    await mount()
    expect(api.layoutSource).toBe('server')
    expect(api.tabs[0]).toMatchObject({ id: 'tab-home', name: 'Mine' })
  })

  it.each(['finds no store', 'fails'])(
    'waits for the ring when the first read %s, also without focus',
    async (first) => {
      vi.useFakeTimers()
      vi.mocked(document.hasFocus).mockReturnValue(false)
      const read = vi.mocked(fetchWorkspaceLayout)
      if (first === 'fails') read.mockRejectedValue(new Error('away'))
      else read.mockResolvedValue(null)
      await mount()
      await settle(5_000)
      expect(api.layoutSource).toBe('local')
      const reads = read.mock.calls.length
      await settle(120_000)
      expect(read).toHaveBeenCalledTimes(reads)

      // The ADE worker is there, and rings its new observer.
      server = home(['workers'])
      read.mockImplementation(async () => structuredClone(server))
      await ring()
      await settle()
      expect(api.layoutSource).toBe('server')
      expect(api.tabs[0].screens).toEqual(['workers'])
      // Not the window used last: from here on it asks nothing.
      expect(handlers.has(RING_FN)).toBe(false)
    },
  )

  it('reads again on the ring while the first read is never answered', async () => {
    server = home(['workers'])
    vi.mocked(fetchWorkspaceLayout).mockReturnValueOnce(new Promise(() => {}))
    await mount()
    await settle()
    expect(api.layoutSource).toBe('pending')
    await ring()
    await settle()
    expect(api.layoutSource).toBe('server')
    expect(api.tabs[0].screens).toEqual(['workers'])
  })

  it('asks for a missing layout when it comes back on screen', async () => {
    vi.mocked(fetchWorkspaceLayout).mockResolvedValueOnce(null)
    server = home(['workers'])
    await mount()
    await settle()
    expect(api.layoutSource).toBe('local')
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }))
    })
    await settle()
    expect(api.layoutSource).toBe('server')
    const reads = vi.mocked(fetchWorkspaceLayout).mock.calls.length

    // With a layout it doesn't: that is up to the ring.
    vi.mocked(document.hasFocus).mockReturnValue(false)
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }))
    })
    await settle()
    expect(fetchWorkspaceLayout).toHaveBeenCalledTimes(reads)
  })

  it('stores a change again whose write failed, also without focus', async () => {
    vi.useFakeTimers()
    await mount()
    await settle()
    vi.mocked(document.hasFocus).mockReturnValue(false)
    vi.mocked(setWorkspaceLayout).mockRejectedValueOnce(new Error('restarting'))
    await act(async () => api.renameTab('tab-home', 'Mine'))
    await settle()
    expect(api.tabs[0].name).toBe('Mine')
    await settle(3_000)
    expect(server.tabs).toEqual([expect.objectContaining({ name: 'Mine' })])
    const writes = vi.mocked(setWorkspaceLayout).mock.calls.length
    await settle(60_000)
    expect(setWorkspaceLayout).toHaveBeenCalledTimes(writes)
  })

  it('waits longer and longer while an agent change cannot be confirmed', async () => {
    vi.useFakeTimers()
    await mount()
    await settle()
    vi.mocked(setWorkspaceLayout).mockClear()
    vi.mocked(setWorkspaceLayout).mockRejectedValue(new Error('disk full'))
    server = { ...server, ...home(['chat', 'traces']) }
    await ring()
    await settle(60_000)
    expect(api.tabs[0].screens).toEqual(['chat', 'traces'])
    const writes = vi.mocked(setWorkspaceLayout).mock.calls.length
    expect(writes).toBeGreaterThan(2)
    expect(writes).toBeLessThan(12)
  })

  it('becomes the one used last again after it slept while another was used', async () => {
    await mount()
    await settle()
    const mine = server.windowId
    server = { ...home(['workers']), windowId: 'browser-2' }
    await act(async () => {
      window.dispatchEvent(new Event('focus'))
    })
    await settle(50)
    expect(server.windowId).toBe(mine)
    expect(api.tabs[0].screens).toEqual(['chat'])
  })

  it('asks nothing for its layout while another window is used', async () => {
    await mount()
    await settle()
    server = { ...home(['workers']), windowId: 'browser-2' }
    vi.mocked(document.hasFocus).mockReturnValue(false)
    await ring()
    await settle()
    const reads = vi.mocked(fetchWorkspaceLayout).mock.calls.length
    const writes = vi.mocked(setWorkspaceLayout).mock.calls.length
    vi.useFakeTimers()
    await settle(120_000)
    expect(fetchWorkspaceLayout).toHaveBeenCalledTimes(reads)
    expect(setWorkspaceLayout).toHaveBeenCalledTimes(writes)
  })

  it('takes the place of the window used last once that is closed, without a click', async () => {
    vi.useFakeTimers()
    await mount()
    await settle()
    const mine = server.windowId
    vi.mocked(document.hasFocus).mockReturnValue(false)
    server = { ...home(['chat']), windowId: 'window-2' }
    await ring()
    await settle()
    expect(handlers.has(RING_FN)).toBe(false)

    // The other window says it is gone, and the engine is away just then.
    const key = 'iii-workspace-window-closed'
    const closed = { windowId: 'window-2', at: Date.now() }
    localStorage.setItem(key, JSON.stringify(closed))
    window.dispatchEvent(new StorageEvent('storage', { key }))
    await settle(1_000)
    expect(server.windowId).toBe('window-2')
    vi.mocked(fetchWorkspaceLayout).mockRejectedValueOnce(new Error('away'))
    await settle(2_100)
    expect(server.windowId).toBe('window-2')
    await settle(3_000)
    expect(server.windowId).toBe(mine)
    expect(handlers.has(RING_FN)).toBe(true)
  })
})
