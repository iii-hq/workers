// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { engineUi } from '@/components/engine/engine-ui'
import { getIiiClient, type IIIConnectionState } from '@/lib/iii-client'
import { holdReload, RELOAD_HELD_AT_MOST_MS } from '@/lib/reload-hold'
import {
  ENGINE_BACK_RELOAD_MS,
  ENGINE_LOST_GRACE_MS,
  ENGINE_PROBE_RETRY_MS,
  EngineDisconnectOverlay,
} from './EngineDisconnectOverlay'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))

let root: Root
let host: HTMLDivElement
let setState: (state: IIIConnectionState) => void
const call = vi.fn()
const off = vi.fn()
const reload = vi.fn()

const overlay = () => document.querySelector('[data-engine-overlay]')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  host = document.createElement('div')
  host.id = 'root'
  document.body.append(host)
  root = createRoot(host)
  Object.defineProperty(navigator, 'onLine', {
    configurable: true,
    value: true,
  })
  vi.clearAllMocks()
  call.mockResolvedValue({ workers: [] })
  vi.mocked(getIiiClient).mockResolvedValue({
    connection: { wsUrl: 'ws://localhost:5173/ws' },
    call,
    addConnectionStateListener: (listener: typeof setState) => {
      setState = listener
      listener('connecting')
      return off
    },
  } as never)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

async function mount() {
  await act(async () =>
    root.render(<EngineDisconnectOverlay reload={reload} />),
  )
}

async function change(state: IIIConnectionState) {
  await act(async () => setState(state))
}

async function advance(ms: number) {
  await act(async () => vi.advanceTimersByTime(ms))
}

describe('engine disconnect overlay', () => {
  it('leaves boot without an engine to the connection notice', async () => {
    await mount()
    await change('reconnecting')
    await advance(ENGINE_LOST_GRACE_MS * 5)
    expect(overlay()).toBeNull()
  })

  it('ignores a drop that heals within the grace period', async () => {
    await mount()
    await change('connected')
    await change('disconnected')
    await advance(ENGINE_LOST_GRACE_MS / 2)
    await change('connected')
    await advance(ENGINE_LOST_GRACE_MS * 2)
    expect(overlay()).toBeNull()
    // Only the first-answer check: a drop that heals needs no probe.
    expect(call).toHaveBeenCalledOnce()
    expect(reload).not.toHaveBeenCalled()
  })

  it('stays out of the way when the socket opened but the engine never answered', async () => {
    // The ADE's proxy accepts the socket, then its dial to a stopped engine fails.
    call.mockRejectedValueOnce(new Error('timed out'))
    await mount()
    await change('connected')
    await change('disconnected')
    await change('reconnecting')
    await advance(ENGINE_LOST_GRACE_MS * 3)
    expect(overlay()).toBeNull()
  })

  it('covers the workspace once the engine is lost and reloads when it answers again', async () => {
    await mount()
    await change('connected')
    await change('disconnected')
    await change('reconnecting')
    await advance(ENGINE_LOST_GRACE_MS)
    expect(overlay()?.textContent).toContain('Engine disconnected')
    expect(overlay()?.textContent).toContain('Local engine · 5173')
    expect(host.inert).toBe(true)

    await change('connected')
    expect(call).toHaveBeenCalledWith(
      'engine::workers::list',
      {},
      expect.objectContaining({ timeoutMs: expect.any(Number) }),
    )
    expect(overlay()?.textContent).toContain('Engine is back')
    expect(reload).not.toHaveBeenCalled()
    await advance(ENGINE_BACK_RELOAD_MS)
    expect(reload).toHaveBeenCalledOnce()
  })

  describe('while something is not saved yet', () => {
    let saved: () => void
    beforeEach(async () => {
      holdReload(
        new Promise<void>((resolve) => {
          saved = resolve
        }),
      )
      await mount()
      await change('connected')
      await change('disconnected')
      await advance(ENGINE_LOST_GRACE_MS)
      await change('connected')
      await advance(ENGINE_BACK_RELOAD_MS)
    })
    afterEach(() => saved())

    it('reloads after it, not before', async () => {
      expect(reload).not.toHaveBeenCalled()
      await act(async () => saved())
      expect(reload).toHaveBeenCalledOnce()
    })

    it('reloads after a while when it does not end', async () => {
      await advance(RELOAD_HELD_AT_MOST_MS - 1)
      expect(reload).not.toHaveBeenCalled()
      await advance(1)
      expect(reload).toHaveBeenCalledOnce()
    })

    it('does not reload when the engine is gone again by then', async () => {
      await change('disconnected')
      await act(async () => saved())
      expect(reload).not.toHaveBeenCalled()
    })

    it('reloads once when the engine was gone again in between', async () => {
      await change('disconnected')
      await change('connected')
      await advance(ENGINE_BACK_RELOAD_MS)
      await act(async () => saved())
      expect(reload).toHaveBeenCalledOnce()
    })
  })

  it('does not reload on a socket that opens without an engine behind it', async () => {
    await mount()
    await change('connected')
    await change('disconnected')
    await advance(ENGINE_LOST_GRACE_MS)
    // The ADE worker's proxy accepts the socket, then the engine dial fails.
    call.mockRejectedValueOnce(new Error('timed out'))
    await change('connected')
    await advance(ENGINE_BACK_RELOAD_MS * 2)
    expect(reload).not.toHaveBeenCalled()
    expect(overlay()?.textContent).toContain('Engine disconnected')

    // Still connected: probe again, and this time the engine answers.
    await advance(ENGINE_PROBE_RETRY_MS)
    // The first-answer check, the refused probe, then this one.
    expect(call).toHaveBeenCalledTimes(3)
    await advance(ENGINE_BACK_RELOAD_MS)
    expect(reload).toHaveBeenCalledOnce()
  })

  it('reloads on demand and releases the workspace on unmount', async () => {
    await mount()
    await change('connected')
    await change('failed')
    await advance(ENGINE_LOST_GRACE_MS)
    const buttons = [...(overlay()?.querySelectorAll('button') ?? [])]
    expect(buttons.map((b) => b.textContent)).toEqual([
      'Switch engine',
      'Reload now',
    ])
    await act(async () => buttons[1]?.click())
    expect(reload).toHaveBeenCalledOnce()
    // The engine list stays reachable while the engine is down: the card
    // steps aside for the engines dialog and comes back when it closes.
    await act(async () => buttons[0]?.click())
    expect(overlay()).toBeNull()
    await act(async () => engineUi.closeList())
    expect(overlay()).not.toBeNull()
    await act(async () =>
      root.render(<EngineDisconnectOverlay enabled={false} />),
    )
    expect(overlay()).toBeNull()
    expect(host.inert).toBe(false)
    expect(off).toHaveBeenCalledOnce()
  })
})
